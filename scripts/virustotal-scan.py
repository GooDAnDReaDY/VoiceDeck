#!/usr/bin/env python3
"""VirusTotal release-asset scan helper (API v3, free-tier friendly).

Used by .github/workflows/virustotal.yml. Files already known to VirusTotal
are looked up by SHA-256 (no re-upload); unknown files are uploaded once.
The free API allows about 4 requests per minute, so calls are spaced out.

Subcommands:
  scan   --dir vt --output-github
  report --analysis "vt/file=https://..."
  notes  --analysis "vt/file=https://..." --input body.md --output notes.md
"""

import argparse
import glob
import hashlib
import json
import os
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
import uuid

API = "https://www.virustotal.com/api/v3"
SMALL_UPLOAD_LIMIT = 32 << 20


def vt_call(url: str, key: str, data=None, headers=None, delay: int = 0):
    if delay:
        time.sleep(delay)
    request = urllib.request.Request(
        url, data=data, headers={"x-apikey": key, **(headers or {})}
    )
    try:
        with urllib.request.urlopen(request, timeout=600) as response:
            return response.status, json.load(response)
    except urllib.error.HTTPError as error:
        return error.code, None
    except (OSError, ValueError) as error:
        print(f"VirusTotal request failed: {error}", file=sys.stderr)
        return 0, None


def sha256_file(path: str) -> str:
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def upload_file(path: str, key: str, delay: int):
    size = os.path.getsize(path)
    url = f"{API}/files"
    if size > SMALL_UPLOAD_LIMIT:
        code, payload = vt_call(f"{API}/files/upload_url", key, delay=delay)
        if code != 200 or not payload:
            return code, None
        url = payload["data"]
        parsed = urllib.parse.urlparse(url)
        if (
            parsed.scheme != "https"
            or not parsed.hostname
            or not (
                parsed.hostname == "virustotal.com"
                or parsed.hostname.endswith(".virustotal.com")
            )
        ):
            print(f"unexpected VirusTotal upload URL: {url}", file=sys.stderr)
            return 0, None
    boundary = uuid.uuid4().hex
    head = (
        f"--{boundary}\r\n"
        f'Content-Disposition: form-data; name="file"; filename="{os.path.basename(path)}"\r\n'
        f"Content-Type: application/octet-stream\r\n\r\n"
    ).encode()
    with open(path, "rb") as handle:
        body = head + handle.read() + f"\r\n--{boundary}--\r\n".encode()
    return vt_call(
        url,
        key,
        body,
        {"Content-Type": f"multipart/form-data; boundary={boundary}"},
        delay=delay,
    )


def scan_directory(directory: str, key: str, delay: int) -> list[tuple[str, str]]:
    links: list[tuple[str, str]] = []
    paths = sorted(
        path for path in glob.glob(os.path.join(directory, "*")) if os.path.isfile(path)
    )
    for path in paths:
        digest = sha256_file(path)
        code, _ = vt_call(f"{API}/files/{digest}", key, delay=delay)
        if code == 200:
            links.append(
                (path, f"https://www.virustotal.com/gui/file/{digest}/detection")
            )
            print(f"{os.path.basename(path)}: already known", file=sys.stderr)
            continue
        code, payload = upload_file(path, key, delay)
        if code == 200 and payload:
            analysis_id = payload["data"]["id"]
            links.append(
                (
                    path,
                    f"https://www.virustotal.com/gui/file-analysis/{analysis_id}/detection",
                )
            )
            print(f"{os.path.basename(path)}: uploaded", file=sys.stderr)
        elif code == 409:
            links.append(
                (path, f"https://www.virustotal.com/gui/file/{digest}/detection")
            )
            print(f"{os.path.basename(path)}: upload already pending", file=sys.stderr)
        else:
            print(
                f"{os.path.basename(path)}: VirusTotal answered {code}",
                file=sys.stderr,
            )
    return links


def parse_analysis(value: str) -> list[tuple[str, str]]:
    items: list[tuple[str, str]] = []
    for part in value.split(","):
        if not part:
            continue
        if "=" not in part:
            raise ValueError(f"malformed analysis item: {part!r}")
        path, url = part.split("=", 1)
        items.append((path, url))
    return items


def pick_report_url(items: list[tuple[str, str]]) -> str:
    if not items:
        return ""
    for path, url in sorted(items):
        if path.endswith("_x64-setup.exe"):
            return url
    return sorted(items)[0][1]


def render_notes(body: str, items: list[tuple[str, str]]) -> str:
    base = body.split("<!-- virustotal -->")[0].rstrip()
    rows = "\n".join(
        f"- [`{os.path.basename(path)}`]({url})" for path, url in sorted(items)
    )
    section = "<!-- virustotal -->\n\n**VirusTotal scans**\n\n" + rows + "\n"
    return (base + "\n\n" if base else "") + section


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)

    scan = sub.add_parser("scan", help="scan all files in a directory")
    scan.add_argument("--dir", required=True)
    scan.add_argument("--delay", type=int, default=16, help="seconds between calls")
    scan.add_argument("--output-github", action="store_true")

    report = sub.add_parser("report", help="pick the deployment report URL")
    report.add_argument("--analysis", required=True)

    notes = sub.add_parser("notes", help="write release notes with scan links")
    notes.add_argument("--analysis", required=True)
    notes.add_argument("--input", required=True)
    notes.add_argument("--output", required=True)

    args = parser.parse_args()
    if args.command == "scan":
        key = os.environ.get("VT_API_KEY", "")
        if not key:
            print("VT_API_KEY is not set", file=sys.stderr)
            return 1
        links = scan_directory(args.dir, key, args.delay)
        value = ",".join(f"{path}={url}" for path, url in links)
        if args.output_github:
            print(f"analysis={value}")
        else:
            print(value)
        return 0 if links else 1
    if args.command == "report":
        print(f"url={pick_report_url(parse_analysis(args.analysis))}")
        return 0
    if args.command == "notes":
        items = parse_analysis(args.analysis)
        with open(args.input, encoding="utf-8") as handle:
            body = handle.read()
        with open(args.output, "w", encoding="utf-8") as handle:
            handle.write(render_notes(body, items))
        return 0
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
