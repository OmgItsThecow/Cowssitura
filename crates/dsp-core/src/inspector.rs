//! Phase 3 Optional Studio Inspector DSP (strictly non-grading).
//!
//! Includes:
//! - Calibrated `< 350 Hz` LPC vowel formant estimator (`F1`, `F2`) via Levinson-Durbin
//!   recursion on 4x-decimated (`12 kHz`) voiced audio — gated OFF above `350 Hz` where
//!   harmonic spacing makes LPC formant estimation physically unreliable.
//! - Relative session Harmonic Clarity (`HNR` proxy in dB derived from MPM periodicity).
//! - Cent Deviation Histogram (`-50c .. +50c` in 11 studio bins) for tuning-tendency inspection.

use std::sync::Arc;

use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};
use serde::{Deserialize, Serialize};

use crate::MPM_WINDOW_SIZE;

/// Number of frequency bins in the Studio Inspector `0..=5 kHz` spectrogram slice.
pub const SPECTROGRAM_BINS: usize = 64;
/// Upper frequency bound (Hz) for the Studio Inspector spectrogram.
pub const SPECTROGRAM_MAX_HZ: f32 = 5000.0;

/// Physics ceiling (Hz) above which LPC vowel formant estimation is suppressed.
pub const LPC_MAX_F0_HZ: f32 = 350.0;

/// Live Studio Inspector acoustic snapshot (optional, never graded).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InspectorSnapshot {
    /// True when voiced `f0 < 350 Hz` and valid `F1`/`F2` formants were extracted.
    pub lpc_active: bool,
    /// Explanation when `lpc_active == false` (e.g. `"Above 350 Hz limit"`).
    pub lpc_status: String,
    /// First vocal tract formant in Hz (`220..=950 Hz`).
    pub f1_hz: Option<f32>,
    /// Second vocal tract formant in Hz (`650..=2700 Hz`).
    pub f2_hz: Option<f32>,
    /// Nearest acoustic vowel landmark (`"ee"`, `"eh"`, `"ah"`, `"oh"`, `"oo"`).
    pub nearest_vowel: Option<String>,
    /// Relative harmonic clarity proxy (`HNR` in dB, `0..=30 dB`).
    pub relative_hnr_db: f32,
    /// Smoothed session-relative vibrato rate (Hz).
    pub vibrato_rate_hz: f32,
    /// Smoothed session-relative vibrato extent (±cents).
    pub vibrato_extent_cents: f32,
    /// 11-bin cent deviation histogram covering `[-55c, +55c]` in 10-cent buckets:
    /// `[-50, -40, -30, -20, -10, 0, +10, +20, +30, +40, +50]`.
    pub cent_histogram: [u32; 11],
    /// Mean signed cent bias across the session/phrase (`< 0` flat tendency, `> 0` sharp).
    pub mean_bias_cents: f32,
    /// Most recent vowel-on-the-beat onset timing error in ms (`< 0` early, `> 0` late).
    pub last_onset_timing_ms: Option<f32>,
    /// Mean signed vowel-on-the-beat onset timing error in ms.
    pub mean_onset_timing_ms: f32,
    /// Number of voiced vowel onsets measured against target beat markers.
    pub onset_count: u64,
    /// Latest `0..=5 kHz` 64-bin spectrogram slice (`0..=255` dB intensity).
    #[serde(default)]
    pub spectrum_bins: Vec<u8>,
}

impl Default for InspectorSnapshot {
    fn default() -> Self {
        Self {
            lpc_active: false,
            lpc_status: "Waiting for voiced tone (< 350 Hz)".into(),
            f1_hz: None,
            f2_hz: None,
            nearest_vowel: None,
            relative_hnr_db: 0.0,
            vibrato_rate_hz: 0.0,
            vibrato_extent_cents: 0.0,
            cent_histogram: [0; 11],
            mean_bias_cents: 0.0,
            last_onset_timing_ms: None,
            mean_onset_timing_ms: 0.0,
            onset_count: 0,
            spectrum_bins: Vec::new(),
        }
    }
}

/// Convert MPM periodicity `clarity` in `[0, 1]` to a relative Harmonic-to-Noise Ratio proxy (dB).
#[inline]
pub fn clarity_to_relative_hnr_db(clarity: f32) -> f32 {
    if !clarity.is_finite() {
        return 0.0;
    }
    let c = clarity.clamp(0.01, 0.999);
    let hnr = 10.0 * (c / (1.0 - c)).log10();
    hnr.clamp(0.0, 30.0)
}

/// Accumulates cent deviation histogram bins (`-50c`..`+50c` in 10c steps).
#[derive(Debug, Default, Clone)]
pub struct CentHistogram {
    bins: [u32; 11],
    sum_cents: f64,
    count: u64,
}

impl CentHistogram {
    pub fn reset(&mut self) {
        self.bins = [0; 11];
        self.sum_cents = 0.0;
        self.count = 0;
    }

    pub fn push(&mut self, signed_cents: f32) {
        if !signed_cents.is_finite() || signed_cents.abs() > 100.0 {
            return;
        }
        let clamped = signed_cents.clamp(-54.9, 54.9);
        let idx = ((clamped + 55.0) / 10.0).floor() as usize;
        self.bins[idx.min(10)] += 1;
        self.sum_cents += signed_cents as f64;
        self.count += 1;
    }

    pub fn bins(&self) -> [u32; 11] {
        self.bins
    }

    pub fn mean_bias_cents(&self) -> f32 {
        if self.count == 0 {
            0.0
        } else {
            (self.sum_cents / self.count as f64) as f32
        }
    }
}

/// Accumulates vowel-on-the-beat onset timing errors in milliseconds.
#[derive(Debug, Default, Clone)]
pub struct TimingStats {
    sum_ms: f64,
    count: u64,
    last_ms: Option<f32>,
}

impl TimingStats {
    pub fn reset(&mut self) {
        self.sum_ms = 0.0;
        self.count = 0;
        self.last_ms = None;
    }

    pub fn push(&mut self, error_ms: f32) {
        if !error_ms.is_finite() || error_ms.abs() > 350.0 {
            return;
        }
        self.sum_ms += error_ms as f64;
        self.count += 1;
        self.last_ms = Some(error_ms);
    }

    pub fn last_ms(&self) -> Option<f32> {
        self.last_ms
    }

    pub fn mean_ms(&self) -> f32 {
        if self.count == 0 {
            0.0
        } else {
            (self.sum_ms / self.count as f64) as f32
        }
    }

    pub fn count(&self) -> u64 {
        self.count
    }
}

/// Result of LPC formant extraction on one voiced frame (`< 350 Hz`).
#[derive(Debug, Clone, Copy)]
pub struct FormantEstimate {
    pub f1_hz: f32,
    pub f2_hz: f32,
    pub nearest_vowel: &'static str,
}

/// Estimate vocal tract formants `(F1, F2)` using order-14 LPC + Levinson-Durbin recursion
/// on a mono audio window (e.g. `2048` samples @ `48 kHz`), decimated cleanly to `~12 kHz`.
///
/// Returns `None` if `f0_hz >= 350.0` (strict acoustic physics guardrail) or if no clear
/// vocal-tract spectral peaks are found.
pub fn estimate_lpc_formants(
    samples: &[f32],
    sample_rate: f32,
    f0_hz: f32,
) -> Option<FormantEstimate> {
    if !f0_hz.is_finite()
        || !sample_rate.is_finite()
        || sample_rate < 8_000.0
        || sample_rate > 384_000.0
        || f0_hz <= 0.0
        || f0_hz >= LPC_MAX_F0_HZ
        || samples.len() < 512
    {
        return None;
    }

    // 1. Anti-aliased decimation to ~12 kHz (2nd-order Butterworth LPF at 0.42 * eff_sr before decimation).
    let decim = ((sample_rate / 12_000.0).round() as usize).max(1);
    let eff_sr = sample_rate / decim as f32;
    let dec_len = samples.len() / decim;
    if dec_len < 128 {
        return None;
    }

    let mut ds = Vec::with_capacity(dec_len);
    if decim > 1 {
        let fc = (0.42 * eff_sr as f64).min(0.45 * sample_rate as f64);
        let w0 = 2.0 * std::f64::consts::PI * fc / sample_rate as f64;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let alpha = sin_w0 / std::f64::consts::SQRT_2;
        let a0 = 1.0 + alpha;
        let b0 = ((1.0 - cos_w0) * 0.5) / a0;
        let b1 = (1.0 - cos_w0) / a0;
        let b2 = b0;
        let a1 = (-2.0 * cos_w0) / a0;
        let a2 = (1.0 - alpha) / a0;

        let mut x1 = 0.0_f64;
        let mut x2 = 0.0_f64;
        let mut y1 = 0.0_f64;
        let mut y2 = 0.0_f64;

        for (idx, &raw) in samples[..dec_len * decim].iter().enumerate() {
            let x0 = if raw.is_finite() { raw as f64 } else { 0.0 };
            let y0 = b0 * x0 + b1 * x1 + b2 * x2 - a1 * y1 - a2 * y2;
            x2 = x1;
            x1 = x0;
            y2 = y1;
            y1 = y0;
            if idx % decim == decim - 1 {
                ds.push(y0 as f32);
            }
        }
    } else {
        for &raw in &samples[..dec_len] {
            ds.push(if raw.is_finite() { raw } else { 0.0 });
        }
    }

    // 2. Pre-emphasis (flattens glottal -12 dB/oct rolloff) + Hann window
    let n = ds.len();
    let mut win = vec![0.0_f64; n];
    for i in 0..n {
        let pre = if i == 0 {
            ds[0] as f64
        } else {
            ds[i] as f64 - 0.97 * ds[i - 1] as f64
        };
        let w = 0.5 * (1.0 - (2.0 * std::f64::consts::PI * i as f64 / (n - 1) as f64).cos());
        win[i] = pre * w;
    }

    // 3. Autocorrelation r[0..=order] (order = 14 works cleanly at 12 kHz: ~5 formant pairs + tilt)
    const ORDER: usize = 14;
    let mut r = [0.0_f64; ORDER + 1];
    for lag in 0..=ORDER {
        let mut sum = 0.0_f64;
        for i in 0..(n - lag) {
            sum += win[i] * win[i + lag];
        }
        r[lag] = sum;
    }
    if r[0] <= 1.0e-12 {
        return None;
    }

    // 4. Levinson-Durbin recursion -> LP coefficients a[0..=ORDER] with a[0] = 1.0
    let mut a = [0.0_f64; ORDER + 1];
    let mut a_prev = [0.0_f64; ORDER + 1];
    a[0] = 1.0;
    let mut err = r[0];

    for m in 1..=ORDER {
        let mut acc = r[m];
        for j in 1..m {
            acc += a[j] * r[m - j];
        }
        let k = -acc / err;
        if !k.is_finite() || k.abs() >= 0.9999 {
            break;
        }
        a_prev[..=m].copy_from_slice(&a[..=m]);
        a[m] = k;
        for j in 1..m {
            a[j] = a_prev[j] + k * a_prev[m - j];
        }
        err *= 1.0 - k * k;
        if err <= 1.0e-12 {
            break;
        }
    }

    // 5. Evaluate LPC all-pole log-magnitude envelope across 220..=2800 Hz (10 Hz step)
    const STEP_HZ: f64 = 10.0;
    const MIN_F: f64 = 220.0;
    const MAX_F: f64 = 2800.0;
    let bins = ((MAX_F - MIN_F) / STEP_HZ) as usize + 1;
    let mut env = vec![0.0_f64; bins];

    for (b, slot) in env.iter_mut().enumerate() {
        let f = MIN_F + b as f64 * STEP_HZ;
        let omega = 2.0 * std::f64::consts::PI * f / eff_sr as f64;
        let mut re = 1.0_f64;
        let mut im = 0.0_f64;
        for (m, &coeff) in a.iter().enumerate().skip(1) {
            let ang = omega * m as f64;
            re += coeff * ang.cos();
            im -= coeff * ang.sin();
        }
        let mag_sq = (re * re + im * im).max(1.0e-12);
        *slot = -mag_sq.ln(); // Proportional to 2 * ln(1 / |A(e^jw)|)
    }

    // 6. Pick local maxima separated by >= 180 Hz inside physiological F1/F2 bounds
    let mut peaks: Vec<(f32, f64)> = Vec::new();
    for b in 1..(bins - 1) {
        if env[b] > env[b - 1] && env[b] >= env[b + 1] {
            // Parabolic refinement
            let denom = env[b - 1] - 2.0 * env[b] + env[b + 1];
            let delta = if denom.abs() > 1.0e-12 {
                (0.5 * (env[b - 1] - env[b + 1]) / denom).clamp(-0.5, 0.5)
            } else {
                0.0
            };
            let freq = (MIN_F + (b as f64 + delta) * STEP_HZ) as f32;
            peaks.push((freq, env[b]));
        }
    }

    // Find F1 in [240..=950 Hz]: choose the lowest-frequency prominent peak (within 4.0 log-units
    // ~17 dB of the strongest peak in band) so pre-emphasis doesn't misassign back-vowel F2 as F1.
    let f1_candidates: Vec<(f32, f64)> = peaks
        .iter()
        .copied()
        .filter(|&(f, _)| (240.0..=950.0).contains(&f))
        .collect();
    let max_f1_env = f1_candidates
        .iter()
        .map(|&(_, v)| v)
        .fold(f64::NEG_INFINITY, f64::max);
    let f1 = f1_candidates
        .iter()
        .copied()
        .find(|&(_, v)| v >= max_f1_env - 4.0)
        .map(|(f, _)| f)?;

    let f2 = peaks
        .iter()
        .copied()
        .filter(|&(f, _)| f >= (f1 + 240.0).max(680.0) && f <= 2650.0)
        .max_by(|a, b| a.1.total_cmp(&b.1))?
        .0;

    Some(FormantEstimate {
        f1_hz: f1,
        f2_hz: f2,
        nearest_vowel: classify_vowel_landmark(f1, f2),
    })
}

/// Classify `(F1, F2)` into the nearest studio vowel landmark using perceptual log-Hz distance.
pub fn classify_vowel_landmark(f1_hz: f32, f2_hz: f32) -> &'static str {
    const LANDMARKS: [(&str, f32, f32); 5] = [
        ("ee /i/", 300.0, 2250.0),
        ("eh /e/", 530.0, 1850.0),
        ("ah /a/", 740.0, 1220.0),
        ("oh /o/", 500.0, 900.0),
        ("oo /u/", 330.0, 820.0),
    ];

    let lf1 = f1_hz.max(100.0).ln();
    let lf2 = f2_hz.max(200.0).ln();

    LANDMARKS
        .iter()
        .min_by(|a, b| {
            let da = (lf1 - a.1.ln()).powi(2) + (lf2 - a.2.ln()).powi(2);
            let db = (lf1 - b.1.ln()).powi(2) + (lf2 - b.2.ln()).powi(2);
            da.total_cmp(&db)
        })
        .map(|l| l.0)
        .unwrap_or("ah /a/")
}

/// Zero-allocation `0..=5 kHz` spectral slice extractor for the Studio Inspector Spectrogram.
pub struct SpectrogramExtractor {
    fft: Arc<dyn Fft<f32>>,
    hann: Vec<f32>,
    fft_buf: Vec<Complex<f32>>,
    fft_scratch: Vec<Complex<f32>>,
}

impl Default for SpectrogramExtractor {
    fn default() -> Self {
        Self::new()
    }
}

impl SpectrogramExtractor {
    pub fn new() -> Self {
        let mut planner = FftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(MPM_WINDOW_SIZE);
        let scratch_len = fft.get_inplace_scratch_len();
        let hann = (0..MPM_WINDOW_SIZE)
            .map(|i| {
                0.5 * (1.0
                    - (2.0 * std::f32::consts::PI * i as f32 / (MPM_WINDOW_SIZE - 1) as f32).cos())
            })
            .collect();
        Self {
            fft,
            hann,
            fft_buf: vec![Complex::new(0.0, 0.0); MPM_WINDOW_SIZE],
            fft_scratch: vec![Complex::new(0.0, 0.0); scratch_len],
        }
    }

    /// Compute a 64-bin `0..=5 kHz` log-magnitude slice (`0..=255`). Zero heap allocations.
    pub fn analyze(&mut self, samples: &[f32], sample_rate: f32) -> [u8; SPECTROGRAM_BINS] {
        let mut out = [0_u8; SPECTROGRAM_BINS];
        if samples.len() < MPM_WINDOW_SIZE || !sample_rate.is_finite() || sample_rate <= 0.0 {
            return out;
        }

        let norm = 2.0 / MPM_WINDOW_SIZE as f32;
        for (i, (&s, &w)) in samples[..MPM_WINDOW_SIZE].iter().zip(self.hann.iter()).enumerate() {
            let clean = if s.is_finite() { s } else { 0.0 };
            self.fft_buf[i] = Complex::new(clean * w, 0.0);
        }
        self.fft
            .process_with_scratch(&mut self.fft_buf, &mut self.fft_scratch);

        let nyquist = sample_rate * 0.5;
        let hz_per_fft_bin = sample_rate / MPM_WINDOW_SIZE as f32;
        let hz_per_out_bin = SPECTROGRAM_MAX_HZ / SPECTROGRAM_BINS as f32;
        let max_fft_bin = MPM_WINDOW_SIZE / 2;

        for (b, slot) in out.iter_mut().enumerate() {
            let f_lo = b as f32 * hz_per_out_bin;
            if f_lo >= nyquist {
                *slot = 0;
                continue;
            }
            let f_hi = ((b + 1) as f32 * hz_per_out_bin).min(nyquist);
            let k_lo = ((f_lo / hz_per_fft_bin).floor() as usize).clamp(1, max_fft_bin - 1);
            let k_hi = ((f_hi / hz_per_fft_bin).ceil() as usize).clamp(k_lo + 1, max_fft_bin);

            let mut peak_mag = 0.0_f32;
            for c in &self.fft_buf[k_lo..k_hi] {
                let m = c.norm() * norm;
                if m > peak_mag {
                    peak_mag = m;
                }
            }
            let db = if peak_mag <= 1.0e-6 {
                -120.0
            } else {
                20.0 * peak_mag.log10()
            };
            // Map -75 dB .. -8 dB -> 0 .. 255
            let scaled = ((db + 75.0) / 67.0).clamp(0.0, 1.0);
            *slot = (scaled * 255.0).round() as u8;
        }

        out
    }
}
