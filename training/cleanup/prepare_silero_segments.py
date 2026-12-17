#!/usr/bin/env python3
"""Build ~10-second Silero segment scenarios from short prepared phrases.

Combines 2-3 different Cyrillic-only source phrases into one speak/reference
pair sized for ~8-9 seconds of speech. synthesize_silero.py --pad-to-seconds 10
then yields exact 10-second WAV clips (trailing silence only).
"""
from __future__ import annotations

import argparse
import hashlib
import json
import random
import re
from collections import Counter
from pathlib import Path

SPEAK_RE = re.compile(r"^[А-Яа-яЁё\s.,!?;:—–-]+$")


def checked_path(raw: str, must_exist: bool) -> Path:
    candidate = Path(raw).expanduser()
    if ".." in candidate.parts:
        raise SystemExit("parent-directory traversal is not allowed")
    resolved = candidate.resolve()
    if must_exist and not resolved.is_file():
        raise SystemExit(f"input file not found: {resolved}")
    return resolved


def checked_out_path(raw: str) -> Path:
    out = checked_path(raw, must_exist=False)
    repo_root = Path(__file__).resolve().parents[2]
    try:
        out.relative_to(repo_root)
    except ValueError:
        return out
    raise SystemExit(f"scenario output must stay outside git repo: {out}")


def sentence_join(left: str, right: str) -> str:
    left = " ".join(left.split())
    right = " ".join(right.split())
    if left and left[-1] not in ".!?":
        left += "."
    return f"{left} {right}".strip()


def load_scenarios(path: Path) -> list[dict]:
    rows = []
    with path.open(encoding="utf-8") as handle:
        for line in handle:
            if not line.strip():
                continue
            row = json.loads(line)
            text = " ".join(str(row.get("speak_text") or "").split())
            ref = " ".join(str(row.get("reference") or "").split())
            if not text or not ref:
                continue
            if not SPEAK_RE.fullmatch(text) or not SPEAK_RE.fullmatch(ref):
                continue
            rows.append(
                {
                    "id": row.get("id"),
                    "speak_text": text,
                    "reference": ref,
                    "kind": (row.get("meta") or {}).get("kind"),
                }
            )
    return rows


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--input", required=True, help="prepared scenarios JSONL")
    parser.add_argument("--out", required=True, help="segments JSONL outside repo")
    parser.add_argument("--count", type=int, default=5000)
    parser.add_argument("--seed", type=int, default=783)
    parser.add_argument("--min-chars", type=int, default=68)
    parser.add_argument("--max-chars", type=int, default=100)
    parser.add_argument("--part-min-chars", type=int, default=18)
    parser.add_argument("--part-max-chars", type=int, default=52)
    args = parser.parse_args()

    in_path = checked_path(args.input, must_exist=True)
    out_path = checked_out_path(args.out)
    rng = random.Random(args.seed)
    pool = [
        row
        for row in load_scenarios(in_path)
        if args.part_min_chars <= len(row["speak_text"]) <= args.part_max_chars
        and args.part_min_chars <= len(row["reference"]) <= args.part_max_chars + 10
    ]
    if len(pool) < 2:
        raise SystemExit(f"not enough short scenarios in pool: {len(pool)}")

    selected: list[dict] = []
    seen: set[str] = set()
    attempts = 0
    while len(selected) < args.count:
        attempts += 1
        if attempts > args.count * 500:
            raise SystemExit(f"could not build {args.count} unique segments (got {len(selected)})")
        k = rng.choice([2, 3])
        parts = rng.sample(pool, k)
        source_ids = {p["id"] for p in parts}
        if len(source_ids) != k:
            continue
        speak = parts[0]["speak_text"]
        reference = parts[0]["reference"]
        for part in parts[1:]:
            speak = sentence_join(speak, part["speak_text"])
            reference = sentence_join(reference, part["reference"])
        if not (args.min_chars <= len(speak) <= args.max_chars):
            continue
        if speak in seen:
            continue
        seen.add(speak)
        selected.append(
            {
                "id": f"ru-seg-{len(selected) + 1:05d}",
                "language": "ru",
                "speak_text": speak,
                "reference": reference,
                "meta": {
                    "kind": "segment_10s",
                    "source_ids": [p["id"] for p in parts],
                    "source_kinds": [p["kind"] for p in parts],
                },
            }
        )
    out_path.parent.mkdir(parents=True, exist_ok=True)
    with out_path.open("w", encoding="utf-8") as handle:
        for row in selected:
            handle.write(json.dumps(row, ensure_ascii=False) + "\n")
    meta = {
        "generator": "prepare_silero_segments.py",
        "input": str(in_path),
        "input_sha256": hashlib.sha256(in_path.read_bytes()).hexdigest(),
        "seed": args.seed,
        "count": len(selected),
        "pool": len(pool),
        "min_chars": args.min_chars,
        "max_chars": args.max_chars,
        "part_chars": [args.part_min_chars, args.part_max_chars],
        "part_kinds": dict(
            sorted(Counter(k for r in selected for k in r["meta"]["source_kinds"]).items())
        ),
        "note": "run synthesize_silero.py --pad-to-seconds 10 on this file",
    }
    out_path.with_suffix(out_path.suffix + ".meta.json").write_text(
        json.dumps(meta, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    print(json.dumps(meta, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
