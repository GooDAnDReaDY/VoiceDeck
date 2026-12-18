# Russian punctuation rule matrix for cleanup v18

This matrix is the working checklist for Direction 1: the tiny cleanup model
plus deterministic decoder/ITN rules must normalize dictated Russian text
without a generative LLM. It records which rules are safe to enforce in the
decoder, which ones the model has to learn from rule-driven training pairs, and
which ambiguous cases are intentionally left to the model.

Legend:

- **D** — deterministic decoder rule (implemented in both the Python reference
  `align_labels.py` and the Rust runtime `cleanup-core/src/decoder.rs`).
- **M** — model decision, covered by rule-driven training scenarios and/or
  validated in `data/benchmark_punctuation_ru_v18.jsonl`.
- **ITN** — deterministic text normalization outside the model (`itn.rs`).
- **X** — ambiguous; no unconditional rule, model decides from context.

## Sentence boundaries and case

| Rule | Example | Handling |
| --- | --- | --- |
| Capitalize the first word of a sentence after leading fillers | `эм проверь отчёт` → `Проверь отчёт.` | D |
| Close unpunctuated dictation with a final period unless the model chose `?`/`!` | `проверь отчёт` → `Проверь отчёт.` | D |
| Keep a raw sentence-final `?`/`!`/`.` when present | `Проверь отчёт!` → `Проверь отчёт!` | D |
| Do not capitalize a lowercase function word mid-sentence | `он сказал странно я не вижу` → `Он сказал странно, я не вижу.` | D guard + M |
| Proper names and brands keep canonical case | `открой github` → `Открой GitHub.` | D canonical list + M |
| Start a new sentence before imperative cues on raw ASR | `... отчёт проверь файл` → `... отчёт. Проверь файл.` | M + D cue list |

## Introductory words and phrases

| Rule | Example | Handling |
| --- | --- | --- |
| `во-первых`, `во-вторых`, `в-третьих`, `в-четвёртых`, `в-пятых` take a following comma, including at sentence start | `во-первых проверь отчёт` → `Во-первых, проверь отчёт.` | D |
| `например`, `конечно`, `кстати`, `впрочем`, `следовательно` take a following comma | `например завтра будет дождь` → `Например, завтра будет дождь.` | D |
| `к сожалению` takes a comma after `сожалению` | `к сожалению отчёт не готов` → `К сожалению, отчёт не готов.` | D |
| `конечно же` takes the comma after `же`, not between the words | `конечно же всё готово` → `Конечно же, всё готово.` | D |
| `кстати говоря` takes the comma after `говоря` | `кстати говоря отчёт готов` → `Кстати говоря, отчёт готов.` | D |
| `наконец`, `значит`, `наоборот` can be sentence members or introductory words | `он пришёл наконец` vs `наконец он пришёл` | X / M |

## Politeness and addresses

| Rule | Example | Handling |
| --- | --- | --- |
| `пожалуйста` is separated by commas on both sides when inside a sentence | `проверь пожалуйста отчёт` → `Проверь, пожалуйста, отчёт.` | D |
| `пожалуйста` at the start takes only a following comma | `пожалуйста проверь отчёт` → `Пожалуйста, проверь отчёт.` | D |
| `пожалуйста` at the end takes only a preceding comma | `отправь письмо пожалуйста` → `Отправь письмо, пожалуйста.` | D |
| Address by name is separated by commas | `анна проверь отчёт` → `Анна, проверь отчёт.` | M |
| Greeting exclamation | `привет анна` → `Привет, Анна!` | M |

## Complex clauses and conjunctions

| Rule | Example | Handling |
| --- | --- | --- |
| Comma before `потому что` | `я не пришёл потому что заболел` → `Я не пришёл, потому что заболел.` | D |
| Comma before explanatory `то есть` | `проверь отчёт то есть таблицу` → `Проверь отчёт, то есть таблицу.` | D |
| Comma before `что`, `чтобы`, `если`, `когда`, `который`, `хотя` in subordinate clauses | `я знаю что отчёт готов` → `Я знаю, что отчёт готов.` | M + D restoration on punctuated input |
| Comma before `а`, `но`, `однако` between clauses | `проверь отчёт но не отправляй` → `Проверь отчёт, но не отправляй.` | M |
| `так как` may be a conjunction or `так, как` | `мы остались так как было поздно` vs `сделай так как я сказал` | X / M |
| Comma before `что ли` | `ты придёшь что ли` → `Ты придёшь, что ли?` | M |

## Homogeneous members, colon and dash

| Rule | Example | Handling |
| --- | --- | --- |
| Commas between homogeneous members without conjunctions | `купи хлеб молоко сыр` → `Купи хлеб, молоко, сыр.` | M |
| No comma before a single `и`/`или` between homogeneous members | `купи хлеб молоко и сыр` → `Купи хлеб, молоко и сыр.` | M |
| Colon after a generalizing word / label cue | `список дел хлеб молоко и сыр` → `Список дел: хлеб, молоко и сыр.` | M + D cue restoration |
| Colon after `важно`, `помни` | `важно проверь отчёт` → `Важно: проверь отчёт.` | M + D cue restoration |
| Dash between subject and predicate | `тихий дон любимый роман отца` → `Тихий Дон — любимый роман отца.` | M + limited D cue list |
| Semicolon between clauses / before `потом` | `проверь отчёт потом отправь письмо` → `Проверь отчёт; потом отправь письмо.` | M + D cue restoration |

## Detached modifiers and comparisons

| Rule | Example | Handling |
| --- | --- | --- |
| Participial phrase after a noun is separated by commas | `отчёт написанный вчера лежит на столе` → `Отчёт, написанный вчера, лежит на столе.` | M |
| Adverbial participle phrase is separated by commas | `прочитав отчёт он позвонил` → `Прочитав отчёт, он позвонил.` | M |
| Comparative phrase with `как` depends on meaning | `он говорит как учитель` vs `он как учитель знает это` | X / M |

## Numerals and protected spans

| Rule | Example | Handling |
| --- | --- | --- |
| Never split a compound numeral with punctuation | `в две тысячи двадцать шестом году` | D |
| Protected URLs, e-mails, paths, code, versions, dates and numeric tokens keep exact bytes | `https://example.com/docs/42`, `v0.2.8` | D schema |
| Format dictated Russian 11-digit phones as `+7 XXX XXX-XX-XX` | `+7 4 9 5 1 2 3 4 5 6 7` → `+7 495 123-45-67` | ITN |
| Keep other 11-digit/invalid runs, versions, dates, URLs and 12-digit IDs untouched | `0.2.8`, `2026-12-17`, `123456789012` | ITN |
| Format explicitly dictated technical symbols between ASCII tokens | `cleanup нижнее подчёркивание int 8 точка onnx` → `cleanup_int8.onnx`, `front дефис end` → `front-end` | ITN |

## Direct speech and quotation marks

| Rule | Example | Handling |
| --- | --- | --- |
| Direct speech after a speech verb takes `: «...»` and a capital letter inside the quote | `он сказал я вернусь завтра` → `Он сказал: «Я вернусь завтра».` | M quote head + D capitalization guard |
| Book, film, company and project titles are quoted | `в книге мастер и маргарита` → `В книге «Мастер и Маргарита».` | M quote head |
| Passwords and code words are quoted | `пароль от wi-fi роза 7 7` → `... — «роза 7 7».` | M quote head + D numeric-period guard |
| Existing paired quotation marks are preserved, including `"..."` → `"..."` | `Он открыл "Пуск", потом закрыл.` | D |
| No colon/dash/comma before a quote after direct-introduction cues (`компания`, `проект`, `файл`, `книга`, `фильм`, `статья`, `текстом`, `названием`, `документ`) | `сохрани документ под названием «Новый горизонт».` | D |
| First word inside a quoted title/company name is capitalized when the cue is a title cue | `компания «Ромашка»`, `название проекта — «Северный ветер»` | M quote head + D title-context guard |
| Colon before a subordinate conjunction becomes a comma | `он сказал: чтобы мы проверили` → `Он сказал, чтобы мы проверили.` | D |
| Colon before a preposition/conjunction without a colon cue is dropped | `слово интернет пишется: с двумя буквами` → `... пишется с двумя буквами.` | D |
| Raw comma after a closing quote is not replaced by a semicolon before `потом` | `Он открыл "Пуск", потом закрыл.` | D |
| Do not add a stray `—` after a closed quote before a non-speech verb | `в статье «Тихий Дон» говорится` | D guard |
| Punctuation after a closing quote follows the quoted sentence | `Он сказал: «Я вернусь завтра».` | M + D |

## Decoder safety guards

| Guard | Purpose | Handling |
| --- | --- | --- |
| Delete only recognized fillers, exact adjacent repeats, or a repair block with a repair marker | Prevents dropping meaningful words on unseen context | D |
| Never delete protected spans | Safety for code, URLs, numbers | D |
| Repair block deletes only up to the last repair marker and requires repeated content after it | Avoids deleting `нет` as a meaningful word | D |
| False mid-sentence capitalization of lowercase non-proper words is vetoed | Raw ASR casing safety | D |
| `не забудь` is not split by a comma when followed by a clause | Avoids `не, забудь` | D |

## Validation and training wiring

- `data/benchmark_punctuation_ru_v18.jsonl` — 52 rule-driven validation cases
  covering introductory words, `пожалуйста`, `потому что`/`то есть`, clauses,
  compound numerals, quotes/direct speech, dash/colon/semicolon and do-no-harm
  rows. Every row must round-trip through `align_pair` +
  `cleanup_from_labels`.
- `generate_texts.py` — v18 synthetic training adds a `rule_punct` slice built
  from the same rule matrix (intro words, `пожалуйста`, `потому что`,
  `то есть`, clauses, homogeneous members), expanded quote templates (direct
  speech, citation, comma-containing proverbs), hard negatives
  (`quote_negative`) and ambiguous-word negatives (`rule_negative`).
- Decoder constraints are mirrored in `align_labels.py` (reference) and
  `cleanup-core/src/decoder.rs` (runtime), and covered by Python unit tests,
  371 legacy `tests/fixtures/decoder_cases.json` parity cases and 221 v18
  quote-prediction cases in `tests/fixtures/quote_decoder_cases.json`.
- The v18 model has four heads: delete, punctuation, case and quote BIO
  (`O`/`B-QUOTE`/`I-QUOTE`). `tests/fixtures/onnx_cases.json` pins 25 raw
  model outputs against int8 ONNX and decoder results.
- A single-word predicted quote without a title/intro cue or a colon is
  dropped by the decoder (guards against lone false-positive spans such as
  `«7»` or `«готово»`); legitimate cues (`слово`, `компания`, `фильм`,
  `книга`, `файл`, `пароль`, ...) and direct speech after a colon keep it.

## Current quote-model status (2026-12-18)

- Runtime model is **v18 c11**; v17 (no quote head, synthetic core 99.4%)
  remains the historical live-adapted predecessor.
- Quote benchmark expanded from 24 to **121 cases** with categories: direct
  speech, companies/projects, books/articles/films, files/words/passwords,
  messages, citations with commas, multiple quotes, existing-quote do-no-harm
  and hard negatives. All rows round-trip through the current decoder.
- **Selected candidate c11** (rank 32 LoRA, 4 epochs, fresh synthetic
  excluding all benchmarks, distill 1.5 on non-quote rows, checkpoint
  `Temp\vd-train\models\ruppunct-small-ru-v18-lora-c11-merged`) plus
  deterministic decoder post-processing:
  - 121-case quote benchmark: **100% (121/121)**, do-no-harm 100%;
  - fresh held-out 1000 quote examples (seed 9999, not trained):
    **100% (1000/1000)**;
  - core `benchmark_v1` RU: **99.8%** without quote head, **99.6%** with
    quote head active (v17: 99.4%);
  - punctuation benchmark: **98.1%**.
- Decoder post-processing for v18: message quotes after `с текстом` align
  from the cue to the dative recipient; leading cue words and trailing
  prepositions/adverbs/conjunctions/title-tail verbs are trimmed; direct
  speech after a speech verb gets `:`; known comma-proverbs get fixed comma
  placement; quote titles get first-word capitalization; a small set of
  cities/names is canonical; nested/duplicate spans are removed; colon and
  semicolon inside a quoted phrase are vetoed unless licensed by a cue; a
  dash after a closing quote is removed only before reporting verbs.
- **Integration:** c11 exported to int8 ONNX (29,293,992 bytes, 4 heads,
  argmax parity 1.0) and published under
  `https://files.voicedeck.dev/cleanup/ru-v18/` with R2 fallback
  `https://pub-cac24b31d927499bad8a45acde12fbca.r2.dev/cleanup/ru-v18/`.
  `src-tauri/resources/cleanup/ru-v18/manifest.json` pins SHA-256/size for
  model, tokenizer and Windows/Linux ONNX Runtime libraries. Rust decoder and
  ONNX parity tests pass; the 0.2.8 test installer has been rebuilt and live
  acceptance is pending.
