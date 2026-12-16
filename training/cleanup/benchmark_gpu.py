#!/usr/bin/env python3
"""GPU latency benchmark for cleanup-model ONNX candidates (RTX 4070 Ti).

Measures cold session load, cold/warm inference p50/p95, VRAM and optional CPU
comparison. CUDAExecutionProvider is preferred; DirectML is supported on
Windows when onnxruntime-directml is installed.
"""
from __future__ import annotations

import argparse
import json
import shutil
import statistics
import subprocess
import time
from pathlib import Path

import benchmark_common as common


def parse_models(items):
    models = []
    for item in items:
        if "=" not in item:
            raise SystemExit(f"--model must be ID=PATH, got {item!r}")
        name, path = item.split("=", 1)
        if not name or not Path(path).is_file():
            raise SystemExit(f"model file not found for {name!r}: {path!r}")
        models.append((name, Path(path)))
    return models


def provider_name(choice: str) -> str:
    return {
        "cuda": "CUDAExecutionProvider",
        "dml": "DmlExecutionProvider",
        "rocm": "ROCMExecutionProvider",
        "openvino": "OpenVINOExecutionProvider",
    }[choice]


def nvidia_vram_mb() -> float | None:
    if not shutil.which("nvidia-smi"):
        return None
    try:
        output = subprocess.check_output(
            [
                "nvidia-smi",
                "--query-gpu=memory.used",
                "--format=csv,noheader,nounits",
            ],
            text=True,
            timeout=5,
        ).strip()
        first = output.splitlines()[0].strip()
        return round(float(first), 1)
    except Exception:
        return None


def make_session(ort, path: Path, providers: list[str], provider_options: list[dict], intra: int):
    options = ort.SessionOptions()
    options.graph_optimization_level = ort.GraphOptimizationLevel.ORT_ENABLE_ALL
    options.intra_op_num_threads = intra
    options.inter_op_num_threads = 1
    return ort.InferenceSession(
        str(path),
        sess_options=options,
        providers=providers,
        provider_options=provider_options,
    )


def run_latency(ort, np, session, lengths, warmup: int, runs: int, batch: int, rss: bool):
    rows = []
    for seq_len in lengths:
        feeds = common.make_feeds(session, np, seq_len, batch)
        cold_ms = common.timed_once(lambda: session.run(None, feeds))
        for _ in range(warmup):
            session.run(None, feeds)
        samples = []
        for _ in range(runs):
            started = time.perf_counter_ns()
            session.run(None, feeds)
            samples.append((time.perf_counter_ns() - started) / 1_000_000.0)
        rows.append(
            {
                "seq_len": seq_len,
                "batch": batch,
                "runs": runs,
                "cold_ms": cold_ms,
                "p50_ms": round(common.percentile(samples, 0.50), 3),
                "p95_ms": round(common.percentile(samples, 0.95), 3),
                "mean_ms": round(statistics.fmean(samples), 3),
                "max_ms": round(max(samples), 3),
                "vram_used_mb": nvidia_vram_mb(),
                "peak_rss_mb": common.cpu_rss_mb() if rss else None,
            }
        )
    return rows


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--model", action="append", required=True, help="candidate as ID=PATH (repeatable)"
    )
    parser.add_argument(
        "--provider",
        default="cuda",
        choices=["cuda", "dml", "rocm", "openvino"],
        help="ONNX Runtime GPU provider (default: cuda)",
    )
    parser.add_argument("--device-id", type=int, default=0)
    parser.add_argument("--lengths", default="16,64,128,256")
    parser.add_argument("--runs", type=int, default=30)
    parser.add_argument("--warmup", type=int, default=5)
    parser.add_argument("--batch", type=int, default=1)
    parser.add_argument("--cpu-threads", type=int, default=2, help="CPU comparison intra-op threads")
    parser.add_argument("--no-cpu-compare", action="store_true", help="skip the CPU comparison")
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    args.lengths = common.parse_int_list(args.lengths)
    if args.runs < 1 or args.warmup < 0 or args.batch < 1:
        parser.error("--runs >= 1, --warmup >= 0, --batch >= 1 required")
    models = parse_models(args.model)
    np, ort = common.load_runtime()
    provider = provider_name(args.provider)
    available = ort.get_available_providers()
    if provider not in available:
        raise SystemExit(
            f"{provider} is not available in this onnxruntime build; available: {available}. "
            "On the RTX 4070 Ti PC install onnxruntime-gpu with a matching CUDA/cuDNN runtime "
            "(or onnxruntime-directml for DirectML)."
        )
    provider_options = [{"device_id": args.device_id}, {}]
    providers = [provider, "CPUExecutionProvider"]
    cpu_options = ["CPUExecutionProvider"]
    report = {
        "benchmark": "cleanup-gpu-latency-v1",
        "provider": provider,
        "available_providers": available,
        "models": [],
    }
    for name, path in models:
        load_started = time.perf_counter_ns()
        gpu_session = make_session(
            ort, path, providers, provider_options, args.cpu_threads
        )
        if provider not in gpu_session.get_providers():
            raise SystemExit(
                f"{provider} failed to initialize; session fell back to "
                f"{gpu_session.get_providers()}"
            )
        load_ms = round((time.perf_counter_ns() - load_started) / 1_000_000.0, 3)
        gpu_rows = run_latency(ort, np, gpu_session, args.lengths, args.warmup, args.runs, args.batch, True)
        cpu_rows = []
        if not args.no_cpu_compare:
            cpu_session = make_session(
                ort, path, cpu_options, [{}], args.cpu_threads
            )
            cpu_rows = run_latency(
                ort, np, cpu_session, args.lengths, args.warmup, args.runs, args.batch, False
            )
        for gpu_row, cpu_row in zip(gpu_rows, cpu_rows + [None] * len(gpu_rows)):
            if cpu_row is not None:
                gpu_row["cpu_p50_ms"] = cpu_row["p50_ms"]
                gpu_row["cpu_p95_ms"] = cpu_row["p95_ms"]
            print(
                f"{name} {provider} len={gpu_row['seq_len']} cold={gpu_row['cold_ms']}ms "
                f"p50={gpu_row['p50_ms']}ms p95={gpu_row['p95_ms']}ms "
                f"cpu_p50={gpu_row.get('cpu_p50_ms')}ms vram={gpu_row['vram_used_mb']}MB"
            )
        report["models"].append(
            {
                "model": name,
                "path": str(path),
                "size_mb": common.model_size_mb(path),
                "session_load_ms": load_ms,
                "gpu": gpu_rows,
                "cpu": cpu_rows,
            }
        )
    if args.output:
        args.output.parent.mkdir(parents=True, exist_ok=True)
        args.output.write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
        print(f"report written to {args.output}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
