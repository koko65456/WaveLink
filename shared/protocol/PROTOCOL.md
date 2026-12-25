# WaveLink Wire Protocol Specification (v1)

**Protocol Identifier:** `WLKP/1`  
**Status:** Normative (shared between Rust Desktop and Kotlin Android implementations)  
**Byte Order:** Network byte order (big-endian) for all fixed binary header fields; UTF-8 JSON for control payloads; raw Opus packets for audio payloads.

---

## 1. Transport & Port Allocation

| Channel | Transport | Default Port | Purpose |
| --- | --- | --- | --- |
| Primary Discovery | mDNS / DNS-SD (UDP) | `5353` | `_wavelink._tcp.local.` advertisement & browsing |
| Fallback Discovery | UDP Broadcast / Multicast (`239.255.48.20`) | `48201` | Controlled discovery when mDNS is unavailable |
| Control & Handshake | TCP | `48200` (or ephemeral if busy, advertised via discovery) | Capability exchange, pairing, authentication, session & stream negotiation, ping/pong, control updates |
| Audio Media | UDP | Ephemeral per session (negotiated in `SESSION_START` / `SESSION_START_ACK`) | Low-latency encrypted Opus audio packets |

---

## 2. Automatic Discovery

### 2.1 DNS-SD / mDNS Record Format

- **Service Type:** `_wavelink._tcp.local.`
- **Instance Name:** `<sanitized-name>-<device-id-prefix-8>`
- **Port:** Active TCP control port (`u16`)
- **TXT Records** (strictly non-private public metadata):
  - `id`: Stable UUIDv4 device ID (`36` ASCII chars)
  - `name`: Human-readable UTF-8 device name (max `64` bytes)
  - `platform`: `linux` | `android` | `windows` | `macos`
  - `ver`: SemVer application version (e.g. `0.1.0`)
  - `proto`: Protocol version integer (`1`)
  - `caps`: Comma-separated capability tokens:
    - `sys_cap` — System/desktop audio capture
    - `mic_cap` — Microphone audio capture
    - `app_cap` — Android `AudioPlaybackCapture` (`MediaProjection`)
    - `play` — Audio output playback
    - `virt_mic` — Virtual microphone input sink/source creation
    - `duplex` — Simultaneous bidirectional streaming
  - `fp`: First 16 lowercase hex chars of `SHA-256(ed25519_public_key)` (public fingerprint only)
  - `status`: `avail` | `busy`

### 2.2 Fallback UDP Discovery Packet Format

Fixed 16-byte binary header followed by UTF-8 JSON payload:

```text
 0                   1                   2                   3
 0 1 2 3 4 5 6 7 8 9 0 1 2 3 4 5 6 7 8 9 0 1 2 3 4 5 6 7 8 9 0 1
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
|                    Magic = "WLNK" (0x574C4E4B)                |
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
| Proto Ver (1) |  Msg Type     |          Flags (0)            |
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
|                        Sequence (u32)                         |
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
|                    Payload Length (u32, <= 2048)              |
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
|                    UTF-8 JSON Payload ...                     |
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
```

- `Msg Type`:
  - `0x01`: `DISCOVER`
  - `0x02`: `DISCOVER_RESPONSE`
- Strict validation rules:
  1. Datagram length MUST equal `16 + payload_length`.
  2. `payload_length` MUST be `<= 2048`.
  3. Magic MUST equal `b"WLNK"`, `proto_ver == 1`.
  4. `DISCOVER_RESPONSE.nonce` MUST match an active probe nonce sent by the local node within the last 10 seconds.
  5. Rate limiting: probes sent at most once every 2 seconds (backing off to 15 seconds); responder replies at most 10 times/second per peer IP.

---

## 3. TCP Control Framing

Every TCP control message uses a fixed **36-byte header** followed by `payload_len` bytes:

```text
Bytes   Field            Type      Description
------  ---------------  --------  ------------------------------------------------
0..4    magic            [u8; 4]   ASCII "WLNK" (0x57, 0x4C, 0x4E, 0x4B)
4       version          u8        Protocol version = 1
5       msg_type         u8        Message type discriminator (table below)
6..8    flags            u16       Bit 0 (0x0001) = ENCRYPTED (ChaCha20-Poly1305)
8..24   session_id       [u8; 16]  128-bit session UUID (zeros during HELLO)
24..32  sequence         u64       Strictly monotonic per direction (starts at 1)
32..36  payload_len      u32       Exact byte length of payload (MAX 65536 bytes)
36..    payload          [u8; N]   UTF-8 JSON (plaintext before key derivation, AEAD ciphertext + 16-byte tag when ENCRYPTED)
```

### 3.1 Message Types

| Code | Name | Encrypted? | Direction |
| --- | --- | --- | --- |
| `0x01` | `DISCOVER` | No (UDP) | Broadcast/Multicast |
| `0x02` | `DISCOVER_RESPONSE` | No (UDP) | Unicast reply |
| `0x10` | `HELLO` | No | Client → Server |
| `0x11` | `HELLO_ACK` | No | Server → Client |
| `0x12` | `PAIR_REQUEST` | Yes | Server → Client |
| `0x13` | `PAIR_RESPONSE` | Yes | Client → Server |
| `0x14` | `AUTHENTICATE` | Yes | Both |
| `0x15` | `AUTHENTICATE_RESULT` | Yes | Server → Client |
| `0x20` | `SESSION_START` | Yes | Client → Server |
| `0x21` | `SESSION_START_ACK` | Yes | Server → Client |
| `0x22` | `SESSION_STOP` | Yes | Both |
| `0x23` | `AUDIO_CONFIG` | Yes | Both |
| `0x24` | `AUDIO_CONFIG_ACK` | Yes | Both |
| `0x25` | `CONTROL_UPDATE` | Yes | Both |
| `0x30` | `HEARTBEAT` | Yes | Both |
| `0x31` | `PING` | Yes | Both |
| `0x32` | `PONG` | Yes | Both |
| `0x3F` | `DISCONNECT` | Yes | Both |
| `0xFF` | `ERROR` | Optional | Both |

### 3.2 Control Encryption (AEAD)

When `flags & 0x0001 != 0`:
- **Algorithm:** ChaCha20-Poly1305 (RFC 8439)
- **Key:** `c2s_control_key` (Client → Server) or `s2c_control_key` (Server → Client)
- **Nonce (12 bytes):** `[0x00, 0x00, 0x00, 0x00] || sequence.to_be_bytes()`
- **AAD (36 bytes):** The exact 36-byte frame header (`bytes[0..36]`)
- **Anti-Replay:** Receiver maintains `expected_min_seq`; any frame with `sequence <= last_accepted_seq` MUST be rejected and the connection closed.

---

## 4. Cryptographic Handshake, Key Derivation & Pairing

Standard, audited algorithms only:
- **Key Exchange:** Ephemeral X25519 (RFC 7748)
- **Device Identity:** Persistent Ed25519 keypair (RFC 8032)
- **KDF:** HKDF-SHA256 (RFC 5869)
- **AEAD:** ChaCha20-Poly1305 (RFC 8439)
- **Pairing Verification:** HMAC-SHA256 (RFC 2104)

### 4.1 Transcript Hash & Key Schedule

After `HELLO` and `HELLO_ACK`:

```text
shared_secret = X25519(local_ephemeral_priv, peer_ephemeral_pub)
// MUST reject all-zero shared_secret (low-order public key check)

transcript_hash = SHA-256(
    b"WaveLink-v1-Transcript"
    || client_device_id.as_bytes()
    || server_device_id.as_bytes()
    || client_identity_pub (32 bytes)
    || server_identity_pub (32 bytes)
    || client_ephemeral_pub (32 bytes)
    || server_ephemeral_pub (32 bytes)
    || client_nonce (32 bytes)
    || server_nonce (32 bytes)
    || session_id (16 bytes)
)

PRK = HKDF-Extract(salt = transcript_hash, IKM = shared_secret)

c2s_control_key = HKDF-Expand(PRK, info = b"wavelink-v1-c2s-ctrl", len = 32)
s2c_control_key = HKDF-Expand(PRK, info = b"wavelink-v1-s2c-ctrl", len = 32)
c2s_audio_key   = HKDF-Expand(PRK, info = b"wavelink-v1-c2s-audio", len = 32)
s2c_audio_key   = HKDF-Expand(PRK, info = b"wavelink-v1-s2c-audio", len = 32)
pairing_mac_key = HKDF-Expand(PRK, info = b"wavelink-v1-pairing-mac", len = 32)
sas_raw         = HKDF-Expand(PRK, info = b"wavelink-v1-sas", len = 4)
sas_code        = format!("{:06}", u32::from_be_bytes(sas_raw) % 1_000_000)
```

### 4.2 Mutual Identity Authentication

Immediately after key derivation (now encrypted):
1. Client sends `AUTHENTICATE` containing `Ed25519Sign(client_identity_priv, b"WaveLink-v1-ClientAuth" || transcript_hash)`.
2. Server verifies client signature against `client_identity_pub`.
3. Server sends `AUTHENTICATE` containing `Ed25519Sign(server_identity_priv, b"WaveLink-v1-ServerAuth" || transcript_hash)`.
4. Client verifies server signature against `server_identity_pub`.

### 4.3 Trust & First-Time Pairing

- If `peer_device_id` exists in Trusted Devices **with the exact same `identity_pub`** and `revoked == false` on both sides:
  - Server sends `AUTHENTICATE_RESULT { authenticated: true, status: "trusted" }`.
- If `peer_device_id` exists with a **DIFFERENT `identity_pub`**:
  - Reject automatic authentication with `ERROR { code: "IDENTITY_CHANGED" }` and require explicit user confirmation before re-pairing.
- If unknown (first connection):
  - Server generates a cryptographically random 6-digit `pairing_code` (TTL: 60 seconds, max 3 attempts), displays the code and peer details locally for user approval, and sends `PAIR_REQUEST { expires_in_secs: 60, sas_code, peer_name }`.
  - Client prompts the user to verify the device and enter/confirm the 6-digit code shown on the host, then sends `PAIR_RESPONSE { accepted: true, code_mac: Base64(HMAC-SHA256(pairing_mac_key, pairing_code || transcript_hash)) }`.
  - Server verifies `code_mac` in constant time AND confirms local approval.
  - On success, both sides store the peer's `{ device_id, device_name, platform, identity_pub }` in Trusted Devices storage and server sends `AUTHENTICATE_RESULT { authenticated: true, status: "paired" }`.

---

## 5. Encrypted UDP Audio Packet Format (`AUDIO_PACKET`)

Fixed **28-byte header** (authenticated as AAD) followed by encrypted Opus frame + 16-byte Poly1305 tag:

```text
Bytes   Field            Type      Description
------  ---------------  --------  ------------------------------------------------
0..4    magic            [u8; 4]   ASCII "WLAU" (0x57, 0x4C, 0x41, 0x55)
4       version          u8        Protocol version = 1
5       stream_flags     u8        Bits 0..1: stream_id (0=Desk->And, 1=AndMic->Desk,
                                   2=DeskMic->And, 3=AndApp->Desk)
                                   Bit 2 (0x04): DISCONTINUITY
                                   Bit 3 (0x08): DTX_SILENCE
6..8    payload_len      u16       Plaintext/ciphertext Opus payload length (<= 1400)
8..16   session_token    u64       First 8 bytes of session_id as big-endian u64
16..20  sequence         u32       Monotonic packet sequence per stream_id
20..28  timestamp_us     u64       Sender monotonic microseconds since stream start
28..    ciphertext_tag   [u8; N+16] ChaCha20-Poly1305(Opus payload) || 16-byte tag
```

- **Key:** `s2c_audio_key` (streams 0, 2) or `c2s_audio_key` (streams 1, 3)
- **Nonce (12 bytes):** `[stream_id, 0x00, 0x00, 0x00] || extended_seq_u64.to_be_bytes()`
  - `extended_seq_u64` tracks 32-bit sequence rollover epochs.
- **AAD (28 bytes):** Exact bytes `0..28` of the UDP packet.
- **Anti-Replay Window:** Receiver maintains a 64-packet sliding bitmap per `stream_id`. Duplicate or too-old packets (`seq + 64 <= max_seq`) are dropped before audio decoding.

---

## 6. Supported Audio Configurations

- **Sample Rates:** `16000`, `24000`, `44100`, `48000` Hz (note: RFC 6716 Opus encodes at `16000`, `24000`, or `48000` Hz; `44100` Hz streams are transparently resampled `44100 ↔ 48000` Hz at codec boundaries while reporting nominal `44100` Hz format).
- **Channels:** `1` (Mono), `2` (Stereo).
- **Frame Duration:** `10` ms (Low Latency) or `20` ms (Balanced / High Quality).
- **Bitrates:** `32000`, `64000`, `96000`, `128000`, `192000`, `256000` bps, plus `auto_bitrate: bool`.
- **Latency Presets:**
  - `low_latency`: 10 ms frames, target jitter buffer 20 ms (min 10 ms, max 60 ms)
  - `balanced` (default): 20 ms frames, target jitter buffer 40 ms (min 20 ms, max 120 ms)
  - `high_quality`: 20 ms frames, target jitter buffer 80 ms (min 40 ms, max 240 ms)
  - `custom`: User-specified target buffer `10..300` ms.
