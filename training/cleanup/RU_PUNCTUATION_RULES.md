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
  371 legacy `tests/fixtures/decoder_cases.json` parity cases, 221 quote
  prediction cases (`quote_decoder_cases.json`) and 128 live-style prediction
  cases (`live_decoder_cases.json`).
- The v19 model has four heads: delete, punctuation, case and quote BIO
  (`O`/`B-QUOTE`/`I-QUOTE`). `tests/fixtures/onnx_cases.json` pins 153 raw
  model outputs (25 legacy + 128 live-style) against int8 ONNX and decoder
  results.
- A single-word predicted quote without a title/intro cue or a colon is
  dropped by the decoder (guards against lone false-positive spans such as
  `«7»` or `«готово»`); legitimate cues (`слово`, `компания`, `фильм`,
  `книга`, `файл`, `пароль`, ...) and direct speech after a colon keep it.

## Current quote-model status (2026-12-18)

- Runtime model is **v19 c16**; v18 c11 (121/121 synthetic quotes) and v17
  (no quote head) remain historical predecessors.
- Validation suites:
  - 128 live-style acceptance cases covering punctuated ASR output, unseen
    single-word companies/projects, partial pre-quoted spans, titles,
    passwords in continuation clauses and word-number passwords, straight-
    quoted direct speech, and technical-token negatives;
  - 121-case quote benchmark (direct speech, companies/projects,
    books/articles/films, files/words/passwords, messages, citations,
    multiple quotes, do-no-harm);
  - fresh held-out 1000 quote examples (seed 9999, not trained);
  - core `benchmark_v1` RU and 52-case punctuation benchmark.
- **Selected candidate c16** (rank-32 LoRA, 5 epochs, fresh synthetic seed 905
  with partial pre-quoted spans + 25k replay + Stage 1/YouTube rows, quote
  loss weight 5.0, core distillation 1.5 non-quote only) plus deterministic
  decoder rules:
  - live-style benchmark: **100% (128/128)**;
  - 121-case quote benchmark: **100% (121/121)**;
  - fresh held-out 1000 quote examples: **100% (1000/1000)**;
  - core `benchmark_v1` RU: **100% (500/500)**;
  - 52-case punctuation benchmark: **100% (52/52)**.
  c12/c13/c14/c15 were intermediate candidates: c12/c13 improved quote recall
  but regressed frozen punctuation/core; c14 added replay (121/121 quotes,
  live 74.4%); c15 froze encoder+core heads and could not generalize unseen
  names (live 59.2%). c16 combines partial replay with targeted data.
- Decoder rules added for v19: message quotes after `с текстом` align from the
  cue to the dative recipient; cue/trailing word trimming; direct speech after
  a speech verb gets `:`; proverb comma rules including `лучше один раз
  увидеть, чем сто раз услышать`; quote titles get first-word capitalization
  and known proper names (`Маргарита`) keep uppercase; nested/duplicate spans
  removed; colon/semicolon inside quoted phrases vetoed unless licensed;
  uncued quote spans rejected (`с системы`, bare proverbs); no nested quotes
  inside raw quote wrappers; a single capitalized name after `компания`/`фирма`
  followed by an action verb is quoted even without a model span; multi-word
  titles after `книга`/`фильм`/`статья`/`журнал`/`проект` (and similar cues)
  are quoted when the model misses in long dictation, with sentence-boundary
  protection and known-title inflection fix `Мастер и Маргариты` → `Мастер и
  Маргарита`; password values after `пароль` are quoted as a whole including
  word numbers (`мята семь`), with a stray comma after Wi-Fi removed before
  the opening quote, unless an explicit dash/colon is present; no dash after
  finite verbs before `это`.
- **Integration:** c16 exported to int8 ONNX (29,293,992 bytes, 4 heads,
  argmax parity 1.0, SHA-256 `201f0ba8…75998d33`) and published under
  `https://files.voicedeck.dev/cleanup/ru-v19/` with R2 fallback
  `https://pub-cac24b31d927499bad8a45acde12fbca.r2.dev/cleanup/ru-v19/`.
  `src-tauri/resources/cleanup/ru-v19/manifest.json` pins SHA-256/size for
  model, tokenizer and Windows/Linux ONNX Runtime libraries. Rust decoder and
  ONNX parity tests pass; 0.2.8 test build rebuild/install is next.
