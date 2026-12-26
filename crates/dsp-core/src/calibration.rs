//! Startup calibration DSP: ambient noise floor gate, speaker-bleed check,
//! and round-trip latency estimation via log-chirp cross-correlation.

use rustfft::num_complex::Complex;
use rustfft::FftPlanner;
use serde::{Deserialize, Serialize};

use crate::{compute_rms, rms_to_dbfs};

/// Maximum safe round-trip latency (ms) for allowing dry software mic monitoring.
pub const MAX_SAFE_DRY_MONITOR_MS: f32 = 12.0;

/// Result of the ambient room noise-floor calibration step.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct NoiseFloorCalibration {
    pub median_dbfs: f32,
    pub p95_dbfs: f32,
    pub recommended_gate_dbfs: f32,
}

/// Result of the headphone vs. open-speaker bleed check.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct BleedCheckResult {
    pub baseline_dbfs: f32,
    pub active_playback_dbfs: f32,
    pub bleed_delta_db: f32,
    /// True if significant playback leaked into the microphone (likely open speakers).
    pub bleed_detected: bool,
}

/// Result of round-trip latency calibration.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct LatencyCalibration {
    pub rtt_samples: usize,
    pub rtt_ms: f32,
    /// Cross-correlation peak-to-RMS confidence ratio (`>= 6.0` indicates a clean lock).
    pub confidence: f32,
    /// True only if `rtt_ms < 12.0` (safe for dry software monitoring).
    pub dry_monitor_allowed: bool,
    /// True if the correlation lock succeeded cleanly.
    pub locked: bool,
}

/// Combined persisted calibration profile for the user's audio setup.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CalibrationProfile {
    pub input_device_name: Option<String>,
    pub output_device_name: Option<String>,
    pub sample_rate: u32,
    pub noise_gate_dbfs: f32,
    pub bleed_detected: bool,
    pub rtt_samples: usize,
    pub rtt_ms: f32,
    pub dry_monitor_allowed: bool,
    pub comfort_reverb_enabled: bool,
}

impl Default for CalibrationProfile {
    fn default() -> Self {
        Self {
            input_device_name: None,
            output_device_name: None,
            sample_rate: 48_000,
            noise_gate_dbfs: -52.0,
            bleed_detected: false,
            rtt_samples: 1_200, // Conservative 25 ms default until calibrated.
            rtt_ms: 25.0,
            dry_monitor_allowed: false,
            comfort_reverb_enabled: true,
        }
    }
}

/// Compute noise-floor statistics from a slice of frame-level `dBFS` measurements
/// captured during ~1.5–2.5 seconds of room silence.
pub fn calibrate_noise_floor(frame_dbfs: &[f32]) -> NoiseFloorCalibration {
    let mut sorted: Vec<f32> = frame_dbfs
        .iter()
        .copied()
        .filter(|v| v.is_finite())
        .collect();
    if sorted.is_empty() {
        return NoiseFloorCalibration {
            median_dbfs: -60.0,
            p95_dbfs: -56.0,
            recommended_gate_dbfs: -50.0,
        };
    }

    sorted.sort_by(|a, b| a.total_cmp(b));
    let median_dbfs = sorted[sorted.len() / 2];
    let p95_idx = ((sorted.len() as f32 * 0.95).floor() as usize).min(sorted.len() - 1);
    let p95_dbfs = sorted[p95_idx];

    // Place gate 6 dB above the 95th-percentile ambient room noise, clamped to sensible bounds.
    let recommended_gate_dbfs = (p95_dbfs + 6.0).clamp(-60.0, -25.0);

    NoiseFloorCalibration {
        median_dbfs,
        p95_dbfs,
        recommended_gate_dbfs,
    }
}

/// Compare silent mic baseline against mic capture during reference piano playback
/// to warn when speakers bleed into the microphone.
pub fn evaluate_speaker_bleed(baseline_samples: &[f32], playback_samples: &[f32]) -> BleedCheckResult {
    let baseline_dbfs = rms_to_dbfs(compute_rms(baseline_samples));
    let active_playback_dbfs = rms_to_dbfs(compute_rms(playback_samples));
    let bleed_delta_db = (active_playback_dbfs - baseline_dbfs).max(0.0);

    // If playback raises mic floor by >= 9 dB and mic exceeds -45 dBFS, warn about bleed.
    let bleed_detected = bleed_delta_db >= 9.0 && active_playback_dbfs > -45.0;

    BleedCheckResult {
        baseline_dbfs,
        active_playback_dbfs,
        bleed_delta_db,
        bleed_detected,
    }
}

/// Generate a deterministic Hann-tapered logarithmic swept-sine chirp (`300 Hz -> 4000 Hz`)
/// suitable for robust acoustic or loopback round-trip latency estimation.
pub fn generate_latency_chirp(sample_rate: f32, duration_ms: f32, amplitude: f32) -> Vec<f32> {
    let sample_rate = if sample_rate.is_finite() && sample_rate >= 8_000.0 {
        sample_rate.min(384_000.0)
    } else {
        48_000.0
    };
    let duration_ms = if duration_ms.is_finite() && duration_ms > 0.0 {
        duration_ms.clamp(10.0, 2000.0)
    } else {
        220.0
    };
    let amplitude = if amplitude.is_finite() {
        amplitude.clamp(0.0, 1.0)
    } else {
        0.45
    };
    let len = ((duration_ms * 0.001 * sample_rate).round() as usize).max(64);
    let f0 = 300.0_f64;
    let f1 = 4000.0_f64;
    let total_t = len as f64 / sample_rate as f64;
    let k = (f1 / f0).ln() / total_t;

    let mut out = Vec::with_capacity(len);
    for i in 0..len {
        let t = i as f64 / sample_rate as f64;
        let phase = 2.0 * std::f64::consts::PI * f0 * ((k * t).exp() - 1.0) / k;
        // 5% cosine taper at both ends to prevent clicks.
        let taper_len = (len as f64 * 0.05).max(8.0);
        let env = if (i as f64) < taper_len {
            0.5 * (1.0 - (std::f64::consts::PI * i as f64 / taper_len).cos())
        } else if (len - 1 - i) as f64 <= taper_len {
            0.5 * (1.0 - (std::f64::consts::PI * (len - 1 - i) as f64 / taper_len).cos())
        } else {
            1.0
        };
        out.push((phase.sin() * env * amplitude as f64) as f32);
    }
    out
}

/// Estimate round-trip latency by FFT cross-correlating `reference_chirp` against `recorded`.
///
/// Searches positive lags from `0` up to `max_lag_ms` (default 250 ms).
pub fn estimate_round_trip_latency(
    reference_chirp: &[f32],
    recorded: &[f32],
    sample_rate: f32,
    max_lag_ms: f32,
) -> LatencyCalibration {
    if reference_chirp.is_empty()
        || recorded.len() < reference_chirp.len()
        || !sample_rate.is_finite()
        || sample_rate <= 0.0
        || !max_lag_ms.is_finite()
        || max_lag_ms < 0.0
    {
        return LatencyCalibration {
            rtt_samples: 0,
            rtt_ms: 0.0,
            confidence: 0.0,
            dry_monitor_allowed: false,
            locked: false,
        };
    }

    let n_total = reference_chirp.len() + recorded.len();
    let fft_size = n_total.next_power_of_two();
    let mut planner = FftPlanner::<f32>::new();
    let fft_fwd = planner.plan_fft_forward(fft_size);
    let fft_inv = planner.plan_fft_inverse(fft_size);

    let mut ref_buf = vec![Complex::new(0.0, 0.0); fft_size];
    let mut rec_buf = vec![Complex::new(0.0, 0.0); fft_size];

    for (i, &s) in reference_chirp.iter().enumerate() {
        ref_buf[i] = Complex::new(s, 0.0);
    }
    for (i, &s) in recorded.iter().enumerate() {
        rec_buf[i] = Complex::new(s, 0.0);
    }

    fft_fwd.process(&mut ref_buf);
    fft_fwd.process(&mut rec_buf);

    // Cross-correlation: IFFT(FFT(recorded) * conj(FFT(reference)))
    for i in 0..fft_size {
        rec_buf[i] *= ref_buf[i].conj();
    }
    fft_inv.process(&mut rec_buf);

    let max_lag = ((max_lag_ms * 0.001 * sample_rate).ceil() as usize)
        .min(recorded.len().saturating_sub(reference_chirp.len() / 2))
        .min(fft_size - 1);

    let mut best_lag = 0usize;
    let mut best_abs = 0.0_f32;
    let mut sum_sq = 0.0_f64;

    for (lag, c) in rec_buf.iter().enumerate().take(max_lag + 1) {
        let val = c.re.abs();
        sum_sq += (val as f64) * (val as f64);
        if val > best_abs {
            best_abs = val;
            best_lag = lag;
        }
    }

    let rms_corr = (sum_sq / (max_lag + 1) as f64).sqrt() as f32;
    let confidence = if rms_corr > 1.0e-9 {
        best_abs / rms_corr
    } else {
        0.0
    };

    let locked = confidence >= 6.0;
    let rtt_ms = (best_lag as f32 / sample_rate) * 1000.0;
    let dry_monitor_allowed = locked && rtt_ms < MAX_SAFE_DRY_MONITOR_MS;

    LatencyCalibration {
        rtt_samples: best_lag,
        rtt_ms,
        confidence,
        dry_monitor_allowed,
        locked,
    }
}
