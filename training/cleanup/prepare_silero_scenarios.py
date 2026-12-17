#!/usr/bin/env python3
"""Prepare Silero-ready Russian text scenarios from generate_texts.py pairs.

Filters generated pairs to Cyrillic-only speakable text (no Latin/digits/
code), builds filler/clean/raw/restart groups and writes a private scenario
JSONL for synthesize_silero.py. Does not load any model or synthesize audio.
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
RAW_RE = re.compile(r"^[А-Яа-яЁё\s-]+$")
WORD_RE = re.compile(r"[А-Яа-яЁё]+(?:-[А-Яа-яЁё]+)*")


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


def clean_space(text: str) -> str:
    return " ".join(text.split())


def speakable(text: str, max_chars: int = 120) -> str | None:
    cleaned = clean_space(text)
    if not (8 <= len(cleaned) <= max_chars):
        return None
    if not SPEAK_RE.fullmatch(cleaned):
        return None
    if not WORD_RE.search(cleaned):
        return None
    return cleaned


def make_restart(target: str, rng: random.Random) -> str | None:
    words = target.split()
    if len(words) < 3:
        return None
    prefix_words = max(1, min(3, len(words) - 2))
    k = rng.randint(1, prefix_words)
    prefix = " ".join(words[:k]).strip(".,!?;:—–-")
    speak = f"{prefix}, нет, точнее, {target}"
    return speakable(speak, max_chars=130)


def load_rows(path: Path) -> list[dict]:
    rows = []
    with path.open(encoding="utf-8") as handle:
        for line in handle:
            if line.strip():
                rows.append(json.loads(line))
    return rows


def build_candidates(rows: list[dict], rng: random.Random) -> dict[str, list[dict]]:
    pools: dict[str, list[dict]] = {
        "filler": [],
        "clean": [],
        "raw": [],
        "restart": [],
    }
    seen_speak: set[str] = set()
    for row in rows:
        if row.get("language") != "ru":
            continue
        raw = str(row.get("raw_text") or "")
        target = str(row.get("target_text") or "")
        clean_target = speakable(target)
        if clean_target is None:
            continue
        profile = row.get("input_profile")
        source_id = row.get("id")
        meta = {
            "source_id": source_id,
            "input_profile": profile,
            "domain": row.get("domain"),
            "length_bucket": row.get("length_bucket"),
            "slices": row.get("slices", []),
        }
        if profile in ("e2e_punctuated", "gigaam_dev") and raw.strip() != target.strip():
            filler_speak = speakable(raw)
            if filler_speak and filler_speak not in seen_speak:
                pools["filler"].append(
                    {"speak_text": filler_speak, "reference": clean_target, "meta": meta}
                )
                seen_speak.add(filler_speak)
        if profile == "e2e_clean" and raw.strip() == target.strip():
            clean_speak = speakable(target)
            if clean_speak and clean_speak not in seen_speak:
                pools["clean"].append(
                    {"speak_text": clean_speak, "reference": clean_target, "meta": meta}
                )
                seen_speak.add(clean_speak)
        if profile == "raw_unpunctuated":
            raw_clean = clean_space(raw)
            if (
                8 <= len(raw_clean) <= 110
                and RAW_RE.fullmatch(raw_clean)
                and clean_target
            ):
                raw_speak = clean_space(raw_clean + ".")
                if raw_speak not in seen_speak:
                    pools["raw"].append(
                        {"speak_text": raw_speak, "reference": clean_target, "meta": meta}
                    )
                    seen_speak.add(raw_speak)
        if profile in ("e2e_clean", "e2e_punctuated"):
            restart = make_restart(clean_target, rng)
            if restart and restart not in seen_speak:
                restart_meta = dict(meta)
                restart_meta["restart"] = True
                pools["restart"].append(
                    {"speak_text": restart, "reference": clean_target, "meta": restart_meta}
                )
                seen_speak.add(restart)
    return pools


def allocate(total: int, weights: dict[str, float], available: dict[str, int]) -> dict[str, int]:
    quotas = {name: int(total * weight) for name, weight in weights.items()}
    # Add remainder to the biggest pool.
    rest = total - sum(quotas.values())
    order = sorted(weights, key=lambda name: (-weights[name], name))
    for name in order:
        if rest <= 0:
            break
        quotas[name] += 1
        rest -= 1
    for name in quotas:
        if available.get(name, 0) < quotas[name]:
            quotas[name] = available.get(name, 0)
    short = total - sum(quotas.values())
    for name in sorted(available, key=lambda n: (-(available[n] - quotas.get(n, 0)), n)):
        if short <= 0:
            break
        room = available[name] - quotas.get(name, 0)
        take = min(room, short)
        quotas[name] = quotas.get(name, 0) + take
        short -= take
    return quotas


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--input", required=True, help="generate_texts.py JSONL pairs")
    parser.add_argument("--out", required=True, help="scenario JSONL outside repo")
    parser.add_argument("--count", type=int, default=4000)
    parser.add_argument("--seed", type=int, default=783)
    args = parser.parse_args()
    if args.count < 1:
        raise SystemExit("--count must be >= 1")
    input_path = checked_path(args.input, must_exist=True)
    out_path = checked_out_path(args.out)
    rows = load_rows(input_path)
    rng = random.Random(args.seed)
    pools = build_candidates(rows, rng)
    weights = {"filler": 0.60, "restart": 0.16, "clean": 0.12, "raw": 0.12}
    quotas = allocate(args.count, weights, {name: len(pool) for name, pool in pools.items()})
    for pool in pools.values():
        rng.shuffle(pool)
    selected: list[dict] = []
    for kind in ("filler", "restart", "clean", "raw"):
        for item in pools[kind][: quotas.get(kind, 0)]:
            meta = dict(item["meta"])
            meta["kind"] = kind
            selected.append(
                {
                    "speak_text": item["speak_text"],
                    "reference": item["reference"],
                    "meta": meta,
                }
            )
    rng.shuffle(selected)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    with out_path.open("w", encoding="utf-8") as handle:
        for index, item in enumerate(selected, 1):
            row = {
                "id": f"ru-tts-{index:05d}",
                "language": "ru",
                "speak_text": item["speak_text"],
                "reference": item["reference"],
                "meta": item["meta"],
            }
            handle.write(json.dumps(row, ensure_ascii=False) + "\n")
    kind_counts = Counter(item["meta"]["kind"] for item in selected)
    meta_out = {
        "generator": "prepare_silero_scenarios.py",
        "input": str(input_path),
        "input_sha256": hashlib.sha256(input_path.read_bytes()).hexdigest(),
        "seed": args.seed,
        "count": len(selected),
        "kind_counts": dict(sorted(kind_counts.items())),
        "pool_available": {name: len(pool) for name, pool in sorted(pools.items())},
        "filters": "Russian Cyrillic-only speakable text, no Latin/digits/code, <=130 chars",
    }
    meta_path = out_path.with_suffix(out_path.suffix + ".meta.json")
    meta_path.write_text(json.dumps(meta_out, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(meta_out, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
