#!/usr/bin/env python3
"""Stage 1 scaffold: run raw and E2E VoiceDeck ASR profiles over audio.

Both profiles are needed for training pairs: raw CTC/RNN-T (no punctuation)
and E2E punctuated (GigaAM v4, GigaAM-Dev, Whisper, Parakeet). The output
JSONL records audio path, model profile and raw transcript for align_labels.
"""
from __future__ import annotations

import argparse


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--manifest", required=True, help="audio manifest JSONL")
    parser.add_argument("--model", required=True, help="GGUF model path")
    parser.add_argument("--profile", choices=["raw", "e2e"], required=True)
    parser.add_argument("--out", required=True)
    parser.add_argument("--voicedeck", default="voicedeck")
    args = parser.parse_args()
    raise SystemExit(
        "Stage 0 scaffold: transcribe_asr.py uses voicedeck --worker "
        f"(model={args.model}, profile={args.profile}, manifest={args.manifest}, "
        f"out={args.out}, exe={args.voicedeck}); implemented in Stage 1."
    )


if __name__ == "__main__":
    raise SystemExit(main())
