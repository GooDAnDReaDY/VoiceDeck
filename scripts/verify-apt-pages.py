#!/usr/bin/env python3
"""Verify the public signed APT repository matches a published release (#587)."""

from __future__ import annotations

import argparse
import datetime
import email.utils
import hashlib
import os
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
from pathlib import Path

# The signed InRelease must stay valid well past the weekly rebuild (#658).
MIN_VALID_UNTIL_DAYS = 14


def fail(message: str) -> None:
    print(f"verify-apt-pages: {message}", file=sys.stderr)
    raise SystemExit(1)


def fetch(url: str) -> bytes:
    sep = "&" if "?" in url else "?"
    request_url = f"{url}{sep}verify={int(time.time() * 1000)}"
    try:
        with urllib.request.urlopen(request_url, timeout=30) as response:
            if response.status != 200:
                raise RuntimeError(f"{url}: HTTP {response.status}")
            return response.read()
    except (urllib.error.HTTPError, urllib.error.URLError, TimeoutError) as exc:
        raise RuntimeError(f"{url}: {exc}") from exc


def verify_signed_release(
    keyring: Path,
    work: Path,
    in_release: bytes,
    release: bytes,
    release_gpg: bytes,
) -> str:
    gpg = shutil.which("gpg")
    if gpg is None:
        raise RuntimeError("gpg is required to verify the APT signature")
    home = work / "gnupg"
    shutil.rmtree(home, ignore_errors=True)
    home.mkdir(mode=0o700)
    (work / "InRelease").write_bytes(in_release)
    (work / "Release").write_bytes(release)
    (work / "Release.gpg").write_bytes(release_gpg)
    env = os.environ.copy()
    env["GNUPGHOME"] = str(home)
    imported = subprocess.run(
        [gpg, "--batch", "--quiet", "--import", str(keyring)],
        capture_output=True,
        text=True,
        env=env,
    )
    if imported.returncode != 0:
        raise RuntimeError(f"cannot import APT key: {imported.stderr.strip()}")
    for arguments in (
        ["--batch", "--verify", str(work / "Release.gpg"), str(work / "Release")],
        ["--batch", "--verify", str(work / "InRelease")],
    ):
        checked = subprocess.run([gpg, *arguments], capture_output=True, text=True, env=env)
        if checked.returncode != 0:
            raise RuntimeError(
                f"signature check failed ({' '.join(arguments)}): {checked.stderr.strip()}"
            )
    decrypted = subprocess.run(
        [gpg, "--batch", "--quiet", "--decrypt", str(work / "InRelease")],
        capture_output=True,
        env=env,
    )
    if decrypted.returncode != 0:
        raise RuntimeError("cannot read signed InRelease text")
    in_text = decrypted.stdout.decode("utf-8").replace("\r\n", "\n")
    release_text = release.decode("utf-8").replace("\r\n", "\n")
    if in_text != release_text:
        raise RuntimeError("InRelease and Release describe different indexes")
    return release_text


def release_valid_until(release_text: str) -> str | None:
    for line in release_text.splitlines():
        if line.lower().startswith("valid-until:"):
            return line.split(":", 1)[1].strip()
    return None


def check_valid_until(
    release_text: str, now: datetime.datetime | None = None
) -> None:
    value = release_valid_until(release_text)
    if value is None:
        return
    if now is None:
        now = datetime.datetime.now(datetime.timezone.utc)
    try:
        expires = email.utils.parsedate_to_datetime(value)
    except (TypeError, ValueError, IndexError) as exc:
        raise RuntimeError(
            f"InRelease has an invalid Valid-Until date: {value!r}"
        ) from exc
    if expires is None:
        raise RuntimeError(f"InRelease has an invalid Valid-Until date: {value!r}")
    if expires.tzinfo is None:
        expires = expires.replace(tzinfo=datetime.timezone.utc)
    expires = expires.astimezone(datetime.timezone.utc)
    minimum = now + datetime.timedelta(days=MIN_VALID_UNTIL_DAYS)
    if expires < minimum:
        raise RuntimeError(
            f"InRelease Valid-Until {value} is less than "
            f"{MIN_VALID_UNTIL_DAYS} days in the future"
        )


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def release_hashes(text: str) -> dict[str, tuple[str, int]]:
    hashes: dict[str, tuple[str, int]] = {}
    in_sha = False
    for line in text.splitlines():
        if line == "SHA256:":
            in_sha = True
            continue
        if in_sha:
            if not line.startswith(" "):
                in_sha = False
                continue
            parts = line.split()
            if len(parts) == 3:
                hashes[parts[2]] = (parts[0], int(parts[1]))
    return hashes


def parse_packages(text: str) -> list[dict[str, str]]:
    packages: list[dict[str, str]] = []
    current: dict[str, str] = {}
    for raw in text.splitlines() + [""]:
        if not raw.strip():
            if current:
                packages.append(current)
                current = {}
            continue
        if raw[0] in " \t" or ":" not in raw:
            continue
        key, value = raw.split(":", 1)
        current[key.strip().lower()] = value.strip()
    return packages


def release_sums(path: Path) -> dict[str, str]:
    sums: dict[str, str] = {}
    for line in path.read_text(encoding="utf-8").splitlines():
        parts = line.split()
        if len(parts) == 2 and len(parts[0]) == 64:
            sums[parts[1].lstrip("*")] = parts[0]
    return sums


def load_apt(base: str, local: Path | None, rel: str) -> bytes:
    if local is not None:
        path = local / rel
        try:
            return path.read_bytes()
        except OSError as exc:
            raise RuntimeError(f"{path}: {exc}") from exc
    return fetch(f"{base}/{rel}")


def verify_once(
    base: str,
    local: Path | None,
    expected_version: str,
    keyring: Path,
    sums: dict[str, str],
    work: Path,
) -> str:
    in_release = load_apt(base, local, "dists/stable/InRelease")
    release = load_apt(base, local, "dists/stable/Release")
    release_gpg = load_apt(base, local, "dists/stable/Release.gpg")
    release_text = verify_signed_release(keyring, work, in_release, release, release_gpg)
    check_valid_until(release_text)
    hashes = release_hashes(release_text)
    packages_path = "main/binary-amd64/Packages"
    packages_gz_path = "main/binary-amd64/Packages.gz"
    for rel in (packages_path, packages_gz_path):
        if rel not in hashes:
            raise RuntimeError(f"Release does not list {rel}")
        expected_sha, expected_size = hashes[rel]
        data = load_apt(base, local, f"dists/stable/{rel}")
        if len(data) != expected_size or sha256_bytes(data) != expected_sha:
            raise RuntimeError(f"index {rel} does not match signed Release")
    packages_text = load_apt(base, local, f"dists/stable/{packages_path}").decode("utf-8")
    candidates = [
        stanza
        for stanza in parse_packages(packages_text)
        if stanza.get("package") == "voice-deck" and stanza.get("architecture") == "amd64"
    ]
    if len(candidates) != 1:
        raise RuntimeError(
            f"expected exactly one voice-deck amd64 candidate, found {len(candidates)}"
        )
    candidate = candidates[0]
    version = candidate.get("version", "")
    if version != expected_version:
        raise RuntimeError(
            f"public APT candidate version {version!r} != expected {expected_version!r}"
        )
    filename = candidate.get("filename")
    package_sha = candidate.get("sha256")
    if not filename or not package_sha:
        raise RuntimeError("candidate stanza has no Filename/SHA256")
    if sums:
        base_name = filename.rsplit("/", 1)[-1]
        if base_name not in sums:
            raise RuntimeError(f"{base_name} is not listed in the release SHA256SUMS")
        if sums[base_name] != package_sha:
            raise RuntimeError(
                f"public APT SHA256 for {base_name} differs from release SHA256SUMS"
            )
    deb = load_apt(base, local, filename)
    if sha256_bytes(deb) != package_sha:
        raise RuntimeError(f"downloaded {filename} SHA256 differs from Packages index")
    return f"{expected_version} {filename} {package_sha}"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--base-url")
    parser.add_argument("--local-dir", type=Path)
    parser.add_argument("--expected-tag", required=True)
    parser.add_argument("--keyring", required=True, type=Path)
    parser.add_argument("--release-sums", type=Path)
    parser.add_argument("--attempts", type=int, default=12)
    parser.add_argument("--delay", type=float, default=20.0)
    args = parser.parse_args()
    if bool(args.base_url) == bool(args.local_dir):
        fail("pass exactly one of --base-url or --local-dir")

    base = (args.base_url or "").rstrip("/") + "/apt" if args.base_url else ""
    expected_version = (
        args.expected_tag[1:] if args.expected_tag.startswith("v") else args.expected_tag
    )
    if not expected_version:
        fail("empty expected tag")
    sums = release_sums(args.release_sums) if args.release_sums else {}
    work = Path(tempfile.mkdtemp(prefix="vd-apt-verify-"))
    last_error = "no attempt made"
    try:
        for attempt in range(1, max(1, args.attempts) + 1):
            try:
                result = verify_once(
                    base, args.local_dir, expected_version, args.keyring, sums, work
                )
                print(f"verify-apt-pages: OK {result}")
                return 0
            except (RuntimeError, OSError, ValueError) as exc:
                last_error = str(exc)
                print(
                    f"verify-apt-pages: attempt {attempt}/{args.attempts} failed: {last_error}",
                    file=sys.stderr,
                )
                if attempt < args.attempts:
                    time.sleep(args.delay)
        fail(
            f"{'staged' if args.local_dir else 'public'} APT did not match "
            f"{args.expected_tag} after {args.attempts} attempts: {last_error}"
        )
    finally:
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    raise SystemExit(main())
