#!/usr/bin/env python3
"""Build English cleanup pairs: FLEURS references plus generated structure.

The polish model only sees words, so every extra dimension the English set
needs (fillers, self-corrections, quotes, paragraphs, lists) can be produced
as text: no speech synthesis and no second ASR pass.
"""
import json
import random
import re
import sys
from pathlib import Path

sys.path.insert(0, "/mnt/external/Project/DONE/voicedeck/.worktrees/release-029/training/cleanup")
import align_labels  # noqa: E402

ROOT = Path("/home/vadim/vd-data-en")
WORD_RE = re.compile(r"[^\W_]+(?:['’\-][^\W_]+)*", re.UNICODE)

FILLERS = ["uh", "um", "er", "hmm"]
DISCOURSE = ["you know", "i mean", "sort of"]
DISTRACTORS = [
    "monday", "tuesday", "thursday", "friday",
    "red", "blue", "green",
    "three", "five", "seven",
    "berlin", "madrid", "lisbon",
]
TITLES = [
    "number one", "the lost city", "quiet harbour", "northern lights", "last summer",
    "blue river", "the long road", "silver lake", "winter garden", "the old mill",
    "first light", "stone bridge", "the empty house", "night train", "open water",
    "black forest", "the last letter", "golden field", "small hours", "the new world",
]
LIST_VERBS = ["we need", "please buy", "send the report to", "the kit contains", "remember to bring"]
LIST_ITEMS = [
    ["milk", "bread", "cheese", "butter"],
    ["apples", "coffee", "sugar", "salt"],
    ["anna", "michael", "olga", "victor"],
    ["a cable", "a charger", "a case", "a manual"],
    ["water", "blankets", "a torch", "a map"],
    ["pens", "paper", "envelopes", "stamps"],
    ["tomatoes", "onions", "garlic", "pepper"],
    ["boots", "gloves", "a hat", "a scarf"],
]
QUOTE_FRAMES = [
    ("the film titled {title} was released in 2019", 'The film titled "{title}" was released in 2019.'),
    ("we watched the series {title} last night", 'We watched the series "{title}" last night.'),
    ("the report is called {title}", 'The report is called "{title}".'),
    ("she named the boat {title}", 'She named the boat "{title}".'),
]


def words_only(text: str) -> str:
    return " ".join(match.group(0).lower() for match in WORD_RE.finditer(text))


def sentence_words(reference: str):
    return [match.group(0) for match in WORD_RE.finditer(reference)]


def cap_first(text: str) -> str:
    return text[:1].upper() + text[1:] if text else text


def filler_pair(reference: str, rng: random.Random) -> str:
    words = sentence_words(reference)
    if len(words) < 6:
        return ""
    raw = list(words)
    raw.insert(1, rng.choice(FILLERS))
    raw.insert(len(raw) - 2, rng.choice(DISCOURSE))
    return " ".join(raw)


def repair_pair(reference: str, rng: random.Random) -> str:
    words = sentence_words(reference)
    if len(words) < 7:
        return ""
    index = rng.randrange(3, len(words) - 1)
    raw = list(words)
    raw[index : index + 1] = [rng.choice(DISTRACTORS), "no", words[index]]
    return " ".join(raw)


def list_target(*, verb: str, items):
    head = f"{cap_first(verb)}:"
    body = "\n".join(f"• {item}," for item in items[:-1])
    tail = f"• {items[-1]}."
    raw = f"{verb} " + " ".join(items)
    return raw, f"{head}\n{body}\n{tail}"


def quote_pair(title: str, frame):
    raw_template, target_template = frame
    raw = raw_template.format(title=title)
    target = target_template.format(title=cap_first(title))
    return raw, target


def main():
    rng = random.Random(20261224)
    for split in ("train", "dev", "test"):
        base = ROOT / "pairs-words" / f"{split}.jsonl"
        out = ROOT / "pairs-en" / f"{split}.jsonl"
        out.parent.mkdir(parents=True, exist_ok=True)
        references = []
        with base.open(encoding="utf-8") as handle:
            for line in handle:
                row = json.loads(line)
                references.append(row["target_text"])
        rows = []
        # Base: real sentences, words in, punctuation and case out.
        for reference in references:
            rows.append({"id": None, "raw_text": words_only(reference), "target_text": reference, "class": "base"})
        # Fillers and self-corrections on a deterministic sample.
        sample = references if split != "train" else rng.sample(references, k=min(700, len(references)))
        for reference in sample:
            raw = filler_pair(reference, rng)
            if raw:
                rows.append({"raw_text": raw, "target_text": reference, "class": "filler"})
        sample = references if split != "train" else rng.sample(references, k=min(500, len(references)))
        for reference in sample:
            raw = repair_pair(reference, rng)
            if raw:
                rows.append({"raw_text": raw, "target_text": reference, "class": "repair"})
        # Paragraphs: two independent sentences joined with a blank line.
        paragraph_count = 500 if split == "train" else 120
        for _ in range(paragraph_count):
            first, second = rng.sample(references, k=2)
            target = f"{first}\n\n{second}"
            rows.append({"raw_text": words_only(target), "target_text": target, "class": "paragraph"})
        # Lists and quotes from procedural templates.
        list_count = 400 if split == "train" else 60
        for _ in range(list_count):
            raw, target = list_target(verb=rng.choice(LIST_VERBS), items=rng.choice(LIST_ITEMS))
            rows.append({"raw_text": raw, "target_text": target, "class": "list"})
        quote_count = 300 if split == "train" else 50
        for _ in range(quote_count):
            raw, target = quote_pair(rng.choice(TITLES), rng.choice(QUOTE_FRAMES))
            rows.append({"raw_text": raw, "target_text": target, "class": "quote"})
        with out.open("w", encoding="utf-8") as sink:
            for row in rows:
                if not row["raw_text"] or not row["target_text"]:
                    continue
                sink.write(json.dumps(row, ensure_ascii=False) + "\n")
        counts = {}
        for row in rows:
            counts[row["class"]] = counts.get(row["class"], 0) + 1
        print(f"{split}: {len(rows)} pairs {counts} -> {out}")


if __name__ == "__main__":
    main()
