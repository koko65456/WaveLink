//! Persistent local device identity (Ed25519 keypair + stable UUID).
//!
//! Private key material is stored in the OS Secret Service keyring when available,
//! with a fallback to an owner-only (`0600`) encrypted local key file derived from
//! machine-local entropy, and is NEVER written to logs.

use crate::error::{NetworkError, Result};
use crate::security::crypto::public_key_fingerprint;
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use directories::ProjectDirs;
use ed25519_dalek::SigningKey;
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use tracing::{info, warn};
use uuid::Uuid;

const KEYRING_SERVICE: &str = "com.wavelink.desktop";
const KEYRING_USER: &str = "device-ed25519-identity";

#[derive(Debug, Serialize, Deserialize)]
struct IdentityMetadata {
    device_id: String,
    device_name: String,
    /// Optional ChaCha20-Poly1305 encrypted fallback blob when OS Secret Service is unavailable.
    #[serde(default)]
    wrapped_secret_b64: Option<String>,
    #[serde(default)]
    wrap_nonce_b64: Option<String>,
}

/// Persistent local device identity with Ed25519 signing key.
pub struct DeviceIdentity {
    pub device_id: String,
    pub device_name: String,
    signing_key: SigningKey,
    storage_dir: PathBuf,
}

impl fmt::Debug for DeviceIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeviceIdentity")
            .field("device_id", &self.device_id)
            .field("device_name", &self.device_name)
            .field("fingerprint", &self.fingerprint())
            .finish()
    }
}

impl DeviceIdentity {
    /// Loads existing device identity or creates and persists a fresh one.
    pub fn load_or_create(custom_dir: Option<PathBuf>) -> Result<Self> {
        let storage_dir = match custom_dir {
            Some(dir) => dir,
            None => default_storage_dir()?,
        };
        fs::create_dir_all(&storage_dir)
            .map_err(|e| NetworkError::Storage(format!("failed to create config dir: {e}")))?;

        let meta_path = storage_dir.join("identity.json");
        let use_os_keyring = custom_dir_is_default(&storage_dir);

        if meta_path.exists() {
            let raw = fs::read_to_string(&meta_path)
                .map_err(|e| NetworkError::Storage(format!("failed to read identity.json: {e}")))?;
            let meta: IdentityMetadata = serde_json::from_str(&raw)?;

            // 1. Try OS keyring first
            if use_os_keyring {
                if let Some(secret_bytes) = load_from_keyring() {
                    return Ok(Self {
                        device_id: meta.device_id,
                        device_name: meta.device_name,
                        signing_key: SigningKey::from_bytes(&secret_bytes),
                        storage_dir,
                    });
                }
            }

            // 2. Try wrapped secret in local 0600 file
            if let (Some(ct_b64), Some(nonce_b64)) =
                (&meta.wrapped_secret_b64, &meta.wrap_nonce_b64)
            {
                let secret_bytes = unwrap_secret_bytes(&meta.device_id, ct_b64, nonce_b64)?;
                return Ok(Self {
                    device_id: meta.device_id,
                    device_name: meta.device_name,
                    signing_key: SigningKey::from_bytes(&secret_bytes),
                    storage_dir,
                });
            }
        }

        // Generate brand-new identity
        let device_id = Uuid::new_v4().to_string();
        let device_name = default_hostname();
        let signing_key = SigningKey::generate(&mut OsRng);
        let secret_bytes = signing_key.to_bytes();

        let mut stored_in_keyring = false;
        if use_os_keyring {
            stored_in_keyring = save_to_keyring(&secret_bytes);
            if stored_in_keyring {
                info!("Stored WaveLink device identity key in OS Secret Service keyring");
            } else {
                warn!("OS keyring unavailable; using owner-only encrypted key file");
            }
        }

        let (wrapped_secret_b64, wrap_nonce_b64) = if stored_in_keyring {
            (None, None)
        } else {
            let (ct, nonce) = wrap_secret_bytes(&device_id, &secret_bytes)?;
            (Some(ct), Some(nonce))
        };

        let meta = IdentityMetadata {
            device_id: device_id.clone(),
            device_name: device_name.clone(),
            wrapped_secret_b64,
            wrap_nonce_b64,
        };
        write_private_json(&meta_path, &meta)?;

        Ok(Self {
            device_id,
            device_name,
            signing_key,
            storage_dir,
        })
    }

    /// Creates an ephemeral in-memory identity for isolated tests.
    pub fn generate_ephemeral(device_name: impl Into<String>) -> Self {
        Self {
            device_id: Uuid::new_v4().to_string(),
            device_name: device_name.into(),
            signing_key: SigningKey::generate(&mut OsRng),
            storage_dir: PathBuf::from("/tmp/wavelink-ephemeral"),
        }
    }

    pub fn set_device_name(&mut self, new_name: String) -> Result<()> {
        let trimmed = new_name.trim().chars().take(64).collect::<String>();
        if trimmed.is_empty() {
            return Err(NetworkError::Storage("device name cannot be empty".into()));
        }
        self.device_name = trimmed;
        let meta_path = self.storage_dir.join("identity.json");
        if meta_path.exists() {
            let raw = fs::read_to_string(&meta_path)
                .map_err(|e| NetworkError::Storage(e.to_string()))?;
            let mut meta: IdentityMetadata = serde_json::from_str(&raw)?;
            meta.device_name = self.device_name.clone();
            write_private_json(&meta_path, &meta)?;
        }
        Ok(())
    }

    pub fn signing_key(&self) -> &SigningKey {
        &self.signing_key
    }

    pub fn public_key_bytes(&self) -> [u8; 32] {
        self.signing_key.verifying_key().to_bytes()
    }

    pub fn public_key_b64(&self) -> String {
        B64.encode(self.public_key_bytes())
    }

    pub fn fingerprint(&self) -> String {
        public_key_fingerprint(&self.public_key_bytes())
    }

    pub fn storage_dir(&self) -> &Path {
        &self.storage_dir
    }
}

pub fn default_storage_dir() -> Result<PathBuf> {
    let dirs = ProjectDirs::from("com", "WaveLink", "WaveLink")
        .ok_or_else(|| NetworkError::Storage("unable to resolve XDG config directory".into()))?;
    Ok(dirs.config_dir().to_path_buf())
}

fn custom_dir_is_default(dir: &Path) -> bool {
    default_storage_dir().map(|d| d == dir).unwrap_or(false)
}

fn default_hostname() -> String {
    #[cfg(target_os = "windows")]
    {
        if let Ok(name) = std::env::var("COMPUTERNAME") {
            let trimmed = name.trim();
            if !trimmed.is_empty() {
                return format!("{trimmed} (Windows)");
            }
        }
        return "WaveLink Windows PC".to_string();
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(name) = std::env::var("HOSTNAME") {
            let trimmed = name.trim().trim_end_matches(".local");
            if !trimmed.is_empty() {
                return format!("{trimmed} (macOS)");
            }
        }
        return "WaveLink Mac".to_string();
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        if let Ok(name) = fs::read_to_string("/etc/hostname") {
            let trimmed = name.trim();
            if !trimmed.is_empty() {
                return format!("{trimmed} (Linux)");
            }
        }
        "WaveLink Linux Desktop".to_string()
    }
}

fn load_from_keyring() -> Option<[u8; 32]> {
    let entry = keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER).ok()?;
    let b64 = entry.get_password().ok()?;
    let bytes = B64.decode(b64).ok()?;
    bytes.try_into().ok()
}

fn save_to_keyring(secret: &[u8; 32]) -> bool {
    let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER) else {
        return false;
    };
    entry.set_password(&B64.encode(secret)).is_ok()
}

fn derive_machine_wrap_key(device_id: &str) -> [u8; 32] {
    let machine_id = fs::read_to_string("/etc/machine-id").unwrap_or_default();
    let user = std::env::var("USER").unwrap_or_default();
    let mut hasher = Sha256::new();
    hasher.update(b"WaveLink-LocalKeyWrap-v1");
    hasher.update(machine_id.trim().as_bytes());
    hasher.update(user.as_bytes());
    hasher.update(device_id.as_bytes());
    hasher.finalize().into()
}

fn wrap_secret_bytes(device_id: &str, secret: &[u8; 32]) -> Result<(String, String)> {
    let wrap_key = derive_machine_wrap_key(device_id);
    let cipher = ChaCha20Poly1305::new((&wrap_key).into());
    let mut nonce = [0u8; 12];
    OsRng.fill_bytes(&mut nonce);
    let ct = cipher
        .encrypt(Nonce::from_slice(&nonce), secret.as_slice())
        .map_err(|_| NetworkError::Crypto("failed to wrap identity key".into()))?;
    Ok((B64.encode(ct), B64.encode(nonce)))
}

fn unwrap_secret_bytes(device_id: &str, ct_b64: &str, nonce_b64: &str) -> Result<[u8; 32]> {
    let wrap_key = derive_machine_wrap_key(device_id);
    let cipher = ChaCha20Poly1305::new((&wrap_key).into());
    let ct = B64
        .decode(ct_b64)
        .map_err(|e| NetworkError::Storage(format!("corrupt wrapped key base64: {e}")))?;
    let nonce_vec = B64
        .decode(nonce_b64)
        .map_err(|e| NetworkError::Storage(format!("corrupt wrap nonce base64: {e}")))?;
    let nonce: [u8; 12] = nonce_vec
        .try_into()
        .map_err(|_| NetworkError::Storage("invalid wrap nonce length".into()))?;
    let pt = cipher
        .decrypt(Nonce::from_slice(&nonce), ct.as_slice())
        .map_err(|_| NetworkError::Crypto("failed to unwrap identity key".into()))?;
    pt.try_into()
        .map_err(|_| NetworkError::Crypto("unwrapped key has invalid length".into()))
}

fn write_private_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let json = serde_json::to_string_pretty(value)?;
    fs::write(path, json).map_err(|e| NetworkError::Storage(e.to_string()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = fs::Permissions::from_mode(0o600);
        let _ = fs::set_permissions(path, perms);
    }
    Ok(())
}
