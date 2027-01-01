#!/usr/bin/env bash
# Verify Tauri updater .sig files against the pinned VoiceDeck Ed25519 key.
# Usage: scripts/verify-updater-sig.sh <version> <file>...
set -euo pipefail

version="${1:?usage: verify-updater-sig.sh <version> <file>...}"
shift
[ "$#" -gt 0 ] || {
  echo "usage: verify-updater-sig.sh <version> <file>..." >&2
  exit 1
}

UPDATER_KEY_ID="$(sed -n 's/^UPDATER_KEY_ID="\([^"]*\)"/\1/p' scripts/install.sh | head -n 1)"
UPDATER_PUB_DER_B64="$(sed -n 's/^UPDATER_PUB_DER_B64="\([^"]*\)"/\1/p' scripts/install.sh | head -n 1)"
test -n "$UPDATER_KEY_ID" && test -n "$UPDATER_PUB_DER_B64" || {
  echo "verify-updater-sig: cannot read pinned updater key from scripts/install.sh" >&2
  exit 1
}

die() {
  echo "verify-updater-sig: $*" >&2
  exit 1
}

verify_minisign() {
  target_file="$1"
  sig_file="$2"
  expected_version="$3"
  workdir="$4"

  command -v openssl >/dev/null 2>&1 || die "openssl is required"
  mkdir -p "$workdir"
  tr -d '\r\n' < "$sig_file" > "$workdir/sig.b64"
  [ -s "$workdir/sig.b64" ] || die "empty updater signature for $(basename "$target_file")"
  openssl base64 -d -A -in "$workdir/sig.b64" -out "$workdir/sig.raw" 2>/dev/null ||
    die "invalid updater signature encoding for $(basename "$target_file")"
  tr -d '\r' < "$workdir/sig.raw" > "$workdir/sig.txt"
  [ "$(awk 'END { print NR }' "$workdir/sig.txt")" = "4" ] ||
    die "invalid updater signature structure for $(basename "$target_file")"
  grep -q '^untrusted comment: ' "$workdir/sig.txt" ||
    die "invalid updater signature header for $(basename "$target_file")"
  trusted_line="$(sed -n '3p' "$workdir/sig.txt")"
  case "$trusted_line" in
    "trusted comment: "*) ;;
    *) die "invalid updater signature trusted comment for $(basename "$target_file")" ;;
  esac
  trusted="$(printf '%s' "$trusted_line" | sed 's/^trusted comment: //')"
  printf '%s\n' "$trusted" |
    grep -Eq "(^|[[:space:]])version:${expected_version}([[:space:]]|$)" ||
    die "updater signature is for a different version: $(basename "$target_file")"

  sed -n '2p' "$workdir/sig.txt" | openssl base64 -d -A > "$workdir/sig.bin" 2>/dev/null ||
    die "invalid updater signature block for $(basename "$target_file")"
  [ "$(wc -c < "$workdir/sig.bin" | tr -d '[:space:]')" = "74" ] ||
    die "invalid updater signature block length for $(basename "$target_file")"
  alg="$(dd if="$workdir/sig.bin" bs=1 count=2 2>/dev/null | od -An -tx1 | tr -d '[:space:]')"
  [ "$alg" = "4544" ] || die "unsupported updater signature algorithm for $(basename "$target_file")"
  key_id="$(dd if="$workdir/sig.bin" bs=1 skip=2 count=8 2>/dev/null | od -An -tx1 | tr -d '[:space:]')"
  [ "$key_id" = "$UPDATER_KEY_ID" ] ||
    die "updater signature was made with a different key: $(basename "$target_file")"
  dd if="$workdir/sig.bin" bs=1 skip=10 count=64 of="$workdir/main.sig" 2>/dev/null

  sed -n '4p' "$workdir/sig.txt" | openssl base64 -d -A > "$workdir/global.sig" 2>/dev/null ||
    die "invalid updater global signature for $(basename "$target_file")"
  [ "$(wc -c < "$workdir/global.sig" | tr -d '[:space:]')" = "64" ] ||
    die "invalid updater global signature length for $(basename "$target_file")"

  printf '%s' "$trusted" > "$workdir/trusted.bin"
  cat "$workdir/main.sig" "$workdir/trusted.bin" > "$workdir/global.msg"
  printf '%s' "$UPDATER_PUB_DER_B64" > "$workdir/pub.b64"
  openssl base64 -d -A -in "$workdir/pub.b64" -out "$workdir/pub.der" 2>/dev/null ||
    die "invalid pinned updater public key"
  openssl pkeyutl -verify -pubin -inkey "$workdir/pub.der" -keyform DER -rawin \
    -in "$workdir/global.msg" -sigfile "$workdir/global.sig" >/dev/null 2>&1 ||
    die "updater signature trusted comment check failed for $(basename "$target_file")"
  openssl dgst -blake2b512 -binary -out "$workdir/hash.bin" "$target_file" >/dev/null 2>&1 ||
    die "could not hash $(basename "$target_file")"
  openssl pkeyutl -verify -pubin -inkey "$workdir/pub.der" -keyform DER -rawin \
    -in "$workdir/hash.bin" -sigfile "$workdir/main.sig" >/dev/null 2>&1 ||
    die "updater signature check failed for $(basename "$target_file")"
}

for target in "$@"; do
  workdir="$(mktemp -d)"
  trap 'rm -rf "$workdir"' EXIT
  verify_minisign "$target" "${target}.sig" "$version" "$workdir"
  rm -rf "$workdir"
  trap - EXIT
  echo "verify-updater-sig: OK $(basename "$target")"
done
