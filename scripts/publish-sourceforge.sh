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
rsync -avP -e "ssh -o BatchMode=yes -o StrictHostKeyChecking=accept-new" \
  "$tmp_dir"/ "$target"
echo "Published $tag to https://sourceforge.net/projects/$project/files/$folder/"
