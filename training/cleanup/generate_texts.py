#!/usr/bin/env python3
"""Stage 1 scaffold: text-scenario generator for cleanup training data.

Will produce (raw_text, target_text, meta) JSONL from clean scenarios with
calibrated vocal fillers, repeats, restarts, numbers/dates/units, protected
spans and RU+EN code-switching. Stage 0 fixes the schema and the benchmark;
this script intentionally refuses to run until Stage 1 calibration lands.
"""
from __future__ import annotations

import argparse


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--language", choices=["ru", "en"], default="ru")
    parser.add_argument("--count", type=int, default=10000)
    parser.add_argument("--seed", type=int, default=20261216)
    parser.add_argument("--out", required=True)
    args = parser.parse_args()
    raise SystemExit(
        "Stage 0 scaffold: generate_texts.py is implemented in Stage 1 after "
        "the live ASR filler micro-profile "
        f"(requested {args.count} {args.language} examples, seed={args.seed}, out={args.out})."
    )


if __name__ == "__main__":
    raise SystemExit(main())
