#!/bin/sh
# Installs into user locations only: ~/.local/bin and ~/.local/share (same
# layout as CPL Darkroom's install.sh). Uses the prebuilt binary beside this
# script if there is one (the release tarball), otherwise builds from source.
# Then fetches the subject model (checksum-verified).
set -eu
cd "$(dirname "$0")"
if [ -x ./culler ] && [ -f ./culler ]; then
    bin=./culler
else
    cargo build --release -j "${JOBS:-4}"
    bin="${CARGO_TARGET_DIR:-target}/release/culler"
fi
share="${XDG_DATA_HOME:-$HOME/.local/share}"
install -Dm755 "$bin" "$HOME/.local/bin/culler"
install -Dm644 assets/culler.svg "$share/icons/hicolor/scalable/apps/cpl-culler.svg"
install -Dm644 assets/culler-256.png "$share/icons/hicolor/256x256/apps/cpl-culler.png"
install -Dm644 assets/culler-64.png "$share/icons/hicolor/64x64/apps/cpl-culler.png"
mkdir -p "$share/applications"
sed "s|@BIN@|$HOME/.local/bin/culler|" assets/culler.desktop > "$share/applications/cpl-culler.desktop"
sh tools/fetch-model.sh "$share/cpl-culler/models" || echo "warning: no subject model; the culler still runs (frame-wide focus only)"
command -v kbuildsycoca6 >/dev/null && kbuildsycoca6 >/dev/null 2>&1 || true
command -v update-desktop-database >/dev/null && update-desktop-database "$share/applications" >/dev/null 2>&1 || true
echo "Installed. Launch CPL Culler from the app menu, or run: culler"
