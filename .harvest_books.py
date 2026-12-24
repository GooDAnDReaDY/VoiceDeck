#!/usr/bin/env python3
"""Harvest public-domain English sentences from Project Gutenberg.

FLEURS gives only ~2.6k conversational sentences, which is thin for the
punctuation head. A handful of public-domain books add tens of thousands of
punctuated sentences at no cost and no licence burden.
"""
import json
import re
import sys
import urllib.request
from pathlib import Path

sys.path.insert(0, "/mnt/external/Project/DONE/voicedeck/.worktrees/release-029/training/cleanup")
import align_labels  # noqa: E402

ROOT = Path("/home/vadim/vd-data-en")
BOOKS = {
    "alice": "https://www.gutenberg.org/files/11/11-0.txt",
    "sherlock": "https://www.gutenberg.org/files/1661/1661-0.txt",
    "pride": "https://www.gutenberg.org/files/1342/1342-0.txt",
    "moby": "https://www.gutenberg.org/files/2701/2701-0.txt",
    "dracula": "https://www.gutenberg.org/files/345/345-0.txt",
}
SENTENCE_RE = re.compile(r"[^.!?]+[.!?]", re.UNICODE)
BAD_RE = re.compile(r"[\[\]{}<>*_]|^\s*[IVXLC]+\.\s*$")


def words_only(text: str) -> str:
    return " ".join(match.group(0).lower() for match in re.finditer(r"[^\W_]+(?:['’\-][^\W_]+)*", text, re.UNICODE))


def main():
    out = ROOT / "pairs-books" / "sentences.jsonl"
    out.parent.mkdir(parents=True, exist_ok=True)
    keep = 0
    with out.open("w", encoding="utf-8") as sink:
        for name, url in BOOKS.items():
            try:
                with urllib.request.urlopen(url, timeout=60) as response:
                    text = response.read().decode("utf-8", errors="ignore")
            except Exception as error:  # noqa: BLE001 - a missing book is not fatal
                print(f"{name}: skipped ({error})")
                continue
            text = re.sub(r"\r\n?", "\n", text)
            text = re.sub(r"\n+", " ", text)
            count = 0
            for match in SENTENCE_RE.finditer(text):
                sentence = match.group(0).strip()
                if not (4 <= len(sentence.split()) <= 28):
                    continue
                if BAD_RE.search(sentence):
                    continue
                if not sentence[0].isalpha() or not sentence[0].isupper():
                    continue
                target = sentence
                raw = words_only(target)
                if len(raw.split()) < 4:
                    continue
                sink.write(
                    json.dumps(
                        {"raw_text": raw, "target_text": target, "class": "book", "source": name},
                        ensure_ascii=False,
                    )
                    + "\n"
                )
                count += 1
                keep += 1
            print(f"{name}: {count} sentences")
    print(f"total: {keep} sentences -> {out}")


if __name__ == "__main__":
    main()
