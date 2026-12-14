//! Deterministic unit tests for Phase 3 (MIDI SMF parser + bar loop slicing,
//! `< 350 Hz` LPC vowel formant estimator, HNR proxy, and cent histogram).

use std::f32::consts::TAU;

use dsp_core::inspector::{
    clarity_to_relative_hnr_db, estimate_lpc_formants, CentHistogram, LPC_MAX_F0_HZ,
};
use dsp_core::midi_looper::{builtin_melody_phrases, parse_smf_bytes};
use dsp_core::{DEFAULT_SAMPLE_RATE, MPM_WINDOW_SIZE};

/// Synthesize a deterministic formant-shaped vowel via a two-resonator impulse train.
fn synth_formant_vowel(
    sample_rate: f32,
    len: usize,
    f0_hz: f32,
    f1_hz: f32,
    f2_hz: f32,
) -> Vec<f32> {
    let mut out = vec![0.0_f32; len];
    let period = (sample_rate / f0_hz).round() as usize;

    // Two cascaded biquad resonators modeling vocal tract formants F1 and F2
    let make_res = |fc: f32, bw: f32| -> (f64, f64) {
        let r = (-std::f64::consts::PI * bw as f64 / sample_rate as f64).exp();
        let a1 = -2.0 * r * (TAU as f64 * fc as f64 / sample_rate as f64).cos();
        let a2 = r * r;
        (a1, a2)
    };
    let (a1_1, a2_1) = make_res(f1_hz, 70.0);
    let (a1_2, a2_2) = make_res(f2_hz, 110.0);

    let (mut y1_1, mut y2_1) = (0.0_f64, 0.0_f64);
    let (mut y1_2, mut y2_2) = (0.0_f64, 0.0_f64);

    for (i, slot) in out.iter_mut().enumerate() {
        let exc = if i % period == 0 { 1.0_f64 } else { 0.0_f64 };
        let s1 = exc - a1_1 * y1_1 - a2_1 * y2_1;
        y2_1 = y1_1;
        y1_1 = s1;

        let s2 = s1 - a1_2 * y1_2 - a2_2 * y2_2;
        y2_2 = y1_2;
        y1_2 = s2;

        *slot = s2 as f32;
    }

    // Normalize
    let peak = out.iter().map(|s| s.abs()).fold(1.0e-6_f32, f32::max);
    for s in &mut out {
        *s = (*s / peak) * 0.5;
    }
    out
}

#[test]
fn lpc_estimates_ah_and_ee_formants_under_350hz_and_blocks_above_350hz() {
    let sr = DEFAULT_SAMPLE_RATE;

    // 1. /a/ ("ah") at f0 = 150 Hz: F1 ~ 730 Hz, F2 ~ 1180 Hz
    let ah = synth_formant_vowel(sr, MPM_WINDOW_SIZE, 150.0, 730.0, 1180.0);
    let est_ah = estimate_lpc_formants(&ah, sr, 150.0).expect("LPC must resolve /a/ at 150 Hz");
    assert!(
        (est_ah.f1_hz - 730.0).abs() < 110.0,
        "Expected F1 ~ 730 Hz, got {:.1} Hz",
        est_ah.f1_hz
    );
    assert!(
        (est_ah.f2_hz - 1180.0).abs() < 160.0,
        "Expected F2 ~ 1180 Hz, got {:.1} Hz",
        est_ah.f2_hz
    );

    // 2. /i/ ("ee") at f0 = 190 Hz: F1 ~ 300 Hz, F2 ~ 2250 Hz
    let ee = synth_formant_vowel(sr, MPM_WINDOW_SIZE, 190.0, 300.0, 2250.0);
    let est_ee = estimate_lpc_formants(&ee, sr, 190.0).expect("LPC must resolve /i/ at 190 Hz");
    assert!(
        est_ee.f1_hz < 450.0 && est_ee.f2_hz > 1900.0,
        "Expected /i/ formants (low F1, high F2), got F1={:.1}, F2={:.1}",
        est_ee.f1_hz,
        est_ee.f2_hz
    );
    assert_eq!(est_ee.nearest_vowel, "ee /i/");

    // 3. Strict physics guardrail: f0 >= 350 Hz MUST return None
    assert!(estimate_lpc_formants(&ah, sr, LPC_MAX_F0_HZ).is_none());
    assert!(estimate_lpc_formants(&ah, sr, 520.0).is_none());
}

#[test]
fn cent_histogram_and_hnr_proxy_behave_accurately() {
    let mut hist = CentHistogram::default();
    for &c in &[-12.0, -8.0, -10.0, -9.0, -11.0] {
        hist.push(c);
    }
    assert!((hist.mean_bias_cents() - (-10.0)).abs() < 0.01);
    assert!(hist.bins()[4] >= 4, "Expected samples centered in -10c bucket");

    assert!(clarity_to_relative_hnr_db(0.95) > clarity_to_relative_hnr_db(0.85));
}

#[test]
fn smf_parser_and_bar_loop_slicing_work_deterministically() {
    // Construct a minimal valid Format-0 SMF (480 tpq, 100 BPM, C4 quarter + E4 quarter + G4 half)
    let mut track = Vec::new();
    // Tempo meta: 600,000 us/quarter = 100 BPM
    track.extend_from_slice(&[0x00, 0xFF, 0x51, 0x03, 0x09, 0x27, 0xC0]);
    // C4 (60) note on @ 0, off @ 480 (VLQ 0x83 0x60)
    track.extend_from_slice(&[0x00, 0x90, 60, 90, 0x83, 0x60, 0x80, 60, 0]);
    // E4 (64) note on @ 480, off @ 960
    track.extend_from_slice(&[0x00, 0x90, 64, 90, 0x83, 0x60, 0x80, 64, 0]);
    // G4 (67) note on @ 960, off @ 1920 (960 ticks = VLQ 0x87 0x40)
    track.extend_from_slice(&[0x00, 0x90, 67, 90, 0x87, 0x40, 0x80, 67, 0]);
    // End of track
    track.extend_from_slice(&[0x00, 0xFF, 0x2F, 0x00]);

    let mut smf = Vec::new();
    smf.extend_from_slice(b"MThd");
    smf.extend_from_slice(&6u32.to_be_bytes());
    smf.extend_from_slice(&0u16.to_be_bytes()); // Format 0
    smf.extend_from_slice(&1u16.to_be_bytes()); // 1 track
    smf.extend_from_slice(&480u16.to_be_bytes()); // 480 tpq
    smf.extend_from_slice(b"MTrk");
    smf.extend_from_slice(&(track.len() as u32).to_be_bytes());
    smf.extend_from_slice(&track);

    let parsed = parse_smf_bytes(&smf, "Test SMF".into()).expect("SMF must parse cleanly");
    assert_eq!(parsed.notes.len(), 3);
    assert!((parsed.default_bpm - 100.0).abs() < 0.5);
    assert_eq!(parsed.notes[0].midi_note, 60);
    assert_eq!(parsed.notes[1].midi_note, 64);
    assert_eq!(parsed.notes[2].midi_note, 67);

    // Verify 2-bar loop slicing on built-in 4-bar phrase
    let phrases = builtin_melody_phrases();
    let (spec, root) = phrases[0].slice_to_exercise(2, 3, -2);
    assert_eq!(spec.sing_beats, 8.0); // 2 bars * 4 beats
    assert_eq!(root, 58); // C4 (60) - 2 = Bb3 (58)
    assert!(!spec.segments.is_empty());
    assert!(spec.segments.iter().all(|s| s.start_beat >= 0.0 && s.start_beat < 8.0));
}

#[test]
fn smf_parser_assigns_unique_ids_and_respects_time_signature() {
    use dsp_core::midi_looper::parse_smf_bytes;

    // Minimal Format 0 SMF with 3/4 time signature (FF 58 04 03 02 18 08) and 1 note (C4)
    let smf_a: Vec<u8> = vec![
        b'M', b'T', b'h', b'd', 0, 0, 0, 6, 0, 0, 0, 1, 0, 96,
        b'M', b'T', b'r', b'k', 0, 0, 0, 20,
        0x00, 0xFF, 0x58, 0x04, 0x03, 0x02, 0x18, 0x08, // 3/4 time
        0x00, 0x90, 60, 100, // NoteOn C4
        0x60, 0x80, 60, 0,   // NoteOff C4
        0x00, 0xFF, 0x2F, 0x00, // End of track
    ];
    // Same note count (1 note), different pitch (D4)
    let mut smf_b = smf_a.clone();
    smf_b[32] = 62;
    smf_b[36] = 62;

    let p_a = parse_smf_bytes(&smf_a, "Waltz A".into()).expect("parse smf_a");
    let p_b = parse_smf_bytes(&smf_b, "Waltz B".into()).expect("parse smf_b");

    assert_eq!(p_a.beats_per_bar, 3);
    assert_ne!(p_a.id, p_b.id, "Distinct MIDI files must get distinct IDs");
}

#[test]
fn timing_stats_tracks_mean_and_filters_outliers() {
    use dsp_core::inspector::TimingStats;

    let mut stats = TimingStats::default();
    stats.push(-20.0);
    stats.push(30.0);
    stats.push(10.0);
    stats.push(500.0); // outlier > 350 ms ignored

    assert_eq!(stats.count(), 3);
    assert_eq!(stats.last_ms(), Some(10.0));
    assert!((stats.mean_ms() - (20.0 / 3.0)).abs() < 0.01);

    stats.reset();
    assert_eq!(stats.count(), 0);
    assert_eq!(stats.last_ms(), None);
}

#[test]
fn drone_synth_produces_finite_stereo_for_all_voicings() {
    use dsp_core::drone::{DroneConfig, DroneSynth, DroneVoicing};

    let mut synth = DroneSynth::new(48_000.0);
    for voicing in [
        DroneVoicing::WarmFifth,
        DroneVoicing::Tanpura,
        DroneVoicing::OctaveRoot,
    ] {
        synth.set_config(DroneConfig {
            enabled: true,
            root_midi: 48,
            voicing,
            gain: 0.6,
        });
        let mut energy = 0.0_f64;
        for _ in 0..8000 {
            let (l, r) = synth.next_stereo();
            assert!(l.is_finite() && r.is_finite());
            assert!(l.abs() <= 1.0 && r.abs() <= 1.0);
            energy += (l * l + r * r) as f64;
        }
        assert!(energy > 0.1, "Drone voicing {voicing:?} should produce audio");
    }

    synth.set_config(DroneConfig {
        enabled: false,
        ..Default::default()
    });
    for _ in 0..10_000 {
        let _ = synth.next_stereo();
    }
    assert!(!synth.is_active());
}

#[test]
fn musicxml_parser_extracts_melody_ties_and_time_signature() {
    use dsp_core::musicxml::parse_musicxml_bytes;

    let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1">
  <work><work-title>Aria Test</work-title></work>
  <part-list>
    <score-part id="P1"><part-name>Vocal</part-name></score-part>
  </part-list>
  <part id="P1">
    <measure number="1">
      <attributes>
        <divisions>2</divisions>
        <time><beats>3</beats><beat-type>4</beat-type></time>
      </attributes>
      <sound tempo="80"/>
      <note>
        <pitch><step>C</step><octave>4</octave></pitch>
        <duration>4</duration>
        <tie type="start"/>
      </note>
      <note>
        <pitch><step>C</step><octave>4</octave></pitch>
        <duration>2</duration>
        <tie type="stop"/>
      </note>
    </measure>
    <measure number="2">
      <note>
        <pitch><step>E</step><alter>-1</alter><octave>4</octave></pitch>
        <duration>2</duration>
      </note>
      <note>
        <chord/>
        <pitch><step>G</step><octave>4</octave></pitch>
        <duration>2</duration>
      </note>
      <note><rest/><duration>4</duration></note>
    </measure>
  </part>
</score-partwise>"#;

    let phrase = parse_musicxml_bytes(xml, "Fallback".into()).expect("parse musicxml");
    assert_eq!(phrase.title, "Aria Test");
    assert!(phrase.id.starts_with("custom-xml-"));
    assert_eq!(phrase.beats_per_bar, 3);
    assert!((phrase.default_bpm - 80.0).abs() < 0.1);
    assert_eq!(phrase.notes.len(), 2);
    assert_eq!(phrase.notes[0].midi_note, 60);
    assert!((phrase.notes[0].duration_beats - 3.0).abs() < 0.01); // tied 2 + 1 beats
    assert_eq!(phrase.notes[1].midi_note, 63); // Eb4
}

#[test]
fn exercise_pack_validator_accepts_valid_and_rejects_malformed_packs() {
    use dsp_core::exercise::{parse_and_validate_exercise_pack, sample_exercise_pack_json};

    let sample = sample_exercise_pack_json();
    let pack = parse_and_validate_exercise_pack(&sample).expect("sample pack must validate");
    assert_eq!(pack.exercises.len(), 2);
    assert!(pack.id.starts_with("pack-"));

    assert!(parse_and_validate_exercise_pack(r#"{"schema_version": 99, "name": "Bad", "exercises": []}"#).is_err());
    assert!(parse_and_validate_exercise_pack(r#"{"schema_version": 1, "name": "", "exercises": []}"#).is_err());
}

#[test]
fn spectrogram_extractor_detects_fundamental_and_singers_formant_peak() {
    use dsp_core::inspector::{SpectrogramExtractor, SPECTROGRAM_BINS, SPECTROGRAM_MAX_HZ};
    use dsp_core::{DEFAULT_SAMPLE_RATE, MPM_WINDOW_SIZE};

    let mut ext = SpectrogramExtractor::new();
    let mut sig = vec![0.0_f32; MPM_WINDOW_SIZE];
    for (i, slot) in sig.iter_mut().enumerate() {
        let t = i as f32 / DEFAULT_SAMPLE_RATE;
        *slot = 0.5 * (std::f32::consts::TAU * 220.0 * t).sin()
            + 0.35 * (std::f32::consts::TAU * 3000.0 * t).sin();
    }

    let bins = ext.analyze(&sig, DEFAULT_SAMPLE_RATE);
    let bin_220 = ((220.0 / SPECTROGRAM_MAX_HZ) * SPECTROGRAM_BINS as f32).floor() as usize;
    let bin_3000 = ((3000.0 / SPECTROGRAM_MAX_HZ) * SPECTROGRAM_BINS as f32).floor() as usize;
    assert!(bins[bin_220] > 180, "Expected strong 220 Hz peak, got {}", bins[bin_220]);
    assert!(bins[bin_3000] > 160, "Expected strong 3 kHz peak, got {}", bins[bin_3000]);
}
