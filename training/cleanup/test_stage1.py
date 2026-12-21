"""Unit tests for Stage 1 helpers (no model download/audio generation)."""
from __future__ import annotations

import json
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import build_stage1_pairs as stage1_pairs  # noqa: E402
import prepare_silero_scenarios as scenario_gen  # noqa: E402
import prepare_silero_segments as segment_gen  # noqa: E402
import synthesize_silero as silero_synth  # noqa: E402
import transcribe_asr as asr_driver  # noqa: E402


class SileroSynthesisPlanTests(unittest.TestCase):
    def test_load_scenarios_accepts_raw_text_and_target(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "scenarios.jsonl"
            path.write_text(
                "\n".join(
                    [
                        json.dumps(
                            {
                                "id": "demo-1",
                                "language": "ru",
                                "raw_text": "ну проверь файл",
                                "target_text": "Проверь файл.",
                            },
                            ensure_ascii=False,
                        ),
                        "",
                        json.dumps(
                            {
                                "id": "demo-2",
                                "speak_text": "эм открой GitHub",
                                "reference": "Открой GitHub.",
                                "meta": {"slice": "test"},
                            },
                            ensure_ascii=False,
                        ),
                    ]
                )
                + "\n",
                encoding="utf-8",
            )
            rows = silero_synth.load_scenarios(path)
            self.assertEqual([row["id"] for row in rows], ["demo-1", "demo-2"])
            self.assertEqual(rows[0]["reference"], "Проверь файл.")
            self.assertEqual(rows[1]["speak_text"], "эм открой GitHub")
            self.assertEqual(rows[1]["meta"], {"slice": "test"})

    def test_load_scenarios_rejects_bad_id_and_language(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "bad.jsonl"
            path.write_text(
                json.dumps({"id": "../escape", "raw_text": "ну привет"}) + "\n",
                encoding="utf-8",
            )
            with self.assertRaises(SystemExit):
                silero_synth.load_scenarios(path)
            path.write_text(
                json.dumps({"id": "en-1", "language": "en", "raw_text": "hello"}) + "\n",
                encoding="utf-8",
            )
            with self.assertRaises(SystemExit):
                silero_synth.load_scenarios(path)

    def test_voice_selection_is_deterministic_and_validated(self):
        voices = ["ru_a", "ru_b", "ru_c"]
        first = silero_synth.select_voice_for_row(voices, "random", 783, "demo-1")
        second = silero_synth.select_voice_for_row(voices, "random", 783, "demo-1")
        self.assertEqual(first, second)
        self.assertIn(first, voices)
        self.assertEqual(
            silero_synth.select_voice_for_row(voices, "ru_b", 783, "demo-1"), "ru_b"
        )
        with self.assertRaises(SystemExit):
            silero_synth.select_voice_for_row(voices, "ru_missing", 783, "demo-1")

    def test_private_output_must_be_outside_repo(self):
        with tempfile.TemporaryDirectory() as tmp:
            self.assertEqual(
                silero_synth.checked_out_dir(str(Path(tmp) / "audio")),
                (Path(tmp) / "audio").resolve(),
            )
        inside_repo = Path(__file__).resolve().parents[2] / "tmp-stage1-audio"
        with self.assertRaises(SystemExit):
            silero_synth.checked_out_dir(str(inside_repo))

    def test_scenario_filter_and_restart_builder(self):
        self.assertIsNotNone(scenario_gen.speakable("Купи хлеб и молоко."))
        self.assertIsNone(scenario_gen.speakable("Открой GitHub."))
        self.assertIsNone(scenario_gen.speakable("В 09:00 встреча."))
        restart = scenario_gen.make_restart(
            "Купи хлеб и молоко.", __import__("random").Random(1)
        )
        self.assertIsNotNone(restart)
        self.assertIn("нет, точнее", restart)
        self.assertTrue(restart.endswith("Купи хлеб и молоко."))


class AsrProfileTests(unittest.TestCase):
    def test_repeat_and_repair_decoder_rules(self):
        import align_labels as align

        raw = "проверь нет точнее проверь счёт"
        target = "Проверь счёт."
        labels = align.align_pair(raw, target)
        cleaned = align.cleanup_from_labels(raw, labels)
        self.assertEqual(cleaned, target)

    def test_hyphenated_words_are_never_collapsed_as_a_repeat(self):
        import align_labels as align

        raw = "лежит то-то так-то так-то так побольше инфы"
        rows = [
            ("KEEP", "none", "keep"),
            ("KEEP", "none", "keep"),
            ("KEEP", "none", "keep"),
            ("REPEAT", ".", "keep"),
            ("KEEP", "none", "capitalize"),
            ("KEEP", "none", "keep"),
            ("KEEP", "none", "keep"),
        ]
        labels = [
            dict(zip(("delete", "punct_after", "case"), row), quote="O") for row in rows
        ]
        self.assertEqual(
            align.cleanup_from_labels(raw, labels),
            "Лежит то-то так-то так-то. Так побольше инфы.",
        )

    def test_no_sentence_mark_inside_a_predicted_quote_span(self):
        import align_labels as align

        raw = "напомни что пароль от Wi-Fi сосна 42"
        rows = [
            {"delete": "KEEP", "punct_after": "none", "case": "capitalize", "quote": "O"},
            {"delete": "KEEP", "punct_after": ",", "case": "keep", "quote": "O"},
            {"delete": "KEEP", "punct_after": "none", "case": "keep", "quote": "O"},
            {"delete": "KEEP", "punct_after": "none", "case": "keep", "quote": "O"},
            {"delete": "KEEP", "punct_after": "none", "case": "keep", "quote": "O"},
            {"delete": "KEEP", "punct_after": ".", "case": "keep", "quote": "B-QUOTE"},
            {"delete": "KEEP", "punct_after": ".", "case": "keep", "quote": "I-QUOTE"},
        ]
        cleaned = align.cleanup_from_labels(raw, rows)
        self.assertIn("«сосна 42»", cleaned)
        self.assertNotIn("сосна.", cleaned)
        self.assertTrue(cleaned.endswith("."))

    def test_vrode_is_not_a_filler(self):
        import align_labels as align

        raw = "завтра вроде идём"
        labels = [
            {"delete": "FILLER_DISCOURSE", "punct_after": "none", "case": "keep", "quote": "O"}
            for _ in align.extract_units(raw)
        ]
        self.assertEqual(align.cleanup_from_labels(raw, labels), "Завтра вроде идём.")

    def test_decoder_preserves_paired_quotes(self):
        import align_labels as align

        raw = 'Он открыл "Пуск", потом закрыл.'
        labels = align.align_pair(raw, raw)
        self.assertEqual(align.cleanup_from_labels(raw, labels), raw)

    def test_decoder_vetoes_false_mid_sentence_capitalization(self):
        import align_labels as align

        raw = "Он сказал странно, я не вижу проблем."
        labels = align.align_pair(raw, raw)
        units = align.extract_units(raw)
        index = next(i for i, unit in enumerate(units) if unit["text"] == "я")
        labels[index]["case"] = "capitalize"
        self.assertEqual(align.cleanup_from_labels(raw, labels), raw)
        raw_dash = "Тихий Дон — Любимый роман."
        target_dash = "Тихий Дон — любимый роман."
        dash_labels = align.align_pair(raw_dash, target_dash)
        dash_units = align.extract_units(raw_dash)
        dash_index = next(
            i for i, unit in enumerate(dash_units) if unit["text"] == "Любимый"
        )
        dash_labels[dash_index]["case"] = "capitalize"
        self.assertEqual(
            align.cleanup_from_labels(raw_dash, dash_labels), target_dash
        )

    def test_decoder_keeps_terminal_mark_after_deleted_repeats(self):
        import align_labels as align

        raw = "Всем привет, привет, привет!"
        labels = align.align_pair(raw, raw)
        units = align.extract_units(raw)
        self.assertEqual([u["text"] for u in units], ["Всем", "привет", "привет", "привет"])
        labels[2]["delete"] = "REPEAT"
        labels[3]["delete"] = "REPEAT"
        self.assertEqual(align.cleanup_from_labels(raw, labels), "Всем привет!")

    def test_decoder_repair_block_requires_repeated_content(self):
        import align_labels as align

        raw = "Но в правилах там написано: нет, у меня было по-другому."
        labels = align.align_pair(raw, raw)
        units = align.extract_units(raw)
        texts = [u["text"] for u in units]
        labels[texts.index("написано")]["delete"] = "B-REPAIR"
        labels[texts.index("нет")]["delete"] = "I-REPAIR"
        self.assertEqual(align.cleanup_from_labels(raw, labels), raw)

    def test_align_pair_keeps_first_of_repeated_words(self):
        import align_labels as align

        raw = "Всем привет, привет, привет!"
        target = "Всем привет!"
        labels = align.align_pair(raw, target)
        self.assertEqual(
            [label["delete"] for label in labels],
            ["KEEP", "KEEP", "REPEAT", "REPEAT"],
        )
        self.assertEqual(align.cleanup_from_labels(raw, labels), target)

    def test_decoder_does_not_split_compound_numeral(self):
        import align_labels as align

        raw = "в двух тысячах двадцать шестом году мы переехали"
        labels = align.align_pair(raw, raw)
        units = align.extract_units(raw)
        index = next(i for i, unit in enumerate(units) if unit["text"] == "тысячах")
        labels[index]["punct_after"] = "."
        self.assertEqual(
            align.cleanup_from_labels(raw, labels),
            "В двух тысячах двадцать шестом году мы переехали.",
        )

    def test_stage1_pair_filter_skips_asr_artifacts(self):
        ok, reason = stage1_pairs.keep_transcript(
            {"hypothesis": "Проверь файл вот.", "reference": "Проверь файл."}
        )
        self.assertTrue(ok)
        self.assertEqual(reason, "ok")
        bad, reason = stage1_pairs.keep_transcript(
            {"hypothesis": "Эве проверь файл.", "reference": "Проверь файл."}
        )
        self.assertFalse(bad)
        self.assertEqual(reason, "asr_artifact")

    def test_stage1_pair_filter_skips_asr_word_errors(self):
        ok, reason = stage1_pairs.keep_transcript(
            {"hypothesis": "Ну, проверь, пожалуйста, файл.", "reference": "Проверь, пожалуйста, файл."}
        )
        self.assertTrue(ok)
        self.assertEqual(reason, "ok")
        bad, reason = stage1_pairs.keep_transcript(
            {"hypothesis": "Проверь тетрадь.", "reference": "Проверь файл."}
        )
        self.assertFalse(bad)
        self.assertEqual(reason, "asr_word_error")

    def test_segment_sentence_join_and_length(self):
        self.assertEqual(segment_gen.sentence_join("Проверь файл", "Купи хлеб."), "Проверь файл. Купи хлеб.")
        self.assertEqual(segment_gen.sentence_join("Проверь файл.", "Купи хлеб."), "Проверь файл. Купи хлеб.")

    def test_raw_profile_strips_case_and_punctuation_outside_protected(self):
        text = "Привет, GitHub Actions! Проверь `npm run build` и https://example.com/a."
        raw = asr_driver.raw_profile_from_e2e(text)
        self.assertTrue(raw.startswith("привет "))
        self.assertIn("GitHub actions", raw)
        self.assertIn("`npm run build`", raw)
        self.assertIn("https://example.com/a", raw)
        self.assertNotIn(",", raw)
        self.assertNotIn("!", raw)
        self.assertNotIn("Проверь", raw)

    def test_raw_profile_preserves_email_and_versions(self):
        text = "Отправь письмо на support@example.com до версии v0.2.8."
        raw = asr_driver.raw_profile_from_e2e(text)
        self.assertIn("support@example.com", raw)
        self.assertIn("v0.2.8", raw)
        self.assertTrue(raw.endswith("v0.2.8"))


    def test_align_and_decode_inserts_context_quotes(self):
        import align_labels as align

        cases = [
            (
                "запиши что пароль от Wi-Fi розы семь семь",
                "Запиши, что пароль от Wi-Fi — «розы семь семь».",
            ),
            (
                "он сказал я вернусь завтра",
                "Он сказал: «Я вернусь завтра».",
            ),
            (
                "в статье новый год говорится о традициях",
                "В статье «Новый год» говорится о традициях.",
            ),
            (
                "компания ромашка открыла новый офис в казани",
                "Компания «Ромашка» открыла новый офис в Казани.",
            ),
        ]
        for raw, target in cases:
            labels = align.align_pair(raw, target)
            self.assertEqual(align.cleanup_from_labels(raw, labels), target, raw)

    def test_align_does_not_duplicate_existing_raw_quotes(self):
        import align_labels as align

        raw = 'Он открыл "Пуск", потом закрыл.'
        labels = align.align_pair(raw, raw)
        self.assertTrue(all(label["quote"] == "O" for label in labels))
        self.assertEqual(align.cleanup_from_labels(raw, labels), raw)


    def test_decoder_blocks_period_between_adjacent_numbers_in_quote(self):
        import align_labels as align

        raw = "запиши что пароль от Wi-Fi роза 7 7"
        target = "Запиши, что пароль от Wi-Fi — «роза 7 7»."
        labels = align.align_pair(raw, target)
        units = align.extract_units(raw)
        first_seven = next(i for i, unit in enumerate(units) if unit["text"] == "7")
        labels[first_seven]["punct_after"] = "."
        self.assertEqual(align.cleanup_from_labels(raw, labels), target)

    def test_decoder_capitalizes_direct_speech_after_colon_quote(self):
        import align_labels as align

        raw = "он сказал я вернусь завтра"
        target = "Он сказал: «Я вернусь завтра»."
        labels = align.align_pair(raw, target)
        units = align.extract_units(raw)
        ya = next(i for i, unit in enumerate(units) if unit["text"] == "я")
        labels[ya]["case"] = "keep"
        self.assertEqual(align.cleanup_from_labels(raw, labels), target)

    def test_decoder_drops_stray_dash_after_closed_quote_before_non_speech_verb(self):
        import align_labels as align

        raw = "в статье тихий дон говорится о традициях"
        target = "В статье «Тихий Дон» говорится о традициях."
        labels = align.align_pair(raw, target)
        units = align.extract_units(raw)
        last_title = next(i for i, unit in enumerate(units) if unit["text"] == "дон")
        labels[last_title]["punct_after"] = "—"
        self.assertEqual(align.cleanup_from_labels(raw, labels), target)

    def test_decoder_adds_intro_word_commas(self):
        import align_labels as align

        cases = [
            ("во-первых проверь отчёт", "Во-первых, проверь отчёт."),
            ("например завтра будет дождь", "Например, завтра будет дождь."),
            ("конечно же всё готово", "Конечно же, всё готово."),
            ("кстати говоря отчёт готов", "Кстати говоря, отчёт готов."),
            ("к сожалению отчёт не готов", "К сожалению, отчёт не готов."),
            ("следовательно заказ уже доставлен", "Следовательно, заказ уже доставлен."),
        ]
        for raw, target in cases:
            labels = align.align_pair(raw, target)
            self.assertEqual(align.cleanup_from_labels(raw, labels), target, raw)

    def test_decoder_adds_commas_for_compound_conjunctions_and_please(self):
        import align_labels as align

        cases = [
            ("я не пришёл потому что заболел", "Я не пришёл, потому что заболел."),
            ("проверь отчёт то есть таблицу", "Проверь отчёт, то есть таблицу."),
            ("пожалуйста проверь отчёт", "Пожалуйста, проверь отчёт."),
            ("проверь пожалуйста отчёт", "Проверь, пожалуйста, отчёт."),
            ("отправь письмо пожалуйста", "Отправь письмо, пожалуйста."),
        ]
        for raw, target in cases:
            labels = align.align_pair(raw, target)
            self.assertEqual(align.cleanup_from_labels(raw, labels), target, raw)

    def test_decoder_does_not_force_commas_around_ambiguous_words(self):
        import align_labels as align

        for raw, target in [
            ("он пришёл наконец", "Он пришёл наконец."),
            ("он сделал это наоборот", "Он сделал это наоборот."),
        ]:
            labels = align.align_pair(raw, target)
            self.assertEqual(align.cleanup_from_labels(raw, labels), target, raw)

    def test_decoder_guards_quote_intro_and_clause_punctuation(self):
        import align_labels as align

        cases = [
            (
                "отправь сообщение с текстом план утверждён анне",
                "Отправь сообщение с текстом «План утверждён» Анне.",
            ),
            (
                "сохрани документ под названием новый горизонт",
                "Сохрани документ под названием «Новый горизонт».",
            ),
            (
                "он сказал чтобы мы проверили отчёт",
                "Он сказал, чтобы мы проверили отчёт.",
            ),
            (
                "это значит что встреча перенесена",
                "Это значит, что встреча перенесена.",
            ),
            (
                "слово интернет пишется: с двумя буквами",
                "Слово интернет пишется с двумя буквами.",
            ),
        ]
        for raw, target in cases:
            labels = align.align_pair(raw, target)
            self.assertEqual(align.cleanup_from_labels(raw, labels), target, raw)

    def test_decoder_does_not_override_raw_comma_after_quote_with_semicolon(self):
        import align_labels as align

        raw = 'Он открыл "Пуск", потом закрыл.'
        labels = align.align_pair(raw, raw)
        units = align.extract_units(raw)
        push_index = next(i for i, unit in enumerate(units) if unit["text"] == "Пуск")
        labels[push_index]["punct_after"] = ";"
        self.assertEqual(align.cleanup_from_labels(raw, labels), raw)

    def test_decoder_filters_unjustified_single_word_quotes(self):
        import align_labels as align

        # A lone numeric token after a password is not a quoted span.
        raw = "пароль от Wi-Fi — роза 7 7"
        target = "Пароль от Wi-Fi — роза 7 7."
        labels = align.align_pair(raw, target)
        units = align.extract_units(raw)
        last_seven = len(units) - 1
        labels[last_seven]["quote"] = "B-QUOTE"
        self.assertEqual(align.cleanup_from_labels(raw, labels), target)

        # A cue word keeps a legitimate single-word quote.
        raw_word = "слово интернет пишется с двумя буквами"
        target_word = "Слово «интернет» пишется с двумя буквами."
        labels = align.align_pair(raw_word, target_word)
        self.assertEqual(align.cleanup_from_labels(raw_word, labels), target_word)

        # Direct speech after a colon keeps its single-word quote.
        raw_speech = "он сказал да"
        target_speech = "Он сказал: «Да»."
        labels = align.align_pair(raw_speech, target_speech)
        self.assertEqual(align.cleanup_from_labels(raw_speech, labels), target_speech)

    def test_decoder_adds_colon_before_direct_speech_after_speech_verb(self):
        import align_labels as align

        raw = "он добавил решение уже принято"
        target = "Он добавил: «Решение уже принято»."
        labels = align.align_pair(raw, target)
        self.assertEqual(align.cleanup_from_labels(raw, labels), target)

    def test_decoder_vetoes_mid_sentence_time_adverb_capitalization(self):
        import align_labels as align

        raw = "мы посмотрели фильм вчера вечером"
        labels = align.align_pair(raw, raw)
        units = align.extract_units(raw)
        index = next(i for i, unit in enumerate(units) if unit["text"] == "вчера")
        labels[index]["case"] = "capitalize"
        self.assertEqual(
            align.cleanup_from_labels(raw, labels),
            "Мы посмотрели фильм вчера вечером.",
        )

    def test_decoder_aligns_message_quotes_and_proverb_commas(self):
        import align_labels as align

        cases = [
            (
                "передай анне сообщение с текстом я приду через час",
                "Передай Анне сообщение с текстом «Я приду через час».",
            ),
            (
                "отправь сообщение с текстом задача выполнена сергею",
                "Отправь сообщение с текстом «Задача выполнена» Сергею.",
            ),
            (
                "он сказал тише едешь дальше будешь",
                "Он сказал: «Тише едешь, дальше будешь».",
            ),
            (
                "прочитай цитату тише едешь дальше будешь",
                "Прочитай цитату: «Тише едешь, дальше будешь».",
            ),
            (
                "компания ранний ветер арендовала помещение в екатеринбурге",
                "Компания «Ранний ветер» арендовала помещение в Екатеринбурге.",
            ),
        ]
        for raw, target in cases:
            labels = align.align_pair(raw, target)
            self.assertEqual(align.cleanup_from_labels(raw, labels), target, raw)

    def test_quote_benchmark_roundtrips(self):
        import align_labels as align

        path = HERE / "data" / "benchmark_quotes_v18.jsonl"
        rows = [
            json.loads(line)
            for line in path.read_text(encoding="utf-8").splitlines()
            if line.strip()
        ]
        self.assertGreaterEqual(len(rows), 120)
        self.assertEqual(len({row["id"] for row in rows}), len(rows))
        for row in rows:
            labels = align.align_pair(row["raw_text"], row["target_text"])
            cleaned = align.cleanup_from_labels(row["raw_text"], labels)
            self.assertEqual(cleaned, row["target_text"], row["id"])

    def test_punctuation_rule_benchmark_roundtrips(self):
        import align_labels as align

        path = HERE / "data" / "benchmark_punctuation_ru_v18.jsonl"
        rows = [
            json.loads(line)
            for line in path.read_text(encoding="utf-8").splitlines()
            if line.strip()
        ]
        self.assertGreaterEqual(len(rows), 50)
        self.assertEqual(len({row["id"] for row in rows}), len(rows))
        for row in rows:
            labels = align.align_pair(row["raw_text"], row["target_text"])
            cleaned = align.cleanup_from_labels(row["raw_text"], labels)
            self.assertEqual(cleaned, row["target_text"], row["id"])


    def test_live_quote_benchmark_roundtrips(self):
        import align_labels as align

        path = HERE / "data" / "benchmark_live_v19.jsonl"
        rows = [
            json.loads(line)
            for line in path.read_text(encoding="utf-8").splitlines()
            if line.strip()
        ]
        self.assertGreaterEqual(len(rows), 128)
        self.assertEqual(len({row["id"] for row in rows}), len(rows))
        for row in rows:
            labels = align.align_pair(row["raw_text"], row["target_text"])
            cleaned = align.cleanup_from_labels(row["raw_text"], labels)
            self.assertEqual(cleaned, row["target_text"], row["id"])

    def test_deterministic_quote_rules_without_quote_head(self):
        import align_labels as align

        def empty_labels(raw):
            return [
                {"delete": "KEEP", "punct_after": "none", "case": "keep", "quote": "O"}
                for _ in align.extract_units(raw)
            ]

        raw = "Компания Яндекс открыла новый офис в Москве."
        self.assertEqual(
            align.cleanup_from_labels(raw, empty_labels(raw)),
            "Компания «Яндекс» открыла новый офис в Москве.",
        )
        raw = "Запиши, что пароль от Wi-Fi Кедр 19, телефон офиса: +7 495 125-45-15."
        self.assertEqual(
            align.cleanup_from_labels(raw, empty_labels(raw)),
            "Запиши, что пароль от Wi-Fi «Кедр 19», телефон офиса: +7 495 125-45-15.",
        )
        raw = "Включи запись с микрофона, а не с системы."
        labels = empty_labels(raw)
        labels[6]["quote"] = "B-QUOTE"
        labels[7]["quote"] = "I-QUOTE"
        self.assertEqual(align.cleanup_from_labels(raw, labels), raw)

    def test_title_and_password_fallbacks(self):
        import align_labels as align

        def empty_labels(raw):
            return [
                {"delete": "KEEP", "punct_after": "none", "case": "keep", "quote": "O"}
                for _ in align.extract_units(raw)
            ]

        cases = [
            (
                "В книге Мастер и Маргариты есть интересная глава.",
                "В книге «Мастер и Маргарита» есть интересная глава.",
            ),
            (
                "В книге Мастер и Маргарита есть интересная глава.",
                "В книге «Мастер и Маргарита» есть интересная глава.",
            ),
            (
                "Запиши, что пароль от Wi-Fi мята семь.",
                "Запиши, что пароль от Wi-Fi «мята семь».",
            ),
            (
                "Запиши, что пароль от Wi-Fi, мята 5 5 5, телефон офиса: +7 5 1 2 3 4 5 6 7.",
                "Запиши, что пароль от Wi-Fi «мята 5 5 5», телефон офиса: +7 5 1 2 3 4 5 6 7.",
            ),
        ]
        for raw, target in cases:
            self.assertEqual(
                align.cleanup_from_labels(raw, empty_labels(raw)),
                target,
                raw,
            )

    def test_dash_after_verb_before_eto_is_removed(self):
        import align_labels as align

        raw = "он сделал это наоборот"
        labels = [
            {"delete": "KEEP", "punct_after": "none", "case": "keep", "quote": "O"},
            {"delete": "KEEP", "punct_after": "—", "case": "keep", "quote": "O"},
            {"delete": "KEEP", "punct_after": "none", "case": "keep", "quote": "O"},
            {"delete": "KEEP", "punct_after": ".", "case": "keep", "quote": "O"},
        ]
        self.assertEqual(
            align.cleanup_from_labels(raw, labels),
            "Он сделал это наоборот.",
        )


if __name__ == "__main__":
    unittest.main()
