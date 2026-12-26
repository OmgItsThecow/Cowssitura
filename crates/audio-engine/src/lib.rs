//! Real-time full-duplex audio engine for Cowssitura.

pub mod devices;
pub mod engine;
pub mod error;
pub mod journal;
pub mod mirror;
pub mod synth;
pub mod worker;

pub use devices::{list_audio_devices, AudioDeviceInfo, AudioDeviceList};
pub use engine::{enforce_safe_monitoring, AudioRtCommand, StudioAudioEngine};
pub use error::{AudioEngineError, Result};
pub use journal::{JournalEntry, OfflineJournalStore};
pub use mirror::{VocalMirrorRecorder, VocalMirrorTake};
pub use synth::{AccompanimentSynth, CH_GUIDE, CH_METRONOME, CH_PAD, CH_PIANO};
pub use worker::{LessonStage, LessonStateSnapshot, MonitoringMode, ProfilerStage, TelemetrySnapshot};
