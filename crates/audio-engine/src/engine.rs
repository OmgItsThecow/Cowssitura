//! Lock-free full-duplex real-time audio engine orchestrating:
//! - 48 kHz / 128–256 frame input & output streams (`cpal`)
//! - SPSC ring buffers (`rtrb`) between RT callbacks, DSP worker, and UI commands
//! - Sample-accurate `.sf2` accompaniment synthesizer (`AccompanimentSynth`)
//! - Safe monitoring (dry pass-through strictly gated on RTT < 12 ms; else 100%-wet comfort reverb)
//! - Latency-compensated Vocal Mirror ring-buffer recorder & instant playback

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, RwLock};
use std::thread::{self, JoinHandle};

use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::{BufferSize, SampleRate, Stream, StreamConfig};
use dsp_core::calibration::{generate_latency_chirp, CalibrationProfile};
use dsp_core::drone::{DroneConfig, DroneSynth};
use dsp_core::exercise::ExerciseSpec;
use dsp_core::inspector::InspectorSnapshot;
use dsp_core::reverb::{ComfortReverb, ComfortReverbParams};
use rtrb::{Producer, RingBuffer};

use crate::devices::{find_input_device, find_output_device};
use crate::error::{AudioEngineError, Result};
use crate::mirror::{MirrorPlaybackCursor, VocalMirrorRecorder, VocalMirrorTake};
use crate::synth::{AccompanimentSynth, PhraseSchedule};
use crate::worker::{
    spawn_dsp_worker, DspWorkerHandle, LessonStateSnapshot, MonitoringMode, ProfilerStage,
    TelemetrySnapshot, WorkerCommand,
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
    TriggerChirp(Vec<f32>),
    ReplayVocalMirror {
        duration_secs: f32,
        vocal_gain: f32,
        piano_gain: f32,
        prefer_last_phrase: bool,
    },
    PlayExternalTake { take: VocalMirrorTake, gain: f32 },
    ExtractTake {
        duration_secs: f32,
        prefer_last_phrase: bool,
        reply: mpsc::Sender<VocalMirrorTake>,
    },
    StopVocalMirror,
}

struct EngineReadyParts {
    sample_rate: u32,
    sample_clock: Arc<AtomicU64>,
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

                    let sample_rate =
                        choose_sample_rate(&out_device, &in_device, out_default.sample_rate().0);
                    let out_channels = out_default.channels().max(1);
                    let in_channels = in_default.channels().max(1);

                    cal.sample_rate = sample_rate;
                    cal.input_device_name = in_device.name().ok();
                    cal.output_device_name = out_device.name().ok();

                    let out_config = StreamConfig {
                        channels: out_channels,
                        sample_rate: SampleRate(sample_rate),
                        buffer_size: choose_buffer_size(&out_device, false, sample_rate, 256),
                    };
                    let in_config = StreamConfig {
                        channels: in_channels,
                        sample_rate: SampleRate(sample_rate),
                        buffer_size: choose_buffer_size(&in_device, true, sample_rate, 256),
                    };

                    // Lock-free SPSC queues (zero mutexes in RT audio callbacks)
                    let (mut mic_to_dsp_tx, mic_to_dsp_rx) =
                        RingBuffer::<f32>::new(sample_rate as usize * 2);
                    let (mut mic_to_out_tx, mut mic_to_out_rx) =
                        RingBuffer::<f32>::new(sample_rate as usize / 2);
                    let (rt_cmd_tx, mut rt_cmd_rx) = RingBuffer::<AudioRtCommand>::new(256);
                    let (worker_cmd_tx, worker_cmd_rx) = RingBuffer::<WorkerCommand>::new(128);

                    let sample_clock = Arc::new(AtomicU64::new(0));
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

                    let worker = spawn_dsp_worker(
                        sample_rate as f32,
                        mic_to_dsp_rx,
                        worker_cmd_rx,
                        Arc::clone(&sample_clock),
                        Arc::clone(&monitoring_mode),
                        Arc::clone(&stream_error),
                        Arc::clone(&drone_state),
                    );

                    let mut synth =
                        AccompanimentSynth::from_sf2_bytes(&sf2_owned, sample_rate, 4096)?;
                    let mut reverb =
                        ComfortReverb::new(sample_rate as f32, ComfortReverbParams::default());
                    let mut drone = DroneSynth::new(sample_rate as f32);
                    let mut mirror_recorder = VocalMirrorRecorder::new(sample_rate, 60.0);
                    let mut mirror_player = MirrorPlaybackCursor::new();
                    let mut pending_phrase: Option<(u64, usize)> = None;
                    let mut last_phrase_bookmark: Option<(u64, usize)> = None;
                    let mut queued_mirror_replay: Option<(f32, f32)> = None;

                    // Pre-allocated RT synth output slabs (zero allocations inside callback)
                    let mut synth_l = vec![0.0_f32; 4096];
                    let mut synth_r = vec![0.0_f32; 4096];

                    let mut active_mode = initial_mode;
                    let mut calibrated_rtt_samples = cal.rtt_samples;
                    let mut chirp_buf: Option<Vec<f32>> = None;
                    let mut chirp_pos: usize = 0;

                    let in_ch = in_config.channels as usize;
                    let in_err_state = Arc::clone(&stream_error);
                    let input_stream = in_device
                        .build_input_stream(
                            &in_config,
                            move |data: &[f32], _: &cpal::InputCallbackInfo| {
                                for frame in data.chunks(in_ch) {
                                    let mono = frame.iter().copied().sum::<f32>() / in_ch as f32;
                                    let _ = mic_to_dsp_tx.push(mono);
                                    let _ = mic_to_out_tx.push(mono);
                                }
                            },
                            move |err| {
                                eprintln!("[cowssitura] input stream error: {err}");
                                if let Ok(mut g) = in_err_state.write() {
                                    if g.is_none() {
                                        *g = Some(format!("Input audio device disconnected ({err})"));
                                    }
                                }
                            },
                            None,
                        )
                        .map_err(|e| AudioEngineError::Stream(e.to_string()))?;

                    let out_ch = out_config.channels as usize;
                    let sr = out_config.sample_rate.0;
                    let clock = Arc::clone(&sample_clock);
                    let output_stream = out_device
                        .build_output_stream(
                            &out_config,
                            move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                                let frames = data.len() / out_ch;
                                let block_start = clock.load(Ordering::Relaxed);

                                while let Ok(cmd) = rt_cmd_rx.pop() {
                                    match cmd {
                                        AudioRtCommand::PlayNoteOn {
                                            channel,
                                            key,
                                            velocity,
                                        } => synth.note_on_now(channel, key, velocity),
                                        AudioRtCommand::PlayNoteOff { channel, key } => {
                                            synth.note_off_now(channel, key)
                                        }
                                        AudioRtCommand::PlayNotePreview {
                                            channel,
                                            key,
                                            duration_secs,
                                            velocity,
                                        } => synth.schedule_note_preview(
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
                                        } => synth.schedule_i_chord(
                                            root_midi,
                                            block_start,
                                            duration_beats,
                                            bpm,
                                            86,
                                        ),
                                        AudioRtCommand::PlayV7ToICue {
                                            target_root_midi,
                                            bpm,
                                        } => synth.schedule_v7_to_i_cue(
                                            target_root_midi,
                                            block_start,
                                            bpm,
                                        ),
                                        AudioRtCommand::PlayBreathCount { beats, bpm } => {
                                            synth.schedule_breath_count(block_start, beats, bpm)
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
                                            mirror_player.stop();
                                            queued_mirror_replay = None;
                                            let mut dc = drone.config();
                                            if dc.enabled {
                                                dc.enabled = false;
                                                drone.set_config(dc);
                                            }
                                            let spb = (sr as f64 * 60.0) / bpm.max(30.0) as f64;
                                            let total_beats = (exercise.context_beats
                                                + breath_beats as f32
                                                + exercise.sing_beats)
                                                as f64;
                                            let sing_samples =
                                                ((exercise.sing_beats as f64 * spb).round() as usize)
                                                    .max(64);
                                            let sing_end_clock =
                                                start_sample + (total_beats * spb).round() as u64;
                                            pending_phrase = Some((
                                                sing_end_clock + calibrated_rtt_samples as u64,
                                                sing_samples,
                                            ));
                                            synth.schedule_exercise_phrase(PhraseSchedule {
                                                exercise: &exercise,
                                                root_midi,
                                                bpm,
                                                breath_beats,
                                                use_v7_modulation,
                                                guide_level,
                                                start_sample,
                                            });
                                        }
                                        AudioRtCommand::AllNotesOff => {
                                            synth.all_notes_off();
                                            pending_phrase = None;
                                            queued_mirror_replay = None;
                                            let mut dc = drone.config();
                                            if dc.enabled {
                                                dc.enabled = false;
                                                drone.set_config(dc);
                                            }
                                        }
                                        AudioRtCommand::SetTranspose(st) => synth.set_transpose(st),
                                        AudioRtCommand::SetSynthGain(g) => synth.set_master_gain(g),
                                        AudioRtCommand::SetMonitoringMode(m) => {
                                            active_mode = m;
                                            if m == MonitoringMode::Off {
                                                reverb.clear();
                                            }
                                        }
                                        AudioRtCommand::SetReverbParams(p) => reverb.set_params(p),
                                        AudioRtCommand::SetDrone(cfg) => {
                                            if cfg.enabled {
                                                synth.all_notes_off();
                                                mirror_player.stop();
                                                pending_phrase = None;
                                                queued_mirror_replay = None;
                                            }
                                            drone.set_config(cfg);
                                        }
                                        AudioRtCommand::SetRttSamples(s) => {
                                            calibrated_rtt_samples = s
                                        }
                                        AudioRtCommand::TriggerChirp(c) => {
                                            chirp_buf = Some(c);
                                            chirp_pos = 0;
                                        }
                                        AudioRtCommand::ReplayVocalMirror {
                                            duration_secs,
                                            vocal_gain,
                                            piano_gain,
                                            prefer_last_phrase,
                                        } => {
                                            if prefer_last_phrase && pending_phrase.is_some() {
                                                queued_mirror_replay =
                                                    Some((vocal_gain, piano_gain));
                                            } else {
                                                let (end_w, dur_s) = if prefer_last_phrase {
                                                    if let Some((bm_end, bm_dur)) =
                                                        last_phrase_bookmark
                                                    {
                                                        (bm_end, bm_dur)
                                                    } else {
                                                        (
                                                            mirror_recorder.total_written(),
                                                            (duration_secs * sr as f32) as usize,
                                                        )
                                                    }
                                                } else {
                                                    (
                                                        mirror_recorder.total_written(),
                                                        (duration_secs * sr as f32) as usize,
                                                    )
                                                };
                                                mirror_player.start_ring_window(
                                                    &mirror_recorder,
                                                    end_w,
                                                    dur_s,
                                                    calibrated_rtt_samples,
                                                    vocal_gain,
                                                    piano_gain,
                                                );
                                            }
                                        }
                                        AudioRtCommand::PlayExternalTake { take, gain } => {
                                            synth.all_notes_off();
                                            mirror_player.start(take, 0.0, gain);
                                        }
                                        AudioRtCommand::ExtractTake {
                                            duration_secs,
                                            prefer_last_phrase,
                                            reply,
                                        } => {
                                            let (end_w, dur_s) = if prefer_last_phrase {
                                                if let Some((bm_end, bm_dur)) = last_phrase_bookmark
                                                {
                                                    (bm_end, bm_dur)
                                                } else {
                                                    (
                                                        mirror_recorder.total_written(),
                                                        (duration_secs * sr as f32) as usize,
                                                    )
                                                }
                                            } else {
                                                (
                                                    mirror_recorder.total_written(),
                                                    (duration_secs * sr as f32) as usize,
                                                )
                                            };
                                            let take = mirror_recorder.extract_aligned_take_at(
                                                end_w,
                                                dur_s,
                                                calibrated_rtt_samples,
                                            );
                                            let _ = reply.send(take);
                                        }
                                        AudioRtCommand::StopVocalMirror => {
                                            queued_mirror_replay = None;
                                            mirror_player.stop();
                                        }
                                    }
                                }

                                // Guard against input/output clock domain drift accumulating latency.
                                let mic_slots = mic_to_out_rx.slots();
                                if mic_slots > frames + 512 {
                                    for _ in 0..(mic_slots - frames - 256) {
                                        let _ = mic_to_out_rx.pop();
                                    }
                                }

                                let mut frame_offset = 0usize;
                                while frame_offset < frames {
                                    let chunk = (frames - frame_offset).min(synth_l.len());
                                    let chunk_start = block_start + frame_offset as u64;
                                    synth.render_block(
                                        chunk_start,
                                        &mut synth_l[..chunk],
                                        &mut synth_r[..chunk],
                                    );

                                    for i in 0..chunk {
                                        let mic = mic_to_out_rx.pop().unwrap_or(0.0);
                                        let sl = synth_l[i];
                                        let sr_s = synth_r[i];
                                        let (dr_l, dr_r) = drone.next_stereo();

                                        mirror_recorder.push_frame(mic, sl + dr_l, sr_s + dr_r);

                                        if let Some((target_clock, sing_samples)) = pending_phrase {
                                            let cur_clock = chunk_start + i as u64 + 1;
                                            if cur_clock >= target_clock {
                                                let end_w = mirror_recorder.total_written();
                                                last_phrase_bookmark = Some((end_w, sing_samples));
                                                pending_phrase = None;
                                                if let Some((vg, pg)) = queued_mirror_replay.take() {
                                                    mirror_player.start_ring_window(
                                                        &mirror_recorder,
                                                        end_w,
                                                        sing_samples,
                                                        calibrated_rtt_samples,
                                                        vg,
                                                        pg,
                                                    );
                                                }
                                            }
                                        }

                                        let (mon_l, mon_r) = match active_mode {
                                            MonitoringMode::Off => (0.0, 0.0),
                                            MonitoringMode::ComfortReverbOnly => {
                                                reverb.process_mono_to_stereo(mic)
                                            }
                                            MonitoringMode::DryAndReverb => {
                                                let (wl, wr) = reverb.process_mono_to_stereo(mic);
                                                (mic * 0.55 + wl, mic * 0.55 + wr)
                                            }
                                        };

                                        let (mir_l, mir_r) =
                                            mirror_player.next_stereo(&mirror_recorder);

                                        let chirp_s = if let Some(ref cb) = chirp_buf {
                                            if chirp_pos < cb.len() {
                                                let s = cb[chirp_pos];
                                                chirp_pos += 1;
                                                s
                                            } else {
                                                chirp_buf = None;
                                                0.0
                                            }
                                        } else {
                                            0.0
                                        };

                                        let out_l = (sl + dr_l + mon_l + mir_l + chirp_s).tanh();
                                        let out_r = (sr_s + dr_r + mon_r + mir_r + chirp_s).tanh();

                                        let base = (frame_offset + i) * out_ch;
                                        if out_ch == 1 {
                                            data[base] = 0.5 * (out_l + out_r);
                                        } else {
                                            data[base] = out_l;
                                            data[base + 1] = out_r;
                                            for extra in 2..out_ch {
                                                data[base + extra] = 0.0;
                                            }
                                        }
                                    }

                                    frame_offset += chunk;
                                }

                                clock.fetch_add(frames as u64, Ordering::Relaxed);
                            },
                            move |err| {
                                eprintln!("[cowssitura] output stream error: {err}");
                                if let Ok(mut g) = stream_error.write() {
                                    if g.is_none() {
                                        *g = Some(format!("Output audio device disconnected ({err})"));
                                    }
                                }
                            },
                            None,
                        )
                        .map_err(|e| AudioEngineError::Stream(e.to_string()))?;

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

        let ready = ready_rx
            .recv()
            .map_err(|_| AudioEngineError::InvalidState("Audio host thread terminated".into()))??;

        Ok(Self {
            sample_rate: ready.sample_rate,
            sample_clock: ready.sample_clock,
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
        let _ = self
            .worker_cmd_tx
            .push(WorkerCommand::SetInspectorEnabled(enabled));
    }

    pub fn reset_inspector_histogram(&mut self) {
        let _ = self.worker_cmd_tx.push(WorkerCommand::ResetInspectorHistogram);
    }

    /// Extract the most recent latency-aligned take from the Vocal Mirror ring buffer
    /// so it can be persisted to the offline Voice Journal.
    pub fn capture_latest_take(
        &mut self,
        duration_secs: f32,
        prefer_last_phrase: bool,
    ) -> Result<VocalMirrorTake> {
        let (tx, rx) = mpsc::channel();
        self.send_rt(AudioRtCommand::ExtractTake {
            duration_secs: duration_secs.clamp(1.0, 35.0),
            prefer_last_phrase,
            reply: tx,
        });
        rx.recv_timeout(std::time::Duration::from_millis(500))
            .map_err(|_| AudioEngineError::InvalidState("Timed out extracting audio take".into()))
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
        let _ = self.worker_cmd_tx.push(WorkerCommand::StartLessonTrace {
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
        let _ = self.worker_cmd_tx.push(WorkerCommand::StopLessonTrace);
        self.send_rt(AudioRtCommand::AllNotesOff);
        self.send_rt(AudioRtCommand::StopVocalMirror);
    }

    /// Configure or toggle the standalone harmonic Drone / Tanpura mode.
    pub fn set_drone(&mut self, cfg: DroneConfig) {
        if let Ok(mut ds) = self.drone_state.write() {
            *ds = (cfg.enabled, cfg.root_midi.clamp(36, 72));
        }
        if cfg.enabled {
            let _ = self.worker_cmd_tx.push(WorkerCommand::StopLessonTrace);
        }
        self.send_rt(AudioRtCommand::SetDrone(cfg));
    }

    pub fn send_rt(&mut self, cmd: AudioRtCommand) {
        let _ = self.rt_cmd_tx.push(cmd);
    }

    /// Enforce safe monitoring policy: dry pass-through is only allowed if RTT < 12 ms.
    pub fn set_monitoring_mode(&mut self, requested: MonitoringMode) -> MonitoringMode {
        let safe = enforce_safe_monitoring(requested, self.calibration.dry_monitor_allowed);
        self.calibration.comfort_reverb_enabled = safe != MonitoringMode::Off;
        if let Ok(mut guard) = self.monitoring_mode.write() {
            *guard = safe;
        }
        self.send_rt(AudioRtCommand::SetMonitoringMode(safe));
        safe
    }

    pub fn set_noise_gate_dbfs(&mut self, gate_dbfs: f32) {
        self.calibration.noise_gate_dbfs = gate_dbfs;
        let _ = self.worker_cmd_tx.push(WorkerCommand::SetNoiseGate(gate_dbfs));
    }

    /// Apply a completed latency calibration result to both Vocal Mirror alignment and Safe Monitor guard.
    pub fn apply_latency_calibration(&mut self, rtt_samples: usize, rtt_ms: f32, dry_allowed: bool) {
        self.calibration.rtt_samples = rtt_samples;
        self.calibration.rtt_ms = rtt_ms;
        self.calibration.dry_monitor_allowed = dry_allowed;
        self.send_rt(AudioRtCommand::SetRttSamples(rtt_samples));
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
        let _ = self
            .worker_cmd_tx
            .push(WorkerCommand::StartNoiseFloorCapture {
                target_frames: frames.max(60),
            });
    }

    /// Step 1 of bleed check: capture ~1.0 s of silence baseline.
    pub fn start_bleed_baseline(&mut self) {
        let _ = self
            .worker_cmd_tx
            .push(WorkerCommand::StartBleedBaseline {
                target_samples: self.sample_rate as usize,
            });
    }

    /// Step 2 of bleed check: play a piano reference chord while sampling mic capture.
    pub fn run_bleed_playback_test(&mut self) {
        let _ = self
            .worker_cmd_tx
            .push(WorkerCommand::StartBleedPlaybackCapture {
                target_samples: self.sample_rate as usize,
            });
        self.send_rt(AudioRtCommand::PlayIChord {
            root_midi: 60,
            duration_beats: 2.0,
            bpm: 110.0,
        });
    }

    /// Play a swept-sine chirp and capture mic input simultaneously to measure round-trip latency.
    pub fn start_latency_chirp_test(&mut self) {
        let chirp = generate_latency_chirp(self.sample_rate as f32, 220.0, 0.45);
        let capture_len = chirp.len() + (self.sample_rate as usize / 2); // chirp + 500 ms window
        let _ = self
            .worker_cmd_tx
            .push(WorkerCommand::StartLatencyCapture {
                chirp: chirp.clone(),
                target_samples: capture_len,
            });
        self.send_rt(AudioRtCommand::TriggerChirp(chirp));
    }

    pub fn set_profiler_stage(&mut self, stage: ProfilerStage) {
        let _ = self.worker_cmd_tx.push(WorkerCommand::SetProfilerStage(stage));
    }

    pub fn clear_profiler(&mut self) {
        let _ = self.worker_cmd_tx.push(WorkerCommand::ClearProfiler);
    }

    pub fn finalize_profiler(&mut self) {
        let _ = self.worker_cmd_tx.push(WorkerCommand::FinalizeProfiler);
    }

    pub fn replay_vocal_mirror(&mut self, duration_secs: f32, prefer_last_phrase: bool) {
        self.send_rt(AudioRtCommand::ReplayVocalMirror {
            duration_secs: duration_secs.clamp(1.0, 30.0),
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

fn choose_buffer_size(
    dev: &cpal::Device,
    is_in: bool,
    sample_rate: u32,
    preferred: u32,
) -> BufferSize {
    // On iOS, CoreAudio / AVAudioSession manages hardware I/O buffer sizing directly.
    #[cfg(target_os = "ios")]
    {
        let _ = (dev, is_in, sample_rate, preferred);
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
                    if c.min_sample_rate().0 <= sample_rate && c.max_sample_rate().0 >= sample_rate {
                        if let Some(bs) = check_range(c.buffer_size()) {
                            return bs;
                        }
                    }
                }
            }
        } else if let Ok(cfgs) = dev.supported_output_configs() {
            for c in cfgs {
                if c.min_sample_rate().0 <= sample_rate && c.max_sample_rate().0 >= sample_rate {
                    if let Some(bs) = check_range(c.buffer_size()) {
                        return bs;
                    }
                }
            }
        }
        BufferSize::Default
    }
}

fn choose_sample_rate(out_dev: &cpal::Device, in_dev: &cpal::Device, fallback: u32) -> u32 {
    let supports_rate = |dev: &cpal::Device, is_in: bool, rate: u32| -> bool {
        if is_in {
            dev.supported_input_configs()
                .map(|mut cfgs| {
                    cfgs.any(|c| c.min_sample_rate().0 <= rate && c.max_sample_rate().0 >= rate)
                })
                .unwrap_or(false)
        } else {
            dev.supported_output_configs()
                .map(|mut cfgs| {
                    cfgs.any(|c| c.min_sample_rate().0 <= rate && c.max_sample_rate().0 >= rate)
                })
                .unwrap_or(false)
        }
    };
    for &rate in &[48_000_u32, 44_100, fallback, 96_000, 32_000] {
        if supports_rate(out_dev, false, rate) && supports_rate(in_dev, true, rate) {
            return rate;
        }
    }
    fallback
}
