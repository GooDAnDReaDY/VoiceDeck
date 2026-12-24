"""Label and example schema for the VoiceDeck cleanup model (Stage 0).

The model is an encoder with token-level heads. Atoms are words or punctuation
runs; labels attach to the first sub-token of each atom. The decoder only
applies allowed edits, so the schema keeps deletion risk tiers, punctuation and
case as separate predictions.
"""
from __future__ import annotations

import json
import re
import unicodedata
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Iterable

SCHEMA_VERSION = 1

# Deletion head labels, ordered from safest to highest risk.
DELETE_LABELS = (
    "KEEP",
    "FILLER_VOCAL",
    "REPEAT",
    "FILLER_DISCOURSE",
    "B-REPAIR",
    "I-REPAIR",
    "OPENER",
)
RISK_TIER = {
    "KEEP": 0,
    "FILLER_VOCAL": 1,
    "REPEAT": 1,
    "FILLER_DISCOURSE": 2,
    "B-REPAIR": 3,
    "I-REPAIR": 3,
    # A sentence opener ("ну", "смотри", "в общем") is dropped only when it
    # stands at the very start of a sentence, so the risk stays low.
    "OPENER": 1,
}

# Punctuation emitted after an atom (or "none"). The decoder cleans orphaned
# punctuation after deletion; the model predicts only these canonical marks.
# The last label starts a new bullet: a newline, a bullet sign and a space.
PUNCT_LABELS = ("none", ",", ".", "?", "!", ":", ";", "—", "\n", "•")

# Case head. "keep" preserves the exact original mixed-case surface bytes.
CASE_LABELS = ("keep", "capitalize", "lower", "upper")

# BIO span labels for inserted Russian quotation marks. Raw quote wrappers
# already present are preserved separately by the decoder.
QUOTE_LABELS = ("O", "B-QUOTE", "I-QUOTE")

# Line start before an atom: a plain newline (new paragraph) or a bullet
# ("\n• ") that opens a list item.
LINE_LABELS = ("none", "newline", "bullet")

# Protected spans are never edited by the decoder (except an explicit repeat
# such as "Docker Docker"). Order matters: fenced/inline code first, then URLs,
# e-mail, paths/flags/versions and numeric tokens.
PROTECTED_PATTERNS = (
    re.compile(r"```.*?```", re.DOTALL),
    re.compile(r"`[^`\n]+`"),
    # URLs/paths stop before sentence punctuation so a final period stays a
    # normal punctuation label instead of being swallowed into a span.
    re.compile(r"https?://[^\s<>()«»\"]*[^\s<>()\.,;:!?«»\"]", re.IGNORECASE),
    re.compile(r"\b[\w.+-]+@[\w-]+(?:\.[\w-]+)+\b", re.UNICODE),
    re.compile(r"(?<!\w)(?:[A-Za-z]:\\|~/|/)[^\s,;:!?«»\"]*[^\s,;:!?«»\"\.]"),
    re.compile(r"(?<!\w)--?[A-Za-z][\w-]*"),
    # Mixed-case Latin brands/tech terms (GitHub, FastAPI, iPhone, vLLM, macOS)
    # and uppercase abbreviations (API, CI/CD, PR): keep their exact surface.
    re.compile(r"\b[A-Z][a-z0-9]+(?:[A-Z][A-Za-z0-9]*)+\b"),
    re.compile(r"\b[a-z]+(?:[A-Z][A-Za-z0-9]*)+\b"),
    re.compile(r"(?<![\w-])[A-Za-z][A-Za-z0-9#+.]*(?:-[A-Za-z0-9#+][A-Za-z0-9#+.]*)+(?<!\.)(?![\w-])"),
    re.compile(r"\b[A-ZА-ЯЁ]{2,}(?:-[A-Za-z0-9А-Яа-яЁё]+)+\b"),
    re.compile(r"(?<![\w-])[A-Z]{2,}(?:[/-][A-Z0-9]{2,})*(?![\w-])"),
    re.compile(r"\b[\w.-]+(?:/[\w.-]+)+\b", re.UNICODE),
    re.compile(r"\b[\w-]+(?:\.[A-Za-z0-9][\w-]*)+\b"),
    re.compile(r"\b\d{4}-\d{2}-\d{2}\b"),
    re.compile(r"\b\d+(?:-\d+)+(?:-[A-Za-zА-Яа-яЁё]+)?\b", re.UNICODE),
    re.compile(r"\b\d+-[A-Za-zА-Яа-яЁё]+\b", re.UNICODE),
    re.compile(r"\+?\d[\d()\- ]{7,}\d"),
    re.compile(r"\bv?\d+(?:\.\d+){1,3}\b"),
    re.compile(r"\b\d+(?:[.,:]\d+)+\b"),
    re.compile(r"\b\d+\b"),
)
ATOM_RE = re.compile(r"\w+(?:['’\-]\w+)*|[^\w\s]+|\s+", re.UNICODE)

# Mixing Latin words from these roles into Russian must not look like a filler.
ENGLISH_FILLERS = {"um", "uh", "like", "well", "you", "know", "mean", "sort", "actually", "kinda"}
RUSSIAN_FILLERS = {"ну", "эм", "ээ", "э-э", "типа", "как", "бы", "вот", "короче"}


@dataclass(frozen=True)
class Atom:
    text: str
    start: int
    end: int
    protected: bool = False


@dataclass
class Example:
    id: str
    language: str
    domain: str
    raw_text: str
    target_text: str
    input_profile: str = "e2e_punctuated"
    length_bucket: str = "medium"
    slices: list[str] = field(default_factory=list)
    source: str = "benchmark-v1"
    meta: dict[str, Any] = field(default_factory=dict)

    def to_dict(self) -> dict[str, Any]:
        return {
            "id": self.id,
            "language": self.language,
            "domain": self.domain,
            "length_bucket": self.length_bucket,
            "input_profile": self.input_profile,
            "slices": self.slices,
            "source": self.source,
            "raw_text": self.raw_text,
            "target_text": self.target_text,
            "meta": self.meta,
        }


def risk_tier(label: str) -> int:
    if label not in RISK_TIER:
        raise ValueError(f"unknown delete label: {label}")
    return RISK_TIER[label]


def validate_label(label: str) -> None:
    if label not in DELETE_LABELS:
        raise ValueError(f"unknown delete label: {label}")


def protected_spans(text: str) -> list[tuple[int, int]]:
    spans: list[tuple[int, int]] = []
    for pattern in PROTECTED_PATTERNS:
        for match in pattern.finditer(text):
            spans.append((match.start(), match.end()))
    spans.sort()
    merged: list[tuple[int, int]] = []
    for start, end in spans:
        if merged and start <= merged[-1][1]:
            merged[-1] = (merged[-1][0], max(merged[-1][1], end))
        else:
            merged.append((start, end))
    return merged


def _overlaps(start: int, end: int, spans: Iterable[tuple[int, int]]) -> bool:
    return any(start < span_end and end > span_start for span_start, span_end in spans)


def atomize(text: str) -> list[Atom]:
    """Split text into words/punctuation runs while preserving all bytes."""
    spans = protected_spans(text)
    atoms: list[Atom] = []
    for match in ATOM_RE.finditer(text):
        start, end = match.span()
        atoms.append(Atom(match.group(0), start, end, _overlaps(start, end, spans)))
    if "".join(atom.text for atom in atoms) != text:
        raise ValueError("atomizer lost characters")
    return atoms


def strip_for_lookup(text: str) -> str:
    return " ".join(text.split()).strip().lower()


def word_count(text: str) -> int:
    return sum(1 for atom in atomize(text) if any(ch.isalnum() for ch in atom.text))


def length_bucket(text: str) -> str:
    words = word_count(text)
    if words <= 5:
        return "short"
    if words <= 25:
        return "medium"
    return "long"


def normalize_key(text: str) -> str:
    text = unicodedata.normalize("NFKC", text).lower()
    return " ".join("".join(ch if ch.isalnum() else " " for ch in text).split())


def validate_example(example: dict[str, Any]) -> None:
    required = {
        "id",
        "language",
        "domain",
        "length_bucket",
        "input_profile",
        "slices",
        "raw_text",
        "target_text",
    }
    missing = required - example.keys()
    if missing:
        raise ValueError(f"example missing fields: {sorted(missing)}")
    if not example["id"] or not example["raw_text"] or not example["target_text"]:
        raise ValueError("example id/raw_text/target_text must be non-empty")
    if example["language"] not in ("ru", "en"):
        raise ValueError(f"unsupported language: {example['language']}")
    if example["domain"] not in ("ordinary", "it"):
        raise ValueError(f"unsupported domain: {example['domain']}")
    if example["length_bucket"] not in ("short", "medium", "long"):
        raise ValueError(f"unsupported length bucket: {example['length_bucket']}")
    if example["input_profile"] not in (
        "raw_unpunctuated",
        "e2e_punctuated",
        "e2e_clean",
        "gigaam_dev",
    ):
        raise ValueError(f"unsupported input profile: {example['input_profile']}")
    if not isinstance(example["slices"], list) or len(example["slices"]) != len(set(example["slices"])):
        raise ValueError("slices must be a unique list")
    if example["input_profile"] == "e2e_clean" and example["raw_text"] != example["target_text"]:
        raise ValueError("e2e_clean example must keep raw_text == target_text")


def write_jsonl(path: Path, rows: Iterable[dict[str, Any]]) -> int:
    path.parent.mkdir(parents=True, exist_ok=True)
    count = 0
    with path.open("w", encoding="utf-8") as handle:
        for row in rows:
            validate_example(row)
            handle.write(json.dumps(row, ensure_ascii=False, sort_keys=True) + "\n")
            count += 1
    return count


def read_jsonl(path: Path) -> list[dict[str, Any]]:
    rows = []
    with path.open(encoding="utf-8") as handle:
        for line in handle:
            line = line.strip()
            if line:
                rows.append(json.loads(line))
    return rows
