#!/usr/bin/env python3
"""Drive `voicedeck --worker` directly over a benchmark manifest.

The worker protocol is the same one the GUI uses: newline-delimited JSON
requests on stdin, optional little-endian f32 PCM payload after a transcribe
header, and newline-delimited JSON replies on stdout. Running the worker
without the GUI keeps benchmark timings free of capture/paste/UI overhead and
works on any platform where the VoiceDeck binary and a model are installed.

Manifest rows are `{id, audio, reference, duration_ms?, language?}`. Audio
files must be 16 kHz mono 16-bit PCM WAV. Results are JSONL rows accepted by
`scripts/stt-bench.py --results`.
"""
import argparse
import array
import collections
import json
import queue
import struct
import subprocess
import sys
import threading
from pathlib import Path


class WorkerError(RuntimeError):
    pass


class VoiceDeckWorker:
    def __init__(self, exe, timeout):
        self.timeout = timeout
        try:
            self.proc = subprocess.Popen(
                [str(exe), "--worker"],
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                bufsize=0,
            )
        except OSError as exc:
            raise WorkerError(f"start {exe}: {exc}") from exc
        self.replies = queue.Queue()
        self.stderr_tail = collections.deque(maxlen=120)
        self.next_id = 1
        threading.Thread(target=self._pump_stdout, daemon=True).start()
        threading.Thread(target=self._pump_stderr, daemon=True).start()

    def _pump_stdout(self):
        for line in self.proc.stdout:
            self.replies.put(line)
        self.replies.put(None)

    def _pump_stderr(self):
        for line in self.proc.stderr:
            self.stderr_tail.append(line.decode("utf-8", "replace").rstrip())

    def _tail(self):
        text = "\n".join(self.stderr_tail)
        return f"\nworker stderr (tail):\n{text}" if text else ""

    def _request(self, payload, body=b"", timeout=None):
        timeout = self.timeout if timeout is None else timeout
        payload = dict(payload, id=self.next_id)
        self.next_id += 1
        line = json.dumps(payload, ensure_ascii=False).encode("utf-8") + b"\n"
        try:
            self.proc.stdin.write(line)
            if body:
                self.proc.stdin.write(body)
            self.proc.stdin.flush()
        except (BrokenPipeError, OSError) as exc:
            raise WorkerError(f"worker stdin: {exc}{self._tail()}") from exc
        try:
            raw = self.replies.get(timeout=timeout)
        except queue.Empty as exc:
            raise WorkerError(
                f"worker timed out after {timeout}s on {payload.get('cmd')}{self._tail()}"
            ) from exc
        if raw is None:
            raise WorkerError(f"worker exited before replying{self._tail()}")
        try:
            reply = json.loads(raw.decode("utf-8", "replace"))
        except json.JSONDecodeError as exc:
            raise WorkerError(f"bad worker reply {raw!r}{self._tail()}") from exc
        if reply.get("ev") == "error":
            raise WorkerError(f"{payload.get('cmd')} failed: {reply.get('msg')}")
        if reply.get("id") not in (None, payload["id"]):
            raise WorkerError(
                f"worker reply id {reply.get('id')} != {payload['id']}"
            )
        return reply

    def load(self, model, backend, device):
        payload = {"cmd": "load", "path": str(model), "backend": backend}
        if device:
            payload["device"] = device
        reply = self._request(payload, timeout=max(self.timeout, 600))
        if reply.get("ev") != "ready":
            raise WorkerError(f"unexpected load reply: {reply}")
        return reply

    def transcribe(self, samples, language=None):
        payload = {"cmd": "transcribe", "pcm_len": len(samples)}
        if language:
            payload["language"] = language
        # array('f') uses native byte order; the protocol is little-endian.
        data = samples
        if sys.byteorder != "little":
            data = array.array("f", samples)
            data.byteswap()
        return self._request(payload, body=data.tobytes())

    def close(self):
        if self.proc.poll() is None:
            try:
                self._request({"cmd": "quit"}, timeout=10)
            except WorkerError:
                pass
            try:
                self.proc.stdin.close()
            except OSError:
                pass
            try:
                self.proc.wait(timeout=10)
            except subprocess.TimeoutExpired:
                self.proc.terminate()
                try:
                    self.proc.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    self.proc.kill()
                    self.proc.wait(timeout=5)


def read_wav_16k_mono(path):
    """Return (array('f') native-endian float samples in [-1, 1), duration_ms).

    Handles 16 kHz mono WAV with either 16-bit PCM (format 1) or 32-bit IEEE
    float (format 3, as used by FLEURS). The GUI's file decoder produces
    float32 PCM too, so both map directly to the worker protocol.
    """
    try:
        data = Path(path).read_bytes()
    except OSError as exc:
        raise WorkerError(f"read {path}: {exc}") from exc
    if len(data) < 12 or data[:4] != b"RIFF" or data[8:12] != b"WAVE":
        raise WorkerError(f"{path}: not a RIFF/WAVE file")
    fmt_tag = channels = rate = bits = None
    payload = None
    pos = 12
    while pos + 8 <= len(data):
        chunk_id = data[pos : pos + 4]
        size = struct.unpack_from("<I", data, pos + 4)[0]
        body = data[pos + 8 : pos + 8 + size]
        pos += 8 + size + (size & 1)
        if chunk_id == b"fmt " and len(body) >= 16:
            fmt_tag, channels, rate, _byte_rate, _align, bits = struct.unpack_from(
                "<HHIIHH", body, 0
            )
        elif chunk_id == b"data":
            payload = body
    if fmt_tag is None or payload is None or channels != 1 or rate != 16000:
        raise WorkerError(
            f"{path}: need 16 kHz mono WAV, got tag={fmt_tag} rate={rate} "
            f"channels={channels}"
        )
    if fmt_tag == 1 and bits == 16:
        pcm = array.array("h")
        pcm.frombytes(payload[: len(payload) // 2 * 2])
        if sys.byteorder != "little":
            pcm.byteswap()
        samples = array.array("f", (value / 32768.0 for value in pcm))
    elif fmt_tag == 3 and bits == 32:
        samples = array.array("f")
        samples.frombytes(payload[: len(payload) // 4 * 4])
        if sys.byteorder != "little":
            samples.byteswap()
    else:
        raise WorkerError(f"{path}: unsupported WAV encoding tag={fmt_tag} bits={bits}")
    duration_ms = len(samples) * 1000 // rate
    return samples, duration_ms


def resolve_audio(audio, manifest_path):
    path = Path(audio)
    if path.is_absolute():
        return path
    candidates = [Path.cwd() / path, manifest_path.parent / path]
    for candidate in candidates:
        if candidate.is_file():
            return candidate.resolve()
    return candidates[0].resolve()


def read_manifest(path):
    entries = []
    with path.open(encoding="utf-8") as handle:
        for lineno, line in enumerate(handle, 1):
            line = line.strip()
            if not line:
                continue
            try:
                entry = json.loads(line)
            except json.JSONDecodeError as exc:
                raise SystemExit(f"{path}:{lineno}: invalid JSON: {exc}") from exc
            if not entry.get("audio"):
                raise SystemExit(f"{path}:{lineno}: missing audio")
            entries.append(entry)
    if not entries:
        raise SystemExit(f"{path}: empty manifest")
    return entries


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exe", default="voicedeck", help="path to voicedeck executable")
    parser.add_argument("--model", required=True, help="path to a GGUF model")
    parser.add_argument(
        "--backend",
        default="auto",
        choices=["auto", "cpu", "vulkan", "cuda", "metal", "rocm"],
    )
    parser.add_argument("--device", help="optional pinned device key")
    parser.add_argument("--language", help="optional forced language code")
    parser.add_argument("--manifest", required=True, help="JSONL manifest path")
    parser.add_argument("--results", required=True, help="JSONL results output path")
    parser.add_argument("--timeout", type=float, default=600.0, help="per-request timeout seconds")
    parser.add_argument(
        "--warmup",
        type=int,
        default=1,
        help="number of one-second silent warmup transcriptions before measuring",
    )
    parser.add_argument("--limit", type=int, help="stop after N manifest rows (smoke runs)")
    args = parser.parse_args()

    manifest_path = Path(args.manifest)
    entries = read_manifest(manifest_path)
    if args.limit:
        entries = entries[: args.limit]
    results_path = Path(args.results)
    results_path.parent.mkdir(parents=True, exist_ok=True)

    worker = VoiceDeckWorker(args.exe, args.timeout)
    try:
        ready = worker.load(args.model, args.backend, args.device)
        print(
            "worker ready: backend={} device={}".format(
                ready.get("backend", "?"), ready.get("device", "")
            ),
            file=sys.stderr,
        )
        if args.warmup > 0:
            silence = array.array("f", [0.0] * 16000)
            for index in range(args.warmup):
                worker.transcribe(silence, args.language)
                print(f"warmup {index + 1}/{args.warmup}: ok", file=sys.stderr)

        with results_path.open("w", encoding="utf-8") as output:
            for index, entry in enumerate(entries, 1):
                language = entry.get("language", args.language)
                audio_path = resolve_audio(entry["audio"], manifest_path)
                samples, wav_duration_ms = read_wav_16k_mono(audio_path)
                reply = worker.transcribe(samples, language)
                duration_ms = entry.get("duration_ms", wav_duration_ms)
                row = {
                    "audio": entry["audio"],
                    "reference": entry.get("reference", ""),
                    "hypothesis": reply.get("text", ""),
                    "duration_ms": duration_ms,
                    "compute_ms": reply.get("infer_ms"),
                }
                output.write(json.dumps(row, ensure_ascii=False) + "\n")
                output.flush()
                print(
                    f"[{index}/{len(entries)}] {duration_ms} ms audio, "
                    f"{row['compute_ms']} ms infer",
                    file=sys.stderr,
                )
    finally:
        worker.close()
    print(f"wrote {len(entries)} rows to {results_path}")


if __name__ == "__main__":
    sys.exit(main())
