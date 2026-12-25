# WaveLink — Installation & Build Guide

## 1. Linux Desktop (Fedora 42–45 with PipeWire)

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

On Fedora Workstation, the default `FedoraWorkstation` firewalld zone already permits `1025-65535/tcp` and `1025-65535/udp`, which covers mDNS (`5353/udp`), WaveLink control (`48200/tcp`), UDP fallback discovery (`48201/udp`), and ephemeral UDP audio streams. If you use a stricter zone (e.g., `public`), open:

```bash
sudo firewall-cmd --add-service=mdns --permanent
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

## 2. Android Application (Android 10 / API 29+)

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

## 3. Hardware Testing Checklist

1. Connect the Fedora computer (Wi-Fi or Ethernet) and Android 10+ phone (Wi-Fi) to the same local network router.
2. Launch **WaveLink Desktop** on Fedora (`target/release/wavelink-desktop`).
3. Install the debug APK onto your phone (`adb install android/app/build/outputs/apk/debug/app-debug.apk`) and open **WaveLink**.
4. Confirm the Fedora desktop appears automatically under **Nearby Devices** without entering an IP address.
5. Tap **Connect**, enter the 6-digit code displayed on Fedora, and approve pairing on Fedora.
6. Play audio on Fedora (e.g., music/video) and verify continuous playback on Android; test volume, mute, disconnect, and automatic reconnect.

---

## 4. Future Windows Support Plan

WaveLink's audio engine isolates platform audio APIs behind `AudioDeviceManager` and `AudioPlaybackSink`. Future Windows 10/11 support will add a `windows` WASAPI capture/loopback/playback backend (and virtual audio driver integration for virtual mic input) while reusing `wavelink-protocol`, `wavelink-network`, `AdaptiveJitterBuffer`, `libopus`, and the Tauri 2 + React UI unchanged. Windows is **not** claimed as supported until that backend is implemented and tested on Windows hardware.
