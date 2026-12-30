#!/usr/bin/env python3
"""Export a trained cleanup checkpoint to ONNX and dynamic int8.

Loads only safetensors weights + JSON config, exports the three heads with
dynamic batch/sequence axes, dynamically quantizes to int8 for the <=50 MB
Standard target, verifies ONNX Runtime parity, and writes export metadata.
"""
from __future__ import annotations

import argparse
import json
from pathlib import Path

import numpy as np
import torch
import torch.nn as nn
from safetensors.torch import load_file
from transformers import AutoTokenizer

import train


def checked_path(raw: str, must_exist: bool) -> Path:
    candidate = Path(raw).expanduser()
    if ".." in candidate.parts:
        raise SystemExit("parent-directory traversal is not allowed")
    resolved = candidate.resolve()
    if must_exist and not resolved.is_file():
        raise SystemExit(f"input file not found: {resolved}")
    return resolved


class ExportWrapper(nn.Module):
    def __init__(self, model: train.CleanupModel):
        super().__init__()
        self.model = model
        self.accepts_token_type_ids = model.accepts_token_type_ids

    def forward(self, input_ids, attention_mask, token_type_ids):
        if not self.accepts_token_type_ids:
            token_type_ids = None
        delete, punct, case, quote, line = self.model(
            input_ids, attention_mask, token_type_ids
        )
        return delete, punct, case, quote, line


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--checkpoint", required=True, help="checkpoint directory")
    parser.add_argument("--out", required=True, help="output directory")
    parser.add_argument("--quantize", choices=["int8", "int4", "none"], default="int8")
    parser.add_argument("--opset", type=int, default=17)
    args = parser.parse_args()
    if args.quantize == "int4":
        raise SystemExit("int4 export is not implemented yet; use int8 or none")
    ckpt_dir = checked_path(args.checkpoint, must_exist=False)
    if not (ckpt_dir / "config.json").is_file() or not (ckpt_dir / "model.safetensors").is_file():
        raise SystemExit(f"checkpoint missing config.json/model.safetensors: {ckpt_dir}")
    out_dir = checked_path(args.out, must_exist=False)
    out_dir.mkdir(parents=True, exist_ok=True)
    config = json.loads((ckpt_dir / "config.json").read_text(encoding="utf-8"))
    tokenizer = AutoTokenizer.from_pretrained(ckpt_dir)
    model = train.CleanupModel(config["base_name"])
    model.load_state_dict(load_file(str(ckpt_dir / "model.safetensors"), device="cpu"))
    model.eval()
    wrapper = ExportWrapper(model)
    wrapper.eval()

    sample_units = ["Проверь", "GitHub", "Actions", "и", "отчёт"]
    encoded = tokenizer(
        [sample_units],
        is_split_into_words=True,
        truncation=True,
        max_length=int(config["max_length"]),
        return_tensors="pt",
    )
    feed = {
        "input_ids": encoded["input_ids"],
        "attention_mask": encoded["attention_mask"],
        "token_type_ids": encoded.get("token_type_ids", torch.zeros_like(encoded["input_ids"])),
    }
    fp32_path = out_dir / "cleanup_fp32.onnx"
    with torch.no_grad():
        torch.onnx.export(
            wrapper,
            (feed["input_ids"], feed["attention_mask"], feed["token_type_ids"]),
            str(fp32_path),
            input_names=["input_ids", "attention_mask", "token_type_ids"],
            output_names=[
                "delete_logits",
                "punct_logits",
                "case_logits",
                "quote_logits",
                "line_logits",
            ],
            dynamic_axes={
                "input_ids": {0: "batch", 1: "sequence"},
                "attention_mask": {0: "batch", 1: "sequence"},
                "token_type_ids": {0: "batch", 1: "sequence"},
                "delete_logits": {0: "batch", 1: "sequence"},
                "punct_logits": {0: "batch", 1: "sequence"},
                "case_logits": {0: "batch", 1: "sequence"},
                "quote_logits": {0: "batch", 1: "sequence"},
                "line_logits": {0: "batch", 1: "sequence"},
            },
            opset_version=args.opset,
            dynamo=False,
            do_constant_folding=True,
        )
    import onnxruntime as ort

    final_path = fp32_path
    if args.quantize == "int8":
        from onnxruntime.quantization import QuantType, quantize_dynamic

        int8_path = out_dir / "cleanup_int8.onnx"
        # Per-channel scales keep the delete head from flipping near-ties
        # (ru-v37 int8 dropped a leading «Не» and «то» in «то есть» that fp32
        # kept); the file grows by a few hundred kilobytes only.
        quantize_dynamic(
            str(fp32_path),
            str(int8_path),
            weight_type=QuantType.QInt8,
            per_channel=True,
        )
        final_path = int8_path

    fp32_session = ort.InferenceSession(str(fp32_path), providers=["CPUExecutionProvider"])
    final_session = ort.InferenceSession(str(final_path), providers=["CPUExecutionProvider"])
    feeds = {key: value.numpy() for key, value in feed.items()}
    fp32_out = fp32_session.run(None, feeds)
    final_out = final_session.run(None, feeds)
    agreement = []
    for left, right in zip(fp32_out, final_out):
        agreement.append(float((left.argmax(-1) == right.argmax(-1)).mean()))
    meta = {
        "base_name": config["base_name"],
        "quantize": args.quantize,
        "opset": args.opset,
        "max_length": config["max_length"],
        "fp32_path": str(fp32_path),
        "fp32_size_mb": round(fp32_path.stat().st_size / 1048576, 2),
        "final_path": str(final_path),
        "final_size_mb": round(final_path.stat().st_size / 1048576, 2),
        "labels": config["labels"],
        "head_argmax_agreement_with_fp32": {
            "delete": round(agreement[0], 4),
            "punct_after": round(agreement[1], 4),
            "case": round(agreement[2], 4),
            "quote": round(agreement[3], 4),
        },
    }
    (out_dir / "export.json").write_text(
        json.dumps(meta, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
    )
    print(json.dumps(meta, indent=2, ensure_ascii=False))
    if meta["final_size_mb"] > 50:
        print(f"WARNING: {final_path.name} is {meta['final_size_mb']} MB (> 50 MB Standard cap)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
