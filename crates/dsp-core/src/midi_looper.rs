//! Phase 3 MIDI Melody Phrase Looper (Standard MIDI File parser + 2–4 bar loop slicing).
//!
//! 100% offline, zero external MIDI dependencies. Parses Format 0 and Format 1 `.mid`
//! files into clean monophonic melody `TargetSegment` timelines, supports 2–4 bar loop
//! markers, tempo scaling, and ships with built-in offline studio melodies.

use serde::{Deserialize, Serialize};

use crate::exercise::{ChordQuality, ExerciseCategory, ExerciseSpec, TargetSegment};

/// A single melody note parsed from a MIDI file or preset phrase.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MidiMelodyNote {
    /// Start position in quarter-note beats from bar 1 beat 1 (`0.0`).
    pub start_beat: f32,
    /// Duration in quarter-note beats.
    pub duration_beats: f32,
    /// Absolute MIDI note number (`0..=127`).
    pub midi_note: i32,
}

/// A parsed melody phrase ready for 2–4 bar loop slicing.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MelodyPhrase {
    pub id: String,
    pub title: String,
    pub default_bpm: f32,
    pub beats_per_bar: u32,
    pub total_bars: u32,
    pub root_midi: i32,
    pub notes: Vec<MidiMelodyNote>,
}

impl MelodyPhrase {
    /// Convert a `[start_bar, end_bar]` (1-based inclusive, e.g., bars `1..=2` or `1..=4`)
    /// slice of this melody into a standard `ExerciseSpec` compatible with Cowssitura's
    /// Pitch Canvas, guide-melody fader, and pedagogical phrase evaluator.
    pub fn slice_to_exercise(
        &self,
        start_bar: u32,
        end_bar: u32,
        transpose_semitones: i32,
    ) -> (ExerciseSpec, i32) {
        let s_bar = start_bar.clamp(1, self.total_bars.max(1));
        let e_bar = end_bar.clamp(
            s_bar,
            s_bar.saturating_add(3).min(self.total_bars.max(s_bar)),
        );
        let bpb = self.beats_per_bar.max(1) as f32;

        let win_start_beat = (s_bar - 1) as f32 * bpb;
        let win_end_beat = e_bar as f32 * bpb;
        let loop_beats = (win_end_beat - win_start_beat).max(bpb);

        let root_midi = self
            .root_midi
            .saturating_add(transpose_semitones)
            .clamp(36, 84);

        let mut segments = Vec::new();
        for note in &self.notes {
            let n_end = note.start_beat + note.duration_beats;
            if n_end <= win_start_beat + 1e-3 || note.start_beat >= win_end_beat - 1e-3 {
                continue;
            }
            let clipped_start = (note.start_beat.max(win_start_beat) - win_start_beat)
                .clamp(0.0, loop_beats);
            let clipped_end =
                (n_end.min(win_end_beat) - win_start_beat).clamp(clipped_start, loop_beats);
            let max_dur = (loop_beats - clipped_start).max(0.05);
            let dur = (clipped_end - clipped_start).clamp(0.05, max_dur);
            let shifted_midi = note
                .midi_note
                .saturating_add(transpose_semitones)
                .clamp(36, 96);
            let semi_offset = (shifted_midi - root_midi) as f32;

            segments.push(TargetSegment {
                start_beat: clipped_start,
                duration_beats: dur,
                start_semitone: semi_offset,
                end_semitone: semi_offset,
                label: crate::midi_to_note_name(shifted_midi),
            });
        }

        let spec = ExerciseSpec {
            id: format!("loop-{}-{}-{}", self.id, s_bar, e_bar),
            title: format!("{} (Bars {s_bar}–{e_bar})", self.title),
            category: ExerciseCategory::ChromaticVocalise,
            phonetic_prompt: "Phrase Loop (Open Vowel / Lyrics)".into(),
            coaching_tip: "Gradually pull the Guide Melody fader from 100% down to 0% as the phrase locks into your ear.".into(),
            default_bpm: self.default_bpm,
            context_beats: 2.0,
            default_breath_beats: 2,
            sing_beats: loop_beats,
            corridor_cents: 42.0,
            chord_quality: ChordQuality::Major,
            guide_melody_default: true,
            blind_mode_default: false,
            segments,
        };

        (spec, root_midi)
    }
}

/// Built-in 4-bar offline practice melodies so the Phrase Looper works out-of-the-box.
pub fn builtin_melody_phrases() -> Vec<MelodyPhrase> {
    vec![
        MelodyPhrase {
            id: "lyrical-arch".into(),
            title: "Lyrical Legato Arch (4 Bars)".into(),
            default_bpm: 84.0,
            beats_per_bar: 4,
            total_bars: 4,
            root_midi: 60, // C4
            notes: vec![
                // Bar 1
                MidiMelodyNote { start_beat: 0.0, duration_beats: 1.5, midi_note: 60 },
                MidiMelodyNote { start_beat: 1.5, duration_beats: 0.5, midi_note: 62 },
                MidiMelodyNote { start_beat: 2.0, duration_beats: 2.0, midi_note: 64 },
                // Bar 2
                MidiMelodyNote { start_beat: 4.0, duration_beats: 1.0, midi_note: 65 },
                MidiMelodyNote { start_beat: 5.0, duration_beats: 1.0, midi_note: 67 },
                MidiMelodyNote { start_beat: 6.0, duration_beats: 2.0, midi_note: 69 },
                // Bar 3
                MidiMelodyNote { start_beat: 8.0, duration_beats: 1.5, midi_note: 67 },
                MidiMelodyNote { start_beat: 9.5, duration_beats: 0.5, midi_note: 65 },
                MidiMelodyNote { start_beat: 10.0, duration_beats: 1.0, midi_note: 64 },
                MidiMelodyNote { start_beat: 11.0, duration_beats: 1.0, midi_note: 62 },
                // Bar 4
                MidiMelodyNote { start_beat: 12.0, duration_beats: 1.0, midi_note: 64 },
                MidiMelodyNote { start_beat: 13.0, duration_beats: 1.0, midi_note: 62 },
                MidiMelodyNote { start_beat: 14.0, duration_beats: 2.0, midi_note: 60 },
            ],
        },
        MelodyPhrase {
            id: "soul-pentatonic".into(),
            title: "Pentatonic Groove Hook (4 Bars)".into(),
            default_bpm: 92.0,
            beats_per_bar: 4,
            total_bars: 4,
            root_midi: 60,
            notes: vec![
                // Bar 1
                MidiMelodyNote { start_beat: 0.0, duration_beats: 1.0, midi_note: 60 },
                MidiMelodyNote { start_beat: 1.0, duration_beats: 0.5, midi_note: 62 },
                MidiMelodyNote { start_beat: 1.5, duration_beats: 1.5, midi_note: 64 },
                MidiMelodyNote { start_beat: 3.0, duration_beats: 1.0, midi_note: 67 },
                // Bar 2
                MidiMelodyNote { start_beat: 4.0, duration_beats: 1.5, midi_note: 69 },
                MidiMelodyNote { start_beat: 5.5, duration_beats: 0.5, midi_note: 67 },
                MidiMelodyNote { start_beat: 6.0, duration_beats: 2.0, midi_note: 64 },
                // Bar 3
                MidiMelodyNote { start_beat: 8.0, duration_beats: 1.0, midi_note: 67 },
                MidiMelodyNote { start_beat: 9.0, duration_beats: 1.0, midi_note: 69 },
                MidiMelodyNote { start_beat: 10.0, duration_beats: 2.0, midi_note: 72 },
                // Bar 4
                MidiMelodyNote { start_beat: 12.0, duration_beats: 1.0, midi_note: 69 },
                MidiMelodyNote { start_beat: 13.0, duration_beats: 1.0, midi_note: 67 },
                MidiMelodyNote { start_beat: 14.0, duration_beats: 2.0, midi_note: 60 },
            ],
        },
        MelodyPhrase {
            id: "interval-leaps".into(),
            title: "Precision Interval Leaps (4 Bars)".into(),
            default_bpm: 80.0,
            beats_per_bar: 4,
            total_bars: 4,
            root_midi: 57, // A3
            notes: vec![
                // Bar 1: Root -> 5th
                MidiMelodyNote { start_beat: 0.0, duration_beats: 2.0, midi_note: 57 },
                MidiMelodyNote { start_beat: 2.0, duration_beats: 2.0, midi_note: 64 },
                // Bar 2: 3rd -> 6th
                MidiMelodyNote { start_beat: 4.0, duration_beats: 2.0, midi_note: 61 },
                MidiMelodyNote { start_beat: 6.0, duration_beats: 2.0, midi_note: 66 },
                // Bar 3: 5th -> Octave
                MidiMelodyNote { start_beat: 8.0, duration_beats: 2.0, midi_note: 64 },
                MidiMelodyNote { start_beat: 10.0, duration_beats: 2.0, midi_note: 69 },
                // Bar 4: 7th -> 5th -> Root
                MidiMelodyNote { start_beat: 12.0, duration_beats: 1.0, midi_note: 68 },
                MidiMelodyNote { start_beat: 13.0, duration_beats: 1.0, midi_note: 64 },
                MidiMelodyNote { start_beat: 14.0, duration_beats: 2.0, midi_note: 57 },
            ],
        },
    ]
}

/// Parse a Standard MIDI File (`.mid`, Format 0 or Format 1) into a `MelodyPhrase`.
///
/// Extracts tempo metadata and selects the highest-note-density melodic track
/// (automatically skipping percussion channel 9).
pub fn parse_smf_bytes(bytes: &[u8], title: String) -> Result<MelodyPhrase, String> {
    if bytes.len() < 14 || &bytes[0..4] != b"MThd" {
        return Err("Invalid MIDI file: missing MThd header".into());
    }
    let header_len = u32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize;
    let Some(header_end) = 8usize.checked_add(header_len) else {
        return Err("Invalid MIDI header length".into());
    };
    if header_len < 6 || header_end > bytes.len() {
        return Err("Invalid MIDI header length".into());
    }
    let _format = u16::from_be_bytes([bytes[8], bytes[9]]);
    let num_tracks = u16::from_be_bytes([bytes[10], bytes[11]]) as usize;
    let division = u16::from_be_bytes([bytes[12], bytes[13]]);
    if division & 0x8000 != 0 || division == 0 {
        return Err("SMPTE timecode MIDI files are not supported; use ticks-per-quarter-note.".into());
    }
    let tpq = division as f32;

    let mut pos = header_end;
    let mut detected_bpm = 96.0_f32;
    let mut seen_tempo = false;
    let mut beats_per_bar: u32 = 4;
    let mut best_track_notes: Vec<MidiMelodyNote> = Vec::new();

    for _ in 0..num_tracks {
        if pos.saturating_add(8) > bytes.len() {
            break;
        }
        if &bytes[pos..pos + 4] != b"MTrk" {
            return Err("Invalid MIDI file: expected MTrk chunk".into());
        }
        let track_len =
            u32::from_be_bytes([bytes[pos + 4], bytes[pos + 5], bytes[pos + 6], bytes[pos + 7]])
                as usize;
        pos = pos.saturating_add(8);
        let track_end = pos.saturating_add(track_len).min(bytes.len());

        let mut cur = pos;
        let mut tick: u64 = 0;
        let mut running_status: u8 = 0;
        let mut active_notes: Vec<(u8, i32, u64)> = Vec::new();
        let mut notes: Vec<MidiMelodyNote> = Vec::new();

        while cur < track_end {
            let Some((delta, next_cur)) = read_vlq(bytes, cur, track_end) else {
                break;
            };
            tick = tick.saturating_add(delta as u64);
            cur = next_cur;
            if cur >= track_end {
                break;
            }

            let status = if bytes[cur] & 0x80 != 0 {
                let s = bytes[cur];
                cur += 1;
                if s < 0xF0 {
                    running_status = s;
                }
                s
            } else {
                running_status
            };

            match status {
                0xFF => {
                    // Meta event
                    if cur >= track_end {
                        break;
                    }
                    let meta_type = bytes[cur];
                    cur += 1;
                    let Some((len, after_len)) = read_vlq(bytes, cur, track_end) else {
                        break;
                    };
                    cur = after_len;
                    if meta_type == 0x51 && len == 3 && cur.saturating_add(3) <= track_end {
                        let us_per_q = ((bytes[cur] as u32) << 16)
                            | ((bytes[cur + 1] as u32) << 8)
                            | (bytes[cur + 2] as u32);
                        if us_per_q > 0 && !seen_tempo {
                            detected_bpm = (60_000_000.0 / us_per_q as f32).clamp(45.0, 180.0);
                            seen_tempo = true;
                        }
                    } else if meta_type == 0x58 && len >= 2 && cur.saturating_add(2) <= track_end {
                        let numer = bytes[cur] as u32;
                        let denom_pow = bytes[cur + 1];
                        if denom_pow <= 5 && numer > 0 {
                            let denom = (1_u32 << denom_pow) as f32;
                            let q_per_bar = (numer as f32 * 4.0 / denom).round() as u32;
                            beats_per_bar = q_per_bar.clamp(2, 12);
                        }
                    }
                    cur = cur.saturating_add(len as usize).min(track_end);
                }
                0xF0 | 0xF7 => {
                    // SysEx
                    let Some((len, after_len)) = read_vlq(bytes, cur, track_end) else {
                        break;
                    };
                    cur = after_len.saturating_add(len as usize).min(track_end);
                }
                0x80..=0xEF => {
                    let kind = status & 0xF0;
                    let ch = status & 0x0F;
                    let data_bytes = if kind == 0xC0 || kind == 0xD0 { 1 } else { 2 };
                    if cur.saturating_add(data_bytes) > track_end {
                        break;
                    }
                    let d1 = bytes[cur];
                    let d2 = if data_bytes == 2 { bytes[cur + 1] } else { 0 };
                    cur += data_bytes;

                    // Ignore drum channel 9
                    if ch == 9 {
                        continue;
                    }

                    if kind == 0x90 && d2 > 0 {
                        active_notes.push((ch, d1 as i32, tick));
                    } else if kind == 0x80 || (kind == 0x90 && d2 == 0) {
                        if let Some(idx) = active_notes
                            .iter()
                            .position(|&(c, k, _)| c == ch && k == d1 as i32)
                        {
                            let (_, key, start_tick) = active_notes.remove(idx);
                            let dur_ticks = tick.saturating_sub(start_tick).max(1);
                            notes.push(MidiMelodyNote {
                                start_beat: start_tick as f32 / tpq,
                                duration_beats: dur_ticks as f32 / tpq,
                                midi_note: key,
                            });
                        }
                    }
                }
                _ => break,
            }
        }

        for (_, key, start_tick) in active_notes {
            if tick > start_tick {
                let dur_ticks = tick.saturating_sub(start_tick).max(1);
                notes.push(MidiMelodyNote {
                    start_beat: start_tick as f32 / tpq,
                    duration_beats: dur_ticks as f32 / tpq,
                    midi_note: key,
                });
            }
        }

        if notes.len() > best_track_notes.len() {
            best_track_notes = notes;
        }
        pos = track_end;
    }

    if best_track_notes.is_empty() {
        return Err("No melodic notes found in MIDI file.".into());
    }

    // Monophonic skyline reduction: sort by start_beat ascending, then highest pitch first,
    // keep only the top voice on simultaneous attacks, and trim overlapping durations.
    best_track_notes.sort_by(|a, b| {
        a.start_beat
            .total_cmp(&b.start_beat)
            .then_with(|| b.midi_note.cmp(&a.midi_note))
    });
    let mut mono_notes: Vec<MidiMelodyNote> = Vec::with_capacity(best_track_notes.len());
    for note in best_track_notes {
        if let Some(prev) = mono_notes.last_mut() {
            if (note.start_beat - prev.start_beat).abs() <= 0.05 {
                // Simultaneous chord tone: keep the higher pitch already pushed first.
                continue;
            }
            let prev_end = prev.start_beat + prev.duration_beats;
            if prev_end > note.start_beat {
                prev.duration_beats = (note.start_beat - prev.start_beat).max(0.05);
            }
        }
        mono_notes.push(note);
    }

    let max_beat = mono_notes
        .iter()
        .map(|n| n.start_beat + n.duration_beats)
        .fold(beats_per_bar as f32, f32::max);
    let total_bars = ((max_beat / beats_per_bar as f32).ceil() as u32).clamp(1, 64);

    // Estimate root from first note clamped to vocal center
    let root_midi = mono_notes[0].midi_note.clamp(40, 76);

    Ok(MelodyPhrase {
        id: format!("custom-{:08x}", crate::fnv1a_32(bytes)),
        title,
        default_bpm: detected_bpm,
        beats_per_bar,
        total_bars,
        root_midi,
        notes: mono_notes,
    })
}

fn read_vlq(bytes: &[u8], mut cur: usize, end: usize) -> Option<(u32, usize)> {
    let mut val: u32 = 0;
    for _ in 0..4 {
        if cur >= end {
            return None;
        }
        let b = bytes[cur];
        cur += 1;
        val = (val << 7) | (b & 0x7F) as u32;
        if b & 0x80 == 0 {
            return Some((val, cur));
        }
    }
    // Malformed VLQ with > 4 continuation bytes
    None
}
