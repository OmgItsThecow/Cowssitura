//! Lock-free full-duplex real-time audio engine orchestrating:
//! - 48 kHz / 128–256 frame input & output streams (`cpal`) across F32/I16/U16/I32/F64 formats
//! - SPSC ring buffers (`rtrb`) between RT callbacks, DSP worker, UI commands, and non-RT heap reclamation
//! - Sample-accurate `.sf2` accompaniment synthesizer (`AccompanimentSynth`)
//! - Safe monitoring (dry pass-through strictly gated on RTT < 12 ms; else 100%-wet comfort reverb)
//! - Unified lock-free latency-compensated Vocal Mirror ring-buffer recorder & instant playback

use std::path::Path;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, RwLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::{BufferSize, Sample, SampleFormat, SampleRate, SizedSample, Stream, StreamConfig};
use dsp_core::calibration::{generate_latency_chirp, CalibrationProfile};
use dsp_core::drone::{DroneConfig, DroneSynth};
use dsp_core::exercise::ExerciseSpec;
use dsp_core::inspector::InspectorSnapshot;
use dsp_core::reverb::{ComfortReverb, ComfortReverbParams};
use rtrb::{Consumer, Producer, RingBuffer};

use crate::devices::{find_input_device, find_output_device};
use crate::error::{AudioEngineError, Result};
use crate::mirror::{MirrorPlaybackCursor, VocalMirrorRecorder, VocalMirrorTake};
use crate::synth::{AccompanimentSynth, PhraseSchedule};
use crate::worker::{
    spawn_dsp_worker, ChirpCapturePayload, DspWorkerHandle, DspWorkerParams, LessonStateSnapshot,
    MonitoringMode, ProfilerStage, ReclaimItem, TelemetrySnapshot, WorkerCommand,
};

/// Real-time control commands delivered lock-free into the audio output callback.
pub enum AudioRtCommand {
    PlayNoteOn { channel: i32, key: i32, velocity: i32 },
    PlayNoteOff { channel: i32, key: i32 },
    PlayNotePreview { channel: i32, key: i32, duration_secs: f32, velocity: i32 },
    PlayIChord { root_midi: i32, duration_beats: f32, bpm: f32 },
    PlayV7ToICue { target_root_midi: i32, bpm: f32 },
    PlayBreathCount { beats: u32, bpm: f32 },
    PlayExercisePhrase {
        exercise: ExerciseSpec,
        root_midi: i32,
        bpm: f32,
        breath_beats: u32,
        use_v7_modulation: bool,
        guide_level: f32,
        start_sample: u64,
    },
    AllNotesOff,
    SetTranspose(i8),
    SetSynthGain(f32),
    SetMonitoringMode(MonitoringMode),
    SetReverbParams(ComfortReverbParams),
    SetDrone(DroneConfig),
    SetRttSamples(usize),
    TriggerChirp {
        chirp: Vec<f32>,
        capture_buf: Vec<f32>,
        capture_len: usize,
    },
    ReplayVocalMirror {
        duration_secs: f32,
        vocal_gain: f32,
        piano_gain: f32,
        prefer_last_phrase: bool,
    },
    PlayExternalTake { take: VocalMirrorTake, gain: f32 },
    StopVocalMirror,
}

struct EngineReadyParts {
    sample_rate: u32,
    sample_clock: Arc<AtomicU64>,
    calibrated_rtt_samples: Arc<AtomicUsize>,
    mirror_recorder: Arc<VocalMirrorRecorder>,
    calibration: CalibrationProfile,
    monitoring_mode: Arc<RwLock<MonitoringMode>>,
    drone_state: Arc<RwLock<(bool, i32)>>,
    rt_cmd_tx: Producer<AudioRtCommand>,
    worker_cmd_tx: Producer<WorkerCommand>,
    worker: DspWorkerHandle,
}

struct EngineHostParts {
    ready: EngineReadyParts,
    _input_stream: Stream,
    _output_stream: Stream,
}

/// Top-level studio audio engine handle (`Send`, safe inside `Mutex` for Tauri state).
///
/// Because `cpal::Stream` is `!Send` on Windows WASAPI, the input/output streams
/// live on a dedicated host control thread owned by this handle and shut down cleanly on drop.
pub struct StudioAudioEngine {
    sample_rate: u32,
    sample_clock: Arc<AtomicU64>,
    calibrated_rtt_samples: Arc<AtomicUsize>,
    mirror_recorder: Arc<VocalMirrorRecorder>,
    calibration: CalibrationProfile,
    monitoring_mode: Arc<RwLock<MonitoringMode>>,
    drone_state: Arc<RwLock<(bool, i32)>>,
    rt_cmd_tx: Producer<AudioRtCommand>,
    worker_cmd_tx: Producer<WorkerCommand>,
    worker: DspWorkerHandle,
    host_stop_tx: Option<mpsc::Sender<()>>,
    host_join: Option<JoinHandle<()>>,
}

impl Drop for StudioAudioEngine {
    fn drop(&mut self) {
        if let Some(tx) = self.host_stop_tx.take() {
            let _ = tx.send(());
        }
        if let Some(handle) = self.host_join.take() {
            let _ = handle.join();
        }
        self.worker.stop();
    }
}

struct RtOutputState {
    synth: AccompanimentSynth,
    reverb: ComfortReverb,
    drone: DroneSynth,
    mirror_recorder: Arc<VocalMirrorRecorder>,
    mirror_player: MirrorPlaybackCursor,
    rt_cmd_rx: Consumer<AudioRtCommand>,
    mic_to_out_rx: Consumer<f32>,
    reclaim_tx: Producer<ReclaimItem>,
    chirp_result_tx: Producer<ChirpCapturePayload>,
    clock: Arc<AtomicU64>,
    pending_phrase: Option<(u64, usize)>,
    queued_mirror_replay: Option<(f32, f32)>,
    synth_l: Vec<f32>,
    synth_r: Vec<f32>,
    mix_buf: Vec<f32>,
    active_mode: MonitoringMode,
    calibrated_rtt_samples: usize,
    active_chirp: Option<ActiveChirpState>,
    out_ch: usize,
    sr: u32,
}

struct ActiveChirpState {
    chirp: Vec<f32>,
    chirp_pos: usize,
    capture_buf: Vec<f32>,
    capture_len: usize,
}

impl RtOutputState {
    #[inline]
    fn reclaim_external(&mut self) {
        if let Some(old_take) = self.mirror_player.take_external() {
            let _ = self.reclaim_tx.push(ReclaimItem::Take(old_take));
        }
    }

    #[inline]
    fn reclaim_chirp(&mut self, state: ActiveChirpState) {
        let _ = self.reclaim_tx.push(ReclaimItem::Chirp(state.chirp));
        let _ = self.reclaim_tx.push(ReclaimItem::Chirp(state.capture_buf));
    }

    /// Render `frames` interleaved stereo/multi-channel f32 samples into `out[..frames * out_ch]`.
    /// Strictly zero heap allocations and zero heap deallocations.
    fn process_block_f32(&mut self, out: &mut [f32]) {
        let out_ch = self.out_ch;
        let frames = out.len() / out_ch;
        if frames == 0 {
            return;
        }
        let block_start = self.clock.load(Ordering::Relaxed);

        while let Ok(cmd) = self.rt_cmd_rx.pop() {
            match cmd {
                AudioRtCommand::PlayNoteOn {
                    channel,
                    key,
                    velocity,
                } => self.synth.note_on_now(channel, key, velocity),
                AudioRtCommand::PlayNoteOff { channel, key } => {
                    self.synth.note_off_now(channel, key)
                }
                AudioRtCommand::PlayNotePreview {
                    channel,
                    key,
                    duration_secs,
                    velocity,
                } => self.synth.schedule_note_preview(
                    channel,
                    key,
                    block_start,
                    duration_secs,
                    velocity,
                ),
                AudioRtCommand::PlayIChord {
                    root_midi,
                    duration_beats,
                    bpm,
                } => self
                    .synth
                    .schedule_i_chord(root_midi, block_start, duration_beats, bpm, 86),
                AudioRtCommand::PlayV7ToICue {
                    target_root_midi,
                    bpm,
                } => self
                    .synth
                    .schedule_v7_to_i_cue(target_root_midi, block_start, bpm),
                AudioRtCommand::PlayBreathCount { beats, bpm } => {
                    self.synth.schedule_breath_count(block_start, beats, bpm)
                }
                AudioRtCommand::PlayExercisePhrase {
                    exercise,
                    root_midi,
                    bpm,
                    breath_beats,
                    use_v7_modulation,
                    guide_level,
                    start_sample,
                } => {
                    self.reclaim_external();
                    self.mirror_player.stop();
                    self.queued_mirror_replay = None;
                    let mut dc = self.drone.config();
                    if dc.enabled {
                        dc.enabled = false;
                        self.drone.set_config(dc);
                    }
                    let safe_bpm = if bpm.is_finite() {
                        bpm.clamp(30.0, 300.0)
                    } else {
                        96.0
                    };
                    let spb = (self.sr as f64 * 60.0) / safe_bpm as f64;
                    let total_beats = (exercise.context_beats
                        + breath_beats as f32
                        + exercise.sing_beats) as f64;
                    let sing_samples =
                        ((exercise.sing_beats as f64 * spb).round() as usize).max(64);
                    let sing_end_clock = start_sample.saturating_add((total_beats * spb).round() as u64);
                    self.pending_phrase = Some((
                        sing_end_clock.saturating_add(self.calibrated_rtt_samples as u64),
                        sing_samples,
                    ));
                    // Clear stale bookmark & mark phrase pending so capture_latest_take waits cleanly.
                    self.mirror_recorder.clear_last_phrase_bookmark();
                    self.mirror_recorder.set_phrase_pending(true);
                    self.synth.schedule_exercise_phrase(PhraseSchedule {
                        exercise: &exercise,
                        root_midi,
                        bpm: safe_bpm,
                        breath_beats,
                        use_v7_modulation,
                        guide_level,
                        start_sample,
                    });
                    // Defer ExerciseSpec drop to non-RT worker thread.
                    let _ = self.reclaim_tx.push(ReclaimItem::Exercise(exercise));
                }
                AudioRtCommand::AllNotesOff => {
                    self.synth.all_notes_off();
                    self.pending_phrase = None;
                    self.queued_mirror_replay = None;
                    self.mirror_recorder.set_phrase_pending(false);
                    let mut dc = self.drone.config();
                    if dc.enabled {
                        dc.enabled = false;
                        self.drone.set_config(dc);
                    }
                }
                AudioRtCommand::SetTranspose(st) => self.synth.set_transpose(st),
                AudioRtCommand::SetSynthGain(g) => self.synth.set_master_gain(g),
                AudioRtCommand::SetMonitoringMode(m) => {
                    self.active_mode = m;
                    if m == MonitoringMode::Off {
                        self.reverb.clear();
                    }
                }
                AudioRtCommand::SetReverbParams(p) => self.reverb.set_params(p),
                AudioRtCommand::SetDrone(cfg) => {
                    if cfg.enabled {
                        self.synth.all_notes_off();
                        self.reclaim_external();
                        self.mirror_player.stop();
                        self.pending_phrase = None;
                        self.queued_mirror_replay = None;
                        self.mirror_recorder.set_phrase_pending(false);
                    }
                    self.drone.set_config(cfg);
                }
                AudioRtCommand::SetRttSamples(s) => {
                    self.calibrated_rtt_samples = s;
                }
                AudioRtCommand::TriggerChirp {
                    chirp,
                    capture_buf,
                    capture_len,
                } => {
                    // Mute other sources during chirp calibration so cross-correlation stays pure.
                    self.synth.all_notes_off();
                    self.reclaim_external();
                    self.mirror_player.stop();
                    self.reverb.clear();
                    let mut dc = self.drone.config();
                    if dc.enabled {
                        dc.enabled = false;
                        self.drone.set_config(dc);
                    }
                    if let Some(old) = self.active_chirp.take() {
                        self.reclaim_chirp(old);
                    }
                    self.active_chirp = Some(ActiveChirpState {
                        chirp,
                        chirp_pos: 0,
                        capture_buf,
                        capture_len,
                    });
                }
                AudioRtCommand::ReplayVocalMirror {
                    duration_secs,
                    vocal_gain,
                    piano_gain,
                    prefer_last_phrase,
                } => {
                    if prefer_last_phrase && self.pending_phrase.is_some() {
                        self.queued_mirror_replay = Some((vocal_gain, piano_gain));
                    } else {
                        let safe_dur = if duration_secs.is_finite() {
                            duration_secs.clamp(0.5, 35.0)
                        } else {
                            6.0
                        };
                        let (end_w, dur_s) = if prefer_last_phrase {
                            if let Some((bm_end, bm_dur)) =
                                self.mirror_recorder.last_phrase_bookmark()
                            {
                                (bm_end, bm_dur)
                            } else {
                                (
                                    self.mirror_recorder.total_written(),
                                    (safe_dur * self.sr as f32) as usize,
                                )
                            }
                        } else {
                            (
                                self.mirror_recorder.total_written(),
                                (safe_dur * self.sr as f32) as usize,
                            )
                        };
                        self.reclaim_external();
                        self.mirror_player.start_ring_window(
                            &self.mirror_recorder,
                            end_w,
                            dur_s,
                            self.calibrated_rtt_samples,
                            vocal_gain,
                            piano_gain,
                        );
                    }
                }
                AudioRtCommand::PlayExternalTake { take, gain } => {
                    self.synth.all_notes_off();
                    self.reclaim_external();
                    self.mirror_player.start(take, 0.0, gain);
                }
                AudioRtCommand::StopVocalMirror => {
                    self.queued_mirror_replay = None;
                    self.reclaim_external();
                    self.mirror_player.stop();
                }
            }
        }

        // Guard against input/output clock domain drift accumulating latency.
        let mic_slots = self.mic_to_out_rx.slots();
        if mic_slots > frames + 512 {
            for _ in 0..(mic_slots - frames - 256) {
                let _ = self.mic_to_out_rx.pop();
            }
        }

        let mut frame_offset = 0usize;
        while frame_offset < frames {
            let chunk = (frames - frame_offset).min(self.synth_l.len());
            let chunk_start = block_start.saturating_add(frame_offset as u64);
            self.synth.render_block(
                chunk_start,
                &mut self.synth_l[..chunk],
                &mut self.synth_r[..chunk],
            );

            for i in 0..chunk {
                let mic = self.mic_to_out_rx.pop().unwrap_or(0.0);

                // During synchronized chirp calibration, emit pure chirp and capture mic from chirp_pos == 0.
                let (out_l, out_r) = if let Some(ref mut ch) = self.active_chirp {
                    let chirp_s = if ch.chirp_pos < ch.chirp.len() {
                        let s = ch.chirp[ch.chirp_pos];
                        ch.chirp_pos += 1;
                        s
                    } else {
                        0.0
                    };
                    if ch.capture_buf.len() < ch.capture_len
                        && ch.capture_buf.len() < ch.capture_buf.capacity()
                    {
                        ch.capture_buf.push(mic);
                    }
                    let done = ch.capture_buf.len() >= ch.capture_len
                        || ch.capture_buf.len() >= ch.capture_buf.capacity();
                    if done {
                        if let Some(finished) = self.active_chirp.take() {
                            let payload = ChirpCapturePayload {
                                chirp: finished.chirp,
                                recorded: finished.capture_buf,
                            };
                            if let Err(rtrb::PushError::Full(p)) = self.chirp_result_tx.push(payload)
                            {
                                let _ = self.reclaim_tx.push(ReclaimItem::Chirp(p.chirp));
                                let _ = self.reclaim_tx.push(ReclaimItem::Chirp(p.recorded));
                            }
                        }
                    }
                    let clean = if chirp_s.is_finite() {
                        chirp_s.clamp(-1.0, 1.0)
                    } else {
                        0.0
                    };
                    (clean, clean)
                } else {
                    let sl = self.synth_l[i];
                    let sr_s = self.synth_r[i];
                    let (dr_l, dr_r) = self.drone.next_stereo();

                    self.mirror_recorder.push_frame(mic, sl + dr_l, sr_s + dr_r);

                    if let Some((target_clock, sing_samples)) = self.pending_phrase {
                        let cur_clock = chunk_start.saturating_add(i as u64 + 1);
                        if cur_clock >= target_clock {
                            let end_w = self.mirror_recorder.total_written();
                            self.mirror_recorder
                                .set_last_phrase_bookmark(end_w, sing_samples);
                            self.pending_phrase = None;
                            if let Some((vg, pg)) = self.queued_mirror_replay.take() {
                                self.reclaim_external();
                                self.mirror_player.start_ring_window(
                                    &self.mirror_recorder,
                                    end_w,
                                    sing_samples,
                                    self.calibrated_rtt_samples,
                                    vg,
                                    pg,
                                );
                            }
                        }
                    }

                    let (mon_l, mon_r) = match self.active_mode {
                        MonitoringMode::Off => (0.0, 0.0),
                        MonitoringMode::ComfortReverbOnly => self.reverb.process_mono_to_stereo(mic),
                        MonitoringMode::DryAndReverb => {
                            let (wl, wr) = self.reverb.process_mono_to_stereo(mic);
                            (mic * 0.55 + wl, mic * 0.55 + wr)
                        }
                    };

                    let (mir_l, mir_r) = self.mirror_player.next_stereo(&self.mirror_recorder);

                    let sum_l = sl + dr_l + mon_l + mir_l;
                    let sum_r = sr_s + dr_r + mon_r + mir_r;
                    let safe_l = if sum_l.is_finite() { sum_l.tanh() } else { 0.0 };
                    let safe_r = if sum_r.is_finite() { sum_r.tanh() } else { 0.0 };
                    (safe_l, safe_r)
                };

                let base = (frame_offset + i) * out_ch;
                if out_ch == 1 {
                    out[base] = 0.5 * (out_l + out_r);
                } else {
                    out[base] = out_l;
                    out[base + 1] = out_r;
                    for extra in 2..out_ch {
                        out[base + extra] = 0.0;
                    }
                }
            }

            frame_offset += chunk;
        }

        self.clock.fetch_add(frames as u64, Ordering::Relaxed);
    }
}

impl StudioAudioEngine {
    /// Start full-duplex audio I/O with the provided SoundFont `.sf2` bytes.
    pub fn start_with_sf2_bytes(
        sf2_bytes: &[u8],
        input_device_name: Option<&str>,
        output_device_name: Option<&str>,
        calibration: CalibrationProfile,
    ) -> Result<Self> {
        let sf2_owned = sf2_bytes.to_vec();
        let in_name_owned = input_device_name.map(str::to_owned);
        let out_name_owned = output_device_name.map(str::to_owned);

        let (ready_tx, ready_rx) = mpsc::channel::<Result<EngineReadyParts>>();
        let (stop_tx, stop_rx) = mpsc::channel::<()>();

        let host_join = thread::Builder::new()
            .name("cowssitura-audio-host".into())
            .spawn(move || {
                let init_result = (|| -> Result<EngineHostParts> {
                    crate::devices::configure_ios_audio_session();
                    let mut cal = calibration;
                    let in_device = find_input_device(in_name_owned.as_deref())?;
                    let out_device = find_output_device(out_name_owned.as_deref())?;

                    let out_default = out_device
                        .default_output_config()
                        .map_err(|e| AudioEngineError::Stream(e.to_string()))?;
                    let in_default = in_device
                        .default_input_config()
                        .map_err(|e| AudioEngineError::Stream(e.to_string()))?;

                    let out_format = out_default.sample_format();
                    let in_format = in_default.sample_format();
                    let out_channels = out_default.channels().max(1);
                    let in_channels = in_default.channels().max(1);

                    let sample_rate = choose_sample_rate(
                        &out_device,
                        &in_device,
                        out_format,
                        in_format,
                        out_channels,
                        in_channels,
                        out_default.sample_rate().0,
                        in_default.sample_rate().0,
                    );

                    cal.sample_rate = sample_rate;
                    cal.input_device_name = in_device.name().ok();
                    cal.output_device_name = out_device.name().ok();

                    let out_config = StreamConfig {
                        channels: out_channels,
                        sample_rate: SampleRate(sample_rate),
                        buffer_size: choose_buffer_size(
                            &out_device,
                            false,
                            out_format,
                            out_channels,
                            sample_rate,
                            256,
                        ),
                    };
                    let in_config = StreamConfig {
                        channels: in_channels,
                        sample_rate: SampleRate(sample_rate),
                        buffer_size: choose_buffer_size(
                            &in_device,
                            true,
                            in_format,
                            in_channels,
                            sample_rate,
                            256,
                        ),
                    };

                    // Lock-free SPSC queues (zero mutexes in RT audio callbacks)
                    let (mic_to_dsp_tx, mic_to_dsp_rx) =
                        RingBuffer::<f32>::new(sample_rate as usize * 2);
                    let (mic_to_out_tx, mic_to_out_rx) =
                        RingBuffer::<f32>::new(sample_rate as usize / 2);
                    let (rt_cmd_tx, rt_cmd_rx) = RingBuffer::<AudioRtCommand>::new(256);
                    let (worker_cmd_tx, worker_cmd_rx) = RingBuffer::<WorkerCommand>::new(128);
                    let (reclaim_tx, reclaim_rx) = RingBuffer::<ReclaimItem>::new(64);
                    let (chirp_result_tx, chirp_result_rx) =
                        RingBuffer::<ChirpCapturePayload>::new(4);

                    let sample_clock = Arc::new(AtomicU64::new(0));
                    let calibrated_rtt_samples = Arc::new(AtomicUsize::new(cal.rtt_samples));
                    let mirror_recorder = Arc::new(VocalMirrorRecorder::new(sample_rate, 60.0));

                    let initial_mode = enforce_safe_monitoring(
                        if cal.comfort_reverb_enabled {
                            MonitoringMode::ComfortReverbOnly
                        } else {
                            MonitoringMode::Off
                        },
                        cal.dry_monitor_allowed,
                    );
                    let monitoring_mode = Arc::new(RwLock::new(initial_mode));
                    let stream_error: Arc<RwLock<Option<String>>> = Arc::new(RwLock::new(None));
                    let drone_state: Arc<RwLock<(bool, i32)>> = Arc::new(RwLock::new((false, 48)));

                    let worker = spawn_dsp_worker(DspWorkerParams {
                        sample_rate: sample_rate as f32,
                        initial_noise_gate_dbfs: cal.noise_gate_dbfs,
                        mic_rx: mic_to_dsp_rx,
                        cmd_rx: worker_cmd_rx,
                        reclaim_rx: Some(reclaim_rx),
                        chirp_result_rx: Some(chirp_result_rx),
                        sample_clock: Arc::clone(&sample_clock),
                        calibrated_rtt_samples: Arc::clone(&calibrated_rtt_samples),
                        monitoring_mode_state: Arc::clone(&monitoring_mode),
                        stream_error: Arc::clone(&stream_error),
                        drone_state: Arc::clone(&drone_state),
                    })?;

                    let synth = AccompanimentSynth::from_sf2_bytes(&sf2_owned, sample_rate, 4096)?;
                    let reverb =
                        ComfortReverb::new(sample_rate as f32, ComfortReverbParams::default());
                    let drone = DroneSynth::new(sample_rate as f32);
                    let mut mirror_player = MirrorPlaybackCursor::new();
                    mirror_player.set_output_sample_rate(sample_rate);

                    let in_ch = in_config.channels as usize;
                    let input_stream = build_input_stream_dispatch(
                        &in_device,
                        &in_config,
                        in_format,
                        in_ch,
                        mic_to_dsp_tx,
                        mic_to_out_tx,
                        Arc::clone(&stream_error),
                    )?;

                    let out_ch = out_config.channels as usize;
                    let rt_state = RtOutputState {
                        synth,
                        reverb,
                        drone,
                        mirror_recorder: Arc::clone(&mirror_recorder),
                        mirror_player,
                        rt_cmd_rx,
                        mic_to_out_rx,
                        reclaim_tx,
                        chirp_result_tx,
                        clock: Arc::clone(&sample_clock),
                        pending_phrase: None,
                        queued_mirror_replay: None,
                        synth_l: vec![0.0_f32; 4096],
                        synth_r: vec![0.0_f32; 4096],
                        mix_buf: vec![0.0_f32; 4096 * out_ch],
                        active_mode: initial_mode,
                        calibrated_rtt_samples: cal.rtt_samples,
                        active_chirp: None,
                        out_ch,
                        sr: sample_rate,
                    };

                    let output_stream = build_output_stream_dispatch(
                        &out_device,
                        &out_config,
                        out_format,
                        rt_state,
                        Arc::clone(&stream_error),
                    )?;

                    input_stream
                        .play()
                        .map_err(|e| AudioEngineError::Stream(e.to_string()))?;
                    output_stream
                        .play()
                        .map_err(|e| AudioEngineError::Stream(e.to_string()))?;

                    Ok(EngineHostParts {
                        ready: EngineReadyParts {
                            sample_rate,
                            sample_clock,
                            calibrated_rtt_samples,
                            mirror_recorder,
                            calibration: cal,
                            monitoring_mode,
                            drone_state,
                            rt_cmd_tx,
                            worker_cmd_tx,
                            worker,
                        },
                        _input_stream: input_stream,
                        _output_stream: output_stream,
                    })
                })();

                match init_result {
                    Ok(host) => {
                        let _ = ready_tx.send(Ok(host.ready));
                        // Keep cpal streams alive on this thread until StudioAudioEngine is dropped.
                        let _ = stop_rx.recv();
                    }
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                    }
                }
            })
            .map_err(|e| AudioEngineError::Stream(e.to_string()))?;

        let ready = match ready_rx.recv() {
            Ok(Ok(parts)) => parts,
            Ok(Err(e)) => {
                let _ = host_join.join();
                return Err(e);
            }
            Err(_) => {
                let _ = host_join.join();
                return Err(AudioEngineError::InvalidState(
                    "Audio host thread terminated".into(),
                ));
            }
        };

        Ok(Self {
            sample_rate: ready.sample_rate,
            sample_clock: ready.sample_clock,
            calibrated_rtt_samples: ready.calibrated_rtt_samples,
            mirror_recorder: ready.mirror_recorder,
            calibration: ready.calibration,
            monitoring_mode: ready.monitoring_mode,
            drone_state: ready.drone_state,
            rt_cmd_tx: ready.rt_cmd_tx,
            worker_cmd_tx: ready.worker_cmd_tx,
            worker: ready.worker,
            host_stop_tx: Some(stop_tx),
            host_join: Some(host_join),
        })
    }

    pub fn start_with_sf2_file(
        sf2_path: impl AsRef<Path>,
        input_device_name: Option<&str>,
        output_device_name: Option<&str>,
        calibration: CalibrationProfile,
    ) -> Result<Self> {
        let bytes = std::fs::read(sf2_path)?;
        Self::start_with_sf2_bytes(&bytes, input_device_name, output_device_name, calibration)
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn calibration(&self) -> &CalibrationProfile {
        &self.calibration
    }

    pub fn telemetry(&self) -> TelemetrySnapshot {
        self.worker.snapshot()
    }

    pub fn lesson_state(&self) -> LessonStateSnapshot {
        self.worker.lesson_snapshot()
    }

    pub fn inspector_state(&self) -> InspectorSnapshot {
        self.worker.inspector_snapshot()
    }

    pub fn set_inspector_enabled(&mut self, enabled: bool) {
        self.push_worker_cmd(WorkerCommand::SetInspectorEnabled(enabled));
    }

    pub fn reset_inspector_histogram(&mut self) {
        self.push_worker_cmd(WorkerCommand::ResetInspectorHistogram);
    }

    /// Extract the most recent latency-aligned take from the unified lock-free Vocal Mirror
    /// ring buffer completely off the RT thread (zero RT allocations or locks).
    pub fn capture_latest_take(
        &mut self,
        duration_secs: f32,
        prefer_last_phrase: bool,
    ) -> Result<VocalMirrorTake> {
        let safe_dur = if duration_secs.is_finite() {
            duration_secs.clamp(1.0, 35.0)
        } else {
            6.0
        };

        // If a phrase just ended and the RT callback is still collecting its final RTT tail,
        // wait briefly (up to 250 ms) so we capture the newly completed phrase rather than a stale one.
        if prefer_last_phrase {
            let deadline = Instant::now() + Duration::from_millis(250);
            while self.mirror_recorder.is_phrase_pending() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(5));
            }
        }

        let (end_w, dur_s) = if prefer_last_phrase {
            if let Some((bm_end, bm_dur)) = self.mirror_recorder.last_phrase_bookmark() {
                (bm_end, bm_dur)
            } else {
                (
                    self.mirror_recorder.total_written(),
                    (safe_dur * self.sample_rate as f32) as usize,
                )
            }
        } else {
            (
                self.mirror_recorder.total_written(),
                (safe_dur * self.sample_rate as f32) as usize,
            )
        };

        let rtt = self.calibrated_rtt_samples.load(Ordering::Relaxed);
        let take = self
            .mirror_recorder
            .extract_aligned_take_at(end_w, dur_s, rtt);
        Ok(take)
    }

    /// Play a saved Voice Journal WAV snippet back through the audio engine.
    pub fn play_saved_take(&mut self, take: VocalMirrorTake) {
        self.send_rt(AudioRtCommand::PlayExternalTake { take, gain: 0.95 });
    }

    /// Start a deterministic 4-Step Studio Lesson phrase (Contextualize -> Breath -> Sing -> Review).
    pub fn start_exercise_phrase(
        &mut self,
        exercise: ExerciseSpec,
        root_midi: i32,
        bpm: f32,
        breath_beats: u32,
        use_v7_modulation: bool,
        guide_level: f32,
    ) {
        if let Ok(mut ds) = self.drone_state.write() {
            ds.0 = false;
        }
        let lead = (self.sample_rate as u64 / 50).max(256);
        let start_sample = self.sample_clock.load(Ordering::Relaxed) + lead;
        self.push_worker_cmd(WorkerCommand::StartLessonTrace {
            exercise: exercise.clone(),
            root_midi,
            bpm,
            breath_beats,
            start_sample,
        });
        self.send_rt(AudioRtCommand::PlayExercisePhrase {
            exercise,
            root_midi,
            bpm,
            breath_beats,
            use_v7_modulation,
            guide_level,
            start_sample,
        });
    }

    /// Immediately stop an active lesson phrase and silence accompaniment.
    pub fn stop_exercise_phrase(&mut self) {
        if let Ok(mut ds) = self.drone_state.write() {
            ds.0 = false;
        }
        self.push_worker_cmd(WorkerCommand::StopLessonTrace);
        self.send_rt(AudioRtCommand::AllNotesOff);
        self.send_rt(AudioRtCommand::StopVocalMirror);
    }

    /// Configure or toggle the standalone harmonic Drone / Tanpura mode.
    pub fn set_drone(&mut self, cfg: DroneConfig) {
        if cfg.enabled {
            self.push_worker_cmd(WorkerCommand::StopLessonTrace);
        }
        if self.try_send_rt(AudioRtCommand::SetDrone(cfg)) {
            if let Ok(mut ds) = self.drone_state.write() {
                *ds = (cfg.enabled, cfg.root_midi.clamp(36, 72));
            }
        }
    }

    pub fn send_rt(&mut self, cmd: AudioRtCommand) {
        let _ = self.try_send_rt(cmd);
    }

    fn try_send_rt(&mut self, mut cmd: AudioRtCommand) -> bool {
        for _ in 0..4 {
            match self.rt_cmd_tx.push(cmd) {
                Ok(()) => return true,
                Err(rtrb::PushError::Full(returned)) => {
                    cmd = returned;
                    thread::yield_now();
                }
            }
        }
        eprintln!("[cowssitura] RT command ring full; dropped command");
        false
    }

    fn push_worker_cmd(&mut self, mut cmd: WorkerCommand) {
        for _ in 0..4 {
            match self.worker_cmd_tx.push(cmd) {
                Ok(()) => return,
                Err(rtrb::PushError::Full(returned)) => {
                    cmd = returned;
                    thread::yield_now();
                }
            }
        }
        eprintln!("[cowssitura] DSP worker command ring full; dropped command");
    }

    /// Enforce safe monitoring policy: dry pass-through is only allowed if RTT < 12 ms.
    pub fn set_monitoring_mode(&mut self, requested: MonitoringMode) -> MonitoringMode {
        let safe = enforce_safe_monitoring(requested, self.calibration.dry_monitor_allowed);
        if self.try_send_rt(AudioRtCommand::SetMonitoringMode(safe)) {
            self.calibration.comfort_reverb_enabled = safe != MonitoringMode::Off;
            if let Ok(mut guard) = self.monitoring_mode.write() {
                *guard = safe;
            }
            safe
        } else {
            self.monitoring_mode
                .read()
                .map(|g| *g)
                .unwrap_or(MonitoringMode::ComfortReverbOnly)
        }
    }

    pub fn set_noise_gate_dbfs(&mut self, gate_dbfs: f32) {
        if gate_dbfs.is_finite() {
            let clamped = gate_dbfs.clamp(-90.0, -10.0);
            self.calibration.noise_gate_dbfs = clamped;
            self.push_worker_cmd(WorkerCommand::SetNoiseGate(clamped));
        }
    }

    /// Apply a completed latency calibration result to Vocal Mirror alignment, DSP worker, and Safe Monitor guard.
    pub fn apply_latency_calibration(&mut self, rtt_samples: usize, rtt_ms: f32, dry_allowed: bool) {
        let clamped_samples = rtt_samples.min(self.sample_rate as usize * 2);
        let safe_ms = if rtt_ms.is_finite() {
            rtt_ms.clamp(0.0, 2000.0)
        } else {
            25.0
        };
        let safe_dry = dry_allowed && safe_ms < dsp_core::calibration::MAX_SAFE_DRY_MONITOR_MS;
        self.calibration.rtt_samples = clamped_samples;
        self.calibration.rtt_ms = safe_ms;
        self.calibration.dry_monitor_allowed = safe_dry;
        self.calibrated_rtt_samples
            .store(clamped_samples, Ordering::Relaxed);
        self.send_rt(AudioRtCommand::SetRttSamples(clamped_samples));
        let current = self
            .monitoring_mode
            .read()
            .map(|g| *g)
            .unwrap_or(MonitoringMode::ComfortReverbOnly);
        self.set_monitoring_mode(current);
    }

    /// Begin ambient room noise floor calibration (~2 seconds).
    pub fn start_noise_floor_calibration(&mut self) {
        let frames = ((2.0 * self.sample_rate as f32) / dsp_core::MPM_HOP_SIZE as f32) as usize;
        self.push_worker_cmd(WorkerCommand::StartNoiseFloorCapture {
            target_frames: frames.max(60),
        });
    }

    /// Step 1 of bleed check: capture ~1.0 s of silence baseline.
    pub fn start_bleed_baseline(&mut self) {
        self.push_worker_cmd(WorkerCommand::StartBleedBaseline {
            target_samples: self.sample_rate as usize,
        });
    }

    /// Step 2 of bleed check: play a piano reference chord while sampling mic capture.
    pub fn run_bleed_playback_test(&mut self) {
        self.push_worker_cmd(WorkerCommand::StartBleedPlaybackCapture {
            target_samples: self.sample_rate as usize,
        });
        self.send_rt(AudioRtCommand::PlayIChord {
            root_midi: 60,
            duration_beats: 2.0,
            bpm: 110.0,
        });
    }

    /// Play a swept-sine chirp and capture mic input synchronized at exact `chirp_pos == 0`
    /// inside the output callback to measure exact round-trip latency.
    pub fn start_latency_chirp_test(&mut self) {
        let chirp = generate_latency_chirp(self.sample_rate as f32, 220.0, 0.45);
        let capture_len = chirp.len() + (self.sample_rate as usize / 2); // chirp + 500 ms window
        let capture_buf = Vec::with_capacity(capture_len);
        self.send_rt(AudioRtCommand::TriggerChirp {
            chirp,
            capture_buf,
            capture_len,
        });
    }

    pub fn set_profiler_stage(&mut self, stage: ProfilerStage) {
        self.push_worker_cmd(WorkerCommand::SetProfilerStage(stage));
    }

    pub fn clear_profiler(&mut self) {
        self.push_worker_cmd(WorkerCommand::ClearProfiler);
    }

    pub fn finalize_profiler(&mut self) {
        self.push_worker_cmd(WorkerCommand::FinalizeProfiler);
    }

    pub fn replay_vocal_mirror(&mut self, duration_secs: f32, prefer_last_phrase: bool) {
        let safe_dur = if duration_secs.is_finite() {
            duration_secs.clamp(1.0, 30.0)
        } else {
            6.0
        };
        self.send_rt(AudioRtCommand::ReplayVocalMirror {
            duration_secs: safe_dur,
            vocal_gain: 1.0,
            piano_gain: 0.42,
            prefer_last_phrase,
        });
    }
}

/// Hard safety rule: dry pass-through is strictly forbidden when round-trip latency >= 12 ms.
pub fn enforce_safe_monitoring(requested: MonitoringMode, dry_allowed: bool) -> MonitoringMode {
    match requested {
        MonitoringMode::DryAndReverb if !dry_allowed => MonitoringMode::ComfortReverbOnly,
        other => other,
    }
}

fn build_input_stream_dispatch(
    device: &cpal::Device,
    config: &StreamConfig,
    format: SampleFormat,
    in_ch: usize,
    mic_to_dsp_tx: Producer<f32>,
    mic_to_out_tx: Producer<f32>,
    err_state: Arc<RwLock<Option<String>>>,
) -> Result<Stream> {
    match format {
        SampleFormat::F32 => {
            build_input_stream_typed::<f32>(device, config, in_ch, mic_to_dsp_tx, mic_to_out_tx, err_state)
        }
        SampleFormat::I16 => {
            build_input_stream_typed::<i16>(device, config, in_ch, mic_to_dsp_tx, mic_to_out_tx, err_state)
        }
        SampleFormat::U16 => {
            build_input_stream_typed::<u16>(device, config, in_ch, mic_to_dsp_tx, mic_to_out_tx, err_state)
        }
        SampleFormat::I32 => {
            build_input_stream_typed::<i32>(device, config, in_ch, mic_to_dsp_tx, mic_to_out_tx, err_state)
        }
        SampleFormat::F64 => {
            build_input_stream_typed::<f64>(device, config, in_ch, mic_to_dsp_tx, mic_to_out_tx, err_state)
        }
        other => Err(AudioEngineError::Stream(format!(
            "Unsupported input sample format: {other:?}"
        ))),
    }
}

fn build_input_stream_typed<T>(
    device: &cpal::Device,
    config: &StreamConfig,
    in_ch: usize,
    mut mic_to_dsp_tx: Producer<f32>,
    mut mic_to_out_tx: Producer<f32>,
    err_state: Arc<RwLock<Option<String>>>,
) -> Result<Stream>
where
    T: SizedSample + Sample,
    f32: cpal::FromSample<T>,
{
    device
        .build_input_stream(
            config,
            move |data: &[T], _: &cpal::InputCallbackInfo| {
                let inv_ch = 1.0 / in_ch.max(1) as f32;
                for frame in data.chunks(in_ch.max(1)) {
                    let mut acc = 0.0_f32;
                    for &s in frame {
                        acc += f32::from_sample(s);
                    }
                    let mono = acc * inv_ch;
                    let _ = mic_to_dsp_tx.push(mono);
                    let _ = mic_to_out_tx.push(mono);
                }
            },
            move |err| {
                eprintln!("[cowssitura] input stream error: {err}");
                if let Ok(mut g) = err_state.write() {
                    if g.is_none() {
                        *g = Some(format!("Input audio device disconnected ({err})"));
                    }
                }
            },
            None,
        )
        .map_err(|e| AudioEngineError::Stream(e.to_string()))
}

fn build_output_stream_dispatch(
    device: &cpal::Device,
    config: &StreamConfig,
    format: SampleFormat,
    rt_state: RtOutputState,
    err_state: Arc<RwLock<Option<String>>>,
) -> Result<Stream> {
    match format {
        SampleFormat::F32 => build_output_stream_f32(device, config, rt_state, err_state),
        SampleFormat::I16 => build_output_stream_converted::<i16>(device, config, rt_state, err_state),
        SampleFormat::U16 => build_output_stream_converted::<u16>(device, config, rt_state, err_state),
        SampleFormat::I32 => build_output_stream_converted::<i32>(device, config, rt_state, err_state),
        SampleFormat::F64 => build_output_stream_converted::<f64>(device, config, rt_state, err_state),
        other => Err(AudioEngineError::Stream(format!(
            "Unsupported output sample format: {other:?}"
        ))),
    }
}

fn build_output_stream_f32(
    device: &cpal::Device,
    config: &StreamConfig,
    mut rt_state: RtOutputState,
    err_state: Arc<RwLock<Option<String>>>,
) -> Result<Stream> {
    device
        .build_output_stream(
            config,
            move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                rt_state.process_block_f32(data);
            },
            move |err| {
                eprintln!("[cowssitura] output stream error: {err}");
                if let Ok(mut g) = err_state.write() {
                    if g.is_none() {
                        *g = Some(format!("Output audio device disconnected ({err})"));
                    }
                }
            },
            None,
        )
        .map_err(|e| AudioEngineError::Stream(e.to_string()))
}

fn build_output_stream_converted<T>(
    device: &cpal::Device,
    config: &StreamConfig,
    mut rt_state: RtOutputState,
    err_state: Arc<RwLock<Option<String>>>,
) -> Result<Stream>
where
    T: SizedSample + Sample + cpal::FromSample<f32>,
{
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
                // Zero-allocation chunking via pre-allocated `mix_buf` (never calls `resize`).
                let chunk_cap = rt_state.mix_buf.len();
                for out_chunk in data.chunks_mut(chunk_cap) {
                    let n = out_chunk.len();
                    let mut tmp = std::mem::take(&mut rt_state.mix_buf);
                    rt_state.process_block_f32(&mut tmp[..n]);
                    for (dst, &src) in out_chunk.iter_mut().zip(tmp[..n].iter()) {
                        *dst = T::from_sample(src);
                    }
                    rt_state.mix_buf = tmp;
                }
            },
            move |err| {
                eprintln!("[cowssitura] output stream error: {err}");
                if let Ok(mut g) = err_state.write() {
                    if g.is_none() {
                        *g = Some(format!("Output audio device disconnected ({err})"));
                    }
                }
            },
            None,
        )
        .map_err(|e| AudioEngineError::Stream(e.to_string()))
}

fn choose_buffer_size(
    dev: &cpal::Device,
    is_in: bool,
    format: SampleFormat,
    channels: u16,
    sample_rate: u32,
    preferred: u32,
) -> BufferSize {
    // On iOS, CoreAudio / AVAudioSession manages hardware I/O buffer sizing directly.
    #[cfg(target_os = "ios")]
    {
        let _ = (dev, is_in, format, channels, sample_rate, preferred);
        return BufferSize::Default;
    }

    #[cfg(not(target_os = "ios"))]
    {
        let check_range = |buf: &cpal::SupportedBufferSize| match *buf {
            cpal::SupportedBufferSize::Range { min, max } => {
                if preferred >= min && preferred <= max {
                    Some(BufferSize::Fixed(preferred))
                } else {
                    Some(BufferSize::Fixed(preferred.clamp(min, max)))
                }
            }
            cpal::SupportedBufferSize::Unknown => None,
        };

        if is_in {
            if let Ok(cfgs) = dev.supported_input_configs() {
                for c in cfgs {
                    if c.sample_format() == format
                        && c.channels() == channels
                        && c.min_sample_rate().0 <= sample_rate
                        && c.max_sample_rate().0 >= sample_rate
                    {
                        if let Some(bs) = check_range(c.buffer_size()) {
                            return bs;
                        }
                    }
                }
            }
        } else if let Ok(cfgs) = dev.supported_output_configs() {
            for c in cfgs {
                if c.sample_format() == format
                    && c.channels() == channels
                    && c.min_sample_rate().0 <= sample_rate
                    && c.max_sample_rate().0 >= sample_rate
                {
                    if let Some(bs) = check_range(c.buffer_size()) {
                        return bs;
                    }
                }
            }
        }
        BufferSize::Default
    }
}

#[allow(clippy::too_many_arguments)]
fn choose_sample_rate(
    out_dev: &cpal::Device,
    in_dev: &cpal::Device,
    out_fmt: SampleFormat,
    in_fmt: SampleFormat,
    out_ch: u16,
    in_ch: u16,
    out_fallback: u32,
    in_fallback: u32,
) -> u32 {
    let supports_rate = |dev: &cpal::Device, is_in: bool, fmt: SampleFormat, ch: u16, rate: u32| {
        if is_in {
            dev.supported_input_configs()
                .map(|mut cfgs| {
                    cfgs.any(|c| {
                        c.sample_format() == fmt
                            && c.channels() == ch
                            && c.min_sample_rate().0 <= rate
                            && c.max_sample_rate().0 >= rate
                    })
                })
                .unwrap_or(false)
        } else {
            dev.supported_output_configs()
                .map(|mut cfgs| {
                    cfgs.any(|c| {
                        c.sample_format() == fmt
                            && c.channels() == ch
                            && c.min_sample_rate().0 <= rate
                            && c.max_sample_rate().0 >= rate
                    })
                })
                .unwrap_or(false)
        }
    };

    for &rate in &[48_000_u32, 44_100, out_fallback, in_fallback, 96_000, 32_000] {
        if supports_rate(out_dev, false, out_fmt, out_ch, rate)
            && supports_rate(in_dev, true, in_fmt, in_ch, rate)
        {
            return rate;
        }
    }
    out_fallback
}
