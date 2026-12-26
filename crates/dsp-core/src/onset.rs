//! Vowel-on-the-beat onset detector, onset grace window (80–120 ms), and scoop tracker.
//!
//! Avoids heavy speech-to-text ML by detecting when harmonic periodicity (`clarity`)
//! crosses `0.85` (voiced vowel onset) relative to the deterministic MIDI beat clock.

use serde::{Deserialize, Serialize};

use crate::CLARITY_VOICED_THRESHOLD;

/// Configuration for vowel onset & grace window tracking.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OnsetConfig {
    pub sample_rate: f32,
    /// Clarity threshold to trigger a voiced vowel onset (default `0.85`).
    pub onset_clarity_threshold: f32,
    /// Lower clarity threshold with hysteresis to release voiced state (default `0.72`).
    pub release_clarity_threshold: f32,
    /// Unvoiced duration in ms required before re-arming a new onset (prevents chatter).
    pub release_hold_ms: f32,
    /// Grace window duration in ms excluded from pitch-error penalties (`80–120 ms`).
    pub grace_window_ms: f32,
    /// Pitch jump in cents during legato singing that triggers a fresh melodic note onset.
    pub legato_jump_cents: f32,
}

impl Default for OnsetConfig {
    fn default() -> Self {
        Self {
            sample_rate: crate::DEFAULT_SAMPLE_RATE,
            onset_clarity_threshold: CLARITY_VOICED_THRESHOLD,
            release_clarity_threshold: 0.72,
            release_hold_ms: 25.0,
            grace_window_ms: 100.0,
            legato_jump_cents: 130.0,
        }
    }
}

/// Event emitted when a voiced vowel onset is detected.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct VowelOnsetEvent {
    /// Sample-clock timestamp of the detected vowel onset.
    pub onset_sample: u64,
    /// Signed timing error vs expected MIDI beat in ms (`< 0` early, `> 0` late).
    pub timing_error_ms: Option<f32>,
    /// Initial pitch at attack in MIDI notes.
    pub initial_midi: f32,
}

/// Summary emitted once the onset grace window finishes and pitch stabilizes.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct ScoopMeasurement {
    /// Sample timestamp of the onset this scoop belongs to.
    pub onset_sample: u64,
    /// Initial pitch during the first ~20 ms of phonation.
    pub attack_midi: f32,
    /// Stabilized pitch right after the grace window.
    pub settled_midi: f32,
    /// Signed scoop distance in cents (`settled - attack`; positive = scooped up from below).
    pub scoop_cents: f32,
}

/// Per-frame output from the onset tracker.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct OnsetFrameState {
    /// True if currently in a voiced vowel segment.
    pub is_voiced: bool,
    /// True if inside the `80–120 ms` onset grace window (exclude from pitch-error penalty).
    pub in_grace_window: bool,
    /// Newly detected vowel onset on this frame, if any.
    pub onset_event: Option<VowelOnsetEvent>,
    /// Newly completed scoop measurement (emitted once per note after stabilization).
    pub scoop_measurement: Option<ScoopMeasurement>,
}

const MAX_SCOOP_SAMPLES: usize = 64;

/// Tracks voiced vowel onsets, onset grace window, and scoop distance.
/// Zero heap allocations after construction.
pub struct OnsetTracker {
    config: OnsetConfig,
    is_voiced: bool,
    below_release_since: Option<u64>,
    current_onset_sample: Option<u64>,
    attack_pitches: [f32; MAX_SCOOP_SAMPLES],
    attack_len: usize,
    settled_pitches: [f32; MAX_SCOOP_SAMPLES],
    settled_len: usize,
    scoop_emitted: bool,
    last_midi: Option<f32>,
}

impl OnsetTracker {
    pub fn new(mut config: OnsetConfig) -> Self {
        if !config.sample_rate.is_finite() || config.sample_rate < 8_000.0 {
            config.sample_rate = crate::DEFAULT_SAMPLE_RATE;
        } else {
            config.sample_rate = config.sample_rate.min(384_000.0);
        }
        Self {
            config,
            is_voiced: false,
            below_release_since: None,
            current_onset_sample: None,
            attack_pitches: [0.0; MAX_SCOOP_SAMPLES],
            attack_len: 0,
            settled_pitches: [0.0; MAX_SCOOP_SAMPLES],
            settled_len: 0,
            scoop_emitted: false,
            last_midi: None,
        }
    }

    pub fn reset(&mut self) {
        self.is_voiced = false;
        self.below_release_since = None;
        self.current_onset_sample = None;
        self.attack_len = 0;
        self.settled_len = 0;
        self.scoop_emitted = false;
        self.last_midi = None;
    }

    /// Process one analysis frame at `sample_time`.
    ///
    /// `expected_beat_sample` is the sample timestamp of the nearest/current target MIDI note
    /// onset, if a musical exercise is active.
    pub fn process(
        &mut self,
        sample_time: u64,
        clarity: f32,
        midi: Option<f32>,
        expected_beat_sample: Option<u64>,
    ) -> OnsetFrameState {
        let clarity = if clarity.is_finite() { clarity } else { 0.0 };
        let midi = midi.filter(|m| m.is_finite());

        let release_hold_samples =
            (self.config.release_hold_ms.max(0.0) * 0.001 * self.config.sample_rate) as u64;
        let grace_samples =
            (self.config.grace_window_ms.max(0.0) * 0.001 * self.config.sample_rate) as u64;
        let attack_window_samples = (0.025 * self.config.sample_rate) as u64;
        let settle_window_end = grace_samples + (0.055 * self.config.sample_rate) as u64;

        let mut onset_event = None;
        let mut scoop_measurement = None;

        if !self.is_voiced {
            if clarity >= self.config.onset_clarity_threshold {
                if let Some(m) = midi {
                    self.trigger_onset(sample_time, m, expected_beat_sample, &mut onset_event);
                }
            }
        } else {
            // Check for release (unvoiced gap or drop below release clarity threshold).
            let clearly_unvoiced = midi.is_none() || clarity < self.config.release_clarity_threshold;
            if clearly_unvoiced {
                let start = *self.below_release_since.get_or_insert(sample_time);
                if sample_time.saturating_sub(start) >= release_hold_samples {
                    self.is_voiced = false;
                    self.below_release_since = None;
                    self.current_onset_sample = None;
                    self.last_midi = None;
                    return OnsetFrameState::default();
                }
            } else {
                self.below_release_since = None;

                if let Some(m) = midi {
                    // Detect legato pitch change to a new note (>= legato_jump_cents).
                    if let Some(prev) = self.last_midi {
                        let jump_cents = ((m - prev) * 100.0).abs();
                        if jump_cents >= self.config.legato_jump_cents
                            && clarity >= self.config.onset_clarity_threshold
                        {
                            self.trigger_onset(
                                sample_time,
                                m,
                                expected_beat_sample,
                                &mut onset_event,
                            );
                        }
                    }
                    self.last_midi = Some(m);
                }
            }
        }

        let mut in_grace_window = false;
        if self.is_voiced {
            if let Some(onset_sample) = self.current_onset_sample {
                let elapsed = sample_time.saturating_sub(onset_sample);
                in_grace_window = elapsed < grace_samples;

                // Only collect voiced, high-clarity frames into attack/settled buffers.
                if clarity >= self.config.release_clarity_threshold {
                    if let Some(m) = midi {
                        if elapsed <= attack_window_samples {
                            if self.attack_len < MAX_SCOOP_SAMPLES {
                                self.attack_pitches[self.attack_len] = m;
                                self.attack_len += 1;
                            }
                        } else if elapsed >= grace_samples
                            && elapsed <= settle_window_end
                            && self.settled_len < MAX_SCOOP_SAMPLES
                        {
                            self.settled_pitches[self.settled_len] = m;
                            self.settled_len += 1;
                        }
                    }
                }

                if !self.scoop_emitted
                    && elapsed > settle_window_end
                    && self.attack_len > 0
                    && self.settled_len > 0
                {
                    let attack_midi = median(&mut self.attack_pitches[..self.attack_len]);
                    let settled_midi = median(&mut self.settled_pitches[..self.settled_len]);
                    scoop_measurement = Some(ScoopMeasurement {
                        onset_sample,
                        attack_midi,
                        settled_midi,
                        scoop_cents: (settled_midi - attack_midi) * 100.0,
                    });
                    self.scoop_emitted = true;
                }
            }
        }

        OnsetFrameState {
            is_voiced: self.is_voiced,
            in_grace_window,
            onset_event,
            scoop_measurement,
        }
    }

    fn trigger_onset(
        &mut self,
        sample_time: u64,
        midi: f32,
        expected_beat_sample: Option<u64>,
        out_event: &mut Option<VowelOnsetEvent>,
    ) {
        self.is_voiced = true;
        self.below_release_since = None;
        self.current_onset_sample = Some(sample_time);
        self.attack_len = 0;
        self.settled_len = 0;
        // Note: the onset frame itself is pushed once in process() below (elapsed == 0).
        self.scoop_emitted = false;
        self.last_midi = Some(midi);

        let timing_error_ms = expected_beat_sample.map(|expected| {
            let diff_samples = sample_time as i64 - expected as i64;
            (diff_samples as f32 / self.config.sample_rate) * 1000.0
        });

        *out_event = Some(VowelOnsetEvent {
            onset_sample: sample_time,
            timing_error_ms,
            initial_midi: midi,
        });
    }
}

fn median(values: &mut [f32]) -> f32 {
    values.sort_by(|a, b| a.total_cmp(b));
    let mid = values.len() / 2;
    if values.len() % 2 == 1 {
        values[mid]
    } else {
        0.5 * (values[mid - 1] + values[mid])
    }
}
