#!/usr/bin/env python3
"""Stage 2/3 scaffold: export a trained cleanup model to ONNX int8/int4.

Planned: export + dynamic/static int8 quantization, verify output parity,
report size/latency on CPU and RTX 4070 Ti, keep the <=50 MB Standard target.
"""
from __future__ import annotations

import argparse


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--checkpoint", required=True)
    parser.add_argument("--out", required=True)
    parser.add_argument("--quantize", choices=["int8", "int4", "none"], default="int8")
    args = parser.parse_args()
    raise SystemExit(
        "Stage 0 scaffold: export_onnx.py is implemented after Stage 2 training "
        f"(checkpoint={args.checkpoint}, out={args.out}, quantize={args.quantize})."
    )


if __name__ == "__main__":
    raise SystemExit(main())
