#!/usr/bin/env python3
"""Check built Linux component artifacts against the pins in runtime_packages.rs.

Usage:
    python3 scripts/check-component-pins.py <artifacts-dir> [os]

The workflow uploads immutable content-addressed files named
`<package>__<file>__<sha256>`; the Rust table holds the size and SHA-256 that
the app verifies after download. A drift means the published asset would be
rejected by every client, so CI fails loudly.
"""
from __future__ import annotations

import hashlib
import re
import sys
from pathlib import Path

ARTIFACTS = {
    "linux": {
        "mt-worker__translate-worker": "MT_WORKER_FILES",
        "vulkan-backend__libggml-vulkan.so": "VULKAN_BACKEND_FILES",
    },
    "macos": {
        "mt-worker__translate-worker-macos": "MT_WORKER_FILES",
    },
}


def pins(source: str, const: str, os_name: str) -> tuple[int, str]:
    pattern = re.compile(
        rf'#\[cfg\(target_os = "{os_name}"\)\]\s*'
        rf"const\s+{const}\s*:[^=]*=\s*&\s*\[FileSpec\s*\{{(.*?)\}}\];",
        re.S,
    )
    match = pattern.search(source)
    if not match:
        raise SystemExit(f"pin table {const} for {os_name} not found in runtime_packages.rs")
    body = match.group(1)
    size = re.search(r"size:\s*([0-9_]+)", body)
    sha = re.search(r'sha256:\s*"([0-9a-f]{64})"', body)
    if not size or not sha:
        raise SystemExit(f"pin table {const} for {os_name} has no size/sha256")
    return int(size.group(1).replace("_", "")), sha.group(1)


def main() -> int:
    if len(sys.argv) not in (2, 3):
        raise SystemExit(__doc__)
    artifacts = Path(sys.argv[1])
    os_name = sys.argv[2] if len(sys.argv) == 3 else "linux"
    if os_name not in ARTIFACTS:
        raise SystemExit(f"unknown os {os_name}; expected one of {sorted(ARTIFACTS)}")
    rust = (Path(__file__).resolve().parent.parent / "src-tauri/src/runtime_packages.rs").read_text(
        encoding="utf-8"
    )
    expected_files = {
        name: pins(rust, const, os_name) for name, const in ARTIFACTS[os_name].items()
    }
    failed = False
    for name, (size, sha) in expected_files.items():
        artifact_name = f"{name}__{sha}"
        path = artifacts / artifact_name
        if not path.is_file():
            print(f"MISSING {artifact_name}")
            failed = True
            continue
        actual_size = path.stat().st_size
        actual_sha = hashlib.sha256(path.read_bytes()).hexdigest()
        ok = actual_size == size and actual_sha == sha
        print(
            f"{'OK ' if ok else 'BAD'} {artifact_name}: size {actual_size} (pin {size}), sha {actual_sha} (pin {sha})"
        )
        failed |= not ok
    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main())
