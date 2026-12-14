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
         ggml-cpu-future.dll ggml-cpu-second.dll msvcp140.dll vcruntime140.dll vcruntime140_1.dll; do
  printf 'smoke-stub' >"$tmp/$f"
done
cp "$tmp"/*.dll "$tmp/dll/"

cd "$root/src-tauri/installer"
unix_dll="$tmp/dll"
wine_dll="Z:$(printf '%s' "$unix_dll" | tr '/' '\\')"
makensis -V2 -DVERSION=0.0.0-smoke \
  -DBINARY="$tmp/voicedeck.exe" -DDLL_DIR="$unix_dll" \
  -DDLL_MANIFEST_DIR="$wine_dll" voicedeck.nsi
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
manifest="$target/voicedeck-install.ini"
[ -f "$manifest" ] || { echo "install did not write the manifest" >&2; exit 1; }
grep -q "=voicedeck.exe" "$manifest" || { echo "manifest misses voicedeck.exe" >&2; exit 1; }
grep -q "=ggml-cpu-x64.dll" "$manifest" || { echo "manifest misses ggml-cpu-x64.dll" >&2; exit 1; }
grep -q "=ggml-cpu-future.dll" "$manifest" || { echo "manifest misses ggml-cpu-future.dll" >&2; exit 1; }
grep -q "=ggml-cpu-second.dll" "$manifest" || { echo "manifest misses ggml-cpu-second.dll" >&2; exit 1; }

# User files matching CPU/legacy names must survive uninstall, and a stale
# manifest key must disappear when the installer rewrites the manifest.
printf 'user-file' >"$target/ggml-cpu-unrelated.dll"
printf 'user-file' >"$target/ggml-cpu-skylakex.dll"
printf 'user-file' >"$target/ggml-cuda.dll"
printf 'user-file' >"$target/stale-user-file.dll"
printf '\r\nfile99=stale-user-file.dll\r\n' >>"$manifest"

# Upgrade path: install over the existing copy.
run "$installer"
sleep 4
[ -f "$target/voicedeck.exe" ] || { echo "upgrade lost voicedeck.exe" >&2; exit 1; }
[ -f "$target/ggml-cpu-future.dll" ] || { echo "upgrade lost ggml-cpu-future.dll" >&2; exit 1; }
[ -f "$target/ggml-cpu-second.dll" ] || { echo "upgrade lost ggml-cpu-second.dll" >&2; exit 1; }
! grep -q "stale-user-file.dll" "$manifest" || { echo "upgrade kept a stale manifest key" >&2; exit 1; }

run "$target/uninstall.exe"
sleep 5
[ ! -f "$target/voicedeck.exe" ] || { echo "uninstall left voicedeck.exe" >&2; exit 1; }
[ ! -f "$target/ggml-cpu-future.dll" ] || { echo "uninstall left ggml-cpu-future.dll" >&2; exit 1; }
[ ! -f "$target/ggml-cpu-second.dll" ] || { echo "uninstall left ggml-cpu-second.dll" >&2; exit 1; }
[ ! -f "$target/ggml-cpu-x64.dll" ] || { echo "uninstall left ggml-cpu-x64.dll" >&2; exit 1; }
[ -f "$target/ggml-cpu-unrelated.dll" ] || { echo "uninstall removed an unrelated user file" >&2; exit 1; }
[ -f "$target/ggml-cpu-skylakex.dll" ] || { echo "uninstall removed a legacy-named user file" >&2; exit 1; }
[ -f "$target/ggml-cuda.dll" ] || { echo "uninstall removed an unrelated CUDA user file" >&2; exit 1; }
[ -f "$target/stale-user-file.dll" ] || { echo "uninstall removed a stale-manifest user file" >&2; exit 1; }
echo "installer smoke ok"
