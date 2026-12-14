//! Deterministic integration tests for `audio-engine` (SoundFont synth,
//! sample-accurate transposition, Vocal Mirror latency alignment, and safe monitoring guardrails).

use std::path::PathBuf;

use audio_engine::mirror::VocalMirrorRecorder;
use audio_engine::synth::{AccompanimentSynth, CH_PIANO};
use audio_engine::{enforce_safe_monitoring, MonitoringMode};
use dsp_core::mpm::{MpmConfig, MpmDetector};
use dsp_core::{cents_diff, midi_to_hz, MPM_WINDOW_SIZE};

fn bundled_sf2_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("assets")
        .join("soundfonts")
        .join("cowssitura_studio_piano.sf2")
}

#[test]
fn bundled_sf2_loads_and_renders_accurate_transposable_piano_pitch() {
    let sr = 48_000u32;
    let mut synth = AccompanimentSynth::from_sf2_file(bundled_sf2_path(), sr, 2048)
        .expect("Bundled studio piano SF2 must load cleanly");

    // Trigger middle C (60) transposed +4 semitones -> E4 (64, 329.63 Hz)
    synth.set_transpose(4);
    synth.note_on_now(CH_PIANO, 60, 100);

    let mut left = vec![0.0_f32; 8192];
    let mut right = vec![0.0_f32; 8192];
    // Render in realistic 256-sample real-time callback blocks
    for block in 0..(8192 / 256) {
        let start = block * 256;
        synth.render_block(
            start as u64,
            &mut left[start..start + 256],
            &mut right[start..start + 256],
        );
    }

    // Verify rendered piano signal has healthy amplitude and matches E4 (329.63 Hz) via MPM!
    let mut mpm = MpmDetector::new(MpmConfig::default());
    let analysis_slice = &left[2048..2048 + MPM_WINDOW_SIZE];
    let frame = mpm.analyze(analysis_slice);
    assert!(
        frame.is_voiced,
        "Rendered SoundFont piano note must be clearly pitched (clarity={:.3}, dbfs={:.1})",
        frame.clarity, frame.rms_dbfs
    );
    let measured_hz = frame.frequency_hz.unwrap();
    let expected_hz = midi_to_hz(64.0);
    let err_cents = cents_diff(measured_hz, expected_hz).abs();
    assert!(
        err_cents < 15.0,
        "Expected transposed E4 ({expected_hz:.2} Hz), got {measured_hz:.2} Hz ({err_cents:.1} cents)"
    );
}

#[test]
fn vocal_mirror_aligns_recorded_voice_to_reference_by_calibrated_rtt() {
    let sr = 48_000u32;
    let rtt_samples = 1_200usize; // 25 ms round-trip latency
    let mut rec = VocalMirrorRecorder::new(sr, 5.0);

    // Push 2 seconds of audio where a reference impulse at index `t = 24000`
    // appears in the mic at `t = 24000 + rtt_samples`
    let total = sr as usize * 2;
    let pulse_at = 24_000usize;
    for t in 0..total {
        let ref_val = if t == pulse_at { 0.8 } else { 0.0 };
        let mic_val = if t == pulse_at + rtt_samples { 0.8 } else { 0.0 };
        rec.push_frame(mic_val, ref_val, ref_val);
    }

    // Extract the last 1.6 seconds (covers pulse_at cleanly)
    let take = rec.extract_aligned_take((sr as f32 * 1.6) as usize, rtt_samples);
    assert!(!take.vocal_mono.is_empty());

    // Find peak index in ref_left and vocal_mono — they must match to the EXACT sample!
    let ref_peak = take
        .ref_left
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .map(|(i, _)| i)
        .unwrap();
    let mic_peak = take
        .vocal_mono
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .map(|(i, _)| i)
        .unwrap();

    assert_eq!(
        ref_peak, mic_peak,
        "Vocal Mirror must align mic impulse ({mic_peak}) to reference impulse ({ref_peak})"
    );
}

#[test]
fn safe_monitoring_hard_blocks_dry_passthrough_when_rtt_unsafe() {
    assert_eq!(
        enforce_safe_monitoring(MonitoringMode::DryAndReverb, false),
        MonitoringMode::ComfortReverbOnly
    );
    assert_eq!(
        enforce_safe_monitoring(MonitoringMode::DryAndReverb, true),
        MonitoringMode::DryAndReverb
    );
    assert_eq!(
        enforce_safe_monitoring(MonitoringMode::Off, false),
        MonitoringMode::Off
    );
}

#[test]
fn offline_journal_saves_lists_and_reloads_wav_take() {
    use audio_engine::{JournalEntry, OfflineJournalStore, VocalMirrorTake};

    let tmp_dir = std::env::temp_dir().join(format!(
        "cowssitura_journal_test_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&tmp_dir);

    let store = OfflineJournalStore::open(&tmp_dir).expect("open offline store");
    let take = VocalMirrorTake {
        sample_rate: 48_000,
        vocal_mono: vec![0.25_f32; 4800],
        ref_left: vec![0.10_f32; 4800],
        ref_right: vec![0.10_f32; 4800],
    };

    let saved = store
        .save_entry(
            JournalEntry {
                id: String::new(),
                timestamp_unix: 1_700_000_000,
                exercise_id: "voc-13531-mum".into(),
                exercise_title: "5-Tone Triad on Mum".into(),
                key_name: "C4".into(),
                bpm: 100.0,
                corridor_percent: 88.5,
                smoothness_percent: 91.0,
                mean_abs_cents: 11.2,
                vibrato_rate_hz: 5.6,
                vibrato_extent_cents: 42.0,
                notes: "Easy bridge release".into(),
                wav_filename: None,
                duration_secs: 0.0,
            },
            Some(&take),
        )
        .expect("save journal entry");

    assert!(saved.wav_filename.is_some());
    let list = store.list_entries().expect("list entries");
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].notes, "Easy bridge release");

    let reloaded = store.load_take_wav(&saved.id).expect("reload wav");
    assert_eq!(reloaded.len_samples(), 4800);

    store.delete_entry(&saved.id).expect("delete entry");
    assert!(store.list_entries().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn vocal_mirror_zero_alloc_ring_replay_stays_aligned_after_review_silence() {
    use audio_engine::mirror::MirrorPlaybackCursor;

    let sr = 48_000u32;
    let rtt_samples = 1_200usize;
    let mut rec = VocalMirrorRecorder::new(sr, 10.0);

    // Push 1.5 s phrase with an impulse at t = 24_000 (mic arrives at 24_000 + rtt)
    let phrase_len = (sr as f32 * 1.5) as usize;
    let pulse_at = 24_000usize;
    for t in 0..phrase_len {
        let ref_val = if t == pulse_at { 0.8 } else { 0.0 };
        let mic_val = if t == pulse_at + rtt_samples { 0.8 } else { 0.0 };
        rec.push_frame(mic_val, ref_val, ref_val);
    }
    // Push the final RTT tail and bookmark the exact phrase end
    for _ in 0..rtt_samples {
        rec.push_frame(0.0, 0.0, 0.0);
    }
    let bookmark_end = rec.total_written();

    // Simulate 5 seconds of Review silence before the user hits Replay
    for _ in 0..(sr as usize * 5) {
        rec.push_frame(0.0, 0.0, 0.0);
    }

    let mut cursor = MirrorPlaybackCursor::new();
    assert!(cursor.start_ring_window(&rec, bookmark_end, phrase_len, rtt_samples, 1.0, 1.0));

    let mut left_out = Vec::with_capacity(phrase_len);
    while cursor.is_playing() {
        let (l, _) = cursor.next_stereo(&rec);
        left_out.push(l);
    }
    assert_eq!(left_out.len(), phrase_len);

    // Since vocal_gain = 1.0 and piano_gain = 1.0 and both impulses align, peak must be ~1.6
    let (peak_idx, &peak_val) = left_out
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .unwrap();
    assert!(
        peak_val > 1.5,
        "Expected aligned vocal + piano impulses to sum to ~1.6, got {peak_val:.3} at {peak_idx}"
    );

    // Replay a second time from the same bookmark and verify identical output
    assert!(cursor.start_ring_window(&rec, bookmark_end, phrase_len, rtt_samples, 1.0, 1.0));
    let (first_l, _) = cursor.next_stereo(&rec);
    assert!((first_l - left_out[0]).abs() < 1.0e-6);
}

#[test]
fn offline_journal_persists_loads_and_deletes_custom_midi() {
    use audio_engine::OfflineJournalStore;

    let tmp_dir = std::env::temp_dir().join(format!(
        "cowssitura_midi_persist_test_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&tmp_dir);

    let store = OfflineJournalStore::open(&tmp_dir).expect("open store");
    let smf: Vec<u8> = vec![
        b'M', b'T', b'h', b'd', 0, 0, 0, 6, 0, 0, 0, 1, 0, 96,
        b'M', b'T', b'r', b'k', 0, 0, 0, 12,
        0x00, 0x90, 60, 100,
        0x60, 0x80, 60, 0,
        0x00, 0xFF, 0x2F, 0x00,
    ];

    let saved = store.save_custom_midi("My Warmup", &smf).expect("save custom midi");
    assert!(saved.id.starts_with("custom-"));

    // Re-importing same bytes updates rather than duplicating
    let _ = store.save_custom_midi("My Warmup v2", &smf).expect("re-save custom midi");
    let loaded = store.load_custom_midis();
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].title, "My Warmup v2");

    store.delete_custom_midi(&saved.id).expect("delete custom midi");
    assert!(store.load_custom_midis().is_empty());
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn offline_journal_persists_musicxml_and_exercise_packs() {
    use audio_engine::OfflineJournalStore;
    use dsp_core::exercise::sample_exercise_pack_json;

    let tmp_dir = std::env::temp_dir().join(format!(
        "cowssitura_v11_persist_test_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let store = OfflineJournalStore::open(&tmp_dir).expect("open store");

    let xml = br#"<score-partwise><part-list><score-part id="P1"><part-name>Voice</part-name></score-part></part-list><part id="P1"><measure number="1"><attributes><divisions>1</divisions></attributes><note><pitch><step>C</step><octave>4</octave></pitch><duration>2</duration></note></measure></part></score-partwise>"#;
    let phrase = store
        .save_custom_phrase("Aria", "musicxml", xml)
        .expect("save musicxml");
    assert!(phrase.id.starts_with("custom-xml-"));
    assert_eq!(store.load_custom_midis().len(), 1);
    store.delete_custom_midi(&phrase.id).expect("delete musicxml");
    assert!(store.load_custom_midis().is_empty());

    let pack = store
        .save_exercise_pack(&sample_exercise_pack_json())
        .expect("save pack");
    assert_eq!(store.load_exercise_packs().len(), 1);
    store.delete_exercise_pack(&pack.id).expect("delete pack");
    assert!(store.load_exercise_packs().is_empty());

    let _ = std::fs::remove_dir_all(&tmp_dir);
}
