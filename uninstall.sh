#!/bin/sh
# Removes what install.sh put in ~/.local. Photos, XMP sidecars, cull reports
# and the score cache (~/.cache/cpl-culler) are left alone.
set -eu
share="${XDG_DATA_HOME:-$HOME/.local/share}"
rm -f "$HOME/.local/bin/culler" "$share/applications/cpl-culler.desktop" \
  "$share/icons/hicolor/scalable/apps/cpl-culler.svg" \
  "$share/icons/hicolor/256x256/apps/cpl-culler.png" \
  "$share/icons/hicolor/64x64/apps/cpl-culler.png"
rm -rf "$share/cpl-culler"
command -v update-desktop-database >/dev/null && update-desktop-database "$share/applications" >/dev/null 2>&1 || true
echo "Uninstalled. Cache left at ~/.cache/cpl-culler (delete it by hand if you like)."
