#!/usr/bin/env python3
"""Split Stage 1 real TTS->ASR pairs into train/val/test without phrase leakage.

Groups base scenario ids by a deterministic hash. Segment pairs are assigned
only when all source scenario ids belong to the same split; mixed-split
segments are dropped so no held-out phrase appears inside a training segment.
"""
from __future__ import annotations

import argparse
import hashlib
import json
from collections import Counter
from pathlib import Path


def checked_path(raw: str, must_exist: bool) -> Path:
    candidate = Path(raw).expanduser()
    if ".." in candidate.parts:
        raise SystemExit("parent-directory traversal is not allowed")
    resolved = candidate.resolve()
    if must_exist and not resolved.is_file():
        raise SystemExit(f"input file not found: {resolved}")
    return resolved


def load_jsonl(path: Path) -> list[dict]:
    with path.open(encoding="utf-8") as handle:
        return [json.loads(line) for line in handle if line.strip()]


def split_group(scenario_id: str, val_pct: int, test_pct: int) -> str:
    digest = hashlib.sha256(f"stage1-split-v1:{scenario_id}".encode("utf-8")).digest()
    bucket = int.from_bytes(digest[:4], "big") % 100
    if bucket < val_pct:
        return "val"
    if bucket < val_pct + test_pct:
        return "test"
    return "train"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--pairs-base", required=True, help="pairs from 4000 phrases")
    parser.add_argument("--pairs-segments", required=True, help="pairs from 5000 segments")
    parser.add_argument("--segments-manifest", required=True, help="10s segments manifest")
    parser.add_argument("--out-dir", required=True, help="output split directory")
    parser.add_argument("--seed", type=int, default=783)
    parser.add_argument("--val-pct", type=int, default=15)
    parser.add_argument("--test-pct", type=int, default=15)
    args = parser.parse_args()

    base_pairs = load_jsonl(checked_path(args.pairs_base, must_exist=True))
    segment_pairs = load_jsonl(checked_path(args.pairs_segments, must_exist=True))
    segments_manifest = load_jsonl(checked_path(args.segments_manifest, must_exist=True))
    source_map = {
        row["id"]: list((row.get("meta") or {}).get("source_ids") or [])
        for row in segments_manifest
    }
    splits: dict[str, list[dict]] = {"train": [], "val": [], "test": []}
    stats = Counter()

    for pair in base_pairs:
        scenario_id = str(pair["id"]).removeprefix("stage1-e2e-")
        group = split_group(scenario_id, args.val_pct, args.test_pct)
        pair = dict(pair)
        pair.setdefault("meta", {})
        pair["meta"] = dict(pair["meta"], stage1_sources=[scenario_id])
        splits[group].append(pair)
        stats[f"base_{group}"] += 1

    for pair in segment_pairs:
        segment_id = str(pair["id"]).removeprefix("stage1-e2e-")
        sources = source_map.get(segment_id, [])
        if not sources:
            stats["segments_dropped_no_sources"] += 1
            continue
        groups = {split_group(source, args.val_pct, args.test_pct) for source in sources}
        pair = dict(pair)
        pair.setdefault("meta", {})
        pair["meta"] = dict(pair["meta"], stage1_sources=sources)
        if len(groups) != 1:
            stats["segments_dropped_mixed"] += 1
            continue
        group = next(iter(groups))
        splits[group].append(pair)
        stats[f"segments_{group}"] += 1

    out_dir = checked_path(args.out_dir, must_exist=False)
    out_dir.mkdir(parents=True, exist_ok=True)
    for name in ("train", "val", "test"):
        rows = splits[name]
        with (out_dir / f"{name}.jsonl").open("w", encoding="utf-8") as handle:
            for row in rows:
                handle.write(json.dumps(row, ensure_ascii=False) + "\n")
    report = {
        "generator": "split_stage1_pairs.py",
        "seed": args.seed,
        "val_pct": args.val_pct,
        "test_pct": args.test_pct,
        "counts": {name: len(splits[name]) for name in ("train", "val", "test")},
        "stats": dict(sorted(stats.items())),
        "base_pairs": len(base_pairs),
        "segment_pairs": len(segment_pairs),
        "leakage_rule": "base scenarios hashed train/val/test; mixed-split segments dropped",
    }
    (out_dir / "split.meta.json").write_text(
        json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    print(json.dumps(report, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
