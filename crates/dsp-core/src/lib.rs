//! Pure, deterministic real-time vocal DSP core for Cowssitura.
//!
//! Contains zero OS audio or UI dependencies so every algorithm can be
//! verified deterministically against synthetic and recorded signals.

pub mod calibration;
pub mod drone;
pub mod dynamics;
pub mod exercise;
pub mod inspector;
pub mod midi_looper;
pub mod mpm;
pub mod musicxml;
pub mod onset;
pub mod profiler;
pub mod reverb;
pub mod vibrato;

/// Default studio audio sample rate in Hz.
pub const DEFAULT_SAMPLE_RATE: f32 = 48_000.0;

/// MPM analysis window size in samples (42.67 ms @ 48 kHz).
pub const MPM_WINDOW_SIZE: usize = 2048;

/// MPM hop size in samples (5.33 ms @ 48 kHz -> 187.5 analysis frames/sec).
pub const MPM_HOP_SIZE: usize = 256;

/// Minimum tracked singing fundamental frequency in Hz (~C2).
pub const MIN_VOCAL_HZ: f32 = 65.0;

/// Maximum tracked singing fundamental frequency in Hz (~D6+).
pub const MAX_VOCAL_HZ: f32 = 1200.0;

/// Periodicity/clarity threshold required to treat a frame as voiced vowel/pitch.
pub const CLARITY_VOICED_THRESHOLD: f32 = 0.85;

/// Convert frequency in Hz to fractional MIDI note number (A4 = 440 Hz = 69.0).
#[inline]
pub fn hz_to_midi(hz: f32) -> f32 {
    if !hz.is_finite() || hz <= 0.0 {
        return 0.0;
    }
    69.0 + 12.0 * (hz / 440.0).log2()
}

/// Convert fractional MIDI note number to frequency in Hz (A4 = 69.0 = 440 Hz).
#[inline]
pub fn midi_to_hz(midi: f32) -> f32 {
    if !midi.is_finite() {
        return 0.0;
    }
    440.0 * 2.0_f32.powf((midi - 69.0) / 12.0)
}

/// Signed difference in cents between `measured_hz` and `target_hz`.
#[inline]
pub fn cents_diff(measured_hz: f32, target_hz: f32) -> f32 {
    if !measured_hz.is_finite() || !target_hz.is_finite() || measured_hz <= 0.0 || target_hz <= 0.0 {
        return 0.0;
    }
    1200.0 * (measured_hz / target_hz).log2()
}

/// Convert linear RMS amplitude in `[0, 1+]` to dBFS (clamped to `-120.0 dBFS`).
#[inline]
pub fn rms_to_dbfs(rms: f32) -> f32 {
    if !rms.is_finite() || rms <= 1.0e-6 {
        -120.0
    } else {
        20.0 * rms.log10()
    }
}

/// Compute RMS of a sample slice, ignoring non-finite samples.
#[inline]
pub fn compute_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples
        .iter()
        .map(|&s| {
            let v = if s.is_finite() { s as f64 } else { 0.0 };
            v * v
        })
        .sum();
    (sum_sq / samples.len() as f64).sqrt() as f32
}

/// Deterministic 32-bit FNV-1a hash used for content-addressed IDs across parsers.
#[inline]
pub(crate) fn fnv1a_32(bytes: &[u8]) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for &b in bytes {
        hash ^= b as u32;
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

/// Format an integer MIDI note number as scientific pitch notation (e.g. `60` -> `"C4"`).
pub fn midi_to_note_name(midi: i32) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    let pitch_class = midi.rem_euclid(12) as usize;
    let octave = midi.div_euclid(12) - 1;
    format!("{}{}", NAMES[pitch_class], octave)
}
