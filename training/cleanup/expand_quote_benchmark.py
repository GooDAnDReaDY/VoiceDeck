#!/usr/bin/env python3
"""Expand the v18 quote benchmark from 24 to ~120 deterministic cases.

Existing rows are kept; rows with ids starting with ``q18x-`` are regenerated.
Every new target must round-trip through ``align_pair`` and
``cleanup_from_labels`` before it is written, so benchmark targets stay
consistent with the decoder rules.
"""
from __future__ import annotations

import json
import random
from pathlib import Path

import align_labels as align
import generate_benchmark as bench
import schema

HERE = Path(__file__).resolve().parent
DATA_PATH = HERE / "data" / "benchmark_quotes_v18.jsonl"

# (category, target, raw_profile, raw_override_or_None)
NEW_CASES: list[tuple[str, str, str, str | None]] = [
    # --- Companies / projects / titles ------------------------------------
    ("company", "Компания «Горизонт» открыла новый офис в Самаре.", "raw_unpunctuated", None),
    ("company", "Компания «Вектор» представила новый продукт.", "raw_unpunctuated", None),
    ("company", "Компания «Импульс» арендовала помещение в Москве.", "raw_unpunctuated", None),
    ("company", "Компания «Радуга» запустила новый сервис.", "e2e_punctuated", None),
    ("company", "Компания «Спутник» подписала договор с партнёрами.", "raw_unpunctuated", None),
    ("company", "В отчёте упоминается компания «Магнит».", "raw_unpunctuated", None),
    ("company", "Мы обсудили предложение компании «Орбита».", "raw_unpunctuated", None),
    ("company", "Сотрудники компании «Факел» переехали в новый офис.", "e2e_punctuated", None),
    ("project", "Проект «Новый горизонт» запущен в работу.", "raw_unpunctuated", None),
    ("project", "Проект «Тихий сад» получил поддержку.", "raw_unpunctuated", None),
    ("project", "Мы обсудили проект «Умный дом».", "raw_unpunctuated", None),
    ("project", "Название проекта — «Утренний свет».", "raw_unpunctuated", None),
    ("project", "Название проекта — «Вектор роста».", "e2e_punctuated", None),
    ("company", "Компания «Альфа» и проект «Новый горизонт» упомянуты в статье.", "raw_unpunctuated", None),
    # --- Books / articles / films -----------------------------------------
    ("book", "В книге «Отцы и дети» есть интересная глава.", "raw_unpunctuated", None),
    ("book", "В книге «Герой нашего времени» говорится о дружбе.", "raw_unpunctuated", None),
    ("book", "Найди книгу «Преступление и наказание» в библиотеке.", "raw_unpunctuated", None),
    ("book", "Мы обсудили книгу «Вишнёвый сад».", "e2e_punctuated", None),
    ("book", "В книге «Война и мир» описана эпоха.", "raw_unpunctuated", None),
    ("book", "Найди книгу «Мастер и Маргарита» в библиотеке.", "raw_unpunctuated", None),
    ("book", "В журнале «Наука и жизнь» вышла статья.", "raw_unpunctuated", None),
    ("article", "В статье «Русская зима» говорится о традициях.", "raw_unpunctuated", None),
    ("article", "В статье «Новый взгляд» рассказывается о технологиях.", "raw_unpunctuated", None),
    ("article", "Он прочитал статью «Тихий берег».", "raw_unpunctuated", None),
    ("film", "Мы посмотрели фильм «Служебный роман» вчера вечером.", "raw_unpunctuated", None),
    ("film", "Мы посмотрели фильм «Ирония судьбы» вчера вечером.", "raw_unpunctuated", None),
    ("film", "Мы обсудили фильм «Москва слезам не верит».", "raw_unpunctuated", None),
    ("film", "Мы обсудили фильм «Белое солнце пустыни».", "raw_unpunctuated", None),
    ("film", "Найди фильм «В бой идут одни старики» в каталоге.", "raw_unpunctuated", None),
    ("film", "Он включил фильм «Любовь и голуби».", "raw_unpunctuated", None),
    ("film", "Мы посмотрели фильм «Девчата» вчера вечером.", "e2e_punctuated", None),
    ("film", "Мы посмотрели фильм «Карнавал» вчера вечером.", "raw_unpunctuated", None),
    # --- Files / words / passwords / messages -----------------------------
    ("file", "Он открыл файл «Северный ветер» и проверил настройки.", "raw_unpunctuated", None),
    ("file", "Сохрани документ под названием «Умный дом».", "raw_unpunctuated", None),
    ("file", "Сохрани документ под названием «Новый горизонт» и отправь Анне.", "raw_unpunctuated", None),
    ("word", "Слово «компилятор» пишется с двумя буквами.", "raw_unpunctuated", None),
    ("word", "Слово «процессор» пишется с двумя буквами.", "raw_unpunctuated", None),
    ("word", "Слово «маркетинг» пишется с двумя буквами.", "e2e_punctuated", None),
    ("password", "Запиши, что пароль от Wi-Fi — «сосна 42».", "raw_unpunctuated", None),
    ("password", "Запиши, что пароль от Wi-Fi — «ключ 314».", "e2e_punctuated", None),
    ("password", "Напомни, что пароль от Wi-Fi — «весна 2025».", "raw_unpunctuated", None),
    ("password", "Кодовое слово для входа — «кот 2026».", "raw_unpunctuated", None),
    ("message", "Отправь сообщение с текстом «Встреча перенесена на пятницу» Анне.", "raw_unpunctuated", None),
    ("message", "Отправь сообщение с текстом «Задача выполнена» Сергею.", "e2e_punctuated", None),
    # --- Direct speech -----------------------------------------------------
    ("direct_speech", "Он сказал: «Я вернусь вечером».", "raw_unpunctuated", None),
    ("direct_speech", "Она сказала: «Я всё проверю вечером».", "raw_unpunctuated", None),
    ("direct_speech", "Он ответил: «Данные сохранены».", "raw_unpunctuated", None),
    ("direct_speech", "Она ответила: «Проект готов к запуску».", "e2e_punctuated", None),
    ("direct_speech", "Он произнёс: «Мы начинаем в девять».", "raw_unpunctuated", None),
    ("direct_speech", "Она прошептала: «Встреча перенесена на пятницу».", "raw_unpunctuated", None),
    ("direct_speech", "Я подумал: «Нужно купить билеты».", "raw_unpunctuated", None),
    ("direct_speech", "Скажи: «Всё готово к встрече».", "raw_unpunctuated", None),
    ("direct_speech", "Передай: «План уже утверждён».", "e2e_punctuated", None),
    ("direct_speech", "Он сказал: «Я вернусь через час» и улыбнулся.", "raw_unpunctuated", None),
    ("direct_speech", "Она сказала: «Я всё проверю вечером» и вышла из комнаты.", "raw_unpunctuated", None),
    ("direct_speech", "Он сказал: «Мы всё обсудим завтра» и повесил трубку.", "e2e_punctuated", None),
    ("direct_speech", "В письме написано: «Встреча перенесена на пятницу».", "raw_unpunctuated", None),
    ("direct_speech", "На экране появилось сообщение: «Задача выполнена».", "raw_unpunctuated", None),
    ("direct_speech", "Он крикнул: «Я приду через час».", "raw_unpunctuated", None),
    ("direct_speech", "Она заметила: «Отчёт лежит на столе».", "e2e_punctuated", None),
    ("direct_speech", "Он добавил: «Решение уже принято».", "raw_unpunctuated", None),
    ("direct_speech", "Он сказал: «Тише едешь, дальше будешь».", "raw_unpunctuated", None),
    ("direct_speech", "Он сказал: «Я приду после обеда» и улыбнулся.", "raw_unpunctuated", None),
    ("direct_speech", "Она сказала: «Отчёт уже готов» и вышла из комнаты.", "raw_unpunctuated", None),
    ("direct_speech", "Он ответил: «Я перезвоню через час».", "e2e_punctuated", None),
    ("direct_speech", "Она прошептала: «Нужно проверить отчёт».", "raw_unpunctuated", None),
    # --- Citations with commas ---------------------------------------------
    ("citation", "Прочитай цитату: «Семь раз отмерь, один раз отрежь».", "raw_unpunctuated", None),
    ("citation", "Прочитай цитату: «Всё хорошо, что хорошо кончается».", "raw_unpunctuated", None),
    ("citation", "Он прочитал цитату: «Доверяй, но проверяй».", "e2e_punctuated", None),
    ("citation", "Прочитай цитату: «Тише едешь, дальше будешь».", "raw_unpunctuated", None),
    # --- Multiple quotes ----------------------------------------------------
    ("multi_quote", "В отчёте упоминается компания «Горизонт» и её проект «Северный ветер».", "raw_unpunctuated", None),
    ("multi_quote", "Он открыл файл «Тихий сад» и сохранил документ «Умный дом».", "raw_unpunctuated", None),
    ("multi_quote", "В книге «Отцы и дети» и фильме «Девчата» есть общие темы.", "e2e_punctuated", None),
    # --- Existing quotes and do-no-harm ------------------------------------
    ("existing_quotes", 'Он открыл "Проводник", потом закрыл.', "e2e_clean", 'Он открыл "Проводник", потом закрыл.'),
    ("existing_quotes", "Она сказала: «Всё готово к встрече».", "e2e_clean", "Она сказала: «Всё готово к встрече»."),
    ("existing_quotes", "Компания «Вектор» открыла новый офис в Москве.", "e2e_clean", "Компания «Вектор» открыла новый офис в Москве."),
    ("existing_quotes", "В статье «Новый взгляд» говорится о технологиях.", "e2e_clean", "В статье «Новый взгляд» говорится о технологиях."),
    ("do_no_harm", "Отправь договор Сергею и попроси подтвердить получение.", "e2e_punctuated", None),
    ("do_no_harm", "Обнови файл Docker Compose и проверь логи.", "e2e_punctuated", None),
    ("do_no_harm", "Запусти агент Claude Code и проверь настройки.", "raw_unpunctuated", None),
    ("do_no_harm", "Проверь сборку React после обновления.", "raw_unpunctuated", None),
    ("do_no_harm", "Первым делом проверь договор.", "e2e_punctuated", None),
    ("do_no_harm", "В двух тысячах двадцать шестом году мы начали проект.", "raw_unpunctuated", None),
    ("do_no_harm", "За один раз всё не переделаешь.", "e2e_punctuated", None),
    ("do_no_harm", "Пароль от Wi-Fi — сосна 42.", "e2e_punctuated", "Пароль от Wi-Fi — сосна 42."),
    ("do_no_harm", "Скажи Ольге, что Иван Петрович перезвонит после обеда.", "raw_unpunctuated", None),
    ("do_no_harm", "Он сказал правду и ушёл.", "e2e_punctuated", None),
    ("do_no_harm", "Она сказала спасибо и вышла из комнаты.", "raw_unpunctuated", None),
    ("do_no_harm", "Название проекта обсудим завтра.", "e2e_punctuated", None),
    ("do_no_harm", "Мы посмотрели фильм вчера вечером.", "raw_unpunctuated", None),
    ("do_no_harm", "В книге есть интересная глава.", "e2e_punctuated", None),
    ("do_no_harm", "Открой таблицу и пришли Дмитрию.", "raw_unpunctuated", None),
    ("do_no_harm", "Проверь отчёт, но не отправляй.", "e2e_punctuated", None),
    ("do_no_harm", "Мы обсудили договор и перешли к следующему пункту.", "raw_unpunctuated", None),
    ("do_no_harm", "Запусти FastAPI и проверь логи.", "e2e_punctuated", None),
    ("do_no_harm", "Обнови Redis перед релизом.", "raw_unpunctuated", None),
    ("do_no_harm", "Проверь конфигурацию Terraform после обновления.", "e2e_punctuated", None),
]


def main() -> int:
    existing = []
    if DATA_PATH.is_file():
        for line in DATA_PATH.read_text(encoding="utf-8").splitlines():
            if not line.strip():
                continue
            row = json.loads(line)
            if not row["id"].startswith("q18x-"):
                existing.append(row)
    seen = {schema.normalize_key(row["target_text"]) for row in existing}
    rows = list(existing)
    skipped = []
    for index, (category, target, profile, raw_override) in enumerate(NEW_CASES, start=1):
        key = schema.normalize_key(target)
        if key in seen:
            skipped.append((category, target, "duplicate target"))
            continue
        rng = random.Random(f"quotes-v18x:{index}:{target}")
        if raw_override is not None:
            raw = raw_override
        elif profile == "raw_unpunctuated":
            raw = bench.raw_unpunctuated(target, "ru", rng)
        elif profile == "e2e_punctuated":
            raw = bench.insert_fillers_e2e(target, "ru", rng)
            if "«" in raw or "»" in raw:
                raw = raw.replace("«", "").replace("»", "")
        else:
            raw = target
        labels = align.align_pair(raw, target)
        cleaned = align.cleanup_from_labels(raw, labels)
        if cleaned != target:
            skipped.append((category, target, f"roundtrip mismatch: {cleaned!r}"))
            continue
        seen.add(key)
        rows.append(
            {
                "id": f"q18x-{index:03d}",
                "language": "ru",
                "domain": "ordinary",
                "length_bucket": schema.length_bucket(target),
                "input_profile": profile,
                "slices": ["quotes" if category != "do_no_harm" else "do_no_harm", category],
                "source": "cleanup-quotes-v18x",
                "raw_text": raw,
                "target_text": target,
                "meta": {"category": category},
            }
        )
    DATA_PATH.write_text(
        "".join(json.dumps(row, ensure_ascii=False) + "\n" for row in rows),
        encoding="utf-8",
    )
    print(f"wrote {len(rows)} quote benchmark rows ({len(existing)} existing, {len(rows)-len(existing)} new)")
    if skipped:
        print(f"skipped {len(skipped)} cases:")
        for category, target, reason in skipped:
            print(f"  [{category}] {target} -> {reason}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
