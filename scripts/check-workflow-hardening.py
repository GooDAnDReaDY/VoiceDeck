#!/usr/bin/env python3
"""Fail-closed checks on how GitHub Actions workflows handle credentials and tools.

Run from the repository root:
    python3 scripts/check-workflow-hardening.py [--root PATH]

For every file in .github/workflows:
- an `actions/checkout` step sets `persist-credentials: false` as a direct
  child of its `with:` input, so the repository token is not left in the
  local git configuration for a later step to read; a job that pushes
  passes an explicit token instead;
- a `taiki-e/install-action` step pins every tool with `tool@version`;
- every action is pinned to a 40-character commit SHA (a local `./path`
  action has nothing to pin).

The scan is line based on purpose: the CI image must not need a YAML module.
"""

from __future__ import annotations

import argparse
import pathlib
import re
import sys

SHA = re.compile(r"@[0-9a-f]{40}(?:\s|$)")
USES = re.compile(r"^(\s*)(- )?uses:\s*(\S+)")
INSTALLER = "taiki-e/install-action@"
FLAG = re.compile(r"^\s*persist-credentials:\s*false\s*(?:#.*)?$")
ANY_FLAG = re.compile(r"^\s*persist-credentials:\s*(\S+)")
TOOL_LINE = re.compile(r"^\s*tool:\s*(.+?)\s*(?:#.*)?$")


class Problem(Exception):
    pass


def indent_of(line: str) -> int:
    return len(line) - len(line.lstrip(" "))


def steps(lines: list[str]):
    """Yield (number, action, block, key_indent) for every `uses:` line.

    The block holds the lines that belong to the same step: everything that is
    indented at least as far as the `uses` key, up to the next list item or
    key of the parent level.
    """
    for number, line in enumerate(lines, 1):
        match = USES.match(line)
        if not match:
            continue
        key_indent = len(match.group(1)) + (2 if match.group(2) else 0)
        block = []
        for follow in lines[number:]:
            stripped = follow.strip()
            if stripped and not stripped.startswith("#") and indent_of(follow) < key_indent:
                break
            block.append(follow)
        yield number, match.group(3), block, key_indent


def with_children(block: list[str], key_indent: int) -> list[str]:
    """Lines of the step's `with:` map: only direct children of `with`.

    A `persist-credentials: false` under `env:` or anywhere else does not
    configure the checkout input and must not count.
    """
    children: list[str] = []
    in_with = False
    with_indent = 0
    for line in block:
        stripped = line.strip()
        if not stripped or stripped.startswith("#"):
            continue
        indent = indent_of(line)
        if not in_with:
            if indent == key_indent and re.match(r"^\s*with:\s*(#.*)?$", line):
                in_with = True
                with_indent = indent
            continue
        if indent <= with_indent:
            in_with = False
            if indent == key_indent and re.match(r"^\s*with:\s*(#.*)?$", line):
                in_with = True
                with_indent = indent
            continue
        children.append(line)
    return children


def check_workflow(path: pathlib.Path) -> tuple[int, int]:
    """Return (checkout count, pinned tool count); raise on the first problem."""
    text = path.read_text(encoding="utf-8")
    if "\t" in text:
        raise Problem(f"{path.name}: tabs are not valid YAML indentation")
    lines = text.split("\n")
    checkouts = tools = 0
    for number, action, block, key_indent in steps(lines):
        where = f"{path.name}:{number}"
        if not action.startswith("./"):
            if not SHA.search(action):
                raise Problem(f"{where}: action is not pinned to a commit SHA: {action}")
            if "@" not in action or action.count("@") != 1:
                raise Problem(f"{where}: cannot read the action reference: {action}")
        if action.startswith("actions/checkout@"):
            checkouts += 1
            inputs = with_children(block, key_indent)
            flags = [ANY_FLAG.match(b).group(1).lower() for b in inputs if ANY_FLAG.match(b)]
            if flags != ["false"]:
                raise Problem(
                    f"{where}: actions/checkout must set `persist-credentials: false` "
                    f"(found {flags or 'nothing'}); a job that pushes passes an explicit token"
                )
        if action.startswith(INSTALLER):
            values = [TOOL_LINE.match(b) for b in block]
            listed = [m.group(1) for m in values if m]
            if not listed:
                raise Problem(f"{where}: {INSTALLER}step has no `tool:` input")
            names = [name for value in listed for name in re.split(r"[,\s]+", value) if name]
            unpinned = [n for n in names if not re.fullmatch(r"[\w.+-]+@\d[\w.+-]*", n)]
            if unpinned:
                raise Problem(f"{where}: tool is not pinned to a version: {', '.join(unpinned)}")
            tools += len(names)
    return checkouts, tools


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--root", default=str(pathlib.Path(__file__).resolve().parents[1]))
    args = parser.parse_args()
    folder = pathlib.Path(args.root) / ".github" / "workflows"
    files = sorted(p for p in folder.iterdir() if p.suffix in (".yml", ".yaml"))
    if not files:
        print("workflow-hardening: no workflows found", file=sys.stderr)
        return 1
    totals = [0, 0]
    try:
        for path in files:
            checkouts, tools = check_workflow(path)
            totals[0] += checkouts
            totals[1] += tools
    except Problem as exc:
        print(f"workflow-hardening: {exc}", file=sys.stderr)
        return 1
    print(f"workflow-hardening: ok ({len(files)} workflows, {totals[0]} checkouts, {totals[1]} pinned tools)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
