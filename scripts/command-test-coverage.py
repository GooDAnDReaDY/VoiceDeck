#!/usr/bin/env python3
"""Report which registered Tauri commands have no test at all (#713).

A command counts as covered when it is invoked from the frontend (`src/`, the
e2e mocks included) or named in a Rust test or e2e spec. The script prints the
gaps and exits 0; run it to plan test work, or pass `--fail-on-new` with a
baseline file to keep the list from growing (CI).
"""
from __future__ import annotations

import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]


def registered_commands() -> set[str]:
    lib = (ROOT / "src-tauri" / "src" / "lib.rs").read_text(encoding="utf-8")
    block = lib[lib.index("generate_handler![") :]
    block = block[: block.index("])")]
    names = set()
    for line in block.splitlines():
        name = line.strip().rstrip(",").rsplit("::", 1)[-1]
        if re.fullmatch(r"[a-z_][a-z_0-9]*", name):
            names.add(name)
    return names


INVOKE = re.compile(r'invoke\s*(?:<.*?>\s*)?\(\s*["\']([a-z_0-9]+)["\']', re.S)
DYNAMIC = re.compile(r'(?:run|act)\(\s*[^,]+,\s*["\']([a-z_0-9]+)["\']')


def invoked_in_sources(folder: pathlib.Path, suffix: tuple[str, ...]) -> set[str]:
    used: set[str] = set()
    for path in sorted(folder.rglob("*")):
        if path.suffix not in suffix:
            continue
        text = path.read_text(encoding="utf-8", errors="replace")
        used.update(INVOKE.findall(text))
        used.update(DYNAMIC.findall(text))
    return used


def tested_in_rust() -> set[str]:
    """Commands named inside Rust test code (after `#[cfg(test)]`)."""
    names: set[str] = set()
    for path in sorted((ROOT / "src-tauri").rglob("*.rs")):
        text = path.read_text(encoding="utf-8", errors="replace")
        marker = text.find("#[cfg(test)]")
        if marker < 0:
            continue
        for name in re.findall(r'"([a-z_][a-z_0-9]*)"', text[marker:]):
            names.add(name)
    return names


def main() -> int:
    registered = registered_commands()
    called = invoked_in_sources(ROOT / "src", (".ts", ".tsx"))
    called |= invoked_in_sources(ROOT / "e2e", (".ts", ".tsx"))
    called |= invoked_in_sources(ROOT / "demo", (".ts", ".tsx"))
    tested = tested_in_rust()
    covered = registered & (called | tested)
    gaps = sorted(registered - covered)
    print(f"commands: {len(registered)}, covered: {len(covered)}, without any test: {len(gaps)}")
    for name in gaps:
        print(name)
    baseline = ROOT / "scripts" / "command-test-coverage-baseline.txt"
    if "--write-baseline" in sys.argv[1:]:
        baseline.write_text("\n".join(gaps) + "\n", encoding="utf-8")
        print(f"wrote {baseline.relative_to(ROOT)}")
    if "--fail-on-new" in sys.argv[1:] and baseline.is_file():
        known = {
            line.strip()
            for line in baseline.read_text(encoding="utf-8").splitlines()
            if line.strip()
        }
        new = sorted(set(gaps) - known)
        if new:
            print(f"new commands without any test: {', '.join(new)}", file=sys.stderr)
            return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
