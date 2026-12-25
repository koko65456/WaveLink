<div align="center">

<img src="./docs/favicon.svg" alt="WaveLink Logo" width="84" height="84" />

# WaveLink

### **Your Sound. Everywhere.**

Stream computer audio directly to **any Android or iPhone by scanning a QR code — zero phone app required**, over your local Wi-Fi/LAN with zero cloud servers and zero manual IP entry. Available for **Windows**, **macOS**, and **All Linux Distributions** (plus an optional native Android Pro APK for phone-mic & background streaming).

[![Download Website](https://img.shields.io/badge/🌐_Official_Download_Page-7C3AED?style=for-the-badge)](https://koko65456.github.io/WaveLink/)
[![Latest Release](https://img.shields.io/github/v/release/koko65456/WaveLink?style=for-the-badge&color=8B5CF6)](https://github.com/koko65456/WaveLink/releases/latest)
[![Multi-OS CI](https://img.shields.io/github/actions/workflow/status/koko65456/WaveLink/release.yml?style=for-the-badge&label=Multi-OS%20Builds)](https://github.com/koko65456/WaveLink/actions/workflows/release.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-10B981?style=for-the-badge)](LICENSE)

</div>

---

## 📱 Primary Feature: Instant Phone Audio via QR Code (No Phone App Needed)

1. **Install WaveLink Desktop** on your Windows, macOS, or Linux computer.
2. **Scan the QR Code** shown on the Dashboard with **any Android or iPhone camera** on the same Wi-Fi.
3. **Tap Play** in your mobile browser (Chrome or Safari) — live computer audio streams immediately with real-time volume, latency presets, and connection diagnostics.

- **Works on both Android and iPhone (iOS)** with zero app store download.
- **Secured on LAN:** Random 128-bit session token embedded in the QR code, 6-digit backup access code, per-IP rate limiting, one-click QR rotation, and per-phone disconnect controls on Desktop.
- **100% Offline Local Network:** Offline SVG QR generation and embedded local HTTP/WebSocket audio server — your audio never leaves your router.

---

## 📥 Download for Every Platform

👉 **[Visit the Official Download Page](https://koko65456.github.io/WaveLink/)** *(English primary, Arabic RTL toggle included)*

| Platform | Available Packages | Native Audio Backend |
| :--- | :--- | :--- |
| **Any Phone (Android & iPhone)** | **Zero App Needed — Scan Desktop QR Code** | Instant LAN Web Audio Player (Chrome / Safari) |
| **Windows 10 & 11 (x64)** | `.exe` (NSIS Setup) • `.msi` (Windows Installer) | Native **WASAPI Loopback** (system audio, zero extra drivers) + WASAPI Mic/Output |
| **macOS 12+ (Apple Silicon & Intel)** | `aarch64.dmg` (M1–M4) • `x64.dmg` (Intel) | Native **CoreAudio** + Statically Linked `libopus` (no Homebrew required) |
| **All Linux Distributions (x86_64)** | `.AppImage` (Universal) • `.deb` (Ubuntu/Debian/Mint) • `.rpm` (Fedora/openSUSE) • `.tar.gz` | Native **PipeWire** (sink monitor + automatic **WaveLink Virtual Microphone**) + ALSA/PulseAudio fallback |
| **Optional Android Pro App (API 29+)** | `.apk` (optional — adds Phone Mic → PC & locked-screen background service) | `AudioTrack` Low Latency + `AudioRecord` + `MediaProjection` + Concentus Opus |

### Quick 1-Line Linux Install (No `sudo` Required)
```bash
curl -fsSL https://github.com/koko65456/WaveLink/releases/latest/download/WaveLink-v0.2.1-linux-x86_64.tar.gz | tar -xz && ./wavelink-linux-x86_64/install.sh
```

---

## ✨ Core Capabilities

- **Instant QR Direct Mode (Primary — Zero Phone App):** Embedded local HTTP + WebSocket PCM audio receiver with offline SVG QR code, live system-audio or desktop-mic switching, 128-bit token security, 6-digit backup code, and real-time browser playout buffer control (`Low ~45ms`, `Balanced ~80ms`, `Stable ~150ms`).
- **Optional Pro Android App (`WLKP/1`):** Adds zero-config mDNS/UDP discovery (`AutoDiscoveryService`), locked-screen Foreground Service streaming, **Phone Mic → Desktop Virtual Microphone**, **Android Playback → Desktop**, and **Two-Way Full Duplex** with ephemeral **X25519 + Ed25519 + HKDF-SHA256 + ChaCha20-Poly1305 AEAD** encryption and Opus (`32–256 kbps`, FEC/PLC).
- **Real-Time Diagnostics:** Live measured RTT latency, buffer depth, bitrate, audio level meters, and underrun counters — never simulated or hardcoded.
- **Modern Bilingual UI:** Dark & Light themes with **English (primary LTR)** and **Arabic (RTL)** support across Desktop, Mobile Web Player, and Android.

---

## 📂 Repository Structure

```text
WaveLink/
├── desktop/             # Tauri 2 + React + TypeScript desktop app + embedded QR Web Bridge & mobile player
├── audio-engine/        # Cross-platform Rust audio engine (PipeWire, WASAPI Loopback, CoreAudio, libopus, PCM broadcast)
├── network-engine/      # AutoDiscoveryService (mDNS + UDP fallback), encrypted TCP sessions & UDP transport
├── shared/protocol/     # Normative WLKP/1 wire protocol spec, JSON schemas & Rust framing crate
├── android/             # Optional multi-module Kotlin + Jetpack Compose Pro Android app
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
