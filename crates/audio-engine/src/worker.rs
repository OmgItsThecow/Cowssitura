//! Lock-free DSP worker thread consuming mic samples via `rtrb` SPSC ring buffer
//! and publishing 60–120 fps studio telemetry snapshots.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use dsp_core::calibration::{
    calibrate_noise_floor, estimate_round_trip_latency, evaluate_speaker_bleed, BleedCheckResult,
    LatencyCalibration, NoiseFloorCalibration,
};
use dsp_core::dynamics::{DynamicsConfig, PitchVolumeCoupler};
use dsp_core::exercise::{evaluate_phrase, ExerciseSpec, PhraseFeedback, PhrasePoint};
use dsp_core::inspector::{
    clarity_to_relative_hnr_db, estimate_lpc_formants, CentHistogram, InspectorSnapshot,
    SpectrogramExtractor, TimingStats, LPC_MAX_F0_HZ,
};
use dsp_core::mpm::{MpmConfig, MpmDetector};
use dsp_core::onset::{OnsetConfig, OnsetTracker};
use dsp_core::profiler::{RangeProfilerSession, VocalProfile};
use dsp_core::vibrato::{VibratoConfig, VibratoTracker};
use dsp_core::{midi_to_note_name, MPM_HOP_SIZE, MPM_WINDOW_SIZE};
use rtrb::Consumer;
use serde::{Deserialize, Serialize};

use crate::error::{AudioEngineError, Result};
use crate::mirror::VocalMirrorTake;

/// Heap-allocated values transferred off the RT audio callback for non-RT reclamation.
pub enum ReclaimItem {
    Chirp(Vec<f32>),
    Exercise(ExerciseSpec),
    Take(VocalMirrorTake),
}

/// Synchronized chirp + mic capture recorded directly in the output callback at `chirp_pos == 0`.
pub struct ChirpCapturePayload {
    pub chirp: Vec<f32>,
    pub recorded: Vec<f32>,
}

/// Active stage of the 4-Step Studio Lesson Loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LessonStage {
    Idle,
    Contextualize,
    AudiateBreathe,
    Sing,
    Review,
}

/// Live lesson state & captured pitch trace polled by the Pitch Canvas at 60 fps.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LessonStateSnapshot {
    pub stage: LessonStage,
    pub exercise_id: Option<String>,
    pub root_midi: i32,
    pub bpm: f32,
    pub context_beats: f32,
    pub breath_beats: u32,
    pub sing_beats: f32,
    /// Elapsed beats from the start of the lesson phrase.
    pub elapsed_beats: f32,
    /// Current beat within the Singing phase (`0.0..=sing_beats`, negative before singing begins).
    pub sing_beat: f32,
    /// 1-based breath count beat (`1..=breath_beats`) during `AudiateBreathe`.
    pub breath_beat_num: u32,
    /// Recorded pitch contour points collected during `Sing` (shown live or after Delayed Reveal).
    pub trace: Vec<PhrasePoint>,
    /// Pedagogical evaluation populated automatically as soon as `Sing` completes.
    pub feedback: Option<PhraseFeedback>,
}

impl Default for LessonStateSnapshot {
    fn default() -> Self {
        Self {
            stage: LessonStage::Idle,
            exercise_id: None,
            root_midi: 60,
            bpm: 96.0,
            context_beats: 2.0,
            breath_beats: 2,
            sing_beats: 6.0,
            elapsed_beats: 0.0,
            sing_beat: -4.0,
            breath_beat_num: 0,
            trace: Vec::new(),
            feedback: None,
        }
    }
}

/// Safe monitoring mode exposed in telemetry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MonitoringMode {
    Off,
    ComfortReverbOnly,
    DryAndReverb,
}

/// Active vocal range profiler capture stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProfilerStage {
    Idle,
    Speaking,
    LowRange,
    HighRange,
}

/// Commands sent from UI/controller to the DSP worker thread (non-RT).
pub enum WorkerCommand {
    SetNoiseGate(f32),
    ResetPhraseMetrics,
    StartNoiseFloorCapture { target_frames: usize },
    StartBleedBaseline { target_samples: usize },
    StartBleedPlaybackCapture { target_samples: usize },
    StartLatencyCapture {
        chirp: Vec<f32>,
        target_samples: usize,
    },
    SetProfilerStage(ProfilerStage),
    ClearProfiler,
    FinalizeProfiler,
    StartLessonTrace {
        exercise: ExerciseSpec,
        root_midi: i32,
        bpm: f32,
        breath_beats: u32,
        start_sample: u64,
    },
    StopLessonTrace,
    SetInspectorEnabled(bool),
    ResetInspectorHistogram,
}

/// Real-time telemetry snapshot polled by the UI at 60–120 fps.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TelemetrySnapshot {
    pub sample_clock: u64,
    pub frequency_hz: Option<f32>,
    pub raw_midi: Option<f32>,
    pub center_midi: Option<f32>,
    pub note_name: String,
    pub cents_from_nearest: f32,
    pub clarity: f32,
    pub rms_dbfs: f32,
    pub is_voiced: bool,
    pub in_grace_window: bool,
    pub is_vibrato_active: bool,
    pub vibrato_rate_hz: f32,
    pub vibrato_extent_cents: f32,
    pub last_scoop_cents: Option<f32>,
    pub db_per_semitone: f32,
    pub yelling_reflex_flagged: bool,
    pub profiler_stage: ProfilerStage,
    pub profiler_speaking_samples: usize,
    pub profiler_low_samples: usize,
    pub profiler_high_samples: usize,
    pub noise_floor_result: Option<NoiseFloorCalibration>,
    pub bleed_result: Option<BleedCheckResult>,
    pub latency_result: Option<LatencyCalibration>,
    pub vocal_profile: Option<VocalProfile>,
    pub monitoring_mode: MonitoringMode,
    pub stream_error: Option<String>,
    pub drone_active: bool,
    pub drone_root_midi: i32,
}

impl Default for TelemetrySnapshot {
    fn default() -> Self {
        Self {
            sample_clock: 0,
            frequency_hz: None,
            raw_midi: None,
            center_midi: None,
            note_name: "--".to_string(),
            cents_from_nearest: 0.0,
            clarity: 0.0,
            rms_dbfs: -120.0,
            is_voiced: false,
            in_grace_window: false,
            is_vibrato_active: false,
            vibrato_rate_hz: 0.0,
            vibrato_extent_cents: 0.0,
            last_scoop_cents: None,
            db_per_semitone: 0.0,
            yelling_reflex_flagged: false,
            profiler_stage: ProfilerStage::Idle,
            profiler_speaking_samples: 0,
            profiler_low_samples: 0,
            profiler_high_samples: 0,
            noise_floor_result: None,
            bleed_result: None,
            latency_result: None,
            vocal_profile: None,
            monitoring_mode: MonitoringMode::ComfortReverbOnly,
            stream_error: None,
            drone_active: false,
            drone_root_midi: 48,
        }
    }
}

enum CaptureTask {
    None,
    NoiseFloor {
        frames: Vec<f32>,
        target: usize,
    },
    BleedBaseline {
        samples: Vec<f32>,
        target: usize,
    },
    BleedPlayback {
        baseline: Vec<f32>,
        samples: Vec<f32>,
        target: usize,
    },
    LatencyChirp {
        chirp: Vec<f32>,
        samples: Vec<f32>,
        target: usize,
    },
}

pub struct DspWorkerHandle {
    pub telemetry: Arc<RwLock<TelemetrySnapshot>>,
    pub lesson_state: Arc<RwLock<LessonStateSnapshot>>,
    pub inspector_state: Arc<RwLock<InspectorSnapshot>>,
    stream_error: Arc<RwLock<Option<String>>>,
    drone_state: Arc<RwLock<(bool, i32)>>,
    running: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl DspWorkerHandle {
    pub fn snapshot(&self) -> TelemetrySnapshot {
        let mut snap = self
            .telemetry
            .read()
            .map(|g| g.clone())
            .unwrap_or_default();
        if let Ok(err_guard) = self.stream_error.read() {
            if err_guard.is_some() {
                snap.stream_error = err_guard.clone();
            }
        }
        if let Ok(dr) = self.drone_state.read() {
            snap.drone_active = dr.0;
            snap.drone_root_midi = dr.1;
        }
        snap
    }

    pub fn lesson_snapshot(&self) -> LessonStateSnapshot {
        self.lesson_state
            .read()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn inspector_snapshot(&self) -> InspectorSnapshot {
        self.inspector_state
            .read()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn stop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
        if let Some(handle) = self.join.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for DspWorkerHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

struct ActiveLessonTracker {
    exercise: ExerciseSpec,
    root_midi: i32,
    bpm: f32,
    breath_beats: u32,
    start_sample: u64,
    trace: Vec<PhrasePoint>,
    yelling_reflex_seen: bool,
    finalized: bool,
    review_published: bool,
    feedback: Option<PhraseFeedback>,
}

/// Parameters for spawning the background DSP worker thread.
pub struct DspWorkerParams {
    pub sample_rate: f32,
    pub initial_noise_gate_dbfs: f32,
    pub mic_rx: Consumer<f32>,
    pub cmd_rx: Consumer<WorkerCommand>,
    pub reclaim_rx: Option<Consumer<ReclaimItem>>,
    pub chirp_result_rx: Option<Consumer<ChirpCapturePayload>>,
    pub sample_clock: Arc<AtomicU64>,
    pub calibrated_rtt_samples: Arc<AtomicUsize>,
    pub monitoring_mode_state: Arc<RwLock<MonitoringMode>>,
    pub stream_error: Arc<RwLock<Option<String>>>,
    pub drone_state: Arc<RwLock<(bool, i32)>>,
}

/// Spawn the background DSP worker thread reading from `mic_rx` (SPSC from RT callback).
pub fn spawn_dsp_worker(params: DspWorkerParams) -> Result<DspWorkerHandle> {
    let DspWorkerParams {
        sample_rate,
        initial_noise_gate_dbfs,
        mut mic_rx,
        mut cmd_rx,
        mut reclaim_rx,
        mut chirp_result_rx,
        sample_clock,
        calibrated_rtt_samples,
        monitoring_mode_state,
        stream_error,
        drone_state,
    } = params;

    let telemetry = Arc::new(RwLock::new(TelemetrySnapshot::default()));
    let lesson_state = Arc::new(RwLock::new(LessonStateSnapshot::default()));
    let inspector_state = Arc::new(RwLock::new(InspectorSnapshot::default()));
    let running = Arc::new(AtomicBool::new(true));

    let t_clone = Arc::clone(&telemetry);
    let l_clone = Arc::clone(&lesson_state);
    let i_clone = Arc::clone(&inspector_state);
    let e_clone = Arc::clone(&stream_error);
    let d_clone = Arc::clone(&drone_state);
    let r_clone = Arc::clone(&running);

    let join = thread::Builder::new()
        .name("cowssitura-dsp-worker".into())
        .spawn(move || {
            // Scale MPM analysis window at 88.2/96 kHz so bass fundamentals (>= 65 Hz) keep >= 2 cycles.
            let mpm_window_size = if sample_rate >= 80_000.0 {
                MPM_WINDOW_SIZE * 2
            } else {
                MPM_WINDOW_SIZE
            };
            let half_window_samples = (mpm_window_size / 2) as u64;

            let mut mpm = MpmDetector::new(MpmConfig {
                sample_rate,
                window_size: mpm_window_size,
                noise_gate_dbfs: if initial_noise_gate_dbfs.is_finite() {
                    initial_noise_gate_dbfs.clamp(-120.0, 0.0)
                } else {
                    -52.0
                },
                ..Default::default()
            });
            let mut vibrato = VibratoTracker::new(VibratoConfig {
                frame_rate_hz: sample_rate / MPM_HOP_SIZE as f32,
                ..Default::default()
            });
            let mut onset = OnsetTracker::new(OnsetConfig {
                sample_rate,
                ..Default::default()
            });
            let mut coupler = PitchVolumeCoupler::new(DynamicsConfig::default());
            let mut profiler = RangeProfilerSession::new();
            let mut profiler_stage = ProfilerStage::Idle;
            let mut active_lesson: Option<ActiveLessonTracker> = None;
            let mut inspector_enabled = false;
            let mut cent_hist = CentHistogram::default();
            let mut timing_stats = TimingStats::default();
            let mut spectrogram = SpectrogramExtractor::new();
            let mut lpc_frame_skip: u32 = 0;

            let mut capture = CaptureTask::None;
            let mut bleed_baseline_saved: Vec<f32> = Vec::new();
            let mut last_scoop_cents: Option<f32> = None;

            let mut window = vec![0.0_f32; mpm_window_size];
            let mut hop_buf = [0.0_f32; MPM_HOP_SIZE];
            let mut hop_accum = 0usize;
            let mut total_processed: u64 = 0;

            while r_clone.load(Ordering::Relaxed) {
                // Reclaim any heap objects handed off by the RT audio callback.
                if let Some(ref mut rx) = reclaim_rx {
                    while let Ok(item) = rx.pop() {
                        drop(item);
                    }
                }

                // Process any hardware-synchronized chirp captures from the RT output callback.
                if let Some(ref mut rx) = chirp_result_rx {
                    while let Ok(payload) = rx.pop() {
                        let res = estimate_round_trip_latency(
                            &payload.chirp,
                            &payload.recorded,
                            sample_rate,
                            250.0,
                        );
                        if let Ok(mut snap) = t_clone.write() {
                            snap.latency_result = Some(res);
                        }
                    }
                }

                // Drain control commands
                while let Ok(cmd) = cmd_rx.pop() {
                    match cmd {
                        WorkerCommand::SetNoiseGate(gate_dbfs) => {
                            mpm.set_noise_gate_dbfs(gate_dbfs);
                        }
                        WorkerCommand::ResetPhraseMetrics => {
                            vibrato.reset();
                            onset.reset();
                            coupler.reset();
                            last_scoop_cents = None;
                        }
                        WorkerCommand::StartNoiseFloorCapture { target_frames } => {
                            capture = CaptureTask::NoiseFloor {
                                frames: Vec::with_capacity(target_frames),
                                target: target_frames,
                            };
                        }
                        WorkerCommand::StartBleedBaseline { target_samples } => {
                            bleed_baseline_saved.clear();
                            capture = CaptureTask::BleedBaseline {
                                samples: Vec::with_capacity(target_samples),
                                target: target_samples,
                            };
                        }
                        WorkerCommand::StartBleedPlaybackCapture { target_samples } => {
                            if !bleed_baseline_saved.is_empty() {
                                capture = CaptureTask::BleedPlayback {
                                    baseline: bleed_baseline_saved.clone(),
                                    samples: Vec::with_capacity(target_samples),
                                    target: target_samples,
                                };
                            }
                        }
                        WorkerCommand::StartLatencyCapture {
                            chirp,
                            target_samples,
                        } => {
                            capture = CaptureTask::LatencyChirp {
                                chirp,
                                samples: Vec::with_capacity(target_samples),
                                target: target_samples,
                            };
                        }
                        WorkerCommand::SetProfilerStage(stage) => {
                            profiler_stage = stage;
                            if let Ok(mut snap) = t_clone.write() {
                                snap.profiler_stage = stage;
                            }
                        }
                        WorkerCommand::ClearProfiler => {
                            profiler.clear();
                            profiler_stage = ProfilerStage::Idle;
                            if let Ok(mut snap) = t_clone.write() {
                                snap.profiler_stage = ProfilerStage::Idle;
                                snap.profiler_speaking_samples = 0;
                                snap.profiler_low_samples = 0;
                                snap.profiler_high_samples = 0;
                                snap.vocal_profile = None;
                            }
                        }
                        WorkerCommand::FinalizeProfiler => {
                            profiler_stage = ProfilerStage::Idle;
                            let finalized = profiler.finalize();
                            if let Ok(mut snap) = t_clone.write() {
                                snap.profiler_stage = ProfilerStage::Idle;
                                snap.vocal_profile = finalized;
                            }
                        }
                        WorkerCommand::StartLessonTrace {
                            exercise,
                            root_midi,
                            bpm,
                            breath_beats,
                            start_sample,
                        } => {
                            vibrato.reset();
                            onset.reset();
                            coupler.reset();
                            last_scoop_cents = None;

                            let ex_id = exercise.id.clone();
                            let ctx_b = exercise.context_beats;
                            let sing_b = exercise.sing_beats;
                            active_lesson = Some(ActiveLessonTracker {
                                exercise,
                                root_midi,
                                bpm,
                                breath_beats,
                                start_sample,
                                trace: Vec::with_capacity(1024),
                                yelling_reflex_seen: false,
                                finalized: false,
                                review_published: false,
                                feedback: None,
                            });
                            if let Ok(mut ls) = l_clone.write() {
                                *ls = LessonStateSnapshot {
                                    stage: LessonStage::Contextualize,
                                    exercise_id: Some(ex_id),
                                    root_midi,
                                    bpm,
                                    context_beats: ctx_b,
                                    breath_beats,
                                    sing_beats: sing_b,
                                    elapsed_beats: 0.0,
                                    sing_beat: -(ctx_b + breath_beats as f32),
                                    breath_beat_num: 0,
                                    trace: Vec::new(),
                                    feedback: None,
                                };
                            }
                        }
                        WorkerCommand::StopLessonTrace => {
                            active_lesson = None;
                            if let Ok(mut ls) = l_clone.write() {
                                *ls = LessonStateSnapshot::default();
                            }
                        }
                        WorkerCommand::SetInspectorEnabled(enabled) => {
                            inspector_enabled = enabled;
                        }
                        WorkerCommand::ResetInspectorHistogram => {
                            cent_hist.reset();
                            timing_stats.reset();
                            if let Ok(mut ins) = i_clone.write() {
                                ins.cent_histogram = [0; 11];
                                ins.mean_bias_cents = 0.0;
                                ins.last_onset_timing_ms = None;
                                ins.mean_onset_timing_ms = 0.0;
                                ins.onset_count = 0;
                            }
                        }
                    }
                }

                let mut drained_any = false;
                while let Ok(sample) = mic_rx.pop() {
                    drained_any = true;
                    hop_buf[hop_accum] = sample;
                    hop_accum += 1;
                    total_processed += 1;

                    // Feed sample-level calibration captures
                    match &mut capture {
                        CaptureTask::BleedBaseline { samples, target } => {
                            samples.push(sample);
                            if samples.len() >= *target {
                                bleed_baseline_saved = std::mem::take(samples);
                                capture = CaptureTask::None;
                            }
                        }
                        CaptureTask::BleedPlayback {
                            baseline,
                            samples,
                            target,
                        } => {
                            samples.push(sample);
                            if samples.len() >= *target {
                                let res = evaluate_speaker_bleed(baseline, samples);
                                if let Ok(mut snap) = t_clone.write() {
                                    snap.bleed_result = Some(res);
                                }
                                capture = CaptureTask::None;
                            }
                        }
                        CaptureTask::LatencyChirp {
                            chirp,
                            samples,
                            target,
                        } => {
                            samples.push(sample);
                            if samples.len() >= *target {
                                let res =
                                    estimate_round_trip_latency(chirp, samples, sample_rate, 250.0);
                                if let Ok(mut snap) = t_clone.write() {
                                    snap.latency_result = Some(res);
                                }
                                capture = CaptureTask::None;
                            }
                        }
                        _ => {}
                    }

                    if hop_accum >= MPM_HOP_SIZE {
                        hop_accum = 0;
                        window.copy_within(MPM_HOP_SIZE.., 0);
                        let tail_start = mpm_window_size - MPM_HOP_SIZE;
                        window[tail_start..].copy_from_slice(&hop_buf);
                        let pf = mpm.analyze(&window);
                        let vs = vibrato.push(pf.midi);

                        // Compensate for multi-hop drain backlog, calibrated RTT, and analysis half-window.
                        let raw_clock = sample_clock.load(Ordering::Relaxed);
                        let queued_behind = mic_rx.slots() as u64;
                        let rtt_samples = calibrated_rtt_samples.load(Ordering::Relaxed) as u64;
                        let hop_clock = raw_clock.saturating_sub(queued_behind);
                        let compensated_clock = hop_clock
                            .saturating_sub(rtt_samples)
                            .saturating_sub(half_window_samples);

                        let expected_beat_sample = active_lesson
                            .as_ref()
                            .filter(|l| !l.finalized)
                            .and_then(|lesson| {
                                let spb =
                                    (sample_rate as f64 * 60.0) / lesson.bpm.max(30.0) as f64;
                                let sing_start_sample = lesson.start_sample
                                    + ((lesson.exercise.context_beats as f64
                                        + lesson.breath_beats as f64)
                                        * spb)
                                        .round() as u64;
                                let sing_beat =
                                    (compensated_clock as i64 - sing_start_sample as i64) as f64
                                        / spb;
                                if !(-0.5..=lesson.exercise.sing_beats as f64 + 0.5)
                                    .contains(&sing_beat)
                                {
                                    return None;
                                }
                                let nearest_seg = lesson.exercise.segments.iter().min_by(|a, b| {
                                    let da = (a.start_beat as f64 - sing_beat).abs();
                                    let db = (b.start_beat as f64 - sing_beat).abs();
                                    da.total_cmp(&db)
                                })?;
                                if (nearest_seg.start_beat as f64 - sing_beat).abs() > 0.85 {
                                    return None;
                                }
                                let target_clock = sing_start_sample
                                    + (nearest_seg.start_beat as f64 * spb).round() as u64;
                                let delta = target_clock as i64 - compensated_clock as i64;
                                Some((total_processed as i64 + delta).max(0) as u64)
                            });

                        let os = onset.process(
                            total_processed,
                            pf.clarity,
                            pf.midi,
                            expected_beat_sample,
                        );

                        // Only feed PitchVolumeCoupler during free singing or active LessonStage::Sing.
                        let in_sing_or_free = match active_lesson.as_ref() {
                            None => true,
                            Some(lesson) => {
                                let elapsed_samples =
                                    compensated_clock.saturating_sub(lesson.start_sample);
                                let spb =
                                    (sample_rate as f64 * 60.0) / lesson.bpm.max(30.0) as f64;
                                let eb = (elapsed_samples as f64 / spb) as f32;
                                let sing_start =
                                    lesson.exercise.context_beats + lesson.breath_beats as f32;
                                let sing_end = sing_start + lesson.exercise.sing_beats;
                                eb >= sing_start && eb <= sing_end
                            }
                        };
                        let cm = if in_sing_or_free {
                            coupler.push(pf.midi, pf.rms_dbfs)
                        } else {
                            coupler.metrics()
                        };

                        if let Some(ev) = os.onset_event {
                            if let Some(err_ms) = ev.timing_error_ms {
                                timing_stats.push(err_ms);
                            }
                        }
                        if let Some(sc) = os.scoop_measurement {
                            last_scoop_cents = Some(sc.scoop_cents);
                        }

                        // Noise-floor frame capture
                        if let CaptureTask::NoiseFloor { frames, target } = &mut capture {
                            frames.push(pf.rms_dbfs);
                            if frames.len() >= *target {
                                let res = calibrate_noise_floor(frames);
                                mpm.set_noise_gate_dbfs(res.recommended_gate_dbfs);
                                if let Ok(mut snap) = t_clone.write() {
                                    snap.noise_floor_result = Some(res);
                                }
                                capture = CaptureTask::None;
                            }
                        }

                        // Feed Vocal Range Profiler on stable voiced frames (outside onset grace window)
                        if pf.is_voiced && !os.in_grace_window {
                            if let Some(m) = vs.center_midi.or(pf.midi) {
                                match profiler_stage {
                                    ProfilerStage::Speaking => profiler.push_speaking_midi(m),
                                    ProfilerStage::LowRange => profiler.push_low_midi(m),
                                    ProfilerStage::HighRange => profiler.push_high_midi(m),
                                    ProfilerStage::Idle => {}
                                }
                            }
                        }

                        // Publish telemetry snapshot
                        let display_midi = vs.center_midi.or(pf.midi);
                        let (note_name, cents_from_nearest) = match display_midi {
                            Some(m) => {
                                let nearest = m.round();
                                (midi_to_note_name(nearest as i32), (m - nearest) * 100.0)
                            }
                            None => ("--".to_string(), 0.0),
                        };

                        let mode = monitoring_mode_state
                            .read()
                            .map(|g| *g)
                            .unwrap_or(MonitoringMode::ComfortReverbOnly);

                        if let Ok(mut snap) = t_clone.write() {
                            snap.sample_clock = raw_clock;
                            snap.frequency_hz = pf.frequency_hz;
                            snap.raw_midi = pf.midi;
                            snap.center_midi = vs.center_midi;
                            snap.note_name = note_name;
                            snap.cents_from_nearest = cents_from_nearest;
                            snap.clarity = pf.clarity;
                            snap.rms_dbfs = pf.rms_dbfs;
                            snap.is_voiced = pf.is_voiced;
                            snap.in_grace_window = os.in_grace_window;
                            snap.is_vibrato_active = vs.is_vibrato_active;
                            snap.vibrato_rate_hz = vs.rate_hz;
                            snap.vibrato_extent_cents = vs.extent_cents;
                            snap.last_scoop_cents = last_scoop_cents;
                            snap.db_per_semitone = cm.db_per_semitone;
                            snap.yelling_reflex_flagged = cm.yelling_reflex_flagged;
                            snap.profiler_stage = profiler_stage;
                            snap.profiler_speaking_samples = profiler.speaking_count();
                            snap.profiler_low_samples = profiler.low_count();
                            snap.profiler_high_samples = profiler.high_count();
                            snap.monitoring_mode = mode;
                            snap.stream_error = e_clone.read().ok().and_then(|g| g.clone());
                            if let Ok(dr) = d_clone.read() {
                                snap.drone_active = dr.0;
                                snap.drone_root_midi = dr.1;
                            }
                        }

                        // Advance active 4-Step Studio Lesson timeline & record phrase trace
                        if let Some(ref mut lesson) = active_lesson {
                            let spb = (sample_rate as f64 * 60.0) / lesson.bpm.max(30.0) as f64;
                            let ctx_b = lesson.exercise.context_beats;
                            let sing_start = ctx_b + lesson.breath_beats as f32;
                            let sing_end = sing_start + lesson.exercise.sing_beats;

                            // Use live output clock for pre-sing cues and RTT+window compensated clock for singing/review.
                            let live_elapsed_beats =
                                (hop_clock.saturating_sub(lesson.start_sample) as f64 / spb) as f32;
                            let comp_elapsed_beats = (compensated_clock
                                .saturating_sub(lesson.start_sample)
                                as f64
                                / spb) as f32;
                            let sing_beat = comp_elapsed_beats - sing_start;

                            let mut new_point: Option<PhrasePoint> = None;
                            let (stage, elapsed_beats, breath_beat_num) = if live_elapsed_beats
                                < ctx_b
                            {
                                (LessonStage::Contextualize, live_elapsed_beats, 0)
                            } else if live_elapsed_beats < sing_start {
                                let b = ((live_elapsed_beats - ctx_b).floor() as u32 + 1)
                                    .min(lesson.breath_beats.max(1));
                                (LessonStage::AudiateBreathe, live_elapsed_beats, b)
                            } else if comp_elapsed_beats <= sing_end {
                                if cm.yelling_reflex_flagged {
                                    lesson.yelling_reflex_seen = true;
                                }
                                if sing_beat >= 0.0 {
                                    let pt = PhrasePoint {
                                        beat: sing_beat.clamp(0.0, lesson.exercise.sing_beats),
                                        raw_midi: pf.midi,
                                        center_midi: vs.center_midi,
                                        clarity: pf.clarity,
                                        rms_dbfs: pf.rms_dbfs,
                                        in_grace_window: os.in_grace_window,
                                        is_vibrato_active: vs.is_vibrato_active,
                                        vibrato_rate_hz: vs.rate_hz,
                                        vibrato_extent_cents: vs.extent_cents,
                                    };
                                    lesson.trace.push(pt);
                                    new_point = Some(pt);
                                }
                                (LessonStage::Sing, comp_elapsed_beats.max(sing_start), 0)
                            } else {
                                if !lesson.finalized {
                                    lesson.finalized = true;
                                    lesson.feedback = Some(evaluate_phrase(
                                        &lesson.exercise,
                                        lesson.root_midi,
                                        &lesson.trace,
                                        lesson.yelling_reflex_seen || cm.yelling_reflex_flagged,
                                        last_scoop_cents,
                                    ));
                                }
                                (LessonStage::Review, comp_elapsed_beats, 0)
                            };

                            if stage != LessonStage::Review || !lesson.review_published {
                                if let Ok(mut ls) = l_clone.write() {
                                    ls.stage = stage;
                                    ls.elapsed_beats = elapsed_beats;
                                    ls.sing_beat = sing_beat;
                                    ls.breath_beat_num = breath_beat_num;
                                    if let Some(pt) = new_point {
                                        ls.trace.push(pt);
                                    }
                                    if stage == LessonStage::Review {
                                        ls.feedback = lesson.feedback.clone();
                                        lesson.review_published = true;
                                    }
                                }
                            }

                            // Feed Inspector cent histogram on post-grace voiced frames inside Sing
                            if stage == LessonStage::Sing
                                && sing_beat >= 0.0
                                && pf.is_voiced
                                && !os.in_grace_window
                            {
                                if let (Some(center), Some(target)) = (
                                    vs.center_midi.or(pf.midi),
                                    lesson.exercise.target_midi_at_beat(lesson.root_midi, sing_beat),
                                ) {
                                    cent_hist.push((center - target) * 100.0);
                                }
                            }
                        } else if inspector_enabled && pf.is_voiced && !os.in_grace_window {
                            // Free-singing cent bias relative to nearest chromatic note when Inspector is open
                            if let Some(center) = vs.center_midi.or(pf.midi) {
                                cent_hist.push((center - center.round()) * 100.0);
                            }
                        }

                        // Optional non-grading Studio Inspector update (LPC computed ONLY when open & f0 < 350 Hz)
                        if inspector_enabled {
                            lpc_frame_skip = (lpc_frame_skip + 1) % 3;
                            if lpc_frame_skip == 0 {
                                let spec_window = &window[mpm_window_size - MPM_WINDOW_SIZE..];
                                let (lpc_active, lpc_status, f1_hz, f2_hz, nearest_vowel) =
                                    if let Some(f0) = pf.frequency_hz {
                                        if f0 >= LPC_MAX_F0_HZ {
                                            (
                                                false,
                                                format!("Paused at {f0:.0} Hz (LPC reliable < 350 Hz)"),
                                                None,
                                                None,
                                                None,
                                            )
                                        } else if let Some(est) =
                                            estimate_lpc_formants(spec_window, sample_rate, f0)
                                        {
                                            (
                                                true,
                                                format!("Active @ {f0:.0} Hz"),
                                                Some(est.f1_hz),
                                                Some(est.f2_hz),
                                                Some(est.nearest_vowel.to_string()),
                                            )
                                        } else {
                                            (
                                                false,
                                                "Tracking vowel resonance...".to_string(),
                                                None,
                                                None,
                                                None,
                                            )
                                        }
                                    } else {
                                        (
                                            false,
                                            "Sing a sustained vowel (< 350 Hz)".to_string(),
                                            None,
                                            None,
                                            None,
                                        )
                                    };

                                let spec_slice = spectrogram.analyze(spec_window, sample_rate);
                                if let Ok(mut ins) = i_clone.write() {
                                    ins.lpc_active = lpc_active;
                                    ins.lpc_status = lpc_status;
                                    ins.f1_hz = f1_hz;
                                    ins.f2_hz = f2_hz;
                                    ins.nearest_vowel = nearest_vowel;
                                    ins.relative_hnr_db = if pf.is_voiced {
                                        clarity_to_relative_hnr_db(pf.clarity)
                                    } else {
                                        0.0
                                    };
                                    ins.vibrato_rate_hz = vs.rate_hz;
                                    ins.vibrato_extent_cents = vs.extent_cents;
                                    ins.cent_histogram = cent_hist.bins();
                                    ins.mean_bias_cents = cent_hist.mean_bias_cents();
                                    ins.last_onset_timing_ms = timing_stats.last_ms();
                                    ins.mean_onset_timing_ms = timing_stats.mean_ms();
                                    ins.onset_count = timing_stats.count();
                                    ins.spectrum_bins = spec_slice.to_vec();
                                }
                            }
                        }
                    }
                }

                // Keep active lesson stages advancing on sample_clock even if mic_rx stalls.
                if !drained_any {
                    if let Some(ref mut lesson) = active_lesson {
                        if !lesson.review_published {
                            let raw_clock = sample_clock.load(Ordering::Relaxed);
                            let rtt_samples =
                                calibrated_rtt_samples.load(Ordering::Relaxed) as u64;
                            let comp_clock = raw_clock
                                .saturating_sub(rtt_samples)
                                .saturating_sub(half_window_samples);
                            let spb = (sample_rate as f64 * 60.0) / lesson.bpm.max(30.0) as f64;
                            let ctx_b = lesson.exercise.context_beats;
                            let sing_start = ctx_b + lesson.breath_beats as f32;
                            let sing_end = sing_start + lesson.exercise.sing_beats;
                            let live_elapsed =
                                (raw_clock.saturating_sub(lesson.start_sample) as f64 / spb) as f32;
                            let comp_elapsed =
                                (comp_clock.saturating_sub(lesson.start_sample) as f64 / spb)
                                    as f32;
                            let sing_beat = comp_elapsed - sing_start;

                            let (stage, elapsed_beats, breath_beat_num) = if live_elapsed < ctx_b {
                                (LessonStage::Contextualize, live_elapsed, 0)
                            } else if live_elapsed < sing_start {
                                let b = ((live_elapsed - ctx_b).floor() as u32 + 1)
                                    .min(lesson.breath_beats.max(1));
                                (LessonStage::AudiateBreathe, live_elapsed, b)
                            } else if comp_elapsed <= sing_end {
                                (LessonStage::Sing, comp_elapsed.max(sing_start), 0)
                            } else {
                                if !lesson.finalized {
                                    lesson.finalized = true;
                                    lesson.feedback = Some(evaluate_phrase(
                                        &lesson.exercise,
                                        lesson.root_midi,
                                        &lesson.trace,
                                        lesson.yelling_reflex_seen,
                                        last_scoop_cents,
                                    ));
                                }
                                (LessonStage::Review, comp_elapsed, 0)
                            };

                            if let Ok(mut ls) = l_clone.write() {
                                ls.stage = stage;
                                ls.elapsed_beats = elapsed_beats;
                                ls.sing_beat = sing_beat;
                                ls.breath_beat_num = breath_beat_num;
                                if stage == LessonStage::Review {
                                    ls.feedback = lesson.feedback.clone();
                                    lesson.review_published = true;
                                }
                            }
                        }
                    }
                    thread::sleep(Duration::from_millis(2));
                }
            }
        })
        .map_err(|e| AudioEngineError::Stream(format!("Failed to spawn DSP worker thread: {e}")))?;

    Ok(DspWorkerHandle {
        telemetry,
        lesson_state,
        inspector_state,
        stream_error,
        drone_state,
        running,
        join: Some(join),
    })
}
