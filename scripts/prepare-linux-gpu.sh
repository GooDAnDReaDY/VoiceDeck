#!/usr/bin/env bash
# Stage the shared libraries needed by the Linux dynamic-backends build into
# src-tauri/linux-libs (bundled as Tauri resources) and point the executable's
# RUNPATH at the installed resource directory.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
LIB_DIR="$(find "$ROOT/src-tauri/target/release/build" -type d -path '*transcribe-cpp-sys*/out/lib' 2>/dev/null | head -1)"
if [ -z "$LIB_DIR" ]; then
    echo "prepare-linux-gpu: no dynamic-backends transcribe.cpp build found" >&2
    exit 1
fi
for required in libtranscribe.so.0.6 libggml.so.1 libggml-base.so.1; do
    test -e "$LIB_DIR/$required" || { echo "prepare-linux-gpu: missing $required in $LIB_DIR" >&2; exit 1; }
done

DEST="$ROOT/src-tauri/linux-libs"
mkdir -p "$DEST"
rm -f "$DEST"/libtranscribe.so* "$DEST"/libggml.so* "$DEST"/libggml-base.so* "$DEST"/libggml-cpu-*.so
cp -L "$LIB_DIR/libtranscribe.so.0.6" "$DEST/libtranscribe.so.0.6"
cp -L "$LIB_DIR/libggml.so.1" "$DEST/libggml.so.1"
cp -L "$LIB_DIR/libggml-base.so.1" "$DEST/libggml-base.so.1"
cp -L "$LIB_DIR"/libggml-cpu-*.so "$DEST/"

BIN="$ROOT/src-tauri/target/release/voicedeck"
if [ -f "$BIN" ] && command -v patchelf >/dev/null 2>&1; then
    patchelf --set-rpath '$ORIGIN/../lib/VoiceDeck/linux-libs' "$BIN"
fi

echo "Staged Linux runtime libraries in $DEST:"
ls -lh "$DEST"
