#!/usr/bin/env bash
set -euo pipefail

rm -f "$HOME/.local/bin/wavelink"
rm -f "$HOME/.local/share/applications/wavelink.desktop"
rm -f "$HOME/.config/autostart/wavelink.desktop"
rm -f "$HOME/.local/share/icons/hicolor/32x32/apps/wavelink.png"
rm -f "$HOME/.local/share/icons/hicolor/128x128/apps/wavelink.png"
rm -f "$HOME/.local/share/icons/hicolor/256x256/apps/wavelink.png"

if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "$HOME/.local/share/applications" || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -f -t "$HOME/.local/share/icons/hicolor" || true
fi

echo "WaveLink Desktop uninstalled."
