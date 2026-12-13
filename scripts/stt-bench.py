#!/usr/bin/env python3
"""STT benchmark harness (#279, #59).

Modes:
  * score results JSONL:  python3 scripts/stt-bench.py --results benchmarks/results/x.jsonl
  * run a command:        python3 scripts/stt-bench.py --run --manifest m.jsonl \\
                          --cmd "voicedeck-cli --json {audio}"
  * self-test:            python3 scripts/stt-bench.py --self-test

A results row is {audio, reference, hypothesis, duration_ms?, compute_ms?}.
WER/CER are corpus-level (total edits over total reference units); RTF is
compute time over audio duration when both are present.
"""
import argparse
import json
import shlex
import subprocess
import sys
import unicodedata


def normalize(text):
    text = unicodedata.normalize("NFKC", text).lower()
    cleaned = "".join(ch if ch.isalnum() or ch.isspace() else " " for ch in text)
    return " ".join(cleaned.split())


def edit_distance(left, right):
    if len(left) < len(right):
        left, right = right, left
    previous = list(range(len(right) + 1))
    for i, left_item in enumerate(left, 1):
        current = [i]
        for j, right_item in enumerate(right, 1):
            current.append(
                min(
                    previous[j] + 1,
                    current[j - 1] + 1,
                    previous[j - 1] + (left_item != right_item),
                )
            )
        previous = current
    return previous[-1]


def word_units(text):
    return normalize(text).split()


def char_units(text):
    return list(normalize(text).replace(" ", ""))


def ratio(edits, units):
    if units:
        return edits / units
    return 0.0


def score_rows(rows):
    total_word_edits = 0
    total_words = 0
    total_char_edits = 0
    total_chars = 0
    compute_ms = 0
    audio_ms = 0
    entries = []
    for row in rows:
        reference = row.get("reference") or ""
        hypothesis = row.get("hypothesis") or ""
        ref_words = word_units(reference)
        ref_chars = char_units(reference)
        word_edits = edit_distance(ref_words, word_units(hypothesis))
        char_edits = edit_distance(ref_chars, char_units(hypothesis))
        total_word_edits += word_edits
        total_words += len(ref_words)
        total_char_edits += char_edits
        total_chars += len(ref_chars)
        compute = row.get("compute_ms")
        audio = row.get("duration_ms")
        if isinstance(compute, (int, float)) and isinstance(audio, (int, float)):
            compute_ms += compute
            audio_ms += audio
        entries.append(
            {
                "audio": row.get("audio") or "",
                "wer": round(ratio(word_edits, len(ref_words)), 4),
                "cer": round(ratio(char_edits, len(ref_chars)), 4),
                "reference": reference,
                "hypothesis": hypothesis,
            }
        )
    return {
        "entries": len(rows),
        "wer": round(ratio(total_word_edits, total_words), 4),
        "cer": round(ratio(total_char_edits, total_chars), 4),
        "rtf": round(compute_ms / audio_ms, 3) if audio_ms else None,
        "details": entries,
    }


def markdown_table(report, name):
    rtf = "—" if report["rtf"] is None else "{:.3f}".format(report["rtf"])
    lines = [
        "| Benchmark | Entries | WER | CER | RTF |",
        "| --- | ---: | ---: | ---: | ---: |",
        "| {} | {} | {:.2%} | {:.2%} | {} |".format(
            name, report["entries"], report["wer"], report["cer"], rtf
        ),
    ]
    return "\n".join(lines)


def read_jsonl(path):
    rows = []
    with open(path, encoding="utf-8") as handle:
        for line in handle:
            line = line.strip()
            if line:
                rows.append(json.loads(line))
    return rows


def run_manifest(manifest, command):
    results = []
    for entry in read_jsonl(manifest):
        rendered = command.format(audio=entry.get("audio", ""))
        completed = subprocess.run(
            shlex.split(rendered), capture_output=True, text=True, timeout=1800
        )
        if completed.returncode != 0:
            raise SystemExit(
                "command failed for {}: {}".format(entry.get("audio"), completed.stderr)
            )
        stdout = completed.stdout.strip()
        text = stdout
        compute_ms = None
        try:
            payload = json.loads(stdout)
            text = payload.get("text", "")
            compute_ms = payload.get("compute_ms")
        except json.JSONDecodeError:
            pass
        results.append(
            {
                "audio": entry.get("audio"),
                "reference": entry.get("reference", ""),
                "hypothesis": text,
                "duration_ms": entry.get("duration_ms"),
                "compute_ms": compute_ms,
            }
        )
    return results


def self_test():
    assert normalize(" Hello,  WORLD! ") == "hello world"
    assert edit_distance(["a"], ["a"]) == 0
    assert edit_distance(["a", "b"], ["a", "x"]) == 1
    assert ratio(0, 0) == 0.0
    report = score_rows(
        [
            {"reference": "hello world", "hypothesis": "hello world"},
            {"reference": "one two three", "hypothesis": "one three"},
        ]
    )
    assert report["entries"] == 2
    assert abs(report["wer"] - 1 / 5) < 1e-9, report["wer"]
    assert report["rtf"] is None
    timed = score_rows(
        [{"reference": "a", "hypothesis": "a", "compute_ms": 500, "duration_ms": 1000}]
    )
    assert timed["rtf"] == 0.5
    print("stt-bench self-test: ok")


def main():
    parser = argparse.ArgumentParser(description="STT benchmark harness")
    parser.add_argument("--results", help="JSONL with reference and hypothesis rows")
    parser.add_argument("--run", action="store_true", help="run a command per manifest row")
    parser.add_argument("--manifest", help="JSONL with audio and reference rows")
    parser.add_argument("--cmd", help="command template; {audio} is substituted")
    parser.add_argument("--name", default="benchmark", help="table row label")
    parser.add_argument("--json", help="write the full report to this file")
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()

    if args.self_test:
        self_test()
        return 0

    if args.run:
        if not args.manifest or not args.cmd:
            parser.error("--run needs --manifest and --cmd")
        rows = run_manifest(args.manifest, args.cmd)
    elif args.results:
        rows = read_jsonl(args.results)
    else:
        parser.error("pass --results, --run or --self-test")

    report = score_rows(rows)
    if args.json:
        with open(args.json, "w", encoding="utf-8") as handle:
            json.dump(report, handle, indent=2, ensure_ascii=False)
            handle.write("\n")
        print("report written to {}".format(args.json))
    print(markdown_table(report, args.name))
    return 0


if __name__ == "__main__":
    sys.exit(main())
