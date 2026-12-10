#!/usr/bin/env bash
# Installer smoke: build a real NSIS package from stub payload files, install
# it twice (install + upgrade) and uninstall it inside Wine. Used by CI so the
# installer is exercised instead of only parsed.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

mkdir -p "$tmp/dll"
for f in voicedeck.exe transcribe.dll ggml.dll ggml-base.dll ggml-cpu-x64.dll \
         msvcp140.dll vcruntime140.dll vcruntime140_1.dll; do
  printf 'smoke-stub' >"$tmp/$f"
done
cp "$tmp"/*.dll "$tmp/dll/"

cd "$root/src-tauri/installer"
makensis -V2 -DVERSION=0.0.0-smoke \
  -DBINARY="$tmp/voicedeck.exe" -DDLL_DIR="$tmp/dll" voicedeck.nsi
installer="$root/src-tauri/installer/VoiceDeck_0.0.0-smoke_x64-setup.exe"
[ -f "$installer" ] || { echo "installer was not produced" >&2; exit 1; }

export WINEPREFIX="$tmp/wine" WINEARCH=win64 WINEDEBUG=-all
# Debian's wine64 package puts the loader in /usr/lib/wine, not /usr/bin.
wine_bin=/usr/lib/wine/wine64
if [ ! -x "$wine_bin" ]; then
  wine_bin="$(command -v wine64 || true)"
fi
if [ -z "$wine_bin" ] || [ ! -x "$wine_bin" ]; then
  echo "wine64 loader not found (install wine64:amd64)" >&2
  exit 1
fi
run() { "$wine_bin" "$1" /S; }

run "$installer"
sleep 4
target="$WINEPREFIX/drive_c/users/$(whoami)/AppData/Local/VoiceDeck"
[ -f "$target/voicedeck.exe" ] || { echo "install did not place voicedeck.exe" >&2; exit 1; }

# Upgrade path: install over the existing copy.
run "$installer"
sleep 4
[ -f "$target/voicedeck.exe" ] || { echo "upgrade lost voicedeck.exe" >&2; exit 1; }

run "$target/uninstall.exe"
sleep 5
[ ! -f "$target/voicedeck.exe" ] || { echo "uninstall left voicedeck.exe" >&2; exit 1; }
echo "installer smoke ok"
