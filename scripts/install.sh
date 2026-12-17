#!/usr/bin/env bash
set -euo pipefail

PROJECT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
EXT_UUID="snappy-shot@zxf.local"
EXT_SRC="$PROJECT_DIR/gnome-extension/$EXT_UUID"
EXT_DST="$HOME/.local/share/gnome-shell/extensions/$EXT_UUID"
BIN_DIR="$HOME/.local/bin"

echo "[1/3] Installing GNOME Shell extension ($EXT_UUID)..."
mkdir -p "$(dirname "$EXT_DST")"
ln -sfn "$EXT_SRC" "$EXT_DST"
gnome-extensions enable "$EXT_UUID" || true

echo "[2/3] Building and installing snappy-shot binary..."
cd "$PROJECT_DIR"
cargo build --release
mkdir -p "$BIN_DIR"
ln -sf "$PROJECT_DIR/target/release/snappy-shot" "$BIN_DIR/snappy-shot"

echo "[3/3] Checking installation..."
ls -la "$BIN_DIR/snappy-shot" "$EXT_DST"
echo "Done! Note: If this is the first time installing the GNOME Shell extension on Wayland,"
echo "you may need to log out and log back in once for GNOME Shell to discover the new extension."
echo "Then test by running: snappy-shot"
