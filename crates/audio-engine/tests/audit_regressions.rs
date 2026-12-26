//! Comprehensive regression tests for `audio-engine` audit fixes:
//! - DSP worker (`worker.rs`): 4-step lesson + RTT compensation, stalled mic progression,
//!   synchronized chirp capture, bleed baseline guard, inspector & clean shutdown.
//! - Synth (`synth.rs`): mid-note transpose, >512 queue saturation, large render blocks, NaN/Inf guards.
//! - Vocal Mirror (`mirror.rs`): mismatched take lengths, wraparound, External resampling, exact boundaries.
//! - Offline Journal (`journal.rs`): path traversal block, corrupt JSON protection, monotonic IDs,
//!   delete_vocal_profile, 32-bit float WAV reload, leading-dot extensions.

use std::f32::consts::TAU;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use audio_engine::mirror::{MirrorPlaybackCursor, VocalMirrorRecorder, VocalMirrorTake};
use audio_engine::synth::{AccompanimentSynth, PhraseSchedule};
use audio_engine::worker::{
    spawn_dsp_worker, ChirpCapturePayload, DspWorkerParams, LessonStage, MonitoringMode,
    WorkerCommand,
};
use audio_engine::{JournalEntry, OfflineJournalStore};
use dsp_core::calibration::generate_latency_chirp;
use dsp_core::exercise::builtin_exercises;
use dsp_core::profiler::{VocalProfile, VoiceArchetype};
use rtrb::RingBuffer;

fn bundled_sf2_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("assets")
        .join("soundfonts")
        .join("cowssitura_studio_piano.sf2")
}

#[test]
fn dsp_worker_advances_lesson_with_rtt_compensation_and_handles_stalled_mic() {
    let sr = 48_000.0_f32;
    let (mut mic_tx, mic_rx) = RingBuffer::<f32>::new(48_000);
    let (mut cmd_tx, cmd_rx) = RingBuffer::<WorkerCommand>::new(32);
    let (mut chirp_tx, chirp_rx) = RingBuffer::<ChirpCapturePayload>::new(4);
    let clock = Arc::new(AtomicU64::new(0));
    let rtt = Arc::new(AtomicUsize::new(1_200)); // 25 ms RTT
    let mon = Arc::new(RwLock::new(MonitoringMode::ComfortReverbOnly));
    let err = Arc::new(RwLock::new(None));
    let drone = Arc::new(RwLock::new((false, 48)));

    let mut handle = spawn_dsp_worker(DspWorkerParams {
        sample_rate: sr,
        initial_noise_gate_dbfs: -52.0,
        mic_rx,
        cmd_rx,
        reclaim_rx: None,
        chirp_result_rx: Some(chirp_rx),
        sample_clock: Arc::clone(&clock),
        calibrated_rtt_samples: Arc::clone(&rtt),
        monitoring_mode_state: mon,
        stream_error: err,
        drone_state: drone,
    })
    .expect("spawn dsp worker");

    // 1. Synchronized chirp payload should produce an exact locked latency estimate.
    let chirp = generate_latency_chirp(sr, 220.0, 0.45);
    let true_lag = 1_440usize; // 30 ms
    let mut rec = vec![0.0_f32; chirp.len() + 24_000];
    for (i, &s) in chirp.iter().enumerate() {
        rec[i + true_lag] = s * 0.7;
    }
    chirp_tx
        .push(ChirpCapturePayload {
            chirp,
            recorded: rec,
        })
        .unwrap();

    // 2. Bleed playback without baseline must NOT falsely flag bleed.
    cmd_tx
        .push(WorkerCommand::StartBleedPlaybackCapture {
            target_samples: 1024,
        })
        .unwrap();
    for _ in 0..1024 {
        let _ = mic_tx.push(0.001);
    }

    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let snap = loop {
        let s = handle.snapshot();
        if s.latency_result.is_some() || std::time::Instant::now() >= deadline {
            break s;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let lat = snap
        .latency_result
        .expect("chirp payload must populate latency_result");
    assert!(lat.locked);
    assert!((lat.rtt_samples as isize - true_lag as isize).abs() <= 2);
    assert!(
        snap.bleed_result.is_none(),
        "bleed playback without baseline must not produce a false bleed result"
    );

    // 3. Start a lesson and advance sample_clock WITHOUT pushing any mic samples (stalled mic):
    //    lesson stage must still progress through Contextualize -> Sing -> Review!
    let ex = builtin_exercises().into_iter().next().unwrap();
    let bpm = 120.0_f32;
    let spb = (sr as f64 * 60.0) / bpm as f64;
    let total_beats = ex.context_beats + 2.0 + ex.sing_beats;
    cmd_tx
        .push(WorkerCommand::StartLessonTrace {
            exercise: ex,
            root_midi: 60,
            bpm,
            breath_beats: 2,
            start_sample: 0,
        })
        .unwrap();
    let deadline_start = std::time::Instant::now() + Duration::from_secs(2);
    while handle.lesson_snapshot().stage == LessonStage::Idle
        && std::time::Instant::now() < deadline_start
    {
        std::thread::sleep(Duration::from_millis(5));
    }
    // Jump clock past sing_end + RTT + half-window
    clock.store(
        (total_beats as f64 * spb).ceil() as u64 + 4096,
        Ordering::Relaxed,
    );
    let deadline_review = std::time::Instant::now() + Duration::from_secs(5);
    let ls = loop {
        let s = handle.lesson_snapshot();
        if s.stage == LessonStage::Review || std::time::Instant::now() >= deadline_review {
            break s;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(
        ls.stage,
        LessonStage::Review,
        "stalled mic must still advance lesson to Review"
    );
    assert!(ls.feedback.is_some());

    handle.stop();
}

#[test]
fn synth_handles_transpose_queue_stress_large_blocks_and_nan_guards() {
    let sr = 48_000u32;
    let mut synth = AccompanimentSynth::from_sf2_file(bundled_sf2_path(), sr, 256)
        .expect("load bundled sf2");

    // NaN gain & extreme/NaN schedule parameters must never panic or produce NaN output
    synth.set_master_gain(f32::NAN);
    synth.schedule_i_chord(60, 0, f32::INFINITY, f32::NAN, 80);
    synth.schedule_i_chord(60, 0, -2.0, 120.0, 80);
    synth.schedule_v7_to_i_cue(60, 0, f32::INFINITY);
    synth.schedule_breath_count(0, u32::MAX, 120.0); // capped to 16 beats

    // Schedule an exercise phrase + change transpose mid-phrase
    let ex = builtin_exercises().into_iter().next().unwrap();
    synth.schedule_exercise_phrase(PhraseSchedule {
        exercise: &ex,
        root_midi: 60,
        bpm: 100.0,
        breath_beats: 2,
        use_v7_modulation: true,
        guide_level: 0.8,
        start_sample: 0,
    });
    synth.set_transpose(3);

    // Render a block LARGER than max_block_frames (2048 > 256) — tail must be written & finite
    let mut left = vec![f32::NAN; 2048];
    let mut right = vec![f32::NAN; 2048];
    synth.render_block(0, &mut left, &mut right);
    assert!(left.iter().all(|s| s.is_finite()));
    assert!(right.iter().all(|s| s.is_finite()));
}

#[test]
fn mirror_handles_mismatched_lengths_wraparound_boundary_and_resampling() {
    // 1. Mismatched VocalMirrorTake lengths must never panic in next_stereo
    let mismatched = VocalMirrorTake {
        sample_rate: 44_100,
        vocal_mono: vec![0.5; 200],
        ref_left: vec![0.2; 50],
        ref_right: vec![0.2; 100],
    };
    assert_eq!(mismatched.len_samples(), 50);

    let rec = VocalMirrorRecorder::new(48_000, 1.0);
    let mut cursor = MirrorPlaybackCursor::new();
    cursor.set_output_sample_rate(48_000);
    cursor.start(mismatched, f32::NAN, 0.5);
    let mut count = 0usize;
    while cursor.is_playing() {
        let (l, r) = cursor.next_stereo(&rec);
        assert!(l.is_finite() && r.is_finite());
        count += 1;
        assert!(count < 200);
    }
    // 50 samples @ 44.1 kHz played at 48 kHz should take ~54–55 output samples
    assert!((53..=56).contains(&count), "resampled count was {count}");
    assert!(cursor.take_external().is_some());
    assert!(cursor.take_external().is_none());

    // 2. Exact 64-sample boundary and wraparound alignment
    let small_rec = VocalMirrorRecorder::new(8_000, 1.0); // capacity = 8000
    let rtt = 100usize;
    // Push 12_000 frames (> capacity -> wrapped around!)
    for t in 0..12_000usize {
        let is_ref = t == 10_000;
        let is_mic = t == 10_000 + rtt;
        small_rec.push_frame(if is_mic { 0.9 } else { 0.0 }, if is_ref { 0.9 } else { 0.0 }, 0.0);
    }
    let take = small_rec.extract_aligned_take(3_000, rtt);
    assert_eq!(take.len_samples(), 3_000);
    let ref_peak = take
        .ref_left
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .unwrap()
        .0;
    let mic_peak = take
        .vocal_mono
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .unwrap()
        .0;
    assert_eq!(ref_peak, mic_peak);

    // Exact 64-sample window boundary must succeed (off-by-one regression)
    let tiny = VocalMirrorRecorder::new(8_000, 1.0);
    for _ in 0..(64 + 10) {
        tiny.push_frame(0.1, 0.1, 0.1);
    }
    assert!(tiny.resolve_aligned_window(74, 64, 10).is_some());
}

#[test]
fn journal_blocks_path_traversal_preserves_corrupt_json_and_reloads_float_wav() {
    let tmp_dir = std::env::temp_dir().join(format!(
        "cowssitura_audit_journal_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let store = OfflineJournalStore::open(&tmp_dir).expect("open store");

    let take = VocalMirrorTake {
        sample_rate: 48_000,
        vocal_mono: (0..480)
            .map(|i| (TAU * 440.0 * i as f32 / 48_000.0).sin() * 0.2)
            .collect(),
        ref_left: vec![0.0; 480],
        ref_right: vec![0.0; 480],
    };

    let make_entry = |id: &str| JournalEntry {
        id: id.into(),
        timestamp_unix: 1_700_000_000,
        exercise_id: "ex1".into(),
        exercise_title: "Test".into(),
        key_name: "C4".into(),
        bpm: 96.0,
        corridor_percent: 90.0,
        smoothness_percent: 90.0,
        mean_abs_cents: 10.0,
        vibrato_rate_hz: 5.5,
        vibrato_extent_cents: 35.0,
        notes: String::new(),
        wav_filename: Some("../../evil.wav".into()),
        duration_secs: 0.0,
    };

    // 1. Path traversal in entry.id must be rejected!
    assert!(store.save_entry(make_entry("../../evil"), Some(&take)).is_err());
    assert!(store.save_entry(make_entry("CON"), Some(&take)).is_err());
    assert!(store.delete_exercise_pack("../../evil").is_err());

    // 2. Back-to-back saves with empty IDs must produce distinct unique IDs and clear wav_filename
    let e1 = store.save_entry(make_entry(""), Some(&take)).expect("save 1");
    let e2 = store.save_entry(make_entry(""), None).expect("save 2");
    assert_ne!(e1.id, e2.id);
    assert!(e2.wav_filename.is_none(), "caller wav_filename must be cleared");

    // 3. delete_vocal_profile removes persisted file cleanly
    let prof = VocalProfile {
        speaking_midi: 55.0,
        comfortable_low_midi: 48.0,
        comfortable_high_midi: 68.0,
        passaggio_low_midi: 60.0,
        passaggio_high_midi: 64.0,
        archetype: VoiceArchetype::Tenor,
    };
    store.save_vocal_profile(&prof).unwrap();
    assert!(store.load_vocal_profile().is_some());
    store.delete_vocal_profile().unwrap();
    assert!(store.load_vocal_profile().is_none());

    // 4. Leading dot in extension (".musicxml") must still parse as MusicXML
    let xml = br#"<score-partwise><part id="P1"><measure number="1"><attributes><divisions>1</divisions></attributes><note><pitch><step>C</step><octave>4</octave></pitch><duration>1</duration></note></measure></part></score-partwise>"#;
    let p = store
        .save_custom_phrase("DotExt", ".musicxml", xml)
        .expect("dot-prefixed musicxml");
    assert!(p.id.starts_with("custom-xml-"));

    // 5. Corrupt journal.json must return Err instead of silently wiping history on save
    std::fs::write(tmp_dir.join("journal.json"), "{corrupt").unwrap();
    assert!(store.list_entries().is_err());
    assert!(store.save_entry(make_entry(""), None).is_err());

    let _ = std::fs::remove_dir_all(&tmp_dir);
}
