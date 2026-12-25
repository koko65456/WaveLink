# WaveLink Security Model

WaveLink never treats possession of a local LAN IP address as authorization and never implements custom cryptographic primitives.

## Cryptographic Primitives

| Purpose | Algorithm | Rust Implementation | Android Implementation |
| --- | --- | --- | --- |
| Ephemeral Key Exchange | X25519 (RFC 7748) | `x25519-dalek` | BouncyCastle `X25519PrivateKeyParameters` |
| Long-Term Device Identity | Ed25519 (RFC 8032) | `ed25519-dalek` | BouncyCastle `Ed25519Signer` |
| Key Derivation | HKDF-SHA256 (RFC 5869) | `hkdf` + `sha2` | BouncyCastle `HKDFBytesGenerator(SHA256Digest)` |
| Authenticated Encryption | ChaCha20-Poly1305 (RFC 8439) | `chacha20poly1305` | BouncyCastle `ChaCha20Poly1305` |
| Pairing MAC | HMAC-SHA256 (RFC 2104) | `hmac` + `subtle` | BouncyCastle `HMac(SHA256Digest)` + `MessageDigest.isEqual` |
| Randomness | OS CSPRNG | `OsRng` (`/dev/urandom` / `getrandom`) | `java.security.SecureRandom` |

## Threat Mitigations

1. **Unauthorized Access Prevention:** Unknown devices cannot start audio sessions without completing an explicit 6-digit pairing confirmation approved on both the Linux desktop and Android phone.
2. **MITM & Identity Spoofing Prevention:**
   - Every handshake mixes both devices' long-term Ed25519 public keys, ephemeral X25519 public keys, 32-byte nonces, device IDs, and session ID into `transcript_hash`.
   - Both sides verify Ed25519 signatures over domain-separated `transcript_hash`.
   - Non-contributory (all-zero / low-order) X25519 shared secrets are explicitly rejected.
   - If a previously trusted `device_id` presents a different Ed25519 public key, WaveLink rejects automatic authentication with `IDENTITY_CHANGED` and alerts the user.
3. **Replay Protection:**
   - TCP control frames require strictly monotonically increasing 64-bit sequence numbers bound into both the AEAD nonce and 36-byte header AAD.
   - UDP audio packets use a 64-packet sliding-window anti-replay tracker per stream direction; sequence bits are committed **only after** ChaCha20-Poly1305 tag verification succeeds.
4. **Credential Storage (Zero Plaintext Secrets):**
   - **Android:** The Ed25519 private seed is wrapped with an Android Keystore (`AndroidKeyStore`) AES-256-GCM master key before touching disk.
   - **Linux:** Stored in the OS Secret Service keyring (`keyring`) when available, with an owner-only (`0600`) encrypted local fallback. Session keys implement `ZeroizeOnDrop` / explicit `zeroize()`.
   - Private keys and symmetric session keys are never emitted in logs or `Debug` output.
5. **Rate Limiting & Revocation:**
   - Discovery UDP responders cap traffic at 10 packets/second per source IP and drop responses whose nonce does not match an active local probe.
   - Handshake / pairing attempts are rate-limited per IP and locked out after 3 failed pairing code attempts (`PAIRING_CODE_TTL_SECS = 60`).
   - Revoking a trusted device immediately terminates any active session with that device and rejects future reconnects with `DEVICE_REVOKED`.
6. **Discovery Privacy:** mDNS TXT records and UDP discovery responses publish only public non-sensitive fields (`id`, `name`, `platform`, `ver`, `proto`, `caps`, 16-char public key fingerprint `fp`, and `status`).
