# Vocabulary evaluation (#358)

`dictionary.json` is a portable VoiceDeck dictionary v1: canonical terms with
`soundsLike` variants plus explicit replacements (an empty `write` deletes the
phrase). `fixtures.jsonl` holds the evaluation cases grouped as `term`,
`guard`, `boundary`, and `replacement`.

Run from the repository root:

```bash
python3 scripts/vocabulary-eval.py --strict \
  --dictionary benchmarks/vocabulary/dictionary.json \
  --fixtures benchmarks/vocabulary/fixtures.jsonl \
  --output benchmarks/vocabulary/results.json
```

Metrics:

- `term_recall` — share of `term` cases where every expected term appears in
  the output after dictionary correction.
- `false_replacement_rate` — share of `guard` cases (ordinary words such as
  «доктор» or «тест») that the dictionary changed. Must stay `0`.
- `exact_match_rate` — all cases whose output equals `expected`.

The Rust test `wordbook::tests::evaluation_fixtures_meet_recall_and_guard_targets`
runs the same files through the real deterministic matcher and fails if recall
drops or a guard word changes.
