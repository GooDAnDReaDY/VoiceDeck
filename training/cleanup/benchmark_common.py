"""Shared helpers for the cleanup-model CPU/GPU latency benchmarks."""
from __future__ import annotations

import math
import time
from pathlib import Path


def load_runtime():
    try:
        import numpy as np
        import onnxruntime as ort
    except ImportError as exc:  # pragma: no cover - depends on the host venv
        raise SystemExit(
            "install the benchmark extra first: pip install numpy onnxruntime "
            "(or onnxruntime-gpu for CUDA/DirectML); missing: " + str(exc)
        ) from exc
    return np, ort


def percentile(values: list[float], fraction: float) -> float:
    if not values:
        return 0.0
    ordered = sorted(values)
    position = (len(ordered) - 1) * fraction
    lower = math.floor(position)
    upper = math.ceil(position)
    if lower == upper:
        return ordered[lower]
    return ordered[lower] + (ordered[upper] - ordered[lower]) * (position - lower)


def timed_once(fn) -> float:
    started = time.perf_counter_ns()
    fn()
    return round((time.perf_counter_ns() - started) / 1_000_000.0, 3)


def make_feeds(session, np, seq_len: int, batch: int = 1) -> dict:
    """Build synthetic inputs from ONNX graph input metadata.

    Token-classification encoders exported from Hugging Face normally expose
    input_ids, attention_mask and optionally token_type_ids. Zeros keep the
    benchmark independent of tokenizer vocabulary while exercising the same
    matmuls/attention shapes as a real 16/64/128/256-token phrase.
    """
    feeds = {}
    for item in session.get_inputs():
        name = item.name.lower()
        shape = list(item.shape) if item.shape else ["batch", "sequence"]
        concrete = []
        for index, dim in enumerate(shape):
            if isinstance(dim, int) and dim > 0:
                concrete.append(dim)
            elif index == 0:
                concrete.append(batch)
            elif index == 1:
                concrete.append(seq_len)
            else:
                raise SystemExit(
                    f"unsupported dynamic axis {index} in input {item.name}: {item.shape}"
                )
        elem_type = item.type
        if "int64" in elem_type:
            array = np.zeros(concrete, dtype=np.int64)
        elif "int32" in elem_type:
            array = np.zeros(concrete, dtype=np.int32)
        elif "float16" in elem_type:
            array = np.zeros(concrete, dtype=np.float16)
        else:
            array = np.zeros(concrete, dtype=np.float32)
        if "attention_mask" in name:
            array.fill(1)
        feeds[item.name] = array
    required = {item.name.lower() for item in session.get_inputs()}
    if not any("input_ids" in name for name in required):
        raise SystemExit(f"model has no input_ids input: {sorted(required)}")
    return feeds


def cpu_rss_mb() -> float | None:
    try:
        import resource
    except ImportError:
        resource = None
    if resource is not None:
        rss = resource.getrusage(resource.RUSAGE_SELF).ru_maxrss
        # Linux reports KiB, macOS reports bytes.
        if rss > 10_000_000:
            return round(rss / 1024 / 1024, 1)
        return round(rss / 1024, 1)
    try:
        from psutil import Process

        return round(Process().memory_info().rss / 1024 / 1024, 1)
    except Exception:
        return None


def model_size_mb(path: str | Path) -> float:
    return round(Path(path).stat().st_size / 1024 / 1024, 2)


def parse_int_list(value: str) -> list[int]:
    return [int(part) for part in value.split(",") if part.strip()]
