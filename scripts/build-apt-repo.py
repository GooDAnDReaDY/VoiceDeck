#!/usr/bin/env python3
"""Build and sign a flat Debian/Ubuntu APT repository from .deb files.

The repository layout is compatible with GitHub Pages:

  <out>/voicedeck.gpg
  <out>/pool/main/<p>/<package>/<file>.deb
  <out>/dists/<suite>/Release
  <out>/dists/<suite>/InRelease
  <out>/dists/<suite>/Release.gpg
  <out>/dists/<suite>/<component>/binary-<arch>/Packages
  <out>/dists/<suite>/<component>/binary-<arch>/Packages.gz

Usage:
  build-apt-repo.py --deb VoiceDeck_0.2.6_amd64.deb --output pages-dist/apt \
    --public-key packaging/apt/voicedeck.gpg --key-id <fingerprint>
"""

import argparse
import datetime
import email.utils
import gzip
import hashlib
import os
import shutil
import subprocess
import sys
from pathlib import Path

# Clients reject an expired repository, and the weeks between releases are
# longer than the old 7-day window, so keep a full year of validity (#658).
VALID_UNTIL_DAYS = 365


def fail(message: str) -> None:
    print(f"build-apt-repo: error: {message}", file=sys.stderr)
    raise SystemExit(1)


def run(args: list[str], **kwargs) -> subprocess.CompletedProcess:
    return subprocess.run(args, check=True, **kwargs)


def valid_until(now: datetime.datetime) -> datetime.datetime:
    return now + datetime.timedelta(days=VALID_UNTIL_DAYS)


def hash_file(path: Path) -> dict[str, str]:
    md5 = hashlib.md5()
    sha1 = hashlib.sha1()
    sha256 = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            md5.update(chunk)
            sha1.update(chunk)
            sha256.update(chunk)
    return {
        "md5": md5.hexdigest(),
        "sha1": sha1.hexdigest(),
        "sha256": sha256.hexdigest(),
        "size": path.stat().st_size,
    }


def control_fields(deb: Path) -> tuple[dict[str, str], str]:
    if shutil.which("dpkg-deb") is None:
        fail("dpkg-deb is required to read .deb control data")
    result = run(
        ["dpkg-deb", "--field", str(deb)],
        capture_output=True,
        text=True,
    ).stdout
    fields: dict[str, str] = {}
    key = None
    for raw in result.splitlines():
        if not raw.strip():
            continue
        if raw[0] in " \t" and key is not None:
            fields[key] += "\n" + raw
            continue
        if ":" not in raw:
            continue
        name, value = raw.split(":", 1)
        key = name.strip().lower()
        fields[key] = value.strip()
    for required in ("package", "version", "architecture", "description"):
        if not fields.get(required):
            fail(f"{deb.name}: missing {required} field in control data")
    return fields, result.strip()


def sign_release(dist_dir: Path, key_id: str) -> None:
    release = dist_dir / "Release"
    in_release = dist_dir / "InRelease"
    release_gpg = dist_dir / "Release.gpg"
    common = [
        "gpg",
        "--batch",
        "--yes",
        "--pinentry-mode",
        "loopback",
        "--local-user",
        key_id,
        "--digest-algo",
        "SHA256",
    ]
    run(common + ["--clearsign", "--output", str(in_release), str(release)])
    run(
        common
        + ["--armor", "--detach-sign", "--output", str(release_gpg), str(release)]
    )


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--deb", action="append", required=True, help=".deb package")
    parser.add_argument("--output", required=True, help="APT root directory")
    parser.add_argument("--origin", default="VoiceDeck")
    parser.add_argument("--label", default="VoiceDeck")
    parser.add_argument("--suite", default="stable")
    parser.add_argument("--codename", default=None)
    parser.add_argument("--component", default="main")
    parser.add_argument("--description", default="VoiceDeck APT repository")
    parser.add_argument("--public-key", help="OpenPGP public key copied to voicedeck.gpg")
    parser.add_argument("--key-id", default=os.environ.get("APT_GPG_KEY_ID"))
    parser.add_argument(
        "--unsigned",
        action="store_true",
        help="skip GPG signing (local layout checks only)",
    )
    args = parser.parse_args()

    if not args.unsigned and not args.key_id:
        fail("--key-id (or APT_GPG_KEY_ID) is required unless --unsigned is passed")
    if args.unsigned and args.key_id:
        fail("--unsigned cannot be combined with --key-id")

    out = Path(args.output)
    dist = out / "dists" / args.suite
    if out.exists():
        shutil.rmtree(out)
    out.mkdir(parents=True)

    packages_by_arch: dict[str, list[str]] = {}
    for deb_arg in args.deb:
        deb = Path(deb_arg)
        if not deb.is_file():
            fail(f"package not found: {deb}")
        fields, stanza = control_fields(deb)
        package = fields["package"].lower()
        arch = fields["architecture"]
        if not package or not all(c.isalnum() or c in "+-." for c in package):
            fail(f"{deb.name}: invalid package name {package!r}")
        pool_dir = out / "pool" / args.component / package[0] / package
        pool_dir.mkdir(parents=True, exist_ok=True)
        target = pool_dir / deb.name
        shutil.copy2(deb, target)
        hashes = hash_file(target)
        rel_path = target.relative_to(out).as_posix()
        entry = "\n".join(
            [
                stanza,
                f"Filename: {rel_path}",
                f"Size: {hashes['size']}",
                f"MD5sum: {hashes['md5']}",
                f"SHA1: {hashes['sha1']}",
                f"SHA256: {hashes['sha256']}",
                "",
            ]
        )
        packages_by_arch.setdefault(arch, []).append(entry)

    release_files: list[tuple[str, Path, dict[str, str | int]]] = []
    for arch, entries in sorted(packages_by_arch.items()):
        binary_dir = dist / args.component / f"binary-{arch}"
        binary_dir.mkdir(parents=True, exist_ok=True)
        packages_path = binary_dir / "Packages"
        packages_text = "\n".join(entries)
        packages_path.write_text(packages_text, encoding="utf-8")
        packages_gz = binary_dir / "Packages.gz"
        with packages_path.open("rb") as source, packages_gz.open("wb") as raw:
            with gzip.GzipFile(
                filename="", mode="wb", fileobj=raw, mtime=0, compresslevel=9
            ) as gz:
                shutil.copyfileobj(source, gz)
        for path in (packages_path, packages_gz):
            rel = path.relative_to(dist).as_posix()
            release_files.append((rel, path, hash_file(path)))

    architectures = " ".join(sorted(packages_by_arch))
    now = datetime.datetime.now(datetime.timezone.utc)
    lines = [
        f"Origin: {args.origin}",
        f"Label: {args.label}",
        f"Suite: {args.suite}",
        f"Codename: {args.codename or args.suite}",
        f"Date: {email.utils.format_datetime(now, usegmt=True)}",
        f"Valid-Until: {email.utils.format_datetime(valid_until(now), usegmt=True)}",
        f"Architectures: {architectures}",
        f"Components: {args.component}",
        f"Description: {args.description}",
    ]
    for title, key in (("MD5Sum", "md5"), ("SHA1", "sha1"), ("SHA256", "sha256")):
        lines.append(f"{title}:")
        for rel, _path, info in release_files:
            lines.append(f" {info[key]} {info['size']} {rel}")
    release_path = dist / "Release"
    release_path.write_text("\n".join(lines) + "\n", encoding="utf-8")

    if args.public_key:
        key_path = Path(args.public_key)
        if not key_path.is_file():
            fail(f"public key not found: {key_path}")
        shutil.copyfile(key_path, out / "voicedeck.gpg")

    if not args.unsigned:
        sign_release(dist, args.key_id)
        verify = run(
            [
                "gpg",
                "--batch",
                "--verify",
                str(dist / "InRelease"),
            ],
            capture_output=True,
            text=True,
        )
        if verify.returncode != 0:
            fail("InRelease signature verification failed")

    print(
        f"APT repository built: {out} (suite={args.suite}, architectures={architectures}, "
        f"packages={sum(len(v) for v in packages_by_arch.values())}, "
        f"signed={'yes' if not args.unsigned else 'no'})"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
