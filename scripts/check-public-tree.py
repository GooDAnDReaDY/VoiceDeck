#!/usr/bin/env python3
"""Guard for the public repository tree.

The repository is public: nothing that describes the maintainer's machines
belongs in it. The check runs over the tree itself (CI copies it first, the
way a release or a clone would see it) and fails on:

- internal material that must never be published (internal notes, docs,
  the wiki, agent instructions);
- scratch output of test runs;
- stray dot-entries at the root: only the configuration files, the
  workflows and the signing policy live there, and one-off scripts have
  landed there before;
- personal paths and private network addresses in any tracked text file.

The tree is checked the way it is published (a copy without `.git`), which
is what CI hands over. Run it locally over a copy made from `git ls-files`.
"""
from __future__ import annotations

import os
import re
import sys
from pathlib import Path

# Material of the private repository that the public export leaves out.
ABSENT = [
    "AGENTS.md",
    "CLAUDE.md",
    "index.md",
    "docs",
    "openwiki",
    ".planning",
    "test-results",
    "playwright-report",
    ".vd-evidence",
]

# Dot-entries a published checkout has at its root.
ROOT_DOT_ENTRIES = {
    ".coderabbit.yaml",
    ".gitattributes",
    ".gitignore",
    ".gitleaks.toml",
    ".github",
    ".signpath",
}

# Text, not binary, is what leaks: these are matched case-insensitively.
PERSONAL_PATTERNS = [
    re.compile(pattern, re.IGNORECASE)
    for pattern in (
        r"/mnt/external",
        r"/home/vadim",
        r"users[/\\]+vadim",
        r"192\.168\.1\.",
    )
]

SKIP_DIRS = {".git", "node_modules", "target", "dist"}# The guard names what it looks for, so its own source is the one file it
# must not read.
SELF = "scripts/check-public-tree.py"
MAX_BYTES = 4 * 1024 * 1024


def is_text(data: bytes) -> bool:
    return b"\x00" not in data[:8192]


def text_files(root: Path):
    for directory, names, files in os.walk(root):
        names[:] = sorted(name for name in names if name not in SKIP_DIRS)
        for name in sorted(files):
            if name == ".git":
                continue
            yield Path(directory) / name


def problems(root: Path) -> list[str]:
    found: list[str] = []
    for name in ABSENT:
        if (root / name).exists():
            found.append(f"internal material is present: {name}")
    for entry in root.iterdir():
        if (
            entry.name.startswith(".")
            and entry.name not in ROOT_DOT_ENTRIES
            and entry.name != ".git"
        ):
            found.append(f"unexpected dot-entry at the root: {entry.name}")
    for path in text_files(root):
        if path.is_symlink():
            continue
        relative = path.relative_to(root).as_posix()
        if relative == SELF:
            continue
        try:
            if path.stat().st_size > MAX_BYTES:
                continue
            data = path.read_bytes()
        except OSError:
            continue
        if not is_text(data):
            continue
        text = data.decode("utf-8", errors="replace")
        for pattern in PERSONAL_PATTERNS:
            match = pattern.search(text)
            if match:
                line = text.count("\n", 0, match.start()) + 1
                found.append(
                    f"{relative}:{line}: personal path or address {match.group(0)!r}"
                )
    return found


def main() -> int:
    root = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parents[1]
    found = problems(root)
    for item in found:
        print(f"public-tree: {item}")
    if found:
        print(f"public-tree: {len(found)} problem(s)")
        return 1
    print("public-tree: clean")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
