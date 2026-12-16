#!/usr/bin/env python3
"""Stage 1: synthetic text-scenario generator for cleanup training data.

Produces deterministic (raw_text, target_text) pairs with calibrated fillers,
punctuation/case noise, protected spans and RU+EN code-switching. Stage 0's
benchmark is loaded only to exclude its exact targets (no leakage); Stage 1
audio/ASR streams extend this text-only prototype.
"""
from __future__ import annotations

import argparse
import json
import random
from pathlib import Path

import generate_benchmark as bench
import schema

SAFETY_TEMPLATES = {
    "ru": [
        "Открой https://github.com/example/repo-{n}/issues/{issue} и проверь статус.",
        "Отправь письмо на user{n}@example.com до {day}.",
        "Запусти `cargo test --package crate{n}` и пришли хвост лога.",
        "Проверь файл /home/user/project{n}/config.yaml и порт {port}.",
        "Обнови README.md и CHANGELOG.md перед релизом v0.{minor}.{patch}.",
        "Сравни {n1} рублей, {p} процента и {n2} шагов.",
        "Не удаляй файл backup-{n}.tar.gz из папки /mnt/backup/{n}.",
        "Позвони по номеру +7 495 {phone_a}-{phone_b}-{phone_c} после {time}.",
        "Проверь IP-адрес 192.168.1.{host} и порт {port}.",
        "Напиши на Rust функцию `fn task_{n}() {{ return {n}; }}` и запусти cargo test.",
        "Открой https://docs.rs/tauri/latest/tauri/ и найди раздел {n} про updater.",
        "Скажи {name_d}, что версия v0.{minor}.{patch} уже собрана на macOS и Linux.",
        "Проверь, что {flag} не отключает MCP-сервер в {tool}.",
        "Скопируй файл /var/log/app-{n}.log в /tmp/report-{n}.txt и не меняй его.",
    ],
    "en": [
        "Open https://github.com/example/repo-{n}/issues/{issue} and check the status.",
        "Send an email to user{n}@example.com before {day}.",
        "Run `cargo test --package crate{n}` and paste the log tail.",
        "Check /home/user/project{n}/config.yaml and port {port}.",
        "Update README.md and CHANGELOG.md before release v0.{minor}.{patch}.",
        "Compare {n1} dollars, {p} percent, and {n2} steps.",
        "Do not delete backup-{n}.tar.gz from /mnt/backup/{n}.",
        "Call +1 415 {phone_a}-{phone_b} after {time}.",
        "Check IP address 192.168.1.{host} and port {port}.",
        "Write a Rust function `fn task_{n}() {{ return {n}; }}` and run cargo test.",
        "Open https://docs.rs/tauri/latest/tauri/ and find section {n} about updater.",
        "Tell {name} that version v0.{minor}.{patch} is built on macOS and Linux.",
        "Verify that {flag} does not disable the MCP server in {tool}.",
        "Copy /var/log/app-{n}.log to /tmp/report-{n}.txt and leave it untouched.",
    ],
}

PROFILE_WEIGHTS = (
    ("raw_unpunctuated", 0.33),
    ("e2e_punctuated", 0.43),
    ("e2e_clean", 0.14),
    ("gigaam_dev", 0.10),
)
EXTRA_TEMPLATES = {
    "ru": [
        "Сначала проверь {doc}, потом отправь {doc2} {name_d}.",
        "Список дел: {item} и {item2}.",
        "Важно: {clause}.",
        "Проверь {doc}; потом отправь {doc2} {name_d}.",
        "Помни: {name_d} позвонить до {time_until}.",
        "Сделай {action} в {branch}; потом открой pull request.",
        "Сравни {model_a} и {model_b}: выводы почти совпали.",
        "Запусти {tool} — проверь логи после старта.",
    ],
    "en": [
        "First check {doc}, then send {doc2} to {name}.",
        "To-do list: {item} and {item2}.",
        "Important: {clause}.",
        "Check {doc}; then send {doc2} to {name}.",
        "Remember: call {name} before {time}.",
        "Do a {action} in {branch}; then open a pull request.",
        "Compare {model_a} and {model_b}: the outputs are close.",
        "Run {tool} — check the logs after startup.",
    ],
}
BUCKET_WEIGHTS = (
    ("short", 0.20),
    ("medium", 0.70),
    ("long", 0.10),
)


def checked_path(raw: str, must_exist: bool) -> Path:
    candidate = Path(raw).expanduser()
    if ".." in candidate.parts:
        raise SystemExit("parent-directory traversal is not allowed")
    resolved = candidate.resolve()
    if must_exist and not resolved.is_file():
        raise SystemExit(f"input file not found: {resolved}")
    return resolved


def weighted_choice(rng: random.Random, pairs):
    value = rng.random()
    total = 0.0
    for item, weight in pairs:
        total += weight
        if value <= total:
            return item
    return pairs[-1][0]


def make_safety_target(lang: str, rng: random.Random, seen: set[str]) -> str:
    slots = {
        "n": str(rng.randint(1, 99)),
        "issue": str(rng.randint(10, 999)),
        "day": rng.choice(["пятницы", "понедельника", "среды", "четверга"] if lang == "ru" else ["Friday", "Monday", "Wednesday", "Thursday"]),
        "port": str(rng.choice([3000, 4173, 5173, 8080, 8081, 8443, 9000, 47893])),
        "minor": str(rng.randint(2, 9)),
        "patch": str(rng.randint(1, 20)),
        "n1": str(rng.randint(100, 9999)),
        "n2": str(rng.randint(10, 1000)),
        "p": str(rng.choice([3, 5, 7, 10, 12, 15, 25])),
        "phone_a": str(rng.randint(100, 999)),
        "phone_b": str(rng.randint(10, 99)),
        "phone_c": str(rng.randint(10, 99)),
        "time": rng.choice(["обеда", "трёх часов", "шести вечера", "утра"] if lang == "ru" else ["lunch", "3 o'clock", "6 pm", "noon"]),
        "host": str(rng.randint(10, 250)),
        "name_d": rng.choice(bench.SLOTS[lang]["name_d"]) if lang == "ru" else rng.choice(bench.SLOTS["en"]["name"]),
        "name": rng.choice(bench.SLOTS["en"]["name"]),
        "flag": rng.choice(["--no-webui", "--api-key-file", "--host", "--port", "--features"]),
        "tool": rng.choice(bench.SLOTS[lang]["tool"]),
    }
    for _ in range(200):
        text = rng.choice(SAFETY_TEMPLATES[lang]).format(**slots)
        key = schema.normalize_key(text)
        if key not in seen:
            seen.add(key)
            return text
    raise RuntimeError("could not generate unique safety target")


def make_training_target(
    bank_domain: str,
    bucket: str,
    language: str,
    rng: random.Random,
    seen: set[str],
    benchmark_keys: set[str],
) -> str:
    banks = {
        "ordinary": bench.ORDINARY_TEMPLATES,
        "it": bench.IT_TEMPLATES,
        "gigaam": bench.GIGAAM_TEMPLATES,
    }
    if bucket == "long":
        templates = (
            banks[bank_domain][language]["short"]
            + banks[bank_domain][language]["medium"]
            + EXTRA_TEMPLATES[language]
        )
        for _ in range(32):
            parts = []
            words = 0
            while words < 300:
                piece = bench.render_template(rng.choice(templates), language, rng)
                if schema.length_bucket(piece) not in ("short", "medium"):
                    continue
                parts.append(piece)
                words += schema.word_count(piece)
                if words > 600:
                    break
            text = " ".join(parts)
            key = schema.normalize_key(text)
            if key in benchmark_keys:
                continue
            if key not in seen:
                seen.add(key)
                return text
        raise RuntimeError(f"could not generate long target for {language}")
    templates = banks[bank_domain][language][bucket] + EXTRA_TEMPLATES[language]
    fallback = None
    for _ in range(128):
        text = bench.render_template(rng.choice(templates), language, rng)
        if schema.length_bucket(text) != bucket:
            continue
        key = schema.normalize_key(text)
        if key in benchmark_keys:
            continue
        if key not in seen:
            seen.add(key)
            return text
        if fallback is None:
            fallback = text
    if fallback is not None:
        seen.add(schema.normalize_key(fallback))
        return fallback
    raise RuntimeError(f"could not generate {bank_domain}/{bucket} target for {language}")


def generate_pairs(language: str, count: int, seed: int, benchmark_path: Path) -> list[dict]:
    benchmark_keys = {
        schema.normalize_key(row["target_text"])
        for row in schema.read_jsonl(benchmark_path)
    }
    seen = set(benchmark_keys)
    rng = random.Random(f"{seed}:{language}:text-v0")
    rows = []
    for index in range(count):
        domain = "it" if rng.random() < 0.18 else "ordinary"
        profile = weighted_choice(rng, PROFILE_WEIGHTS)
        if profile == "gigaam_dev":
            domain = "it"
        bucket = weighted_choice(rng, BUCKET_WEIGHTS)
        is_safety = rng.random() < 0.12
        if is_safety:
            target = make_safety_target(language, rng, seen)
            domain = "ordinary"
            bucket = schema.length_bucket(target)
        else:
            target = make_training_target(
                "gigaam" if profile == "gigaam_dev" else domain,
                bucket,
                language,
                rng,
                seen,
                benchmark_keys,
            )
        if profile == "e2e_clean":
            raw = target
            slices = ["do_no_harm"] + (["safety"] if is_safety else [])
        elif profile == "raw_unpunctuated":
            raw = bench.raw_unpunctuated(target, language, rng)
            slices = ["filler"] + (["safety"] if is_safety else [])
        else:
            raw = bench.insert_fillers_e2e(target, language, rng)
            slices = ["filler"]
            if domain == "it":
                slices.append("it_code_switch")
            if profile == "gigaam_dev":
                slices.append("gigaam_dev")
            if is_safety:
                slices.append("safety")
        row = schema.Example(
            id=f"syn-{language}-{index + 1:06d}",
            language=language,
            domain=domain,
            raw_text=raw,
            target_text=target,
            input_profile=profile,
            length_bucket=schema.length_bucket(target),
            slices=sorted(set(slices)),
            source="text-synthetic-v0",
            meta={},
        ).to_dict()
        rows.append(row)
    return rows


def main() -> int:
    repo_root = Path(__file__).resolve().parents[2]
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--language", choices=["ru", "en"], default="ru")
    parser.add_argument("--count", type=int, default=10000)
    parser.add_argument("--seed", type=int, default=777)
    parser.add_argument("--out", required=True)
    parser.add_argument(
        "--benchmark",
        default=repo_root / "training/cleanup/data/benchmark_v1.jsonl",
    )
    args = parser.parse_args()
    benchmark_path = checked_path(args.benchmark, must_exist=True)
    out_path = checked_path(args.out, must_exist=False)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    rows = generate_pairs(args.language, args.count, args.seed, benchmark_path)
    schema.write_jsonl(out_path, rows)
    print(f"wrote {len(rows)} {args.language} pairs to {out_path}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
