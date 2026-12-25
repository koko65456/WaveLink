//! Network, discovery, session, and cryptographic error types.

use thiserror::Error;
use wavelink_protocol::{ProtocolError, WireErrorCode};

pub type Result<T> = std::result::Result<T, NetworkError>;

#[derive(Debug, Error)]
pub enum NetworkError {
    #[error("protocol error: {0}")]
    Protocol(#[from] ProtocolError),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("cryptographic failure: {0}")]
    Crypto(String),

    #[error("replay packet detected (sequence {sequence})")]
    ReplayDetected { sequence: u64 },

    #[error("unauthorized peer: {0}")]
    Unauthorized(String),

    #[error("peer identity key changed for device {device_id} — manual re-pairing required")]
    IdentityChanged { device_id: String },

    #[error("device {device_id} has been revoked")]
    DeviceRevoked { device_id: String },

    #[error("pairing failed: {0}")]
    PairingFailed(String),

    #[error("pairing code expired")]
    PairingExpired,

    #[error("rate limit exceeded for {peer}")]
    RateLimited { peer: String },

    #[error("remote peer returned protocol error {code:?}: {message}")]
    RemoteError {
        code: WireErrorCode,
        message: String,
    },

    #[error("discovery error: {0}")]
    Discovery(String),

    #[error("connection closed cleanly: {0}")]
    Disconnected(String),

    #[error("connection timed out")]
    Timeout,

    #[error("storage error: {0}")]
    Storage(String),
}
