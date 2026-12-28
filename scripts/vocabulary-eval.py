#!/usr/bin/env python3
"""Evaluate a portable VoiceDeck dictionary on JSONL fixtures (#358).

Usage:
    python3 scripts/vocabulary-eval.py \
        --dictionary benchmarks/vocabulary/dictionary.json \
        --fixtures benchmarks/vocabulary/fixtures.jsonl \
        --output benchmarks/vocabulary/results.json

The matcher mirrors the deterministic rules in src-tauri/src/dictionary.rs
(whole-token boundaries, CJK/no-space substrings, guard words for soundsLike,
fuzzy Latin terms >= 6 chars). The Rust test
`evaluation_fixtures_meet_recall_and_guard_targets` runs the same fixtures
through the real implementation and asserts the same targets.
"""
import argparse
import json
import re
import sys
import unicodedata

GUARD_WORDS = {
    "мир", "дом", "кот", "код", "ток", "тест", "дата", "файл", "слово", "дело",
    "время", "день", "год", "человек", "работа", "город", "друг", "окно", "стол",
    "стул", "книга", "письмо", "число", "имя", "путь", "шаг", "раз", "два", "три",
    "глаз", "рука", "нога", "вода", "огонь", "земля", "небо", "ночь", "утро",
    "вечер", "доктор", "врач", "учитель", "мастер", "урок", "the", "and", "for",
    "not", "you", "are", "this", "that", "with", "from", "have", "will", "word",
    "data", "file", "test", "code", "time", "day", "work", "home", "car", "cat",
    "dog", "box", "set", "get", "put", "key", "end", "new", "old", "one", "two",
    "run", "app", "use", "make", "take", "give", "come", "look", "name", "line",
    "text", "page", "note", "list", "call", "move", "play", "case", "part", "hand",
    "high", "long", "good", "year", "week", "room", "book", "door", "road", "tree",
    "blue", "red", "sun", "map", "plan", "form", "item", "user", "type", "size",
    "rate", "open", "read", "send", "show", "edit", "save", "load", "link", "site",
    "bank", "card", "mail", "news", "post", "chat", "team", "task", "cost", "tax",
    "law", "art", "job",
}


def nfc(value: str) -> str:
    return unicodedata.normalize("NFC", value)


def is_guard(word: str) -> bool:
    return word.strip().lower().replace("ё", "е") in GUARD_WORDS


def is_no_space(c: str) -> bool:
    cp = ord(c)
    return (
        0x0E00 <= cp <= 0x0E7F
        or 0x0E80 <= cp <= 0x0EFF
        or 0x1000 <= cp <= 0x109F
        or 0x1780 <= cp <= 0x17FF
        or 0x3040 <= cp <= 0x30FF
        or 0x3400 <= cp <= 0x4DBF
        or 0x4E00 <= cp <= 0x9FFF
        or 0xF900 <= cp <= 0xFAFF
        or 0xAC00 <= cp <= 0xD7AF
    )


def is_word_char(c: str) -> bool:
    return c.isalnum() and not is_no_space(c)


def is_latin(text: str) -> bool:
    return all(c.isascii() and (c.isalpha() or c.isdigit() or c in "-_.") for c in text)


def levenshtein(a: str, b: str) -> int:
    prev = list(range(len(b) + 1))
    for i, ca in enumerate(a, 1):
        cur = [i]
        for j, cb in enumerate(b, 1):
            cur.append(min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + (ca != cb)))
        prev = cur
    return prev[-1]


def build_rules(dictionary):
    rules = []

    def push(pattern, term, fuzzy=False):
        chars = [c.lower() for c in pattern]
        if not chars or any(existing[0] == chars for existing in rules):
            return
        rules.append((chars, term, fuzzy, len(rules)))

    for item in dictionary.get("terms", []):
        term = nfc(item["term"]).strip()
        fuzzy = (
            not any(c.isspace() for c in term)
            and is_latin(term.lower())
            and len(term) >= 6
        )
        push(term, term, fuzzy)
        for alias in item.get("soundsLike", []):
            alias = nfc(alias).strip()
            if not alias or len(alias) > 48:
                continue
            if is_guard(alias) and alias.lower() != term.lower():
                continue
            if len(alias) < 2:
                continue
            push(alias, term, False)
    for item in dictionary.get("replacements", []):
        heard = nfc(item["heard"]).strip()
        write = nfc(item.get("write", "")).strip()
        if heard:
            push(heard, write, False)
    # Stable: longest patterns first, then file order.
    rules.sort(key=lambda r: (-len(r[0]), r[3]))
    return rules


def boundary_ok(chars, start, end):
    before_ok = start == 0 or not is_word_char(chars[start - 1])
    after_ok = end >= len(chars) or not is_word_char(chars[end])
    return before_ok and after_ok


def matches_at(chars, start, rule):
    pattern = rule[0]
    end = start + len(pattern)
    if end > len(chars):
        return False
    if any(chars[i].lower() != pattern[i - start] for i in range(start, end)):
        return False
    return boundary_ok(chars, start, end)


def apply(text, rules, threshold=0.18):
    if not rules or not text:
        return text
    chars = list(text)
    out = []
    out_len = 0
    i = 0
    while i < len(chars):
        matched = None
        for rule in rules:
            if matches_at(chars, i, rule):
                matched = rule
                break
        if matched is not None:
            pattern, term, _, _order = matched
            length = len(pattern)
            if not term:
                nxt = i + length
                if ("".join(out) == "" or "".join(out).endswith(" ")) and nxt < len(chars) and chars[nxt] == " ":
                    nxt += 1
                i = nxt
                continue
            out.append(term)
            out_len += len(term)
            i += length
            continue
        at_token_start = i == 0 or not is_word_char(chars[i - 1])
        if at_token_start:
            token_end = i
            while token_end < len(chars) and not chars[token_end].isspace():
                token_end += 1
            token = "".join(chars[i:token_end])
            lead = 0
            while lead < len(token) and not token[lead].isalnum():
                lead += 1
            trail = 0
            while trail < len(token) - lead and not token[len(token) - 1 - trail].isalnum():
                trail += 1
            core_end = len(token) - trail
            core = token[lead:core_end]
            core_lower = core.lower()
            if len(core_lower) >= 6 and is_latin(core_lower):
                replacement = None
                for rule in rules:
                    pattern, term, fuzzy, _order = rule
                    if not fuzzy or not term:
                        continue
                    term_lower = term.lower()
                    if not core_lower or not term_lower or core_lower[0] != term_lower[0]:
                        continue
                    dist = levenshtein(core_lower, term_lower)
                    span = max(len(core_lower), len(term_lower), 1)
                    if dist > 0 and dist / span <= threshold:
                        replacement = term
                        break
                if replacement is not None:
                    out.append(token[:lead] + replacement + token[core_end:])
                    out_len += len(token[:lead] + replacement + token[core_end:])
                    i = token_end
                    continue
        out.append(chars[i])
        out_len += 1
        i += 1
    return "".join(out)


def evaluate(dictionary_path, fixtures_path, threshold=0.18):
    with open(dictionary_path, encoding="utf-8") as handle:
        dictionary = json.load(handle)
    if dictionary.get("format") != "voicedeck-dictionary" or dictionary.get("version") != 1:
        raise ValueError("not a voicedeck-dictionary v1 file")
    rules = build_rules(dictionary)
    total = exact = term_cases = term_recalled = guard_cases = guard_violations = 0
    failures = []
    with open(fixtures_path, encoding="utf-8") as handle:
        for line_no, line in enumerate(handle, 1):
            if not line.strip():
                continue
            fixture = json.loads(line)
            out = apply(nfc(fixture["input"]), rules, threshold)
            expected = nfc(fixture["expected"])
            total += 1
            if out == expected:
                exact += 1
            else:
                failures.append({"id": fixture.get("id"), "line": line_no, "got": out, "expected": expected})
            group = fixture.get("group")
            if group == "term":
                term_cases += 1
                terms = [nfc(t) for t in fixture.get("terms", [])]
                if all(term in out for term in terms):
                    term_recalled += 1
            if group == "guard":
                guard_cases += 1
                if out != nfc(fixture["input"]):
                    guard_violations += 1
    return {
        "schema": 1,
        "dictionary": "benchmarks/vocabulary/dictionary.json",
        "fixtures": "benchmarks/vocabulary/fixtures.jsonl",
        "cases": total,
        "exact_matches": exact,
        "exact_match_rate": round(exact / total, 4) if total else 0.0,
        "term_cases": term_cases,
        "term_recalled": term_recalled,
        "term_recall": round(term_recalled / term_cases, 4) if term_cases else 0.0,
        "guard_cases": guard_cases,
        "guard_violations": guard_violations,
        "false_replacement_rate": round(guard_violations / guard_cases, 4) if guard_cases else 0.0,
        "failures": failures,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dictionary", default="benchmarks/vocabulary/dictionary.json")
    parser.add_argument("--fixtures", default="benchmarks/vocabulary/fixtures.jsonl")
    parser.add_argument("--output")
    parser.add_argument("--strict", action="store_true", help="fail on any mismatch or guard hit")
    args = parser.parse_args()
    result = evaluate(args.dictionary, args.fixtures)
    text = json.dumps(result, ensure_ascii=False, indent=2) + "\n"
    if args.output:
        with open(args.output, "w", encoding="utf-8", newline="\n") as handle:
            handle.write(text)
    print(text, end="")
    if args.strict and (result["failures"] or result["guard_violations"] or result["term_recall"] < 1.0):
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
