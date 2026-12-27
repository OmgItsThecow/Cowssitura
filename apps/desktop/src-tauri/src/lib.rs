use std::sync::{Arc, Mutex, OnceLock};

use audio_engine::{
    list_audio_devices, AudioDeviceList, AudioRtCommand, JournalEntry, LessonStateSnapshot,
    MonitoringMode, OfflineJournalStore, ProfilerStage, StudioAudioEngine, TelemetrySnapshot,
    CH_PIANO,
};
use dsp_core::calibration::{CalibrationProfile, MAX_SAFE_DRY_MONITOR_MS};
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

/// Maximum IPC payload size for imported Exercise Pack JSON and MIDI/MusicXML files (5 MiB).
const MAX_IMPORT_BYTES: usize = 5 * 1024 * 1024;
const MAX_TITLE_CHARS: usize = 200;
const MAX_NOTES_CHARS: usize = 10_000;

fn cached_builtin_exercises() -> &'static [ExerciseSpec] {
    static BUILTINS: OnceLock<Vec<ExerciseSpec>> = OnceLock::new();
    BUILTINS.get_or_init(builtin_exercises)
}

struct AppState {
    engine: Arc<Mutex<Option<StudioAudioEngine>>>,
    saved_profile: Arc<Mutex<Option<VocalProfile>>>,
    journal: Arc<Mutex<OfflineJournalStore>>,
    melody_phrases: Arc<Mutex<Vec<MelodyPhrase>>>,
    exercise_packs: Arc<Mutex<Vec<ExercisePack>>>,
}

fn validate_finite_clamped(val: f32, min: f32, max: f32, label: &str) -> Result<f32, String> {
    if !val.is_finite() {
        return Err(format!("Invalid non-finite value for {label}"));
    }
    Ok(val.clamp(min, max))
}

fn validate_phrase_ext(ext: &str) -> Result<String, String> {
    let cleaned = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    match cleaned.as_str() {
        "mid" | "midi" | "xml" | "musicxml" => Ok(cleaned),
        _ => Err(format!(
            "Unsupported file extension '.{cleaned}'. Allowed: .mid, .midi, .xml, .musicxml"
        )),
    }
}

fn validate_vocal_profile(mut p: VocalProfile) -> Result<VocalProfile, String> {
    p.speaking_midi = validate_finite_clamped(p.speaking_midi, 24.0, 96.0, "speaking_midi")?;
    p.comfortable_low_midi =
        validate_finite_clamped(p.comfortable_low_midi, 24.0, 96.0, "comfortable_low_midi")?;
    p.comfortable_high_midi = validate_finite_clamped(
        p.comfortable_high_midi,
        p.comfortable_low_midi,
        108.0,
        "comfortable_high_midi",
    )?;
    let p_lo = validate_finite_clamped(
        p.passaggio_low_midi,
        p.comfortable_low_midi,
        p.comfortable_high_midi,
        "passaggio_low_midi",
    )?;
    let p_hi = validate_finite_clamped(
        p.passaggio_high_midi,
        p_lo + 1.0,
        (p.comfortable_high_midi + 2.0).max(p_lo + 1.0),
        "passaggio_high_midi",
    )?;
    p.passaggio_low_midi = p_lo;
    p.passaggio_high_midi = p_hi;
    Ok(p)
}

fn sanitize_new_journal_entry(mut entry: JournalEntry) -> Result<JournalEntry, String> {
    // Never trust caller-supplied IDs or WAV filenames (prevents path traversal).
    entry.id.clear();
    entry.wav_filename = None;
    if entry.notes.chars().count() > MAX_NOTES_CHARS {
        return Err(format!("Notes exceed maximum length of {MAX_NOTES_CHARS} characters"));
    }
    if entry.exercise_title.chars().count() > MAX_TITLE_CHARS {
        entry.exercise_title = entry.exercise_title.chars().take(MAX_TITLE_CHARS).collect();
    }
    if entry.exercise_id.chars().count() > MAX_TITLE_CHARS {
        entry.exercise_id = entry.exercise_id.chars().take(MAX_TITLE_CHARS).collect();
    }
    entry.bpm = validate_finite_clamped(entry.bpm, 30.0, 240.0, "bpm")?;
    entry.corridor_percent =
        validate_finite_clamped(entry.corridor_percent, 0.0, 100.0, "corridor_percent")?;
    entry.smoothness_percent =
        validate_finite_clamped(entry.smoothness_percent, 0.0, 100.0, "smoothness_percent")?;
    entry.mean_abs_cents =
        validate_finite_clamped(entry.mean_abs_cents, 0.0, 1200.0, "mean_abs_cents")?;
    entry.vibrato_rate_hz =
        validate_finite_clamped(entry.vibrato_rate_hz, 0.0, 20.0, "vibrato_rate_hz")?;
    entry.vibrato_extent_cents =
        validate_finite_clamped(entry.vibrato_extent_cents, 0.0, 400.0, "vibrato_extent_cents")?;
    entry.duration_secs =
        validate_finite_clamped(entry.duration_secs, 0.0, 600.0, "duration_secs")?;
    Ok(entry)
}

fn profiles_differ(a: &VocalProfile, b: &VocalProfile) -> bool {
    (a.speaking_midi - b.speaking_midi).abs() > 1e-3
        || (a.comfortable_low_midi - b.comfortable_low_midi).abs() > 1e-3
        || (a.comfortable_high_midi - b.comfortable_high_midi).abs() > 1e-3
        || (a.passaggio_low_midi - b.passaggio_low_midi).abs() > 1e-3
        || (a.passaggio_high_midi - b.passaggio_high_midi).abs() > 1e-3
        || a.archetype != b.archetype
}

fn find_exercise(state: &AppState, id: &str) -> Option<ExerciseSpec> {
    if let Some(ex) = cached_builtin_exercises().iter().find(|e| e.id == id) {
        return Some(ex.clone());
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
fn get_app_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[tauri::command]
fn open_external_url(url: String) -> Result<(), String> {
    if !url.starts_with("https://github.com/OmgItsThecow/Cowssitura/") {
        return Err("Only Cowssitura GitHub URLs may be opened.".to_string());
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("cmd")
            .args(["/C", "start", "", &url])
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(&url)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(&url)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
async fn list_devices() -> Result<AudioDeviceList, String> {
    tauri::async_runtime::spawn_blocking(|| list_audio_devices().map_err(|e| e.to_string()))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
fn load_saved_profile(state: State<'_, AppState>) -> Result<Option<VocalProfile>, String> {
    let guard = state.saved_profile.lock().map_err(|e| e.to_string())?;
    Ok(guard.clone())
}

#[tauri::command]
fn load_saved_calibration(state: State<'_, AppState>) -> Result<Option<CalibrationProfile>, String> {
    let guard = state.journal.lock().map_err(|e| e.to_string())?;
    Ok(guard.load_calibration())
}

#[tauri::command]
async fn save_vocal_profile(
    state: State<'_, AppState>,
    profile: VocalProfile,
) -> Result<(), String> {
    let valid = validate_vocal_profile(profile)?;
    let journal = Arc::clone(&state.journal);
    let saved_profile = Arc::clone(&state.saved_profile);
    tauri::async_runtime::spawn_blocking(move || {
        // Persist to disk FIRST so in-memory cache never diverges on I/O failure.
        {
            let store = journal.lock().map_err(|e| e.to_string())?;
            store.save_vocal_profile(&valid).map_err(|e| e.to_string())?;
        }
        let mut saved = saved_profile.lock().map_err(|e| e.to_string())?;
        *saved = Some(valid);
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn start_engine(
    state: State<'_, AppState>,
    input_device: Option<String>,
    output_device: Option<String>,
    noise_gate_dbfs: f32,
) -> Result<u32, String> {
    let safe_gate = validate_finite_clamped(noise_gate_dbfs, -90.0, -10.0, "noise_gate_dbfs")?;
    let engine_arc = Arc::clone(&state.engine);
    let journal_arc = Arc::clone(&state.journal);

    tauri::async_runtime::spawn_blocking(move || {
        // 1. Validate requested devices exist BEFORE tearing down any currently working engine.
        audio_engine::devices::find_input_device(input_device.as_deref())
            .map_err(|e| e.to_string())?;
        audio_engine::devices::find_output_device(output_device.as_deref())
            .map_err(|e| e.to_string())?;

        // 2. Load saved calibration off the engine lock.
        let mut cal = {
            let store = journal_arc.lock().map_err(|e| e.to_string())?;
            store.load_calibration().unwrap_or_default()
        };
        cal.noise_gate_dbfs = safe_gate;

        // 3. Remember previous working device pair & take old engine out so its streams release cleanly
        //    (WASAPI/ALSA exclusive devices cannot be opened twice simultaneously), and restore if start fails.
        let prev_devices: Option<(Option<String>, Option<String>, CalibrationProfile)> = {
            let mut guard = engine_arc.lock().map_err(|e| e.to_string())?;
            let prev = guard.as_ref().map(|e| {
                let c = e.calibration().clone();
                (c.input_device_name.clone(), c.output_device_name.clone(), c)
            });
            // Drop previous engine outside any journal lock so OS audio device handles are released.
            let old_engine = guard.take();
            drop(guard);
            drop(old_engine);
            prev
        };

        let start_res = StudioAudioEngine::start_with_sf2_bytes(
            BUNDLED_SF2,
            input_device.as_deref(),
            output_device.as_deref(),
            cal,
        );

        let mut engine = match start_res {
            Ok(e) => e,
            Err(err) => {
                // Attempt to restore previous working engine so the user isn't left stranded.
                if let Some((prev_in, prev_out, prev_cal)) = prev_devices {
                    if let Ok(restored) = StudioAudioEngine::start_with_sf2_bytes(
                        BUNDLED_SF2,
                        prev_in.as_deref(),
                        prev_out.as_deref(),
                        prev_cal,
                    ) {
                        if let Ok(mut guard) = engine_arc.lock() {
                            *guard = Some(restored);
                        }
                    }
                }
                return Err(err.to_string());
            }
        };

        engine.set_noise_gate_dbfs(safe_gate);
        let cal_to_save = engine.calibration().clone();
        let sr = engine.sample_rate();

        {
            let mut guard = engine_arc.lock().map_err(|e| e.to_string())?;
            *guard = Some(engine);
        }

        // Persist updated calibration off the engine lock.
        if let Ok(store) = journal_arc.lock() {
            if let Err(e) = store.save_calibration(&cal_to_save) {
                eprintln!("[cowssitura] failed to persist calibration on start_engine: {e}");
            }
        }
        Ok(sr)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn get_telemetry(state: State<'_, AppState>) -> Result<TelemetrySnapshot, String> {
    // Read snapshot under engine lock and immediately release the engine mutex.
    let snap = {
        let guard = state.engine.lock().map_err(|e| e.to_string())?;
        guard.as_ref().map(|e| e.telemetry()).unwrap_or_default()
    };

    // Persist newly finalized (or re-measured) vocal profile off the engine mutex.
    if let Some(ref prof) = snap.vocal_profile {
        let should_save = {
            let mut saved = state.saved_profile.lock().map_err(|e| e.to_string())?;
            let changed = match saved.as_ref() {
                None => true,
                Some(prev) => profiles_differ(prev, prof),
            };
            if changed {
                *saved = Some(prof.clone());
            }
            changed
        };
        if should_save {
            let journal = Arc::clone(&state.journal);
            let prof_clone = prof.clone();
            tauri::async_runtime::spawn_blocking(move || {
                if let Ok(store) = journal.lock() {
                    if let Err(e) = store.save_vocal_profile(&prof_clone) {
                        eprintln!("[cowssitura] failed to persist finalized vocal profile: {e}");
                    }
                }
            });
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
    cached_builtin_exercises().to_vec()
}

#[tauri::command]
fn get_chromatic_plan(
    state: State<'_, AppState>,
    exercise_id: String,
    custom_profile: Option<VocalProfile>,
) -> Result<Vec<ChromaticStep>, String> {
    let ex = find_exercise(&state, &exercise_id)
        .ok_or_else(|| format!("Exercise not found: {exercise_id}"))?;

    // Pure read-only query: never mutate `state.saved_profile` from `get_chromatic_plan`.
    let profile = if let Some(p) = custom_profile {
        validate_vocal_profile(p)?
    } else {
        let saved = state.saved_profile.lock().map_err(|e| e.to_string())?;
        saved.clone().unwrap_or_else(default_safe_profile)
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
    let safe_bpm = validate_finite_clamped(bpm, 40.0, 200.0, "bpm")?;
    let safe_guide = validate_finite_clamped(guide_level, 0.0, 1.0, "guide_level")?;
    let safe_root = root_midi.clamp(24, 108);
    let safe_breath = breath_beats.min(4);

    let ex = find_exercise(&state, &exercise_id)
        .ok_or_else(|| format!("Exercise not found: {exercise_id}"))?;

    let mut guard = state.engine.lock().map_err(|e| e.to_string())?;
    let engine = guard
        .as_mut()
        .ok_or_else(|| "Audio engine not started yet".to_string())?;
    engine.start_exercise_phrase(
        ex,
        safe_root,
        safe_bpm,
        safe_breath,
        use_v7_modulation,
        safe_guide,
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
// PHASE 3: MIDI MELODY PHRASE LOOPER & EXERCISE PACK COMMANDS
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
    let safe_gain = validate_finite_clamped(gain, 0.0, 1.0, "gain")?;
    let safe_root = root_midi.clamp(36, 72);
    let mut guard = state.engine.lock().map_err(|e| e.to_string())?;
    let engine = guard
        .as_mut()
        .ok_or_else(|| "Audio engine not started yet".to_string())?;
    engine.set_drone(DroneConfig {
        enabled,
        root_midi: safe_root,
        voicing,
        gain: safe_gain,
    });
    Ok(())
}

#[tauri::command]
fn list_exercise_packs(state: State<'_, AppState>) -> Result<Vec<ExercisePack>, String> {
    let guard = state.exercise_packs.lock().map_err(|e| e.to_string())?;
    Ok(guard.clone())
}

#[tauri::command]
async fn import_exercise_pack(
    state: State<'_, AppState>,
    json_text: String,
) -> Result<ExercisePack, String> {
    if json_text.len() > MAX_IMPORT_BYTES {
        return Err(format!(
            "Exercise pack JSON exceeds maximum size ({} MB)",
            MAX_IMPORT_BYTES / (1024 * 1024)
        ));
    }
    let journal = Arc::clone(&state.journal);
    let packs = Arc::clone(&state.exercise_packs);
    tauri::async_runtime::spawn_blocking(move || {
        let pack = {
            let store = journal.lock().map_err(|e| e.to_string())?;
            store
                .save_exercise_pack(&json_text)
                .map_err(|e| e.to_string())?
        };
        let mut guard = packs.lock().map_err(|e| e.to_string())?;
        guard.retain(|p| p.id != pack.id);
        guard.push(pack.clone());
        Ok(pack)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn delete_exercise_pack(
    state: State<'_, AppState>,
    pack_id: String,
) -> Result<(), String> {
    let journal = Arc::clone(&state.journal);
    let packs = Arc::clone(&state.exercise_packs);
    tauri::async_runtime::spawn_blocking(move || {
        {
            let store = journal.lock().map_err(|e| e.to_string())?;
            store
                .delete_exercise_pack(&pack_id)
                .map_err(|e| e.to_string())?;
        }
        let mut guard = packs.lock().map_err(|e| e.to_string())?;
        guard.retain(|p| p.id != pack_id);
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn get_exercise_pack_template() -> String {
    sample_exercise_pack_json()
}

/// Write `cowssitura-pack-template.json` directly inside the local app data directory
/// so template export works reliably even in WKWebView / iOS / WebKitGTK.
#[tauri::command]
async fn save_exercise_pack_template(state: State<'_, AppState>) -> Result<String, String> {
    let journal = Arc::clone(&state.journal);
    tauri::async_runtime::spawn_blocking(move || {
        let root_dir = {
            let store = journal.lock().map_err(|e| e.to_string())?;
            store.root_dir().to_path_buf()
        };
        let dest = root_dir.join("cowssitura-pack-template.json");
        std::fs::write(&dest, sample_exercise_pack_json()).map_err(|e| e.to_string())?;
        Ok(dest.to_string_lossy().to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn import_phrase_file(
    state: State<'_, AppState>,
    title: String,
    ext: String,
    bytes: Vec<u8>,
) -> Result<MelodyPhrase, String> {
    if bytes.len() > MAX_IMPORT_BYTES {
        return Err(format!(
            "Phrase file exceeds maximum size ({} MB)",
            MAX_IMPORT_BYTES / (1024 * 1024)
        ));
    }
    let clean_ext = validate_phrase_ext(&ext)?;
    let clean_title: String = title.trim().chars().take(MAX_TITLE_CHARS).collect();
    let final_title = if clean_title.is_empty() {
        "Imported Phrase".to_string()
    } else {
        clean_title
    };

    let journal = Arc::clone(&state.journal);
    let phrases = Arc::clone(&state.melody_phrases);
    tauri::async_runtime::spawn_blocking(move || {
        let phrase = {
            let store = journal.lock().map_err(|e| e.to_string())?;
            store
                .save_custom_phrase(&final_title, &clean_ext, &bytes)
                .map_err(|e| e.to_string())?
        };
        let mut guard = phrases.lock().map_err(|e| e.to_string())?;
        guard.retain(|p| p.id != phrase.id);
        guard.push(phrase.clone());
        Ok(phrase)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn import_midi_bytes(
    state: State<'_, AppState>,
    title: String,
    bytes: Vec<u8>,
) -> Result<MelodyPhrase, String> {
    import_phrase_file(state, title, "mid".to_string(), bytes).await
}

#[tauri::command]
async fn delete_melody_phrase(
    state: State<'_, AppState>,
    phrase_id: String,
) -> Result<(), String> {
    if !phrase_id.starts_with("custom-") {
        return Err("Built-in phrases cannot be deleted.".to_string());
    }
    let journal = Arc::clone(&state.journal);
    let phrases = Arc::clone(&state.melody_phrases);
    tauri::async_runtime::spawn_blocking(move || {
        {
            let store = journal.lock().map_err(|e| e.to_string())?;
            store
                .delete_custom_midi(&phrase_id)
                .map_err(|e| e.to_string())?;
        }
        let mut guard = phrases.lock().map_err(|e| e.to_string())?;
        guard.retain(|p| p.id != phrase_id);
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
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
    let safe_bpm = validate_finite_clamped(bpm, 40.0, 200.0, "bpm")?;
    let safe_guide = validate_finite_clamped(guide_level, 0.0, 1.0, "guide_level")?;
    let safe_transpose = transpose_semitones.clamp(-24, 24);
    let safe_breath = breath_beats.min(4);

    let phrase = {
        let guard = state.melody_phrases.lock().map_err(|e| e.to_string())?;
        guard
            .iter()
            .find(|p| p.id == phrase_id)
            .cloned()
            .ok_or_else(|| format!("Melody phrase not found: {phrase_id}"))?
    };

    let (spec, root_midi) = phrase.slice_to_exercise(start_bar, end_bar, safe_transpose);
    let mut guard = state.engine.lock().map_err(|e| e.to_string())?;
    let engine = guard
        .as_mut()
        .ok_or_else(|| "Audio engine not started yet".to_string())?;
    engine.start_exercise_phrase(
        spec.clone(),
        root_midi,
        safe_bpm,
        safe_breath,
        false,
        safe_guide,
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
    let safe_transpose = transpose_semitones.clamp(-24, 24);
    let guard = state.melody_phrases.lock().map_err(|e| e.to_string())?;
    let phrase = guard
        .iter()
        .find(|p| p.id == phrase_id)
        .ok_or_else(|| format!("Melody phrase not found: {phrase_id}"))?;
    Ok(phrase.slice_to_exercise(start_bar, end_bar, safe_transpose))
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
async fn list_journal_entries(state: State<'_, AppState>) -> Result<Vec<JournalEntry>, String> {
    let journal = Arc::clone(&state.journal);
    tauri::async_runtime::spawn_blocking(move || {
        let store = journal.lock().map_err(|e| e.to_string())?;
        store.list_entries().map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn save_journal_take(
    state: State<'_, AppState>,
    entry: JournalEntry,
    duration_secs: f32,
) -> Result<JournalEntry, String> {
    let safe_entry = sanitize_new_journal_entry(entry)?;
    let safe_dur = validate_finite_clamped(duration_secs, 1.0, 35.0, "duration_secs")?;

    let engine_arc = Arc::clone(&state.engine);
    let journal_arc = Arc::clone(&state.journal);
    tauri::async_runtime::spawn_blocking(move || {
        let take = {
            let mut eng = engine_arc.lock().map_err(|e| e.to_string())?;
            match eng.as_mut() {
                Some(engine) => Some(
                    engine
                        .capture_latest_take(safe_dur, true)
                        .map_err(|e| e.to_string())?,
                ),
                None => None,
            }
        };
        let store = journal_arc.lock().map_err(|e| e.to_string())?;
        store
            .save_entry(safe_entry, take.as_ref())
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn play_journal_take(state: State<'_, AppState>, id: String) -> Result<(), String> {
    let journal_arc = Arc::clone(&state.journal);
    let engine_arc = Arc::clone(&state.engine);
    tauri::async_runtime::spawn_blocking(move || {
        let take = {
            let store = journal_arc.lock().map_err(|e| e.to_string())?;
            store.load_take_wav(&id).map_err(|e| e.to_string())?
        };
        let mut eng = engine_arc.lock().map_err(|e| e.to_string())?;
        let engine = eng
            .as_mut()
            .ok_or_else(|| "Connect audio in Setup Step 1 to play saved takes.".to_string())?;
        engine.play_saved_take(take);
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn update_journal_notes(
    state: State<'_, AppState>,
    id: String,
    notes: String,
) -> Result<(), String> {
    if notes.chars().count() > MAX_NOTES_CHARS {
        return Err(format!("Notes exceed maximum length of {MAX_NOTES_CHARS} characters"));
    }
    let journal_arc = Arc::clone(&state.journal);
    tauri::async_runtime::spawn_blocking(move || {
        let store = journal_arc.lock().map_err(|e| e.to_string())?;
        store.update_entry_notes(&id, notes).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn delete_journal_entry(state: State<'_, AppState>, id: String) -> Result<(), String> {
    let journal_arc = Arc::clone(&state.journal);
    tauri::async_runtime::spawn_blocking(move || {
        let store = journal_arc.lock().map_err(|e| e.to_string())?;
        store.delete_entry(&id).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

// =========================================================================
// PHASE 1: CALIBRATION, PROFILER & STUDIO CUE COMMANDS
// =========================================================================
#[tauri::command]
async fn set_noise_gate(state: State<'_, AppState>, gate_dbfs: f32) -> Result<(), String> {
    let safe_gate = validate_finite_clamped(gate_dbfs, -90.0, -10.0, "gate_dbfs")?;
    let cal_to_save = {
        let mut guard = state.engine.lock().map_err(|e| e.to_string())?;
        guard.as_mut().map(|engine| {
            engine.set_noise_gate_dbfs(safe_gate);
            engine.calibration().clone()
        })
    };
    if let Some(cal) = cal_to_save {
        let journal = Arc::clone(&state.journal);
        tauri::async_runtime::spawn_blocking(move || {
            let store = journal.lock().map_err(|e| e.to_string())?;
            store.save_calibration(&cal).map_err(|e| e.to_string())
        })
        .await
        .map_err(|e| e.to_string())??;
    }
    Ok(())
}

#[tauri::command]
async fn set_monitoring_mode(
    state: State<'_, AppState>,
    mode: MonitoringMode,
) -> Result<MonitoringMode, String> {
    let result = {
        let mut guard = state.engine.lock().map_err(|e| e.to_string())?;
        guard.as_mut().map(|engine| {
            let actual = engine.set_monitoring_mode(mode);
            (actual, engine.calibration().clone())
        })
    };
    if let Some((actual, cal)) = result {
        let journal = Arc::clone(&state.journal);
        tauri::async_runtime::spawn_blocking(move || {
            let store = journal.lock().map_err(|e| e.to_string())?;
            store.save_calibration(&cal).map_err(|e| e.to_string())
        })
        .await
        .map_err(|e| e.to_string())??;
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
async fn apply_latency_calibration(
    state: State<'_, AppState>,
    rtt_samples: usize,
    rtt_ms: f32,
    #[allow(unused_variables)] dry_allowed: bool,
) -> Result<(), String> {
    let safe_ms = validate_finite_clamped(rtt_ms, 0.0, 2000.0, "rtt_ms")?;
    // Enforce safe-monitoring invariant server-side: never trust client-supplied `dry_allowed`.
    let server_dry_allowed = safe_ms < MAX_SAFE_DRY_MONITOR_MS;

    let cal_to_save = {
        let mut guard = state.engine.lock().map_err(|e| e.to_string())?;
        guard.as_mut().map(|engine| {
            let max_samples = (engine.sample_rate() as usize).saturating_mul(2);
            engine.apply_latency_calibration(
                rtt_samples.min(max_samples),
                safe_ms,
                server_dry_allowed,
            );
            engine.calibration().clone()
        })
    };
    if let Some(cal) = cal_to_save {
        let journal = Arc::clone(&state.journal);
        tauri::async_runtime::spawn_blocking(move || {
            let store = journal.lock().map_err(|e| e.to_string())?;
            store.save_calibration(&cal).map_err(|e| e.to_string())
        })
        .await
        .map_err(|e| e.to_string())??;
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
async fn clear_profiler(state: State<'_, AppState>) -> Result<(), String> {
    {
        let mut guard = state.engine.lock().map_err(|e| e.to_string())?;
        if let Some(engine) = guard.as_mut() {
            engine.clear_profiler();
        }
    }
    {
        let mut saved = state.saved_profile.lock().map_err(|e| e.to_string())?;
        *saved = None;
    }
    // Delete persisted vocal_profile.json from disk so cleared profiles don't reappear on restart.
    let journal = Arc::clone(&state.journal);
    tauri::async_runtime::spawn_blocking(move || {
        let store = journal.lock().map_err(|e| e.to_string())?;
        store.delete_vocal_profile().map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())??;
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
    let safe_root = root_midi.clamp(24, 108);
    let safe_dur = validate_finite_clamped(duration_beats, 0.1, 32.0, "duration_beats")?;
    let safe_bpm = validate_finite_clamped(bpm, 40.0, 200.0, "bpm")?;
    let mut guard = state.engine.lock().map_err(|e| e.to_string())?;
    if let Some(engine) = guard.as_mut() {
        engine.send_rt(AudioRtCommand::PlayIChord {
            root_midi: safe_root,
            duration_beats: safe_dur,
            bpm: safe_bpm,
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
    let safe_root = target_root_midi.clamp(24, 108);
    let safe_bpm = validate_finite_clamped(bpm, 40.0, 200.0, "bpm")?;
    let mut guard = state.engine.lock().map_err(|e| e.to_string())?;
    if let Some(engine) = guard.as_mut() {
        engine.send_rt(AudioRtCommand::PlayV7ToICue {
            target_root_midi: safe_root,
            bpm: safe_bpm,
        });
    }
    Ok(())
}

#[tauri::command]
fn play_breath_count(state: State<'_, AppState>, beats: u32, bpm: f32) -> Result<(), String> {
    let safe_beats = beats.clamp(1, 16);
    let safe_bpm = validate_finite_clamped(bpm, 40.0, 200.0, "bpm")?;
    let mut guard = state.engine.lock().map_err(|e| e.to_string())?;
    if let Some(engine) = guard.as_mut() {
        engine.send_rt(AudioRtCommand::PlayBreathCount {
            beats: safe_beats,
            bpm: safe_bpm,
        });
    }
    Ok(())
}

#[tauri::command]
fn play_note_preview(state: State<'_, AppState>, key: i32) -> Result<(), String> {
    let safe_key = key.clamp(24, 108);
    let mut guard = state.engine.lock().map_err(|e| e.to_string())?;
    if let Some(engine) = guard.as_mut() {
        engine.send_rt(AudioRtCommand::PlayNotePreview {
            channel: CH_PIANO,
            key: safe_key,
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
    let safe_dur = validate_finite_clamped(duration_secs, 1.0, 35.0, "duration_secs")?;
    let mut guard = state.engine.lock().map_err(|e| e.to_string())?;
    if let Some(engine) = guard.as_mut() {
        engine.replay_vocal_mirror(safe_dur, prefer_last_phrase.unwrap_or(false));
    }
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();
    #[cfg(desktop)]
    let builder = builder
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init());
    builder
        .setup(|app| {
            // Use Tauri's sandboxed app_data_dir on iOS/mobile and desktop, returning Err cleanly on failure.
            let data_dir = app
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| OfflineJournalStore::default_data_dir());
            let store = OfflineJournalStore::open(&data_dir).map_err(|e| {
                Box::new(std::io::Error::other(format!(
                    "Failed to initialize Cowssitura data directory {}: {e}",
                    data_dir.display()
                ))) as Box<dyn std::error::Error>
            })?;
            let restored_profile = store.load_vocal_profile();
            let mut phrases = builtin_melody_phrases();
            phrases.extend(store.load_custom_midis());
            let packs = store.load_exercise_packs();

            app.manage(AppState {
                engine: Arc::new(Mutex::new(None)),
                saved_profile: Arc::new(Mutex::new(restored_profile)),
                journal: Arc::new(Mutex::new(store)),
                melody_phrases: Arc::new(Mutex::new(phrases)),
                exercise_packs: Arc::new(Mutex::new(packs)),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_app_version,
            open_external_url,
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
            save_exercise_pack_template,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeric_validators_reject_nan_and_inf() {
        assert!(validate_finite_clamped(f32::NAN, 0.0, 1.0, "gain").is_err());
        assert!(validate_finite_clamped(f32::INFINITY, 40.0, 200.0, "bpm").is_err());
        assert_eq!(
            validate_finite_clamped(999.0, 40.0, 200.0, "bpm").unwrap(),
            200.0
        );
    }

    #[test]
    fn phrase_ext_allowlist_strips_leading_dot_and_rejects_unknown() {
        assert_eq!(validate_phrase_ext(".MusicXML").unwrap(), "musicxml");
        assert_eq!(validate_phrase_ext("mid").unwrap(), "mid");
        assert!(validate_phrase_ext("exe").is_err());
        assert!(validate_phrase_ext("../mid").is_err());
    }

    #[test]
    fn sanitize_new_journal_entry_neutralizes_id_and_wav_filename() {
        let entry = JournalEntry {
            id: "../../evil".into(),
            timestamp_unix: 0,
            exercise_id: "ex1".into(),
            exercise_title: "Title".into(),
            key_name: "C4".into(),
            bpm: 96.0,
            corridor_percent: 85.0,
            smoothness_percent: 90.0,
            mean_abs_cents: 12.0,
            vibrato_rate_hz: 5.5,
            vibrato_extent_cents: 35.0,
            notes: "Good".into(),
            wav_filename: Some("../../outside.wav".into()),
            duration_secs: 5.0,
        };
        let sanitized = sanitize_new_journal_entry(entry).unwrap();
        assert!(sanitized.id.is_empty());
        assert!(sanitized.wav_filename.is_none());

        // Non-finite metrics must be rejected
        let mut bad = sanitized.clone();
        bad.bpm = f32::NAN;
        assert!(sanitize_new_journal_entry(bad).is_err());
    }

    #[test]
    fn vocal_profile_validator_rejects_nan_and_orders_bounds() {
        let mut p = default_safe_profile();
        p.comfortable_low_midi = 65.0;
        p.comfortable_high_midi = 55.0;
        let ok = validate_vocal_profile(p).unwrap();
        assert!(ok.comfortable_high_midi >= ok.comfortable_low_midi);
        assert!(ok.passaggio_high_midi >= ok.passaggio_low_midi + 1.0);

        let mut bad = default_safe_profile();
        bad.speaking_midi = f32::NAN;
        assert!(validate_vocal_profile(bad).is_err());
    }
}
