//! Vibrato-aware pitch center separation.
//!
//! Separates a singer's perceived center pitch (~200 ms moving average) from
//! healthy vocal vibrato oscillation (4.5–7.5 Hz) so natural vibrato is
//! recognized and rewarded rather than penalized as pitch error.

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

/// Configuration for the vibrato tracker.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VibratoConfig {
    /// Frame rate of incoming pitch observations (`sample_rate / hop_size`, ~187.5 Hz).
    pub frame_rate_hz: f32,
    /// Moving-average window for center pitch estimation in milliseconds (~200 ms).
    pub center_window_ms: f32,
    /// Analysis window for vibrato rate & extent estimation in milliseconds (~450 ms).
    pub analysis_window_ms: f32,
    /// Minimum healthy vocal vibrato rate in Hz.
    pub min_rate_hz: f32,
    /// Maximum healthy vocal vibrato rate in Hz.
    pub max_rate_hz: f32,
    /// Minimum vibrato half-peak-to-peak extent in cents to classify as vibrato.
    pub min_extent_cents: f32,
    /// Maximum vibrato half-peak-to-peak extent in cents (above this is trill/wobble).
    pub max_extent_cents: f32,
    /// Pitch jump threshold in cents that resets the moving window (new target note).
    pub note_jump_reset_cents: f32,
    /// Unvoiced gap duration in milliseconds that resets the window.
    pub unvoiced_reset_ms: f32,
}

impl Default for VibratoConfig {
    fn default() -> Self {
        Self {
            frame_rate_hz: crate::DEFAULT_SAMPLE_RATE / crate::MPM_HOP_SIZE as f32,
            center_window_ms: 200.0,
            analysis_window_ms: 450.0,
            min_rate_hz: 4.5,
            max_rate_hz: 7.5,
            min_extent_cents: 15.0,
            max_extent_cents: 130.0,
            note_jump_reset_cents: 150.0,
            unvoiced_reset_ms: 60.0,
        }
    }
}

/// Output of vibrato-aware pitch center tracking for a single frame.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct VibratoState {
    /// Raw instantaneous MIDI pitch for this frame.
    pub raw_midi: Option<f32>,
    /// ~200 ms vibrato-compensated perceived center pitch (MIDI).
    pub center_midi: Option<f32>,
    /// Instantaneous deviation from `center_midi` in cents.
    pub deviation_cents: f32,
    /// True when steady periodic vibrato within `4.5–7.5 Hz` is detected.
    pub is_vibrato_active: bool,
    /// Estimated vibrato rate in Hz (`0.0` when inactive).
    pub rate_hz: f32,
    /// Estimated vibrato extent (±cents from center, `0.0` when inactive).
    pub extent_cents: f32,
}

/// Stateful vibrato separator operating at the MPM hop rate.
pub struct VibratoTracker {
    config: VibratoConfig,
    center_window_frames: usize,
    analysis_window_frames: usize,
    unvoiced_reset_frames: usize,
    midi_history: VecDeque<f32>,
    detrended_cents: VecDeque<f32>,
    unvoiced_run: usize,
}

impl VibratoTracker {
    pub fn new(mut config: VibratoConfig) -> Self {
        let def = VibratoConfig::default();
        config.frame_rate_hz = if config.frame_rate_hz.is_finite() {
            config.frame_rate_hz.clamp(10.0, 2000.0)
        } else {
            def.frame_rate_hz
        };
        config.center_window_ms = if config.center_window_ms.is_finite() {
            config.center_window_ms.clamp(20.0, 2000.0)
        } else {
            def.center_window_ms
        };
        config.analysis_window_ms = if config.analysis_window_ms.is_finite() {
            config.analysis_window_ms.clamp(config.center_window_ms, 4000.0)
        } else {
            def.analysis_window_ms.max(config.center_window_ms)
        };
        config.unvoiced_reset_ms = if config.unvoiced_reset_ms.is_finite() {
            config.unvoiced_reset_ms.clamp(5.0, 1000.0)
        } else {
            def.unvoiced_reset_ms
        };

        let center_window_frames =
            ((config.center_window_ms * 0.001 * config.frame_rate_hz).round() as usize)
                .clamp(3, 4096);
        let analysis_window_frames =
            ((config.analysis_window_ms * 0.001 * config.frame_rate_hz).round() as usize)
                .clamp(center_window_frames, 8192);
        let unvoiced_reset_frames =
            ((config.unvoiced_reset_ms * 0.001 * config.frame_rate_hz).round() as usize)
                .clamp(1, 2048);

        Self {
            config,
            center_window_frames,
            analysis_window_frames,
            unvoiced_reset_frames,
            midi_history: VecDeque::with_capacity(center_window_frames + 1),
            detrended_cents: VecDeque::with_capacity(analysis_window_frames + 1),
            unvoiced_run: 0,
        }
    }

    pub fn reset(&mut self) {
        self.midi_history.clear();
        self.detrended_cents.clear();
        self.unvoiced_run = 0;
    }

    /// Push one pitch frame (`Some(midi)` if voiced, `None` if unvoiced).
    pub fn push(&mut self, raw_midi: Option<f32>) -> VibratoState {
        let midi = match raw_midi.filter(|m| m.is_finite()) {
            Some(m) => {
                self.unvoiced_run = 0;
                m
            }
            None => {
                self.unvoiced_run += 1;
                if self.unvoiced_run >= self.unvoiced_reset_frames {
                    self.reset();
                }
                return VibratoState::default();
            }
        };

        // Reset moving average on large intentional note jumps (> 150 cents).
        if let Some(&prev_last) = self.midi_history.back() {
            let jump_cents = ((midi - prev_last) * 100.0).abs();
            if jump_cents > self.config.note_jump_reset_cents {
                self.midi_history.clear();
                self.detrended_cents.clear();
            }
        }

        if self.midi_history.len() == self.center_window_frames {
            self.midi_history.pop_front();
        }
        self.midi_history.push_back(midi);

        let sum: f64 = self.midi_history.iter().map(|&v| v as f64).sum();
        let center_midi = (sum / self.midi_history.len() as f64) as f32;
        let deviation_cents = (midi - center_midi) * 100.0;

        if self.detrended_cents.len() == self.analysis_window_frames {
            self.detrended_cents.pop_front();
        }
        self.detrended_cents.push_back(deviation_cents);

        let (is_vibrato_active, rate_hz, extent_cents) = self.estimate_vibrato();

        VibratoState {
            raw_midi: Some(midi),
            center_midi: Some(center_midi),
            deviation_cents,
            is_vibrato_active,
            rate_hz,
            extent_cents,
        }
    }

    fn estimate_vibrato(&self) -> (bool, f32, f32) {
        let len = self.detrended_cents.len();
        // Need at least ~320 ms of sustained phonation to measure >= 1.5 cycles at 4.5 Hz.
        let min_frames = ((0.32 * self.config.frame_rate_hz) as usize).max(16);
        if len < min_frames {
            return (false, 0.0, 0.0);
        }

        // Remove residual mean over the analysis window.
        let mean: f32 = self.detrended_cents.iter().copied().sum::<f32>() / len as f32;

        // Compute RMS amplitude -> equivalent sinusoidal half-peak-to-peak extent = sqrt(2) * rms.
        let mut sum_sq = 0.0_f32;
        for &v in &self.detrended_cents {
            let d = v - mean;
            sum_sq += d * d;
        }
        let rms_cents = (sum_sq / len as f32).sqrt();
        let extent_cents = rms_cents * std::f32::consts::SQRT_2;

        if extent_cents < self.config.min_extent_cents
            || extent_cents > self.config.max_extent_cents
        {
            return (false, 0.0, 0.0);
        }

        // Measure alternating half-period crossings after 3-tap smoothing and Schmitt-trigger
        // hysteresis (±25% of RMS) so small MPM pitch jitter cannot fabricate bogus crossings.
        // Using half-periods gives >= 2 intervals even at 4.5 Hz inside a 320–450 ms window,
        // ensuring the regularity CV check always runs.
        let hyst = (rms_cents * 0.25).max(3.0);
        let min_half_period =
            (self.config.frame_rate_hz / (2.0 * self.config.max_rate_hz * 1.4)).max(2.0);
        let mut half_periods = [0.0_f32; 64];
        let mut hp_count = 0usize;
        let mut prev_crossing: Option<f32> = None;
        let mut armed_sign: i8 = 0; // +1 after crossing above +hyst, -1 after crossing below -hyst

        let smoothed = |idx: usize| -> f32 {
            let a = self.detrended_cents[idx.saturating_sub(1)] - mean;
            let b = self.detrended_cents[idx] - mean;
            let c = self.detrended_cents[(idx + 1).min(len - 1)] - mean;
            0.25 * a + 0.5 * b + 0.25 * c
        };

        let mut prev = smoothed(0);
        if prev >= hyst {
            armed_sign = 1;
        } else if prev <= -hyst {
            armed_sign = -1;
        }

        for i in 1..len {
            let curr = smoothed(i);
            let crossed = if armed_sign <= 0 && curr >= hyst {
                armed_sign = 1;
                true
            } else if armed_sign >= 0 && curr <= -hyst {
                armed_sign = -1;
                true
            } else {
                false
            };

            if crossed {
                let target = if armed_sign > 0 { hyst } else { -hyst };
                let frac = if (curr - prev).abs() > 1.0e-6 {
                    ((target - prev) / (curr - prev)).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let crossing = (i - 1) as f32 + frac;
                if let Some(pc) = prev_crossing {
                    let hp = crossing - pc;
                    if hp >= min_half_period && hp_count < half_periods.len() {
                        half_periods[hp_count] = hp;
                        hp_count += 1;
                    }
                }
                prev_crossing = Some(crossing);
            }
            prev = curr;
        }

        // Require at least 2 half-periods so regularity can always be verified.
        if hp_count < 2 {
            return (false, 0.0, 0.0);
        }

        let active_hp = &half_periods[..hp_count];
        let mean_hp = active_hp.iter().copied().sum::<f32>() / hp_count as f32;
        let rate_hz = self.config.frame_rate_hz / (2.0 * mean_hp);

        if rate_hz < self.config.min_rate_hz || rate_hz > self.config.max_rate_hz {
            return (false, 0.0, 0.0);
        }

        // Reject irregular pitch wobble: half-period std dev should be <= 35% of mean.
        let var = active_hp
            .iter()
            .map(|&p| (p - mean_hp) * (p - mean_hp))
            .sum::<f32>()
            / hp_count as f32;
        let cv = var.sqrt() / mean_hp;
        if cv > 0.35 {
            return (false, 0.0, 0.0);
        }

        (true, rate_hz, extent_cents)
    }
}
