#!/usr/bin/env python3
"""Turn FLEURS ASR output into raw/target pairs for the label aligner."""
import json
from pathlib import Path

root = Path("/home/vadim/vd-data-en")
for split in ("train", "dev", "test"):
    source = root / "asr" / f"{split}.jsonl"
    out = root / "pairs" / f"{split}.jsonl"
    out.parent.mkdir(parents=True, exist_ok=True)
    kept = 0
    with source.open(encoding="utf-8") as handle, out.open("w", encoding="utf-8") as sink:
        for line in handle:
            row = json.loads(line)
            raw = str(row.get("hypothesis") or "").strip()
            target = str(row.get("reference") or "").strip()
            if not raw or not target:
                continue
            sink.write(
                json.dumps(
                    {
                        "id": row.get("id"),
                        "language": "en",
                        "source": "fleurs-en",
                        "split": split,
                        "raw_text": raw,
                        "target_text": target,
                    },
                    ensure_ascii=False,
                )
                + "\n"
            )
            kept += 1
    print(f"{split}: {kept} pairs -> {out}")
