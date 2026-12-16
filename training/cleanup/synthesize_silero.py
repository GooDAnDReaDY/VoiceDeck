#!/usr/bin/env python3
"""Stage 1 scaffold: synthesize WAV audio through Silero V5 CIS Base (MIT).

Audio and provenance stay private/outside git. Input is the text-scenario
JSONL from generate_texts.py; output is a manifest of generated WAV files plus
voice/model parameters for later ASR transcription.
"""
from __future__ import annotations

import argparse


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--input", required=True, help="scenario JSONL")
    parser.add_argument("--out-dir", required=True)
    parser.add_argument("--voice", default="random")
    parser.add_argument("--limit", type=int)
    args = parser.parse_args()
    raise SystemExit(
        "Stage 0 scaffold: synthesize_silero.py needs the licensed Silero V5 "
        f"CIS Base checkpoint (input={args.input}, out={args.out_dir}, voice={args.voice}, "
        f"limit={args.limit}); implemented in Stage 1."
    )


if __name__ == "__main__":
    raise SystemExit(main())
