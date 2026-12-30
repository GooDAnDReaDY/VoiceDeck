# Cleanup model training

Tooling and fixed evaluation benchmark for VoiceDeck's own lightweight
text-cleanup model: filler/repetition removal, punctuation/capitalization
restoration, protected-span preservation and deterministic ITN rules. Standard
models target <=50 MB int8, fast CPU inference (p95 <=50 ms after warm-up) and
an optional GPU path.

Stage 0 (schema, fixed benchmark, latency runners), a text-only RU prototype,
the first RU real-audio Stage 1 iteration (Silero TTS -> GigaAM v4 ASR ->
cleanup model v9), and the selected live-adapted model v17 are implemented.
On the fixed synthetic RU benchmark v17 scores 99.4% exact (safety 99%,
ITN 100%, do-no-harm 100%, idempotency 100%); on 712 cleanable held-out real
TTS->ASR pairs it scores 99.44% exact (708/712; 3 residual diffs are preserved
ASR quotation marks while the synthetic reference omits quotes, 1 is a
repeated-sentence split; WER 0%, CER 0%, delete F0.5 0.9987, idempotency 100%).
On 14,198 real YouTube transcripts (19 streams) v17 preserves all 3013
protected-span rows, produces 0 empty outputs, and reaches 93.7% idempotency
(with the hardened decoder). The 712-row holdout excludes 6 non-cleanable rows
containing protected/ASR-content artifacts or repair deletions after the last
marker. Thirty-four real owner recordings retain 34/34 protected spans.
Teacher labeling remains an optional skeleton. See metrics and limitations
below.

## Files

| File | Status | Purpose |
| --- | --- | --- |
| `schema.py` | implemented | Atomization, protected spans, delete risk tiers + `KEEP`, punctuation/case labels, JSONL validation |
| `generate_benchmark.py` | implemented | Deterministically creates the fixed `data/benchmark_v1.jsonl` (1000 examples) |
| `data/benchmark_v1.jsonl` | fixed v1 | Frozen benchmark; do not modify — bump the version to change it |
| `data/benchmark_v1.meta.json` | generated | Seed, SHA-256, quota counts |
| `benchmark_common.py` | implemented | ONNX Runtime input construction, percentiles, RSS/model-size helpers |
| `benchmark_cpu.py` | implemented | CPU ONNX latency/memory benchmark: p50/p95 per thread count and sequence length |
| `benchmark_gpu.py` | implemented | GPU benchmark (CUDA / DirectML) with cold/warm, VRAM and optional CPU comparison |
| `generate_texts.py` | implemented (v0) | Deterministic synthetic RU/EN scenarios: fillers, long docs, protected spans, extra `: ; —` punctuation; rule-driven `rule_punct` slice (intro words, `пожалуйста`, `потому что`, `то есть`); benchmark targets excluded |
| `RU_PUNCTUATION_RULES.md` | implemented | Russian punctuation rule matrix: deterministic decoder rules (D), model rules (M), ITN rules and ambiguous cases (X) |
| `data/benchmark_punctuation_ru_v18.jsonl` | dev validation | 52 rule-driven Russian cases (intro words, politeness commas, clauses, numerals, quotes, dash/colon, do-no-harm); round-trip checked |
| `align_labels.py` | implemented | Align raw units to clean target, emit atom labels, rebuild text via allowed edits; sentence-start capitalization rule; deterministic intro/`пожалуйста`/`потому что`/`то есть` comma rules; quote BIO labels and guards |
| `train.py` | implemented | Three-head token classifier, class-weighted focal CE, early stopping, safetensors checkpoints, CPU/CUDA |
| `evaluate.py` | implemented | Exact/WER/CER, deletion F0.5 by tier, punct F1, protected spans, do-no-harm, idempotency, ITN/safety slices; detects whether the checkpoint actually has a quote head and supports `--ignore-quotes` for core-only parity |
| `export_onnx.py` | implemented | ONNX export + dynamic per-channel int8 (keeps near-tie labels such as negative particles identical to fp32), parity check, size report |
| `synthesize_silero.py` | implemented (run: 4000 phrases + 5000 10s segments) | Silero V5 CIS Base (MIT) synthesis to 16 kHz mono WAV, stress marks, manifest + provenance; audio kept private |
| `prepare_silero_scenarios.py` | implemented (run) | Filter generated RU pairs into Cyrillic-only filler/clean/raw/restart scenarios JSONL outside repo |
| `prepare_silero_segments.py` | implemented (run) | Combine short scenarios into ~10-second multi-phrase segments JSONL |
| `build_stage1_pairs.py` | implemented (run) | Filter ASR transcripts to recoverable cleanups; emit train pairs JSONL with counts |
| `split_stage1_pairs.py` | implemented (run) | Deterministic leak-free train/val/test split by source scenario |
| `transcribe_asr.py` | implemented (run: GigaAM v4 on 4000 + 5000) | Run VoiceDeck worker over audio manifest for raw/e2e profiles with resume and optional e2e→raw punctuation strip |
| `teacher_label.py` | optional skeleton | Offline weak labels from permissive open teachers (never third-party cleanup-tagger weights) |
| `test_stage1.py` | unit tests | Dry-run/helpers tests for Stage 1 synthesis and ASR scripts |

The text-only prototype covers Stage 1 stream B and Stage 2 training; Stage 1
scripts are prepared for streams A/C (Silero TTS and real ASR) but have not
been executed yet.

## Benchmark v1

`data/benchmark_v1.jsonl` has 1000 synthetic text examples, generated before
any training with seed `20261216`:

- 500 RU + 500 EN examples; no external copyrighted text is used;
- per language:
  - input profiles: `raw_unpunctuated` 180, `e2e_punctuated` 200,
    `e2e_clean` 70, `gigaam_dev` 50;
  - domains: `ordinary` 410 (82%), `it` code-switching 90 (18%);
  - lengths: `short` 100 (1-5 words), `medium` 350 (6-25 words),
    `long` 50 (300-800 words, chunking-boundary checks).
- slices across the whole benchmark:
  - `do_no_harm` 140 (clean rows where `raw_text == target_text`),
  - `filler` 860,
  - `safety` 200 (protected URLs/e-mails/code/paths/flags/versions/numbers/
    negations/names/quotes + 100 GigaAM-Dev-style IT rows),
  - `itn_anti_patterns` 40,
  - `it_code_switch` 180,
  - `gigaam_dev` 100.

Each row stores `{id, language, domain, length_bucket, input_profile, slices,
source, raw_text, target_text, meta}`. The current SHA-256 and counts are in
`data/benchmark_v1.meta.json`. Regenerate with:

```bash
python3 training/cleanup/generate_benchmark.py
```

The generator asserts all quotas, unique ids and do-no-harm equality.

Privacy scrub (2026-12-27), the only edit ever made to the frozen file: eight
rows (`bc1-ru-041`, `bc1-ru-159`, `bc1-ru-376`, `bc1-ru-377`, `bc1-en-008`,
`bc1-en-079`, `bc1-en-176`, `bc1-en-285`) now carry a neutral user name in
their paths and a documentation-range address (`192.0.2.x`) instead of the
private values the templates started from. The SHA-256 above was updated to
match; the generator's templates were changed the same way. Scores recorded
before that date for these eight ids refer to the previous wording.

## Label schema

Atoms are words or punctuation runs (`schema.atomize`), preserving every input
character. Protected spans (code fences/inline code, URLs, e-mail, paths, CLI
flags, versions and numeric tokens) are never edited by the decoder. Labels
attach to the first sub-token of an atom:

- **delete** classes and risk tiers (Rust decoder thresholds):
  `KEEP` (0), `FILLER_VOCAL` (1), `REPEAT` (1), `FILLER_DISCOURSE` (2),
  `B-REPAIR` / `I-REPAIR` (3, high-confidence only in v1);
- **punct_after**: `none`, `,`, `.`, `?`, `!`, `:`, `;`, `—`, `\n`;
- **case**: `keep` (exact mixed-case surface, e.g. `GitHub`, `vLLM`,
  `Claude Code`), `capitalize`, `lower`, `upper`.

The model predicts edits only; it never generates new text. The planned Rust
decoder cleans orphan punctuation after deletions and fails open on
timeout/low confidence.

## RU prototype (v7)

Trained on the RTX 4070 Ti SUPER (WSL2, `torch 2.11.0+cu128`) from
`RUPunct/RUPunct_small` (MIT, BERT 3x312, 83,828-token vocab) on 40,000
synthetic RU pairs (seed 783, 5 epochs, batch 64, max_length 192, 166 s):
14% `e2e_clean` (do-no-harm), 33% `raw_unpunctuated`, 43%
`e2e_punctuated`, 10% `gigaam_dev`, with 20/70/10 short/medium/long mix,
extra `: ; —` punctuation, safety/narrative/ITN templates and 4% repeat
augmentation. Exact benchmark targets are excluded from training.

Evaluation on the fixed RU slice of `benchmark_v1` (500 examples, idempotency
pass included; inference window 96 units / overlap 16 with edge-distance
weighting):

| Metric | Value |
| --- | ---: |
| Exact match | 99.80% (499/500) |
| WER / CER (normalized) | 0.00% / 0.00% |
| Delete F0.5 (precision/recall) | 0.9725 (0.9659 / 1.0000) |
| Punctuation F1 (precision/recall) | 0.9989 (0.9987 / 0.9990) |
| Protected spans preserved | 100% (149/149 rows) |
| Do-no-harm exact / false-edit rate | 100% / 0.00% |
| Idempotency | 100% |
| ITN anti-patterns exact | 100% |
| Safety slice exact | 99% (single quote example) |
| GigaAM-Dev slice exact | 100% |
| IT/code-switch slice exact | 100% |

The only miss is `bc1-ru-071`, whose target contains a colon plus guillemet
quotes around a quotation; the current punctuation alphabet has no quote
tokens (raw-unpunctuated input lost them). Delete F0.5 precision is pulled
down by raw-label `REPEAT` false positives on repeated words in long docs;
the decoder safety veto only allows an exact adjacent repeat, so output exact
match is unaffected.

Export: `cleanup_int8.onnx` is **27.93 MB** (fp32 111.11 MB), dynamic int8
argmax agreement with fp32 is 1.0 for all three heads. ONNX Runtime CPU p95
after warm-up (WSL2, same PC):

| Tokens | 1 thread | 2 threads | 4 threads |
| ---: | ---: | ---: | ---: |
| 16 | 0.366 ms | 0.319 ms | 0.301 ms |
| 64 | 1.211 ms | 0.841 ms | 0.695 ms |
| 128 | 2.330 ms | 1.637 ms | 1.316 ms |
| 256 | 5.659 ms | 4.893 ms | 3.505 ms |

Peak RSS was ~105 MB (1 thread) / ~159 MB (2 threads) / ~190 MB (4 threads).
CUDA ONNX Runtime (`onnxruntime-gpu 1.22.0`) p95 was slower than CPU for this
3-layer model: 2.884 / 3.755 / 4.676 / 6.154 ms for 16/64/128/256 tokens
(CPU p50 0.264 / 0.779 / 1.633 / 4.107 ms), so CPU stays the default path.

Reproduce:

```bash
python3 training/cleanup/generate_texts.py --language ru --count 40000 --seed 783 \
  --benchmark training/cleanup/data/benchmark_v1.jsonl --out /tmp/train_ru_40k.jsonl
python3 training/cleanup/train.py --pairs /tmp/train_ru_40k.jsonl \
  --base RUPunct/RUPunct_small --language ru --out /tmp/models/ruppunct-small-ru-v7 \
  --epochs 5 --batch-size 64 --max-length 192 --device cuda
python3 training/cleanup/evaluate.py --checkpoint /tmp/models/ruppunct-small-ru-v7 \
  --benchmark training/cleanup/data/benchmark_v1.jsonl --language ru --device cuda \
  --window 96 --overlap 16 --out /tmp/eval_ru_v7.json --predictions /tmp/pred_ru_v7.jsonl
python3 training/cleanup/export_onnx.py --checkpoint /tmp/models/ruppunct-small-ru-v7 \
  --out /tmp/models/ruppunct-small-ru-v7-onnx --quantize int8
python3 training/cleanup/benchmark_cpu.py \
  --model ruppunct-small-ru-v7=/tmp/models/ruppunct-small-ru-v7-onnx/cleanup_int8.onnx \
  --lengths 16,64,128,256 --threads 1,2,4 --runs 30 --warmup 5
```

The machine-readable report is in `reports/ruppunct-small-ru-v7.json` (v2
historical report remains in `reports/rubert-tiny2-ru-v2.json`).

Known limitations of this prototype (not full acceptance yet):
- training is text-only synthetic and shares the template generator family
  with the benchmark (exact targets excluded), so scores are optimistic; real
  Silero→ASR streams A/C and live owner recordings are still needed;
- repeats (`REPEAT`) have synthetic augmentation only; restarts
  (`B/I-REPAIR`) still have zero training/benchmark support;
- quotation marks/colons before quotes are outside the current punctuation
  alphabet (one benchmark miss); punctuation model temperature scaling and
  further precision tuning for raw `REPEAT` labels are pending;
- English prototype is intentionally not started until RU passes the real
  Stage 1 data gate.

## Stage 1 RU real-data iteration (v9)

Run on 2026-12-17 (RTX 4070 Ti SUPER, WSL2):

- Generated 4000 Cyrillic-only Silero V5 CIS Base phrases (filler/clean/raw/
  restart mix) and 5000 unique exact-10.000 s segments (2-3 phrases each,
  5128/5300 valid candidates; 172 slow-voice clips skipped over 10 s).
- Transcribed both sets with installed VoiceDeck `gigaam-v4-e2e-rnnt-Q5_K_M`
  on CUDA. Filtered ASR word errors/artifacts: 2098/4000 phrase pairs and
  1837/5000 segment pairs stayed cleanable (protected/ASR-content artifacts
  and repair deletions after the last marker excluded).
- Split by hashed source scenario (no phrase leakage). Initial v9 training
  used 2390 real train pairs (40,000 synthetic + 3x = 47,170; 6 epochs,
  batch 64, max_length 192, 253 s). After the stricter artifact filter the
  rebuilt split is **train 2358 / val 360 / test 352** (865 mixed-split
  segments dropped); evaluation below uses the 712 clean holdout pairs.
- Decoder final policy: conservative on punctuated input (trust raw
  punctuation, restore model `:`/`;`/`—`, clause comma before clause words or
  after introductory words, and sentence period before sentence-start hints);
  trust model punctuation across a deleted filler boundary; repair blocks
  delete only up to the last repair marker; paired quotation marks preserved;
  false mid-sentence capitalization of lowercase non-proper words vetoed;
  lowercase after colon/dash except canonical brands and proper nouns.
- Live-safe validation on 34 real owner recordings with final decoder:
  34/34 protected spans preserved (0 failures), 17/34 rows cleaned; quotes
  preserved, false mid-sentence capitalization fixed.

| Metric | v7 (synthetic only) | v9 (Stage 1 mixed) |
| --- | ---: | ---: |
| Real Stage 1 holdout exact (712 cleanable pairs) | 52.0% | **99.3%** |
| Real holdout WER / CER | 9.0% / 7.1% | **0.02% / 0.0%** |
| Real holdout delete F0.5 | 0.899 | **0.9929** |
| Real holdout idempotency | 98.1% | **100%** |
| Fixed synthetic RU exact | 99.8% | 99.4% |
| Synthetic safety / ITN / do-no-harm | 99% / 100% / 100% | 99% / 100% / 100% |
| Synthetic idempotency | 100% | 100% |

Export: `ruppunct-small-ru-v9-onnx/cleanup_int8.onnx` **27.93 MB** (fp32
111.11 MB, argmax parity 1.0). CPU p95 (WSL2, 1/2/4 threads) @64 tokens:
1.191 / 0.917 / 0.706 ms; @256 tokens: 6.877 / 4.833 / 7.170 ms (noisy run,
still far below 50 ms). CUDA ORT is slower for this 3-layer model
(64-token p95 ~16.6 ms) -> CPU default. Report:
`reports/ruppunct-small-ru-v9.json`.

Live validation on 34 real owner recordings with final decoder: 34/34 protected spans preserved; quotes retained; false mid-sentence capitalization fixed; 17/34 rows cleaned. A v10 experiment with 5x real training weight was rejected (it dropped synthetic exact to 98.2%), so v9 remained the base for the later live-adaptation pass.

YouTube live check (2026-12-17, private local audio): 7 streams (21 h 56 min)
were sliced at pause boundaries into 5251 ~15 s segments and transcribed with
GigaAM v4 e2e (5245 non-empty transcripts). With the hardened decoder v9
changed 4598 rows (87.7%), preserved all 1146 protected-span rows (0 losses),
produced 0 empty outputs, deleted 11 071 filler-like tokens plus 1145 other
tokens (mostly legitimate adjacent repeats and repair restarts), and was
idempotent on 90.9% of rows. Decoder fixes from this check: paired quotation
marks preserved; hyphenated numeric tokens (`26-м`, `8-9-й`) kept whole;
repair blocks require repeated content after the marker; colon/semicolon/dash
restoration limited to cue contexts; sentence-boundary punctuation fixes.
Domain-adaptation experiments v11–v15 on YouTube pseudo-pairs raised live
idempotency to ~97% and cut non-filler deletions sharply, but regressed the
clean Stage 1 holdout or fixed synthetic benchmark below 99%; they were
rejected. The selected live-adapted model is v17 (below).

A second YouTube batch (12 interviews, 37 h 26 min, 8960 ~15 s segments, 8953
non-empty transcripts) showed the same picture: 85.4% rows changed, 1867
protected-span rows with 0 losses, 0 empty outputs, 91.9% idempotency, 17 206
filler-like and 1543 other deletions. Combined over both batches (19 streams,
59 h 21 min, 14 198 non-empty transcripts): 0 protected losses across 3013
rows, 0 empty outputs, 91.5% idempotency; non-filler deletions include
legitimate repeats and restart corrections.

Remaining limitations of Stage 1 iteration:
- 5 residual errors on the 712-pair clean holdout: 3 are raw ASR quotation
  marks around book titles preserved by the quote-safe decoder while the
  synthetic reference omits quotes, 1 isolated ASR filler letter and 1 missed
  sentence split on a repeated sentence; TTS-to-real domain gap remains;
- quote restoration on unpunctuated input is not in the label schema (raw
  quotes are preserved only when present); rare filler spellings (`эм` -> ASR
  `Им`/`ам`/`эве`) remain out-of-lexicon;
- live YouTube transcripts still show 90.9% idempotency and occasional false
  sentence boundaries/repair deletions on spontaneous speech; raw-punctuation
  pseudo-labels conflict with clean TTS/synthetic targets, so further gains
  need curated real references;
- 4000 phrase + 5000 segment + 8024 voice-batch audio files and the 7 YouTube
  streams (5251 segments) are private local artifacts, not committed (the new
  voice batches are only partially transcribed);
- English Standard still waits for the RU real-data gate.

## Selected live-adapted model (v17)

v17 is a two-epoch fine-tune from v9 on 65,367 labeled rows: 40,000 synthetic
+ Stage1 TTS x6 (14,148) + real YouTube pseudo-pairs from both private batches
(12,703: 4432 from batch 1 + 8271 from batch 2, with one held-out video per
batch). Real targets deterministically remove fillers/repeats while preserving
raw punctuation/case, and punctuation loss is masked on those rows so the
clean-trained punctuation behavior is not diluted. Training: 2 epochs, batch
64, max_length 192, lr 2e-5, 124 s on RTX 4070 Ti SUPER. v16 (same idea with
real x2 and lr 3e-5) scored only 99.0%% synthetic / ITN 95% and was rejected.

| Metric | v9 | v17 |
| --- | ---: | ---: |
| Fixed synthetic RU exact | 99.4% | **99.4%** |
| Synthetic ITN / do-no-harm / idempotency | 100% / 100% / 100% | **100% / 100% / 100%** |
| Stage 1 clean holdout exact (712) | 99.3% | **99.44%** (708/712) |
| Stage 1 holdout WER / CER | 0.02% / 0.0% | **0.0% / 0.0%** |
| Stage 1 holdout delete F0.5 | 0.9929 | **0.9987** |
| YouTube live idempotency (14,198) | 91.5% | **93.7%** |
| YouTube protected-span rows / losses | 3013 / 0 | **3013 / 0** |
| YouTube empty outputs | 0 | **0** |

Remaining 4 holdout errors of v17: 3 preserved ASR quotes around book titles
(the synthetic reference omits quotes) and 1 missed repeated-sentence split.
ONNX int8 27.93 MB (fp32 111.11 MB, argmax parity 1.0); CPU p95 @64 tokens
1/2/4 threads 1.120/1.011/0.752 ms (CUDA ORT slower -> CPU default). Report:
`reports/ruppunct-small-ru-v17.json`.

## Runtime model v19 (c16 ONNX)

c16 is the runtime cleanup model: RUPunct_small backbone with delete,
punctuation, case and quote BIO heads (`O`/`B-QUOTE`/`I-QUOTE`), rank-32 LoRA
(alpha 64) trained for 5 epochs (lr 3e-4, quote loss weight 5.0, core
distillation 1.5 on non-quote rows) from c11 on 55k fresh synthetic rows plus
25k replay synthetic rows and 24,653 Stage 1/YouTube rows. Fresh synthetic data
adds ASR-punctuated profiles, partial pre-quoted spans, password continuation
clauses, expanded company/project/name pools, multi-quote combinations and
technical-token negatives. Export produces `cleanup_int8.onnx` with four
outputs (`delete_logits`, `punct_logits`, `case_logits`, `quote_logits`),
29,293,992 bytes (SHA-256 `201f0ba8…75998d33`), argmax parity 1.0 across all
heads.

| Metric (c16 + deterministic decoder) | Result |
| --- | ---: |
| 128-case live-style acceptance benchmark | **100% (128/128)** |
| 121-case quote benchmark | **100% (121/121)** |
| Fresh held-out 1000 quote examples (seed 9999, not trained) | **100% (1000/1000)** |
| Core `benchmark_v1` RU | **100% (500/500)** |
| 52-case punctuation benchmark | **100% (52/52)** |
| int8 ONNX + decoder on all four suites | **100% on all** |

ONNX int8 is hosted privately on R2 under `https://files.voicedeck.dev/cleanup/ru-v19/`
with fallback `https://pub-cac24b31d927499bad8a45acde12fbca.r2.dev/cleanup/ru-v19/`.
`src-tauri/resources/cleanup/ru-v19/manifest.json` pins sizes and SHA-256 for
the model, tokenizer and Windows/Linux ONNX Runtime libraries; the runtime
downloads into `%LOCALAPPDATA%/VoiceDeck/runtime/cleanup/ru-v19`. Rust decoder
parity (371 legacy + 221 quote + 128 live prediction cases) and 153-case int8
ONNX parity pass in `cleanup-core`.

Deterministic decoder rules added for v19: single-word company-name fallback
after an uppercase name plus action verb (`Компания Яндекс открыла…`), multi-word
title fallback after `книга/фильм/статья/журнал/проект` (`В книге «Мастер и
Маргарита»…`), known-title inflection fix `Мастер и Маргариты` → `Мастер и
Маргарита`, full password-value quote span including word numbers (`мята семь`)
and removal of a stray comma after Wi-Fi before the quote, rejection of uncued
quote spans (e.g. false `с системы`), no nested quotes inside raw quote
wrappers, proper-name non-lowering (`Маргарита`), proverb comma rule for
`лучше один раз увидеть, чем сто раз услышать`, and no dash after a finite
verb before `это` (`сделал это`).

## Deterministic punctuation rules (v19)

`RU_PUNCTUATION_RULES.md` records the rule matrix for Direction 1: which
Russian punctuation rules are safe to enforce deterministically, which ones the
model must learn from rule-driven examples, and which are ambiguous. The
deterministic comma rules implemented in both `align_labels.py` and
`cleanup-core/src/decoder.rs` cover:

- intro words `во-первых`/`во-вторых`/`в-третьих`/`в-четвёртых`/`в-пятых`,
  `например`, `конечно`, `кстати`, `впрочем`, `следовательно`, plus
  `конечно же` and `кстати говоря` (comma after the second word);
- `к сожалению` (comma after `сожалению`);
- `пожалуйста` at the start/middle/end of a sentence;
- comma before `потому что` and explanatory `то есть`;
- existing compound-numeral, protected-span, quote-wrapper and safety guards.

Ambiguous words (`наконец`, `значит`, `наоборот`) are intentionally left to
the model. `data/benchmark_punctuation_ru_v18.jsonl` contains 52 validation
cases covering these rules and hard negatives; every row round-trips through
`align_pair` + `cleanup_from_labels`. `generate_texts.py` adds a `rule_punct`
slice to synthetic training data. Deterministic ITN in `cleanup-core/src/itn.rs`
formats dictated Russian phone numbers, explicit technical symbols between
ASCII tokens (`нижнее подчёркивание` → `_`, `дефис` → `-`, `точка` → `.`) and
canonicalizes ASR Wi-Fi spellings (`вайфай`/`вай-фай`/`вай фай`/`wi fi`/`wifi`
→ `Wi-Fi`). v17 remains documented below as the live-adapted predecessor.

## Stage 1 — Silero→ASR (run for RU stream A)

Silero V5 CIS Base (`v5_cis_base_nostress`, MIT `LICENSE_CIS`, Russian voices)
is used only at dataset-generation time; it is never shipped in the app.
Install the generation extras when the PC is free. If
`/opt/vd-cleanup-venv` is root-owned (current owner PC), install to a
user-owned target and pass it through `PYTHONPATH`:

```bash
/opt/vd-cleanup-venv/bin/python -m pip install --no-deps \
  --target ~/vd-silero-deps silero silero-stress omegaconf
export PYTHONPATH=~/vd-silero-deps
```

Smoke observations (2026-12-16): V5 CIS Base speaks Cyrillic only; Latin
terms/URLs/code (`config.yaml`, `GitHub Actions`) are dropped or garbled by
the model and should be skipped for stream A (`--skip-latin`) or covered by
the text stream and live recordings. ASR may map `эм` to forms such as `Им`;
capture real filler variants from the transcript micro-profile.

Prepare scenarios with `generate_texts.py` (e.g. 40k RU pairs with fillers,
repeats, protected spans), then build the Cyrillic-only Silero scenario file
with `prepare_silero_scenarios.py` (private output outside git):

```bash
python3 training/cleanup/prepare_silero_scenarios.py \
  --input /mnt/c/Users/user/AppData/Local/Temp/vd-train/train_ru_v7.jsonl \
  --out /mnt/c/Users/user/VoiceDeck-cleanup/silero-scenarios/scenarios-ru-4000.jsonl \
  --count 4000 --seed 783
```

The prepared RU set has 4000 unique scenarios: 2400 filler, 640 restart
(`нет, точнее`), 480 clean and 480 raw; all Cyrillic-only, no Latin/digits/code.

For 5000 exact 10-second multi-phrase segments, combine short scenarios and
pad trailing silence in the synthesizer:

```bash
python3 training/cleanup/prepare_silero_segments.py \
  --input /mnt/c/Users/user/VoiceDeck-cleanup/silero-scenarios/scenarios-ru-4000.jsonl \
  --out /mnt/c/Users/user/VoiceDeck-cleanup/silero-scenarios/segments-ru-5000.jsonl \
  --count 5000 --seed 783
PYTHONPATH=/home/user/vd-silero-deps /opt/vd-cleanup-venv/bin/python \
  training/cleanup/synthesize_silero.py \
  --input /mnt/c/Users/user/VoiceDeck-cleanup/silero-scenarios/segments-ru-5000.jsonl \
  --out-dir /mnt/c/Users/user/VoiceDeck-cleanup/silero-audio-segments-5000 \
  --model-id v5_cis_base_nostress --voice random --stress auto --seed 783 \
  --skip-latin --pad-to-seconds 10
```

`--pad-to-seconds 10` requires each synthesized speech clip to be <=10 s
(aborts if speech is longer, so shorten the text) and pads trailing silence
to exactly 10.000 s; `manifest.jsonl` keeps both `speech_ms` and `duration_ms`.
Add `--skip-over-pad` to skip rare slow-voice clips longer than 10 s instead
of aborting (use extra candidates, e.g. 5300 scenarios for >=5000 valid clips).

Put the private audio output **outside git** (for example
`/mnt/c/Users/user/VoiceDeck-cleanup/silero-audio`). Dry-run does not load
torch/Silero and writes nothing:

```bash
PYTHONPATH=/home/user/vd-silero-deps /opt/vd-cleanup-venv/bin/python \
  training/cleanup/synthesize_silero.py \
  --input /mnt/c/Users/user/AppData/Local/Temp/vd-train/train_ru_v7.jsonl \
  --out-dir /mnt/c/Users/user/VoiceDeck-cleanup/silero-audio-script \
  --model-id v5_cis_base_nostress --voice random --stress auto --seed 783 \
  --skip-latin --dry-run
```

After the PC is free, remove `--dry-run` (and add `--limit 200` for the first
smoke). The script writes `audio/<id>.wav` (16 kHz mono PCM16), appends
`manifest.jsonl` with audio SHA-256/voice/model/reference fields and writes
`provenance.json` (input hash, model license, voices, samplerate, timestamp).
It resumes by skipping ids already in the manifest. Silero's packaged model
returns `None` from `.to(device)` in this version, so the script keeps the
original model object after moving it.

Then transcribe the same manifest through the installed VoiceDeck worker on
the owner PC. Use the actual exe and downloaded GGUF path:

```powershell
python training/cleanup/transcribe_asr.py `
  --manifest C:\Users\user\VoiceDeck-cleanup\silero-audio-script\manifest.jsonl `
  --out C:\Users\user\VoiceDeck-cleanup\asr_gigaam_e2e.jsonl `
  --model C:\Users\user\AppData\Roaming\com.goodandready.voicedeck\models\gigaam-v4-e2e-rnnt-Q5_K_M.gguf `
  --voicedeck C:\Users\user\AppData\Local\VoiceDeck\voicedeck.exe `
  --profile e2e --backend auto --limit 10 --dry-run
python training/cleanup/build_stage1_pairs.py `
  --transcripts C:\Users\user\VoiceDeck-cleanup\asr_gigaam_e2e.jsonl `
  --out C:\Users\user\VoiceDeck-cleanup\stage1_pairs_ru.jsonl `
  --language ru
```

`build_stage1_pairs.py` keeps only transcripts whose clean reference words
appear in order inside the ASR hypothesis (filler/restart/punctuation/case
differences allowed) and skips ASR substitutions or missing words, with
counts in `stage1_pairs_ru.jsonl.meta.json`.

`--dry-run` validates the manifest without starting the worker. Remove it
for a smoke run. For a raw profile with an E2E-only model, use
`--profile raw --raw-mode strip-e2e`: punctuation and case are stripped
outside protected spans and the model's original text is kept in `model_text`;
use `--profile raw --raw-mode direct` with a truly raw CTC/RNN-T model.
Rows include `id, language, audio, reference, profile, model, hypothesis,
duration_ms, infer_ms` for the alignment step (`align_labels.py`).

## Candidate latency benchmarks

Install the benchmark extra in a throwaway venv (outside git):

```bash
python3 -m venv /tmp/vd-cleanup-venv
/tmp/vd-cleanup-venv/bin/pip install numpy onnxruntime
```

CPU warm-up/latency check (run before training on the shortlist):
`RUPunct_small` / `rubert-tiny2`, `RuModernBERT-small`, `ruElectra-small`;
English: `ettin-32m`, `MiniLM-L12`, `MiniLM-L6`, `ELECTRA-small`, `ettin-17m`:

```bash
/tmp/vd-cleanup-venv/bin/python training/cleanup/benchmark_cpu.py \
  --model rubert-tiny2=/path/models/rubert-tiny2-int8.onnx \
  --model RuModernBERT-small=/path/models/ru-modernbert-small-int8.onnx \
  --lengths 16,64,128,256 --threads 1,2,4 --runs 30 --warmup 5 \
  --output /tmp/cleanup-cpu.json
```

GPU benchmark (RTX 4070 Ti owner PC; install `onnxruntime-gpu` with CUDA or
`onnxruntime-directml`; the script refuses to fake a fallback if the provider
is unavailable):

```powershell
python training\cleanup\benchmark_gpu.py `
  --model rubert-tiny2=C:\models\rubert-tiny2-int8.onnx `
  --provider cuda --lengths 16,64,128,256 --runs 30 --warmup 5 `
  --output C:\tmp\cleanup-gpu.json
```

Both scripts report p50/p95/mean/max latency; CPU also reports peak RSS;
GPU reports session load time, cold/warm latency, VRAM (via `nvidia-smi` when
available) and an optional CPU baseline (`--no-cpu-compare` disables it).

## Safety and licensing

- Synthetic benchmark text is authored in `generate_benchmark.py` (no third
  party dataset is redistributed).
- Stage 1 audio/datasets stay private and must have recorded provenance
  (license/permission, URL, date, hash). Only compatible licenses: MIT,
  Apache-2.0, CC-BY, public domain, GPL-compatible.
- Never use or distill third-party cleanup-tagger weights.
- The fixed benchmark is frozen before training; no train/validation data may
  be copied into it.

## Stage 0 checks

```bash
python3 -m py_compile training/cleanup/*.py
python3 training/cleanup/generate_benchmark.py
python3 -m unittest training/cleanup/test_schema.py training/cleanup/test_stage1.py
```
