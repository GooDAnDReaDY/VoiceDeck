#!/usr/bin/env python3
"""Generate the frozen live-style quote benchmark (v19).

The cases mirror real GigaAM/ASR output: already punctuated and capitalized
raw text, straight double quotes emitted by the recognizer, continuation
clauses after quoted spans, unseen single-word company/project names, and
technical-token negatives. Every row must round-trip through align_pair and
cleanup_from_labels before it is written.
"""
from __future__ import annotations

import json
from pathlib import Path

import align_labels as align


HERE = Path(__file__).resolve().parent
OUT = HERE / "data" / "benchmark_live_v19.jsonl"

COMPANIES = [
    "Яндекс", "Аэрофлот", "Тинькофф", "Озон", "VK", "МТС", "Билайн",
    "Газпром", "Лукойл", "Росатом", "Сбер", "Авито", "Мегафон",
    "Wildberries", "Ростелеком", "Норникель", "Роснефть", "Северсталь",
    "Сибур", "Полюс",
]
PROJECTS = [
    "Северный поток", "Золотая осень", "Тихий океан", "Новая эра",
    "Белый ветер", "Серебряный бор", "Лунная дорога", "Зелёная долина",
    "Голубой экран", "Огненный цветок", "Атлантида", "Меркурий",
    "Феникс", "Орион", "Альбатрос", "Кристалл", "Галактика", "Эверест",
    "Атлас", "Компас",
]
PASSWORDS = [
    "Роза 7 7", "Лаванда 9 4", "Фиалка 3 8", "Жасмин 12", "Мята 55",
    "Кедр 19", "Липа 2027", "Берёза 44", "Ромашка 21", "Подснежник 8",
]
PHRASES = [
    "Я приеду завтра", "Мы всё обсудим завтра", "Он перезвонит после обеда",
    "Встреча перенесена на пятницу", "Отчёт уже готов", "Я всё проверю вечером",
    "Проект готов к запуску", "Задача выполнена", "Я вернусь через час",
    "Мы начинаем в девять",
]
CITIES = ["Москве", "Казани", "Самаре", "Перми", "Туле", "Сочи", "Омске", "Уфе"]

rows: list[dict] = []


def add(raw: str, target: str, category: str, note: str = "") -> None:
    labels = align.align_pair(raw, target)
    rebuilt = align.cleanup_from_labels(raw, labels)
    if rebuilt != target:
        raise RuntimeError(
            f"roundtrip mismatch in {category}: raw={raw!r} target={target!r} rebuilt={rebuilt!r}"
        )
    rows.append(
        {
            "id": f"live-v19-{len(rows) + 1:03d}",
            "language": "ru",
            "domain": "ordinary",
            "length_bucket": "medium",
            "input_profile": "e2e_punctuated",
            "slices": ["live_v19", category],
            "source": "cleanup-live-v19",
            "raw_text": raw,
            "target_text": target,
            "meta": {"note": note} if note else {},
        }
    )


# Exact live-acceptance phrases from the 2026-12-18 ru-v18 test build.
add(
    "Слушай, завтра в 10:30 встреча перенесена на 15 марта.",
    "Слушай, завтра в 10:30 встреча перенесена на 15 марта.",
    "live_core",
)
add(
    "Я написал, что отчёт готов, но не отправил.",
    "Я написал, что отчёт готов, но не отправил.",
    "live_core",
)
add(
    "Запиши, что пароль от Wi-Fi Роза 7 7, телефон офиса: +7 512 34567.",
    "Запиши, что пароль от Wi-Fi «Роза 7 7», телефон офиса: +7 512 34567.",
    "live_core",
)
add(
    'Он сказал: "Я приеду завтра", - и улыбнулся.',
    'Он сказал: "Я приеду завтра", и улыбнулся.',
    "live_core",
)
add(
    'Компания Яндекс представила проект "Северный поток".',
    'Компания «Яндекс» представила проект "Северный поток".',
    "live_core",
)
add(
    "Открой файл cleanup int 8 и проверь ветку cleanup runtime.",
    "Открой файл cleanup int 8 и проверь ветку cleanup runtime.",
    "live_core",
)
add(
    "В книге Мастер и Маргарита есть интересная глава.",
    "В книге «Мастер и Маргарита» есть интересная глава.",
    "title_unseen",
)
add(
    "Запиши, что пароль от Wi-Fi мята семь.",
    "Запиши, что пароль от Wi-Fi «мята семь».",
    "password_word_number",
)
add(
    "Запиши, что пароль от Wi-Fi, мята 5 5 5, телефон офиса: +7 5 1 2 3 4 5 6 7.",
    "Запиши, что пароль от Wi-Fi «мята 5 5 5», телефон офиса: +7 5 1 2 3 4 5 6 7.",
    "password_comma",
)

# Unseen single-word company names in punctuated clean-ASR raw text.
for i, company in enumerate(COMPANIES):
    city = CITIES[i % len(CITIES)]
    target = f"Компания «{company}» открыла новый офис в {city}."
    raw = target.replace(f"«{company}»", company)
    add(raw, target, "company_unseen")

for i, company in enumerate(COMPANIES[:10]):
    target = f"Компания «{company}» представила новый продукт."
    raw = target.replace(f"«{company}»", company)
    add(raw, target, "company_unseen")

# Two quote spans in a sentence: both unquoted and one already ASCII-quoted.
for i in range(10):
    company = COMPANIES[(i + 10) % len(COMPANIES)]
    project = PROJECTS[i]
    target = f"Компания «{company}» представила проект «{project}»."
    raw = target.replace(f"«{company}»", company).replace(f"«{project}»", project)
    add(raw, target, "two_spans_unseen")

for i in range(10):
    company = COMPANIES[(i + 5) % len(COMPANIES)]
    project = PROJECTS[(i + 10) % len(PROJECTS)]
    raw = f'Компания {company} представила проект "{project}".'
    target = f'Компания «{company}» представила проект "{project}".'
    add(raw, target, "partial_quoted")

# Project names alone and after a project cue.
for i, project in enumerate(PROJECTS[:10]):
    target = f"Название проекта — «{project}»."
    raw = target.replace(f"«{project}»", project)
    add(raw, target, "project_unseen")

for i, project in enumerate(PROJECTS[10:]):
    target = f"Мы обсудили проект «{project}» на встрече."
    raw = target.replace(f"«{project}»", project)
    add(raw, target, "project_unseen")

# Password in a longer sentence with a continuation clause.
for i, password in enumerate(PASSWORDS):
    phone = f"+7 495 12{i % 10}-45-{10 + i % 89}"
    target = f"Запиши, что пароль от Wi-Fi «{password}», телефон офиса: {phone}."
    raw = target.replace(f"«{password}»", password)
    add(raw, target, "password_continuation")

for i, password in enumerate(PASSWORDS[:5]):
    target = f"Пароль от Wi-Fi «{password}», телефон офиса: +7 495 123-45-67."
    raw = target.replace(f"«{password}»", password)
    add(raw, target, "password_continuation")

# Direct speech: unquoted clean raw and raw with ASR straight quotes + dash.
for phrase in PHRASES:
    target = f"Он сказал: «{phrase}», и улыбнулся."
    raw = target.replace(f"«{phrase}»", phrase)
    add(raw, target, "direct_speech")

for phrase in PHRASES:
    raw = f'Он сказал: "{phrase}", - и улыбнулся.'
    target = f'Он сказал: "{phrase}", и улыбнулся.'
    add(raw, target, "direct_speech_straight")

for phrase in PHRASES[:5]:
    target = f"Она ответила: «{phrase}» и вышла из комнаты."
    raw = target.replace(f"«{phrase}»", phrase)
    add(raw, target, "direct_speech")

# Technical-token negatives: never wrap broken filenames or version fragments.
for raw in [
    "Открой файл cleanup int 8 и проверь ветку cleanup runtime.",
    "Открой файл module int 4 и проверь ветку release candidate.",
    "Проверь файл config.yaml и отправь отчёт.",
    "Проверь файл build log 2 и запусти финальную сборку.",
    "Обнови файл Docker Compose и проверь логи.",
    "Проверь сборку React после обновления.",
    "Запусти FastAPI и проверь логи.",
    "Обнови Redis перед релизом.",
    "Открой агент Claude Code и проверь настройки.",
    "Проверь ветку cleanup-runtime после обновления.",
]:
    if raw == "Открой файл cleanup int 8 и проверь ветку cleanup runtime.":
        continue  # already added as live_core
    add(raw, raw, "technical_negative")

OUT.parent.mkdir(parents=True, exist_ok=True)
with OUT.open("w", encoding="utf-8") as handle:
    for row in rows:
        handle.write(json.dumps(row, ensure_ascii=False) + "\n")
print(f"wrote {len(rows)} live-style rows to {OUT}")
