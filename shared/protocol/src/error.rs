//! Protocol errors with explicit failure classification.

use thiserror::Error;

pub type Result<T> = std::result::Result<T, ProtocolError>;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ProtocolError {
    #[error("invalid magic bytes: expected {expected:?}, got {actual:?}")]
    InvalidMagic {
        expected: [u8; 4],
        actual: [u8; 4],
    },

    #[error("unsupported protocol version: {0}")]
    UnsupportedVersion(u8),

    #[error("unknown message type code: 0x{0:02x}")]
    UnknownMessageType(u8),

    #[error("invalid audio stream id: {0}")]
    InvalidStreamId(u8),

    #[error("frame truncated: expected at least {expected} bytes, got {actual}")]
    TruncatedFrame { expected: usize, actual: usize },

    #[error("payload length {actual} exceeds maximum allowed {max}")]
    PayloadTooLarge { actual: usize, max: usize },

    #[error("exact datagram length mismatch: header declares {declared}, packet has {actual}")]
    LengthMismatch { declared: usize, actual: usize },

    #[error("invalid audio configuration: {0}")]
    InvalidAudioConfig(String),

    #[error("invalid payload encoding: {0}")]
    InvalidPayload(String),
}
