# WaveLink Wire Protocol Reference (`WLKP/1`)

The normative binary specification lives in [PROTOCOL.md](../shared/protocol/PROTOCOL.md) and the JSON message payload schema lives in [control_messages.schema.json](../shared/schemas/control_messages.schema.json).

## Message Sequence Overview

```mermaid
sequenceDiagram
    participant Phone as Android (Client)
    participant PC as Fedora Linux (Server)

    Note over Phone,PC: 1. Automatic Discovery (_wavelink._tcp.local. + UDP 48201 fallback)
    PC-->>Phone: mDNS TXT (id, name, platform, ver, proto=1, caps, fp, status)

    Note over Phone,PC: 2. TCP Control Handshake (Port 48200)
    Phone->>PC: HELLO (Ed25519 pub, ephemeral X25519 pub, client_nonce)
    PC->>Phone: HELLO_ACK (Ed25519 pub, ephemeral X25519 pub, server_nonce, session_id)
    Note over Phone,PC: Both derive directional keys via X25519 + HKDF-SHA256(transcript_hash)

    Note over Phone,PC: 3. Encrypted Control Channel (ChaCha20-Poly1305, AAD = 36-byte header)
    Phone->>PC: AUTHENTICATE (Ed25519 signature over ClientAuth || transcript_hash)
    PC->>Phone: AUTHENTICATE (Ed25519 signature over ServerAuth || transcript_hash)

    alt Untrusted / First-Time Device
        PC->>Phone: PAIR_REQUEST (expires=60s, sas_code, peer_name)
        Note over PC: Displays random 6-digit code + Approve/Reject
        Note over Phone: Prompts user for 6-digit code
        Phone->>PC: PAIR_RESPONSE (accepted=true, HMAC-SHA256(code || transcript_hash))
    end
    PC->>Phone: AUTHENTICATE_RESULT (authenticated=true)

    Note over Phone,PC: 4. Audio Session Negotiation & Streaming
    Phone->>PC: SESSION_START (mode, client_udp_port, audio_config)
    PC->>Phone: SESSION_START_ACK (accepted=true, server_udp_port, negotiated_config)
    PC-->>Phone: UDP AUDIO_PACKET (WLAU header AAD + ChaCha20-Poly1305 Opus payload)
    Phone->>PC: PING / CONTROL_UPDATE / HEARTBEAT
    PC->>Phone: PONG / HEARTBEAT
```

## Interoperability Guarantee

Both `shared/protocol` (Rust) and `android/core/protocol` + `android/core/security` (Kotlin) execute identical deterministic cross-platform golden vector tests covering:
- 36-byte big-endian `ControlHeader` encoding/decoding
- 28-byte big-endian `AudioPacketHeader` encoding/decoding
- X25519 shared secret + SHA-256 transcript hash + HKDF-SHA256 6-key expansion
- Domain-separated Ed25519 signatures (`WaveLink-v1-ClientAuth`, `WaveLink-v1-ServerAuth`)
- Constant-time HMAC-SHA256 pairing code MAC verification
- ChaCha20-Poly1305 AEAD encryption with header bytes bound as AAD
- 64-packet sliding-window anti-replay protection
