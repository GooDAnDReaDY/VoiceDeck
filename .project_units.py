#!/usr/bin/env python3
"""Project the reference punctuation and case onto the ASR words.

FLEURS references differ from our ASR output in word choice, so the label
aligner drops most rows as unreconstructable. Projecting at the aligner's own
unit level keeps every clip: the words stay the ASR's, only the punctuation and
capitalisation come from the reference, which is exactly what the cleanup
model has to learn.
"""
import difflib
import json
import sys
from pathlib import Path

sys.path.insert(0, "/mnt/external/Project/DONE/voicedeck/training/cleanup")
import align_labels  # noqa: E402

ROOT = Path("/home/vadim/vd-data-en")


def norm(text):
    return text.lower().replace("ё", "е")


def gaps(text, units):
    """Punctuation mark after every unit, read the way the aligner reads it."""
    marks = []
    for index, unit in enumerate(units):
        end = unit["end"]
        next_start = units[index + 1]["start"] if index + 1 < len(units) else len(text)
        marks.append(align_labels._gap_punct(text, end, next_start))
    return marks


def project(raw, reference):
    raw_units = align_labels.extract_units(raw)
    ref_units = align_labels.extract_units(reference)
    ref_marks = gaps(reference, ref_units)
    projected = [
        {"word": unit["text"], "mark": "none", "capital": unit["text"][:1].isupper()}
        for unit in raw_units
    ]
    matcher = difflib.SequenceMatcher(
        None,
        [norm(unit["text"]) for unit in raw_units],
        [norm(unit["text"]) for unit in ref_units],
        autojunk=False,
    )
    for block in matcher.get_matching_blocks():
        for offset in range(block.size):
            target = projected[block.a + offset]
            source = ref_units[block.b + offset]
            target["mark"] = ref_marks[block.b + offset]
            target["capital"] = source["text"][:1].isupper()
            if len(source["text"]) > 1 and source["text"].isupper():
                target["word"] = target["word"].upper()
    parts = []
    for unit in projected:
        word = unit["word"]
        if unit["capital"] and word:
            word = word[:1].upper() + word[1:]
        parts.append(word + ("" if unit["mark"] == "none" else unit["mark"]))
    return " ".join(parts)


def main():
    for split in ("train", "dev", "test"):
        source = ROOT / "asr" / f"{split}.jsonl"
        out = ROOT / "pairs-unit" / f"{split}.jsonl"
        out.parent.mkdir(parents=True, exist_ok=True)
        kept = 0
        with source.open(encoding="utf-8") as handle, out.open("w", encoding="utf-8") as sink:
            for line in handle:
                row = json.loads(line)
                raw = str(row.get("hypothesis") or "").strip()
                reference = str(row.get("reference") or "").strip()
                if not raw or not reference:
                    continue
                target = project(raw, reference)
                if not target:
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
        print(f"{split}: {kept} projected pairs -> {out}")


if __name__ == "__main__":
    main()
