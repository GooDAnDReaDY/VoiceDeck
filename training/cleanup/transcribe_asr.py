#!/usr/bin/env python3
"""Stage 1: transcribe a Silero audio manifest with the installed VoiceDeck worker.

Uses benchmarks/run_worker.py (same JSON/f32 PCM protocol as the GUI) over
16 kHz mono WAV audio. Writes one JSONL row per utterance with the model
hypothesis, reference target, profile and inference time. For `--profile raw`
with an E2E model, punctuation/case are stripped outside protected spans to
produce the raw-ASR-like profile; use an actually raw model when available with
`--raw-mode direct`.
"""
from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))

import schema  # noqa: E402
from benchmarks import run_worker as bench_worker  # noqa: E402


def checked_path(raw: str, must_exist: bool) -> Path:
    candidate = Path(raw).expanduser()
    if ".." in candidate.parts:
        raise SystemExit("parent-directory traversal is not allowed")
    resolved = candidate.resolve()
    if must_exist and not resolved.is_file():
        raise SystemExit(f"input file not found: {resolved}")
    return resolved


def raw_profile_from_e2e(text: str) -> str:
    """Lowercase and strip punctuation outside protected spans."""
    spans = schema.protected_spans(text)
    pieces: list[str] = []

    def add_plain(chunk: str) -> None:
        for atom in schema.atomize(chunk):
            if atom.text.isspace():
                continue
            if atom.protected:
                pieces.append(atom.text)
            elif any(ch.isalnum() for ch in atom.text):
                pieces.append(atom.text.lower())

    cursor = 0
    for start, end in spans:
        add_plain(text[cursor:start])
        pieces.append(text[start:end])
        cursor = end
    add_plain(text[cursor:])
    return " ".join(pieces)


def load_existing_ids(out_path: Path) -> set[str]:
    ids: set[str] = set()
    if not out_path.is_file():
        return ids
    with out_path.open(encoding="utf-8") as handle:
        for line in handle:
            if not line.strip():
                continue
            try:
                row = json.loads(line)
            except json.JSONDecodeError:
                continue
            if row.get("id"):
                ids.add(str(row["id"]))
    return ids


def worker_audio_path(row: dict, manifest_path: Path) -> Path:
    audio = Path(str(row["audio"]))
    if audio.is_absolute():
        return audio
    return manifest_path.parent / audio


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--manifest", required=True, help="audio manifest JSONL")
    parser.add_argument("--out", required=True, help="output transcript JSONL")
    parser.add_argument("--model", required=True, help="GGUF model path")
    parser.add_argument("--profile", choices=["raw", "e2e"], required=True)
    parser.add_argument(
        "--raw-mode",
        choices=["strip-e2e", "direct"],
        default="strip-e2e",
        help="raw profile: strip punctuation/case from E2E output or keep direct raw model output",
    )
    parser.add_argument("--voicedeck", "--exe", dest="exe", default="voicedeck", help="VoiceDeck executable")
    parser.add_argument(
        "--backend",
        default="auto",
        choices=["auto", "cpu", "vulkan", "cuda", "metal", "rocm"],
    )
    parser.add_argument("--device")
    parser.add_argument("--language", help="override manifest language")
    parser.add_argument("--timeout", type=float, default=600.0)
    parser.add_argument("--warmup", type=int, default=0)
    parser.add_argument("--limit", type=int)
    parser.add_argument("--dry-run", action="store_true")
    args = parser.parse_args()

    manifest_path = checked_path(args.manifest, must_exist=True)
    out_path = checked_path(args.out, must_exist=False)
    entries = bench_worker.read_manifest(manifest_path)
    if args.limit:
        entries = entries[: args.limit]
    if args.dry_run:
        print(
            f"dry-run: utterances={len(entries)} profile={args.profile} "
            f"model={args.model} out={out_path} (no worker started)"
        )
        for entry in entries[:5]:
            audio = worker_audio_path(entry, manifest_path)
            print(f"  {entry.get('id', '?')}: {audio}")
        return 0

    model_path = checked_path(args.model, must_exist=True)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    done_ids = load_existing_ids(out_path)
    worker = bench_worker.VoiceDeckWorker(args.exe, args.timeout)
    try:
        ready = worker.load(model_path, args.backend, args.device)
        print(
            "worker ready: backend={} device={}".format(
                ready.get("backend", "?"), ready.get("device", "")
            ),
            file=sys.stderr,
        )
        if args.warmup > 0:
            silence = [0.0] * 16000
            for index in range(args.warmup):
                worker.transcribe(silence, args.language)
                print(f"warmup {index + 1}/{args.warmup}: ok", file=sys.stderr)
        with out_path.open("a", encoding="utf-8") as output:
            for entry in entries:
                row_id = str(entry.get("id") or "")
                if row_id and row_id in done_ids:
                    continue
                audio_path = worker_audio_path(entry, manifest_path)
                samples, wav_duration_ms = bench_worker.read_wav_16k_mono(audio_path)
                language = args.language or entry.get("language")
                reply = worker.transcribe(samples, language)
                model_text = str(reply.get("text") or "")
                if args.profile == "raw" and args.raw_mode == "strip-e2e":
                    hypothesis = raw_profile_from_e2e(model_text)
                else:
                    hypothesis = model_text
                duration_ms = entry.get("duration_ms", wav_duration_ms)
                result = {
                    "id": row_id,
                    "language": language,
                    "audio": str(entry.get("audio", "")),
                    "audio_sha256": entry.get("audio_sha256"),
                    "reference": entry.get("reference", ""),
                    "profile": args.profile,
                    "raw_mode": args.raw_mode if args.profile == "raw" else None,
                    "model": str(model_path.name),
                    "hypothesis": hypothesis,
                    "duration_ms": duration_ms,
                    "infer_ms": reply.get("infer_ms"),
                }
                if args.profile == "raw" and args.raw_mode == "strip-e2e":
                    result["model_text"] = model_text
                for extra_key in (
                    "video_id",
                    "video_title",
                    "source_url",
                    "start_ms",
                    "end_ms",
                ):
                    if extra_key in entry:
                        result[extra_key] = entry[extra_key]
                output.write(json.dumps(result, ensure_ascii=False) + "\n")
                output.flush()
                done_ids.add(row_id)
                print(
                    f"{row_id}: {duration_ms} ms audio, {reply.get('infer_ms')} ms infer",
                    file=sys.stderr,
                )
    finally:
        worker.close()
    print(f"wrote transcripts to {out_path}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
