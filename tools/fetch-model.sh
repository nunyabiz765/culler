#!/bin/sh
# Fetches the subject-finder model (YOLOX-Tiny, Megvii, Apache-2.0; official
# 0.1.1rc0 release asset) and checks its sha256. The app runs without it
# (focus then falls back to the sharpest region of the frame).
# Usage: tools/fetch-model.sh [DEST_DIR]   (default ~/.local/share/cpl-culler/models)
set -eu
DEST=${1:-${XDG_DATA_HOME:-$HOME/.local/share}/cpl-culler/models}
URL=https://github.com/Megvii-BaseDetection/YOLOX/releases/download/0.1.1rc0/yolox_tiny.onnx
SHA=427cc366d34e27ff7a03e2899b5e3671425c262ea2291f88bb942bc1cc70b0f7
mkdir -p "$DEST"
f="$DEST/yolox_tiny.onnx"
if [ -f "$f" ] && echo "$SHA  $f" | sha256sum -c --quiet 2>/dev/null; then
  echo "model already present: $f"; exit 0
fi
# Reuse a local copy (the source tree's models/) before downloading.
src="$(dirname "$0")/../models/yolox_tiny.onnx"
if [ -f "$src" ] && echo "$SHA  $src" | sha256sum -c --quiet 2>/dev/null; then
  cp "$src" "$f.part"
else
  curl -fSL --retry 2 -o "$f.part" "$URL"
fi
echo "$SHA  $f.part" | sha256sum -c --quiet || { rm -f "$f.part"; echo "checksum mismatch; model not installed" >&2; exit 1; }
mv "$f.part" "$f"
echo "model installed: $f"
