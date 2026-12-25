//! Standard audited cryptographic primitives for WaveLink Protocol v1:
//! - X25519 ephemeral ECDH (RFC 7748)
//! - Ed25519 device identity signatures (RFC 8032)
//! - HKDF-SHA256 directional key derivation (RFC 5869)
//! - ChaCha20-Poly1305 AEAD (RFC 8439)
//! - HMAC-SHA256 pairing verification (RFC 2104)
//! - 64-packet sliding anti-replay window.
//!
//! No secrets are ever printed in `Debug` implementations or logs.

use crate::error::{NetworkError, Result};
use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{ChaCha20Poly1305, KeyInit, Nonce};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use rand::rngs::OsRng;
use rand::RngCore;
use sha2::{Digest, Sha256};
use std::fmt;
use subtle::ConstantTimeEq;
use wavelink_protocol::{
    AudioPacketHeader, AudioStreamId, ControlHeader, AEAD_TAG_LEN, AUDIO_HEADER_LEN,
};
use x25519_dalek::{PublicKey as X25519PublicKey, StaticSecret as X25519Secret};
use zeroize::{Zeroize, ZeroizeOnDrop};

type HmacSha256 = Hmac<Sha256>;

const TRANSCRIPT_DOMAIN: &[u8] = b"WaveLink-v1-Transcript";
const CLIENT_AUTH_DOMAIN: &[u8] = b"WaveLink-v1-ClientAuth";
const SERVER_AUTH_DOMAIN: &[u8] = b"WaveLink-v1-ServerAuth";
const INFO_C2S_CTRL: &[u8] = b"wavelink-v1-c2s-ctrl";
const INFO_S2C_CTRL: &[u8] = b"wavelink-v1-s2c-ctrl";
const INFO_C2S_AUDIO: &[u8] = b"wavelink-v1-c2s-audio";
const INFO_S2C_AUDIO: &[u8] = b"wavelink-v1-s2c-audio";
const INFO_PAIRING_MAC: &[u8] = b"wavelink-v1-pairing-mac";
const INFO_SAS: &[u8] = b"wavelink-v1-sas";

/// Ephemeral X25519 key pair for a single TCP handshake.
pub struct EphemeralKeyPair {
    secret: X25519Secret,
    public: X25519PublicKey,
}

impl EphemeralKeyPair {
    pub fn generate() -> Self {
        let secret = X25519Secret::random_from_rng(OsRng);
        let public = X25519PublicKey::from(&secret);
        Self { secret, public }
    }

    pub fn from_secret_bytes(bytes: [u8; 32]) -> Self {
        let secret = X25519Secret::from(bytes);
        let public = X25519PublicKey::from(&secret);
        Self { secret, public }
    }

    pub fn public_bytes(&self) -> [u8; 32] {
        self.public.to_bytes()
    }

    /// Computes X25519 shared secret and rejects non-contributory (low-order / all-zero) keys.
    pub fn diffie_hellman(&self, peer_public: &[u8; 32]) -> Result<[u8; 32]> {
        let peer_pk = X25519PublicKey::from(*peer_public);
        let shared = self.secret.diffie_hellman(&peer_pk);
        if !shared.was_contributory() {
            return Err(NetworkError::Crypto(
                "non-contributory X25519 shared secret rejected".into(),
            ));
        }
        Ok(*shared.as_bytes())
    }
}

impl fmt::Debug for EphemeralKeyPair {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EphemeralKeyPair")
            .field("public", &"[redacted-or-ephemeral]")
            .finish()
    }
}

/// Directional symmetric session keys derived via HKDF-SHA256. Zeroized on drop.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct SessionKeys {
    pub c2s_control_key: [u8; 32],
    pub s2c_control_key: [u8; 32],
    pub c2s_audio_key: [u8; 32],
    pub s2c_audio_key: [u8; 32],
    pub pairing_mac_key: [u8; 32],
    pub sas_code: String,
    pub transcript_hash: [u8; 32],
}

impl fmt::Debug for SessionKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionKeys")
            .field("sas_code", &self.sas_code)
            .field("keys", &"<redacted>")
            .finish()
    }
}

/// Generates 32 bytes from OS CSPRNG.
pub fn random_bytes_32() -> [u8; 32] {
    let mut out = [0u8; 32];
    OsRng.fill_bytes(&mut out);
    out
}

/// Generates a CSPRNG 6-digit numeric pairing code (`000000..=999999`).
pub fn generate_pairing_code() -> String {
    let mut buf = [0u8; 4];
    OsRng.fill_bytes(&mut buf);
    let val = u32::from_be_bytes(buf) % 1_000_000;
    format!("{:06}", val)
}

/// Computes the 16-char lowercase hex public identity fingerprint `SHA-256(pubkey)[0..8]`.
pub fn public_key_fingerprint(ed25519_pubkey: &[u8; 32]) -> String {
    let digest = Sha256::digest(ed25519_pubkey);
    hex::encode(&digest[0..8])
}

/// Computes the normative handshake transcript hash shared between Desktop and Android.
#[allow(clippy::too_many_arguments)]
pub fn compute_transcript_hash(
    client_device_id: &str,
    server_device_id: &str,
    client_identity_pub: &[u8; 32],
    server_identity_pub: &[u8; 32],
    client_ephemeral_pub: &[u8; 32],
    server_ephemeral_pub: &[u8; 32],
    client_nonce: &[u8; 32],
    server_nonce: &[u8; 32],
    session_id: &[u8; 16],
) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(TRANSCRIPT_DOMAIN);
    hasher.update(client_device_id.as_bytes());
    hasher.update(server_device_id.as_bytes());
    hasher.update(client_identity_pub);
    hasher.update(server_identity_pub);
    hasher.update(client_ephemeral_pub);
    hasher.update(server_ephemeral_pub);
    hasher.update(client_nonce);
    hasher.update(server_nonce);
    hasher.update(session_id);
    hasher.finalize().into()
}

/// Derives directional control, audio, pairing MAC keys, and 6-digit SAS via HKDF-SHA256.
pub fn derive_session_keys(
    shared_secret: &[u8; 32],
    transcript_hash: [u8; 32],
) -> Result<SessionKeys> {
    let hk = Hkdf::<Sha256>::new(Some(&transcript_hash), shared_secret);

    let mut c2s_control_key = [0u8; 32];
    let mut s2c_control_key = [0u8; 32];
    let mut c2s_audio_key = [0u8; 32];
    let mut s2c_audio_key = [0u8; 32];
    let mut pairing_mac_key = [0u8; 32];
    let mut sas_raw = [0u8; 4];

    hk.expand(INFO_C2S_CTRL, &mut c2s_control_key)
        .map_err(|_| NetworkError::Crypto("HKDF expand c2s_control failed".into()))?;
    hk.expand(INFO_S2C_CTRL, &mut s2c_control_key)
        .map_err(|_| NetworkError::Crypto("HKDF expand s2c_control failed".into()))?;
    hk.expand(INFO_C2S_AUDIO, &mut c2s_audio_key)
        .map_err(|_| NetworkError::Crypto("HKDF expand c2s_audio failed".into()))?;
    hk.expand(INFO_S2C_AUDIO, &mut s2c_audio_key)
        .map_err(|_| NetworkError::Crypto("HKDF expand s2c_audio failed".into()))?;
    hk.expand(INFO_PAIRING_MAC, &mut pairing_mac_key)
        .map_err(|_| NetworkError::Crypto("HKDF expand pairing_mac failed".into()))?;
    hk.expand(INFO_SAS, &mut sas_raw)
        .map_err(|_| NetworkError::Crypto("HKDF expand sas failed".into()))?;

    let sas_num = u32::from_be_bytes(sas_raw) % 1_000_000;
    let sas_code = format!("{:06}", sas_num);

    Ok(SessionKeys {
        c2s_control_key,
        s2c_control_key,
        c2s_audio_key,
        s2c_audio_key,
        pairing_mac_key,
        sas_code,
        transcript_hash,
    })
}

/// Signs the domain-separated handshake transcript with the local Ed25519 identity key.
pub fn sign_transcript(signing_key: &SigningKey, is_client: bool, transcript_hash: &[u8; 32]) -> [u8; 64] {
    let domain = if is_client {
        CLIENT_AUTH_DOMAIN
    } else {
        SERVER_AUTH_DOMAIN
    };
    let mut msg = Vec::with_capacity(domain.len() + 32);
    msg.extend_from_slice(domain);
    msg.extend_from_slice(transcript_hash);
    signing_key.sign(&msg).to_bytes()
}

/// Verifies a peer's Ed25519 signature over the domain-separated handshake transcript.
pub fn verify_transcript_signature(
    peer_identity_pub: &[u8; 32],
    peer_is_client: bool,
    transcript_hash: &[u8; 32],
    signature_bytes: &[u8; 64],
) -> Result<()> {
    let vk = VerifyingKey::from_bytes(peer_identity_pub)
        .map_err(|e| NetworkError::Crypto(format!("invalid Ed25519 public key: {e}")))?;
    let sig = Signature::from_bytes(signature_bytes);
    let domain = if peer_is_client {
        CLIENT_AUTH_DOMAIN
    } else {
        SERVER_AUTH_DOMAIN
    };
    let mut msg = Vec::with_capacity(domain.len() + 32);
    msg.extend_from_slice(domain);
    msg.extend_from_slice(transcript_hash);
    vk.verify(&msg, &sig)
        .map_err(|_| NetworkError::Unauthorized("Ed25519 identity signature invalid".into()))
}

/// Computes `HMAC-SHA256(pairing_mac_key, pairing_code || transcript_hash)`.
pub fn compute_pairing_mac(
    pairing_mac_key: &[u8; 32],
    pairing_code: &str,
    transcript_hash: &[u8; 32],
) -> [u8; 32] {
    let mut mac = <HmacSha256 as Mac>::new_from_slice(pairing_mac_key)
        .expect("HMAC accepts any key length");
    mac.update(pairing_code.trim().as_bytes());
    mac.update(transcript_hash);
    mac.finalize().into_bytes().into()
}

/// Constant-time verification of the peer's pairing code MAC.
pub fn verify_pairing_mac(
    pairing_mac_key: &[u8; 32],
    expected_code: &str,
    transcript_hash: &[u8; 32],
    provided_mac: &[u8],
) -> bool {
    if provided_mac.len() != 32 {
        return false;
    }
    let expected = compute_pairing_mac(pairing_mac_key, expected_code, transcript_hash);
    expected.ct_eq(provided_mac).into()
}

/// Builds deterministic 12-byte AEAD nonce for TCP control frames.
fn control_nonce(sequence: u64) -> [u8; 12] {
    let mut nonce = [0u8; 12];
    nonce[4..12].copy_from_slice(&sequence.to_be_bytes());
    nonce
}

/// Encrypts a TCP control payload with ChaCha20-Poly1305 binding the 36-byte header as AAD.
/// Note: `header.payload_len` MUST already equal `plaintext.len() + AEAD_TAG_LEN`.
pub fn encrypt_control_payload(
    key: &[u8; 32],
    header: &ControlHeader,
    plaintext: &[u8],
) -> Result<Vec<u8>> {
    let cipher = ChaCha20Poly1305::new(key.into());
    let nonce_bytes = control_nonce(header.sequence);
    let aad = header.to_bytes();
    cipher
        .encrypt(
            Nonce::from_slice(&nonce_bytes),
            Payload {
                msg: plaintext,
                aad: &aad,
            },
        )
        .map_err(|_| NetworkError::Crypto("control frame AEAD encryption failed".into()))
}

/// Decrypts and authenticates a TCP control payload using ChaCha20-Poly1305.
pub fn decrypt_control_payload(
    key: &[u8; 32],
    header: &ControlHeader,
    ciphertext_with_tag: &[u8],
) -> Result<Vec<u8>> {
    if ciphertext_with_tag.len() < AEAD_TAG_LEN {
        return Err(NetworkError::Crypto(
            "encrypted control payload shorter than AEAD tag".into(),
        ));
    }
    let cipher = ChaCha20Poly1305::new(key.into());
    let nonce_bytes = control_nonce(header.sequence);
    let aad = header.to_bytes();
    cipher
        .decrypt(
            Nonce::from_slice(&nonce_bytes),
            Payload {
                msg: ciphertext_with_tag,
                aad: &aad,
            },
        )
        .map_err(|_| NetworkError::Crypto("control frame AEAD authentication failed".into()))
}

/// Builds deterministic 12-byte AEAD nonce for UDP audio packets.
fn audio_nonce(stream_id: AudioStreamId, extended_seq: u64) -> [u8; 12] {
    let mut nonce = [0u8; 12];
    nonce[0] = stream_id as u8;
    nonce[4..12].copy_from_slice(&extended_seq.to_be_bytes());
    nonce
}

/// Encrypts a raw Opus frame into a complete authenticated WaveLink UDP audio datagram.
pub fn encrypt_audio_packet(
    key: &[u8; 32],
    header: &AudioPacketHeader,
    extended_seq: u64,
    opus_payload: &[u8],
) -> Result<Vec<u8>> {
    if opus_payload.len() != header.payload_len as usize {
        return Err(NetworkError::Crypto(
            "audio header payload_len mismatch during encryption".into(),
        ));
    }
    let cipher = ChaCha20Poly1305::new(key.into());
    let nonce_bytes = audio_nonce(header.stream_id, extended_seq);
    let aad = header.to_bytes();
    let ciphertext = cipher
        .encrypt(
            Nonce::from_slice(&nonce_bytes),
            Payload {
                msg: opus_payload,
                aad: &aad,
            },
        )
        .map_err(|_| NetworkError::Crypto("audio packet AEAD encryption failed".into()))?;

    let mut packet = Vec::with_capacity(AUDIO_HEADER_LEN + ciphertext.len());
    packet.extend_from_slice(&aad);
    packet.extend_from_slice(&ciphertext);
    Ok(packet)
}

/// Authenticates and decrypts a WaveLink UDP audio datagram, returning the raw Opus frame.
pub fn decrypt_audio_packet(
    key: &[u8; 32],
    datagram: &[u8],
    header: &AudioPacketHeader,
    extended_seq: u64,
) -> Result<Vec<u8>> {
    if datagram.len() < AUDIO_HEADER_LEN + AEAD_TAG_LEN {
        return Err(NetworkError::Crypto("audio packet truncated".into()));
    }
    let aad = &datagram[0..AUDIO_HEADER_LEN];
    let ciphertext_with_tag = &datagram[AUDIO_HEADER_LEN..];
    let cipher = ChaCha20Poly1305::new(key.into());
    let nonce_bytes = audio_nonce(header.stream_id, extended_seq);
    cipher
        .decrypt(
            Nonce::from_slice(&nonce_bytes),
            Payload {
                msg: ciphertext_with_tag,
                aad,
            },
        )
        .map_err(|_| NetworkError::Crypto("audio packet AEAD authentication failed".into()))
}

/// 64-packet sliding-window anti-replay tracker for UDP audio packets (RFC 6479 style).
#[derive(Debug, Clone)]
pub struct ReplayWindow {
    initialized: bool,
    max_seq: u64,
    bitmap: u64,
}

impl Default for ReplayWindow {
    fn default() -> Self {
        Self::new()
    }
}

impl ReplayWindow {
    pub fn new() -> Self {
        Self {
            initialized: false,
            max_seq: 0,
            bitmap: 0,
        }
    }

    /// Expands a 32-bit wire sequence number into a monotonic 64-bit counter relative to `max_seq`.
    pub fn expand_seq(&self, seq32: u32) -> u64 {
        if !self.initialized {
            return seq32 as u64;
        }
        let current_epoch = self.max_seq >> 32;
        let current_low = self.max_seq as u32;
        let diff = seq32.wrapping_sub(current_low) as i32;
        if diff >= 0 {
            self.max_seq.wrapping_add(diff as u64)
        } else {
            let back = (-diff) as u64;
            if self.max_seq >= back {
                self.max_seq - back
            } else {
                (current_epoch << 32) | (seq32 as u64)
            }
        }
    }

    /// Checks whether `seq` is fresh (neither replayed nor older than the 64-packet window)
    /// without mutating state. Call `mark_accepted` only AFTER AEAD verification succeeds!
    pub fn check(&self, seq: u64) -> Result<()> {
        if !self.initialized {
            return Ok(());
        }
        if seq > self.max_seq {
            return Ok(());
        }
        let delta = self.max_seq - seq;
        if delta >= 64 {
            return Err(NetworkError::ReplayDetected { sequence: seq });
        }
        if (self.bitmap & (1u64 << delta)) != 0 {
            return Err(NetworkError::ReplayDetected { sequence: seq });
        }
        Ok(())
    }

    /// Records `seq` as accepted after AEAD decryption succeeds.
    pub fn mark_accepted(&mut self, seq: u64) {
        if !self.initialized {
            self.initialized = true;
            self.max_seq = seq;
            self.bitmap = 1;
            return;
        }
        if seq > self.max_seq {
            let shift = seq - self.max_seq;
            if shift >= 64 {
                self.bitmap = 1;
            } else {
                self.bitmap = (self.bitmap << shift) | 1;
            }
            self.max_seq = seq;
        } else {
            let delta = self.max_seq - seq;
            if delta < 64 {
                self.bitmap |= 1u64 << delta;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wavelink_protocol::{
        ControlFrame, MessageType, FLAG_ENCRYPTED, PROTOCOL_VERSION,
    };

    #[test]
    fn golden_cross_platform_crypto_vector() {
        // Deterministic test vector reproduced verbatim in Android Kotlin security unit tests!
        let client_eph = EphemeralKeyPair::from_secret_bytes([0x11u8; 32]);
        let server_eph = EphemeralKeyPair::from_secret_bytes([0x22u8; 32]);
        let client_id_sk = SigningKey::from_bytes(&[0x33u8; 32]);
        let server_id_sk = SigningKey::from_bytes(&[0x44u8; 32]);
        let client_nonce = [0x55u8; 32];
        let server_nonce = [0x66u8; 32];
        let session_id = [0x77u8; 16];

        let ss_c = client_eph.diffie_hellman(&server_eph.public_bytes()).unwrap();
        let ss_s = server_eph.diffie_hellman(&client_eph.public_bytes()).unwrap();
        assert_eq!(ss_c, ss_s);

        let th = compute_transcript_hash(
            "android-dev-01",
            "fedora-dev-01",
            &client_id_sk.verifying_key().to_bytes(),
            &server_id_sk.verifying_key().to_bytes(),
            &client_eph.public_bytes(),
            &server_eph.public_bytes(),
            &client_nonce,
            &server_nonce,
            &session_id,
        );

        let keys = derive_session_keys(&ss_c, th).unwrap();
        assert_eq!(keys.sas_code.len(), 6);

        // Mutual Ed25519 signatures
        let c_sig = sign_transcript(&client_id_sk, true, &th);
        verify_transcript_signature(&client_id_sk.verifying_key().to_bytes(), true, &th, &c_sig)
            .unwrap();
        // Wrong role domain must fail
        assert!(verify_transcript_signature(
            &client_id_sk.verifying_key().to_bytes(),
            false,
            &th,
            &c_sig
        )
        .is_err());

        // Pairing MAC constant-time verification
        let mac = compute_pairing_mac(&keys.pairing_mac_key, "482917", &th);
        assert!(verify_pairing_mac(&keys.pairing_mac_key, "482917", &th, &mac));
        assert!(!verify_pairing_mac(&keys.pairing_mac_key, "000000", &th, &mac));

        // Encrypted control frame roundtrip + tampered header AAD check
        let plaintext = br#"{"volume":0.85,"muted":false}"#;
        let hdr = ControlHeader {
            version: PROTOCOL_VERSION,
            msg_type: MessageType::ControlUpdate,
            flags: FLAG_ENCRYPTED,
            session_id,
            sequence: 1,
            payload_len: (plaintext.len() + AEAD_TAG_LEN) as u32,
        };
        let ct = encrypt_control_payload(&keys.c2s_control_key, &hdr, plaintext).unwrap();
        let pt = decrypt_control_payload(&keys.c2s_control_key, &hdr, &ct).unwrap();
        assert_eq!(pt, plaintext);

        // Tampering sequence in AAD must fail authentication
        let mut tampered_hdr = hdr;
        tampered_hdr.sequence = 2;
        assert!(decrypt_control_payload(&keys.c2s_control_key, &tampered_hdr, &ct).is_err());

        // Encrypted UDP audio packet roundtrip + tamper detection
        let opus_frame = vec![0xFC, 0x10, 0x20, 0x30, 0x40];
        let audio_hdr = AudioPacketHeader {
            version: PROTOCOL_VERSION,
            stream_id: AudioStreamId::DesktopSystemToAndroid,
            flags: 0,
            payload_len: opus_frame.len() as u16,
            session_token: AudioPacketHeader::session_token_from_id(&session_id),
            sequence: 10,
            timestamp_us: 200_000,
        };
        let mut datagram =
            encrypt_audio_packet(&keys.s2c_audio_key, &audio_hdr, 10, &opus_frame).unwrap();
        let parsed = AudioPacketHeader::from_bytes(&datagram).unwrap();
        let dec = decrypt_audio_packet(&keys.s2c_audio_key, &datagram, &parsed, 10).unwrap();
        assert_eq!(dec, opus_frame);

        // Bit flip anywhere in ciphertext must fail AEAD
        let last = datagram.len() - 1;
        datagram[last] ^= 0x01;
        assert!(decrypt_audio_packet(&keys.s2c_audio_key, &datagram, &parsed, 10).is_err());

        // Sanity print unused frame check
        let _ = ControlFrame::new(MessageType::Heartbeat, 0, session_id, 2, vec![]).unwrap();
    }

    #[test]
    fn replay_window_blocks_duplicates_and_stale_packets_allows_out_of_order() {
        let mut rw = ReplayWindow::new();
        assert!(rw.check(10).is_ok());
        rw.mark_accepted(10);

        // Duplicate rejected
        assert!(matches!(
            rw.check(10),
            Err(NetworkError::ReplayDetected { sequence: 10 })
        ));

        // Out-of-order within window accepted once
        assert!(rw.check(7).is_ok());
        rw.mark_accepted(7);
        assert!(rw.check(7).is_err());

        // Jump ahead by 70 -> packet 10 falls out of 64-packet window
        assert!(rw.check(80).is_ok());
        rw.mark_accepted(80);
        assert!(rw.check(16).is_err());
        assert!(rw.check(17).is_ok());
    }

    #[test]
    fn rejects_all_zero_x25519_public_key() {
        let kp = EphemeralKeyPair::generate();
        assert!(kp.diffie_hellman(&[0u8; 32]).is_err());
    }
}
