//! Vocal Range Profiler: speaking pitch, comfortable low/high bounds,
//! and an adjustable approximate bridge (passaggio) zone.

use serde::{Deserialize, Serialize};

use crate::midi_to_note_name;

/// Approximate vocal tessitura category (heuristic starting point only — always user-adjustable).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VoiceArchetype {
    Bass,
    Baritone,
    Tenor,
    Alto,
    MezzoSoprano,
    Soprano,
}

impl VoiceArchetype {
    pub fn label(self) -> &'static str {
        match self {
            VoiceArchetype::Bass => "Bass",
            VoiceArchetype::Baritone => "Baritone",
            VoiceArchetype::Tenor => "Tenor",
            VoiceArchetype::Alto => "Alto / Contralto",
            VoiceArchetype::MezzoSoprano => "Mezzo-Soprano",
            VoiceArchetype::Soprano => "Soprano",
        }
    }
}

/// Complete vocal profile saved offline and used to auto-transpose exercises safely.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VocalProfile {
    /// Relaxed habitual speaking pitch (MIDI note).
    pub speaking_midi: f32,
    /// Comfortable sustainable low pitch (MIDI note).
    pub comfortable_low_midi: f32,
    /// Comfortable sustainable high pitch (MIDI note).
    pub comfortable_high_midi: f32,
    /// Approximate lower bridge / primo passaggio (MIDI note, adjustable).
    pub passaggio_low_midi: f32,
    /// Approximate upper bridge / secondo passaggio (MIDI note, adjustable).
    pub passaggio_high_midi: f32,
    /// Heuristic voice archetype label.
    pub archetype: VoiceArchetype,
}

impl VocalProfile {
    /// Human-readable summary of range, e.g. `"A2 – G4"`.
    pub fn range_label(&self) -> String {
        format!(
            "{} – {}",
            midi_to_note_name(self.comfortable_low_midi.round() as i32),
            midi_to_note_name(self.comfortable_high_midi.round() as i32)
        )
    }

    /// Safe starting transposition root (MIDI) for vocalises, sitting gently above the bottom
    /// of the comfortable range.
    pub fn safe_warmup_start_midi(&self) -> i32 {
        (self.comfortable_low_midi.round() as i32 + 2).min(self.speaking_midi.round() as i32)
    }

    /// Update the adjustable passaggio bridge zone manually (clamped within the user's range).
    pub fn set_passaggio_zone(&mut self, low_midi: f32, high_midi: f32) {
        let range_lo = if self.comfortable_low_midi.is_finite() {
            self.comfortable_low_midi
        } else {
            40.0
        };
        let range_hi = if self.comfortable_high_midi.is_finite() {
            self.comfortable_high_midi
        } else {
            72.0
        }
        .max(range_lo);

        let safe_low = if low_midi.is_finite() {
            low_midi
        } else {
            self.passaggio_low_midi
        };
        let clamped_low = if safe_low.is_finite() {
            safe_low.clamp(range_lo, range_hi)
        } else {
            range_lo
        };

        let hi_min = clamped_low + 1.0;
        let hi_max = (range_hi + 2.0).max(hi_min);
        let safe_high = if high_midi.is_finite() {
            high_midi
        } else {
            self.passaggio_high_midi
        };
        let clamped_high = if safe_high.is_finite() {
            safe_high.clamp(hi_min, hi_max)
        } else {
            hi_min
        };

        self.passaggio_low_midi = clamped_low;
        self.passaggio_high_midi = clamped_high;
    }
}

/// Accumulates stable voiced frames during the 3-step Vocal Range Profiler wizard.
#[derive(Debug, Default)]
pub struct RangeProfilerSession {
    speaking_samples: Vec<f32>,
    low_samples: Vec<f32>,
    high_samples: Vec<f32>,
}

impl RangeProfilerSession {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.speaking_samples.clear();
        self.low_samples.clear();
        self.high_samples.clear();
    }

    /// Record a voiced frame (`clarity >= 0.85`) during the speaking-pitch step.
    pub fn push_speaking_midi(&mut self, midi: f32) {
        if (36.0..=84.0).contains(&midi) {
            self.speaking_samples.push(midi);
        }
    }

    /// Record a voiced frame during the comfortable-low glide/sustain step.
    pub fn push_low_midi(&mut self, midi: f32) {
        if (33.0..=84.0).contains(&midi) {
            self.low_samples.push(midi);
        }
    }

    /// Record a voiced frame during the comfortable-high glide/sustain step.
    pub fn push_high_midi(&mut self, midi: f32) {
        if (45.0..=96.0).contains(&midi) {
            self.high_samples.push(midi);
        }
    }

    pub fn speaking_count(&self) -> usize {
        self.speaking_samples.len()
    }

    pub fn low_count(&self) -> usize {
        self.low_samples.len()
    }

    pub fn high_count(&self) -> usize {
        self.high_samples.len()
    }

    /// Finalize the vocal profile using robust percentiles to ignore transient glitches.
    pub fn finalize(&self) -> Option<VocalProfile> {
        if self.speaking_samples.len() < 8
            || self.low_samples.len() < 8
            || self.high_samples.len() < 8
        {
            return None;
        }

        let speaking_midi = percentile(&self.speaking_samples, 0.50);
        // 10th percentile for low and 90th percentile for high so single strained spikes don't distort range.
        let mut comfortable_low_midi = percentile(&self.low_samples, 0.10);
        let mut comfortable_high_midi = percentile(&self.high_samples, 0.90);

        if comfortable_low_midi > speaking_midi - 1.0 {
            comfortable_low_midi = speaking_midi - 2.0;
        }
        if comfortable_high_midi < speaking_midi + 5.0 {
            comfortable_high_midi = speaking_midi + 8.0;
        }

        let (archetype, passaggio_low_midi, passaggio_high_midi) =
            estimate_passaggio(speaking_midi, comfortable_low_midi, comfortable_high_midi);

        Some(VocalProfile {
            speaking_midi,
            comfortable_low_midi,
            comfortable_high_midi,
            passaggio_low_midi,
            passaggio_high_midi,
            archetype,
        })
    }
}

/// Estimate initial voice archetype and approximate primo/secondo passaggio bridges (MIDI notes)
/// from speaking pitch and comfortable bounds.
///
/// Standard pedagogical reference midpoints:
/// - Bass:        primo ~A3 (57), secondo ~D4 (62)
/// - Baritone:    primo ~B3 (59), secondo ~E4 (64)
/// - Tenor:       primo ~D4 (62), secondo ~G4 (67)
/// - Alto:        primo ~E4 (64), secondo ~D5 (74) -> primary chest-mix bridge E4–A4 (64–69)
/// - Mezzo:       primo ~F4 (65), secondo ~E5 (76) -> primary chest-mix bridge F4–B4 (65–71)
/// - Soprano:     primo ~F#4 (66), secondo ~F#5 (78) -> primary chest-mix bridge G4–C5 (67–72)
pub fn estimate_passaggio(
    speaking_midi: f32,
    low_midi: f32,
    high_midi: f32,
) -> (VoiceArchetype, f32, f32) {
    let center = 0.5 * (low_midi + high_midi);
    // Blend speaking pitch (strong anatomical indicator) with measured tessitura midpoint.
    let anchor = 0.6 * speaking_midi + 0.4 * (center - 4.0);

    let (archetype, p_low, p_high): (VoiceArchetype, f32, f32) = if anchor < 45.5 {
        (VoiceArchetype::Bass, 57.0, 62.0)
    } else if anchor < 49.5 {
        (VoiceArchetype::Baritone, 59.0, 64.0)
    } else if anchor < 53.5 {
        (VoiceArchetype::Tenor, 62.0, 67.0)
    } else if anchor < 56.5 {
        (VoiceArchetype::Alto, 64.0, 69.0)
    } else if anchor < 59.5 {
        (VoiceArchetype::MezzoSoprano, 65.0, 71.0)
    } else {
        (VoiceArchetype::Soprano, 67.0, 72.0)
    };

    // Keep passaggio markers inside a sensible band relative to measured range,
    // guarding clamp bounds against narrow or non-finite ranges.
    let low_min = if low_midi.is_finite() { low_midi } else { 40.0 };
    let high_max = if high_midi.is_finite() { high_midi } else { 72.0 }.max(low_min + 1.0);
    let band_lo = (low_min + 4.0).min(high_max);
    let band_hi = (high_max - 1.0).max(band_lo);
    let clamped_low = p_low.clamp(band_lo, band_hi);
    let hi_lo = clamped_low + 2.0;
    let hi_hi = (high_max + 2.0).max(hi_lo);
    let clamped_high = p_high.clamp(hi_lo, hi_hi);
    (archetype, clamped_low, clamped_high)
}

fn percentile(values: &[f32], q: f32) -> f32 {
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let idx = ((sorted.len() - 1) as f32 * q.clamp(0.0, 1.0)).round() as usize;
    sorted[idx]
}
