#!/usr/bin/env python3
"""Fetch the fixed FLEURS test subset used by the README STT benchmarks.

FLEURS (Google Few-shot Learning Evaluation of Universal Representations of
Speech) is licensed CC-BY-4.0. Audio stays outside git (`benchmarks/audio/`
is ignored); this script downloads a deterministic prefix of each test
archive from a pinned Hugging Face dataset revision and writes manifests with
relative audio paths. Re-running it produces the same files and manifests.
"""
import argparse
import ipaddress
import json
import socket
import struct
import tarfile
import urllib.parse
import urllib.request
from pathlib import Path

REVISION = "70bb2e84b976b7e960aa89f1c648e09c59f894dd"
DATASET = "google/fleurs"
BASE_PATH = f"/datasets/{DATASET}/resolve/{REVISION}/data/"
ALLOWED_HOSTS = ("huggingface.co", "hf.co")
# Some hosts route HTTPS through a local proxy that hands out RFC 2544
# benchmark-range fake IPs (198.18.0.0/15). The hostname allowlist and HTTPS
# still bound the request; only that proxy range is accepted outside global IPs.
PROXY_FAKE_IP_RANGE = ipaddress.ip_network("198.18.0.0/15")
LANGUAGES = [
    ("ru", "ru_ru"),
    ("en", "en_us"),
    ("uk", "uk_ua"),
]


def validate_url(url, initial):
    """Allow only HTTPS Hugging Face URLs whose DNS answers are public IPs."""
    parts = urllib.parse.urlsplit(url)
    if parts.scheme != "https" or parts.username or parts.password:
        raise ValueError(f"unsafe URL: {url}")
    host = (parts.hostname or "").lower()
    allowed = host in ALLOWED_HOSTS or any(
        host.endswith("." + suffix) for suffix in ALLOWED_HOSTS
    )
    if not allowed:
        raise ValueError(f"host not allowed: {host}")
    if (parts.port or 443) != 443:
        raise ValueError(f"port not allowed: {parts.port}")
    if initial:
        if host != "huggingface.co" or not parts.path.startswith(BASE_PATH):
            raise ValueError(f"unexpected dataset URL: {url}")
    for info in socket.getaddrinfo(host, 443, type=socket.SOCK_STREAM):
        address = ipaddress.ip_address(info[4][0].split("%", 1)[0])
        if not (address.is_global or address in PROXY_FAKE_IP_RANGE):
            raise ValueError(f"private/reserved DNS answer for {host}: {address}")
    return url


class SafeRedirectHandler(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        target = urllib.parse.urljoin(req.full_url, newurl)
        validate_url(target, initial=False)
        return super().redirect_request(req, fp, code, msg, headers, target)


def open_url(url):
    validate_url(url, initial=True)
    opener = urllib.request.build_opener(SafeRedirectHandler())
    request = urllib.request.Request(url, headers={"User-Agent": "VoiceDeckBenchmark/1.0"})
    return opener.open(request, timeout=120)


def wav_duration_ms(data):
    if len(data) < 12 or data[:4] != b"RIFF" or data[8:12] != b"WAVE":
        raise ValueError("not a RIFF/WAVE file")
    channels = rate = bits = None
    data_size = None
    pos = 12
    while pos + 8 <= len(data):
        chunk_id = data[pos : pos + 4]
        size = struct.unpack_from("<I", data, pos + 4)[0]
        if chunk_id == b"fmt " and pos + 8 + 16 <= len(data):
            _tag, channels, rate, _byte_rate, _align, bits = struct.unpack_from(
                "<HHIIHH", data, pos + 8
            )
        elif chunk_id == b"data":
            data_size = min(size, len(data) - pos - 8)
        pos += 8 + size + (size & 1)
    if not channels or not rate or not bits or data_size is None:
        raise ValueError("WAV missing fmt/data chunks")
    frames = data_size // (channels * bits // 8)
    return frames * 1000 // rate


def fetch_references(lang_code):
    url = f"https://huggingface.co{BASE_PATH}{lang_code}/test.tsv"
    with open_url(url) as response:
        text = response.read().decode("utf-8")
    references = {}
    for line in text.splitlines():
        columns = line.split("\t")
        if len(columns) < 3:
            continue
        filename = columns[1].strip()
        reference = columns[2].strip()
        if filename and reference:
            references[filename] = reference
    if not references:
        raise SystemExit(f"no references parsed from {url}")
    return references


def fetch_audio(lang, lang_code, count, audio_root):
    references = fetch_references(lang_code)
    out_dir = audio_root / lang
    out_dir.mkdir(parents=True, exist_ok=True)
    url = f"https://huggingface.co{BASE_PATH}{lang_code}/audio/test.tar.gz"
    rows = []
    with open_url(url) as response:
        with tarfile.open(fileobj=response, mode="r|gz") as archive:
            for member in archive:
                if not member.isfile():
                    continue
                filename = Path(member.name).name
                if filename not in references or not filename.endswith(".wav"):
                    continue
                extracted = archive.extractfile(member)
                if extracted is None:
                    continue
                data = extracted.read()
                destination = out_dir / filename
                destination.write_bytes(data)
                duration_ms = wav_duration_ms(data)
                rows.append(
                    {
                        "id": f"fleurs-{lang}-{len(rows) + 1:03d}",
                        "language": lang,
                        "audio": f"../audio/fleurs/{lang}/{filename}",
                        "reference": references[filename],
                        "duration_ms": duration_ms,
                    }
                )
                if len(rows) >= count:
                    break
    if len(rows) < count:
        raise SystemExit(f"{url}: found only {len(rows)} of {count} samples")
    return rows


def main():
    repo_root = Path(__file__).resolve().parent.parent
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--count", type=int, default=100, help="samples per language")
    parser.add_argument("--audio-root", type=Path, default=repo_root / "benchmarks/audio/fleurs")
    parser.add_argument("--manifest-root", type=Path, default=repo_root / "benchmarks/manifests")
    args = parser.parse_args()
    if args.count <= 0:
        parser.error("--count must be positive")
    args.audio_root.mkdir(parents=True, exist_ok=True)
    args.manifest_root.mkdir(parents=True, exist_ok=True)
    for lang, lang_code in LANGUAGES:
        rows = fetch_audio(lang, lang_code, args.count, args.audio_root)
        manifest = args.manifest_root / f"fleurs-{lang}-{args.count}.jsonl"
        with manifest.open("w", encoding="utf-8", newline="\n") as handle:
            for row in rows:
                handle.write(json.dumps(row, ensure_ascii=False) + "\n")
        print(f"wrote {len(rows)} rows to {manifest}")


if __name__ == "__main__":
    main()
