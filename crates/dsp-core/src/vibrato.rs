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
    pub fn new(config: VibratoConfig) -> Self {
        let center_window_frames =
            ((config.center_window_ms * 0.001 * config.frame_rate_hz).round() as usize).max(3);
        let analysis_window_frames =
            ((config.analysis_window_ms * 0.001 * config.frame_rate_hz).round() as usize)
                .max(center_window_frames);
        let unvoiced_reset_frames =
            ((config.unvoiced_reset_ms * 0.001 * config.frame_rate_hz).round() as usize).max(1);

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
        let midi = match raw_midi {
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

        // Measure positive-going zero crossings (with fractional linear interpolation)
        // using stack-only storage (zero heap allocations).
        let mut periods = [0.0_f32; 32];
        let mut period_count = 0usize;
        let mut prev_crossing: Option<f32> = None;
        let mut prev = self.detrended_cents[0] - mean;

        for (i, &val) in self.detrended_cents.iter().enumerate().take(len).skip(1) {
            let curr = val - mean;
            if prev <= 0.0 && curr > 0.0 {
                let frac = if (curr - prev).abs() > 1.0e-6 {
                    -prev / (curr - prev)
                } else {
                    0.0
                };
                let crossing = (i - 1) as f32 + frac;
                if let Some(pc) = prev_crossing {
                    let p = crossing - pc;
                    if p > 1.0 && period_count < periods.len() {
                        periods[period_count] = p;
                        period_count += 1;
                    }
                }
                prev_crossing = Some(crossing);
            }
            prev = curr;
        }

        if period_count == 0 {
            return (false, 0.0, 0.0);
        }

        let active_periods = &periods[..period_count];
        let mean_period = active_periods.iter().copied().sum::<f32>() / period_count as f32;
        let rate_hz = self.config.frame_rate_hz / mean_period;

        if rate_hz < self.config.min_rate_hz || rate_hz > self.config.max_rate_hz {
            return (false, 0.0, 0.0);
        }

        // Reject irregular pitch wobble: period std dev should be < 35% of mean period.
        if period_count >= 2 {
            let var = active_periods
                .iter()
                .map(|&p| (p - mean_period) * (p - mean_period))
                .sum::<f32>()
                / period_count as f32;
            let cv = var.sqrt() / mean_period;
            if cv > 0.35 {
                return (false, 0.0, 0.0);
            }
        }

        (true, rate_hz, extent_cents)
    }
}
