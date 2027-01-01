#!/bin/bash
# Publish VoiceDeck release assets to the SourceForge File Release System.
#
# Usage:
#   SOURCEFORGE_USER=<sourceforge-login> \
#   SOURCEFORGE_PROJECT=voicedeck \
#   scripts/publish-sourceforge.sh v0.2.6
#
# The SourceForge project must exist and the SSH public key of the machine or
# CI runner must be added to the SourceForge account (Account -> SSH keys).
# Optional: REPO=GooDAnDReaDY/VoiceDeck, SOURCEFORGE_DIR=<folder> (defaults to
# the version without the leading v), DRY_RUN=1 to only download and verify.
set -euo pipefail

tag="${1:?usage: publish-sourceforge.sh <tag> (for example v0.2.6)}"
version="${tag#v}"
user="${SOURCEFORGE_USER:?SOURCEFORGE_USER is required}"
project="${SOURCEFORGE_PROJECT:-voicedeck}"
folder="${SOURCEFORGE_DIR:-$version}"
repo="${REPO:-GooDAnDReaDY/VoiceDeck}"

need() {
  command -v "$1" >/dev/null 2>&1 || {
    echo "error: required command not found: $1" >&2
    exit 1
  }
}
need gh
need sha256sum
need rsync
need ssh
need ssh-keyscan
need ssh-keygen

tmp_dir="$(mktemp -d)"
trap 'rm -rf "$tmp_dir"' EXIT INT TERM

echo "Downloading GitHub release $tag"
gh release download "$tag" --repo "$repo" --dir "$tmp_dir" --pattern '*'
test -s "$tmp_dir/SHA256SUMS" || {
  echo "error: SHA256SUMS is missing from release $tag" >&2
  exit 1
}
echo "Verifying SHA256SUMS"
(cd "$tmp_dir" && sha256sum --check --strict SHA256SUMS)

target="$user@frs.sourceforge.net:/home/frs/project/$project/$folder/"
echo "Publishing $tag to SourceForge: $target"
if [ "${DRY_RUN:-0}" = "1" ]; then
  echo "dry run: skipping rsync"
  exit 0
fi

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

# Upload only the release assets: the SSH host-key files are not part of the
# release and must not appear in the public SourceForge folder.
rsync -avP \
  --exclude='sourceforge-host-key' --exclude='known_hosts' \
  -e "ssh -o BatchMode=yes -o StrictHostKeyChecking=yes -o UserKnownHostsFile=$known_hosts" \
  "$tmp_dir"/ "$target"
echo "Published $tag to https://sourceforge.net/projects/$project/files/$folder/"
