//! Phase 2 Vocalise, Harmonic Ear Training & Pedagogical Phrase Evaluation Engine.
//!
//! Pure, deterministic studio pedagogy logic:
//! - Built-in library of SOVT glides, harmonic ear-training drills, and chromatic vocalises
//! - Safe auto-transposition stepping chromatically within the singer's `VocalProfile`
//! - Vibrato-aware, onset-grace-respecting wide-corridor scoring (never karaoke razor-lines)

use serde::{Deserialize, Serialize};

use crate::midi_to_note_name;
use crate::profiler::VocalProfile;

/// Category of vocal studio exercise.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExerciseCategory {
    /// SOVT warmups, sirens, and glides scored on continuity & smoothness.
    SovtGlide,
    /// Harmonic ear training: sing target chord tones over sustained harmonic pad/piano.
    HarmonicEar,
    /// Call-and-response ear motif (piano plays motif, breath cue, singer echoes).
    CallAndResponse,
    /// Classic chromatic vocalises (`1-3-5-3-1`, `5-4-3-2-1`, octave arpeggios).
    ChromaticVocalise,
}

/// Chord quality played during Contextualize and sustained harmonic backing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChordQuality {
    Major,
    Minor,
    Dominant7,
}

impl ChordQuality {
    /// Semitone intervals relative to root for chord voicing.
    pub fn intervals(self) -> &'static [i32] {
        match self {
            ChordQuality::Major => &[0, 4, 7],
            ChordQuality::Minor => &[0, 3, 7],
            ChordQuality::Dominant7 => &[0, 4, 7, 10],
        }
    }
}

/// A target note or glide anchor within an exercise phrase, expressed in beats and
/// semitone offsets relative to the exercise's current `root_midi`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TargetSegment {
    /// Start beat within the singing phase (`0.0` = beat 1 of singing).
    pub start_beat: f32,
    /// Duration in beats.
    pub duration_beats: f32,
    /// Target pitch offset from `root_midi` at segment start (semitones).
    pub start_semitone: f32,
    /// Target pitch offset at segment end (equals `start_semitone` for held notes; differs for glides).
    pub end_semitone: f32,
    /// Optional syllable or degree cue shown inside the corridor (e.g. `"Mum"`, `"3rd"`).
    pub label: String,
}

/// Full definition of a studio vocal exercise.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExerciseSpec {
    pub id: String,
    pub title: String,
    pub category: ExerciseCategory,
    pub phonetic_prompt: String,
    pub coaching_tip: String,
    pub default_bpm: f32,
    /// Beats allocated to the Contextualize chord / call phase.
    pub context_beats: f32,
    /// Beats allocated to the Audiate & Breathe count-in (`2–4` beats).
    pub default_breath_beats: u32,
    /// Total beats in the Singing phase.
    pub sing_beats: f32,
    /// Wide cent tolerance corridor half-width (typically `40.0` cents).
    pub corridor_cents: f32,
    pub chord_quality: ChordQuality,
    /// Whether the reference piano gently guides the melody by default (off for ear training).
    pub guide_melody_default: bool,
    /// Whether Blind / Delayed Reveal is recommended by default.
    pub blind_mode_default: bool,
    pub segments: Vec<TargetSegment>,
}

impl ExerciseSpec {
    /// Lowest and highest semitone offsets required by this exercise relative to `root_midi`.
    pub fn semitone_bounds(&self) -> (f32, f32) {
        let mut lo = 0.0_f32;
        let mut hi = 0.0_f32;
        for seg in &self.segments {
            lo = lo.min(seg.start_semitone).min(seg.end_semitone);
            hi = hi.max(seg.start_semitone).max(seg.end_semitone);
        }
        (lo, hi)
    }

    /// Evaluate the ideal target MIDI pitch at `beat` inside the singing phase (`None` in rests).
    pub fn target_midi_at_beat(&self, root_midi: i32, beat: f32) -> Option<f32> {
        if !beat.is_finite() {
            return None;
        }
        // Prefer half-open [start, end) so contiguous segment boundaries match the newly starting note.
        let mut boundary_match: Option<f32> = None;
        for seg in &self.segments {
            let end = seg.start_beat + seg.duration_beats;
            if beat >= seg.start_beat && beat < end {
                let frac = if seg.duration_beats > 1e-4 {
                    ((beat - seg.start_beat) / seg.duration_beats).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let offset =
                    seg.start_semitone + (seg.end_semitone - seg.start_semitone) * frac;
                return Some(root_midi as f32 + offset);
            } else if (beat - end).abs() <= 1e-5 && beat >= seg.start_beat {
                boundary_match = Some(root_midi as f32 + seg.end_semitone);
            }
        }
        boundary_match
    }
}

/// One step in a chromatic auto-transposing workout sequence.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChromaticStep {
    pub step_index: usize,
    pub root_midi: i32,
    pub key_name: String,
    /// True if any target note in this key crosses the singer's passaggio bridge zone.
    pub touches_passaggio: bool,
    /// True on steps > 0 so the accompaniment plays a `V7 -> I` half-step modulation cue.
    pub use_v7_modulation: bool,
}

/// Built-in offline library of authentic studio exercises covering all Phase 2 categories.
pub fn builtin_exercises() -> Vec<ExerciseSpec> {
    vec![
        // 1. Warmups / SOVT Sirens & Glides
        ExerciseSpec {
            id: "sovt-5-siren".into(),
            title: "SOVT 5-Tone Siren".into(),
            category: ExerciseCategory::SovtGlide,
            phonetic_prompt: "Brr (Lip Trill) or Straw".into(),
            coaching_tip: "Keep steady, gentle airflow across two full waves without breaks or pushes.".into(),
            default_bpm: 78.0,
            context_beats: 2.0,
            default_breath_beats: 3,
            sing_beats: 12.0,
            corridor_cents: 55.0,
            chord_quality: ChordQuality::Major,
            guide_melody_default: false,
            blind_mode_default: false,
            segments: vec![
                TargetSegment {
                    start_beat: 0.0,
                    duration_beats: 3.0,
                    start_semitone: 0.0,
                    end_semitone: 7.0,
                    label: "Glide Up (1 → 5)".into(),
                },
                TargetSegment {
                    start_beat: 3.0,
                    duration_beats: 3.0,
                    start_semitone: 7.0,
                    end_semitone: 0.0,
                    label: "Glide Down (5 → 1)".into(),
                },
                TargetSegment {
                    start_beat: 6.0,
                    duration_beats: 3.0,
                    start_semitone: 0.0,
                    end_semitone: 7.0,
                    label: "Glide Up (1 → 5)".into(),
                },
                TargetSegment {
                    start_beat: 9.0,
                    duration_beats: 3.0,
                    start_semitone: 7.0,
                    end_semitone: 0.0,
                    label: "Glide Down (5 → 1)".into(),
                },
            ],
        },
        ExerciseSpec {
            id: "sovt-octave-glide".into(),
            title: "Octave Yawn-Sigh Glide".into(),
            category: ExerciseCategory::SovtGlide,
            phonetic_prompt: "Ng → Oo".into(),
            coaching_tip: "Release the jaw and let the voice thin smoothly as you cross your bridge twice.".into(),
            default_bpm: 76.0,
            context_beats: 2.0,
            default_breath_beats: 3,
            sing_beats: 12.0,
            corridor_cents: 60.0,
            chord_quality: ChordQuality::Major,
            guide_melody_default: false,
            blind_mode_default: false,
            segments: vec![
                TargetSegment {
                    start_beat: 0.0,
                    duration_beats: 3.0,
                    start_semitone: 0.0,
                    end_semitone: 12.0,
                    label: "Up (1 → 8)".into(),
                },
                TargetSegment {
                    start_beat: 3.0,
                    duration_beats: 3.0,
                    start_semitone: 12.0,
                    end_semitone: 0.0,
                    label: "Sigh Down (8 → 1)".into(),
                },
                TargetSegment {
                    start_beat: 6.0,
                    duration_beats: 3.0,
                    start_semitone: 0.0,
                    end_semitone: 12.0,
                    label: "Up (1 → 8)".into(),
                },
                TargetSegment {
                    start_beat: 9.0,
                    duration_beats: 3.0,
                    start_semitone: 12.0,
                    end_semitone: 0.0,
                    label: "Sigh Down (8 → 1)".into(),
                },
            ],
        },
        // 2. Harmonic Ear Training
        ExerciseSpec {
            id: "ear-chord-tones".into(),
            title: "Harmonic Chord-Tone Targeting".into(),
            category: ExerciseCategory::HarmonicEar,
            phonetic_prompt: "Ah / Loo".into(),
            coaching_tip: "Hear the chord bloom first, audiate the 3rd and 5th silently, then hold each tone with ease.".into(),
            default_bpm: 72.0,
            context_beats: 3.0,
            default_breath_beats: 3,
            sing_beats: 16.0,
            corridor_cents: 40.0,
            chord_quality: ChordQuality::Major,
            guide_melody_default: false,
            blind_mode_default: true,
            segments: vec![
                TargetSegment {
                    start_beat: 0.0,
                    duration_beats: 4.0,
                    start_semitone: 0.0,
                    end_semitone: 0.0,
                    label: "Root".into(),
                },
                TargetSegment {
                    start_beat: 4.0,
                    duration_beats: 4.0,
                    start_semitone: 4.0,
                    end_semitone: 4.0,
                    label: "Maj 3rd".into(),
                },
                TargetSegment {
                    start_beat: 8.0,
                    duration_beats: 4.0,
                    start_semitone: 7.0,
                    end_semitone: 7.0,
                    label: "5th".into(),
                },
                TargetSegment {
                    start_beat: 12.0,
                    duration_beats: 4.0,
                    start_semitone: 0.0,
                    end_semitone: 0.0,
                    label: "Root".into(),
                },
            ],
        },
        ExerciseSpec {
            id: "ear-dom7-resolve".into(),
            title: "Dominant 7th Ear Lock".into(),
            category: ExerciseCategory::HarmonicEar,
            phonetic_prompt: "Ooh".into(),
            coaching_tip: "Settle into each chord tone and feel the gentle pull of the flat 7th over the V7 chord.".into(),
            default_bpm: 72.0,
            context_beats: 3.0,
            default_breath_beats: 3,
            sing_beats: 16.0,
            corridor_cents: 40.0,
            chord_quality: ChordQuality::Dominant7,
            guide_melody_default: false,
            blind_mode_default: true,
            segments: vec![
                TargetSegment {
                    start_beat: 0.0,
                    duration_beats: 3.0,
                    start_semitone: 0.0,
                    end_semitone: 0.0,
                    label: "Root".into(),
                },
                TargetSegment {
                    start_beat: 3.0,
                    duration_beats: 3.0,
                    start_semitone: 4.0,
                    end_semitone: 4.0,
                    label: "3rd".into(),
                },
                TargetSegment {
                    start_beat: 6.0,
                    duration_beats: 3.0,
                    start_semitone: 7.0,
                    end_semitone: 7.0,
                    label: "5th".into(),
                },
                TargetSegment {
                    start_beat: 9.0,
                    duration_beats: 4.0,
                    start_semitone: 10.0,
                    end_semitone: 10.0,
                    label: "b7th".into(),
                },
                TargetSegment {
                    start_beat: 13.0,
                    duration_beats: 3.0,
                    start_semitone: 0.0,
                    end_semitone: 0.0,
                    label: "Root".into(),
                },
            ],
        },
        ExerciseSpec {
            id: "ear-call-response".into(),
            title: "Call & Response Motif (1–3–5–4–2–1)".into(),
            category: ExerciseCategory::CallAndResponse,
            phonetic_prompt: "Lah".into(),
            coaching_tip: "Listen to the unhurried piano motif without humming along, breathe for 3 beats, then echo it from memory.".into(),
            default_bpm: 80.0,
            context_beats: 10.0,
            default_breath_beats: 3,
            sing_beats: 10.0,
            corridor_cents: 40.0,
            chord_quality: ChordQuality::Major,
            guide_melody_default: false,
            blind_mode_default: true,
            segments: vec![
                TargetSegment { start_beat: 0.0, duration_beats: 1.5, start_semitone: 0.0, end_semitone: 0.0, label: "1".into() },
                TargetSegment { start_beat: 1.5, duration_beats: 1.5, start_semitone: 4.0, end_semitone: 4.0, label: "3".into() },
                TargetSegment { start_beat: 3.0, duration_beats: 2.0, start_semitone: 7.0, end_semitone: 7.0, label: "5".into() },
                TargetSegment { start_beat: 5.0, duration_beats: 1.5, start_semitone: 5.0, end_semitone: 5.0, label: "4".into() },
                TargetSegment { start_beat: 6.5, duration_beats: 1.5, start_semitone: 2.0, end_semitone: 2.0, label: "2".into() },
                TargetSegment { start_beat: 8.0, duration_beats: 2.0, start_semitone: 0.0, end_semitone: 0.0, label: "1".into() },
            ],
        },
        // 3. Classic Chromatic Vocalises
        ExerciseSpec {
            id: "voc-13531-mum".into(),
            title: "5-Tone Triad (1–3–5–3–1 ×2) on \"Mum\"".into(),
            category: ExerciseCategory::ChromaticVocalise,
            phonetic_prompt: "Mum — Mum — Mum — Mum — Mum".into(),
            coaching_tip: "Keep a speech-level, relaxed larynx on the 'M' closure across both connected arches.".into(),
            default_bpm: 88.0,
            context_beats: 2.0,
            default_breath_beats: 3,
            sing_beats: 12.0,
            corridor_cents: 40.0,
            chord_quality: ChordQuality::Major,
            guide_melody_default: true,
            blind_mode_default: false,
            segments: vec![
                TargetSegment { start_beat: 0.0, duration_beats: 1.25, start_semitone: 0.0, end_semitone: 0.0, label: "Mum (1)".into() },
                TargetSegment { start_beat: 1.25, duration_beats: 1.25, start_semitone: 4.0, end_semitone: 4.0, label: "3".into() },
                TargetSegment { start_beat: 2.5, duration_beats: 1.5, start_semitone: 7.0, end_semitone: 7.0, label: "5".into() },
                TargetSegment { start_beat: 4.0, duration_beats: 1.25, start_semitone: 4.0, end_semitone: 4.0, label: "3".into() },
                TargetSegment { start_beat: 5.25, duration_beats: 1.25, start_semitone: 0.0, end_semitone: 0.0, label: "1".into() },
                TargetSegment { start_beat: 6.5, duration_beats: 1.25, start_semitone: 4.0, end_semitone: 4.0, label: "3".into() },
                TargetSegment { start_beat: 7.75, duration_beats: 1.5, start_semitone: 7.0, end_semitone: 7.0, label: "5".into() },
                TargetSegment { start_beat: 9.25, duration_beats: 1.25, start_semitone: 4.0, end_semitone: 4.0, label: "3".into() },
                TargetSegment { start_beat: 10.5, duration_beats: 1.5, start_semitone: 0.0, end_semitone: 0.0, label: "1".into() },
            ],
        },
        ExerciseSpec {
            id: "voc-54321-nay".into(),
            title: "Descending 5-Tone (5–4–3–2–1 ×2) on \"Nay\"".into(),
            category: ExerciseCategory::ChromaticVocalise,
            phonetic_prompt: "Nay — Nay — Nay — Nay — Nay".into(),
            coaching_tip: "Use a gentle, bright 'bratty Nay' focus across both passes to stay connected through your bridge.".into(),
            default_bpm: 90.0,
            context_beats: 2.0,
            default_breath_beats: 3,
            sing_beats: 12.0,
            corridor_cents: 40.0,
            chord_quality: ChordQuality::Major,
            guide_melody_default: true,
            blind_mode_default: false,
            segments: vec![
                TargetSegment { start_beat: 0.0, duration_beats: 1.0, start_semitone: 7.0, end_semitone: 7.0, label: "Nay (5)".into() },
                TargetSegment { start_beat: 1.0, duration_beats: 1.0, start_semitone: 5.0, end_semitone: 5.0, label: "4".into() },
                TargetSegment { start_beat: 2.0, duration_beats: 1.0, start_semitone: 4.0, end_semitone: 4.0, label: "3".into() },
                TargetSegment { start_beat: 3.0, duration_beats: 1.0, start_semitone: 2.0, end_semitone: 2.0, label: "2".into() },
                TargetSegment { start_beat: 4.0, duration_beats: 1.5, start_semitone: 0.0, end_semitone: 0.0, label: "1".into() },
                // 0.5-beat catch breath before second pass
                TargetSegment { start_beat: 6.0, duration_beats: 1.0, start_semitone: 7.0, end_semitone: 7.0, label: "Nay (5)".into() },
                TargetSegment { start_beat: 7.0, duration_beats: 1.0, start_semitone: 5.0, end_semitone: 5.0, label: "4".into() },
                TargetSegment { start_beat: 8.0, duration_beats: 1.0, start_semitone: 4.0, end_semitone: 4.0, label: "3".into() },
                TargetSegment { start_beat: 9.0, duration_beats: 1.0, start_semitone: 2.0, end_semitone: 2.0, label: "2".into() },
                TargetSegment { start_beat: 10.0, duration_beats: 2.0, start_semitone: 0.0, end_semitone: 0.0, label: "1".into() },
            ],
        },
        ExerciseSpec {
            id: "voc-octave-gug".into(),
            title: "Octave Arpeggio (1–3–5–8–8–5–3–1) on \"Gug\"".into(),
            category: ExerciseCategory::ChromaticVocalise,
            phonetic_prompt: "Gug — Gug — Gug — Gug".into(),
            coaching_tip: "Light 'G' onset keeps vocal folds balanced across the octave leap — let the repeated top note feel effortless.".into(),
            default_bpm: 92.0,
            context_beats: 2.0,
            default_breath_beats: 3,
            sing_beats: 14.0,
            corridor_cents: 40.0,
            chord_quality: ChordQuality::Major,
            guide_melody_default: true,
            blind_mode_default: false,
            segments: vec![
                TargetSegment { start_beat: 0.0, duration_beats: 1.5, start_semitone: 0.0, end_semitone: 0.0, label: "1".into() },
                TargetSegment { start_beat: 1.5, duration_beats: 1.5, start_semitone: 4.0, end_semitone: 4.0, label: "3".into() },
                TargetSegment { start_beat: 3.0, duration_beats: 1.5, start_semitone: 7.0, end_semitone: 7.0, label: "5".into() },
                TargetSegment { start_beat: 4.5, duration_beats: 2.0, start_semitone: 12.0, end_semitone: 12.0, label: "8".into() },
                TargetSegment { start_beat: 6.5, duration_beats: 1.5, start_semitone: 12.0, end_semitone: 12.0, label: "8".into() },
                TargetSegment { start_beat: 8.0, duration_beats: 1.5, start_semitone: 7.0, end_semitone: 7.0, label: "5".into() },
                TargetSegment { start_beat: 9.5, duration_beats: 1.5, start_semitone: 4.0, end_semitone: 4.0, label: "3".into() },
                TargetSegment { start_beat: 11.0, duration_beats: 3.0, start_semitone: 0.0, end_semitone: 0.0, label: "1".into() },
            ],
        },
        ExerciseSpec {
            id: "voc-sustained-mah".into(),
            title: "Resonant Sustain (1–3–5–3–1) on \"Mah\"".into(),
            category: ExerciseCategory::ChromaticVocalise,
            phonetic_prompt: "Mah (legato sustain)".into(),
            coaching_tip: "Sing on one smooth, unhurried breath stream; welcome natural vibrato on the sustained 5th.".into(),
            default_bpm: 74.0,
            context_beats: 2.0,
            default_breath_beats: 3,
            sing_beats: 14.0,
            corridor_cents: 42.0,
            chord_quality: ChordQuality::Major,
            guide_melody_default: true,
            blind_mode_default: false,
            segments: vec![
                TargetSegment { start_beat: 0.0, duration_beats: 2.5, start_semitone: 0.0, end_semitone: 0.0, label: "Mah (1)".into() },
                TargetSegment { start_beat: 2.5, duration_beats: 2.5, start_semitone: 4.0, end_semitone: 4.0, label: "3".into() },
                TargetSegment { start_beat: 5.0, duration_beats: 4.0, start_semitone: 7.0, end_semitone: 7.0, label: "5 (sustain)".into() },
                TargetSegment { start_beat: 9.0, duration_beats: 2.0, start_semitone: 4.0, end_semitone: 4.0, label: "3".into() },
                TargetSegment { start_beat: 11.0, duration_beats: 3.0, start_semitone: 0.0, end_semitone: 0.0, label: "1".into() },
            ],
        },
    ]
}

/// Generate a safe chromatic transposition sequence stepping up and back down inside `profile`.
///
/// Guarantees every target note in every step lies inside
/// `[profile.comfortable_low_midi, profile.comfortable_high_midi]`.
pub fn generate_chromatic_plan(
    exercise: &ExerciseSpec,
    profile: &VocalProfile,
) -> Vec<ChromaticStep> {
    let low_bound = if profile.comfortable_low_midi.is_finite() {
        profile.comfortable_low_midi.clamp(24.0, 96.0)
    } else {
        48.0
    };
    let high_bound = if profile.comfortable_high_midi.is_finite() {
        profile.comfortable_high_midi.clamp(low_bound, 108.0)
    } else {
        72.0_f32.max(low_bound)
    };
    let pass_lo = if profile.passaggio_low_midi.is_finite() {
        profile.passaggio_low_midi
    } else {
        low_bound
    };
    let pass_hi = if profile.passaggio_high_midi.is_finite() {
        profile.passaggio_high_midi
    } else {
        high_bound
    };

    let (seg_lo, seg_hi) = exercise.semitone_bounds();
    let min_root = ((low_bound - seg_lo).ceil() as i32).clamp(24, 96);
    let max_root = ((high_bound - seg_hi).floor() as i32).clamp(24, 96);

    // If the singer's comfortable range is narrower than the exercise span (max_root < min_root),
    // anchor at max_root so generated notes never exceed `comfortable_high_midi`.
    let (start_root, peak_root) = if max_root < min_root {
        (max_root, max_root)
    } else {
        // Start gently 1–2 semitones above bottom when range permits; cap ascent to <= 12 semitones
        let start = if max_root >= min_root + 4 {
            min_root + 1
        } else {
            min_root
        };
        let peak = max_root.max(start).min(start + 11);
        (start, peak)
    };

    let mut roots: Vec<i32> = (start_root..=peak_root).collect();
    // Descend gracefully back down 3–4 semitones to settle the voice
    if peak_root > start_root {
        let descend_to = (peak_root - 4).max(start_root);
        for r in (descend_to..peak_root).rev() {
            roots.push(r);
        }
    }

    roots
        .into_iter()
        .enumerate()
        .map(|(idx, root_midi)| {
            let note_lo = root_midi as f32 + seg_lo;
            let note_hi = root_midi as f32 + seg_hi;
            let touches_passaggio = note_hi >= pass_lo && note_lo <= pass_hi;
            ChromaticStep {
                step_index: idx,
                root_midi,
                key_name: midi_to_note_name(root_midi),
                touches_passaggio,
                use_v7_modulation: idx > 0,
            }
        })
        .collect()
}

/// One captured vocal telemetry point recorded during the Singing phase.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct PhrasePoint {
    /// Beat position relative to the start of the Singing phase (`0.0..=sing_beats`).
    pub beat: f32,
    pub raw_midi: Option<f32>,
    pub center_midi: Option<f32>,
    pub clarity: f32,
    pub rms_dbfs: f32,
    pub in_grace_window: bool,
    pub is_vibrato_active: bool,
    pub vibrato_rate_hz: f32,
    pub vibrato_extent_cents: f32,
}

/// Pedagogical phrase evaluation summary (studio-coach framing, not karaoke scoring).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PhraseFeedback {
    /// Percentage (`0.0..=100.0`) of post-grace voiced frames inside the wide target corridor
    /// (or voiced continuity % for SOVT glides).
    pub corridor_percent: f32,
    /// Mean absolute cent deviation of `center_midi` from target corridor center.
    pub mean_abs_cents: f32,
    /// Continuity & contour smoothness (`0.0..=100.0`), primary metric for SOVT glides.
    pub smoothness_percent: f32,
    /// True if healthy vibrato (`4.5–7.5 Hz`) was observed and rewarded during the phrase.
    pub healthy_vibrato_detected: bool,
    /// Average vibrato rate when detected.
    pub avg_vibrato_rate_hz: f32,
    /// Average vibrato extent (±cents) when detected.
    pub avg_vibrato_extent_cents: f32,
    /// True if volume-vs-pitch yelling reflex was detected during ascending notes.
    pub volume_push_flagged: bool,
    /// Number of voiced frames evaluated (excluding onset grace window).
    pub evaluated_frames: usize,
    /// Calm, actionable studio coaching takeaway.
    pub headline: String,
    pub details: Vec<String>,
}

/// Evaluate a completed singing phrase using vibrato-aware center pitch and onset grace exclusion.
pub fn evaluate_phrase(
    exercise: &ExerciseSpec,
    root_midi: i32,
    points: &[PhrasePoint],
    volume_push_flagged: bool,
    last_scoop_cents: Option<f32>,
) -> PhraseFeedback {
    let mut evaluated = 0usize;
    let mut in_corridor = 0usize;
    let mut sum_abs_cents = 0.0_f64;

    let mut vib_frames = 0usize;
    let mut vib_rate_sum = 0.0_f64;
    let mut vib_ext_sum = 0.0_f64;

    // Smoothness / continuity tracking for SOVT glides & legato phrases
    let mut total_active_frames = 0usize;
    let mut voiced_active_frames = 0usize;
    let mut smooth_transitions = 0usize;
    let mut total_transitions = 0usize;
    let mut prev_voiced_midi: Option<f32> = None;

    for pt in points {
        let Some(target_midi) = exercise.target_midi_at_beat(root_midi, pt.beat) else {
            prev_voiced_midi = None;
            continue;
        };

        total_active_frames += 1;

        if let Some(center) = pt.center_midi.or(pt.raw_midi).filter(|v| v.is_finite()) {
            voiced_active_frames += 1;
            if let Some(prev) = prev_voiced_midi {
                total_transitions += 1;
                // Smooth step between consecutive ~5–16 ms frames (< 90 cents jump)
                if ((center - prev) * 100.0).abs() < 90.0 {
                    smooth_transitions += 1;
                }
            }
            prev_voiced_midi = Some(center);

            if pt.is_vibrato_active
                && pt.vibrato_rate_hz.is_finite()
                && pt.vibrato_extent_cents.is_finite()
            {
                vib_frames += 1;
                vib_rate_sum += pt.vibrato_rate_hz as f64;
                vib_ext_sum += pt.vibrato_extent_cents as f64;
            }

            // Exclude 80–120 ms onset grace window from pitch-error scoring!
            if !pt.in_grace_window {
                let err_cents = ((center - target_midi) * 100.0).abs();
                evaluated += 1;
                sum_abs_cents += err_cents as f64;
                if err_cents <= exercise.corridor_cents {
                    in_corridor += 1;
                }
            }
        } else {
            prev_voiced_midi = None;
        }
    }

    let corridor_percent = if evaluated > 0 {
        (in_corridor as f32 / evaluated as f32) * 100.0
    } else {
        0.0
    };
    let mean_abs_cents = if evaluated > 0 {
        (sum_abs_cents / evaluated as f64) as f32
    } else {
        0.0
    };

    let continuity = if total_active_frames > 0 {
        voiced_active_frames as f32 / total_active_frames as f32
    } else {
        0.0
    };
    let transition_smoothness = if total_transitions > 0 {
        smooth_transitions as f32 / total_transitions as f32
    } else {
        continuity
    };
    let smoothness_percent = (0.55 * continuity + 0.45 * transition_smoothness) * 100.0;

    let healthy_vibrato_detected = vib_frames >= 6;
    let avg_vibrato_rate_hz = if vib_frames > 0 {
        (vib_rate_sum / vib_frames as f64) as f32
    } else {
        0.0
    };
    let avg_vibrato_extent_cents = if vib_frames > 0 {
        (vib_ext_sum / vib_frames as f64) as f32
    } else {
        0.0
    };

    let mut details = Vec::new();
    let headline = if evaluated < 4 && voiced_active_frames < 4 {
        details.push("Very little voice was detected during the singing phase — check mic distance or try again.".into());
        "No take detected".to_string()
    } else if exercise.category == ExerciseCategory::SovtGlide {
        if smoothness_percent >= 80.0 {
            "Smooth, continuous glide".to_string()
        } else if smoothness_percent >= 60.0 {
            "Good flow — tiny break mid-glide".to_string()
        } else {
            "Keep airflow steady across the glide".to_string()
        }
    } else if corridor_percent >= 82.0 {
        "Locked into the pitch corridor".to_string()
    } else if corridor_percent >= 62.0 {
        "Solid center — listen back on Vocal Mirror".to_string()
    } else {
        "Pause, audiate the piano chord, and try one more take".to_string()
    };

    if healthy_vibrato_detected {
        details.push(format!(
            "Healthy vibrato recognized ({avg_vibrato_rate_hz:.1} Hz, ±{avg_vibrato_extent_cents:.0} c) — centered cleanly."
        ));
    }
    if let Some(scoop) = last_scoop_cents {
        if scoop.abs() >= 45.0 {
            let dir = if scoop > 0.0 { "up" } else { "down" };
            details.push(format!(
                "Attack note: scooped {dir} {:.0} cents into the vowel (excluded from grace window).",
                scoop.abs()
            ));
        }
    }
    if volume_push_flagged {
        details.push(
            "Dynamic cue: volume climbed noticeably on higher notes — try lightening weight as pitch rises."
                .into(),
        );
    }

    PhraseFeedback {
        corridor_percent,
        mean_abs_cents,
        smoothness_percent,
        healthy_vibrato_detected,
        avg_vibrato_rate_hz,
        avg_vibrato_extent_cents,
        volume_push_flagged,
        evaluated_frames: evaluated,
        headline,
        details,
    }
}

fn default_pack_schema() -> u32 {
    1
}

/// Shareable community Exercise Pack (JSON) for vocal coaches and studios.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExercisePack {
    #[serde(default = "default_pack_schema")]
    pub schema_version: u32,
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub description: String,
    pub exercises: Vec<ExerciseSpec>,
}

/// Parse and validate a community Exercise Pack JSON string.
pub fn parse_and_validate_exercise_pack(json_str: &str) -> Result<ExercisePack, String> {
    let mut pack: ExercisePack =
        serde_json::from_str(json_str).map_err(|e| format!("Invalid Exercise Pack JSON: {e}"))?;

    if pack.schema_version != 1 {
        return Err(format!(
            "Unsupported pack schema_version {} (expected 1).",
            pack.schema_version
        ));
    }
    pack.name = pack.name.trim().to_string();
    if pack.name.is_empty() {
        return Err("Exercise Pack 'name' cannot be empty.".into());
    }
    if pack.exercises.is_empty() || pack.exercises.len() > 50 {
        return Err("Exercise Pack must contain between 1 and 50 exercises.".into());
    }

    let hash = crate::fnv1a_32(json_str.as_bytes());
    let sanitized_id: String = pack
        .id
        .trim()
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '-' })
        .collect();
    pack.id = if sanitized_id.starts_with("pack-") && sanitized_id.len() > 6 {
        sanitized_id
    } else {
        format!("pack-{hash:08x}")
    };

    for (idx, ex) in pack.exercises.iter_mut().enumerate() {
        ex.title = ex.title.trim().to_string();
        if ex.title.is_empty() {
            return Err(format!("Exercise #{} has an empty title.", idx + 1));
        }
        if ex.segments.is_empty() || ex.segments.len() > 256 {
            return Err(format!(
                "Exercise '{}' must have between 1 and 256 segments.",
                ex.title
            ));
        }
        ex.default_bpm = if ex.default_bpm.is_finite() {
            ex.default_bpm.clamp(40.0, 200.0)
        } else {
            92.0
        };
        ex.context_beats = if ex.context_beats.is_finite() {
            ex.context_beats.clamp(0.0, 16.0)
        } else {
            2.0
        };
        ex.default_breath_beats = ex.default_breath_beats.clamp(0, 4);
        ex.sing_beats = if ex.sing_beats.is_finite() {
            ex.sing_beats.clamp(1.0, 64.0)
        } else {
            return Err(format!("Exercise '{}' has non-finite sing_beats.", ex.title));
        };
        ex.corridor_cents = if ex.corridor_cents.is_finite() {
            ex.corridor_cents.clamp(15.0, 100.0)
        } else {
            42.0
        };
        for seg in &mut ex.segments {
            if !seg.start_beat.is_finite() || seg.start_beat < 0.0 || seg.start_beat >= ex.sing_beats
            {
                return Err(format!(
                    "Exercise '{}' contains a segment with invalid start_beat.",
                    ex.title
                ));
            }
            if !seg.duration_beats.is_finite() || seg.duration_beats <= 0.0 {
                return Err(format!(
                    "Exercise '{}' contains a segment with invalid duration_beats.",
                    ex.title
                ));
            }
            if !seg.start_semitone.is_finite() || !seg.end_semitone.is_finite() {
                return Err(format!(
                    "Exercise '{}' contains a segment with non-finite semitone offset.",
                    ex.title
                ));
            }
            seg.start_semitone = seg.start_semitone.clamp(-24.0, 36.0);
            seg.end_semitone = seg.end_semitone.clamp(-24.0, 36.0);
        }
        ex.id = format!("{}-ex{}", pack.id, idx + 1);
    }

    Ok(pack)
}

/// Return a clean JSON template for vocal coaches to author and share custom Exercise Packs.
pub fn sample_exercise_pack_json() -> String {
    let sample = ExercisePack {
        schema_version: 1,
        id: "pack-studio-starter".into(),
        name: "Studio Belt & Mix Starter".into(),
        author: "Vocal Studio".into(),
        description: "Two custom drills: gentle SOVT warm-up + 1-3-5-8-5-3-1 mix arpeggio.".into(),
        exercises: vec![
            ExerciseSpec {
                id: "ex1".into(),
                title: "Straw Hum Glide (1–5–1)".into(),
                category: ExerciseCategory::SovtGlide,
                phonetic_prompt: "Mmm (Straw / Lip Trill)".into(),
                coaching_tip: "Keep airflow steady and jaw loose.".into(),
                default_bpm: 76.0,
                context_beats: 2.0,
                default_breath_beats: 3,
                sing_beats: 8.0,
                corridor_cents: 55.0,
                chord_quality: ChordQuality::Major,
                guide_melody_default: false,
                blind_mode_default: false,
                segments: vec![
                    TargetSegment { start_beat: 0.0, duration_beats: 4.0, start_semitone: 0.0, end_semitone: 7.0, label: "1 → 5".into() },
                    TargetSegment { start_beat: 4.0, duration_beats: 4.0, start_semitone: 7.0, end_semitone: 0.0, label: "5 → 1".into() },
                ],
            },
            ExerciseSpec {
                id: "ex2".into(),
                title: "Mix Triad (1–3–5–3–1) on \"Gee\"".into(),
                category: ExerciseCategory::ChromaticVocalise,
                phonetic_prompt: "Gee — Gee — Gee".into(),
                coaching_tip: "Light 'G' closure without pushing volume.".into(),
                default_bpm: 88.0,
                context_beats: 2.0,
                default_breath_beats: 3,
                sing_beats: 8.0,
                corridor_cents: 40.0,
                chord_quality: ChordQuality::Major,
                guide_melody_default: true,
                blind_mode_default: false,
                segments: vec![
                    TargetSegment { start_beat: 0.0, duration_beats: 1.5, start_semitone: 0.0, end_semitone: 0.0, label: "1".into() },
                    TargetSegment { start_beat: 1.5, duration_beats: 1.5, start_semitone: 4.0, end_semitone: 4.0, label: "3".into() },
                    TargetSegment { start_beat: 3.0, duration_beats: 2.0, start_semitone: 7.0, end_semitone: 7.0, label: "5".into() },
                    TargetSegment { start_beat: 5.0, duration_beats: 1.5, start_semitone: 4.0, end_semitone: 4.0, label: "3".into() },
                    TargetSegment { start_beat: 6.5, duration_beats: 1.5, start_semitone: 0.0, end_semitone: 0.0, label: "1".into() },
                ],
            },
        ],
    };
    serde_json::to_string_pretty(&sample).unwrap_or_default()
}
