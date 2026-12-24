#!/usr/bin/env python3
"""Move the reference punctuation and case onto the ASR words.

The label aligner can only express punctuation, case, deletions and repairs;
FLEURS references differ from our ASR output in word choice too, so most rows
fail to reconstruct and are dropped. Aligning the reference onto the ASR
words first keeps every clip: the target then differs from the raw text only
in what the cleanup model is supposed to fix.
"""
import difflib
import json
import re
from pathlib import Path

ROOT = Path("/home/vadim/vd-data-en")
WORD_RE = re.compile(r"[^\W_]+", re.UNICODE)


def split_tokens(text):
    """Tokens with their trailing punctuation, whitespace preserved."""
    tokens = []
    for chunk in text.split():
        match = WORD_RE.search(chunk)
        if not match:
            # Pure punctuation chunk: attach to the previous token.
            if tokens:
                tokens[-1]["punct"] += chunk
            continue
        tokens.append(
            {
                "word": match.group(0),
                "prefix": chunk[: match.start()],
                "punct": chunk[match.end():],
            }
        )
    return tokens


def norm(word):
    return word.lower().replace("ё", "е")


def project(raw, reference):
    raw_tokens = split_tokens(raw)
    ref_tokens = split_tokens(reference)
    matcher = difflib.SequenceMatcher(
        None,
        [norm(t["word"]) for t in raw_tokens],
        [norm(t["word"]) for t in ref_tokens],
        autojunk=False,
    )
    for block in matcher.get_matching_blocks():
        for offset in range(block.size):
            raw_token = raw_tokens[block.a + offset]
            ref_token = ref_tokens[block.b + offset]
            word = raw_token["word"]
            if ref_token["word"][:1].isupper():
                word = word[:1].upper() + word[1:]
            if len(ref_token["word"]) > 1 and ref_token["word"].isupper():
                word = word.upper()
            raw_token["word"] = word
            raw_token["punct"] = ref_token["punct"]
            raw_token["prefix"] = ref_token["prefix"]
    parts = []
    for token in raw_tokens:
        parts.append(" " + token["prefix"] + token["word"] + token["punct"])
    return "".join(parts).strip()


def main():
    for split in ("train", "dev", "test"):
        source = ROOT / "asr" / f"{split}.jsonl"
        out = ROOT / "pairs-projected" / f"{split}.jsonl"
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
