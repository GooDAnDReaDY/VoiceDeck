"""Unit tests for the cleanup label/example schema and fixed benchmark."""
from __future__ import annotations

import hashlib
import json
import random
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import generate_benchmark as benchmark_gen  # noqa: E402
import schema  # noqa: E402


class SchemaTests(unittest.TestCase):
    def test_atomize_preserves_all_characters(self):
        text = "Привет, GitHub Actions! Открой https://example.com/a?b=1 и `npm run build`."
        atoms = schema.atomize(text)
        self.assertEqual("".join(atom.text for atom in atoms), text)
        spans = schema.protected_spans(text)
        self.assertTrue(any(a <= text.index("https://") and text.index("https://") < b for a, b in spans))
        self.assertTrue(any(a <= text.index("`npm run build`") < b for a, b in spans))
        for atom in atoms:
            if any(atom.start < b and atom.end > a for a, b in spans):
                self.assertTrue(atom.protected, atom.text)

    def test_protected_spans_cover_common_entities(self):
        text = (
            "https://example.com/x support@example.com /home/user/a.txt "
            "--no-webui v0.2.8 2026-12-16 18:30 1 250 GitHub FastAPI vLLM CI/CD "
            "README.md Next.js OpenAI-compatible"
        )
        spans = schema.protected_spans(text)
        for token in ("https://example.com/x", "support@example.com", "/home/user/a.txt",
                      "--no-webui", "v0.2.8", "2026-12-16", "18:30",
                      "GitHub", "FastAPI", "vLLM", "CI/CD", "README.md", "Next.js",
                      "OpenAI-compatible"):
            start = text.index(token)
            self.assertTrue(
                any(a <= start and start + len(token) <= b for a, b in spans),
                token,
            )

    def test_risk_tiers_and_taxonomy(self):
        self.assertEqual(schema.risk_tier("KEEP"), 0)
        self.assertEqual(schema.risk_tier("FILLER_VOCAL"), 1)
        self.assertEqual(schema.risk_tier("REPEAT"), 1)
        self.assertEqual(schema.risk_tier("FILLER_DISCOURSE"), 2)
        self.assertEqual(schema.risk_tier("B-REPAIR"), 3)
        self.assertEqual(schema.risk_tier("I-REPAIR"), 3)
        with self.assertRaises(ValueError):
            schema.risk_tier("DELETE_EVERYTHING")
        self.assertIn("keep", schema.CASE_LABELS)
        self.assertIn("—", schema.PUNCT_LABELS)

    def test_length_buckets(self):
        self.assertEqual(schema.length_bucket("Ок"), "short")
        self.assertEqual(schema.length_bucket("Один два три четыре пять"), "short")
        self.assertEqual(schema.length_bucket("Один два три четыре пять шесть"), "medium")
        long_text = " ".join(["слово"] * 26)
        self.assertEqual(schema.length_bucket(long_text), "long")

    def test_validate_example_rejects_clean_edits(self):
        row = {
            "id": "t1", "language": "ru", "domain": "ordinary",
            "length_bucket": "short", "input_profile": "e2e_clean",
            "slices": ["do_no_harm"], "raw_text": "Привет.",
            "target_text": "Привет!",
        }
        with self.assertRaises(ValueError):
            schema.validate_example(row)
        row["target_text"] = "Привет."
        schema.validate_example(row)


    def test_raw_unpunctuated_preserves_protected_tokens(self):
        raw = benchmark_gen.raw_unpunctuated(
            "Открой https://example.com/a?b=1 и `npm run build`.",
            "ru",
            random.Random(1),
        )
        self.assertIn("https://example.com/a?b=1", raw)
        self.assertIn("`npm run build`", raw)
        self.assertIn("открой", raw)

    def test_e2e_fillers_keep_protected_mixed_case(self):
        target = "Проверь GitHub Actions и FastAPI."
        raw = benchmark_gen.insert_fillers_e2e(target, "ru", random.Random(2))
        self.assertNotEqual(raw, target)
        self.assertIn("GitHub Actions", raw)
        self.assertIn("FastAPI", raw)

    def test_decoder_veto_canonical_and_final_punctuation(self):
        import align_labels as align

        raw = "ну как запусти python и проверь файл."
        labels = [
            {"delete": "FILLER_DISCOURSE", "punct_after": "none", "case": "keep"},
            {"delete": "FILLER_DISCOURSE", "punct_after": "none", "case": "keep"},
            {"delete": "KEEP", "punct_after": "none", "case": "keep"},
            {"delete": "KEEP", "punct_after": "none", "case": "keep"},
            {"delete": "KEEP", "punct_after": "none", "case": "keep"},
            {"delete": "KEEP", "punct_after": "none", "case": "keep"},
            {"delete": "KEEP", "punct_after": "none", "case": "keep"},
        ]
        cleaned = align.cleanup_from_labels(raw, labels)
        self.assertIn("как", cleaned.lower())
        self.assertIn("Python", cleaned)
        self.assertTrue(cleaned.endswith("файл."))

    def test_decoder_please_and_nezabud_rules(self):
        import align_labels as align

        raw = "скинь пожалуйста ссылку"
        labels = [
            {"delete": "KEEP", "punct_after": "none", "case": "keep"},
            {"delete": "KEEP", "punct_after": "none", "case": "keep"},
            {"delete": "KEEP", "punct_after": "none", "case": "keep"},
        ]
        self.assertEqual(
            align.cleanup_from_labels(raw, labels),
            "Скинь, пожалуйста, ссылку.",
        )
        target = "Не забудь проверить, что пароль в лог."
        raw = "не забудь проверить что пароль в лог"
        labels = align.align_pair(raw, target)
        for unit, label in zip(align.extract_units(raw), labels):
            if unit["text"] == "забудь":
                label["punct_after"] = ","
        self.assertEqual(align.cleanup_from_labels(raw, labels), target)

    def test_decoder_suppresses_comma_before_protected_file(self):
        import align_labels as align

        target = "Удали только черновик draft.md, остальные файлы не трогай."
        raw = "ну удали только черновик draft.md остальные файлы не трогай"
        labels = align.align_pair(raw, target)
        for unit, label in zip(align.extract_units(raw), labels):
            if unit["text"] == "черновик":
                label["punct_after"] = ","
        self.assertEqual(align.cleanup_from_labels(raw, labels), target)

    def test_decoder_detects_punctuated_input(self):
        import align_labels as align

        spans = schema.protected_spans("Сделай бэкап в /tmp.")
        self.assertTrue(align._raw_is_punctuated("Сделай бэкап в /tmp.", spans))
        spans_url = schema.protected_spans("открой https://example.com/x.")
        self.assertFalse(align._raw_is_punctuated("открой https://example.com/x.", spans_url))

    def test_url_and_path_do_not_swallow_sentence_period(self):
        text = "Открой https://example.com/docs. Проверь /home/user/config.yaml. SHA-256."
        spans = schema.protected_spans(text)
        self.assertIn((text.index("https://"), text.index("docs") + 4), spans)
        self.assertIn((text.index("/home"), text.index("yaml") + 4), spans)
        self.assertIn((text.index("SHA-256"), text.index("SHA-256") + 7), spans)

    def test_hyphenated_numeric_tokens_stay_single_protected_span(self):
        for token in ("8-9-й", "26-м", "2024-2025", "2000-х"):
            self.assertEqual(schema.protected_spans(token), [(0, len(token))])
        spans = schema.protected_spans("в 26-м и 8-9-й день")
        self.assertTrue(any(end - start == 4 for start, end in spans))
        self.assertTrue(any(end - start == 5 for start, end in spans))


class BenchmarkTests(unittest.TestCase):
    def test_fixed_benchmark_meta_matches_file(self):
        data = HERE / "data/benchmark_v1.jsonl"
        meta_path = HERE / "data/benchmark_v1.meta.json"
        self.assertTrue(data.is_file(), "benchmark_v1.jsonl missing")
        self.assertTrue(meta_path.is_file(), "benchmark_v1.meta.json missing")
        meta = json.loads(meta_path.read_text(encoding="utf-8"))
        self.assertEqual(meta["entries"], 1000)
        self.assertEqual(meta["sha256"], hashlib.sha256(data.read_bytes()).hexdigest())
        rows = schema.read_jsonl(data)
        self.assertEqual(len(rows), 1000)
        self.assertEqual(sum(1 for row in rows if row["language"] == "ru"), 500)
        self.assertEqual(sum(1 for row in rows if row["language"] == "en"), 500)
        self.assertEqual(sum(1 for row in rows if "do_no_harm" in row["slices"]), 140)
        self.assertEqual(sum(1 for row in rows if "gigaam_dev" in row["slices"]), 100)
        self.assertEqual(sum(1 for row in rows if "safety" in row["slices"]), 200)


if __name__ == "__main__":
    unittest.main()
