//! Regression tests for every critical, high, and medium dsp-core audit fix.

use std::f32::consts::TAU;

use dsp_core::calibration::{
    calibrate_noise_floor, estimate_round_trip_latency, generate_latency_chirp,
};
use dsp_core::drone::{DroneConfig, DroneSynth, DroneVoicing};
use dsp_core::dynamics::{DynamicsConfig, PitchVolumeCoupler};
use dsp_core::exercise::{
    builtin_exercises, evaluate_phrase, generate_chromatic_plan, parse_and_validate_exercise_pack,
    PhrasePoint,
};
use dsp_core::inspector::{
    clarity_to_relative_hnr_db, estimate_lpc_formants, SpectrogramExtractor,
};
use dsp_core::midi_looper::parse_smf_bytes;
use dsp_core::mpm::{MpmConfig, MpmDetector};
use dsp_core::musicxml::parse_musicxml_bytes;
use dsp_core::onset::{OnsetConfig, OnsetTracker};
use dsp_core::profiler::{estimate_passaggio, VocalProfile, VoiceArchetype};
use dsp_core::reverb::{ComfortReverb, ComfortReverbParams};
use dsp_core::vibrato::{VibratoConfig, VibratoTracker};
use dsp_core::{cents_diff, compute_rms, hz_to_midi, midi_to_hz, rms_to_dbfs, MPM_WINDOW_SIZE};

#[test]
fn lib_helpers_reject_nan_and_inf() {
    assert_eq!(hz_to_midi(f32::NAN), 0.0);
    assert_eq!(hz_to_midi(f32::INFINITY), 0.0);
    assert_eq!(midi_to_hz(f32::NAN), 0.0);
    assert_eq!(cents_diff(f32::NAN, 440.0), 0.0);
    assert_eq!(cents_diff(440.0, f32::INFINITY), 0.0);
    assert_eq!(rms_to_dbfs(f32::NAN), -120.0);
    assert_eq!(rms_to_dbfs(f32::INFINITY), -120.0);
    let rms = compute_rms(&[0.5, f32::NAN, f32::INFINITY, -0.5]);
    assert!(rms.is_finite() && rms > 0.0);
}

#[test]
fn profiler_narrow_range_and_nan_never_panic() {
    let (_, lo, hi) = estimate_passaggio(60.0, 60.0, 62.0);
    assert!(lo.is_finite() && hi.is_finite() && lo <= 62.0 && hi >= lo);

    let (_, lo_nan, hi_nan) = estimate_passaggio(f32::NAN, f32::NAN, f32::INFINITY);
    assert!(lo_nan.is_finite() && hi_nan.is_finite());

    let mut profile = VocalProfile {
        speaking_midi: 60.0,
        comfortable_low_midi: 70.0, // inverted intentionally
        comfortable_high_midi: 55.0,
        passaggio_low_midi: 60.0,
        passaggio_high_midi: 64.0,
        archetype: VoiceArchetype::Tenor,
    };
    profile.set_passaggio_zone(f32::NAN, f32::NAN);
    assert!(profile.passaggio_low_midi.is_finite());
    assert!(profile.passaggio_high_midi.is_finite());
    assert!(profile.passaggio_high_midi >= profile.passaggio_low_midi + 1.0);
}

#[test]
fn mpm_handles_short_slices_nan_samples_and_broadband_noise_safely() {
    let mut mpm = MpmDetector::new(MpmConfig {
        sample_rate: f32::NAN,
        min_hz: -10.0,
        max_hz: f32::INFINITY,
        ..Default::default()
    });
    mpm.set_noise_gate_dbfs(f32::NAN);
    mpm.set_clarity_threshold(f32::NAN);

    // Short slice must not panic in debug or release
    let short = mpm.analyze(&[0.1; 128]);
    assert!(!short.is_voiced);

    // NaN samples must not bypass noise gate or produce NaN outputs
    let mut nan_buf = vec![0.3_f32; MPM_WINDOW_SIZE];
    nan_buf[17] = f32::NAN;
    let frame = mpm.analyze(&nan_buf);
    assert!(frame.rms.is_finite() && frame.rms_dbfs.is_finite());

    // Alternating high-frequency signal producing maximum possible NSDF lobes
    let mut alt = vec![0.0_f32; MPM_WINDOW_SIZE];
    let mut state: u32 = 0x1234_5678;
    for s in &mut alt {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        *s = ((state >> 16) as f32 / 32768.0 - 1.0) * 0.5;
    }
    let noise_frame = mpm.analyze(&alt);
    assert!(!noise_frame.is_voiced);
}

#[test]
fn reverb_sanitizes_nan_inf_inputs_and_params() {
    let mut rev = ComfortReverb::new(
        f32::NAN,
        ComfortReverbParams {
            room_size: f32::NAN,
            damping: f32::INFINITY,
            wet_gain: f32::NEG_INFINITY,
            width: f32::NAN,
        },
    );
    let (l0, r0) = rev.process_mono_to_stereo(f32::NAN);
    assert!(l0.is_finite() && r0.is_finite());
    let (l1, r1) = rev.process_mono_to_stereo(f32::INFINITY);
    assert!(l1.is_finite() && r1.is_finite());
    for _ in 0..4000 {
        let (l, r) = rev.process_mono_to_stereo(0.1);
        assert!(l.is_finite() && r.is_finite());
    }
}

#[test]
fn onset_tracker_does_not_double_push_attack_and_ignores_nan_and_low_clarity() {
    let sr = 48_000.0;
    let mut tracker = OnsetTracker::new(OnsetConfig {
        sample_rate: sr,
        ..Default::default()
    });
    // Start onset at t=0 with MIDI 59.0 (flat attack)
    let st0 = tracker.process(0, 0.92, Some(59.0), Some(0));
    assert!(st0.onset_event.is_some());
    // Push NaN & low clarity frames during attack/grace — should be ignored
    let _ = tracker.process(256, 0.92, Some(f32::NAN), None);
    let _ = tracker.process(512, 0.30, Some(90.0), None); // below release threshold
    // Push settled pitch at 60.0 after grace window (100ms = 4800 samples)
    let mut scoop = None;
    for step in 20..40 {
        let t = step * 256;
        let s = tracker.process(t, 0.93, Some(60.0), None);
        if s.scoop_measurement.is_some() {
            scoop = s.scoop_measurement;
        }
    }
    let sc = scoop.expect("should emit scoop measurement");
    assert!((sc.scoop_cents - 100.0).abs() < 5.0, "scoop was {}", sc.scoop_cents);
}

#[test]
fn vibrato_tracker_handles_inf_config_nan_and_jitter() {
    let mut vt = VibratoTracker::new(VibratoConfig {
        frame_rate_hz: f32::INFINITY,
        center_window_ms: f32::NAN,
        ..Default::default()
    });
    // Push NaN without poisoning state
    let s_nan = vt.push(Some(f32::NAN));
    assert!(s_nan.center_midi.is_none());

    // Push realistic 5.8 Hz ±38 cents vibrato WITH ±2 cents pitch jitter
    let mut vt2 = VibratoTracker::new(VibratoConfig::default());
    let fr = VibratoConfig::default().frame_rate_hz;
    let mut detected = false;
    for i in 0..140 {
        let t = i as f32 / fr;
        let vib = 0.38 * (TAU * 5.8 * t).sin();
        let jitter = if i % 2 == 0 { 0.02 } else { -0.02 };
        let st = vt2.push(Some(69.0 + vib + jitter));
        if st.is_vibrato_active {
            detected = true;
            assert!((st.rate_hz - 5.8).abs() < 0.8, "rate_hz={}", st.rate_hz);
        }
    }
    assert!(detected, "healthy vibrato with ±2c jitter must be detected");
}

#[test]
fn dynamics_coupler_only_smooths_voiced_finite_frames() {
    let mut c = PitchVolumeCoupler::new(DynamicsConfig::default());
    // Push many silent/unvoiced frames at -120 dBFS
    for _ in 0..100 {
        let _ = c.push(None, -120.0);
        let _ = c.push(Some(f32::NAN), -20.0);
        let _ = c.push(Some(60.0), f32::NAN);
    }
    // Now push flat constant volume across ascending notes
    let mut last = c.metrics();
    for i in 0..30 {
        last = c.push(Some(60.0 + i as f32 * 0.25), -20.0);
    }
    assert!(!last.yelling_reflex_flagged);
    assert!(last.db_per_semitone.abs() < 0.1);
}

#[test]
fn chromatic_plan_never_exceeds_high_bound_on_narrow_range() {
    let octave_ex = builtin_exercises()
        .into_iter()
        .find(|e| e.id == "voc-octave-gug")
        .expect("octave exercise");
    let narrow_profile = VocalProfile {
        speaking_midi: 60.0,
        comfortable_low_midi: 58.0,
        comfortable_high_midi: 65.0, // only 7 semitones (< 12 semitone octave exercise)
        passaggio_low_midi: 61.0,
        passaggio_high_midi: 64.0,
        archetype: VoiceArchetype::Tenor,
    };
    let plan = generate_chromatic_plan(&octave_ex, &narrow_profile);
    assert!(!plan.is_empty());
    let (_, seg_hi) = octave_ex.semitone_bounds();
    for step in &plan {
        assert!(
            step.root_midi as f32 + seg_hi <= narrow_profile.comfortable_high_midi,
            "step root {} + seg_hi {} exceeded high bound {}",
            step.root_midi,
            seg_hi,
            narrow_profile.comfortable_high_midi
        );
    }
}

#[test]
fn exercise_pack_validator_rejects_invalid_start_beat_and_target_boundary_prefers_next() {
    let bad_json = r#"{
      "schema_version": 1,
      "name": "Bad Start Beat",
      "exercises": [{
        "id": "x",
        "title": "Test",
        "category": "ChromaticVocalise",
        "phonetic_prompt": "Ah",
        "coaching_tip": "Tip",
        "default_bpm": 90,
        "context_beats": 2,
        "default_breath_beats": 2,
        "sing_beats": 4,
        "corridor_cents": 40,
        "chord_quality": "Major",
        "guide_melody_default": true,
        "blind_mode_default": false,
        "segments": [{"start_beat": -1.0, "duration_beats": 2.0, "start_semitone": 0.0, "end_semitone": 0.0, "label": "1"}]
      }]
    }"#;
    assert!(parse_and_validate_exercise_pack(bad_json).is_err());

    // Target boundary at beat 3.0 in Dominant 7th Ear Lock (0..3 root, 3..6 maj 3rd) should return maj 3rd (64)
    let ex = builtin_exercises()
        .into_iter()
        .find(|e| e.id == "ear-dom7-resolve")
        .expect("ear-dom7-resolve");
    assert_eq!(ex.target_midi_at_beat(60, 3.0), Some(64.0));

    // evaluate_phrase ignores NaN points
    let fb = evaluate_phrase(
        &ex,
        60,
        &[PhrasePoint {
            beat: 1.0,
            raw_midi: Some(f32::NAN),
            center_midi: Some(f32::NAN),
            clarity: 0.9,
            rms_dbfs: -20.0,
            in_grace_window: false,
            is_vibrato_active: true,
            vibrato_rate_hz: f32::NAN,
            vibrato_extent_cents: f32::NAN,
        }],
        false,
        None,
    );
    assert!(fb.corridor_percent.is_finite() && fb.mean_abs_cents.is_finite());
}

#[test]
fn musicxml_handles_backup_forward_and_decimal_alter() {
    let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise>
  <work><work-title>Rock &amp; Roll</work-title></work>
  <part id="P1">
    <measure number="1">
      <attributes>
        <divisions>2</divisions>
        <time><beats>6</beats><beat-type>8</beat-type></time>
      </attributes>
      <sound tempo="NaN"/>
      <note><pitch><step>F</step><alter>1.0</alter><octave>4</octave></pitch><duration>2</duration><voice>1</voice></note>
      <forward><duration>4</duration></forward>
      <backup><duration>6</duration></backup>
      <note><pitch><step>C</step><octave>3</octave></pitch><duration>6</duration><voice>2</voice></note>
    </measure>
    <measure number="2">
      <note><pitch><step>G</step><octave>4</octave></pitch><duration>2</duration><voice>1</voice></note>
    </measure>
  </part>
</score-partwise>"#;

    let phrase = parse_musicxml_bytes(xml, "Fallback".into()).expect("parse musicxml");
    assert_eq!(phrase.title, "Rock & Roll");
    assert!(phrase.default_bpm.is_finite());
    assert_eq!(phrase.beats_per_bar, 3); // 6/8 = 3 quarter-note beats
    assert_eq!(phrase.notes.len(), 2);
    assert_eq!(phrase.notes[0].midi_note, 66); // F#4 via decimal <alter>1.0</alter>
    assert!((phrase.notes[1].start_beat - 3.0).abs() < 0.01); // measure 2 starts at beat 3, not rewound by <backup>
}

#[test]
fn smf_parser_handles_channel_separation_chords_compound_meter_and_malformed_vlq() {
    // Build Format 0 MIDI with 6/8 time sig, channel 0 chord (C4 + G4), and channel 1 note-off on C4
    let mut track = Vec::new();
    // 6/8 time signature: FF 58 04 06 03 18 08
    track.extend_from_slice(&[0x00, 0xFF, 0x58, 0x04, 0x06, 0x03, 0x18, 0x08]);
    // t=0: NoteOn ch0 C4 (60), G4 (67)
    track.extend_from_slice(&[0x00, 0x90, 60, 100, 0x00, 0x90, 67, 100]);
    // t=240: NoteOff ch1 G4 (wrong channel — must NOT end ch0 G4!)
    track.extend_from_slice(&[0x81, 0x70, 0x81, 67, 0]);
    // t=480: NoteOff ch0 C4 and G4
    track.extend_from_slice(&[0x81, 0x70, 0x80, 60, 0, 0x00, 0x80, 67, 0]);
    // End of track
    track.extend_from_slice(&[0x00, 0xFF, 0x2F, 0x00]);

    let mut smf = Vec::new();
    smf.extend_from_slice(b"MThd");
    smf.extend_from_slice(&6u32.to_be_bytes());
    smf.extend_from_slice(&0u16.to_be_bytes()); // format 0
    smf.extend_from_slice(&1u16.to_be_bytes()); // 1 track
    smf.extend_from_slice(&480u16.to_be_bytes()); // tpq = 480
    smf.extend_from_slice(b"MTrk");
    smf.extend_from_slice(&(track.len() as u32).to_be_bytes());
    smf.extend_from_slice(&track);

    let phrase = parse_smf_bytes(&smf, "Chord Test".into()).expect("parse smf");
    assert_eq!(phrase.beats_per_bar, 3); // 6/8 -> 3 quarter-note beats
    assert_eq!(phrase.notes.len(), 1); // monophonic skyline kept top note G4
    assert_eq!(phrase.notes[0].midi_note, 67);
    assert!((phrase.notes[0].duration_beats - 1.0).abs() < 0.02); // ch1 NoteOff ignored!

    // Malformed header length overflow must return Err cleanly, never panic
    let mut bad = b"MThd".to_vec();
    bad.extend_from_slice(&u32::MAX.to_be_bytes());
    bad.extend_from_slice(&[0; 10]);
    assert!(parse_smf_bytes(&bad, "Bad".into()).is_err());
}

#[test]
fn inspector_and_drone_and_calibration_edge_cases() {
    // HNR NaN safety
    assert_eq!(clarity_to_relative_hnr_db(f32::NAN), 0.0);

    // LPC blocks NaN f0 and accurately detects back vowel "oo /u/" (F1=330, F2=820)
    let sr = 48_000.0_f32;
    let n = MPM_WINDOW_SIZE;
    let mut oo = vec![0.0_f32; n];
    let f0 = 140.0_f32;
    for (i, s) in oo.iter_mut().enumerate() {
        let t = i as f32 / sr;
        let mut acc = 0.0_f32;
        for h in 1..=22 {
            let f = f0 * h as f32;
            let g1 = 1.0 / (1.0 + ((f - 330.0) / 55.0).powi(2));
            let g2 = 0.7 / (1.0 + ((f - 820.0) / 75.0).powi(2));
            acc += (g1 + g2) * (TAU * f * t).sin();
        }
        *s = acc * 0.1;
    }
    assert!(estimate_lpc_formants(&oo, sr, f32::NAN).is_none());
    let est = estimate_lpc_formants(&oo, sr, f0).expect("oo formants");
    assert!(est.f1_hz < 520.0, "expected low F1 for /u/, got {}", est.f1_hz);
    assert!((est.f2_hz - 820.0).abs() < 220.0, "expected F2 ~820 for /u/, got {}", est.f2_hz);

    // Spectrogram zero-alloc & NaN sample_rate guard
    let mut spec = SpectrogramExtractor::new();
    let bins_nan = spec.analyze(&oo, f32::NAN);
    assert!(bins_nan.iter().all(|&b| b == 0));

    // Drone NaN gain guard & smooth Tanpura pluck (no large single-sample discontinuity)
    let mut drone = DroneSynth::new(sr);
    drone.set_config(DroneConfig {
        enabled: true,
        root_midi: 48,
        voicing: DroneVoicing::Tanpura,
        gain: f32::NAN,
    });
    let mut prev_l = 0.0_f32;
    let mut max_step = 0.0_f32;
    for _ in 0..(sr as usize * 2) {
        let (l, r) = drone.next_stereo();
        assert!(l.is_finite() && r.is_finite());
        max_step = max_step.max((l - prev_l).abs());
        prev_l = l;
    }
    assert!(max_step < 0.08, "unexpected Tanpura pluck click step={max_step}");

    // Calibration NaN / zero sample_rate guards
    let nf = calibrate_noise_floor(&[f32::NAN, -55.0, -54.0, f32::INFINITY]);
    assert!(nf.recommended_gate_dbfs.is_finite());
    let chirp = generate_latency_chirp(0.0, -5.0, f32::NAN);
    assert!(chirp.iter().all(|s| s.is_finite()));
    let lat = estimate_round_trip_latency(&chirp, &chirp, f32::NAN, 250.0);
    assert!(!lat.locked && lat.rtt_ms.is_finite());
}
