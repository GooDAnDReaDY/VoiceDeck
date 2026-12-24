#!/usr/bin/env bash
# Transcribe the FLEURS English splits through our own worker so the cleanup
# model can learn from real ASR output.
set -euo pipefail
ROOT=/home/vadim/vd-data-en
VD=/mnt/external/Project/DONE/voicedeck/.worktrees/release-029/src-tauri/target/release/voicedeck
cd /mnt/external/Project/DONE/voicedeck
for split in train dev test; do
  python3 training/cleanup/transcribe_asr.py \
    --manifest "$ROOT/fleurs/$split.jsonl" \
    --out "$ROOT/asr/$split.jsonl" \
    --model "$ROOT/models/gigaam-v4-e2e-rnnt-Q5_K_M.gguf" \
    --voicedeck "$VD" \
    --profile e2e --backend auto
done
wc -l "$ROOT"/asr/*.jsonl
echo ASR_EN_DONE
