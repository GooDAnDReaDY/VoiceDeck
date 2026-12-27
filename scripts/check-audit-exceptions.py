#!/usr/bin/env python3
"""Audit exceptions must be dated, and the date must not have passed.

Every advisory ignored in `.github/workflows/ci.yml` (`--ignore RUSTSEC-…`)
and in the `[advisories] ignore` list of `deny.toml` has to be declared on a
comment line `audit-exception: RUSTSEC-YYYY-NNNN expires YYYY-MM-DD` in the
same file. The build fails for an exception without a date, for a date that
has passed and for a declaration nothing uses any more, so an ignore cannot
outlive its review.
"""
from __future__ import annotations

import datetime
import pathlib
import re
import sys

WORKFLOW = pathlib.Path(".github/workflows/ci.yml")
DENY = pathlib.Path("deny.toml")
DECLARED = re.compile(r"audit-exception:\s*(RUSTSEC-\d{4}-\d{4})\s+expires\s+(\d{4}-\d{2}-\d{2})")
CLI_IGNORE = re.compile(r"--ignore[=\s]+(RUSTSEC-\d{4}-\d{4})")
TOML_IGNORE = re.compile(r'"(RUSTSEC-\d{4}-\d{4})"')


def advisories_section(text: str) -> str:
    """The `[advisories]` table of deny.toml, up to the next table."""
    match = re.search(r"(?ms)^\[advisories\][^\n]*\n(.*?)(?=^\[|\Z)", text)
    return match.group(1) if match else ""


def ignored_in_deny(text: str) -> list[str]:
    """Advisory ids in the `[advisories] ignore` list; other tables do not count."""
    match = re.search(r"(?m)^\s*ignore\s*=\s*\[([^\]]*)\]", advisories_section(text))
    return TOML_IGNORE.findall(match.group(1)) if match else []


def problems_in(text: str, used: list[str], today: datetime.date, name: str) -> list[str]:
    """What is wrong with the exceptions of one file; empty when all is fine."""
    problems: list[str] = []
    expires_on: dict[str, str] = {}
    for advisory, expires in DECLARED.findall(text):
        if advisory in expires_on:
            problems.append(f"{name}: {advisory} is declared twice")
        expires_on[advisory] = expires
    for advisory in sorted(set(used)):
        expires = expires_on.get(advisory)
        if expires is None:
            problems.append(
                f"{name}: {advisory} is ignored without an "
                f"`audit-exception: … expires YYYY-MM-DD` line"
            )
            continue
        try:
            last_day = datetime.date.fromisoformat(expires)
        except ValueError:
            problems.append(f"{name}: {advisory} has an unreadable expiry date {expires!r}")
            continue
        if today > last_day:
            problems.append(
                f"{name}: the exception for {advisory} expired on {expires}; "
                f"update the dependency or renew the date"
            )
    for advisory in sorted(set(expires_on) - set(used)):
        problems.append(f"{name}: {advisory} is declared but no longer ignored; remove the declaration")
    return problems


def check_workflow(text: str, today: datetime.date) -> list[str]:
    return problems_in(text, CLI_IGNORE.findall(text), today, str(WORKFLOW))


def check_deny(text: str, today: datetime.date) -> list[str]:
    return problems_in(text, ignored_in_deny(text), today, str(DENY))


def main() -> int:
    root = pathlib.Path(__file__).resolve().parents[1]
    today = datetime.date.today()
    problems = [
        *check_workflow((root / WORKFLOW).read_text(encoding="utf-8"), today),
        *check_deny((root / DENY).read_text(encoding="utf-8"), today),
    ]
    for problem in problems:
        print(f"error: {problem}", file=sys.stderr)
    if problems:
        return 1
    print("audit exceptions ok: every ignored advisory is dated and unexpired")
    return 0


if __name__ == "__main__":
    sys.exit(main())
