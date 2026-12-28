#!/bin/bash
# Remove public asset folders from the SourceForge mirror.
#
# Usage:
#   SOURCEFORGE_USER=<sourceforge-login> \
#   SOURCEFORGE_PROJECT=voicedeck \
#   scripts/purge-sourceforge.sh cleanup-v37 cleanup-latest
#
# Only asset-channel folders (cleanup-*, components-*) may be removed; app
# release folders (v*) stay untouched. The remote folder is emptied with
# rsync --delete and disappears when empty.
set -euo pipefail

[ "$#" -ge 1 ] || {
  echo "usage: purge-sourceforge.sh <folder>..." >&2
  exit 1
}
user="${SOURCEFORGE_USER:?SOURCEFORGE_USER is required}"
project="${SOURCEFORGE_PROJECT:-voicedeck}"

for folder in "$@"; do
  if ! [[ "$folder" =~ ^(cleanup|components)-[A-Za-z0-9._-]+$ ]]; then
    echo "error: refusing to remove folder outside the asset channels: $folder" >&2
    exit 1
  fi
done

need() {
  command -v "$1" >/dev/null 2>&1 || {
    echo "error: required command not found: $1" >&2
    exit 1
  }
}
need rsync
need ssh
need ssh-keyscan
need ssh-keygen

tmp_dir="$(mktemp -d)"
trap 'rm -rf "$tmp_dir"' EXIT INT TERM

# Pin SourceForge's published Ed25519 host key fingerprint before connecting
# (https://sourceforge.net/p/forge/documentation/SSH%20Key%20Fingerprints/).
host_key="$tmp_dir/sourceforge-host-key"
ssh-keyscan -T 10 -t ed25519 frs.sourceforge.net 2>/dev/null |
  grep '^frs.sourceforge.net ssh-ed25519 ' | head -n 1 > "$host_key" || true
test -s "$host_key" || {
  echo "error: could not fetch the SourceForge SSH host key" >&2
  exit 1
}
actual_fingerprint="$(ssh-keygen -lf "$host_key" | awk '{print $2}')"
expected_fingerprint="SHA256:209BDmH3jsRyO9UeGPPgLWPSegKmYCBIya0nR/AWWCY"
[ "$actual_fingerprint" = "$expected_fingerprint" ] || {
  echo "error: SourceForge SSH host key fingerprint mismatch (got $actual_fingerprint)" >&2
  exit 1
}
known_hosts="$tmp_dir/known_hosts"
cp "$host_key" "$known_hosts"
mkdir -p "$tmp_dir/empty"

for folder in "$@"; do
  target="$user@frs.sourceforge.net:/home/frs/project/$project/$folder/"
  echo "Removing $folder from SourceForge: $target"
  rsync -avP --delete \
    -e "ssh -o BatchMode=yes -o StrictHostKeyChecking=yes -o UserKnownHostsFile=$known_hosts" \
    "$tmp_dir/empty/" "$target"
done
