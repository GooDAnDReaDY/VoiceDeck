#!/usr/bin/env python3
"""Create a Tauri v2 updater manifest from release artifacts.

Usage:
  make-latest-json.py --version 0.2.0 --tag v0.2.0 --output latest.json \
      --platform windows-x86_64=VoiceDeck_0.2.0_x64-setup.exe=.../setup.exe.sig \
      --platform linux-x86_64=VoiceDeck_0.2.0_amd64.AppImage=.../AppImage.sig

The signature file contents are embedded verbatim. Every artifact URL points
at the GitHub Release asset for the tag.
"""
from __future__ import annotations

import argparse
import datetime as dt
import json
import pathlib
import sys

REPO = "https://github.com/GooDAnDReaDY/VoiceDeck"


def parse_platform(value: str) -> tuple[str, str, str]:
    try:
        key, asset, signature = value.split("=", 2)
    except ValueError as exc:
        raise argparse.ArgumentTypeError(
            "expected platform=asset=signature-file"
        ) from exc
    if not key or not asset or not signature:
        raise argparse.ArgumentTypeError("platform, asset and signature are required")
    return key, asset, signature


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--version", required=True)
    parser.add_argument("--tag", required=True)
    parser.add_argument("--output", required=True)
    parser.add_argument("--notes", default="")
    parser.add_argument(
        "--platform",
        action="append",
        default=[],
        type=parse_platform,
        metavar="PLATFORM=ASSET=SIGNATURE_FILE",
    )
    args = parser.parse_args()

    platforms: dict[str, dict[str, str]] = {}
    for key, asset, signature_path in args.platform:
        signature = pathlib.Path(signature_path).read_text(encoding="utf-8").strip()
        if not signature:
            print(f"empty signature: {signature_path}", file=sys.stderr)
            return 1
        platforms[key] = {
            "signature": signature,
            "url": f"{REPO}/releases/download/{args.tag}/{asset}",
        }

    if not platforms:
        print("no platforms supplied", file=sys.stderr)
        return 1

    manifest = {
        "version": args.version,
        "notes": args.notes,
        "pub_date": dt.datetime.now(dt.timezone.utc)
        .replace(microsecond=0)
        .isoformat()
        .replace("+00:00", "Z"),
        "platforms": platforms,
    }
    pathlib.Path(args.output).write_text(
        json.dumps(manifest, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
