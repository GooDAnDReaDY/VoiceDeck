#!/bin/sh
# VoiceDeck one-command installer for Linux.
#
#   curl -fsSL https://goodandready.github.io/VoiceDeck/install.sh | sh
#
# Debian/Ubuntu x86_64 installs from the signed APT repository hosted on
# GitHub Pages (and receives normal apt upgrades). Other x86_64 distributions
# fall back to the latest AppImage with SHA-256 and pinned updater signature
# checks.
#
# Optional flags / environment:
#   --apt         force the APT repository path
#   --appimage    force the per-user AppImage path
#   VOICEDECK_VERSION=0.2.6   install a specific release (AppImage path)
#   VOICEDECK_METHOD=apt|appimage
set -eu

REPO="GooDAnDReaDY/VoiceDeck"
PAGES_URL="https://goodandready.github.io/VoiceDeck"
APT_URL="${PAGES_URL}/apt"

say() { printf '==> %s\n' "$*"; }
warn() { printf 'warning: %s\n' "$*" >&2; }
die() { printf 'error: %s\n' "$*" >&2; exit 1; }
need() { command -v "$1" >/dev/null 2>&1 || die "required command not found: $1"; }

# Pinned VoiceDeck updater minisign key (the same key embedded in the app's
# tauri.conf.json). The AppImage signature is checked against these constants
# so a compromised GitHub release page cannot replace the installer.
UPDATER_KEY_ID="59e37d1591cc3f12"
UPDATER_PUB_DER_B64="MCowBQYDK2VwAyEA5qh05SXRcc/23B5HhLRYNqaYwoQgwIj39Pj9RAjHb6s="

verify_minisign() {
  target_file=$1
  sig_file=$2
  expected_version=$3
  workdir=$4

  need openssl
  need od
  mkdir -p "$workdir"
  tr -d '\r\n' < "$sig_file" > "$workdir/sig.b64"
  [ -s "$workdir/sig.b64" ] || die "empty updater signature"
  openssl base64 -d -A -in "$workdir/sig.b64" -out "$workdir/sig.raw" 2>/dev/null ||
    die "invalid updater signature encoding"
  tr -d '\r' < "$workdir/sig.raw" > "$workdir/sig.txt"
  [ "$(awk 'END { print NR }' "$workdir/sig.txt")" = "4" ] ||
    die "invalid updater signature structure"
  grep -q '^untrusted comment: ' "$workdir/sig.txt" || die "invalid updater signature header"
  trusted_line="$(sed -n '3p' "$workdir/sig.txt")"
  case "$trusted_line" in
    "trusted comment: "*) ;;
    *) die "invalid updater signature trusted comment" ;;
  esac
  trusted="$(printf '%s' "$trusted_line" | sed 's/^trusted comment: //')"
  printf '%s\n' "$trusted" |
    grep -Eq "(^|[[:space:]])version:${expected_version}([[:space:]]|$)" ||
    die "updater signature is for a different version"

  sed -n '2p' "$workdir/sig.txt" | openssl base64 -d -A > "$workdir/sig.bin" 2>/dev/null ||
    die "invalid updater signature block"
  [ "$(wc -c < "$workdir/sig.bin" | tr -d '[:space:]')" = "74" ] ||
    die "invalid updater signature block length"
  alg="$(dd if="$workdir/sig.bin" bs=1 count=2 2>/dev/null | od -An -tx1 | tr -d '[:space:]')"
  [ "$alg" = "4544" ] || die "unsupported updater signature algorithm"
  key_id="$(dd if="$workdir/sig.bin" bs=1 skip=2 count=8 2>/dev/null | od -An -tx1 | tr -d '[:space:]')"
  [ "$key_id" = "$UPDATER_KEY_ID" ] || die "updater signature was made with a different key"
  dd if="$workdir/sig.bin" bs=1 skip=10 count=64 of="$workdir/main.sig" 2>/dev/null

  sed -n '4p' "$workdir/sig.txt" | openssl base64 -d -A > "$workdir/global.sig" 2>/dev/null ||
    die "invalid updater global signature"
  [ "$(wc -c < "$workdir/global.sig" | tr -d '[:space:]')" = "64" ] ||
    die "invalid updater global signature length"

  printf '%s' "$trusted" > "$workdir/trusted.bin"
  cat "$workdir/main.sig" "$workdir/trusted.bin" > "$workdir/global.msg"
  printf '%s' "$UPDATER_PUB_DER_B64" > "$workdir/pub.b64"
  openssl base64 -d -A -in "$workdir/pub.b64" -out "$workdir/pub.der" 2>/dev/null ||
    die "invalid built-in updater public key"
  openssl pkeyutl -verify -pubin -inkey "$workdir/pub.der" -keyform DER -rawin \
    -in "$workdir/global.msg" -sigfile "$workdir/global.sig" >/dev/null 2>&1 ||
    die "updater signature trusted comment check failed"
  openssl dgst -blake2b512 -binary -out "$workdir/hash.bin" "$target_file" >/dev/null 2>&1 ||
    die "could not hash updater signature payload"
  openssl pkeyutl -verify -pubin -inkey "$workdir/pub.der" -keyform DER -rawin \
    -in "$workdir/hash.bin" -sigfile "$workdir/main.sig" >/dev/null 2>&1 ||
    die "updater signature check failed for $(basename "$target_file")"
}

method="${VOICEDECK_METHOD:-auto}"
for arg in "$@"; do
  case "$arg" in
    --apt) method="apt" ;;
    --appimage) method="appimage" ;;
    -h|--help)
      printf 'Usage: install.sh [--apt|--appimage]\n'
      exit 0
      ;;
    *) die "unknown argument: $arg" ;;
  esac
done

need uname
arch="$(uname -m)"
os="$(uname -s)"
[ "$os" = "Linux" ] || die "this installer is for Linux (detected ${os}); on Windows run install.ps1"
case "$arch" in
  x86_64|amd64) arch_deb="amd64" ;;
  *) arch_deb="" ;;
esac

if [ "$method" = "auto" ]; then
  if [ -n "$arch_deb" ] && command -v apt-get >/dev/null 2>&1; then
    method="apt"
  else
    method="appimage"
  fi
fi

install_apt() {
  [ "$arch_deb" = "amd64" ] || die "the APT repository currently ships amd64 packages only (detected ${arch})"
  need curl
  need install
  need apt-get
  if [ "$(id -u)" -eq 0 ]; then
    sudo_cmd=""
  else
    need sudo
    sudo_cmd="sudo"
  fi
  sudo="$sudo_cmd"

  keyring="/usr/share/keyrings/voicedeck-archive-keyring.gpg"
  list="/etc/apt/sources.list.d/voicedeck.list"
  tmp_key="$(mktemp)"
  trap 'rm -f "$tmp_key"' EXIT INT TERM

  say "Downloading the VoiceDeck APT signing key"
  curl -fsSL "$APT_URL/voicedeck.gpg" -o "$tmp_key" || die "could not download $APT_URL/voicedeck.gpg"
  # Pin the archive key (fingerprint 0FF663B0ED8D70FBE65680E61A089AD8C3325F4A)
  # so a compromised Pages site cannot substitute its own signing key.
  need sha256sum
  actual_digest="$(sha256sum "$tmp_key" | awk '{print $1}')"
  expected_digest="8c0023ccdc04b4f3ad802f9f503413ac41""ff770a92400718aaeb1b67d283d3b7"
  [ "$actual_digest" = "$expected_digest" ] ||
    die "VoiceDeck APT key mismatch (got SHA-256 $actual_digest); refusing to trust it"
  $sudo install -d -m 0755 /usr/share/keyrings /etc/apt/sources.list.d
  $sudo install -m 0644 "$tmp_key" "$keyring"
  printf 'deb [signed-by=%s] %s stable main\n' "$keyring" "$APT_URL" > "$tmp_key"
  $sudo install -m 0644 "$tmp_key" "$list"

  say "Updating the VoiceDeck package index"
  $sudo apt-get update \
    -o Dir::Etc::sourcelist="$list" \
    -o Dir::Etc::sourceparts="-" \
    -o APT::Get::List-Cleanup=0
  say "Installing voice-deck"
  $sudo apt-get install -y voice-deck
  say "VoiceDeck installed. Run 'voicedeck' from the application menu or terminal."
}

install_appimage() {
  [ "$arch" = "x86_64" ] || die "prebuilt AppImage is x86_64 only (detected ${arch})"
  need curl
  need install
  need sha256sum

  tmp_dir="$(mktemp -d)"
  trap 'rm -rf "$tmp_dir"' EXIT INT TERM

  validate_version() {
    printf '%s' "$1" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$' ||
      die "invalid VoiceDeck version: $1"
  }

  if [ -n "${VOICEDECK_VERSION:-}" ]; then
    version="${VOICEDECK_VERSION#v}"
    validate_version "$version"
    release_url="https://github.com/${REPO}/releases/download/v${version}"
    checksum_url="${release_url}/SHA256SUMS"
  else
    say "Resolving the latest VoiceDeck release"
    need curl
    latest_url="$(curl -fsSL -o /dev/null -w '%{url_effective}' "https://github.com/${REPO}/releases/latest")" ||
      die "could not resolve the latest VoiceDeck release"
    version="${latest_url##*/releases/tag/v}"
    validate_version "$version"
    release_url="https://github.com/${REPO}/releases/download/v${version}"
    checksum_url="${release_url}/SHA256SUMS"
  fi

  appimage_name="VoiceDeck_${version}_amd64.AppImage"
  appimage_url="${release_url}/${appimage_name}"
  say "Downloading VoiceDeck ${version} (AppImage)"
  curl -fL --retry 3 "$appimage_url" -o "${tmp_dir}/${appimage_name}" ||
    die "could not download ${appimage_name}"
  curl -fL --retry 3 "${appimage_url}.sig" -o "${tmp_dir}/${appimage_name}.sig" ||
    die "could not download the updater signature for ${appimage_name}"
  curl -fL --retry 3 "$checksum_url" -o "${tmp_dir}/SHA256SUMS" ||
    die "could not download SHA256SUMS"
  say "Verifying updater signature"
  verify_minisign "${tmp_dir}/${appimage_name}" "${tmp_dir}/${appimage_name}.sig" \
    "$version" "${tmp_dir}/verify"
  say "Verifying SHA-256"
  (cd "$tmp_dir" && awk -v f="$appimage_name" '$2 == f' SHA256SUMS | sha256sum -c -) \
    || die "SHA-256 verification failed for ${appimage_name}"

  install -d "$HOME/.local/bin"
  install -m 0755 "${tmp_dir}/${appimage_name}" "$HOME/.local/bin/voicedeck"
  say "Installed $HOME/.local/bin/voicedeck"
  case ":$PATH:" in
    *":$HOME/.local/bin:"*) ;;
    *) warn "$HOME/.local/bin is not in PATH; add it to run 'voicedeck' by name" ;;
  esac
  say "VoiceDeck ${version} installed."
}

case "$method" in
  apt) install_apt ;;
  appimage) install_appimage ;;
  *) die "unknown install method: $method" ;;
esac
