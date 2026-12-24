#!/usr/bin/env python3
"""Build JSONL manifests for the FLEURS English split used by the EN cleanup model."""
import json
import sys
from pathlib import Path

root = Path("/home/vadim/vd-data-en/fleurs")
language = "en"

for split in ("train", "dev", "test"):
    tsv = root / f"{split}.tsv"
    out = root / f"{split}.jsonl"
    count = 0
    with tsv.open(encoding="utf-8") as handle, out.open("w", encoding="utf-8") as sink:
        for line in handle:
            parts = line.rstrip("\n").split("\t")
            if len(parts) < 3:
                continue
            filename, reference = parts[1], parts[2]
            audio = root / split / filename
            if not audio.is_file():
                continue
            row = {
                "id": f"fleurs-en-{split}-{Path(filename).stem}",
                "audio": str(audio),
                "reference": reference.strip(),
                "language": language,
                "source": "fleurs-en",
                "split": split,
            }
            sink.write(json.dumps(row, ensure_ascii=False) + "\n")
            count += 1
    print(f"{split}: {count} rows -> {out}")
