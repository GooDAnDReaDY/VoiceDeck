# Cleanup model training (Stage 0)

Tooling and fixed evaluation benchmark for VoiceDeck's own lightweight
text-cleanup model: filler/repetition removal, punctuation/capitalization
restoration, protected-span preservation and deterministic ITN rules. Standard
models target <=50 MB int8, fast CPU inference (p95 <=50 ms after warm-up) and
an optional GPU path.

Stage 0 is the specification/scaffold stage. It ships the label schema, the
fixed 1000-example benchmark, CPU/GPU ONNX latency benchmark runners and
explicit skeleton entry points for later stages. Training, Silero synthesis and
ASR-label generation are intentionally not run yet.

## Files

| File | Stage 0 status | Purpose |
| --- | --- | --- |
| `schema.py` | implemented | Atomization, protected spans, delete risk tiers + `KEEP`, punctuation/case labels, JSONL validation |
| `generate_benchmark.py` | implemented | Deterministically creates the fixed `data/benchmark_v1.jsonl` (1000 examples) |
| `data/benchmark_v1.jsonl` | fixed v1 | Frozen benchmark; do not modify — bump the version to change it |
| `data/benchmark_v1.meta.json` | generated | Seed, SHA-256, quota counts |
| `benchmark_common.py` | implemented | ONNX Runtime input construction, percentiles, RSS/model-size helpers |
| `benchmark_cpu.py` | implemented | CPU ONNX latency/memory benchmark: p50/p95 per thread count and sequence length |
| `benchmark_gpu.py` | implemented | GPU benchmark (CUDA / DirectML) with cold/warm, VRAM and optional CPU comparison |
| `generate_texts.py` | Stage 1 skeleton | Calibrated text scenarios + fillers/repeats/restarts/ITN/code-switching |
| `synthesize_silero.py` | Stage 1 skeleton | Silero V5 CIS Base (MIT) synthesis, audio kept private |
| `transcribe_asr.py` | Stage 1 skeleton | Run raw and E2E VoiceDeck ASR profiles over audio |
| `align_labels.py` | Stage 1 skeleton | Align raw ASR text to target and emit atom labels |
| `teacher_label.py` | optional skeleton | Offline weak labels from permissive open teachers (never Hex weights) |
| `train.py` | Stage 2 skeleton | Token-classification training with focal/class weighting and temperature scaling |
| `evaluate.py` | Stage 1/3 skeleton | F0.5/punctuation/safety/idempotency/do-no-harm metrics on the fixed benchmark |
| `export_onnx.py` | Stage 2/3 skeleton | Export and int8/int4 quantization |

The benchmark and benchmark runners are the implemented Stage 0 artifacts;
the remaining scripts define the planned CLI/contract and fail explicitly
until their stage is implemented.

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
