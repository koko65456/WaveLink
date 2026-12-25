//! Audio engine error types.

use thiserror::Error;
use wavelink_protocol::ProtocolError;

pub type Result<T> = std::result::Result<T, AudioError>;

#[derive(Debug, Error)]
pub enum AudioError {
    #[error("protocol/config error: {0}")]
    Protocol(#[from] ProtocolError),

    #[error("Opus codec error (code {code}): {message}")]
    Opus { code: i32, message: String },

    #[error("PipeWire connection or permission failure: {0}")]
    PipeWire(String),

    #[error("audio device unavailable: {0}")]
    DeviceUnavailable(String),

    #[error("audio stream interrupted: {0}")]
    StreamInterrupted(String),

    #[error("invalid audio buffer size: expected {expected}, got {actual}")]
    InvalidFrameSize { expected: usize, actual: usize },
}
