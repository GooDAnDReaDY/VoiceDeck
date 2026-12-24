#!/usr/bin/env python3
"""Drop only the rows whose labels cannot reconstruct, keeping structured ones.

The aligner's reconstruction check is strict: paragraphs, lists and quotes are
rebuilt by the decoder, not by cleanup_from_labels, so those rows fail it by
design while their labels are correct. Real sentences with proper nouns fail
it for a different reason: the case head only learns sentence starts. Keeping
the structured classes and filtering the rest gives clean labels for every
head.
"""
import json
import sys
from pathlib import Path

sys.path.insert(0, "/mnt/external/Project/DONE/voicedeck/.worktrees/release-029/training/cleanup")
import align_labels  # noqa: E402

ROOT = Path("/home/vadim/vd-data-en/pairs-en")
STRUCTURED = {"paragraph", "list", "quote", "filler", "repair"}

for split in ("train", "dev", "test"):
    source = ROOT / f"{split}.jsonl"
    out = ROOT / f"{split}-filtered.jsonl"
    kept = {}
    with source.open(encoding="utf-8") as handle, out.open("w", encoding="utf-8") as sink:
        for line in handle:
            row = json.loads(line)
            kind = row.get("class", "base")
            if kind not in STRUCTURED:
                labels = align_labels.align_pair(row["raw_text"], row["target_text"])
                rebuilt = align_labels.cleanup_from_labels(row["raw_text"], labels)
                if rebuilt.strip() != row["target_text"].strip():
                    continue
            row["language"] = "en"
            sink.write(json.dumps(row, ensure_ascii=False) + "\n")
            kept[kind] = kept.get(kind, 0) + 1
    print(f"{split}: {sum(kept.values())} rows {kept} -> {out}")
