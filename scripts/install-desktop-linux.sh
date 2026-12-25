#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN_SRC="$ROOT_DIR/target/release/wavelink-desktop"
ICON_DIR_SRC="$ROOT_DIR/desktop/src-tauri/icons"

if [[ ! -x "$BIN_SRC" ]]; then
  echo "Release binary not found at $BIN_SRC. Build it first with:"
  echo "  cd \"$ROOT_DIR/desktop\" && npm run build && cd \"$ROOT_DIR\" && cargo build --release -p wavelink-desktop --features custom-protocol"
  exit 1
fi

INSTALL_BIN_DIR="$HOME/.local/bin"
INSTALL_APP_DIR="$HOME/.local/share/applications"
INSTALL_ICON_BASE="$HOME/.local/share/icons/hicolor"

mkdir -p "$INSTALL_BIN_DIR" \
  "$INSTALL_APP_DIR" \
  "$INSTALL_ICON_BASE/32x32/apps" \
  "$INSTALL_ICON_BASE/128x128/apps" \
  "$INSTALL_ICON_BASE/256x256/apps"

install -m 755 "$BIN_SRC" "$INSTALL_BIN_DIR/wavelink"
install -m 644 "$ICON_DIR_SRC/32x32.png" "$INSTALL_ICON_BASE/32x32/apps/wavelink.png"
install -m 644 "$ICON_DIR_SRC/128x128.png" "$INSTALL_ICON_BASE/128x128/apps/wavelink.png"
install -m 644 "$ICON_DIR_SRC/icon.png" "$INSTALL_ICON_BASE/256x256/apps/wavelink.png"

cat > "$INSTALL_APP_DIR/wavelink.desktop" <<EOF
[Desktop Entry]
Type=Application
Version=1.0
Name=WaveLink
GenericName=Wireless Audio Streaming
Comment=Your Sound. Everywhere.
Exec=$INSTALL_BIN_DIR/wavelink
Icon=wavelink
Terminal=false
Categories=AudioVideo;Audio;Network;
Keywords=audio;wireless;streaming;microphone;speaker;pipewire;android;
StartupNotify=true
StartupWMClass=wavelink-desktop
EOF

chmod 644 "$INSTALL_APP_DIR/wavelink.desktop"

if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "$INSTALL_APP_DIR" || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -f -t "$INSTALL_ICON_BASE" || true
fi

echo "WaveLink Desktop installed successfully:"
echo "  Binary:   $INSTALL_BIN_DIR/wavelink"
echo "  Launcher: $INSTALL_APP_DIR/wavelink.desktop"
echo "  Icons:    $INSTALL_ICON_BASE/*/apps/wavelink.png"
