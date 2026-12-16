#!/usr/bin/env python3
"""Stage 0 scaffold for cleanup evaluation metrics.

Planned metrics on the fixed benchmark_v1 and safety slices: deletion F0.5 per
risk tier, punctuation F1 (incl. ? ! : —), exact-match, ITN anti-patterns,
idempotency >=99%, do-no-harm false-edit rate, chunk-boundary quality and
protected-span preservation (incl. GigaAM-Dev).
"""
from __future__ import annotations

import argparse


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--predictions", required=True, help="predicted JSONL")
    parser.add_argument("--benchmark", required=True, help="benchmark_v1.jsonl")
    parser.add_argument("--out", required=True)
    args = parser.parse_args()
    raise SystemExit(
        "Stage 0 scaffold: evaluate.py metrics are defined in the cleanup plan; "
        f"scoring is implemented in Stage 1/3 (predictions={args.predictions}, "
        f"benchmark={args.benchmark}, out={args.out})."
    )


if __name__ == "__main__":
    raise SystemExit(main())
