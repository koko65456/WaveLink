# WaveLink

**Your Sound. Everywhere.**

WaveLink is a local-network wireless audio streaming system connecting Linux desktops (Fedora + PipeWire) and Android 10+ phones with automatic zero-configuration discovery, Opus audio encoding, and end-to-end authenticated encryption — with no cloud servers, accounts, or manual IP addresses required.

## Core Capabilities

- **Zero-Configuration Automatic Discovery**: mDNS / DNS-SD (`_wavelink._tcp.local.`) with controlled UDP broadcast/multicast fallback.
- **Real Audio Streaming Modes**:
  - **Mode A**: Linux Desktop system audio (PipeWire) → Android speaker/headphones (`AudioTrack`).
  - **Mode B**: Android microphone (`AudioRecord`) → Linux Desktop PipeWire virtual microphone source.
  - **Mode C**: Android playback capture (`MediaProjection` + `AudioPlaybackCapture`, respecting DRM/policy restrictions) → Linux Desktop.
  - **Mode D**: Linux Desktop microphone (PipeWire) → Android output.
  - **Mode E**: Simultaneous two-way full-duplex audio with independent direction controls.
- **Authenticated End-to-End Encryption**: Ephemeral X25519 key exchange, Ed25519 device identity signatures, HKDF-SHA256 directional key derivation, ChaCha20-Poly1305 AEAD for both TCP control and UDP audio packets, 6-digit pairing verification, anti-replay sequence counters, and revocable Trusted Devices.
- **Adaptive Audio Pipeline**: Native PipeWire + `libopus` on Linux, Opus + adaptive jitter buffer + PLC on Android, Low Latency / Balanced / High Quality presets, real-time measured latency/jitter/loss/underrun diagnostics.

## Repository Structure

```text
WaveLink/
├── shared/             # Versioned wire protocol specification, Rust crate, JSON schemas
├── audio-engine/       # Modular Rust audio engine (PipeWire capture/virtual mic, Opus, jitter buffer, CPAL playback)
├── network-engine/     # Discovery (mDNS + UDP fallback), TCP control, UDP audio transport, X25519/Ed25519/ChaCha20-Poly1305 security
├── desktop/            # Tauri 2 + React + TypeScript + Tailwind + Zustand Linux desktop app
├── android/            # Kotlin + Jetpack Compose + Hilt + Room + DataStore Android 10+ app
├── tests/              # Cross-module unit, integration, network, and audio tests
└── docs/               # Architecture, protocol, security, installation, and troubleshooting guides
```

See [DEVELOPMENT_STATUS.md](DEVELOPMENT_STATUS.md) for current build status, Fedora 45 dependencies, and phase progress.
