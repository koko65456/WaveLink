# WaveLink — Troubleshooting Guide

## No Compatible Devices Found

1. **Same Network / Subnet:** Verify both devices are on the same router/LAN. Note that an Ethernet-connected desktop and a Wi-Fi-connected phone on the same router work seamlessly, whereas a guest Wi-Fi SSID is typically isolated.
2. **Router AP / Client Isolation:** Many public or guest Wi-Fi networks enable *AP Isolation* (blocking device-to-device packets). Connect to a private home/office LAN where peer-to-peer LAN traffic is allowed.
3. **VPN Interference:** Active VPN clients (WireGuard, OpenVPN, Tailscale, commercial VPNs) often capture subnet/multicast routes. Enable **"Allow LAN / Local Network Access"** in your VPN settings.
4. **Multicast Blocked:** If your router drops mDNS multicast (`224.0.0.251:5353`), keep **Controlled UDP Fallback Discovery** enabled in both Desktop and Android settings.
5. **Firewall Blocking:** On Fedora, check `firewall-cmd --list-all` and verify `mdns`, `48200/tcp`, and `48201/udp` are permitted in your active zone.

## Audio Issues

- **PipeWire Connection or Permission Failure:** Ensure PipeWire is active for your user (`systemctl --user status pipewire wireplumber`). Do not run WaveLink Desktop as `root`, because PipeWire sockets live under `/run/user/$UID/pipewire-0`.
- **Android Microphone Permission Denied:** Open WaveLink → *Settings* → *Permissions* and grant **Microphone** before enabling Mode B or Two-Way streaming.
- **Mode C (Android Audio → Desktop) Silent for Some Apps:** Android enforces `ALLOW_CAPTURE_BY_NONE` and DRM protections. Apps such as Netflix, Spotify DRM streams, or banking apps intentionally block `AudioPlaybackCapture`; this is an Android OS security policy.
- **High Jitter or Audio Dropouts on Wi-Fi:**
  - Switch latency preset from *Low Latency* to *Balanced* or *High Quality*.
  - Prefer 5 GHz or 6 GHz Wi-Fi (or Ethernet on the computer) to avoid 2.4 GHz congestion.
  - Enable **Automatic Bitrate Adjustment** in Audio Settings.
  - Check *Diagnostics* for live measured RTT, jitter, packet loss %, and buffer underruns.

## Background Playback Stops on Android

Some Android OEM skins aggressively terminate background processes when the screen locks even with an active Foreground Service notification. Open WaveLink → *Settings* → *Permissions* → **Open Battery Settings** and set WaveLink to *Unrestricted* / *No restrictions*.

## Security & Pairing Errors

- **Pairing Failed / Expired:** Pairing codes expire after 60 seconds and lock out after 3 failed attempts. Re-tap the desktop to start a fresh pairing challenge.
- **Identity Changed Warning:** Appears if the desktop reinstalled WaveLink or regenerated its Ed25519 key. If expected, open *Trusted Devices*, remove the old entry, and pair again.
- **Device Revoked:** Access was explicitly revoked on the desktop. Remove the revocation entry in Desktop → *Trusted Devices* and pair again.
