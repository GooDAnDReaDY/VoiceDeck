#!/usr/bin/env python3
"""Stage 1 scaffold: align raw ASR text to the clean target and emit labels.

Uses the atomization and label definitions from schema.py: deletion risk tiers
(KEEP, FILLER_VOCAL, REPEAT, FILLER_DISCOURSE, B/I-REPAIR), punctuation after
an atom and a keep/capitalize/lower/upper case label.
"""
from __future__ import annotations

import argparse


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--pairs", required=True, help="raw/target pairs JSONL")
    parser.add_argument("--out", required=True, help="labeled atoms JSONL")
    args = parser.parse_args()
    raise SystemExit(
        "Stage 0 scaffold: align_labels.py schema is in schema.py; alignment "
        f"is implemented in Stage 1 (pairs={args.pairs}, out={args.out})."
    )


if __name__ == "__main__":
    raise SystemExit(main())
