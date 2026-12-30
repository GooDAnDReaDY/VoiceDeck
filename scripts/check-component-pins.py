#!/usr/bin/env python3
"""Check built Linux component artifacts against the pins in runtime_packages.rs.

Usage:
    python3 scripts/check-component-pins.py <artifacts-dir>

The workflow uploads files named `<package>__<file>`; the Rust table holds the
size and SHA-256 that the app verifies after download. A drift means the
published asset would be rejected by every client, so CI fails loudly.
"""
from __future__ import annotations

import hashlib
import re
import sys
from pathlib import Path


def pins(source: str, const: str) -> tuple[int, str]:
    match = re.search(rf"const\s+{const}\s*:\s*&\[FileSpec\][^=]*=\s*&\s*\[(.*?)\];", source, re.S)
    if not match:
        raise SystemExit(f"pin table {const} not found in runtime_packages.rs")
    body = match.group(1)
    size = re.search(r"size:\s*([0-9_]+)", body)
    sha = re.search(r'sha256:\s*"([0-9a-f]{64})"', body)
    if not size or not sha:
        raise SystemExit(f"pin table {const} has no size/sha256")
    return int(size.group(1).replace("_", "")), sha.group(1)


def main() -> int:
    if len(sys.argv) != 2:
        raise SystemExit(__doc__)
    artifacts = Path(sys.argv[1])
    rust = (Path(__file__).resolve().parent.parent / "src-tauri/src/runtime_packages.rs").read_text(
        encoding="utf-8"
    )
    expected_files = {
        "mt-worker__translate-worker": pins(rust, "MT_WORKER_FILES"),
        "vulkan-backend__libggml-vulkan.so": pins(rust, "VULKAN_BACKEND_FILES"),
    }
    failed = False
    for name, (size, sha) in expected_files.items():
        path = artifacts / name
        if not path.is_file():
            print(f"MISSING {name}")
            failed = True
            continue
        actual_size = path.stat().st_size
        actual_sha = hashlib.sha256(path.read_bytes()).hexdigest()
        ok = actual_size == size and actual_sha == sha
        print(
            f"{'OK ' if ok else 'BAD'} {name}: size {actual_size} (pin {size}), sha {actual_sha} (pin {sha})"
        )
        failed |= not ok
    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main())
