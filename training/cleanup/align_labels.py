#!/usr/bin/env python3
"""Stage 1: align raw ASR text to the clean target and emit atom labels.

The model works on word/opaque-protected units rather than raw punctuation:
each raw unit gets delete / punct_after / case labels from schema.py and the
decoder rebuilds cleaned text from those labels (allowed edits only).
"""
from __future__ import annotations

import argparse
import difflib
import json
import re
from collections import Counter
from pathlib import Path

import schema

WORD_RE = re.compile(r"\w+(?:['’\-]\w+)*", re.UNICODE)
VOCAL_FILLERS = {
    "эм", "э", "ээ", "э-э", "мм", "м", "um", "uh", "uhh", "erm", "ah", "oh",
}
DISCOURSE_PHRASES = (
    ("как", "бы"),
    ("you", "know"),
    ("i", "mean"),
    ("sort", "of"),
)
DISCOURSE_SINGLE = {
    "ну", "типа", "вот", "короче", "вроде", "как", "бы",
    "like", "well", "actually", "kinda",
}
REPAIR_MARKERS = {
    "вернее", "точнее", "то", "есть", "нет", "actually", "rather",
}
PUNCT_CHARS = {
    ".": ".", "?": "?", "!": "!", ":": ":", ";": ";", ",": ",",
    "—": "—", "–": "—", "-": "—", "\n": "\n",
}
IGNORED_GAP_CHARS = set(" \t\r\n«»\"'()[]{}“”‘’")


def checked_path(raw: str, must_exist: bool) -> Path:
    """Resolve a CLI path while refusing parent-directory traversal."""
    candidate = Path(raw).expanduser()
    if ".." in candidate.parts:
        raise SystemExit("parent-directory traversal is not allowed")
    resolved = candidate.resolve()
    if must_exist and not resolved.is_file():
        raise SystemExit(f"input file not found: {resolved}")
    return resolved


def normalize_unit(text: str) -> str:
    return text.lower().replace("ё", "е")


def extract_units(text: str) -> list[dict]:
    """Return word and protected-span units in reading order (no punctuation)."""
    spans = schema.protected_spans(text)
    units: list[dict] = []

    def add_plain(chunk: str, offset: int) -> None:
        for match in WORD_RE.finditer(chunk):
            units.append(
                {
                    "text": match.group(0),
                    "start": offset + match.start(),
                    "end": offset + match.end(),
                    "protected": False,
                }
            )

    cursor = 0
    for start, end in spans:
        if start < cursor:
            continue
        add_plain(text[cursor:start], cursor)
        if end > start:
            units.append(
                {"text": text[start:end], "start": start, "end": end, "protected": True}
            )
        cursor = end
    add_plain(text[cursor:], cursor)
    return units


def _gap_punct(text: str, start: int, end: int) -> str:
    gap = text[start:end]
    for ch in gap:
        if ch in IGNORED_GAP_CHARS:
            continue
        if ch in PUNCT_CHARS:
            return PUNCT_CHARS[ch]
        if not ch.isspace():
            # Unknown punctuation (quote-like or symbol): keep scanning.
            continue
    return "none"


def target_punctuation(target_text: str, target_units: list[dict]) -> list[str]:
    punct = []
    for index, unit in enumerate(target_units):
        next_start = (
            target_units[index + 1]["start"]
            if index + 1 < len(target_units)
            else len(target_text)
        )
        punct.append(_gap_punct(target_text, unit["end"], next_start))
    return punct


def case_label(raw: str, target: str) -> str:
    if target == raw:
        return "keep"
    if target == raw.lower():
        return "lower"
    if target == raw.upper() and raw != raw.lower():
        return "upper"
    if target == raw.capitalize():
        return "capitalize"
    if target.lower() == raw.lower():
        return "keep" if target[0].islower() == raw[0].islower() else "capitalize"
    return "keep"


def _filler_class_map(raw_units: list[dict]) -> dict[int, str]:
    """Classify known filler tokens/phrases in raw units."""
    norms = [normalize_unit(unit["text"]) for unit in raw_units]
    labels: dict[int, str] = {}
    index = 0
    while index < len(norms):
        matched_phrase = False
        for phrase in DISCOURSE_PHRASES:
            length = len(phrase)
            if tuple(norms[index : index + length]) == phrase:
                for offset in range(length):
                    labels[index + offset] = "FILLER_DISCOURSE"
                index += length
                matched_phrase = True
                break
        if matched_phrase:
            continue
        token = norms[index]
        if token in VOCAL_FILLERS:
            labels[index] = "FILLER_VOCAL"
        elif token in DISCOURSE_SINGLE:
            labels[index] = "FILLER_DISCOURSE"
        index += 1
    return labels


def _delete_fallback(raw_units: list[dict], index: int, run_start: int) -> str:
    norm = normalize_unit(raw_units[index]["text"])
    if index > 0 and normalize_unit(raw_units[index - 1]["text"]) == norm:
        return "REPEAT"
    if any(normalize_unit(raw_units[j]["text"]) in REPAIR_MARKERS for j in range(run_start, index)):
        return "B-REPAIR" if index == run_start else "I-REPAIR"
    return "B-REPAIR" if index == run_start else "I-REPAIR"


def align_pair(raw_text: str, target_text: str) -> list[dict]:
    """Return one label row per raw unit (delete, punct_after, case)."""
    raw_units = extract_units(raw_text)
    target_units = extract_units(target_text)
    target_punct = target_punctuation(target_text, target_units)
    labels = [
        {"delete": "KEEP", "punct_after": "none", "case": "keep"} for _ in raw_units
    ]
    filler_map = _filler_class_map(raw_units)

    raw_norm = [
        unit["text"] if unit["protected"] else normalize_unit(unit["text"])
        for unit in raw_units
    ]
    target_norm = [
        unit["text"] if unit["protected"] else normalize_unit(unit["text"])
        for unit in target_units
    ]
    matcher = difflib.SequenceMatcher(None, raw_norm, target_norm, autojunk=False)
    for tag, i1, i2, j1, j2 in matcher.get_opcodes():
        if tag == "equal":
            for offset in range(i2 - i1):
                ri = i1 + offset
                tj = j1 + offset
                raw_unit = raw_units[ri]
                target_unit = target_units[tj]
                labels[ri] = {
                    "delete": "KEEP",
                    "punct_after": target_punct[tj],
                    "case": (
                        "keep"
                        if raw_unit["protected"] or target_unit["protected"]
                        else case_label(raw_unit["text"], target_unit["text"])
                    ),
                }
        elif tag == "delete":
            for ri in range(i1, i2):
                if raw_units[ri]["protected"]:
                    labels[ri]["delete"] = "KEEP"
                    continue
                labels[ri] = {
                    "delete": filler_map.get(ri, _delete_fallback(raw_units, ri, i1)),
                    "punct_after": "none",
                    "case": "keep",
                }
        elif tag == "replace":
            # Keep raw words on real ASR substitutions; known fillers in the
            # block are still marked for deletion.
            for ri in range(i1, i2):
                if ri in filler_map and not raw_units[ri]["protected"]:
                    labels[ri] = {
                        "delete": filler_map[ri],
                        "punct_after": "none",
                        "case": "keep",
                    }
    return labels


def render_punctuation(label: str) -> str:
    if label == "none":
        return ""
    if label == "—":
        return " —"
    if label == "\n":
        return "\n"
    return label


def cleanup_from_labels(raw_text: str, labels: list[dict]) -> str:
    units = extract_units(raw_text)
    if len(units) != len(labels):
        raise ValueError("unit/label count mismatch")
    parts: list[str] = []
    sentence_start = True
    for unit, label in zip(units, labels):
        delete = label["delete"]
        if delete != "KEEP" and not unit["protected"]:
            continue
        surface = unit["text"]
        case = label["case"]
        if case == "lower":
            surface = surface.lower()
        elif case == "capitalize":
            surface = surface.capitalize()
        elif case == "upper":
            surface = surface.upper()
        if sentence_start and not unit["protected"]:
            # Decoder rule: the first word after a leading filler or a
            # sentence-ending punctuation mark is capitalized even when the
            # small model is unsure about its case head.
            for position, ch in enumerate(surface):
                if ch.isalpha():
                    surface = surface[:position] + ch.upper() + surface[position + 1 :]
                    break
                if ch.isdigit():
                    break
        sentence_start = False
        punct = label["punct_after"]
        surface += render_punctuation(punct)
        parts.append(surface)
        if punct in (".", "!", "?", "\n"):
            sentence_start = True
    text = " ".join(parts)
    return text.replace(" \n", "\n").strip()


def label_counts(rows: list[dict]) -> dict:
    delete = Counter()
    punct = Counter()
    case = Counter()
    for row in rows:
        for label in row.get("labels", []):
            delete[label["delete"]] += 1
            punct[label["punct_after"]] += 1
            case[label["case"]] += 1
    return {
        "delete": dict(sorted(delete.items())),
        "punct_after": dict(sorted(punct.items())),
        "case": dict(sorted(case.items())),
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--pairs", required=True, help="raw/target pairs JSONL")
    parser.add_argument("--out", required=True, help="labeled units JSONL")
    parser.add_argument(
        "--drop-mismatch",
        action="store_true",
        help="drop rows whose labels do not reconstruct target_text",
    )
    args = parser.parse_args()
    pairs_path = checked_path(args.pairs, must_exist=True)
    out_path = checked_path(args.out, must_exist=False)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    kept = 0
    total = 0
    out_rows = []
    with pairs_path.open(encoding="utf-8") as handle:
        for line in handle:
            line = line.strip()
            if not line:
                continue
            row = json.loads(line)
            total += 1
            labels = align_pair(row["raw_text"], row["target_text"])
            reconstructed = cleanup_from_labels(row["raw_text"], labels)
            if args.drop_mismatch and reconstructed != row["target_text"]:
                continue
            units = extract_units(row["raw_text"])
            out_rows.append(
                {
                    **{
                        key: value
                        for key, value in row.items()
                        if key not in ("raw_text", "target_text")
                    },
                    "raw_text": row["raw_text"],
                    "target_text": row["target_text"],
                    "units": [unit["text"] for unit in units],
                    "labels": labels,
                    "reconstructs": reconstructed == row["target_text"],
                }
            )
            kept += 1
    with out_path.open("w", encoding="utf-8") as handle:
        for row in out_rows:
            handle.write(json.dumps(row, ensure_ascii=False) + "\n")
    print(
        f"labeled {kept}/{total} rows; "
        f"counts={json.dumps(label_counts(out_rows), ensure_ascii=False)}"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
