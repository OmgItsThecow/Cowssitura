//! Deterministic synthetic-signal unit tests for `dsp-core`.
//!
//! Validates MPM pitch accuracy, octave-jump rejection, clarity/noise gating,
//! vibrato center separation, vowel onset & scoop tracking, pitch-volume coupling,
//! comfort reverb stability, calibration math, and vocal range profiling.

use std::f32::consts::TAU;

use dsp_core::calibration::{
    calibrate_noise_floor, estimate_round_trip_latency, evaluate_speaker_bleed,
    generate_latency_chirp,
};
use dsp_core::dynamics::{DynamicsConfig, PitchVolumeCoupler};
use dsp_core::mpm::{MpmConfig, MpmDetector};
use dsp_core::onset::{OnsetConfig, OnsetTracker};
use dsp_core::profiler::{RangeProfilerSession, VoiceArchetype};
use dsp_core::reverb::{ComfortReverb, ComfortReverbParams};
use dsp_core::vibrato::{VibratoConfig, VibratoTracker};
use dsp_core::{
    cents_diff, hz_to_midi, midi_to_hz, DEFAULT_SAMPLE_RATE, MPM_HOP_SIZE, MPM_WINDOW_SIZE,
};

/// Simple deterministic xorshift32 PRNG for reproducible synthetic noise tests.
struct Rng(u32);
impl Rng {
    fn new(seed: u32) -> Self {
        Self(seed.max(1))
    }
    fn next_f32(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        // Uniform in [-1.0, 1.0]
        ((x as f64 / u32::MAX as f64) * 2.0 - 1.0) as f32
    }
}

fn synth_harmonic_tone(
    sample_rate: f32,
    len: usize,
    freq_hz: f32,
    harmonics: &[(usize, f32)],
    noise_amp: f32,
    seed: u32,
) -> Vec<f32> {
    let mut rng = Rng::new(seed);
    let mut out = vec![0.0_f32; len];
    for (i, sample) in out.iter_mut().enumerate() {
        let t = i as f32 / sample_rate;
        let mut val = 0.0_f32;
        for &(h, amp) in harmonics {
            val += amp * (TAU * freq_hz * h as f32 * t).sin();
        }
        val += noise_amp * rng.next_f32();
        *sample = val;
    }
    out
}

#[test]
fn mpm_tracks_pure_and_harmonic_pitches_across_vocal_range() {
    let sr = DEFAULT_SAMPLE_RATE;
    let mut detector = MpmDetector::new(MpmConfig::default());

    let test_freqs = [
        73.42_f32, // D2 (Bass)
        110.0,     // A2 (Baritone)
        196.0,     // G3 (Tenor/Alto)
        261.6256,  // C4 (Middle C)
        440.0,     // A4
        880.0,     // A5 (Soprano)
        1046.5023, // C6 (High C)
    ];

    // Vocal-like harmonic spectrum (fundamental + strong harmonics 2..5)
    let harmonics = [(1, 0.40), (2, 0.35), (3, 0.20), (4, 0.12), (5, 0.06)];

    for &target_hz in &test_freqs {
        detector.reset();
        let sig = synth_harmonic_tone(sr, MPM_WINDOW_SIZE, target_hz, &harmonics, 0.005, 42);
        let frame = detector.analyze(&sig);

        assert!(
            frame.is_voiced,
            "Expected voiced detection at {target_hz} Hz, got clarity={}",
            frame.clarity
        );
        let measured = frame.frequency_hz.expect("frequency_hz must be Some");
        let err_cents = cents_diff(measured, target_hz).abs();
        assert!(
            err_cents < 2.5,
            "Target {target_hz} Hz -> measured {measured} Hz (error {err_cents:.2} cents, clarity {:.3})",
            frame.clarity
        );
    }
}

#[test]
fn mpm_rejects_octave_up_error_when_second_harmonic_dominates() {
    let sr = DEFAULT_SAMPLE_RATE;
    let mut detector = MpmDetector::new(MpmConfig::default());

    // Classic singing acoustics case (chest/belting vowel): 2nd harmonic is 2.2x louder than fundamental.
    let target_hz = 220.0_f32; // A3
    let harmonics = [(1, 0.25), (2, 0.55), (3, 0.30), (4, 0.15)];
    let sig = synth_harmonic_tone(sr, MPM_WINDOW_SIZE, target_hz, &harmonics, 0.003, 99);

    let frame = detector.analyze(&sig);
    assert!(frame.is_voiced, "Expected voiced detection");
    let measured = frame.frequency_hz.unwrap();
    let err_cents = cents_diff(measured, target_hz).abs();
    assert!(
        err_cents < 3.0,
        "Octave error! Expected ~{target_hz} Hz, got {measured} Hz ({err_cents:.2} cents)"
    );
}

#[test]
fn mpm_rejects_unvoiced_noise_and_silence() {
    let mut detector = MpmDetector::new(MpmConfig::default());

    // 1. Pure silence
    let silence = vec![0.0_f32; MPM_WINDOW_SIZE];
    let frame_sil = detector.analyze(&silence);
    assert!(!frame_sil.is_voiced);
    assert!(frame_sil.frequency_hz.is_none());

    // 2. Unvoiced broadband consonant noise ("s" / "sh" fricative at loud -18 dBFS)
    let mut rng = Rng::new(1337);
    let noise: Vec<f32> = (0..MPM_WINDOW_SIZE)
        .map(|_| rng.next_f32() * 0.2)
        .collect();
    let frame_noise = detector.analyze(&noise);
    assert!(
        !frame_noise.is_voiced,
        "Unvoiced noise must fail clarity gate (> 0.85), got clarity={:.3}",
        frame_noise.clarity
    );
    assert!(frame_noise.clarity < 0.5);
}

#[test]
fn vibrato_tracker_separates_center_pitch_from_healthy_vibrato() {
    let sr = DEFAULT_SAMPLE_RATE;
    let total_samples = (sr * 1.2) as usize; // 1.2 seconds of sustained vibrato
    let center_midi = 69.0_f32; // A4 = 440 Hz
    let vib_rate_hz = 5.8_f32;
    let vib_extent_cents = 50.0_f32; // ±50 cents (wide healthy operatic/studio vibrato)

    // Synthesize continuous FM-modulated vocal signal with harmonics
    let mut signal = vec![0.0_f32; total_samples];
    let mut phase = 0.0_f64;
    for (i, out) in signal.iter_mut().enumerate() {
        let t = i as f32 / sr;
        let inst_midi = center_midi + (vib_extent_cents / 100.0) * (TAU * vib_rate_hz * t).sin();
        let inst_hz = midi_to_hz(inst_midi) as f64;
        phase += std::f64::consts::TAU * inst_hz / sr as f64;
        *out = (0.45 * phase.sin() + 0.30 * (2.0 * phase).sin() + 0.15 * (3.0 * phase).sin())
            as f32;
    }

    let mut mpm = MpmDetector::new(MpmConfig::default());
    let mut vib = VibratoTracker::new(VibratoConfig::default());

    let mut settled_center_errors = Vec::new();
    let mut detected_rates = Vec::new();
    let mut detected_extents = Vec::new();

    let mut pos = 0usize;
    while pos + MPM_WINDOW_SIZE <= total_samples {
        let pf = mpm.analyze(&signal[pos..pos + MPM_WINDOW_SIZE]);
        let vs = vib.push(pf.midi);

        // After 0.55 s the vibrato window is fully populated
        let t_sec = pos as f32 / sr;
        if t_sec >= 0.55 {
            let c_midi = vs.center_midi.expect("center_midi must be present");
            settled_center_errors.push(((c_midi - center_midi) * 100.0).abs());
            if vs.is_vibrato_active {
                detected_rates.push(vs.rate_hz);
                detected_extents.push(vs.extent_cents);
            }
        }
        pos += MPM_HOP_SIZE;
    }

    assert!(!settled_center_errors.is_empty());
    let max_center_err = settled_center_errors
        .iter()
        .copied()
        .fold(0.0_f32, f32::max);
    // Raw pitch swings ±50 cents, yet perceived center pitch must stay tightly locked near 0 error!
    assert!(
        max_center_err < 12.0,
        "Vibrato center pitch wandered too far: max_err={max_center_err:.2} cents"
    );

    assert!(
        detected_rates.len() > 20,
        "Expected steady vibrato detection, got only {} active frames",
        detected_rates.len()
    );
    let avg_rate = detected_rates.iter().copied().sum::<f32>() / detected_rates.len() as f32;
    let avg_extent = detected_extents.iter().copied().sum::<f32>() / detected_extents.len() as f32;

    assert!(
        (avg_rate - vib_rate_hz).abs() < 0.7,
        "Expected vibrato rate ~{vib_rate_hz} Hz, got {avg_rate:.2} Hz"
    );
    assert!(
        (avg_extent - vib_extent_cents).abs() < 12.0,
        "Expected vibrato extent ~{vib_extent_cents} cents, got {avg_extent:.1} cents"
    );
}

#[test]
fn onset_detector_tracks_vowel_attack_grace_window_and_scoop() {
    let sr = DEFAULT_SAMPLE_RATE;
    let mut rng = Rng::new(77);

    // 0.00–0.20 s: unvoiced consonant breath ("h" / "s")
    // 0.20–0.29 s: voiced vowel scooping UP from G#4 (-100 cents) to A4 (69.0)
    // 0.29–0.60 s: steady sustained A4
    let consonant_samples = (sr * 0.20) as usize;
    let scoop_samples = (sr * 0.09) as usize;
    let sustain_samples = (sr * 0.31) as usize;
    let total = consonant_samples + scoop_samples + sustain_samples;

    let mut signal = vec![0.0_f32; total];
    let mut phase = 0.0_f64;
    for (i, slot) in signal.iter_mut().enumerate() {
        if i < consonant_samples {
            *slot = rng.next_f32() * 0.06;
        } else {
            let v_idx = i - consonant_samples;
            let frac = (v_idx as f32 / scoop_samples as f32).clamp(0.0, 1.0);
            let midi = 68.0 + frac * 1.0; // +100 cent upward scoop into A4 (69.0)
            let hz = midi_to_hz(midi) as f64;
            phase += std::f64::consts::TAU * hz / sr as f64;
            *slot = (0.45 * phase.sin() + 0.25 * (2.0 * phase).sin()) as f32;
        }
    }

    let mut mpm = MpmDetector::new(MpmConfig::default());
    let mut onset = OnsetTracker::new(OnsetConfig::default());

    let expected_beat_sample = consonant_samples as u64;
    let mut captured_onset = None;
    let mut captured_scoop = None;
    let mut grace_frames = 0usize;
    let mut post_grace_voiced_frames = 0usize;

    let mut pos = 0usize;
    while pos + MPM_WINDOW_SIZE <= total {
        let pf = mpm.analyze(&signal[pos..pos + MPM_WINDOW_SIZE]);
        // Timestamp at the leading edge of the window (most recent audio in buffer)
        let sample_time = (pos + MPM_WINDOW_SIZE) as u64;
        let st = onset.process(sample_time, pf.clarity, pf.midi, Some(expected_beat_sample));

        if let Some(ev) = st.onset_event {
            if captured_onset.is_none() {
                captured_onset = Some(ev);
            }
        }
        if let Some(sc) = st.scoop_measurement {
            captured_scoop = Some(sc);
        }
        if st.is_voiced {
            if st.in_grace_window {
                grace_frames += 1;
            } else {
                post_grace_voiced_frames += 1;
            }
        }
        pos += MPM_HOP_SIZE;
    }

    let ev = captured_onset.expect("Expected a vowel onset event");
    let timing_err_ms = ev.timing_error_ms.expect("timing_error_ms must be Some");
    // Window fill latency causes vowel clarity to cross 0.85 within ~15-35 ms of onset
    assert!(
        (-10.0..=45.0).contains(&timing_err_ms),
        "Unexpected onset timing offset: {timing_err_ms:.2} ms"
    );

    assert!(
        (12..=25).contains(&grace_frames),
        "Expected ~18 grace frames (100 ms), got {grace_frames}"
    );
    assert!(post_grace_voiced_frames > 20);

    let sc = captured_scoop.expect("Expected scoop measurement after grace window");
    assert!(
        sc.scoop_cents > 40.0 && sc.scoop_cents < 115.0,
        "Expected positive upward scoop measurement, got {:.1} cents",
        sc.scoop_cents
    );
}

#[test]
fn dynamics_coupler_flags_yelling_reflex_and_passes_balanced_singing() {
    // 1. Ascending scale C4 -> C5 with +2.2 dB/semitone pushing
    let mut yelling = PitchVolumeCoupler::new(DynamicsConfig::default());
    for i in 0..60 {
        let midi = 60.0 + (i as f32 / 60.0) * 12.0;
        let dbfs = -34.0 + (midi - 60.0) * 2.2;
        yelling.push(Some(midi), dbfs);
    }
    let m_yell = yelling.metrics();
    assert!(
        m_yell.yelling_reflex_flagged,
        "Expected yelling reflex flag, got slope={:.2} dB/st r={:.2}",
        m_yell.db_per_semitone, m_yell.correlation_r
    );
    assert!(m_yell.db_per_semitone > 1.8);

    // 2. Balanced ascending scale C4 -> C5 with steady vocal effort (+0.25 dB/semitone)
    let mut balanced = PitchVolumeCoupler::new(DynamicsConfig::default());
    for i in 0..60 {
        let midi = 60.0 + (i as f32 / 60.0) * 12.0;
        let dbfs = -24.0 + (midi - 60.0) * 0.25;
        balanced.push(Some(midi), dbfs);
    }
    let m_bal = balanced.metrics();
    assert!(
        !m_bal.yelling_reflex_flagged,
        "Balanced singing should NOT flag yelling reflex (slope={:.2})",
        m_bal.db_per_semitone
    );
}

#[test]
fn comfort_reverb_produces_finite_decaying_stereo_tail() {
    let mut rev = ComfortReverb::new(DEFAULT_SAMPLE_RATE, ComfortReverbParams::default());

    let mut max_early = 0.0_f32;
    let mut tail_energy = 0.0_f32;
    let mut late_energy = 0.0_f32;

    for i in 0..96_000 {
        let input = if i < 64 { 0.5 } else { 0.0 };
        let (l, r) = rev.process_mono_to_stereo(input);
        assert!(l.is_finite() && r.is_finite());

        let mag = l.abs().max(r.abs());
        if (1000..12_000).contains(&i) {
            max_early = max_early.max(mag);
            tail_energy += l * l + r * r;
        }
        if i >= 80_000 {
            late_energy += l * l + r * r;
        }
    }

    assert!(max_early > 1.0e-4, "Reverb produced silent tail");
    assert!(
        late_energy < tail_energy * 0.1,
        "Reverb tail did not decay properly"
    );
}

#[test]
fn calibration_noise_bleed_and_chirp_latency_estimation() {
    let sr = DEFAULT_SAMPLE_RATE;

    // 1. Noise floor gate
    let ambient: Vec<f32> = (0..100).map(|i| -58.0 + (i as f32 * 0.05)).collect();
    let nf = calibrate_noise_floor(&ambient);
    assert!(nf.recommended_gate_dbfs > nf.p95_dbfs + 5.0);

    // 2. Speaker bleed vs headphone isolation
    let mut rng = Rng::new(55);
    let baseline: Vec<f32> = (0..4096).map(|_| rng.next_f32() * 0.002).collect();
    let headphones: Vec<f32> = (0..4096).map(|_| rng.next_f32() * 0.0025).collect();
    let open_speakers: Vec<f32> = (0..4096).map(|_| rng.next_f32() * 0.05).collect();

    assert!(!evaluate_speaker_bleed(&baseline, &headphones).bleed_detected);
    assert!(evaluate_speaker_bleed(&baseline, &open_speakers).bleed_detected);

    // 3. Round-trip latency via log-chirp cross-correlation (low latency = 8.5 ms vs high = 27.5 ms)
    let chirp = generate_latency_chirp(sr, 200.0, 0.5);

    for &(true_delay_samples, expect_dry_allowed) in &[(408usize, true), (1320usize, false)] {
        let mut rec = vec![0.0_f32; true_delay_samples + chirp.len() + 2048];
        for (i, &c) in chirp.iter().enumerate() {
            rec[true_delay_samples + i] = c * 0.35;
        }
        // Add realistic room noise
        for s in &mut rec {
            *s += rng.next_f32() * 0.015;
        }

        let cal = estimate_round_trip_latency(&chirp, &rec, sr, 250.0);
        assert!(cal.locked, "Expected clean chirp lock (conf={:.2})", cal.confidence);
        let sample_err = (cal.rtt_samples as isize - true_delay_samples as isize).abs();
        assert!(
            sample_err <= 2,
            "Latency error too large: true={true_delay_samples}, est={}",
            cal.rtt_samples
        );
        assert_eq!(cal.dry_monitor_allowed, expect_dry_allowed);
    }
}

#[test]
fn vocal_range_profiler_estimates_archetype_and_passaggio() {
    let mut session = RangeProfilerSession::new();
    // Simulate a Baritone: speaking ~C3 (48), low ~G2 (43), high ~F#4 (66)
    for i in 0..20 {
        session.push_speaking_midi(47.5 + (i % 3) as f32 * 0.5);
        session.push_low_midi(43.0 + (i % 4) as f32 * 0.4);
        session.push_high_midi(64.5 + (i % 4) as f32 * 0.5);
    }

    let mut profile = session.finalize().expect("Profile must finalize");
    assert_eq!(profile.archetype, VoiceArchetype::Baritone);
    assert!((profile.speaking_midi - 48.0).abs() < 1.0);
    assert!((profile.comfortable_low_midi - 43.0).abs() < 1.0);
    assert!((profile.comfortable_high_midi - 66.0).abs() < 1.0);
    assert!(profile.passaggio_low_midi >= 57.0 && profile.passaggio_high_midi <= 66.0);

    // Manual user override of bridge zone
    profile.set_passaggio_zone(60.0, 65.0);
    assert_eq!(profile.passaggio_low_midi, 60.0);
    assert_eq!(profile.passaggio_high_midi, 65.0);

    // Quick sanity on hz_to_midi roundtrip
    assert!((hz_to_midi(midi_to_hz(69.0)) - 69.0).abs() < 1e-4);
}
