//! WaveLink authenticated encryption, identity management, pairing, and trusted device store.

pub mod crypto;
pub mod identity;
pub mod trust;

pub use crypto::{
    compute_pairing_mac, compute_transcript_hash, decrypt_audio_packet, decrypt_control_payload,
    derive_session_keys, encrypt_audio_packet, encrypt_control_payload, public_key_fingerprint,
    verify_pairing_mac, EphemeralKeyPair, ReplayWindow, SessionKeys,
};
pub use identity::DeviceIdentity;
pub use trust::{PairingChallenge, TrustedDevice, TrustedDeviceStore};
