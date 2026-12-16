# Cleanup model training

Tooling and fixed evaluation benchmark for VoiceDeck's own lightweight
text-cleanup model: filler/repetition removal, punctuation/capitalization
restoration, protected-span preservation and deterministic ITN rules. Standard
models target <=50 MB int8, fast CPU inference (p95 <=50 ms after warm-up) and
an optional GPU path.

Stage 0 (schema, fixed benchmark, latency runners) and a first end-to-end RU
text-only prototype (Stage 1/2) are implemented. Silero synthesis, real ASR
transcription and teacher labeling remain Stage 1 skeletons; see the prototype
metrics and limitations below.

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
| `generate_texts.py` | implemented (v0) | Deterministic synthetic RU/EN scenarios: fillers, long docs, protected spans, extra `: ; —` punctuation; benchmark targets excluded |
| `align_labels.py` | implemented | Align raw units to clean target, emit atom labels, rebuild text via allowed edits; sentence-start capitalization rule |
| `train.py` | implemented | Three-head token classifier, class-weighted focal CE, early stopping, safetensors checkpoints, CPU/CUDA |
| `evaluate.py` | implemented | Exact/WER/CER, deletion F0.5 by tier, punct F1, protected spans, do-no-harm, idempotency, ITN/safety slices |
| `export_onnx.py` | implemented | ONNX export + dynamic int8, parity check, size report |
| `synthesize_silero.py` | Stage 1 skeleton | Silero V5 CIS Base (MIT) synthesis, audio kept private |
| `transcribe_asr.py` | Stage 1 skeleton | Run raw and E2E VoiceDeck ASR profiles over audio |
| `teacher_label.py` | optional skeleton | Offline weak labels from permissive open teachers (never Hex weights) |

The text-only prototype covers Stage 1 stream B and Stage 2 training; audio
synthesis and ASR transcription remain to be wired for real speech-domain
coverage (streams A/C).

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

## First RU prototype (v2)

Trained on the RTX 4070 Ti SUPER (WSL2, `torch 2.11.0+cu128`) from
`cointegrated/rubert-tiny2` on 20,000 synthetic RU pairs (seed 779, 4 epochs,
batch 64, max_length 192, 76 s): 14% `e2e_clean` (do-no-harm), 33%
`raw_unpunctuated`, 43% `e2e_punctuated`, 10% `gigaam_dev`, with 20/70/10
short/medium/long mix and extra `: ; —` punctuation templates. Exact benchmark
targets are excluded from training.

Evaluation on the fixed RU slice of `benchmark_v1` (500 examples, idempotency
pass included):

| Metric | Value |
| --- | ---: |
| Exact match | 93.40% |
| WER / CER (normalized) | 0.01% / 0.01% |
| Delete F0.5 (filler precision/recall) | 0.9975 (0.9969 / 1.0000) |
| Punctuation F1 (precision/recall) | 0.9954 (0.9959 / 0.9949) |
| Protected spans preserved | 100% (149/149 rows) |
| Do-no-harm exact / false-edit rate | 95.71% / 4.29% |
| Idempotency | 97.80% |
| ITN anti-patterns exact | 40% (CER 0.31%) |
| Safety slice exact | 73% |
| GigaAM-Dev slice exact | 98% |
| IT/code-switch slice exact | 98.89% |

Export: `cleanup_int8.onnx` is **27.93 MB** (fp32 111.11 MB), dynamic int8
argmax agreement with fp32 is 1.0 for all three heads. ONNX Runtime CPU p95
after warm-up (WSL2, same PC):

| Tokens | 1 thread | 2 threads | 4 threads |
| ---: | ---: | ---: | ---: |
| 16 | 0.415 ms | 0.343 ms | 0.284 ms |
| 64 | 1.199 ms | 0.971 ms | 0.776 ms |
| 128 | 2.614 ms | 1.774 ms | 1.593 ms |
| 256 | 6.360 ms | 4.432 ms | 3.570 ms |

CUDA ONNX Runtime (`onnxruntime-gpu 1.22.0`) is slower for this 2-layer model
(64 tokens p95 3.413 ms vs 0.770 ms CPU; cold first call 190 ms), so CPU stays
the default path. Peak RSS was ~118 MB (1 thread) / ~203 MB (4 threads).

Reproduce:

```bash
python3 training/cleanup/generate_texts.py --language ru --count 20000 --seed 779 \
  --benchmark training/cleanup/data/benchmark_v1.jsonl --out /tmp/train_ru_20k.jsonl
python3 training/cleanup/train.py --pairs /tmp/train_ru_20k.jsonl \
  --base cointegrated/rubert-tiny2 --language ru --out /tmp/models/rubert-tiny2-ru-v2 \
  --epochs 4 --batch-size 64 --max-length 192 --device cuda
python3 training/cleanup/evaluate.py --checkpoint /tmp/models/rubert-tiny2-ru-v2 \
  --benchmark training/cleanup/data/benchmark_v1.jsonl --language ru --device cuda \
  --out /tmp/eval_ru_v2.json --predictions /tmp/pred_ru_v2.jsonl
python3 training/cleanup/export_onnx.py --checkpoint /tmp/models/rubert-tiny2-ru-v2 \
  --out /tmp/models/rubert-tiny2-ru-v2-onnx --quantize int8
python3 training/cleanup/benchmark_cpu.py \
  --model rubert-tiny2-ru-v2=/tmp/models/rubert-tiny2-ru-v2-onnx/cleanup_int8.onnx \
  --lengths 16,64,128,256 --threads 1,2,4 --runs 30 --warmup 5
```

The machine-readable report is in `reports/rubert-tiny2-ru-v2.json`.

Known limitations of this prototype (not acceptance-ready):
- training is text-only synthetic and shares the template generator family
  with the benchmark (exact targets excluded), so scores are optimistic; real
  Silero→ASR streams A/C and live owner recordings are still needed;
- repeats/restarts (`REPEAT`, `B/I-REPAIR`) have zero training/benchmark
  support yet; only vocal/discourse fillers are exercised;
- safety/ITN/idempotency/do-no-harm remain below acceptance (0 false edits,
  >=99% idempotency, full ITN slice); temperature scaling/threshold tuning and
  decoder safety veto are not applied yet;
- English prototype is intentionally not started until Standard RU passes.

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
- Never use or distill Hex CleanupTagger weights.
- The fixed benchmark is frozen before training; no train/validation data may
  be copied into it.

## Stage 0 checks

```bash
python3 -m py_compile training/cleanup/*.py
python3 training/cleanup/generate_benchmark.py
python3 -m unittest training/cleanup/test_schema.py
```
