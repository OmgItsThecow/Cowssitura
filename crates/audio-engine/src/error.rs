use thiserror::Error;

#[derive(Debug, Error)]
pub enum AudioEngineError {
    #[error("Audio device not found: {0}")]
    DeviceNotFound(String),
    #[error("Failed to query or build audio stream: {0}")]
    Stream(String),
    #[error("Failed to load SoundFont (.sf2): {0}")]
    SoundFont(String),
    #[error("Audio engine is in an invalid state: {0}")]
    InvalidState(String),
    #[error("Serialization error: {0}")]
    Serialization(String),
    #[error("WAV audio error: {0}")]
    Wav(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, AudioEngineError>;
