<div align="center">

<img src="./docs/favicon.svg" alt="WaveLink Logo" width="84" height="84" />

# WaveLink

### **Your Sound. Everywhere.** • *صوتك. في كل مكان.*

Wireless local-network audio streaming connecting **Windows**, **macOS**, **All Linux Distributions**, and **Android 10+** — with zero manual IP entry, zero cloud servers, native OS audio engines, Opus compression, and end-to-end authenticated encryption.

[![Download Website](https://img.shields.io/badge/🌐_Official_Download_Page-7C3AED?style=for-the-badge)](https://koko65456.github.io/WaveLink/)
[![Latest Release](https://img.shields.io/github/v/release/koko65456/WaveLink?style=for-the-badge&color=8B5CF6)](https://github.com/koko65456/WaveLink/releases/latest)
[![Multi-OS CI](https://img.shields.io/github/actions/workflow/status/koko65456/WaveLink/release.yml?style=for-the-badge&label=Multi-OS%20Builds)](https://github.com/koko65456/WaveLink/actions/workflows/release.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-10B981?style=for-the-badge)](LICENSE)

</div>

---

## 📥 Download for Every Platform

👉 **[Visit the Official Bilingual Download Page (Arabic RTL & English LTR)](https://koko65456.github.io/WaveLink/)**

| Platform | Available Packages | Native Audio Backend |
| :--- | :--- | :--- |
| **Android 10+ (API 29+)** | `.apk` (direct download + QR code on website) | `AudioTrack` Low Latency + `AudioRecord` + `MediaProjection` + Concentus Opus |
| **Windows 10 & 11 (x64)** | `.exe` (NSIS Setup) • `.msi` (Windows Installer) | Native **WASAPI Loopback** (system audio, zero extra drivers) + WASAPI Mic/Output |
| **macOS 12+ (Apple Silicon & Intel)** | `aarch64.dmg` (M1–M4) • `x64.dmg` (Intel) | Native **CoreAudio** + Statically Linked `libopus` (no Homebrew required) |
| **All Linux Distributions (x86_64)** | `.AppImage` (Universal) • `.deb` (Ubuntu/Debian/Mint) • `.rpm` (Fedora/openSUSE) • `.tar.gz` | Native **PipeWire** (sink monitor + automatic **WaveLink Virtual Microphone**) + ALSA/PulseAudio fallback |

### Quick 1-Line Linux Install (No `sudo` Required)
```bash
curl -fsSL https://github.com/koko65456/WaveLink/releases/latest/download/WaveLink-v0.1.0-linux-x86_64.tar.gz | tar -xz && ./wavelink-linux-x86_64/install.sh
```

---

## ✨ Core Capabilities

- **Zero-Configuration Automatic Discovery (`AutoDiscoveryService`):** mDNS / DNS-SD (`_wavelink._tcp.local.`) with controlled, nonce-verified, rate-limited UDP multicast/broadcast fallback (`239.255.48.20:48201`) and automatic Wi-Fi/LAN reconnect recovery.
- **5 Real Audio Streaming Modes:**
  - **Mode A:** Desktop system audio → Android speakers/headphones.
  - **Mode B:** Android microphone → Desktop virtual microphone (*WaveLink Virtual Microphone* created natively on Linux PipeWire).
  - **Mode C:** Android playback audio (`MediaProjection` + `AudioPlaybackCapture`, respecting DRM policies) → Desktop speakers.
  - **Mode D:** Desktop microphone → Android playback.
  - **Mode E:** Simultaneous **Two-Way Full Duplex** audio with independent volume/mute controls and feedback isolation.
- **Authenticated End-to-End Encryption (`WLKP/1`):** Ephemeral **X25519** key exchange, **Ed25519** identity signatures, **HKDF-SHA256** directional keys, **ChaCha20-Poly1305 AEAD** on both TCP control and UDP audio packets (headers bound as AAD), 64-packet sliding-window anti-replay protection, 6-digit pairing verification, and revocable Trusted Devices.
- **Adaptive Low-Latency Audio:** Opus (`32–256 kbps`, `16/24/44.1/48 kHz`, Mono/Stereo, in-band FEC & PLC), adaptive jitter buffer, and live measured diagnostics (RTT latency, jitter, packet loss %, bitrate, buffer depth, underruns).
- **Modern Bilingual UI:** Dark & Light themes with full **Arabic RTL** and **English LTR** support on both Desktop and Android.

---

## 📂 Repository Structure

```text
WaveLink/
├── shared/protocol/     # Normative WLKP/1 wire protocol spec, JSON schemas & Rust framing crate
├── audio-engine/        # Cross-platform Rust audio engine (PipeWire, WASAPI Loopback, CoreAudio, libopus, jitter buffer)
├── network-engine/      # AutoDiscoveryService (mDNS + UDP fallback), encrypted TCP sessions & UDP transport
├── desktop/             # Tauri 2 + React + TypeScript + Tailwind CSS + Zustand desktop app
├── android/             # Multi-module Kotlin + Jetpack Compose + Hilt + Room + DataStore Android app
├── tests/               # Unit, security, E2E duplex loopback, Opus benchmark & live PipeWire tests
├── docs/                # GitHub Pages download website (index.html) + Architecture/Protocol/Security/Install guides
└── .github/workflows/   # Automated Multi-OS Release CI (Windows, macOS arm64/x64, Linux, Android)
```

---

## 📚 Documentation

- [Architecture Overview](docs/architecture.md)
- [Wire Protocol Specification (`WLKP/1`)](shared/protocol/PROTOCOL.md) & [Sequence Diagrams](docs/protocol.md)
- [Security Model & Cryptography](docs/security.md)
- [Installation & Build Guide](docs/installation.md)
- [Troubleshooting Guide](docs/troubleshooting.md)
- [Development Status & Test Results](DEVELOPMENT_STATUS.md)

## License

Released under the [MIT License](LICENSE).
