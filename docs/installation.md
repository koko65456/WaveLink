# WaveLink — Installation & Build Guide

## 1. Quick Start — Instant Phone Audio via QR Code (No Phone App Needed)

1. Install **WaveLink Desktop** on Windows, macOS, or Linux from [koko65456.github.io/WaveLink](https://koko65456.github.io/WaveLink/).
2. Launch WaveLink — a live offline **QR Code** appears immediately on the Dashboard.
3. Point **any Android or iPhone camera** (on the same Wi-Fi network) at the QR Code and tap **Play** in Chrome or Safari.

Default local ports used by WaveLink:
- `48210/tcp`: QR Direct Web Receiver (HTTP + WebSocket audio stream for mobile browsers)
- `48200/tcp`: Encrypted `WLKP/1` control channel (optional Android Pro app)
- `48201/udp`: Controlled UDP fallback discovery
- `5353/udp`: mDNS / DNS-SD automatic discovery

---

## 2. Linux Desktop (All Distributions — Fedora, Ubuntu, Debian, Arch, openSUSE)

### Prerequisites

Ensure PipeWire and WirePlumber are running in your user session (default on Fedora Workstation):

```bash
wpctl status
```

Install the Rust toolchain, C/C++ compilers, PipeWire/Opus development headers, and Tauri 2 prerequisites:

```bash
sudo dnf install -y \
  rust cargo \
  gcc gcc-c++ clang clang-devel cmake pkgconf-pkg-config \
  pipewire-devel opus-devel alsa-lib-devel \
  webkit2gtk4.1-devel gtk3-devel librsvg2-devel \
  libayatana-appindicator-gtk3-devel openssl-devel libxdo-devel
```

### Firewall Configuration (Fedora Workstation)

On Fedora Workstation, the default `FedoraWorkstation` firewalld zone already permits `1025-65535/tcp` and `1025-65535/udp`, which covers QR Direct Web Mode (`48210/tcp`), mDNS (`5353/udp`), WaveLink control (`48200/tcp`), UDP fallback discovery (`48201/udp`), and ephemeral UDP audio streams. If you use a stricter zone (e.g., `public`), open:

```bash
sudo firewall-cmd --add-service=mdns --permanent
sudo firewall-cmd --add-port=48210/tcp --permanent
sudo firewall-cmd --add-port=48200/tcp --permanent
sudo firewall-cmd --add-port=48201/udp --permanent
sudo firewall-cmd --reload
```

### Development & Release Build

```bash
# 1. Run all Rust unit & PipeWire/network/crypto tests
cargo test --workspace

# 2. Build the React/TypeScript frontend
cd desktop
npm install
npm run build

# 3. Run in development mode
npm run tauri dev

# 4. Build optimized release binary + Fedora RPM & AppImage bundles
# (For RPM bundling on Fedora, ensure rpm-build and patchelf are installed:
#  sudo dnf install -y rpm-build patchelf)
npm run tauri build
```

Generated installers will be placed under:
- Release binary: `target/release/wavelink-desktop`
- Fedora RPM: `target/release/bundle/rpm/`
- AppImage: `target/release/bundle/appimage/`

### PipeWire Virtual Microphone (Mode B)

When Mode B (*Android Mic → Desktop Virtual Mic*) or Mode E (*Two-Way*) starts, WaveLink natively registers a PipeWire `Audio/Source` node named **WaveLink Virtual Microphone**. Open your calling/recording app (OBS, Discord, Firefox, Chrome, GNOME Sound Settings) and select **WaveLink Virtual Microphone** as the input source—no `pactl` scripts or root configuration are required.

---

## 3. Windows 10 & 11 (x64)

- Download the `.exe` (NSIS Setup) or `.msi` installer from [GitHub Releases](https://github.com/koko65456/WaveLink/releases/latest).
- Uses native **Windows WASAPI Loopback** for desktop system audio capture with zero extra virtual audio drivers required.
- On first launch, allow WaveLink through Windows Defender Firewall for **Private networks** so phones on your Wi-Fi can reach the QR Web Receiver (`48210/tcp`).

---

## 4. macOS 12+ (Apple Silicon & Intel)

- Download `WaveLink_*_aarch64.dmg` (M1–M4) or `WaveLink_*_x64.dmg` (Intel) from [GitHub Releases](https://github.com/koko65456/WaveLink/releases/latest).
- Drag **WaveLink.app** into **Applications**. `libopus` is statically linked (no Homebrew required).
- For capturing macOS system output audio, install a free CoreAudio loopback driver such as **BlackHole 2ch** and select it under **Audio Devices**.

---

## 5. Optional Android Pro App (Android 10 / API 29+)

### Prerequisites

- Android SDK (`compileSdk 35`, `minSdk 29`)
- JDK 21 or Android Studio JetBrains Runtime (`JAVA_HOME`)

### Build Debug APK, Release APK, and AAB

```bash
cd android

# Run all Android JVM unit tests (Protocol, Crypto, Discovery, Opus, Jitter Buffer)
./gradlew testDebugUnitTest

# Build Debug APK
./gradlew :app:assembleDebug

# Build Unsigned Release APK / Play Store AAB
./gradlew :app:assembleRelease
./gradlew :app:bundleRelease
```

To sign a release APK/AAB for Google Play, supply keystore credentials via environment variables or a local ignored `keystore.properties` file—never commit signing keys or passwords to Git.

---

## 6. Hardware Testing Checklist

1. Connect the computer (Wi-Fi or Ethernet) and any Android or iPhone (Wi-Fi) to the same local network router.
2. Launch **WaveLink Desktop**.
3. **Primary QR Mode (No Phone App):** Point your phone camera at the QR Code shown on the Dashboard, open the link in Chrome or Safari, tap **Play**, and verify live computer audio plays with real-time volume and latency mode controls.
4. **Optional Android Pro App:** Install the APK (`adb install android/app/build/outputs/apk/debug/app-debug.apk`), confirm the computer appears automatically under **Nearby Devices**, verify the 6-digit pairing code, and test two-way streaming and virtual microphone input.
