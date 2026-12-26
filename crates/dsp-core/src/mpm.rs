//! Octave-safe monophonic pitch tracker implementing the McLeod Pitch Method (MPM).
//!
//! Reference: Philip McLeod & Geoff Wyvill, "A Smarter Way to Find Pitch", ICMC 2005.
//!
//! Uses a zero-padded FFT (`2 * window_size`) to evaluate the Normalized Square
//! Difference Function (NSDF) in `O(N log N)` time with zero per-frame allocations,
//! key-maximum selection with McLeod's cutoff `k` to avoid octave-down and octave-up
//! errors, and parabolic peak interpolation for sub-cent precision.

use std::sync::Arc;

use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};
use serde::{Deserialize, Serialize};

use crate::{
    compute_rms, hz_to_midi, rms_to_dbfs, CLARITY_VOICED_THRESHOLD, MAX_VOCAL_HZ, MIN_VOCAL_HZ,
    MPM_WINDOW_SIZE,
};

/// Configuration for the MPM pitch detector.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MpmConfig {
    pub sample_rate: f32,
    pub window_size: usize,
    pub min_hz: f32,
    pub max_hz: f32,
    /// McLeod peak-picking cutoff threshold `k` (typically `0.90..=0.95`).
    pub cutoff_k: f32,
    /// Periodicity/clarity gate required for a voiced pitch detection.
    pub clarity_threshold: f32,
    /// Minimum signal level in dBFS required to consider a frame voiced.
    pub noise_gate_dbfs: f32,
    /// Enable 3-frame isolated octave-glitch rejection.
    pub enable_octave_guard: bool,
}

impl Default for MpmConfig {
    fn default() -> Self {
        Self {
            sample_rate: crate::DEFAULT_SAMPLE_RATE,
            window_size: MPM_WINDOW_SIZE,
            min_hz: MIN_VOCAL_HZ,
            max_hz: MAX_VOCAL_HZ,
            cutoff_k: 0.93,
            clarity_threshold: CLARITY_VOICED_THRESHOLD,
            noise_gate_dbfs: -55.0,
            enable_octave_guard: true,
        }
    }
}

/// Output of a single MPM pitch analysis frame.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct PitchFrame {
    /// Detected fundamental frequency in Hz (`None` when unvoiced or below noise gate).
    pub frequency_hz: Option<f32>,
    /// Detected fractional MIDI note number (`None` when unvoiced).
    pub midi: Option<f32>,
    /// Periodicity / harmonic clarity in `[0.0, 1.0]` from the NSDF peak.
    pub clarity: f32,
    /// Frame RMS level in linear units.
    pub rms: f32,
    /// Frame RMS level in dBFS.
    pub rms_dbfs: f32,
    /// True when both clarity and noise gate thresholds are met.
    pub is_voiced: bool,
}

/// Allocation-free (after construction) McLeod Pitch Method detector.
pub struct MpmDetector {
    config: MpmConfig,
    fft_size: usize,
    fft_forward: Arc<dyn Fft<f32>>,
    fft_inverse: Arc<dyn Fft<f32>>,
    fft_buf: Vec<Complex<f32>>,
    fft_scratch: Vec<Complex<f32>>,
    nsdf: Vec<f32>,
    key_maxima: Vec<(usize, f32)>,
    /// Short history of recent raw voiced frequencies for single-frame octave-glitch suppression.
    recent_hz: [Option<f32>; 2],
}

impl MpmDetector {
    /// Create a new `MpmDetector` with all FFT and NSDF buffers pre-allocated.
    pub fn new(config: MpmConfig) -> Self {
        assert!(
            config.window_size >= 128 && config.window_size.is_power_of_two(),
            "MPM window_size must be a power of two >= 128"
        );
        let mut config = config;
        if !config.sample_rate.is_finite() || config.sample_rate < 8_000.0 {
            config.sample_rate = crate::DEFAULT_SAMPLE_RATE;
        }
        if !config.min_hz.is_finite() || config.min_hz <= 0.0 {
            config.min_hz = crate::MIN_VOCAL_HZ;
        }
        if !config.max_hz.is_finite() || config.max_hz <= config.min_hz {
            config.max_hz = crate::MAX_VOCAL_HZ.max(config.min_hz + 100.0);
        }
        if !config.clarity_threshold.is_finite() {
            config.clarity_threshold = crate::CLARITY_VOICED_THRESHOLD;
        } else {
            config.clarity_threshold = config.clarity_threshold.clamp(0.5, 0.99);
        }
        if !config.noise_gate_dbfs.is_finite() {
            config.noise_gate_dbfs = -55.0;
        }
        let fft_size = config.window_size * 2;
        let mut planner = FftPlanner::<f32>::new();
        let fft_forward = planner.plan_fft_forward(fft_size);
        let fft_inverse = planner.plan_fft_inverse(fft_size);
        let scratch_len = fft_forward
            .get_inplace_scratch_len()
            .max(fft_inverse.get_inplace_scratch_len());
        let max_key_maxima = (config.window_size / 2).max(256);

        Self {
            config,
            fft_size,
            fft_forward,
            fft_inverse,
            fft_buf: vec![Complex::new(0.0, 0.0); fft_size],
            fft_scratch: vec![Complex::new(0.0, 0.0); scratch_len],
            nsdf: vec![0.0; MPM_WINDOW_SIZE.max(fft_size / 2)],
            key_maxima: Vec::with_capacity(max_key_maxima),
            recent_hz: [None, None],
        }
    }

    pub fn config(&self) -> &MpmConfig {
        &self.config
    }

    pub fn set_noise_gate_dbfs(&mut self, gate_dbfs: f32) {
        if gate_dbfs.is_finite() {
            self.config.noise_gate_dbfs = gate_dbfs.clamp(-120.0, 0.0);
        }
    }

    pub fn set_clarity_threshold(&mut self, clarity: f32) {
        if clarity.is_finite() {
            self.config.clarity_threshold = clarity.clamp(0.5, 0.99);
        }
    }

    pub fn reset(&mut self) {
        self.recent_hz = [None, None];
    }

    /// Analyze a window of at least `config.window_size` mono samples.
    pub fn analyze(&mut self, samples: &[f32]) -> PitchFrame {
        let n = self.config.window_size;
        if samples.len() < n {
            self.push_history(None);
            return PitchFrame {
                frequency_hz: None,
                midi: None,
                clarity: 0.0,
                rms: 0.0,
                rms_dbfs: -120.0,
                is_voiced: false,
            };
        }
        let samples = &samples[..n];

        let rms = compute_rms(samples);
        let rms_dbfs = rms_to_dbfs(rms);

        if !rms_dbfs.is_finite() || rms_dbfs < self.config.noise_gate_dbfs {
            self.push_history(None);
            return PitchFrame {
                frequency_hz: None,
                midi: None,
                clarity: 0.0,
                rms,
                rms_dbfs,
                is_voiced: false,
            };
        }

        // Remove DC offset (sanitizing non-finite samples) so mic rumble doesn't bias NSDF.
        let mean: f32 = samples
            .iter()
            .map(|&s| if s.is_finite() { s } else { 0.0 })
            .sum::<f32>()
            / n as f32;
        for i in 0..n {
            let s = if samples[i].is_finite() { samples[i] } else { 0.0 };
            self.fft_buf[i] = Complex::new(s - mean, 0.0);
        }
        for i in n..self.fft_size {
            self.fft_buf[i] = Complex::new(0.0, 0.0);
        }

        // Autocorrelation via FFT: r'[tau] = IFFT(|FFT(x)|^2) / fft_size
        self.fft_forward
            .process_with_scratch(&mut self.fft_buf, &mut self.fft_scratch);
        for c in &mut self.fft_buf {
            let power = c.re * c.re + c.im * c.im;
            *c = Complex::new(power, 0.0);
        }
        self.fft_inverse
            .process_with_scratch(&mut self.fft_buf, &mut self.fft_scratch);

        let inv_fft_size = 1.0_f64 / (self.fft_size as f64);

        // Compute running energy normalization m'[tau] in f64 for numerical stability.
        // m'[0] = 2 * sum_{j=0}^{N-1} x[j]^2
        // m'[tau] = m'[tau-1] - x[tau-1]^2 - x[N - tau]^2
        let mut energy_m: f64 = 0.0;
        for &s in samples {
            let clean = if s.is_finite() { s } else { 0.0 };
            let v = (clean - mean) as f64;
            energy_m += v * v;
        }
        energy_m *= 2.0;

        let max_lag = (self.config.sample_rate / self.config.min_hz).ceil() as usize;
        let max_lag = max_lag.min(n - 2);
        let min_lag = ((self.config.sample_rate / self.config.max_hz).floor() as usize).max(2);

        self.nsdf[0] = 1.0;
        for tau in 1..=max_lag {
            let sa = if samples[tau - 1].is_finite() { samples[tau - 1] } else { 0.0 };
            let sb = if samples[n - tau].is_finite() { samples[n - tau] } else { 0.0 };
            let a = (sa - mean) as f64;
            let b = (sb - mean) as f64;
            energy_m -= a * a + b * b;
            if energy_m > 1.0e-12 {
                let r_tau = (self.fft_buf[tau].re as f64) * inv_fft_size;
                self.nsdf[tau] = ((2.0 * r_tau) / energy_m).clamp(-1.0, 1.0) as f32;
            } else {
                self.nsdf[tau] = 0.0;
            }
        }

        // Step 1: Collect key maxima across all positive lobes after the first negative zero-crossing.
        self.key_maxima.clear();
        let max_cap = self.key_maxima.capacity();
        let mut tau = 1;
        while tau <= max_lag && self.nsdf[tau] > 0.0 {
            tau += 1;
        }

        let mut in_positive_lobe = false;
        let mut best_lobe_tau = 0usize;
        let mut best_lobe_val = f32::NEG_INFINITY;

        while tau <= max_lag {
            let val = self.nsdf[tau];
            if val > 0.0 {
                if !in_positive_lobe {
                    in_positive_lobe = true;
                    best_lobe_tau = tau;
                    best_lobe_val = val;
                } else if val > best_lobe_val {
                    best_lobe_tau = tau;
                    best_lobe_val = val;
                }
            } else if in_positive_lobe {
                if best_lobe_tau >= min_lag
                    && best_lobe_tau <= max_lag
                    && self.key_maxima.len() < max_cap
                {
                    self.key_maxima.push((best_lobe_tau, best_lobe_val));
                }
                in_positive_lobe = false;
            }
            tau += 1;
        }
        if in_positive_lobe
            && best_lobe_tau >= min_lag
            && best_lobe_tau <= max_lag
            && self.key_maxima.len() < max_cap
        {
            self.key_maxima.push((best_lobe_tau, best_lobe_val));
        }

        if self.key_maxima.is_empty() {
            self.push_history(None);
            return PitchFrame {
                frequency_hz: None,
                midi: None,
                clarity: 0.0,
                rms,
                rms_dbfs,
                is_voiced: false,
            };
        }

        // Step 2: Find the highest key maximum n_max, then select the FIRST key maximum >= k * n_max.
        let n_max = self
            .key_maxima
            .iter()
            .map(|&(_, v)| v)
            .fold(0.0_f32, f32::max);
        let threshold = self.config.cutoff_k * n_max;

        let chosen = self
            .key_maxima
            .iter()
            .copied()
            .find(|&(_, v)| v >= threshold);

        let (peak_tau, raw_clarity) = match chosen {
            Some(pair) => pair,
            None => {
                self.push_history(None);
                return PitchFrame {
                    frequency_hz: None,
                    midi: None,
                    clarity: n_max.clamp(0.0, 1.0),
                    rms,
                    rms_dbfs,
                    is_voiced: false,
                };
            }
        };

        // Step 3: Parabolic interpolation around peak_tau for sub-sample precision.
        let (refined_tau, refined_clarity) = if peak_tau > 1 && peak_tau < max_lag {
            parabolic_interpolation(
                self.nsdf[peak_tau - 1],
                self.nsdf[peak_tau],
                self.nsdf[peak_tau + 1],
                peak_tau as f32,
            )
        } else {
            (peak_tau as f32, raw_clarity)
        };

        let mut clarity = refined_clarity.clamp(0.0, 1.0);
        let mut freq_hz = self.config.sample_rate / refined_tau;

        if !(self.config.min_hz..=self.config.max_hz).contains(&freq_hz)
            || clarity < self.config.clarity_threshold
        {
            self.push_history(None);
            return PitchFrame {
                frequency_hz: None,
                midi: None,
                clarity,
                rms,
                rms_dbfs,
                is_voiced: false,
            };
        }

        // Optional isolated octave-jump guard: if the previous 2 frames agreed tightly
        // and the current frame jumped by exactly ~1 octave (±70 cents), snap only if
        // an alternate key maximum matches the established octave with high clarity.
        if self.config.enable_octave_guard {
            if let (Some(prev1), Some(prev2)) = (self.recent_hz[0], self.recent_hz[1]) {
                let prev_ratio = (prev1 / prev2).max(prev2 / prev1);
                if prev_ratio < 1.08 {
                    let prev_avg = 0.5 * (prev1 + prev2);
                    let is_octave_up = crate::cents_diff(freq_hz, prev_avg * 2.0).abs() < 70.0;
                    let is_octave_down = crate::cents_diff(freq_hz, prev_avg * 0.5).abs() < 70.0;
                    if is_octave_up || is_octave_down {
                        // Look for a strong NSDF key maximum near the previous octave.
                        let target_tau = self.config.sample_rate / prev_avg;
                        if let Some((alt_tau, alt_val)) = self.key_maxima.iter().copied().find(
                            |&(t, v)| {
                                ((t as f32) - target_tau).abs() <= target_tau * 0.06
                                    && v >= self.config.clarity_threshold
                            },
                        ) {
                            let (alt_ref_tau, alt_ref_clarity) =
                                if alt_tau > 1 && alt_tau < max_lag {
                                    parabolic_interpolation(
                                        self.nsdf[alt_tau - 1],
                                        self.nsdf[alt_tau],
                                        self.nsdf[alt_tau + 1],
                                        alt_tau as f32,
                                    )
                                } else {
                                    (alt_tau as f32, alt_val)
                                };
                            let snapped_hz = self.config.sample_rate / alt_ref_tau;
                            if (self.config.min_hz..=self.config.max_hz).contains(&snapped_hz) {
                                freq_hz = snapped_hz;
                                clarity = alt_ref_clarity.clamp(0.0, 1.0);
                            }
                        }
                    }
                }
            }
        }

        self.push_history(Some(freq_hz));

        PitchFrame {
            frequency_hz: Some(freq_hz),
            midi: Some(hz_to_midi(freq_hz)),
            clarity,
            rms,
            rms_dbfs,
            is_voiced: true,
        }
    }

    #[inline]
    fn push_history(&mut self, hz: Option<f32>) {
        self.recent_hz[1] = self.recent_hz[0];
        self.recent_hz[0] = hz;
    }
}

/// Parabolic interpolation through `(-1, y0), (0, y1), (+1, y2)` centered at `x1`.
/// Only interpolates concave-down local maxima (`denom < -1e-12`).
#[inline]
fn parabolic_interpolation(y0: f32, y1: f32, y2: f32, x1: f32) -> (f32, f32) {
    let denom = y0 - 2.0 * y1 + y2;
    if denom >= -1.0e-12 {
        return (x1, y1);
    }
    let delta = 0.5 * (y0 - y2) / denom;
    let clamped_delta = delta.clamp(-0.5, 0.5);
    let peak_x = x1 + clamped_delta;
    let peak_y = y1 - 0.25 * (y0 - y2) * clamped_delta;
    (peak_x, peak_y)
}
