#!/usr/bin/env python3
"""Stage 1: synthesize 16 kHz mono WAV audio with Silero V5 CIS Base (MIT).

The script reads a text-scenario JSONL (for example output of generate_texts.py),
uses the official Silero V5 CIS Base package with Russian stress marks, writes
16 kHz mono 16-bit PCM WAV files plus a manifest/provenance sidecar, and exits.
Audio and provenance must stay private/outside git.

Generation is not started by this script's --dry-run path: dry-run validates
the input and prints the plan without importing torch/silero or writing files.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import sys
import wave
from datetime import datetime, timezone
from pathlib import Path

MODEL_CHOICES = ("v5_cis_base_nostress", "v5_cis_base")
SILERO_SAMPLE_RATE = 48000
OUTPUT_SAMPLE_RATE = 16000
SUPPORTED_LANGUAGES = ("ru",)


def checked_path(raw: str, must_exist: bool) -> Path:
    """Resolve a CLI path while refusing parent-directory traversal."""
    candidate = Path(raw).expanduser()
    if ".." in candidate.parts:
        raise SystemExit("parent-directory traversal is not allowed")
    resolved = candidate.resolve()
    if must_exist and not resolved.is_file():
        raise SystemExit(f"input file not found: {resolved}")
    return resolved


def checked_out_dir(raw: str) -> Path:
    """Resolve an output directory and keep private audio outside the repo."""
    out_dir = checked_path(raw, must_exist=False)
    repo_root = Path(__file__).resolve().parents[2]
    try:
        out_dir.relative_to(repo_root)
    except ValueError:
        return out_dir
    raise SystemExit(
        f"audio/provenance must stay outside git repo; choose a path outside {repo_root}"
    )


def safe_id(text: str) -> str:
    if not text or len(text) > 160:
        raise SystemExit(f"invalid scenario id: {text!r}")
    if any(ch not in "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789._-" for ch in text):
        raise SystemExit(f"unsafe scenario id: {text!r}")
    if text in (".", "..") or text.startswith("."):
        raise SystemExit(f"unsafe scenario id: {text!r}")
    return text


def load_scenarios(path: Path) -> list[dict]:
    rows: list[dict] = []
    with path.open(encoding="utf-8") as handle:
        for lineno, line in enumerate(handle, 1):
            line = line.strip()
            if not line:
                continue
            try:
                row = json.loads(line)
            except json.JSONDecodeError as exc:
                raise SystemExit(f"{path}:{lineno}: invalid JSON: {exc}") from exc
            if not isinstance(row, dict):
                raise SystemExit(f"{path}:{lineno}: expected JSON object")
            speak = row.get("speak_text") or row.get("raw_text") or row.get("text")
            if not isinstance(speak, str) or not speak.strip():
                raise SystemExit(f"{path}:{lineno}: missing speak_text/raw_text/text")
            row_id = str(row.get("id") or f"row-{lineno:06d}")
            safe_id(row_id)
            language = str(row.get("language") or "ru")
            if language not in SUPPORTED_LANGUAGES:
                raise SystemExit(
                    f"{path}:{lineno}: language {language!r} unsupported by RU stage "
                    f"(allowed: {SUPPORTED_LANGUAGES})"
                )
            reference = row.get("reference") or row.get("target_text") or speak
            rows.append(
                {
                    "id": row_id,
                    "language": language,
                    "speak_text": speak.strip(),
                    "reference": str(reference),
                    "meta": row.get("meta") if isinstance(row.get("meta"), dict) else {},
                }
            )
    if not rows:
        raise SystemExit(f"{path}: no scenarios")
    return rows


def select_voice_for_row(
    voices: list[str],
    requested: str,
    seed: int,
    row_id: str,
) -> str:
    if requested != "random":
        if requested not in voices:
            raise SystemExit(
                f"voice {requested!r} not available; choose one of {voices}"
            )
        return requested
    digest = hashlib.sha256(f"{seed}:{row_id}".encode("utf-8")).digest()
    return voices[int.from_bytes(digest[:8], "big") % len(voices)]


def available_voices(model, language: str) -> list[str]:
    speakers = getattr(model, "speakers", None)
    if not speakers:
        raise SystemExit("Silero model exposes no speakers")
    names = sorted(str(name) for name in speakers)
    localized = [name for name in names if name.startswith(f"{language}_")]
    return localized or names


def resample_to_16k(samples, source_rate: int) -> bytes:
    """Convert float samples [−1, 1] to 16 kHz mono int16 little-endian PCM."""
    import numpy as np

    arr = np.asarray(samples, dtype=np.float32).reshape(-1)
    if arr.size == 0:
        raise ValueError("empty audio")
    if source_rate != OUTPUT_SAMPLE_RATE:
        out_len = max(1, int(round(arr.size * OUTPUT_SAMPLE_RATE / source_rate)))
        old_positions = np.arange(arr.size, dtype=np.float64)
        new_positions = np.linspace(0.0, float(arr.size - 1), out_len)
        arr = np.interp(new_positions, old_positions, arr).astype(np.float32)
    arr = np.clip(arr, -1.0, 1.0)
    return (arr * 32767.0).round().astype("<i2").tobytes()


def write_wav_atomic(path: Path, pcm: bytes) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp_path = path.with_name(f".{path.name}.{hashlib.sha256(pcm).hexdigest()[:12]}.tmp")
    with wave.open(str(tmp_path), "wb") as handle:
        handle.setnchannels(1)
        handle.setsampwidth(2)
        handle.setframerate(OUTPUT_SAMPLE_RATE)
        handle.writeframes(pcm)
    tmp_path.replace(path)


def make_provenance(
    args,
    input_path: Path,
    input_rows: int,
    voices: list[str] | None,
    device,
    stress_mode: str,
) -> dict:
    input_hash = hashlib.sha256(input_path.read_bytes()).hexdigest()
    return {
        "generator": "synthesize_silero.py",
        "base_model": args.model_id,
        "base_model_license": "MIT (Silero LICENSE_CIS)",
        "silero_source": "https://github.com/snakers4/silero-models",
        "package": "silero",
        "stress": "silero-stress" if stress_mode == "auto" else "pre-stressed/none",
        "voice_arg": args.voice,
        "available_voices": voices,
        "device": str(device),
        "input": str(input_path),
        "input_sha256": input_hash,
        "input_rows": input_rows,
        "seed": args.seed,
        "silero_sample_rate": SILERO_SAMPLE_RATE,
        "output_sample_rate": OUTPUT_SAMPLE_RATE,
        "output_format": "WAV mono 16-bit PCM 16 kHz",
        "created_utc": datetime.now(timezone.utc).isoformat(),
        "audio_private": True,
    }


def load_existing_ids(manifest_path: Path) -> set[str]:
    ids: set[str] = set()
    if not manifest_path.is_file():
        return ids
    with manifest_path.open(encoding="utf-8") as handle:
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


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--input", required=True, help="text-scenario JSONL")
    parser.add_argument("--out-dir", required=True, help="private output dir outside repo")
    parser.add_argument(
        "--model-id",
        "--model",
        dest="model_id",
        choices=MODEL_CHOICES,
        default="v5_cis_base_nostress",
    )
    parser.add_argument("--voice", default="random", help="random or a speaker id")
    parser.add_argument(
        "--voice-list",
        default="",
        help="comma-separated speaker ids to restrict the random voice pool",
    )
    parser.add_argument("--sample-rate", type=int, default=SILERO_SAMPLE_RATE, help="Silero output rate")
    parser.add_argument("--limit", type=int)
    parser.add_argument("--seed", type=int, default=783)
    parser.add_argument(
        "--pad-to-seconds",
        type=float,
        help="require each clip <= N seconds and pad trailing silence to exactly N seconds",
    )
    parser.add_argument(
        "--skip-over-pad",
        action="store_true",
        help="with --pad-to-seconds, skip clips whose speech exceeds N seconds instead of aborting",
    )
    parser.add_argument("--device", default="auto", help="auto, cpu, cuda, cuda:0 ...")
    parser.add_argument(
        "--stress",
        choices=["auto", "none"],
        default="auto",
        help="auto adds Russian stress marks via silero-stress; none expects pre-stressed text",
    )
    parser.add_argument(
        "--skip-latin",
        action="store_true",
        help="skip scenarios whose speak text contains ASCII Latin letters "
        "(V5 CIS Base is Cyrillic-only; Latin URLs/code are dropped by the model)",
    )
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="validate input and print the plan without loading models or writing files",
    )
    parser.add_argument("--keep-stress-marks-in-manifest", action="store_true")
    args = parser.parse_args()

    input_path = checked_path(args.input, must_exist=True)
    out_dir = checked_out_dir(args.out_dir)
    if args.limit is not None and args.limit < 1:
        raise SystemExit("--limit must be >= 1")
    if args.sample_rate not in (8000, 24000, 48000):
        raise SystemExit("--sample-rate must be one of 8000, 24000, 48000")
    rows = load_scenarios(input_path)
    skipped_latin = 0
    if args.skip_latin:
        filtered = []
        for row in rows:
            if any(("a" <= ch.lower() <= "z") for ch in row["speak_text"]):
                skipped_latin += 1
                continue
            filtered.append(row)
        rows = filtered
        if not rows:
            raise SystemExit("no scenarios left after --skip-latin")
    if args.limit:
        rows = rows[: args.limit]
    manifest_path = out_dir / "manifest.jsonl"

    if args.dry_run:
        print(
            f"dry-run: scenarios={len(rows)} skipped_latin={skipped_latin} "
            f"model={args.model_id} voice={args.voice} stress={args.stress} "
            f"out={out_dir} (no model load, no files written)"
        )
        for row in rows[:5]:
            preview = row["speak_text"][:90].replace("\n", " ")
            print(f"  {row['id']} [{row['language']}]: {preview}")
        return 0

    # Heavy imports happen only for real generation.
    try:
        import torch
        from silero import silero_tts
    except ImportError as exc:
        raise SystemExit(
            "install Stage 1 dependencies in WSL: "
            "pip install silero silero-stress (torch already present in /opt/vd-cleanup-venv)"
        ) from exc

    if args.stress == "auto":
        try:
            from silero_stress import load_accentor
        except ImportError as exc:
            raise SystemExit(
                "silero-stress is required for --stress auto: pip install silero-stress"
            ) from exc
        accentor = load_accentor(lang="ru")
    else:
        accentor = None

    if args.device == "auto":
        device = torch.device("cuda" if torch.cuda.is_available() else "cpu")
    else:
        device = torch.device(args.device)
    model, _example = silero_tts(language="ru", speaker=args.model_id)
    moved = model.to(device)
    if moved is not None:
        model = moved
    if hasattr(model, "eval"):
        model.eval()
    voices = available_voices(model, "ru")
    if args.voice_list:
        requested_voices = [item.strip() for item in args.voice_list.split(",") if item.strip()]
        missing_voices = [item for item in requested_voices if item not in voices]
        if missing_voices:
            raise SystemExit(f"unknown voice(s) in --voice-list: {missing_voices}")
        if args.voice != "random" and args.voice not in requested_voices:
            raise SystemExit("--voice must be included in --voice-list")
        voices = [name for name in voices if name in set(requested_voices)]
        if not voices:
            raise SystemExit("--voice-list selected no voices")

    out_dir.mkdir(parents=True, exist_ok=True)
    audio_dir = out_dir / "audio"
    audio_dir.mkdir(parents=True, exist_ok=True)
    done_ids = load_existing_ids(manifest_path)
    provenance = make_provenance(
        args,
        input_path,
        len(rows),
        voices,
        device,
        args.stress,
    )
    (out_dir / "provenance.json").write_text(
        json.dumps(provenance, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )

    written = 0
    skipped = 0
    skipped_over = 0
    with manifest_path.open("a", encoding="utf-8") as manifest:
        for row in rows:
            row_id = row["id"]
            if row_id in done_ids:
                skipped += 1
                continue
            voice = select_voice_for_row(voices, args.voice, args.seed, row_id)
            stressed = accentor(row["speak_text"]) if accentor is not None else row["speak_text"]
            with torch.no_grad():
                audio = model.apply_tts(
                    text=stressed,
                    speaker=voice,
                    sample_rate=args.sample_rate,
                )
            if hasattr(audio, "detach"):
                samples = audio.detach().cpu().float().reshape(-1).numpy()
            else:
                samples = audio
            pcm = resample_to_16k(samples, args.sample_rate)
            speech_ms = round(len(pcm) / 2 / OUTPUT_SAMPLE_RATE * 1000.0)
            padded_seconds = None
            if args.pad_to_seconds:
                if args.pad_to_seconds <= 0:
                    raise SystemExit("--pad-to-seconds must be > 0")
                target_bytes = int(round(args.pad_to_seconds * OUTPUT_SAMPLE_RATE)) * 2
                if len(pcm) > target_bytes:
                    if args.skip_over_pad:
                        skipped_over += 1
                        print(
                            f"skipping {row_id}: speech {speech_ms} ms exceeds "
                            f"{args.pad_to_seconds}s",
                            file=sys.stderr,
                        )
                        continue
                    raise SystemExit(
                        f"{row_id}: audio {speech_ms} ms exceeds "
                        f"--pad-to-seconds {args.pad_to_seconds}; shorten scenario text"
                    )
                pcm = pcm + b"\x00" * (target_bytes - len(pcm))
                padded_seconds = args.pad_to_seconds
            audio_path = audio_dir / f"{row_id}.wav"
            write_wav_atomic(audio_path, pcm)
            audio_hash = hashlib.sha256(audio_path.read_bytes()).hexdigest()
            duration_ms = round(len(pcm) / 2 / OUTPUT_SAMPLE_RATE * 1000.0)
            manifest_row = {
                "id": row_id,
                "language": row["language"],
                "audio": str(audio_path.relative_to(out_dir)).replace("\\", "/"),
                "speak_text": row["speak_text"],
                "reference": row["reference"],
                "voice": voice,
                "model_id": args.model_id,
                "stress": args.stress,
                "silero_sample_rate": SILERO_SAMPLE_RATE,
                "sample_rate": OUTPUT_SAMPLE_RATE,
                "speech_ms": speech_ms,
                "duration_ms": duration_ms,
                "padded_to_seconds": padded_seconds,
                "audio_sha256": audio_hash,
                "meta": row.get("meta", {}),
            }
            if args.keep_stress_marks_in_manifest:
                manifest_row["stressed_text"] = stressed
            manifest.write(json.dumps(manifest_row, ensure_ascii=False) + "\n")
            manifest.flush()
            done_ids.add(row_id)
            written += 1
            if written % 25 == 0:
                print(f"generated {written} phrases (skipped {skipped})", file=sys.stderr, flush=True)
    provenance["generated"] = written
    provenance["skipped_existing"] = skipped
    provenance["skipped_over_pad"] = skipped_over
    (out_dir / "provenance.json").write_text(
        json.dumps(provenance, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    print(f"generated={written} skipped_existing={skipped} skipped_over_pad={skipped_over} manifest={manifest_path}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
