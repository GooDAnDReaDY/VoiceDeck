#!/usr/bin/env python3
"""Build English cleanup pairs from the FLEURS references.

The cleanup model only ever receives words: the app strips the ASR text to
words before inference. So the training input can be the reference itself,
lowercased and stripped of punctuation, while the target keeps its marks,
capitalisation and quotes. Words always match, so the label aligner keeps
every row.
"""
import json
import re
import sys
from pathlib import Path

sys.path.insert(0, "/mnt/external/Project/DONE/voicedeck/training/cleanup")
import align_labels  # noqa: E402

ROOT = Path("/home/vadim/vd-data-en")


def words_only(text: str) -> str:
    units = align_labels.extract_units(text)
    return " ".join(unit["text"].lower() for unit in units)


def main():
    for split in ("train", "dev", "test"):
        source = ROOT / "fleurs" / f"{split}.jsonl"
        out = ROOT / "pairs-words" / f"{split}.jsonl"
        out.parent.mkdir(parents=True, exist_ok=True)
        kept = 0
        with source.open(encoding="utf-8") as handle, out.open("w", encoding="utf-8") as sink:
            for line in handle:
                row = json.loads(line)
                reference = str(row.get("reference") or "").strip()
                raw = words_only(reference)
                if len(raw.split()) < 3:
                    continue
                sink.write(
                    json.dumps(
                        {
                            "id": row.get("id"),
                            "language": "en",
                            "source": "fleurs-en",
                            "split": split,
                            "raw_text": raw,
                            "target_text": reference,
                        },
                        ensure_ascii=False,
                    )
                    + "\n"
                )
                kept += 1
        print(f"{split}: {kept} pairs -> {out}")


if __name__ == "__main__":
    main()
