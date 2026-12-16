#!/usr/bin/env python3
"""Optional Stage 1 scaffold: weak labels from open punctuation/case teachers.

Only permissively licensed teachers (e.g. Horizon-Labs Apache-2.0 weak labels)
may be used. Hex CleanupTagger weights are never used or distilled.
"""
from __future__ import annotations

import argparse


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--input", required=True, help="raw texts JSONL")
    parser.add_argument("--out", required=True)
    parser.add_argument("--teacher", required=True)
    args = parser.parse_args()
    raise SystemExit(
        "Stage 0 scaffold: teacher_label.py is optional and runs offline "
        f"(teacher={args.teacher}, input={args.input}, out={args.out}); implemented in Stage 1."
    )


if __name__ == "__main__":
    raise SystemExit(main())
