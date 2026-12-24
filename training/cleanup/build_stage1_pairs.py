#!/usr/bin/env python3
"""Convert Stage 1 ASR transcript JSONL into cleanup training pairs.

Keeps rows whose clean reference words appear in order inside the raw ASR
hypothesis (only extra fillers/restarts/punctuation/case differ). Rows with
ASR substitutions or missing words are counted and skipped so the cleanup
model is not taught to rewrite content.
"""
from __future__ import annotations

import argparse
import json
from collections import Counter
from pathlib import Path

HERE = Path(__file__).resolve().parent
import sys

if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))

import align_labels as align  # noqa: E402
import schema  # noqa: E402


def checked_path(raw: str, must_exist: bool) -> Path:
    candidate = Path(raw).expanduser()
    if ".." in candidate.parts:
        raise SystemExit("parent-directory traversal is not allowed")
    resolved = candidate.resolve()
    if must_exist and not resolved.is_file():
        raise SystemExit(f"input file not found: {resolved}")
    return resolved


def is_subsequence(needle: list[str], haystack: list[str]) -> bool:
    position = 0
    for item in haystack:
        if position < len(needle) and item == needle[position]:
            position += 1
    return position == len(needle)


def is_cleanable(raw: str, target: str) -> bool:
    units = align.extract_units(raw)
    labels = align.align_pair(raw, target)
    matched: set[int] = set()
    raw_norm = [align.normalize_unit(unit["text"]) for unit in units]
    target_norm = [
        align.normalize_unit(unit["text"]) for unit in align.extract_units(target)
    ]
    position = 0
    for target_unit in target_norm:
        while position < len(raw_norm) and raw_norm[position] != target_unit:
            position += 1
        if position >= len(raw_norm):
            return False
        matched.add(position)
        position += 1
    for index, unit in enumerate(units):
        if unit["protected"] and index not in matched:
            return False
    has_marker = any(
        align.normalize_unit(unit["text"]) in align.REPAIR_MARKERS for unit in units
    )
    for label in labels:
        delete = label["delete"]
        # An opener ("ну", "в общем") is a legitimately dropped first word, not
        # an ASR artifact, so pairs that only lose an opener stay usable.
        if delete in ("KEEP", "FILLER_VOCAL", "FILLER_DISCOURSE", "REPEAT", "OPENER"):
            continue
        if delete in ("B-REPAIR", "I-REPAIR") and has_marker:
            continue
        return False
    # Repair blocks must only delete up to the last repair marker; anything
    # after it is a content/ASR artifact that our conservative decoder keeps.
    block_start = 0
    while block_start < len(labels):
        if labels[block_start]["delete"] == "KEEP":
            block_start += 1
            continue
        block_end = block_start
        while block_end < len(labels) and labels[block_end]["delete"] != "KEEP":
            block_end += 1
        markers = [
            j
            for j in range(block_start, block_end)
            if align.normalize_unit(units[j]["text"]) in align.REPAIR_MARKERS
        ]
        if markers:
            last_marker = max(markers)
            for j in range(last_marker + 1, block_end):
                if labels[j]["delete"] in ("B-REPAIR", "I-REPAIR"):
                    return False
        block_start = block_end
    return True


def keep_transcript(row: dict) -> tuple[bool, str]:
    raw = str(row.get("hypothesis") or "").strip()
    target = str(row.get("reference") or "").strip()
    if not raw or not target:
        return False, "empty"
    raw_units = align.extract_units(raw)
    target_units = align.extract_units(target)
    if not target_units:
        return False, "empty_target"
    raw_norm = [align.normalize_unit(unit["text"]) for unit in raw_units]
    target_norm = [align.normalize_unit(unit["text"]) for unit in target_units]
    if not is_subsequence(target_norm, raw_norm):
        return False, "asr_word_error"
    if not is_cleanable(raw, target):
        return False, "asr_artifact"
    return True, "ok"


def build_pairs(rows: list[dict]) -> tuple[list[dict], Counter]:
    kept: list[dict] = []
    stats: Counter = Counter()
    for index, row in enumerate(rows, 1):
        ok, reason = keep_transcript(row)
        stats[reason] += 1
        if not ok:
            continue
        profile = row.get("profile") or "e2e"
        input_profile = "raw_unpunctuated" if profile == "raw" else "e2e_punctuated"
        target = str(row["reference"]).strip()
        raw = str(row["hypothesis"]).strip()
        pair = {
            "id": f"stage1-{profile}-{row.get('id') or index}",
            "language": row.get("language") or "ru",
            "domain": "ordinary",
            "raw_text": raw,
            "target_text": target,
            "input_profile": input_profile,
            "length_bucket": schema.length_bucket(target),
            "slices": ["stage1", f"profile_{profile}"],
            "source": "silero-asr-v1",
            "meta": {
                "audio": row.get("audio"),
                "audio_sha256": row.get("audio_sha256"),
                "model": row.get("model"),
                "profile": profile,
                "infer_ms": row.get("infer_ms"),
                "duration_ms": row.get("duration_ms"),
            },
        }
        schema.validate_example(pair)
        kept.append(pair)
    return kept, stats


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--transcripts", required=True, help="ASR transcript JSONL")
    parser.add_argument("--out", required=True, help="training pairs JSONL")
    parser.add_argument("--language", default="ru")
    args = parser.parse_args()
    in_path = checked_path(args.transcripts, must_exist=True)
    out_path = checked_path(args.out, must_exist=False)
    rows = []
    with in_path.open(encoding="utf-8") as handle:
        for line in handle:
            if line.strip():
                rows.append(json.loads(line))
    kept, stats = build_pairs(
        [row for row in rows if (row.get("language") or args.language) == args.language]
    )
    out_path.parent.mkdir(parents=True, exist_ok=True)
    with out_path.open("w", encoding="utf-8") as handle:
        for pair in kept:
            handle.write(json.dumps(pair, ensure_ascii=False) + "\n")
    report = {
        "input": len(rows),
        "language": args.language,
        "kept": len(kept),
        "dropped": dict(stats),
        "out": str(out_path),
    }
    out_path.with_suffix(out_path.suffix + ".meta.json").write_text(
        json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    print(json.dumps(report, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
