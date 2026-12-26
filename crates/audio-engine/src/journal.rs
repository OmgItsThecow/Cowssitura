//! Local 100%-offline Voice Journal, audio snippet archive, and profile persistence.
//!
//! Stores session history (`journal.json`), latency-aligned WAV takes (`takes/*.wav`),
//! and persisted vocal/calibration profiles cleanly inside the user's local data directory
//! using atomic temp-file writes and path-traversal guards.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use dsp_core::calibration::CalibrationProfile;
use dsp_core::exercise::{parse_and_validate_exercise_pack, ExercisePack};
use dsp_core::midi_looper::{parse_smf_bytes, MelodyPhrase};
use dsp_core::musicxml::parse_musicxml_bytes;
use dsp_core::profiler::VocalProfile;
use serde::{Deserialize, Serialize};

use crate::error::{AudioEngineError, Result};
use crate::mirror::VocalMirrorTake;

/// A single saved singing practice take in the offline Voice Journal.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JournalEntry {
    pub id: String,
    /// Unix epoch seconds (formatted cleanly in local time by the UI).
    pub timestamp_unix: u64,
    pub exercise_id: String,
    pub exercise_title: String,
    pub key_name: String,
    pub bpm: f32,
    pub corridor_percent: f32,
    pub smoothness_percent: f32,
    pub mean_abs_cents: f32,
    pub vibrato_rate_hz: f32,
    pub vibrato_extent_cents: f32,
    pub notes: String,
    /// Relative filename inside `takes/` if a WAV snippet was saved.
    pub wav_filename: Option<String>,
    pub duration_secs: f32,
}

/// Manages local offline storage for Cowssitura (zero cloud dependencies).
pub struct OfflineJournalStore {
    root_dir: PathBuf,
}

impl OfflineJournalStore {
    /// Open or create the store under `root_dir`.
    pub fn open(root_dir: impl AsRef<Path>) -> Result<Self> {
        let root = root_dir.as_ref().to_path_buf();
        fs::create_dir_all(root.join("takes"))?;
        fs::create_dir_all(root.join("phrases"))?;
        fs::create_dir_all(root.join("packs"))?;
        Ok(Self { root_dir: root })
    }

    /// Resolve the default cross-platform offline data directory:
    /// - Windows: `%APPDATA%\Cowssitura` (fallback `%USERPROFILE%\.cowssitura`)
    /// - Linux/macOS: `$XDG_DATA_HOME/cowssitura` or `$HOME/.local/share/cowssitura`
    pub fn default_data_dir() -> PathBuf {
        #[cfg(target_os = "windows")]
        {
            if let Ok(appdata) = std::env::var("APPDATA") {
                return PathBuf::from(appdata).join("Cowssitura");
            }
            if let Ok(home) = std::env::var("USERPROFILE") {
                return PathBuf::from(home).join(".cowssitura");
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
                if !xdg.is_empty() {
                    return PathBuf::from(xdg).join("cowssitura");
                }
            }
            if let Ok(home) = std::env::var("HOME") {
                return PathBuf::from(home)
                    .join(".local")
                    .join("share")
                    .join("cowssitura");
            }
        }
        PathBuf::from(".cowssitura")
    }

    pub fn root_dir(&self) -> &Path {
        &self.root_dir
    }

    fn journal_path(&self) -> PathBuf {
        self.root_dir.join("journal.json")
    }

    fn profile_path(&self) -> PathBuf {
        self.root_dir.join("vocal_profile.json")
    }

    fn calibration_path(&self) -> PathBuf {
        self.root_dir.join("calibration.json")
    }

    fn phrases_index_path(&self) -> PathBuf {
        self.root_dir.join("phrases.json")
    }

    fn safe_sub_path(&self, subdir: &str, fname: &str, label: &str) -> Result<PathBuf> {
        validate_safe_filename(fname, label)?;
        Ok(self.root_dir.join(subdir).join(fname))
    }

    fn safe_phrase_path(&self, fname: &str) -> Result<PathBuf> {
        self.safe_sub_path("phrases", fname, "phrase")
    }

    fn safe_pack_path(&self, fname: &str) -> Result<PathBuf> {
        self.safe_sub_path("packs", fname, "pack")
    }

    fn safe_take_path(&self, fname: &str) -> Result<PathBuf> {
        self.safe_sub_path("takes", fname, "take")
    }

    /// Parse and persist an imported `.mid` or `.musicxml`/`.xml` file so it remains available across restarts.
    pub fn save_custom_phrase(
        &self,
        title: &str,
        ext: &str,
        bytes: &[u8],
    ) -> Result<MelodyPhrase> {
        let ext_lower = ext.trim().trim_start_matches('.').to_ascii_lowercase();
        let is_xml = ext_lower == "xml" || ext_lower == "musicxml";
        let phrase = if is_xml {
            parse_musicxml_bytes(bytes, title.to_string()).map_err(AudioEngineError::InvalidState)?
        } else {
            parse_smf_bytes(bytes, title.to_string()).map_err(AudioEngineError::InvalidState)?
        };
        let fname = format!("{}.{}", phrase.id, if is_xml { "musicxml" } else { "mid" });
        let path = self.safe_phrase_path(&fname)?;
        atomic_write(&path, bytes)?;

        let mut metas = self.read_phrase_index()?;
        for old in metas.iter().filter(|m| m.id == phrase.id && m.filename != fname) {
            if let Ok(old_path) = self.safe_phrase_path(&old.filename) {
                let _ = fs::remove_file(old_path);
            }
        }
        metas.retain(|m| m.id != phrase.id);
        metas.push(SavedMidiMeta {
            id: phrase.id.clone(),
            title: phrase.title.clone(),
            filename: fname,
        });
        let json = serde_json::to_string_pretty(&metas)
            .map_err(|e| AudioEngineError::Serialization(e.to_string()))?;
        atomic_write(&self.phrases_index_path(), json.as_bytes())?;
        Ok(phrase)
    }

    /// Parse and persist an imported `.mid` file so it remains available across restarts.
    pub fn save_custom_midi(&self, title: &str, bytes: &[u8]) -> Result<MelodyPhrase> {
        self.save_custom_phrase(title, "mid", bytes)
    }

    /// Load all persisted custom `.mid` and `.musicxml` phrases from disk.
    pub fn load_custom_midis(&self) -> Vec<MelodyPhrase> {
        let mut out = Vec::new();
        let Ok(metas) = self.read_phrase_index() else {
            return out;
        };
        for meta in metas {
            let Ok(path) = self.safe_phrase_path(&meta.filename) else {
                continue;
            };
            let Ok(bytes) = fs::read(path) else {
                continue;
            };
            let parsed = if meta.filename.ends_with(".musicxml") || meta.filename.ends_with(".xml")
            {
                parse_musicxml_bytes(&bytes, meta.title)
            } else {
                parse_smf_bytes(&bytes, meta.title)
            };
            if let Ok(phrase) = parsed {
                out.push(phrase);
            }
        }
        out
    }

    /// Validate and persist a community Exercise Pack JSON file.
    pub fn save_exercise_pack(&self, json_str: &str) -> Result<ExercisePack> {
        let pack =
            parse_and_validate_exercise_pack(json_str).map_err(AudioEngineError::InvalidState)?;
        let fname = format!("{}.json", pack.id);
        let path = self.safe_pack_path(&fname)?;
        let normalized = serde_json::to_string_pretty(&pack)
            .map_err(|e| AudioEngineError::Serialization(e.to_string()))?;
        atomic_write(&path, normalized.as_bytes())?;
        Ok(pack)
    }

    /// Load all persisted community Exercise Packs from disk.
    pub fn load_exercise_packs(&self) -> Vec<ExercisePack> {
        let mut out = Vec::new();
        let Ok(entries) = fs::read_dir(self.root_dir.join("packs")) else {
            return out;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("json") {
                if let Ok(raw) = fs::read_to_string(&path) {
                    if let Ok(pack) = parse_and_validate_exercise_pack(&raw) {
                        out.push(pack);
                    }
                }
            }
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }

    /// Delete a persisted community Exercise Pack by ID.
    pub fn delete_exercise_pack(&self, pack_id: &str) -> Result<()> {
        let fname = format!("{pack_id}.json");
        let path = self.safe_pack_path(&fname)?;
        match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(AudioEngineError::Io(e)),
        }
    }

    /// Delete a persisted custom `.mid` / `.musicxml` phrase and its file.
    pub fn delete_custom_midi(&self, id: &str) -> Result<()> {
        let mut metas = self.read_phrase_index()?;
        if let Some(pos) = metas.iter().position(|m| m.id == id) {
            let removed = metas.remove(pos);
            if let Ok(path) = self.safe_phrase_path(&removed.filename) {
                let _ = fs::remove_file(path);
            }
            let json = serde_json::to_string_pretty(&metas)
                .map_err(|e| AudioEngineError::Serialization(e.to_string()))?;
            atomic_write(&self.phrases_index_path(), json.as_bytes())?;
        }
        Ok(())
    }

    fn read_phrase_index(&self) -> Result<Vec<SavedMidiMeta>> {
        let path = self.phrases_index_path();
        if !path.exists() {
            return Ok(Vec::new());
        }
        let raw = fs::read_to_string(&path)?;
        serde_json::from_str(&raw).map_err(|e| AudioEngineError::Serialization(e.to_string()))
    }

    pub fn load_vocal_profile(&self) -> Option<VocalProfile> {
        let raw = fs::read_to_string(self.profile_path()).ok()?;
        serde_json::from_str(&raw).ok()
    }

    pub fn save_vocal_profile(&self, profile: &VocalProfile) -> Result<()> {
        let json = serde_json::to_string_pretty(profile)
            .map_err(|e| AudioEngineError::Serialization(e.to_string()))?;
        atomic_write(&self.profile_path(), json.as_bytes())?;
        Ok(())
    }

    /// Delete the persisted `vocal_profile.json` file (no-op if it does not exist).
    pub fn delete_vocal_profile(&self) -> Result<()> {
        match fs::remove_file(self.profile_path()) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(AudioEngineError::Io(e)),
        }
    }

    pub fn load_calibration(&self) -> Option<CalibrationProfile> {
        let raw = fs::read_to_string(self.calibration_path()).ok()?;
        serde_json::from_str(&raw).ok()
    }

    pub fn save_calibration(&self, cal: &CalibrationProfile) -> Result<()> {
        let json = serde_json::to_string_pretty(cal)
            .map_err(|e| AudioEngineError::Serialization(e.to_string()))?;
        atomic_write(&self.calibration_path(), json.as_bytes())?;
        Ok(())
    }

    pub fn list_entries(&self) -> Result<Vec<JournalEntry>> {
        let path = self.journal_path();
        if !path.exists() {
            return Ok(Vec::new());
        }
        let raw = fs::read_to_string(&path)?;
        let mut entries: Vec<JournalEntry> = serde_json::from_str(&raw)
            .map_err(|e| AudioEngineError::Serialization(format!("Corrupt journal.json: {e}")))?;
        entries.sort_by_key(|a| std::cmp::Reverse(a.timestamp_unix));
        Ok(entries)
    }

    fn write_entries(&self, entries: &[JournalEntry]) -> Result<()> {
        let json = serde_json::to_string_pretty(entries)
            .map_err(|e| AudioEngineError::Serialization(e.to_string()))?;
        atomic_write(&self.journal_path(), json.as_bytes())?;
        Ok(())
    }

    /// Save a new journal entry along with an optional latency-aligned WAV audio take.
    pub fn save_entry(
        &self,
        mut entry: JournalEntry,
        take: Option<&VocalMirrorTake>,
    ) -> Result<JournalEntry> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        if entry.timestamp_unix == 0 {
            entry.timestamp_unix = now;
        }
        if entry.id.is_empty() {
            entry.id = format!("take-{now}-{}", next_entry_nonce());
        } else if !is_safe_id(&entry.id) {
            return Err(AudioEngineError::InvalidState(
                "Invalid journal entry ID".into(),
            ));
        }

        // Never trust a caller-supplied wav_filename when saving a new entry.
        entry.wav_filename = None;

        // Read existing entries BEFORE writing any WAV so corrupt journal.json fails safely.
        let mut entries = self.list_entries()?;

        let mut written_wav_path: Option<PathBuf> = None;
        if let Some(t) = take {
            if t.len_samples() > 0 {
                let fname = format!("{}.wav", entry.id);
                let wav_path = self.safe_take_path(&fname)?;
                t.export_wav(&wav_path, 1.0, 0.42)?;
                entry.wav_filename = Some(fname);
                entry.duration_secs = t.duration_secs();
                written_wav_path = Some(wav_path);
            }
        }

        entries.insert(0, entry.clone());
        if let Err(e) = self.write_entries(&entries) {
            if let Some(p) = written_wav_path {
                let _ = fs::remove_file(p);
            }
            return Err(e);
        }
        Ok(entry)
    }

    /// Update the user's reflection note on an existing journal entry.
    pub fn update_entry_notes(&self, id: &str, notes: String) -> Result<()> {
        let mut entries = self.list_entries()?;
        if let Some(e) = entries.iter_mut().find(|x| x.id == id) {
            e.notes = notes;
            self.write_entries(&entries)?;
        }
        Ok(())
    }

    /// Delete a journal entry and its associated WAV snippet if present.
    pub fn delete_entry(&self, id: &str) -> Result<()> {
        let mut entries = self.list_entries()?;
        if let Some(pos) = entries.iter().position(|x| x.id == id) {
            let removed = entries.remove(pos);
            if let Some(fname) = removed.wav_filename {
                if let Ok(path) = self.safe_take_path(&fname) {
                    let _ = fs::remove_file(path);
                }
            }
            self.write_entries(&entries)?;
        }
        Ok(())
    }

    /// Load a saved WAV take (16/24/32-bit int or 32-bit float) back into a playable `VocalMirrorTake`.
    pub fn load_take_wav(&self, id: &str) -> Result<VocalMirrorTake> {
        let entries = self.list_entries()?;
        let entry = entries
            .into_iter()
            .find(|e| e.id == id)
            .ok_or_else(|| AudioEngineError::InvalidState(format!("Journal entry {id} not found")))?;
        let fname = entry
            .wav_filename
            .ok_or_else(|| AudioEngineError::InvalidState("Entry has no saved WAV snippet".into()))?;
        let path = self.safe_take_path(&fname)?;

        let mut reader = hound::WavReader::open(path)
            .map_err(|e| AudioEngineError::Wav(e.to_string()))?;
        let spec = reader.spec();
        let ch = spec.channels.max(1) as usize;

        let samples_f32: Vec<f32> = match (spec.sample_format, spec.bits_per_sample) {
            (hound::SampleFormat::Int, 16) => reader
                .samples::<i16>()
                .map(|r| r.map(|s| s as f32 / 32768.0))
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(|e| AudioEngineError::Wav(e.to_string()))?,
            (hound::SampleFormat::Int, 24) => reader
                .samples::<i32>()
                .map(|r| r.map(|s| s as f32 / 8_388_608.0))
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(|e| AudioEngineError::Wav(e.to_string()))?,
            (hound::SampleFormat::Int, 32) => reader
                .samples::<i32>()
                .map(|r| r.map(|s| (s as f64 / 2_147_483_648.0) as f32))
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(|e| AudioEngineError::Wav(e.to_string()))?,
            (hound::SampleFormat::Float, 32) => reader
                .samples::<f32>()
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(|e| AudioEngineError::Wav(e.to_string()))?,
            (fmt, bits) => {
                return Err(AudioEngineError::Wav(format!(
                    "Unsupported WAV format: {fmt:?} {bits}-bit"
                )));
            }
        };

        let frames = samples_f32.len() / ch;
        let mut ref_left = Vec::with_capacity(frames);
        let mut ref_right = Vec::with_capacity(frames);
        let vocal_mono = vec![0.0_f32; frames];

        for i in 0..frames {
            let l = samples_f32[i * ch];
            let r = if ch >= 2 { samples_f32[i * ch + 1] } else { l };
            ref_left.push(l);
            ref_right.push(r);
        }

        Ok(VocalMirrorTake {
            sample_rate: spec.sample_rate.max(8_000),
            vocal_mono,
            ref_left,
            ref_right,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SavedMidiMeta {
    id: String,
    title: String,
    filename: String,
}

fn is_safe_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn validate_safe_filename(fname: &str, label: &str) -> Result<()> {
    if fname.is_empty()
        || fname.len() > 200
        || fname.ends_with('.')
        || fname.ends_with(' ')
        || fname.contains('/')
        || fname.contains('\\')
        || fname.contains("..")
    {
        return Err(AudioEngineError::InvalidState(format!(
            "Invalid {label} filename"
        )));
    }
    let single = Path::new(fname)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| *n == fname);
    if single.is_none() {
        return Err(AudioEngineError::InvalidState(format!(
            "Invalid {label} filename"
        )));
    }
    // Reject Windows reserved device names (CON, PRN, AUX, NUL, COM1-9, LPT1-9).
    let stem = fname
        .split('.')
        .next()
        .unwrap_or("")
        .to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    ) {
        return Err(AudioEngineError::InvalidState(format!(
            "Reserved {label} filename"
        )));
    }
    Ok(())
}

fn atomic_write(dest: &Path, bytes: &[u8]) -> Result<()> {
    static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let base = dest
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    let tmp_path = dest.with_file_name(format!(".{base}.{}.{seq}.tmp", std::process::id()));

    let write_res = (|| -> std::io::Result<()> {
        let mut f = fs::File::create(&tmp_path)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        Ok(())
    })();

    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(AudioEngineError::Io(e));
    }

    if let Err(e) = fs::rename(&tmp_path, dest) {
        #[cfg(target_os = "windows")]
        {
            if dest.exists() {
                let _ = fs::remove_file(dest);
                if fs::rename(&tmp_path, dest).is_ok() {
                    return Ok(());
                }
            }
        }
        let _ = fs::remove_file(&tmp_path);
        return Err(AudioEngineError::Io(e));
    }
    Ok(())
}

fn next_entry_nonce() -> String {
    static ENTRY_SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = ENTRY_SEQ.fetch_add(1, Ordering::Relaxed);
    let micros = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_micros())
        .unwrap_or(0);
    format!("{micros:06}-{seq}")
}
