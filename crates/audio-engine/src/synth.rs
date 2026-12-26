//! Deterministic, sample-accurate MIDI + SoundFont (.sf2) accompaniment engine.
//!
//! Uses `rustysynth` with pre-allocated render buffers so the real-time audio
//! callback never allocates on the heap. Supports instant chromatic transposition,
//! tempo scaling, harmonic piano cues (`I` chord, `V7 -> I` modulation), and
//! crisp woodblock breath/beat count-ins.

use std::fs::File;
use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;

use dsp_core::exercise::{ChordQuality, ExerciseCategory, ExerciseSpec};
use rustysynth::{SoundFont, Synthesizer, SynthesizerSettings};

use crate::error::{AudioEngineError, Result};

/// MIDI channel assignments inside Cowssitura's accompaniment synth.
pub const CH_PIANO: i32 = 0;
pub const CH_METRONOME: i32 = 1;
pub const CH_PAD: i32 = 2;
/// Dedicated guide/call melody channel so melody `NoteOff`s never cut off sustained chords on `CH_PIANO`.
pub const CH_GUIDE: i32 = 3;

/// Default General MIDI program numbers matched by `cowssitura_studio_piano.sf2`.
pub const PROG_STUDIO_PIANO: i32 = 0;
pub const PROG_WARM_PAD: i32 = 88;
pub const PROG_WOODBLOCK: i32 = 115;

/// Deterministic MIDI event scheduled at an exact output sample clock.
#[derive(Debug, Clone, Copy)]
pub struct ScheduledMidiEvent {
    pub sample_time: u64,
    pub channel: i32,
    pub kind: MidiEventKind,
}

#[derive(Debug, Clone, Copy)]
pub enum MidiEventKind {
    NoteOn { key: i32, velocity: i32 },
    NoteOff { key: i32 },
    ProgramChange { program: i32 },
    AllNotesOff,
}

/// Parameters for scheduling a sustained harmonic chord.
#[derive(Debug, Clone, Copy)]
pub struct ChordSchedule {
    pub channel: i32,
    pub root_midi: i32,
    pub quality: ChordQuality,
    pub start_sample: u64,
    pub duration_beats: f32,
    pub bpm: f32,
    pub velocity: i32,
}

/// Parameters for scheduling a complete 4-Step Studio Lesson phrase.
pub struct PhraseSchedule<'a> {
    pub exercise: &'a ExerciseSpec,
    pub root_midi: i32,
    pub bpm: f32,
    pub breath_beats: u32,
    pub use_v7_modulation: bool,
    pub guide_level: f32,
    pub start_sample: u64,
}

/// Real-time SoundFont synthesizer with sample-accurate event scheduling.
pub struct AccompanimentSynth {
    synth: Synthesizer,
    sample_rate: u32,
    transpose_semitones: i8,
    master_gain: f32,
    /// Pre-allocated event queue kept sorted ascending by `sample_time`.
    queue: Vec<ScheduledMidiEvent>,
    /// Pre-allocated scratch buffers for sub-block rendering (zero RT allocations).
    scratch_l: Vec<f32>,
    scratch_r: Vec<f32>,
}

impl AccompanimentSynth {
    /// Load a SoundFont from raw bytes (works for both embedded and on-disk `.sf2`).
    pub fn from_sf2_bytes(bytes: &[u8], sample_rate: u32, max_block_frames: usize) -> Result<Self> {
        let mut cursor = Cursor::new(bytes);
        let sf = SoundFont::new(&mut cursor)
            .map_err(|e| AudioEngineError::SoundFont(format!("{e:?}")))?;
        Self::from_soundfont(Arc::new(sf), sample_rate, max_block_frames)
    }

    /// Load a SoundFont from a file path on disk.
    pub fn from_sf2_file(
        path: impl AsRef<Path>,
        sample_rate: u32,
        max_block_frames: usize,
    ) -> Result<Self> {
        let mut file = File::open(path)?;
        let sf = SoundFont::new(&mut file)
            .map_err(|e| AudioEngineError::SoundFont(format!("{e:?}")))?;
        Self::from_soundfont(Arc::new(sf), sample_rate, max_block_frames)
    }

    pub fn from_soundfont(
        sf: Arc<SoundFont>,
        sample_rate: u32,
        max_block_frames: usize,
    ) -> Result<Self> {
        let mut settings = SynthesizerSettings::new(sample_rate as i32);
        settings.enable_reverb_and_chorus = false; // Keep reference piano tight & clear
        settings.maximum_polyphony = 64;

        let mut synth = Synthesizer::new(&sf, &settings)
            .map_err(|e| AudioEngineError::SoundFont(format!("{e:?}")))?;

        // Initialize channel programs
        synth.process_midi_message(CH_PIANO, 0xC0, PROG_STUDIO_PIANO, 0);
        synth.process_midi_message(CH_METRONOME, 0xC0, PROG_WOODBLOCK, 0);
        synth.process_midi_message(CH_PAD, 0xC0, PROG_WARM_PAD, 0);
        synth.process_midi_message(CH_GUIDE, 0xC0, PROG_STUDIO_PIANO, 0);

        let cap = max_block_frames.max(256);
        Ok(Self {
            synth,
            sample_rate,
            transpose_semitones: 0,
            master_gain: 0.75,
            queue: Vec::with_capacity(4096),
            scratch_l: vec![0.0; cap],
            scratch_r: vec![0.0; cap],
        })
    }

    pub fn set_master_gain(&mut self, gain: f32) {
        if gain.is_finite() {
            self.master_gain = gain.clamp(0.0, 1.5);
        }
    }

    pub fn set_transpose(&mut self, semitones: i8) {
        let next = semitones.clamp(-24, 24);
        if self.transpose_semitones != next {
            // Release any sounding notes and drop orphaned NoteOffs from the old key
            // so they cannot stick or prematurely silence newly triggered transposed notes.
            self.synth.note_off_all(false);
            self.queue
                .retain(|e| !matches!(e.kind, MidiEventKind::NoteOff { .. }));
            self.transpose_semitones = next;
        }
    }

    pub fn transpose(&self) -> i8 {
        self.transpose_semitones
    }

    pub fn note_on_now(&mut self, channel: i32, key: i32, velocity: i32) {
        let transposed = self.apply_transpose(channel, key);
        self.synth.note_on(channel, transposed, velocity.clamp(1, 127));
    }

    pub fn note_off_now(&mut self, channel: i32, key: i32) {
        let transposed = self.apply_transpose(channel, key);
        self.synth.note_off(channel, transposed);
    }

    pub fn all_notes_off(&mut self) {
        self.queue.clear();
        self.synth.note_off_all(false);
    }

    /// Schedule an event at an exact output sample timestamp.
    pub fn schedule(&mut self, event: ScheduledMidiEvent) {
        if self.queue.len() >= self.queue.capacity() {
            // Avoid reallocating in RT context; never drop NoteOffs so notes cannot hang.
            if matches!(event.kind, MidiEventKind::NoteOn { .. }) {
                return;
            }
            if let Some(idx) = self
                .queue
                .iter()
                .position(|e| !matches!(e.kind, MidiEventKind::NoteOff { .. }))
            {
                self.queue.remove(idx);
            } else {
                return;
            }
        }
        let pos = self
            .queue
            .partition_point(|e| e.sample_time <= event.sample_time);
        self.queue.insert(pos, event);
    }

    #[inline]
    fn safe_bpm(bpm: f32) -> f64 {
        if bpm.is_finite() {
            bpm.clamp(30.0, 300.0) as f64
        } else {
            96.0
        }
    }

    /// Schedule a warm studio piano `I` major triad reference chord.
    pub fn schedule_i_chord(
        &mut self,
        root_midi: i32,
        start_sample: u64,
        duration_beats: f32,
        bpm: f32,
        velocity: i32,
    ) {
        let samples_per_beat = (self.sample_rate as f64 * 60.0) / Self::safe_bpm(bpm);
        let safe_dur = if duration_beats.is_finite() {
            duration_beats.clamp(0.05, 32.0) as f64
        } else {
            2.0
        };
        let dur_samples = (safe_dur * samples_per_beat).round() as u64;
        let base_end = start_sample.saturating_add(dur_samples);
        let root = root_midi.clamp(24, 108);

        // Studio vocal-coach voicing: root bass + close upper triad
        let notes = [root - 12, root, root + 4, root + 7];
        for (idx, &k) in notes.iter().enumerate() {
            // Subtle 6 ms piano roll so the chord blooms naturally instead of sounding robotic
            let roll = (idx as f32 * 0.006 * self.sample_rate as f32) as u64;
            let on_sample = start_sample.saturating_add(roll);
            let off_sample = base_end.max(on_sample.saturating_add(1));
            let key = k.clamp(24, 108);
            self.schedule(ScheduledMidiEvent {
                sample_time: on_sample,
                channel: CH_PIANO,
                kind: MidiEventKind::NoteOn { key, velocity },
            });
            self.schedule(ScheduledMidiEvent {
                sample_time: off_sample,
                channel: CH_PIANO,
                kind: MidiEventKind::NoteOff { key },
            });
        }
    }

    /// Schedule a `V7 -> I` half-step modulation piano cadence into `target_root_midi`.
    pub fn schedule_v7_to_i_cue(&mut self, target_root_midi: i32, start_sample: u64, bpm: f32) {
        let spb = (self.sample_rate as f64 * 60.0) / Self::safe_bpm(bpm);
        let beat = (spb.round() as u64).max(2);
        let root = target_root_midi.clamp(24, 108);
        let v7_off = start_sample
            .saturating_add(beat)
            .saturating_sub(self.sample_rate as u64 / 50)
            .max(start_sample.saturating_add(1));

        // V7 of target_root: bass = target - 5, upper voice leading: [target-1 (leading tone), target+2, target+5 (7th)]
        let v7_notes = [root - 5, root - 1, root + 2, root + 5];
        for &k in &v7_notes {
            let key = k.clamp(24, 108);
            self.schedule(ScheduledMidiEvent {
                sample_time: start_sample,
                channel: CH_PIANO,
                kind: MidiEventKind::NoteOn { key, velocity: 78 },
            });
            self.schedule(ScheduledMidiEvent {
                sample_time: v7_off,
                channel: CH_PIANO,
                kind: MidiEventKind::NoteOff { key },
            });
        }

        // Resolve cleanly to I chord on beat 2
        self.schedule_i_chord(root, start_sample.saturating_add(beat), 1.8, bpm, 86);
    }

    /// Schedule a `2–4 beat` woodblock breath/audiation cue.
    pub fn schedule_breath_count(&mut self, start_sample: u64, beats: u32, bpm: f32) {
        let safe_beats = beats.min(16);
        let spb = (self.sample_rate as f64 * 60.0) / Self::safe_bpm(bpm);
        for b in 0..safe_beats {
            let t = start_sample.saturating_add((b as f64 * spb).round() as u64);
            let key = if b == 0 { 80 } else { 76 };
            let vel = if b == 0 { 95 } else { 75 };
            self.schedule(ScheduledMidiEvent {
                sample_time: t,
                channel: CH_METRONOME,
                kind: MidiEventKind::NoteOn { key, velocity: vel },
            });
            self.schedule(ScheduledMidiEvent {
                sample_time: t.saturating_add((self.sample_rate as u64 / 20).max(1)),
                channel: CH_METRONOME,
                kind: MidiEventKind::NoteOff { key },
            });
        }
    }

    /// Schedule a single preview note with an automatic `NoteOff` so it never hangs.
    pub fn schedule_note_preview(
        &mut self,
        channel: i32,
        key: i32,
        start_sample: u64,
        duration_secs: f32,
        velocity: i32,
    ) {
        let clamped_key = key.clamp(24, 108);
        let safe_dur = if duration_secs.is_finite() {
            duration_secs.clamp(0.05, 4.0)
        } else {
            0.5
        };
        let dur_samples = ((safe_dur * self.sample_rate as f32).round() as u64).max(1);
        self.schedule(ScheduledMidiEvent {
            sample_time: start_sample,
            channel,
            kind: MidiEventKind::NoteOn {
                key: clamped_key,
                velocity: velocity.clamp(1, 127),
            },
        });
        self.schedule(ScheduledMidiEvent {
            sample_time: start_sample.saturating_add(dur_samples),
            channel,
            kind: MidiEventKind::NoteOff { key: clamped_key },
        });
    }

    /// Schedule a sustained harmonic chord on the chosen channel (`CH_PIANO` or `CH_PAD`).
    /// Zero heap allocations.
    pub fn schedule_chord(&mut self, spec: ChordSchedule) {
        let spb = (self.sample_rate as f64 * 60.0) / Self::safe_bpm(spec.bpm);
        let safe_dur = if spec.duration_beats.is_finite() {
            spec.duration_beats.clamp(0.05, 64.0) as f64
        } else {
            2.0
        };
        let dur = (safe_dur * spb).round() as u64;
        let base_end = spec.start_sample.saturating_add(dur);
        let root = spec.root_midi.clamp(24, 108);

        let mut notes = [0_i32; 5];
        notes[0] = (root - 12).clamp(24, 108);
        let mut count = 1usize;
        for &iv in spec.quality.intervals() {
            if count < notes.len() {
                notes[count] = (root + iv).clamp(24, 108);
                count += 1;
            }
        }

        for (idx, &key) in notes[..count].iter().enumerate() {
            let roll = if spec.channel == CH_PIANO {
                (idx as f32 * 0.005 * self.sample_rate as f32) as u64
            } else {
                0
            };
            let on_sample = spec.start_sample.saturating_add(roll);
            let off_sample = base_end.max(on_sample.saturating_add(1));
            self.schedule(ScheduledMidiEvent {
                sample_time: on_sample,
                channel: spec.channel,
                kind: MidiEventKind::NoteOn {
                    key,
                    velocity: spec.velocity,
                },
            });
            self.schedule(ScheduledMidiEvent {
                sample_time: off_sample,
                channel: spec.channel,
                kind: MidiEventKind::NoteOff { key },
            });
        }
    }

    /// Schedule the complete deterministic 4-Step Studio Lesson phrase:
    /// 1. Contextualize (`I` chord, `V7 -> I` modulation, sustained pad, or call motif)
    /// 2. Audiate & Breathe (`2–4` beat woodblock count-in)
    /// 3. Sing (continuous `guide_level` `0.0..=1.0` piano melody guide + harmonic backing)
    pub fn schedule_exercise_phrase(&mut self, req: PhraseSchedule<'_>) {
        let exercise = req.exercise;
        let root_midi = req.root_midi.clamp(24, 108);
        let bpm = Self::safe_bpm(req.bpm) as f32;
        let breath_beats = req.breath_beats.min(16);
        let use_v7_modulation = req.use_v7_modulation;
        let guide_level = if req.guide_level.is_finite() {
            req.guide_level.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let start_sample = req.start_sample;

        self.all_notes_off();
        let spb = (self.sample_rate as f64 * 60.0) / bpm as f64;
        let beat_to_smp =
            |b: f32| start_sample.saturating_add((b.max(0.0) as f64 * spb).round() as u64);

        let ctx_beats = exercise.context_beats.max(0.0);
        let breath_start_sample = beat_to_smp(ctx_beats);
        let sing_start_beat = ctx_beats + breath_beats as f32;

        // 1. Contextualize phase
        match exercise.category {
            ExerciseCategory::CallAndResponse => {
                // Play gentle I chord + melodic call motif (on CH_GUIDE, bounded to context_beats)
                self.schedule_chord(ChordSchedule {
                    channel: CH_PIANO,
                    root_midi,
                    quality: exercise.chord_quality,
                    start_sample,
                    duration_beats: ctx_beats.clamp(0.25, 1.5),
                    bpm,
                    velocity: 70,
                });
                for seg in &exercise.segments {
                    if seg.start_beat >= ctx_beats {
                        continue;
                    }
                    let key = (root_midi as f32 + seg.start_semitone).round() as i32;
                    let t_on = beat_to_smp(seg.start_beat);
                    let end_beat = (seg.start_beat + seg.duration_beats * 0.90).min(ctx_beats);
                    let t_off = beat_to_smp(end_beat).max(t_on.saturating_add(1));
                    self.schedule(ScheduledMidiEvent {
                        sample_time: t_on,
                        channel: CH_GUIDE,
                        kind: MidiEventKind::NoteOn {
                            key: key.clamp(24, 108),
                            velocity: 88,
                        },
                    });
                    self.schedule(ScheduledMidiEvent {
                        sample_time: t_off,
                        channel: CH_GUIDE,
                        kind: MidiEventKind::NoteOff {
                            key: key.clamp(24, 108),
                        },
                    });
                }
            }
            ExerciseCategory::HarmonicEar => {
                if use_v7_modulation {
                    self.schedule_v7_to_i_cue(root_midi, start_sample, bpm);
                } else {
                    self.schedule_chord(ChordSchedule {
                        channel: CH_PIANO,
                        root_midi,
                        quality: exercise.chord_quality,
                        start_sample,
                        duration_beats: ctx_beats.clamp(0.25, 2.5),
                        bpm,
                        velocity: 78,
                    });
                }
                // Warm harmonic pad sustains smoothly across breath + singing so singer tunes to live harmony
                self.schedule_chord(ChordSchedule {
                    channel: CH_PAD,
                    root_midi,
                    quality: exercise.chord_quality,
                    start_sample,
                    duration_beats: ctx_beats + breath_beats as f32 + exercise.sing_beats,
                    bpm,
                    velocity: 58,
                });
            }
            ExerciseCategory::SovtGlide | ExerciseCategory::ChromaticVocalise => {
                if use_v7_modulation {
                    self.schedule_v7_to_i_cue(root_midi, start_sample, bpm);
                } else {
                    self.schedule_chord(ChordSchedule {
                        channel: CH_PIANO,
                        root_midi,
                        quality: exercise.chord_quality,
                        start_sample,
                        duration_beats: ctx_beats.clamp(0.25, 2.0),
                        bpm,
                        velocity: 84,
                    });
                }
            }
        }

        // 2. Audiate & Breathe count-in
        if breath_beats > 0 {
            self.schedule_breath_count(breath_start_sample, breath_beats, bpm);
        }

        // 3. Sing phase accompaniment
        // Gentle tonic chord pulse on downbeat of singing (and a warm refresh midway for longer phrases)
        if matches!(
            exercise.category,
            ExerciseCategory::ChromaticVocalise | ExerciseCategory::SovtGlide
        ) && exercise.sing_beats > 0.0
        {
            let mut pulse_beat = 0.0_f32;
            while pulse_beat == 0.0 || pulse_beat < exercise.sing_beats - 1.0 {
                let rem = (exercise.sing_beats - pulse_beat).clamp(0.25, 5.5);
                self.schedule_chord(ChordSchedule {
                    channel: CH_PIANO,
                    root_midi,
                    quality: exercise.chord_quality,
                    start_sample: beat_to_smp(sing_start_beat + pulse_beat),
                    duration_beats: rem,
                    bpm,
                    velocity: 54,
                });
                pulse_beat += 6.0;
            }
        }

        if guide_level > 0.01 {
            // Smooth 100% -> 0% guide-melody fader on CH_GUIDE (independent of CH_PIANO chords)
            let vel = (18.0 + guide_level * 68.0).round() as i32;
            for seg in &exercise.segments {
                let key = (root_midi as f32 + seg.start_semitone).round() as i32;
                let t_on = beat_to_smp(sing_start_beat + seg.start_beat);
                let t_off = beat_to_smp(sing_start_beat + seg.start_beat + seg.duration_beats * 0.92)
                    .max(t_on.saturating_add(1));
                self.schedule(ScheduledMidiEvent {
                    sample_time: t_on,
                    channel: CH_GUIDE,
                    kind: MidiEventKind::NoteOn {
                        key: key.clamp(24, 108),
                        velocity: vel,
                    },
                });
                self.schedule(ScheduledMidiEvent {
                    sample_time: t_off,
                    channel: CH_GUIDE,
                    kind: MidiEventKind::NoteOff {
                        key: key.clamp(24, 108),
                    },
                });
            }
        }
    }

    /// Render `frames` stereo samples into `out_left` / `out_right`, dispatching all
    /// scheduled MIDI events with exact sample accuracy across `[block_start_sample, block_start_sample + frames)`.
    ///
    /// Zero heap allocations.
    pub fn render_block(
        &mut self,
        block_start_sample: u64,
        out_left: &mut [f32],
        out_right: &mut [f32],
    ) {
        let total_frames = out_left.len().min(out_right.len());
        let max_scratch = self.scratch_l.len();
        let mut offset = 0usize;

        while offset < total_frames {
            let current_sample = block_start_sample.saturating_add(offset as u64);

            // Dispatch any events due at or before `current_sample`.
            while let Some(&ev) = self.queue.first() {
                if ev.sample_time <= current_sample {
                    self.queue.remove(0);
                    self.dispatch_event(ev);
                } else {
                    break;
                }
            }

            // Determine how many samples until the next scheduled event (or end of block).
            let remaining = (total_frames - offset).min(max_scratch);
            let until_next = self
                .queue
                .first()
                .map(|ev| {
                    ev.sample_time
                        .saturating_sub(current_sample)
                        .min(remaining as u64) as usize
                })
                .unwrap_or(remaining);

            let chunk_len = until_next.max(1).min(remaining);

            let sl = &mut self.scratch_l[..chunk_len];
            let sr = &mut self.scratch_r[..chunk_len];
            self.synth.render(sl, sr);

            let gain = self.master_gain;
            for i in 0..chunk_len {
                out_left[offset + i] = sl[i] * gain;
                out_right[offset + i] = sr[i] * gain;
            }

            offset += chunk_len;
        }
    }

    #[inline]
    fn dispatch_event(&mut self, ev: ScheduledMidiEvent) {
        match ev.kind {
            MidiEventKind::NoteOn { key, velocity } => {
                let k = self.apply_transpose(ev.channel, key);
                self.synth.note_on(ev.channel, k, velocity.clamp(1, 127));
            }
            MidiEventKind::NoteOff { key } => {
                let k = self.apply_transpose(ev.channel, key);
                self.synth.note_off(ev.channel, k);
            }
            MidiEventKind::ProgramChange { program } => {
                self.synth.process_midi_message(ev.channel, 0xC0, program, 0);
            }
            MidiEventKind::AllNotesOff => {
                self.synth.note_off_all(false);
            }
        }
    }

    #[inline]
    fn apply_transpose(&self, channel: i32, key: i32) -> i32 {
        if channel == CH_METRONOME {
            key
        } else {
            key.saturating_add(self.transpose_semitones as i32)
                .clamp(0, 127)
        }
    }
}
