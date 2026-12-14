use std::sync::Mutex;

use audio_engine::{
    list_audio_devices, AudioDeviceList, AudioRtCommand, JournalEntry, LessonStateSnapshot,
    MonitoringMode, OfflineJournalStore, ProfilerStage, StudioAudioEngine, TelemetrySnapshot,
    CH_PIANO,
};
use dsp_core::calibration::CalibrationProfile;
use dsp_core::drone::{DroneConfig, DroneVoicing};
use dsp_core::exercise::{
    builtin_exercises, generate_chromatic_plan, sample_exercise_pack_json, ChromaticStep,
    ExercisePack, ExerciseSpec,
};
use dsp_core::inspector::InspectorSnapshot;
use dsp_core::midi_looper::{builtin_melody_phrases, MelodyPhrase};
use dsp_core::profiler::{VocalProfile, VoiceArchetype};
use tauri::{Manager, State};

/// Embedded 100%-offline Studio Piano + Warm Pad + Woodblock SoundFont2 bank.
const BUNDLED_SF2: &[u8] = include_bytes!("../../../../assets/soundfonts/cowssitura_studio_piano.sf2");

struct AppState {
    engine: Mutex<Option<StudioAudioEngine>>,
    saved_profile: Mutex<Option<VocalProfile>>,
    journal: Mutex<OfflineJournalStore>,
    melody_phrases: Mutex<Vec<MelodyPhrase>>,
    exercise_packs: Mutex<Vec<ExercisePack>>,
}

fn find_exercise(state: &AppState, id: &str) -> Option<ExerciseSpec> {
    if let Some(ex) = builtin_exercises().into_iter().find(|e| e.id == id) {
        return Some(ex);
    }
    if let Ok(packs) = state.exercise_packs.lock() {
        for pack in packs.iter() {
            if let Some(ex) = pack.exercises.iter().find(|e| e.id == id) {
                return Some(ex.clone());
            }
        }
    }
    None
}

fn default_safe_profile() -> VocalProfile {
    VocalProfile {
        speaking_midi: 52.0,
        comfortable_low_midi: 48.0,  // C3
        comfortable_high_midi: 69.0, // A4
        passaggio_low_midi: 60.0,    // C4
        passaggio_high_midi: 65.0,   // F4
        archetype: VoiceArchetype::Tenor,
    }
}

#[tauri::command]
fn list_devices() -> Result<AudioDeviceList, String> {
    list_audio_devices().map_err(|e| e.to_string())
}

#[tauri::command]
fn load_saved_profile(state: State<'_, AppState>) -> Option<VocalProfile> {
    state.saved_profile.lock().ok().and_then(|g| g.clone())
}

#[tauri::command]
fn load_saved_calibration(state: State<'_, AppState>) -> Option<CalibrationProfile> {
    state
        .journal
        .lock()
        .ok()
        .and_then(|s| s.load_calibration())
}

#[tauri::command]
fn save_vocal_profile(state: State<'_, AppState>, profile: VocalProfile) -> Result<(), String> {
    if let Ok(mut saved) = state.saved_profile.lock() {
        *saved = Some(profile.clone());
    }
    if let Ok(store) = state.journal.lock() {
        store.save_vocal_profile(&profile).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
fn start_engine(
    state: State<'_, AppState>,
    input_device: Option<String>,
    output_device: Option<String>,
    noise_gate_dbfs: f32,
) -> Result<u32, String> {
    let mut guard = state.engine.lock().map_err(|e| e.to_string())?;
    *guard = None;

    let mut cal = state
        .journal
        .lock()
        .ok()
        .and_then(|s| s.load_calibration())
        .unwrap_or_default();
    cal.noise_gate_dbfs = noise_gate_dbfs;

    let mut engine = StudioAudioEngine::start_with_sf2_bytes(
        BUNDLED_SF2,
        input_device.as_deref(),
        output_device.as_deref(),
        cal,
    )
    .map_err(|e| e.to_string())?;
    engine.set_noise_gate_dbfs(noise_gate_dbfs);
    if let Ok(store) = state.journal.lock() {
        let _ = store.save_calibration(engine.calibration());
    }
    let sr = engine.sample_rate();
    *guard = Some(engine);
    Ok(sr)
}

#[tauri::command]
fn get_telemetry(state: State<'_, AppState>) -> Result<TelemetrySnapshot, String> {
    let guard = state.engine.lock().map_err(|e| e.to_string())?;
    let snap = guard.as_ref().map(|e| e.telemetry()).unwrap_or_default();
    if let Some(ref prof) = snap.vocal_profile {
        if let Ok(mut saved) = state.saved_profile.lock() {
            if saved.is_none() {
                *saved = Some(prof.clone());
                if let Ok(store) = state.journal.lock() {
                    let _ = store.save_vocal_profile(prof);
                }
            }
        }
    }
    Ok(snap)
}

#[tauri::command]
fn get_lesson_state(state: State<'_, AppState>) -> Result<LessonStateSnapshot, String> {
    let guard = state.engine.lock().map_err(|e| e.to_string())?;
    Ok(guard.as_ref().map(|e| e.lesson_state()).unwrap_or_default())
}

#[tauri::command]
fn get_inspector_state(state: State<'_, AppState>) -> Result<InspectorSnapshot, String> {
    let guard = state.engine.lock().map_err(|e| e.to_string())?;
    Ok(guard
        .as_ref()
        .map(|e| e.inspector_state())
        .unwrap_or_default())
}

#[tauri::command]
fn set_inspector_enabled(state: State<'_, AppState>, enabled: bool) -> Result<(), String> {
    let mut guard = state.engine.lock().map_err(|e| e.to_string())?;
    if let Some(engine) = guard.as_mut() {
        engine.set_inspector_enabled(enabled);
    }
    Ok(())
}

#[tauri::command]
fn reset_inspector_histogram(state: State<'_, AppState>) -> Result<(), String> {
    let mut guard = state.engine.lock().map_err(|e| e.to_string())?;
    if let Some(engine) = guard.as_mut() {
        engine.reset_inspector_histogram();
    }
    Ok(())
}

#[tauri::command]
fn list_exercises() -> Vec<ExerciseSpec> {
    builtin_exercises()
}

#[tauri::command]
fn get_chromatic_plan(
    state: State<'_, AppState>,
    exercise_id: String,
    custom_profile: Option<VocalProfile>,
) -> Result<Vec<ChromaticStep>, String> {
    let ex = find_exercise(&state, &exercise_id)
        .ok_or_else(|| format!("Exercise not found: {exercise_id}"))?;

    let profile = if let Some(p) = custom_profile {
        if let Ok(mut saved) = state.saved_profile.lock() {
            *saved = Some(p.clone());
        }
        p
    } else if let Ok(saved) = state.saved_profile.lock() {
        saved.clone().unwrap_or_else(default_safe_profile)
    } else {
        default_safe_profile()
    };

    Ok(generate_chromatic_plan(&ex, &profile))
}

#[tauri::command]
fn start_exercise_step(
    state: State<'_, AppState>,
    exercise_id: String,
    root_midi: i32,
    bpm: f32,
    breath_beats: u32,
    use_v7_modulation: bool,
    guide_level: f32,
) -> Result<(), String> {
    let ex = find_exercise(&state, &exercise_id)
        .ok_or_else(|| format!("Exercise not found: {exercise_id}"))?;

    let mut guard = state.engine.lock().map_err(|e| e.to_string())?;
    let engine = guard
        .as_mut()
        .ok_or_else(|| "Audio engine not started yet".to_string())?;
    engine.start_exercise_phrase(
        ex,
        root_midi,
        bpm.clamp(50.0, 160.0),
        breath_beats.clamp(0, 4),
        use_v7_modulation,
        guide_level.clamp(0.0, 1.0),
    );
    Ok(())
}

#[tauri::command]
fn stop_exercise_step(state: State<'_, AppState>) -> Result<(), String> {
    let mut guard = state.engine.lock().map_err(|e| e.to_string())?;
    if let Some(engine) = guard.as_mut() {
        engine.stop_exercise_phrase();
    }
    Ok(())
}

// =========================================================================
// PHASE 3: MIDI MELODY PHRASE LOOPER COMMANDS
// =========================================================================
#[tauri::command]
fn list_melody_phrases(state: State<'_, AppState>) -> Result<Vec<MelodyPhrase>, String> {
    let guard = state.melody_phrases.lock().map_err(|e| e.to_string())?;
    Ok(guard.clone())
}

#[tauri::command]
fn set_drone_config(
    state: State<'_, AppState>,
    enabled: bool,
    root_midi: i32,
    voicing: DroneVoicing,
    gain: f32,
) -> Result<(), String> {
    let mut guard = state.engine.lock().map_err(|e| e.to_string())?;
    let engine = guard
        .as_mut()
        .ok_or_else(|| "Audio engine not started yet".to_string())?;
    engine.set_drone(DroneConfig {
        enabled,
        root_midi,
        voicing,
        gain,
    });
    Ok(())
}

#[tauri::command]
fn list_exercise_packs(state: State<'_, AppState>) -> Result<Vec<ExercisePack>, String> {
    let guard = state.exercise_packs.lock().map_err(|e| e.to_string())?;
    Ok(guard.clone())
}

#[tauri::command]
fn import_exercise_pack(
    state: State<'_, AppState>,
    json_text: String,
) -> Result<ExercisePack, String> {
    let pack = {
        let store = state.journal.lock().map_err(|e| e.to_string())?;
        store
            .save_exercise_pack(&json_text)
            .map_err(|e| e.to_string())?
    };
    let mut guard = state.exercise_packs.lock().map_err(|e| e.to_string())?;
    guard.retain(|p| p.id != pack.id);
    guard.push(pack.clone());
    Ok(pack)
}

#[tauri::command]
fn delete_exercise_pack(state: State<'_, AppState>, pack_id: String) -> Result<(), String> {
    {
        let store = state.journal.lock().map_err(|e| e.to_string())?;
        store
            .delete_exercise_pack(&pack_id)
            .map_err(|e| e.to_string())?;
    }
    let mut guard = state.exercise_packs.lock().map_err(|e| e.to_string())?;
    guard.retain(|p| p.id != pack_id);
    Ok(())
}

#[tauri::command]
fn get_exercise_pack_template() -> String {
    sample_exercise_pack_json()
}

#[tauri::command]
fn import_phrase_file(
    state: State<'_, AppState>,
    title: String,
    ext: String,
    bytes: Vec<u8>,
) -> Result<MelodyPhrase, String> {
    let phrase = {
        let store = state.journal.lock().map_err(|e| e.to_string())?;
        store
            .save_custom_phrase(&title, &ext, &bytes)
            .map_err(|e| e.to_string())?
    };
    let mut guard = state.melody_phrases.lock().map_err(|e| e.to_string())?;
    guard.retain(|p| p.id != phrase.id);
    guard.push(phrase.clone());
    Ok(phrase)
}

#[tauri::command]
fn import_midi_bytes(
    state: State<'_, AppState>,
    title: String,
    bytes: Vec<u8>,
) -> Result<MelodyPhrase, String> {
    import_phrase_file(state, title, "mid".to_string(), bytes)
}

#[tauri::command]
fn delete_melody_phrase(state: State<'_, AppState>, phrase_id: String) -> Result<(), String> {
    if !phrase_id.starts_with("custom-") {
        return Err("Built-in phrases cannot be deleted.".to_string());
    }
    {
        let store = state.journal.lock().map_err(|e| e.to_string())?;
        store
            .delete_custom_midi(&phrase_id)
            .map_err(|e| e.to_string())?;
    }
    let mut guard = state.melody_phrases.lock().map_err(|e| e.to_string())?;
    guard.retain(|p| p.id != phrase_id);
    Ok(())
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn start_melody_loop(
    state: State<'_, AppState>,
    phrase_id: String,
    start_bar: u32,
    end_bar: u32,
    transpose_semitones: i32,
    bpm: f32,
    breath_beats: u32,
    guide_level: f32,
) -> Result<(ExerciseSpec, i32), String> {
    let phrase = {
        let guard = state.melody_phrases.lock().map_err(|e| e.to_string())?;
        guard
            .iter()
            .find(|p| p.id == phrase_id)
            .cloned()
            .ok_or_else(|| format!("Melody phrase not found: {phrase_id}"))?
    };

    let (spec, root_midi) = phrase.slice_to_exercise(start_bar, end_bar, transpose_semitones);
    let mut guard = state.engine.lock().map_err(|e| e.to_string())?;
    let engine = guard
        .as_mut()
        .ok_or_else(|| "Audio engine not started yet".to_string())?;
    engine.start_exercise_phrase(
        spec.clone(),
        root_midi,
        bpm.clamp(50.0, 160.0),
        breath_beats.clamp(0, 4),
        false,
        guide_level.clamp(0.0, 1.0),
    );
    Ok((spec, root_midi))
}

#[tauri::command]
fn preview_melody_slice(
    state: State<'_, AppState>,
    phrase_id: String,
    start_bar: u32,
    end_bar: u32,
    transpose_semitones: i32,
) -> Result<(ExerciseSpec, i32), String> {
    let guard = state.melody_phrases.lock().map_err(|e| e.to_string())?;
    let phrase = guard
        .iter()
        .find(|p| p.id == phrase_id)
        .ok_or_else(|| format!("Melody phrase not found: {phrase_id}"))?;
    Ok(phrase.slice_to_exercise(start_bar, end_bar, transpose_semitones))
}

// =========================================================================
// PHASE 3: OFFLINE VOICE JOURNAL COMMANDS
// =========================================================================
#[tauri::command]
fn get_journal_dir(state: State<'_, AppState>) -> Result<String, String> {
    let store = state.journal.lock().map_err(|e| e.to_string())?;
    Ok(store.root_dir().to_string_lossy().to_string())
}

#[tauri::command]
fn list_journal_entries(state: State<'_, AppState>) -> Result<Vec<JournalEntry>, String> {
    let store = state.journal.lock().map_err(|e| e.to_string())?;
    store.list_entries().map_err(|e| e.to_string())
}

#[tauri::command]
fn save_journal_take(
    state: State<'_, AppState>,
    entry: JournalEntry,
    duration_secs: f32,
) -> Result<JournalEntry, String> {
    let take = {
        let mut eng = state.engine.lock().map_err(|e| e.to_string())?;
        if let Some(engine) = eng.as_mut() {
            engine.capture_latest_take(duration_secs, true).ok()
        } else {
            None
        }
    };
    let store = state.journal.lock().map_err(|e| e.to_string())?;
    store
        .save_entry(entry, take.as_ref())
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn play_journal_take(state: State<'_, AppState>, id: String) -> Result<(), String> {
    let take = {
        let store = state.journal.lock().map_err(|e| e.to_string())?;
        store.load_take_wav(&id).map_err(|e| e.to_string())?
    };
    let mut eng = state.engine.lock().map_err(|e| e.to_string())?;
    let engine = eng
        .as_mut()
        .ok_or_else(|| "Connect audio in Setup Step 1 to play saved takes.".to_string())?;
    engine.play_saved_take(take);
    Ok(())
}

#[tauri::command]
fn update_journal_notes(
    state: State<'_, AppState>,
    id: String,
    notes: String,
) -> Result<(), String> {
    let store = state.journal.lock().map_err(|e| e.to_string())?;
    store.update_entry_notes(&id, notes).map_err(|e| e.to_string())
}

#[tauri::command]
fn delete_journal_entry(state: State<'_, AppState>, id: String) -> Result<(), String> {
    let store = state.journal.lock().map_err(|e| e.to_string())?;
    store.delete_entry(&id).map_err(|e| e.to_string())
}

// =========================================================================
// PHASE 1: CALIBRATION, PROFILER & STUDIO CUE COMMANDS
// =========================================================================
#[tauri::command]
fn set_noise_gate(state: State<'_, AppState>, gate_dbfs: f32) -> Result<(), String> {
    let mut guard = state.engine.lock().map_err(|e| e.to_string())?;
    if let Some(engine) = guard.as_mut() {
        engine.set_noise_gate_dbfs(gate_dbfs);
        if let Ok(store) = state.journal.lock() {
            let _ = store.save_calibration(engine.calibration());
        }
    }
    Ok(())
}

#[tauri::command]
fn set_monitoring_mode(
    state: State<'_, AppState>,
    mode: MonitoringMode,
) -> Result<MonitoringMode, String> {
    let mut guard = state.engine.lock().map_err(|e| e.to_string())?;
    if let Some(engine) = guard.as_mut() {
        let actual = engine.set_monitoring_mode(mode);
        if let Ok(store) = state.journal.lock() {
            let _ = store.save_calibration(engine.calibration());
        }
        Ok(actual)
    } else {
        Ok(MonitoringMode::Off)
    }
}

#[tauri::command]
fn start_noise_floor_calibration(state: State<'_, AppState>) -> Result<(), String> {
    let mut guard = state.engine.lock().map_err(|e| e.to_string())?;
    if let Some(engine) = guard.as_mut() {
        engine.start_noise_floor_calibration();
    }
    Ok(())
}

#[tauri::command]
fn start_bleed_baseline(state: State<'_, AppState>) -> Result<(), String> {
    let mut guard = state.engine.lock().map_err(|e| e.to_string())?;
    if let Some(engine) = guard.as_mut() {
        engine.start_bleed_baseline();
    }
    Ok(())
}

#[tauri::command]
fn run_bleed_playback_test(state: State<'_, AppState>) -> Result<(), String> {
    let mut guard = state.engine.lock().map_err(|e| e.to_string())?;
    if let Some(engine) = guard.as_mut() {
        engine.run_bleed_playback_test();
    }
    Ok(())
}

#[tauri::command]
fn start_latency_chirp_test(state: State<'_, AppState>) -> Result<(), String> {
    let mut guard = state.engine.lock().map_err(|e| e.to_string())?;
    if let Some(engine) = guard.as_mut() {
        engine.start_latency_chirp_test();
    }
    Ok(())
}

#[tauri::command]
fn apply_latency_calibration(
    state: State<'_, AppState>,
    rtt_samples: usize,
    rtt_ms: f32,
    dry_allowed: bool,
) -> Result<(), String> {
    let mut guard = state.engine.lock().map_err(|e| e.to_string())?;
    if let Some(engine) = guard.as_mut() {
        engine.apply_latency_calibration(rtt_samples, rtt_ms, dry_allowed);
        if let Ok(store) = state.journal.lock() {
            let _ = store.save_calibration(engine.calibration());
        }
    }
    Ok(())
}

#[tauri::command]
fn set_profiler_stage(state: State<'_, AppState>, stage: ProfilerStage) -> Result<(), String> {
    let mut guard = state.engine.lock().map_err(|e| e.to_string())?;
    if let Some(engine) = guard.as_mut() {
        engine.set_profiler_stage(stage);
    }
    Ok(())
}

#[tauri::command]
fn clear_profiler(state: State<'_, AppState>) -> Result<(), String> {
    let mut guard = state.engine.lock().map_err(|e| e.to_string())?;
    if let Some(engine) = guard.as_mut() {
        engine.clear_profiler();
    }
    if let Ok(mut saved) = state.saved_profile.lock() {
        *saved = None;
    }
    Ok(())
}

#[tauri::command]
fn finalize_profiler(state: State<'_, AppState>) -> Result<(), String> {
    let mut guard = state.engine.lock().map_err(|e| e.to_string())?;
    if let Some(engine) = guard.as_mut() {
        engine.finalize_profiler();
    }
    Ok(())
}

#[tauri::command]
fn play_i_chord(
    state: State<'_, AppState>,
    root_midi: i32,
    duration_beats: f32,
    bpm: f32,
) -> Result<(), String> {
    let mut guard = state.engine.lock().map_err(|e| e.to_string())?;
    if let Some(engine) = guard.as_mut() {
        engine.send_rt(AudioRtCommand::PlayIChord {
            root_midi,
            duration_beats,
            bpm,
        });
    }
    Ok(())
}

#[tauri::command]
fn play_v7_to_i(
    state: State<'_, AppState>,
    target_root_midi: i32,
    bpm: f32,
) -> Result<(), String> {
    let mut guard = state.engine.lock().map_err(|e| e.to_string())?;
    if let Some(engine) = guard.as_mut() {
        engine.send_rt(AudioRtCommand::PlayV7ToICue {
            target_root_midi,
            bpm,
        });
    }
    Ok(())
}

#[tauri::command]
fn play_breath_count(state: State<'_, AppState>, beats: u32, bpm: f32) -> Result<(), String> {
    let mut guard = state.engine.lock().map_err(|e| e.to_string())?;
    if let Some(engine) = guard.as_mut() {
        engine.send_rt(AudioRtCommand::PlayBreathCount { beats, bpm });
    }
    Ok(())
}

#[tauri::command]
fn play_note_preview(state: State<'_, AppState>, key: i32) -> Result<(), String> {
    let mut guard = state.engine.lock().map_err(|e| e.to_string())?;
    if let Some(engine) = guard.as_mut() {
        engine.send_rt(AudioRtCommand::PlayNotePreview {
            channel: CH_PIANO,
            key,
            duration_secs: 0.65,
            velocity: 92,
        });
    }
    Ok(())
}

#[tauri::command]
fn replay_vocal_mirror(
    state: State<'_, AppState>,
    duration_secs: f32,
    prefer_last_phrase: Option<bool>,
) -> Result<(), String> {
    let mut guard = state.engine.lock().map_err(|e| e.to_string())?;
    if let Some(engine) = guard.as_mut() {
        engine.replay_vocal_mirror(duration_secs, prefer_last_phrase.unwrap_or(false));
    }
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            // Use Tauri's sandboxed app_data_dir on iOS/mobile (and desktop fallback)
            let data_dir = app
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| OfflineJournalStore::default_data_dir());
            let store = OfflineJournalStore::open(&data_dir).unwrap_or_else(|_| {
                OfflineJournalStore::open(std::env::temp_dir().join("cowssitura"))
                    .expect("fallback dir")
            });
            let restored_profile = store.load_vocal_profile();
            let mut phrases = builtin_melody_phrases();
            phrases.extend(store.load_custom_midis());
            let packs = store.load_exercise_packs();

            app.manage(AppState {
                engine: Mutex::new(None),
                saved_profile: Mutex::new(restored_profile),
                journal: Mutex::new(store),
                melody_phrases: Mutex::new(phrases),
                exercise_packs: Mutex::new(packs),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            list_devices,
            load_saved_profile,
            load_saved_calibration,
            save_vocal_profile,
            start_engine,
            get_telemetry,
            get_lesson_state,
            get_inspector_state,
            set_inspector_enabled,
            reset_inspector_histogram,
            list_exercises,
            list_exercise_packs,
            import_exercise_pack,
            delete_exercise_pack,
            get_exercise_pack_template,
            set_drone_config,
            get_chromatic_plan,
            start_exercise_step,
            stop_exercise_step,
            list_melody_phrases,
            import_phrase_file,
            import_midi_bytes,
            delete_melody_phrase,
            start_melody_loop,
            preview_melody_slice,
            get_journal_dir,
            list_journal_entries,
            save_journal_take,
            play_journal_take,
            update_journal_notes,
            delete_journal_entry,
            set_noise_gate,
            set_monitoring_mode,
            start_noise_floor_calibration,
            start_bleed_baseline,
            run_bleed_playback_test,
            start_latency_chirp_test,
            apply_latency_calibration,
            set_profiler_stage,
            clear_profiler,
            finalize_profiler,
            play_i_chord,
            play_v7_to_i,
            play_breath_count,
            play_note_preview,
            replay_vocal_mirror,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Cowssitura studio application");
}
