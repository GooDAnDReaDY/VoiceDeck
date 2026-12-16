#!/usr/bin/env python3
"""CPU latency benchmark for untrained ONNX int8 cleanup-model candidates.

Reports p50/p95/max latency, process peak RSS and model file size for each
sequence length and thread count. Run this before training to reject bases
that cannot meet the Standard target (p95 <= 50 ms on a typical phrase).
"""
from __future__ import annotations

import argparse
import json
import statistics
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


def benchmark_model(ort, np, name: str, path: Path, args) -> dict:
    session_options = ort.SessionOptions()
    session_options.graph_optimization_level = ort.GraphOptimizationLevel.ORT_ENABLE_ALL
    session_options.inter_op_num_threads = 1
    results = []
    for threads in args.threads:
        session_options.intra_op_num_threads = threads
        session = ort.InferenceSession(
            str(path), sess_options=session_options, providers=["CPUExecutionProvider"]
        )
        rss_after_load = common.cpu_rss_mb()
        for seq_len in args.lengths:
            feeds = common.make_feeds(session, np, seq_len, args.batch)
            for _ in range(args.warmup):
                session.run(None, feeds)
            samples = []
            for _ in range(args.runs):
                import time

                started = time.perf_counter_ns()
                session.run(None, feeds)
                samples.append((time.perf_counter_ns() - started) / 1_000_000.0)
            entry = {
                "seq_len": seq_len,
                "batch": args.batch,
                "threads": threads,
                "runs": args.runs,
                "p50_ms": round(common.percentile(samples, 0.50), 3),
                "p95_ms": round(common.percentile(samples, 0.95), 3),
                "mean_ms": round(statistics.fmean(samples), 3),
                "max_ms": round(max(samples), 3),
                "peak_rss_mb": common.cpu_rss_mb(),
            }
            results.append(entry)
            print(
                f"{name} threads={threads} len={seq_len} "
                f"p50={entry['p50_ms']}ms p95={entry['p95_ms']}ms "
                f"peak_rss={entry['peak_rss_mb']}MB"
            )
    return {
        "model": name,
        "path": str(path),
        "size_mb": common.model_size_mb(path),
        "rss_after_load_mb": rss_after_load,
        "results": results,
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--model", action="append", required=True, help="candidate as ID=PATH (repeatable)"
    )
    parser.add_argument("--lengths", default="16,64,128,256", help="token sequence lengths")
    parser.add_argument("--threads", default="1,2,4", help="intra-op thread counts")
    parser.add_argument("--runs", type=int, default=30)
    parser.add_argument("--warmup", type=int, default=5)
    parser.add_argument("--batch", type=int, default=1)
    parser.add_argument("--output", type=Path, help="write full JSON report here")
    args = parser.parse_args()
    args.lengths = common.parse_int_list(args.lengths)
    args.threads = common.parse_int_list(args.threads)
    if args.runs < 1 or args.warmup < 0 or args.batch < 1:
        parser.error("--runs >= 1, --warmup >= 0, --batch >= 1 required")
    models = parse_models(args.model)
    np, ort = common.load_runtime()
    report = {
        "benchmark": "cleanup-cpu-latency-v1",
        "providers": [p for p in ort.get_available_providers() if p == "CPUExecutionProvider"],
        "models": [benchmark_model(ort, np, name, path, args) for name, path in models],
    }
    if args.output:
        args.output.parent.mkdir(parents=True, exist_ok=True)
        args.output.write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
        print(f"report written to {args.output}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
