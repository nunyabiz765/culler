#!/bin/bash
# Packages a built Linux binary: package-linux.sh BINARY OUTDIR
set -euo pipefail
cd "$(dirname "$0")/.."
BIN=$1; OUT=$(mkdir -p "$2" && cd "$2" && pwd)
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
NAME="culler-$VERSION-x86_64-linux"
STAGE=$(mktemp -d); DIR="$STAGE/$NAME"; mkdir -p "$DIR/assets" "$DIR/tools"
python3 -I tools/third-party-licenses.py "$DIR/THIRD-PARTY-LICENSES.txt" x86_64-unknown-linux-gnu
cp "$BIN" "$DIR/culler"
cp install.sh README.md NOTICE LICENSE "$DIR/"
for f in uninstall.sh tools/fetch-model.sh; do cp "$f" "$DIR/$f"; done
rmdir "$DIR/tools" 2>/dev/null || true
cp -r LICENSES "$DIR/"
cp assets/culler.svg assets/culler-256.png assets/culler-64.png assets/culler.desktop "$DIR/assets/"
chmod 755 "$DIR/culler" "$DIR/install.sh"
tar -C "$STAGE" --owner=0 --group=0 --sort=name -czf "$OUT/$NAME.tar.gz" "$NAME"
(cd "$OUT" && sha256sum "$NAME.tar.gz" > "$NAME.tar.gz.sha256" && cat "$NAME.tar.gz.sha256")
rm -rf "$STAGE"
