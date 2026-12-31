# STT benchmarks

Reproducible transcription quality and speed measurements. The harness scores
JSONL results and reports corpus-level word/character error rates (WER/CER)
plus the real-time factor (RTF).

## Manifest

`benchmarks/manifest.example.jsonl` shows the format:

```json
{"id": "jfk", "audio": "benchmarks/audio/jfk.wav", "reference": "And so my fellow Americans ask not what your country can do for you ask what you can do for your country", "duration_ms": 11000}
```

Audio files are not committed (they are large and license-sensitive); keep them
outside the repository or in a release asset.

## Fixed FLEURS subset

The README table uses 100 Russian, 100 English and 100 Ukrainian test
utterances from [FLEURS](https://huggingface.co/datasets/google/fleurs)
(CC-BY-4.0), pinned to dataset revision
`70bb2e84b976b7e960aa89f1c648e09c59f894dd`. Audio is written to
`benchmarks/audio/fleurs/` (git-ignored) and three manifests are written to
`benchmarks/manifests/`:

```bash
python3 benchmarks/fetch_fleurs.py
```

This downloads only enough of each FLEURS `test.tar.gz` stream to collect the
first 100 entries: 100 `ru_ru`, 100 `en_us` and 100 `uk_ua` (`~200 MiB`). The
script is idempotent: re-running it replaces the same files and manifests.

## Run the VoiceDeck worker

`benchmarks/run_worker.py` talks to `voicedeck --worker` over stdin/stdout
using the same JSON + float32 PCM protocol as the GUI. It loads the model once,
does one silent warmup, then records each file's `infer_ms` as `compute_ms`:

```bash
python3 benchmarks/run_worker.py \
  --exe voicedeck \
  --model /path/to/model.gguf \
  --backend cpu \
  --manifest benchmarks/manifests/fleurs-ru-100.jsonl \
  --results /tmp/voicedeck-ru.jsonl

python3 scripts/stt-bench.py --results /tmp/voicedeck-ru.jsonl \
  --name "Model · CPU (platform) · FLEURS-ru" \
  --json benchmarks/results/model-cpu-platform-ru.json
```

For a TinyASR catalog pack pass the downloaded `.tzf.gz` file; the worker
unpacks it and uses the sibling `tinyasr-silero_vad.onnx.gz` and
`tinyasr-tinylid.bin.gz` support files from the same models directory:

```bash
python3 benchmarks/run_worker.py \
  --exe voicedeck \
  --model /path/to/models/tinyasr-en-ru-uk.tzf.gz \
  --backend cpu \
  --manifest benchmarks/manifests/fleurs-ru-100.jsonl \
  --results /tmp/voicedeck-tinyasr-ru.jsonl
```

`--backend` accepts `auto`, `cpu`, `vulkan`, `cuda`, `metal`, `rocm`;
`--device` pins a device key. WAV files must be 16 kHz mono, either 16-bit PCM
or 32-bit IEEE float (FLEURS uses float). Use `--limit 5` for a smoke run.

On Windows, the installed binary and downloaded models are:
`%LOCALAPPDATA%\VoiceDeck\voicedeck.exe` and
`%APPDATA%\com.goodandready.voicedeck\models\` (`*.gguf`, `*.bin`, or TinyASR
`*.tzf.gz` with its support files):

```powershell
$exe = "$env:LOCALAPPDATA\VoiceDeck\voicedeck.exe"
$models = "$env:APPDATA\com.goodandready.voicedeck\models"
python benchmarks\run_worker.py --exe $exe `
  --model "$models\gigaam-v4-e2e-rnnt-Q5_K_M.gguf" `
  --manifest benchmarks\manifests\fleurs-ru-100.jsonl `
  --results "$env:TEMP\voicedeck-gpu-ru.jsonl" --backend cuda
```

Use `--backend vulkan` for Vulkan, or `--backend cpu` for the CPU baseline; the
model must already be downloaded in VoiceDeck.

## Run a transcriber

```bash
python3 scripts/stt-bench.py --run --manifest benchmarks/manifest.jsonl \
  --cmd "your-transcriber --json {audio}" --name "GigaAM v4" \
  --json benchmarks/results/gigaam-v4.json
```

The command must print either JSON `{"text": "...", "compute_ms": 1234}` or
plain text. `compute_ms` is the wall time spent transcribing that file;
`duration_ms` comes from the manifest. With both, the harness reports RTF.

## Score saved results

```bash
python3 scripts/stt-bench.py --results benchmarks/results/example.jsonl --name "Whisper base"
```

## Publishing

Commit the result JSON under `benchmarks/results/` and copy the printed table
row into the README benchmark table. Keep the model revision, quantization and
machine in the file name so numbers stay comparable:

```
benchmarks/results/whisper-base-q5-<cpu>.json
```

## Self-test

```bash
python3 scripts/stt-bench.py --self-test
```

CI runs the self-test; it checks the normalizer, edit distance, corpus-level
aggregation and RTF arithmetic without any model or audio.

## Session ASR statistics

The inference worker measures its own `inference_ms` (excluding queue and UI
time) and reports `audio_ms` for every transcribe request. The app aggregates
the current session into p50/p95/max RTF, total audio/inference seconds and an
`rtf_ok` flag (p95 < 1.0); the last 500 requests are kept in memory.

The snapshot is available through the token-protected loopback API:

- `GET /asr-stats`
- MCP tool `voicedeck_asr_stats`

Fields: `count`, `audio_secs`, `inference_secs`, `rtf_p50`, `rtf_p95`,
`rtf_max`, `rtf_ok`, `last_model`. The numbers are comparable across local
models on the same machine and reset on app restart; cloud providers are not
included.

## File transcription queue

Audio and video files use the same ASR path as dictation, but run through a
single ordered queue with a lower priority than live dictation. Jobs move
through `queued`, `running`, `done`, `failed` or `cancelled`; `progress` is
0-100 and cancellation is observed between chunks, never in the middle of
inference. A cancelled job with a non-empty prefix keeps that prefix in
History with `status = cancelled`.

The source file is not copied. History keeps the existing 16 kHz mono WAV
copy for re-transcription, `original_filename` and `status`; file jobs never
paste into the active window. The first release accepts files up to 2 hours
and 2 GiB.

Token-protected endpoints:

- `POST /v1/transcriptions` with `{"path": "/absolute/file.m4a"}` returns
  `202 Accepted` and `{"job": {...}}`.
- `GET /v1/transcriptions/{id}` returns one job.
- `GET /v1/transcriptions` returns `{"jobs": [...]}`.
- MCP tools `voicedeck_transcribe_file` (`path`) and `voicedeck_file_job`
  (`id`) expose the same operations.

The Labs toggle "File transcription queue" disables new jobs, the POST
submission endpoint and MCP file submission without restarting the app.
Status reads for jobs already in the queue remain available.

## Diagnostics report

`voicedeck --doctor --json` (also `voicedeck doctor --json`) prints a stable
machine-readable report:

```json
{
  "schema_version": 1,
  "ok": false,
  "checks": [
    {
      "id": "audio.microphones",
      "status": "fail",
      "message": "No input audio devices found",
      "fix_command": "Check the microphone connection and system audio settings, then run: voicedeck --doctor"
    }
  ]
}
```

Check status is `ok`, `warn` or `fail`; `ok` in the top-level report is true
unless a check failed (warnings do not change the exit code, failures exit 1).
The same registry runs in a detached background thread at startup. The
microphone probe is bounded by the 1500 ms startup budget (a timeout is
reported as an audio failure) and a failed check publishes one sticky
`doctor.problems` notice until dismissed.
