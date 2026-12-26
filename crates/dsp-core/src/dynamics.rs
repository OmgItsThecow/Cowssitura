//! Volume-vs.-pitch coupling tracker.
//!
//! Tracks short-term RMS (dBFS) alongside fundamental pitch (`midi`) to detect
//! beginner volume spikes (`+dB/semitone` yelling reflex on ascending notes).

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

/// Configuration for volume-vs-pitch coupling analysis.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DynamicsConfig {
    /// Minimum pitch span in semitones before flagging a slope.
    pub min_pitch_span_semitones: f32,
    /// Minimum voiced frames required for regression.
    pub min_samples: usize,
    /// Slope threshold in dB per ascending semitone above which the yelling reflex triggers.
    pub yelling_slope_db_per_semitone: f32,
    /// Minimum Pearson correlation coefficient `r` to avoid false positives on unrelated crescendos.
    pub min_correlation_r: f32,
    /// Maximum sliding window of voiced observations kept for phrase-level tracking.
    pub max_observations: usize,
}

impl Default for DynamicsConfig {
    fn default() -> Self {
        Self {
            min_pitch_span_semitones: 3.0,
            min_samples: 12,
            yelling_slope_db_per_semitone: 1.5,
            min_correlation_r: 0.65,
            max_observations: 1500,
        }
    }
}

/// Summary of pitch-volume coupling over the active phrase or ascending run.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct CouplingMetrics {
    /// Linear regression slope (`dB / semitone`).
    pub db_per_semitone: f32,
    /// Pearson correlation `r` in `[-1.0, 1.0]` between MIDI pitch and dBFS.
    pub correlation_r: f32,
    /// Pitch span covered in semitones.
    pub pitch_span_semitones: f32,
    /// Number of voiced frames included.
    pub sample_count: usize,
    /// True when ascending notes show an unhealthy yelling/pushing volume spike.
    pub yelling_reflex_flagged: bool,
}

/// Tracks short-term RMS alongside `f0` to detect ascending volume spikes.
pub struct PitchVolumeCoupler {
    config: DynamicsConfig,
    /// Pairs of `(midi, rms_dbfs)` collected during a phrase.
    observations: VecDeque<(f32, f32)>,
    smoothed_dbfs: Option<f32>,
}

impl PitchVolumeCoupler {
    pub fn new(mut config: DynamicsConfig) -> Self {
        config.max_observations = config.max_observations.max(1);
        config.min_samples = config.min_samples.max(2);
        let cap = config.max_observations;
        Self {
            config,
            observations: VecDeque::with_capacity(cap),
            smoothed_dbfs: None,
        }
    }

    pub fn reset(&mut self) {
        self.observations.clear();
        self.smoothed_dbfs = None;
    }

    /// Push one frame (`Some(midi)` if voiced, plus current short-term `rms_dbfs`).
    pub fn push(&mut self, midi: Option<f32>, rms_dbfs: f32) -> CouplingMetrics {
        // Only smooth and record on voiced finite frames so silence doesn't drag down the baseline.
        if let Some(m) = midi {
            if m.is_finite() && rms_dbfs.is_finite() {
                let alpha = 0.12_f32;
                let db = match self.smoothed_dbfs {
                    Some(prev) => prev + alpha * (rms_dbfs - prev),
                    None => rms_dbfs,
                };
                self.smoothed_dbfs = Some(db);
                if self.observations.len() >= self.config.max_observations {
                    self.observations.pop_front();
                }
                self.observations.push_back((m, db));
            }
        }

        self.metrics()
    }

    /// Compute current coupling metrics across collected observations.
    pub fn metrics(&self) -> CouplingMetrics {
        let n = self.observations.len();
        if n < self.config.min_samples {
            return CouplingMetrics {
                sample_count: n,
                ..Default::default()
            };
        }

        let mut min_m = f32::INFINITY;
        let mut max_m = f32::NEG_INFINITY;
        let mut sum_x = 0.0_f64;
        let mut sum_y = 0.0_f64;

        for &(m, db) in &self.observations {
            min_m = min_m.min(m);
            max_m = max_m.max(m);
            sum_x += m as f64;
            sum_y += db as f64;
        }

        let span = max_m - min_m;
        if span < self.config.min_pitch_span_semitones {
            return CouplingMetrics {
                pitch_span_semitones: span,
                sample_count: n,
                ..Default::default()
            };
        }

        let mean_x = sum_x / n as f64;
        let mean_y = sum_y / n as f64;

        let mut sxx = 0.0_f64;
        let mut syy = 0.0_f64;
        let mut sxy = 0.0_f64;

        for &(m, db) in &self.observations {
            let dx = m as f64 - mean_x;
            let dy = db as f64 - mean_y;
            sxx += dx * dx;
            syy += dy * dy;
            sxy += dx * dy;
        }

        if sxx < 1.0e-9 {
            return CouplingMetrics {
                pitch_span_semitones: span,
                sample_count: n,
                ..Default::default()
            };
        }

        let slope = (sxy / sxx) as f32;
        let r = if syy > 1.0e-9 {
            (sxy / (sxx * syy).sqrt()).clamp(-1.0, 1.0) as f32
        } else {
            0.0
        };

        let yelling_reflex_flagged = slope >= self.config.yelling_slope_db_per_semitone
            && r >= self.config.min_correlation_r;

        CouplingMetrics {
            db_per_semitone: slope,
            correlation_r: r,
            pitch_span_semitones: span,
            sample_count: n,
            yelling_reflex_flagged,
        }
    }
}
