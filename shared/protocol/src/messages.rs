//! Strongly-typed JSON payloads for WaveLink discovery and control messages.

use crate::types::{AudioConfig, Capability, Platform, StreamMode, WireErrorCode};
use serde::{Deserialize, Serialize};

/// UDP fallback discovery probe payload (`DISCOVER`, 0x01).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoverPayload {
    pub protocol: String,
    pub protocol_version: u8,
    pub device_id: String,
    pub service_port: u16,
    pub nonce: String,
}

/// UDP fallback discovery unicast response (`DISCOVER_RESPONSE`, 0x02).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoverResponsePayload {
    pub protocol: String,
    pub protocol_version: u8,
    pub device_id: String,
    pub device_name: String,
    pub platform: Platform,
    pub app_version: String,
    pub capabilities: Vec<Capability>,
    pub control_port: u16,
    pub identity_fingerprint: String,
    pub status: String,
    pub nonce: String,
}

/// Initial unencrypted TCP handshake message from client (`HELLO`, 0x10).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelloPayload {
    pub device_id: String,
    pub device_name: String,
    pub platform: Platform,
    pub app_version: String,
    pub protocol_version: u8,
    pub capabilities: Vec<Capability>,
    /// Base64-encoded 32-byte Ed25519 long-term public key.
    pub identity_pubkey_b64: String,
    /// Base64-encoded 32-byte ephemeral X25519 public key.
    pub ephemeral_pubkey_b64: String,
    /// Base64-encoded 32-byte CSPRNG client nonce.
    pub nonce_b64: String,
}

/// Server handshake reply (`HELLO_ACK`, 0x11).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelloAckPayload {
    pub device_id: String,
    pub device_name: String,
    pub platform: Platform,
    pub app_version: String,
    pub protocol_version: u8,
    pub capabilities: Vec<Capability>,
    /// Base64-encoded 32-byte Ed25519 long-term public key.
    pub identity_pubkey_b64: String,
    /// Base64-encoded 32-byte ephemeral X25519 public key.
    pub ephemeral_pubkey_b64: String,
    /// Base64-encoded 32-byte CSPRNG server nonce.
    pub nonce_b64: String,
    /// Lowercase 32-char hex representation of 16-byte session UUID.
    pub session_id_hex: String,
    pub trusted: bool,
    pub pairing_required: bool,
}

/// Encrypted mutual Ed25519 transcript signature (`AUTHENTICATE`, 0x14).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthenticatePayload {
    /// Base64-encoded 64-byte Ed25519 signature over domain-separated transcript hash.
    pub signature_b64: String,
}

/// Encrypted server pairing challenge (`PAIR_REQUEST`, 0x12).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairRequestPayload {
    pub expires_in_secs: u64,
    /// 6-digit transcript-bound Short Authentication String (SAS).
    pub sas_code: String,
    pub peer_name: String,
    pub code_required: bool,
}

/// Encrypted client pairing verification (`PAIR_RESPONSE`, 0x13).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairResponsePayload {
    pub accepted: bool,
    /// Base64-encoded 32-byte HMAC-SHA256(pairing_mac_key, pairing_code || transcript_hash).
    pub code_mac_b64: String,
}

/// Encrypted authentication outcome (`AUTHENTICATE_RESULT`, 0x15).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthenticateResultPayload {
    pub authenticated: bool,
    /// `"trusted"`, `"paired"`, `"pairing_required"`, `"revoked"`, or `"rejected"`.
    pub status: String,
    #[serde(default)]
    pub reason: Option<String>,
}

/// Encrypted request to start an audio streaming session (`SESSION_START`, 0x20).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionStartPayload {
    pub mode: StreamMode,
    /// Client's local UDP listening port for incoming audio packets.
    pub client_udp_port: u16,
    pub audio_config: AudioConfig,
}

/// Encrypted acknowledgement with server UDP media port (`SESSION_START_ACK`, 0x21).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionStartAckPayload {
    pub accepted: bool,
    pub mode: StreamMode,
    /// Server's local UDP port for receiving client audio & sending audio.
    pub server_udp_port: u16,
    pub negotiated_config: AudioConfig,
    #[serde(default)]
    pub reason: Option<String>,
}

/// Encrypted request to stop active streaming while keeping control connected (`SESSION_STOP`, 0x22).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionStopPayload {
    pub reason: String,
}

/// Encrypted dynamic audio configuration update (`AUDIO_CONFIG`, 0x23).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioConfigPayload {
    pub config: AudioConfig,
}

/// Encrypted audio configuration acknowledgement (`AUDIO_CONFIG_ACK`, 0x24).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioConfigAckPayload {
    pub applied: bool,
    pub config: AudioConfig,
    #[serde(default)]
    pub reason: Option<String>,
}

/// Encrypted real-time playback/capture controls (`CONTROL_UPDATE`, 0x25).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ControlUpdatePayload {
    /// Volume multiplier `0.0..=2.0` (1.0 = 100%).
    #[serde(default)]
    pub volume: Option<f32>,
    #[serde(default)]
    pub muted: Option<bool>,
    #[serde(default)]
    pub paused: Option<bool>,
    /// Independent direction enable flags for two-way mode.
    #[serde(default)]
    pub desktop_to_android_enabled: Option<bool>,
    #[serde(default)]
    pub android_to_desktop_enabled: Option<bool>,
}

/// Periodic keep-alive (`HEARTBEAT`, 0x30).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeartbeatPayload {
    pub uptime_ms: u64,
    pub active_streaming: bool,
}

/// RTT probe (`PING`, 0x31).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PingPayload {
    pub ping_id: u64,
    pub client_timestamp_us: u64,
}

/// RTT probe echo (`PONG`, 0x32).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PongPayload {
    pub ping_id: u64,
    pub client_timestamp_us: u64,
    pub server_timestamp_us: u64,
}

/// Graceful disconnect notification (`DISCONNECT`, 0x3F).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisconnectPayload {
    pub reason: String,
}

/// Explicit structured protocol error (`ERROR`, 0xFF).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorPayload {
    pub code: WireErrorCode,
    pub message: String,
}
