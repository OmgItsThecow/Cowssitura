//! Local 100%-offline Voice Journal, audio snippet archive, and profile persistence.
//!
//! Stores session history (`journal.json`), latency-aligned WAV takes (`takes/*.wav`),
//! and persisted vocal/calibration profiles cleanly inside the user's local data directory.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use dsp_core::calibration::CalibrationProfile;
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

    pub fn load_vocal_profile(&self) -> Option<VocalProfile> {
        let raw = fs::read_to_string(self.profile_path()).ok()?;
        serde_json::from_str(&raw).ok()
    }

    pub fn save_vocal_profile(&self, profile: &VocalProfile) -> Result<()> {
        let json = serde_json::to_string_pretty(profile)
            .map_err(|e| AudioEngineError::Stream(e.to_string()))?;
        fs::write(self.profile_path(), json)?;
        Ok(())
    }

    pub fn load_calibration(&self) -> Option<CalibrationProfile> {
        let raw = fs::read_to_string(self.calibration_path()).ok()?;
        serde_json::from_str(&raw).ok()
    }

    pub fn save_calibration(&self, cal: &CalibrationProfile) -> Result<()> {
        let json = serde_json::to_string_pretty(cal)
            .map_err(|e| AudioEngineError::Stream(e.to_string()))?;
        fs::write(self.calibration_path(), json)?;
        Ok(())
    }

    pub fn list_entries(&self) -> Result<Vec<JournalEntry>> {
        let path = self.journal_path();
        if !path.exists() {
            return Ok(Vec::new());
        }
        let raw = fs::read_to_string(path)?;
        let mut entries: Vec<JournalEntry> = serde_json::from_str(&raw).unwrap_or_default();
        entries.sort_by(|a, b| b.timestamp_unix.cmp(&a.timestamp_unix));
        Ok(entries)
    }

    fn write_entries(&self, entries: &[JournalEntry]) -> Result<()> {
        let json = serde_json::to_string_pretty(entries)
            .map_err(|e| AudioEngineError::Stream(e.to_string()))?;
        fs::write(self.journal_path(), json)?;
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
            entry.id = format!("take-{now}-{}", entries_nonce());
        }

        if let Some(t) = take {
            if !t.vocal_mono.is_empty() {
                let fname = format!("{}.wav", entry.id);
                let wav_path = self.root_dir.join("takes").join(&fname);
                t.export_wav(&wav_path, 1.0, 0.42)?;
                entry.wav_filename = Some(fname);
                entry.duration_secs = t.duration_secs();
            }
        }

        let mut entries = self.list_entries()?;
        entries.insert(0, entry.clone());
        self.write_entries(&entries)?;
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
                let _ = fs::remove_file(self.root_dir.join("takes").join(fname));
            }
            self.write_entries(&entries)?;
        }
        Ok(())
    }

    /// Load a saved stereo WAV take back into a playable `VocalMirrorTake`.
    pub fn load_take_wav(&self, id: &str) -> Result<VocalMirrorTake> {
        let entries = self.list_entries()?;
        let entry = entries
            .into_iter()
            .find(|e| e.id == id)
            .ok_or_else(|| AudioEngineError::InvalidState(format!("Journal entry {id} not found")))?;
        let fname = entry
            .wav_filename
            .ok_or_else(|| AudioEngineError::InvalidState("Entry has no saved WAV snippet".into()))?;
        let path = self.root_dir.join("takes").join(fname);

        let mut reader = hound::WavReader::open(path)
            .map_err(|e| AudioEngineError::Stream(e.to_string()))?;
        let spec = reader.spec();
        let ch = spec.channels.max(1) as usize;

        let samples_f32: Vec<f32> = reader
            .samples::<i16>()
            .filter_map(|s| s.ok())
            .map(|s| s as f32 / 32768.0)
            .collect();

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
            sample_rate: spec.sample_rate,
            vocal_mono,
            ref_left,
            ref_right,
        })
    }
}

fn entries_nonce() -> u32 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_micros())
        .unwrap_or(0)
}
