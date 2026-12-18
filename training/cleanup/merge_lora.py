#!/usr/bin/env python3
"""Merge LoRA adapters from a cleanup checkpoint into plain model weights.

The training trainer injects LoRALinear wrappers around attention projections.
Evaluation/export and the Rust ONNX runtime expect ordinary CleanupModel keys,
so this script merges B @ A * scaling into each wrapped base weight, unwraps
the modules, and writes a standard checkpoint directory.
"""
from __future__ import annotations

import argparse
import json
import shutil
from pathlib import Path

import torch
from safetensors.torch import load_file, save_file

import train


def checked_path(raw: str, must_exist: bool) -> Path:
    candidate = Path(raw).expanduser()
    if ".." in candidate.parts:
        raise SystemExit("parent-directory traversal is not allowed")
    resolved = candidate.resolve()
    if must_exist and not resolved.is_file() and not resolved.is_dir():
        raise SystemExit(f"input path not found: {resolved}")
    return resolved


def merge_lora_modules(model: torch.nn.Module) -> int:
    merged = 0
    for parent in list(model.modules()):
        for name, child in list(parent.named_children()):
            if isinstance(child, train.LoRALinear):
                base = child.base
                with torch.no_grad():
                    delta = child.lora_b.weight @ child.lora_a.weight
                    base.weight.add_(delta * child.scaling)
                setattr(parent, name, base)
                merged += 1
    return merged


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--checkpoint", required=True)
    parser.add_argument("--out", required=True)
    args = parser.parse_args()
    source = checked_path(args.checkpoint, must_exist=True)
    config_path = source / "config.json"
    weights_path = source / "model.safetensors"
    if not config_path.is_file() or not weights_path.is_file():
        raise SystemExit(f"checkpoint is incomplete: {source}")
    config = json.loads(config_path.read_text(encoding="utf-8"))
    train_args = config.get("args", {})
    rank = int(train_args.get("lora_rank", 0))
    alpha = float(train_args.get("lora_alpha", 16.0))
    if rank <= 0:
        raise SystemExit("checkpoint has no lora_rank in config args")
    out_dir = checked_path(args.out, must_exist=False)
    out_dir.mkdir(parents=True, exist_ok=True)
    tokenizer = train.AutoTokenizer.from_pretrained(source)
    model = train.CleanupModel(config["base_name"])
    injected = train.inject_lora(model, rank, alpha)
    state = load_file(str(weights_path), device="cpu")
    missing, unexpected = model.load_state_dict(state, strict=False)
    print(
        f"loaded lora checkpoint: injected={injected} missing={len(missing)} "
        f"unexpected={len(unexpected)}",
        flush=True,
    )
    if missing or unexpected:
        bad_missing = [key for key in missing if "lora_" not in key]
        if bad_missing:
            print("WARNING missing keys:", bad_missing[:10], flush=True)
    merged = merge_lora_modules(model)
    tokenizer.save_pretrained(out_dir)
    save_file(
        {key: value.detach().cpu().contiguous() for key, value in model.state_dict().items()},
        str(out_dir / "model.safetensors"),
    )
    config["lora_merged"] = True
    config.setdefault("args", {})["lora_rank"] = 0
    (out_dir / "config.json").write_text(
        json.dumps(config, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
    )
    print(f"merged {merged} LoRA modules -> {out_dir}", flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
