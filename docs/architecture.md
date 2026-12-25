# WaveLink — System Architecture

**Slogan:** *Your Sound. Everywhere.*

WaveLink is a 100% local-network wireless audio streaming system connecting **Windows**, **macOS**, and **Linux** desktops with **any Android or iPhone browser via QR Code (zero phone app required)** — plus an optional native Android 10+ Pro app — without accounts, cloud servers, or manual IP address entry.

---

## High-Level Architecture

```mermaid
flowchart LR
    subgraph Desktop["Desktop (Rust + Tauri 2 + React — Linux / Windows / macOS)"]
        UI["React + TypeScript + Zustand UI<br/>(Primary QR Dashboard)"]
        TC["DesktopController (Tauri 2)"]
        WB["WebBridge (HTTP + WebSocket :48210)<br/>Offline SVG QR + 128-bit Token"]
        PWCap["Native OS Audio Capture<br/>(PipeWire / WASAPI Loopback / CoreAudio)"]
        PWVirt["PipeWire Virtual Mic (Linux)"]
        CPAL["CPAL Audio Playback"]
        OpusD["libopus Encoder/Decoder<br/>+ AdaptiveJitterBuffer"]
        NetD["AutoDiscoveryService (mDNS + UDP)<br/>TCP Control + Encrypted UDP"]
    end

    subgraph LAN["Local Network (Wi-Fi / Ethernet)"]
        WS["LAN HTTP + WebSocket (48210)<br/>WLWB PCM16 Frames + Token Auth"]
        MDNS["_wavelink._tcp.local. (mDNS)<br/>+ UDP Fallback (48201)"]
        TCP["TCP Control Channel (48200)<br/>X25519 + Ed25519 + ChaCha20-Poly1305"]
        UDP["UDP Audio Media (Ephemeral)<br/>ChaCha20-Poly1305 + Anti-Replay"]
    end

    subgraph MobileWeb["Any Phone Browser (Primary — No App)"]
        Browser["Android Chrome / iOS Safari<br/>Web Audio API Playout + Visualizer"]
    end

    subgraph Android["Optional Android Pro App (Kotlin + Compose)"]
        AUI["Jetpack Compose UI (9 Screens)"]
        FGS["WaveLinkStreamingService<br/>(Foreground Service)"]
        Track["AudioTrack (Low Latency)"]
        Rec["AudioRecord (Mic / MediaProjection)"]
        OpusA["Concentus Opus Codec<br/>+ AdaptiveJitterBuffer"]
        NetA["AutoDiscoveryService (NSD + UDP)<br/>TCP Control + Encrypted UDP"]
        Store["Room Trusted Devices + DataStore<br/>+ Android Keystore"]
    end

    UI <--> TC
    TC <--> WB & PWCap & PWVirt & CPAL & OpusD & NetD
    WB <--> WS
    WS <--> Browser
    NetD <--> MDNS & TCP & UDP
    MDNS & TCP & UDP <--> NetA
    NetA <--> OpusA & FGS & AUI & Store
    OpusA <--> Track & Rec
```

---

## Modular Separation

1. **`shared/protocol` (`wavelink-protocol` / Android `core:protocol`)**
   - Normative big-endian binary headers (`WLNK` for discovery & TCP control, `WLAU` for UDP audio) and strongly-typed JSON payloads shared byte-for-byte between Rust and Kotlin.
2. **`network-engine` (`wavelink-network` / Android `core:discovery`, `core:network`, `core:security`)**
   - Zero-configuration `AutoDiscoveryService` combining DNS-SD / mDNS (`_wavelink._tcp.local.`) with a controlled, nonce-validated, rate-limited UDP multicast/broadcast fallback (`239.255.48.20:48201`).
   - Authenticated encrypted TCP control channel (`HELLO` → `HELLO_ACK` → X25519 + HKDF-SHA256 → mutual Ed25519 `AUTHENTICATE` → short-lived 6-digit `PAIR_REQUEST`/`PAIR_RESPONSE` when untrusted → `SESSION_START` → `PING`/`PONG`).
   - Encrypted UDP audio transport with 64-packet per-stream anti-replay windows.
3. **`audio-engine` (`wavelink-audio` / Android `core:audio`)**
   - Modular pipeline: `AudioCapture` → `AudioEncoder` → `AudioTransport` → `AudioDecoder` → `AdaptiveJitterBuffer` → `AudioPlayback`, instrumented by lock-free `AudioMetrics`.
   - Linux uses native `pipewire` (`libpipewire-0.3`) directly—zero fragile shell wrappers (`pactl`/`pw-record`).
   - Abstracted behind `AudioPlaybackSink` and `AudioDeviceManager` so a future **Windows WASAPI** backend slots in cleanly without touching networking, crypto, protocol, or UI.
4. **Streaming Modes (Modes A–E)**
   - **Mode A (Desktop → Android):** PipeWire sink monitor capture → Opus → Encrypted UDP → Android `AdaptiveJitterBuffer` → `AudioTrack`.
   - **Mode B (Android Mic → Desktop):** Android `AudioRecord` (`VOICE_COMMUNICATION`) → Opus → Encrypted UDP → Desktop `PipeWireVirtualMic` (`Audio/Source` node named *WaveLink Virtual Microphone*).
   - **Mode C (Android Audio → Desktop):** Android `MediaProjection` + `AudioPlaybackCaptureConfiguration` (respecting DRM and app capture policies) → Opus → Encrypted UDP → Desktop `CpalAudioOutput`.
   - **Mode D (Desktop Mic → Android):** PipeWire `Audio/Source` capture → Opus → Encrypted UDP → Android `AudioTrack`.
   - **Mode E (Two-Way Full Duplex):** Simultaneous Desktop system audio → Android playback and Android microphone → Desktop *WaveLink Virtual Microphone*, with independent volume/mute controls and feedback isolation (Android mic routes to virtual source, never looped straight into monitored desktop speakers).

---

## Architectural Decision Log

- **Direct `libopus` FFI on Linux, Concentus RFC 6716 Opus on Android:** Eliminates unmaintained Rust wrapper crates, links cleanly against Fedora's system `opus 1.6`, and provides full Opus encode/decode + in-band FEC + native Packet Loss Concealment (PLC) on Android API 29+ (where platform `MediaCodec` lacks guaranteed raw Opus encoding and PLC).
- **44.1 kHz Transparency:** Opus RFC 6716 natively frames at 8/12/16/24/48 kHz. When the user selects 44.1 kHz, WaveLink resamples transparently (`44.1 ↔ 48 kHz`) at codec boundaries with sub-millisecond latency.
- **Tauri 2 + React + Zustand:** Native Rust audio/network core runs directly in-process with zero IPC serialization bottlenecks on the audio hot path; React UI receives lightweight status & telemetry snapshots.
- **No Cloud Dependency:** Identity keys, trusted device records, discovery, pairing, and audio transport operate strictly inside the local network.
