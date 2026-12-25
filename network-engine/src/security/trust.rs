//! Trusted device persistence, revocation, identity-change detection, and short-lived pairing challenges.

use crate::error::{NetworkError, Result};
use crate::security::crypto::{generate_pairing_code, public_key_fingerprint};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use wavelink_protocol::{Platform, MAX_PAIRING_ATTEMPTS, PAIRING_CODE_TTL_SECS};

/// Persisted record for a trusted peer (public metadata & public key only — never secrets).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TrustedDevice {
    pub device_id: String,
    pub device_name: String,
    pub custom_alias: Option<String>,
    pub platform: Platform,
    /// Base64-encoded 32-byte Ed25519 public key.
    pub identity_pubkey_b64: String,
    pub fingerprint: String,
    pub trusted_at_unix: u64,
    pub last_connected_unix: Option<u64>,
    pub auto_connect: bool,
    pub revoked: bool,
}

impl TrustedDevice {
    pub fn display_name(&self) -> &str {
        self.custom_alias.as_deref().unwrap_or(&self.device_name)
    }

    pub fn identity_pubkey_bytes(&self) -> Result<[u8; 32]> {
        let bytes = B64
            .decode(&self.identity_pubkey_b64)
            .map_err(|e| NetworkError::Crypto(format!("invalid stored pubkey b64: {e}")))?;
        bytes
            .try_into()
            .map_err(|_| NetworkError::Crypto("stored pubkey must be 32 bytes".into()))
    }
}

/// Result of checking a connecting peer's identity against the trust store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrustLookup {
    /// Device is known, public key matches, and not revoked.
    Trusted { auto_connect: bool },
    /// Device has never been paired before.
    Unknown,
    /// Device ID exists, but its Ed25519 public key CHANGED — security warning required!
    IdentityChanged { previous_fingerprint: String },
    /// Device was explicitly revoked by the user.
    Revoked,
}

/// Active short-lived pairing challenge bound to one handshake session.
#[derive(Debug, Clone)]
pub struct PairingChallenge {
    pub session_id_hex: String,
    pub peer_device_id: String,
    pub peer_name: String,
    pub peer_platform: Platform,
    pub peer_identity_pubkey: [u8; 32],
    pub pairing_code: String,
    pub sas_code: String,
    pub created_at: Instant,
    pub expires_in: Duration,
    pub failed_attempts: u8,
    pub locally_approved: bool,
}

impl PairingChallenge {
    pub fn new(
        session_id_hex: String,
        peer_device_id: String,
        peer_name: String,
        peer_platform: Platform,
        peer_identity_pubkey: [u8; 32],
        sas_code: String,
    ) -> Self {
        Self {
            session_id_hex,
            peer_device_id,
            peer_name,
            peer_platform,
            peer_identity_pubkey,
            pairing_code: generate_pairing_code(),
            sas_code,
            created_at: Instant::now(),
            expires_in: Duration::from_secs(PAIRING_CODE_TTL_SECS),
            failed_attempts: 0,
            locally_approved: false,
        }
    }

    pub fn is_expired(&self) -> bool {
        self.created_at.elapsed() > self.expires_in
    }

    pub fn remaining_secs(&self) -> u64 {
        self.expires_in
            .saturating_sub(self.created_at.elapsed())
            .as_secs()
    }

    pub fn record_failure(&mut self) -> bool {
        self.failed_attempts = self.failed_attempts.saturating_add(1);
        self.failed_attempts >= MAX_PAIRING_ATTEMPTS
    }
}

/// Thread-safe persistent store of trusted peers + rate-limiting state for auth/pairing.
pub struct TrustedDeviceStore {
    path: Option<PathBuf>,
    devices: RwLock<HashMap<String, TrustedDevice>>,
    /// Tracks recent authentication/pairing attempt timestamps per peer address/id.
    rate_limit: RwLock<HashMap<String, Vec<Instant>>>,
}

impl TrustedDeviceStore {
    pub fn load(storage_dir: &Path) -> Result<Self> {
        fs::create_dir_all(storage_dir)
            .map_err(|e| NetworkError::Storage(format!("create trust dir failed: {e}")))?;
        let path = storage_dir.join("trusted_devices.json");
        let devices = if path.exists() {
            let raw = fs::read_to_string(&path)
                .map_err(|e| NetworkError::Storage(format!("read trusted_devices.json: {e}")))?;
            let list: Vec<TrustedDevice> = serde_json::from_str(&raw)?;
            list.into_iter()
                .map(|d| (d.device_id.clone(), d))
                .collect()
        } else {
            HashMap::new()
        };
        Ok(Self {
            path: Some(path),
            devices: RwLock::new(devices),
            rate_limit: RwLock::new(HashMap::new()),
        })
    }

    /// In-memory trust store for unit/integration tests.
    pub fn in_memory() -> Self {
        Self {
            path: None,
            devices: RwLock::new(HashMap::new()),
            rate_limit: RwLock::new(HashMap::new()),
        }
    }

    /// Enforces max `max_attempts` per `window` for a given peer key (IP or device_id).
    pub fn check_rate_limit(&self, peer_key: &str, max_attempts: usize, window: Duration) -> Result<()> {
        let now = Instant::now();
        let mut map = self.rate_limit.write();
        let entries = map.entry(peer_key.to_string()).or_default();
        entries.retain(|ts| now.duration_since(*ts) < window);
        if entries.len() >= max_attempts {
            return Err(NetworkError::RateLimited {
                peer: peer_key.to_string(),
            });
        }
        entries.push(now);
        Ok(())
    }

    /// Evaluates whether a peer is trusted, unknown, revoked, or changed identity key.
    pub fn evaluate_peer(&self, device_id: &str, identity_pubkey: &[u8; 32]) -> TrustLookup {
        let map = self.devices.read();
        let Some(existing) = map.get(device_id) else {
            return TrustLookup::Unknown;
        };
        if existing.revoked {
            return TrustLookup::Revoked;
        }
        match existing.identity_pubkey_bytes() {
            Ok(stored) if stored == *identity_pubkey => TrustLookup::Trusted {
                auto_connect: existing.auto_connect,
            },
            _ => TrustLookup::IdentityChanged {
                previous_fingerprint: existing.fingerprint.clone(),
            },
        }
    }

    /// Adds or re-trusts a paired device after explicit verification.
    pub fn trust_device(
        &self,
        device_id: String,
        device_name: String,
        platform: Platform,
        identity_pubkey: &[u8; 32],
        auto_connect: bool,
    ) -> Result<TrustedDevice> {
        let now = unix_now();
        let fingerprint = public_key_fingerprint(identity_pubkey);
        let record = TrustedDevice {
            device_id: device_id.clone(),
            device_name,
            custom_alias: None,
            platform,
            identity_pubkey_b64: B64.encode(identity_pubkey),
            fingerprint,
            trusted_at_unix: now,
            last_connected_unix: Some(now),
            auto_connect,
            revoked: false,
        };
        {
            let mut map = self.devices.write();
            map.insert(device_id, record.clone());
        }
        self.persist()?;
        Ok(record)
    }

    pub fn mark_connected(&self, device_id: &str) -> Result<()> {
        {
            let mut map = self.devices.write();
            if let Some(dev) = map.get_mut(device_id) {
                dev.last_connected_unix = Some(unix_now());
            }
        }
        self.persist()
    }

    pub fn list(&self) -> Vec<TrustedDevice> {
        let map = self.devices.read();
        let mut out: Vec<_> = map.values().cloned().collect();
        out.sort_by(|a, b| a.display_name().cmp(b.display_name()));
        out
    }

    pub fn rename(&self, device_id: &str, alias: Option<String>) -> Result<bool> {
        let updated = {
            let mut map = self.devices.write();
            if let Some(dev) = map.get_mut(device_id) {
                dev.custom_alias = alias.and_then(|s| {
                    let t = s.trim().to_string();
                    if t.is_empty() { None } else { Some(t) }
                });
                true
            } else {
                false
            }
        };
        if updated {
            self.persist()?;
        }
        Ok(updated)
    }

    pub fn set_auto_connect(&self, device_id: &str, enabled: bool) -> Result<bool> {
        let updated = {
            let mut map = self.devices.write();
            if let Some(dev) = map.get_mut(device_id) {
                dev.auto_connect = enabled;
                true
            } else {
                false
            }
        };
        if updated {
            self.persist()?;
        }
        Ok(updated)
    }

    /// Marks a device as revoked without deleting history so reconnect attempts are explicitly rejected.
    pub fn revoke(&self, device_id: &str) -> Result<bool> {
        let updated = {
            let mut map = self.devices.write();
            if let Some(dev) = map.get_mut(device_id) {
                dev.revoked = true;
                dev.auto_connect = false;
                true
            } else {
                false
            }
        };
        if updated {
            self.persist()?;
        }
        Ok(updated)
    }

    /// Permanently removes a device from the trusted list (requires fresh pairing next time).
    pub fn remove(&self, device_id: &str) -> Result<bool> {
        let removed = {
            let mut map = self.devices.write();
            map.remove(device_id).is_some()
        };
        if removed {
            self.persist()?;
        }
        Ok(removed)
    }

    fn persist(&self) -> Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let list = self.list();
        let json = serde_json::to_string_pretty(&list)?;
        fs::write(path, json).map_err(|e| NetworkError::Storage(e.to_string()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
        }
        Ok(())
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trust_revoke_identity_change_and_rate_limit() {
        let store = TrustedDeviceStore::in_memory();
        let pk1 = [0x11u8; 32];
        let pk2 = [0x22u8; 32];

        assert_eq!(store.evaluate_peer("phone-1", &pk1), TrustLookup::Unknown);

        store
            .trust_device("phone-1".into(), "Pixel".into(), Platform::Android, &pk1, true)
            .unwrap();
        assert_eq!(
            store.evaluate_peer("phone-1", &pk1),
            TrustLookup::Trusted { auto_connect: true }
        );

        // Changed identity key must be flagged, never auto-trusted
        assert!(matches!(
            store.evaluate_peer("phone-1", &pk2),
            TrustLookup::IdentityChanged { .. }
        ));

        // Revocation blocks access
        store.revoke("phone-1").unwrap();
        assert_eq!(store.evaluate_peer("phone-1", &pk1), TrustLookup::Revoked);

        // Removal resets to Unknown
        store.remove("phone-1").unwrap();
        assert_eq!(store.evaluate_peer("phone-1", &pk1), TrustLookup::Unknown);

        // Rate limiting
        for _ in 0..3 {
            assert!(store
                .check_rate_limit("192.168.1.99", 3, Duration::from_secs(60))
                .is_ok());
        }
        assert!(matches!(
            store.check_rate_limit("192.168.1.99", 3, Duration::from_secs(60)),
            Err(NetworkError::RateLimited { .. })
        ));
    }
}
