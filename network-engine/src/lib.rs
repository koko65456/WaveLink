//! WaveLink network engine:
//! - Automatic zero-configuration LAN discovery (mDNS + controlled UDP fallback + network monitor)
//! - Authenticated encrypted TCP control sessions (X25519 + Ed25519 + HKDF-SHA256 + ChaCha20-Poly1305)
//! - Pairing verification, Trusted Devices store, and revocation
//! - Encrypted UDP audio packet transport with 64-packet anti-replay protection

pub mod discovery;
pub mod error;
pub mod security;
pub mod sessions;
pub mod transport;

pub use discovery::{
    AutoDiscoveryService, DiscoveredDevice, DiscoveryEvent, DiscoveryRegistry, DiscoverySource,
    LocalDiscoveryProfile,
};
pub use error::{NetworkError, Result};
pub use security::{DeviceIdentity, PairingChallenge, SessionKeys, TrustedDevice, TrustedDeviceStore};
pub use sessions::{
    accept_control_handshake, connect_control_handshake, AuthenticatedPeer,
    EncryptedControlConnection, PairingApprovalCallback, PairingCodePromptCallback,
};
pub use transport::{ReceivedAudioPacket, TransportStatsSnapshot, UdpAudioTransport};
