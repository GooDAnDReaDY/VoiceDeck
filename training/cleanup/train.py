#!/usr/bin/env python3
"""Stage 2 scaffold: train the token-classification cleanup model.

Planned: encoder + delete/punct_after/case heads, class weighting or focal loss
for rare punctuation and filler labels, validation by F0.5 on delete tiers,
early stopping, temperature scaling and threshold tuning.
"""
from __future__ import annotations

import argparse


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--train", required=True)
    parser.add_argument("--val", required=True)
    parser.add_argument("--base", required=True, help="candidate backbone id/path")
    parser.add_argument("--out", required=True)
    args = parser.parse_args()
    raise SystemExit(
        "Stage 0 scaffold: train.py is implemented in Stage 2 after the Standard RU "
        f"candidate CPU/GPU benchmark (base={args.base}, out={args.out})."
    )


if __name__ == "__main__":
    raise SystemExit(main())
