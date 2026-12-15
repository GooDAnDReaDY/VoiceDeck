#!/usr/bin/env python3
"""Update the Homebrew tap formula for a published VoiceDeck release.

Reads the AppImage checksum from SHA256SUMS, renders Formula/voicedeck.rb from
the checked-out template, and writes it to the tap repository through the
GitHub Contents API. Requires HOMEBREW_TAP_TOKEN (a token with repo access to
the tap) and GH_TOKEN (read access to the release).
"""

import argparse
import base64
import json
import os
import pathlib
import re
import sys
import urllib.error
import urllib.request

TEMPLATE = pathlib.Path("packaging/homebrew/Formula/voicedeck.rb")


def fail(message: str) -> None:
    print(f"update-homebrew-tap: {message}", file=sys.stderr)
    raise SystemExit(1)


def api(url: str, token: str, method: str = "GET", payload=None):
    data = json.dumps(payload).encode("utf-8") if payload is not None else None
    request = urllib.request.Request(
        url,
        data=data,
        headers={
            "Authorization": f"Bearer {token}",
            "Accept": "application/vnd.github+json",
            "User-Agent": "voicedeck-homebrew-tap",
            "Content-Type": "application/json",
        },
        method=method,
    )
    try:
        with urllib.request.urlopen(request, timeout=60) as response:
            return response.status, json.load(response)
    except urllib.error.HTTPError as error:
        if error.code == 404:
            return 404, None
        body = error.read().decode("utf-8", "replace")[:300]
        fail(f"GitHub API {method} {url} answered {error.code}: {body}")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tag", required=True)
    parser.add_argument("--checksums", required=True)
    parser.add_argument("--tap", default="GooDAnDReaDY/homebrew-voicedeck")
    args = parser.parse_args()

    tag = args.tag
    if not re.fullmatch(r"v\d+\.\d+\.\d+", tag):
        fail(f"unsupported tag: {tag}")
    version = tag[1:]
    token = os.environ.get("HOMEBREW_TAP_TOKEN", "")
    if not token:
        fail("HOMEBREW_TAP_TOKEN is not set")

    checksum_text = pathlib.Path(args.checksums).read_text(encoding="utf-8")
    asset = f"VoiceDeck_{version}_amd64.AppImage"
    match = re.search(rf"^([0-9a-f]{{64}})\s+{re.escape(asset)}$", checksum_text, re.M)
    if not match:
        fail(f"{asset} is not listed in {args.checksums}")
    sha256 = match.group(1)

    template = TEMPLATE.read_text(encoding="utf-8")
    updated = re.sub(r'version "[^"]+"', f'version "{version}"', template, count=1)
    updated = re.sub(r'sha256 "[0-9a-f]{64}"', f'sha256 "{sha256}"', updated, count=1)
    if f'version "{version}"' not in updated or f'sha256 "{sha256}"' not in updated:
        fail("template does not contain version/sha256 fields")

    path = "Formula/voicedeck.rb"
    status, current = api(
        f"https://api.github.com/repos/{args.tap}/contents/{path}", token
    )
    payload = {
        "message": f"Update voicedeck to {version}",
        "content": base64.b64encode(updated.encode("utf-8")).decode("ascii"),
        "branch": "main",
    }
    if status == 200 and current:
        payload["sha"] = current["sha"]
    status, _ = api(
        f"https://api.github.com/repos/{args.tap}/contents/{path}",
        token,
        method="PUT",
        payload=payload,
    )
    if status not in (200, 201):
        fail(f"unexpected contents API status {status}")
    print(f"homebrew tap updated: {args.tap}/{path} -> {version} ({sha256})")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
