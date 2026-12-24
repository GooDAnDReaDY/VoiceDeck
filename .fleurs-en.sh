#!/usr/bin/env bash
# Fetch and unpack the FLEURS English audio used to train the English cleanup model.
set -euo pipefail
DEST=/home/vadim/vd-data-en/fleurs
mkdir -p "$DEST"
cd "$DEST"
for split in train dev test; do
  if [ ! -f "$split.tar.gz" ]; then
    curl -sSL --retry 3 -o "$split.tar.gz" \
      "https://huggingface.co/datasets/google/fleurs/resolve/main/data/en_us/audio/$split.tar.gz"
  fi
done
for split in train dev test; do
  if [ ! -d "en_us/$split" ]; then
    tar -xzf "$split.tar.gz"
  fi
done
du -sh "$DEST"
find "$DEST/en_us" -name '*.wav' | wc -l
echo FLEURS_EN_DONE
