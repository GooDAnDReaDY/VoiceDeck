#!/usr/bin/env python3
"""Add conversational English sentences from Tatoeba (CC BY 2.0 FR).

Books hurt the punctuation head because literary style is not dictation.
Tatoeba is short everyday sentences, which is much closer to what people say
into a microphone.
"""
import bz2
import json
import re
import sys
import urllib.request
from pathlib import Path

sys.path.insert(0, "/mnt/external/Project/DONE/voicedeck/.worktrees/release-029/training/cleanup")

ROOT = Path("/home/vadim/vd-data-en")
URL = "https://downloads.tatoeba.org/exports/per_language/eng/eng_sentences.tsv.bz2"
SENTENCE_RE = re.compile(r"^[A-Z][^\[\]{}<>*_]*[.!?]$")
WORD_RE = re.compile(r"[^\W_]+(?:['’\-][^\W_]+)*", re.UNICODE)


def words_only(text: str) -> str:
    return " ".join(match.group(0).lower() for match in WORD_RE.finditer(text))


def main():
    raw_path = ROOT / "tatoeba" / "eng_sentences.tsv.bz2"
    raw_path.parent.mkdir(parents=True, exist_ok=True)
    if not raw_path.is_file():
        urllib.request.urlretrieve(URL, raw_path)
    out = ROOT / "pairs-tatoeba" / "sentences.jsonl"
    out.parent.mkdir(parents=True, exist_ok=True)
    kept = 0
    with bz2.open(raw_path, "rt", encoding="utf-8", errors="ignore") as handle, out.open(
        "w", encoding="utf-8"
    ) as sink:
        for line in handle:
            parts = line.rstrip("\n").split("\t")
            if len(parts) < 3:
                continue
            sentence = parts[2].strip()
            count = len(sentence.split())
            if not (4 <= count <= 22):
                continue
            if not SENTENCE_RE.match(sentence):
                continue
            if any(mark in sentence for mark in ("(", ")", '"', "…", "—")):
                continue
            if sentence.count(",") > 2:
                continue
            raw = words_only(sentence)
            if len(raw.split()) < 4:
                continue
            sink.write(
                json.dumps(
                    {"raw_text": raw, "target_text": sentence, "class": "tatoeba"},
                    ensure_ascii=False,
                )
                + "\n"
            )
            kept += 1
    print(f"tatoeba: {kept} sentences -> {out}")


if __name__ == "__main__":
    main()
