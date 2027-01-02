#!/usr/bin/env python3
"""Generate and verify the winget manifests of VoiceDeck.

The installer hash is always taken from the installer file, never typed in:

    python3 scripts/winget-manifest.py generate --version 0.2.4 \
        --installer VoiceDeck_0.2.4_x64-setup.exe --out winget/
    python3 scripts/winget-manifest.py check [--installer FILE] [--require-published]

`generate` writes the three manifests of a release from the committed ones,
with the version, the installer URL and the SHA-256 of the given installer.
`check` validates a manifest directory (packaging/winget by default): the
three files agree on the version, the URL names that version, the hash is
well-formed, the locale names the public privacy policy, and the hash equals
the SHA-256 of the installer — the local file given
with --installer, otherwise the file the URL serves. Until the release is
published that file does not exist; the check then passes as "pending" unless
--require-published is given.
"""

from __future__ import annotations

import argparse
import hashlib
import pathlib
import re
import shutil
import sys
import tempfile
import urllib.error
import urllib.request

ROOT = pathlib.Path(__file__).resolve().parents[1]
PACKAGE_ID = "GoodAndReady.VoiceDeck"
REPO = "GooDAnDReaDY/VoiceDeck"
PRIVACY_URL = f"https://github.com/{REPO}/blob/main/PRIVACY.md"
RELEASE_BASE = f"https://github.com/{REPO}/releases/download"
INSTALLER_MANIFEST = f"{PACKAGE_ID}.installer.yaml"
LOCALE_MANIFEST = f"{PACKAGE_ID}.locale.en-US.yaml"
VERSION_MANIFEST = f"{PACKAGE_ID}.yaml"
MANIFESTS = (INSTALLER_MANIFEST, LOCALE_MANIFEST, VERSION_MANIFEST)
VERSION = re.compile(r"\d+\.\d+\.\d+")
SHA256 = re.compile(r"[0-9a-f]{64}")


def fail(message: str) -> None:
    print(f"winget-manifest: {message}", file=sys.stderr)
    raise SystemExit(1)


def scalar(text: str, key: str, name: str) -> str:
    """The value of the only line that sets `key` in a manifest."""
    found = re.findall(rf"^[ \t]*{re.escape(key)}:[ \t]*(.*?)[ \t]*$", text, re.M)
    if len(found) != 1:
        fail(f"{name}: expected exactly one '{key}' line, found {len(found)}")
    return found[0]


def replace_scalar(text: str, key: str, value: str, name: str) -> str:
    scalar(text, key, name)
    pattern = re.compile(rf"^([ \t]*){re.escape(key)}:[ \t]*.*$", re.M)
    return pattern.sub(lambda match: f"{match.group(1)}{key}: {value}", text, count=1)


def validate_privacy_url(text: str) -> None:
    url = scalar(text, "PrivacyUrl", LOCALE_MANIFEST)
    if url != PRIVACY_URL:
        fail(f"{LOCALE_MANIFEST}: PrivacyUrl must be {PRIVACY_URL}, found {url}")


def sha256_file(path: pathlib.Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def installer_url(version: str, base: str = RELEASE_BASE) -> str:
    return f"{base}/v{version}/VoiceDeck_{version}_x64-setup.exe"


def read_manifests(directory: pathlib.Path) -> dict[str, str]:
    texts = {}
    for name in MANIFESTS:
        path = directory / name
        try:
            texts[name] = path.read_text(encoding="utf-8")
        except OSError as exc:
            fail(f"cannot read {path}: {exc}")
    return texts


def generate(
    version: str, installer: pathlib.Path, templates: pathlib.Path, out: pathlib.Path
) -> None:
    if not VERSION.fullmatch(version):
        fail(f"not a release version: {version}")
    if not installer.is_file():
        fail(f"installer not found: {installer}")
    digest = sha256_file(installer)
    url = installer_url(version)
    texts = read_manifests(templates)
    validate_privacy_url(texts[LOCALE_MANIFEST])
    installer_text = replace_scalar(
        texts[INSTALLER_MANIFEST], "PackageVersion", version, INSTALLER_MANIFEST
    )
    installer_text = replace_scalar(installer_text, "InstallerUrl", url, INSTALLER_MANIFEST)
    texts[INSTALLER_MANIFEST] = replace_scalar(
        installer_text, "InstallerSha256", digest, INSTALLER_MANIFEST
    )
    for name in (LOCALE_MANIFEST, VERSION_MANIFEST):
        texts[name] = replace_scalar(texts[name], "PackageVersion", version, name)
    out.mkdir(parents=True, exist_ok=True)
    for name, text in texts.items():
        with (out / name).open("w", encoding="utf-8", newline="\n") as handle:
            handle.write(text)
    print(f"winget-manifest: {version}: {url} sha256 {digest}")


def download(url: str) -> pathlib.Path:
    """The file behind a release URL; None while the release is not published."""
    target = pathlib.Path(tempfile.mkdtemp(prefix="winget-check-")) / "installer.exe"
    request = urllib.request.Request(url, headers={"User-Agent": "voicedeck-winget-check"})
    try:
        with urllib.request.urlopen(request, timeout=120) as response, target.open("wb") as handle:
            shutil.copyfileobj(response, handle)
    except urllib.error.HTTPError as exc:
        if exc.code == 404:
            return None
        fail(f"{url}: HTTP {exc.code}")
    except OSError as exc:
        fail(f"{url}: {exc}")
    return target


def check(
    directory: pathlib.Path, installer: pathlib.Path | None, require_published: bool
) -> None:
    texts = read_manifests(directory)
    validate_privacy_url(texts[LOCALE_MANIFEST])
    versions = {name: scalar(text, "PackageVersion", name) for name, text in texts.items()}
    if len(set(versions.values())) != 1:
        listed = ", ".join(f"{name}={value}" for name, value in sorted(versions.items()))
        fail(f"the manifests name different versions: {listed}")
    version = next(iter(versions.values()))
    if not VERSION.fullmatch(version):
        fail(f"PackageVersion is not a release version: {version}")
    url = scalar(texts[INSTALLER_MANIFEST], "InstallerUrl", INSTALLER_MANIFEST)
    expected = installer_url(version)
    if url != expected:
        fail(f"InstallerUrl must be {expected}, found {url}")
    manifest_versions = {
        name: scalar(text, "ManifestVersion", name) for name, text in texts.items()
    }
    if len(set(manifest_versions.values())) != 1:
        fail("the manifests use different ManifestVersion values")
    listed = scalar(texts[INSTALLER_MANIFEST], "InstallerSha256", INSTALLER_MANIFEST).lower()
    if not SHA256.fullmatch(listed):
        fail("InstallerSha256 is not a SHA-256 hex digest")
    if installer is None:
        installer = download(url)
    if installer is None:
        if require_published:
            fail(f"the release of {version} is not published")
        print(f"winget-manifest: {version}: the release is not published yet, hash check pending")
        return
    actual = sha256_file(installer)
    if actual != listed:
        fail(f"InstallerSha256 {listed} does not match the installer at {url} ({actual})")
    print(f"winget-manifest: {version}: the installer hash matches the manifest")


def main() -> int:
    parser = argparse.ArgumentParser(description="Generate and verify the winget manifests.")
    commands = parser.add_subparsers(dest="command", required=True)
    generator = commands.add_parser("generate", help="write the manifests of a release")
    generator.add_argument("--version", required=True)
    generator.add_argument("--installer", required=True, type=pathlib.Path)
    generator.add_argument("--templates", type=pathlib.Path, default=ROOT / "packaging" / "winget")
    generator.add_argument("--out", required=True, type=pathlib.Path)
    checker = commands.add_parser("check", help="verify manifests against the installer")
    checker.add_argument("--manifests", type=pathlib.Path, default=ROOT / "packaging" / "winget")
    checker.add_argument("--installer", type=pathlib.Path)
    checker.add_argument("--require-published", action="store_true")
    args = parser.parse_args()
    if args.command == "generate":
        generate(args.version, args.installer, args.templates, args.out)
    else:
        check(args.manifests, args.installer, args.require_published)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
