#!/usr/bin/env python3
"""Evaluate a trained cleanup checkpoint on the fixed benchmark v1.

Runs the model's three heads, decodes only allowed edits (protected spans are
kept verbatim), and reports exact-match / WER / CER, deletion F0.5 by risk
tier, punctuation F1, protected-span preservation, do-no-harm, idempotency,
ITN anti-patterns and per-slice breakdown.
"""
from __future__ import annotations

import argparse
import json
from collections import Counter
from pathlib import Path

import torch
import torch.nn.functional as F
from safetensors.torch import load_file
from transformers import AutoTokenizer

import align_labels as align
import schema
import train

DELETE_LABELS = schema.DELETE_LABELS
PUNCT_LABELS = schema.PUNCT_LABELS
CASE_LABELS = schema.CASE_LABELS
QUOTE_LABELS = schema.QUOTE_LABELS
LINE_LABELS = schema.LINE_LABELS


def checked_path(raw: str, must_exist: bool) -> Path:
    candidate = Path(raw).expanduser()
    if ".." in candidate.parts:
        raise SystemExit("parent-directory traversal is not allowed")
    resolved = candidate.resolve()
    if must_exist and not resolved.is_file():
        raise SystemExit(f"input file not found: {resolved}")
    return resolved


def normalize_words(text: str) -> list[str]:
    cleaned = "".join(ch.lower() if ch.isalnum() else " " for ch in text)
    return cleaned.split()


def edit_distance(left: list[str], right: list[str]) -> int:
    if len(left) < len(right):
        left, right = right, left
    previous = list(range(len(right) + 1))
    for i, item in enumerate(left, 1):
        current = [i]
        for j, other in enumerate(right, 1):
            current.append(
                min(
                    previous[j] + 1,
                    current[j - 1] + 1,
                    previous[j - 1] + (item != other),
                )
            )
        previous = current
    return previous[-1]


class Runner:
    def __init__(
        self,
        checkpoint: Path,
        device_name: str,
        max_length: int = 0,
        window: int = 96,
        overlap: int = 16,
    ):
        if window < 1 or overlap < 0 or overlap >= window:
            raise SystemExit("require window >= 1 and 0 <= overlap < window")
        config_path = checkpoint / "config.json"
        weights_path = checkpoint / "model.safetensors"
        if not config_path.is_file() or not weights_path.is_file():
            raise SystemExit(f"checkpoint needs config.json and model.safetensors in {checkpoint}")
        self.checkpoint = json.loads(config_path.read_text(encoding="utf-8"))
        self.tokenizer = AutoTokenizer.from_pretrained(checkpoint)
        if device_name == "auto":
            self.device = torch.device("cuda" if torch.cuda.is_available() else "cpu")
        else:
            self.device = torch.device(device_name)
        if self.device.type == "cuda" and not torch.cuda.is_available():
            raise SystemExit("CUDA requested but unavailable")
        self.model = train.CleanupModel(self.checkpoint["base_name"]).to(self.device)
        state = load_file(str(weights_path), device=str(self.device))
        self.model.load_state_dict(state, strict=False)
        self.has_quote_head = "quote" in self.checkpoint.get("labels", {}) and any(
            key.startswith("quote_head.") for key in state
        )
        self.model.eval()
        self.max_length = max_length or int(self.checkpoint["max_length"])
        self.window = window
        self.overlap = overlap

    def _run_units(self, units: list[str], unit_offset: int, accum, counts):
        encoded = self.tokenizer(
            [units],
            is_split_into_words=True,
            truncation=True,
            max_length=self.max_length,
            return_tensors="pt",
        )
        word_ids = encoded.word_ids(0)
        encoded = {key: value.to(self.device) for key, value in encoded.items()}
        with torch.no_grad():
            del_logits, punct_logits, case_logits, quote_logits, line_logits = self.model(
                encoded["input_ids"],
                encoded["attention_mask"],
                encoded.get("token_type_ids"),
            )
        seen = set()
        window_len = len(units)
        for position, word_id in enumerate(word_ids):
            if word_id is None or word_id in seen:
                continue
            seen.add(word_id)
            index = unit_offset + word_id
            if index >= len(counts):
                break
            # Weight predictions by distance from the window edge so tokens
            # near a window boundary are dominated by the overlapping window
            # that sees more surrounding context.
            local = min(max(word_id, 0), window_len - 1)
            weight = float(min(local + 1, window_len - local))
            accum[0][index] += F.log_softmax(del_logits[0, position], dim=-1).float().cpu() * weight
            accum[1][index] += F.log_softmax(punct_logits[0, position], dim=-1).float().cpu() * weight
            accum[2][index] += F.log_softmax(case_logits[0, position], dim=-1).float().cpu() * weight
            if self.has_quote_head:
                accum[3][index] += (
                    F.log_softmax(quote_logits[0, position], dim=-1).float().cpu() * weight
                )
            accum[4][index] += (
                F.log_softmax(line_logits[0, position], dim=-1).float().cpu() * weight
            )
            counts[index] += weight

    def predict_labels(self, raw_text: str) -> tuple[list[dict], list[dict]]:
        units = align.extract_units(raw_text)
        if not units:
            return [], []
        size = len(units)
        delete_acc = torch.zeros(size, len(DELETE_LABELS))
        punct_acc = torch.zeros(size, len(PUNCT_LABELS))
        case_acc = torch.zeros(size, len(CASE_LABELS))
        quote_acc = torch.zeros(size, len(QUOTE_LABELS))
        line_acc = torch.zeros(size, len(LINE_LABELS))
        counts = torch.zeros(size)
        step = max(1, self.window - self.overlap)
        start = 0
        while start < size:
            end = min(size, start + self.window)
            texts = [unit["text"] for unit in units[start:end]]
            self._run_units(
                texts,
                start,
                (
                    delete_acc,
                    punct_acc,
                    case_acc,
                    quote_acc,
                    line_acc,
                ),
                counts,
            )
            if end >= size:
                break
            start += step
        labels = []
        for index, unit in enumerate(units):
            denom = max(1.0, float(counts[index]))
            labels.append(
                {
                    "delete": DELETE_LABELS[int((delete_acc[index] / denom).argmax())],
                    "punct_after": PUNCT_LABELS[int((punct_acc[index] / denom).argmax())],
                    "case": CASE_LABELS[int((case_acc[index] / denom).argmax())],
                    "quote": QUOTE_LABELS[int((quote_acc[index] / denom).argmax())],
                    "line": LINE_LABELS[int((line_acc[index] / denom).argmax())],
                }
            )
            if unit["protected"]:
                labels[-1]["delete"] = "KEEP"
                labels[-1]["case"] = "keep"
        return labels, units

    def cleanup(self, raw_text: str) -> str:
        labels, units = self.predict_labels(raw_text)
        if not units:
            return raw_text.strip()
        return align.cleanup_from_labels(raw_text, labels)


def prf(tp: int, fp: int, fn: int, beta: float = 1.0) -> dict:
    precision = tp / (tp + fp) if tp + fp else 0.0
    recall = tp / (tp + fn) if tp + fn else 0.0
    if precision == 0 and recall == 0:
        f = 0.0
    else:
        b2 = beta * beta
        f = (1 + b2) * precision * recall / (b2 * precision + recall)
    return {
        "precision": round(precision, 4),
        "recall": round(recall, 4),
        "f": round(f, 4),
        "tp": tp,
        "fp": fp,
        "fn": fn,
    }


def quote_spans(labels: list[dict]) -> set[tuple[int, int]]:
    """Extract balanced quote spans from BIO labels over kept units."""
    spans: list[tuple[int, int]] = []
    start: int | None = None
    last: int | None = None
    for index, label in enumerate(labels):
        if label.get("delete") != "KEEP":
            continue
        tag = label.get("quote", "O")
        if tag == "B-QUOTE":
            if start is not None and last is not None:
                spans.append((start, last))
            start = last = index
        elif tag == "I-QUOTE":
            if start is None:
                start = index
            last = index
        elif start is not None and last is not None:
            spans.append((start, last))
            start = last = None
    if start is not None and last is not None:
        spans.append((start, last))
    return set(spans)


def evaluate_rows(runner: Runner, rows: list[dict], with_idempotency: bool = True) -> dict:
    totals = Counter()
    delete_tp = delete_fp = delete_fn = 0
    tier_counts = {
        name: Counter()
        for name in ("FILLER_VOCAL", "REPEAT", "FILLER_DISCOURSE", "B-REPAIR", "I-REPAIR")
    }
    punct_tp = punct_fp = punct_fn = 0
    protected_total = protected_preserved = 0
    quote_tp = quote_fp = quote_fn = 0
    slice_stats: dict[str, Counter] = {}
    itn_stats = Counter()
    clean_stats = Counter()
    details = []
    for row in rows:
        raw = row["raw_text"]
        target = row["target_text"]
        gold_labels = align.align_pair(raw, target)
        pred_labels, units = runner.predict_labels(raw)
        hypothesis = align.cleanup_from_labels(raw, pred_labels) if units else raw.strip()
        gold_quotes = quote_spans(gold_labels)
        pred_quotes = quote_spans(pred_labels)
        quote_tp += len(gold_quotes & pred_quotes)
        quote_fp += len(pred_quotes - gold_quotes)
        quote_fn += len(gold_quotes - pred_quotes)
        ref_words = normalize_words(target)
        hyp_words = normalize_words(hypothesis)
        ref_chars = list("".join(ref_words))
        hyp_chars = list("".join(hyp_words))
        word_edits = edit_distance(ref_words, hyp_words)
        char_edits = edit_distance(ref_chars, hyp_chars)
        totals["n"] += 1
        totals["word_edits"] += word_edits
        totals["words"] += len(ref_words)
        totals["char_edits"] += char_edits
        totals["chars"] += len(ref_chars)
        totals["exact"] += int(hypothesis.strip() == target.strip())
        for unit, gold, pred in zip(units, gold_labels, pred_labels):
            gd = gold["delete"] != "KEEP"
            pd = pred["delete"] != "KEEP"
            if gold["delete"] in tier_counts:
                tier_counts[gold["delete"]]["gold"] += 1
                if pred["delete"] == gold["delete"]:
                    tier_counts[gold["delete"]]["tp"] += 1
                elif pred["delete"] != "KEEP":
                    tier_counts[gold["delete"]]["wrong_class"] += 1
                else:
                    tier_counts[gold["delete"]]["fn"] += 1
            if gd and pd:
                delete_tp += 1
            elif pd and not gd:
                delete_fp += 1
            elif gd and not pd:
                delete_fn += 1
            if gold["delete"] == "KEEP":
                if gold["punct_after"] != "none" and pred["punct_after"] == gold["punct_after"]:
                    punct_tp += 1
                elif gold["punct_after"] != "none":
                    punct_fn += 1
                elif pred["punct_after"] != "none":
                    punct_fp += 1
        raw_spans = schema.protected_spans(raw)
        if raw_spans:
            protected_total += 1
            if all(raw[a:b] in hypothesis for a, b in raw_spans):
                protected_preserved += 1
        row_exact = int(hypothesis.strip() == target.strip())
        row_cer = char_edits / max(1, len(ref_chars))
        for slice_name in row.get("slices", []):
            stat = slice_stats.setdefault(slice_name, Counter())
            stat["n"] += 1
            stat["exact"] += row_exact
            stat["cer"] += row_cer
        if "itn_anti_patterns" in row.get("slices", []):
            itn_stats["n"] += 1
            itn_stats["exact"] += row_exact
            itn_stats["cer"] += row_cer
        if "do_no_harm" in row.get("slices", []):
            clean_stats["n"] += 1
            clean_stats["exact"] += row_exact
            clean_stats["false_edits"] += int(hypothesis.strip() != raw.strip())
        if with_idempotency:
            second = runner.cleanup(hypothesis)
            totals["idempotency_n"] += 1
            totals["idempotency_ok"] += int(second.strip() == hypothesis.strip())
        details.append(
            {
                "id": row["id"],
                "raw_text": raw,
                "target_text": target,
                "hypothesis": hypothesis,
                "exact": bool(row_exact),
                "cer": round(row_cer, 4),
                "slices": row.get("slices", []),
            }
        )
    n = max(1, totals["n"])
    summary = {
        "n": totals["n"],
        "exact_match": round(totals["exact"] / n, 4),
        "wer": round(totals["word_edits"] / max(1, totals["words"]), 4),
        "cer": round(totals["char_edits"] / max(1, totals["chars"]), 4),
        "delete_f05": prf(delete_tp, delete_fp, delete_fn, 0.5),
        "tiers": {
            name: {
                "gold": stat["gold"],
                "recall": round(stat["tp"] / max(1, stat["gold"]), 4),
                "correct": stat["tp"],
                "fn": stat["fn"],
                "wrong_class": stat["wrong_class"],
            }
            for name, stat in tier_counts.items()
        },
        "punct_f1": prf(punct_tp, punct_fp, punct_fn, 1.0),
        "quote_f1": prf(quote_tp, quote_fp, quote_fn, 1.0),
        "protected_spans": {
            "rows": protected_total,
            "preserved": protected_preserved,
            "rate": round(protected_preserved / max(1, protected_total), 4),
        },
        "do_no_harm": {
            "n": clean_stats["n"],
            "exact": round(clean_stats["exact"] / max(1, clean_stats["n"]), 4),
            "false_edit_rate": round(clean_stats["false_edits"] / max(1, clean_stats["n"]), 4),
        },
        "itn_anti_patterns": {
            "n": itn_stats["n"],
            "exact": round(itn_stats["exact"] / max(1, itn_stats["n"]), 4),
            "cer": round(itn_stats["cer"] / max(1, itn_stats["n"]), 4),
        },
        "idempotency": {
            "n": totals["idempotency_n"],
            "rate": round(totals["idempotency_ok"] / max(1, totals["idempotency_n"]), 4),
        },
        "slices": {
            name: {
                "n": stat["n"],
                "exact": round(stat["exact"] / max(1, stat["n"]), 4),
                "cer": round(stat["cer"] / max(1, stat["n"]), 4),
            }
            for name, stat in sorted(slice_stats.items())
        },
    }
    return {"summary": summary, "details": details}


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--checkpoint", required=True, help="checkpoint directory")
    parser.add_argument("--benchmark", required=True, help="benchmark JSONL")
    parser.add_argument("--out", required=True, help="report JSON path")
    parser.add_argument("--language", default="ru", choices=["ru", "en", "all"])
    parser.add_argument("--device", default="auto", choices=["auto", "cpu", "cuda"])
    parser.add_argument("--limit", type=int, default=0)
    parser.add_argument("--no-idempotency", action="store_true")
    parser.add_argument(
        "--ignore-quotes",
        action="store_true",
        help="disable quote-head predictions (core-only parity check)",
    )
    parser.add_argument("--predictions", help="optional JSONL of per-row predictions")
    parser.add_argument("--window", type=int, default=96, help="sliding-window units")
    parser.add_argument("--overlap", type=int, default=16, help="sliding-window overlap units")
    args = parser.parse_args()
    ckpt_dir = checked_path(args.checkpoint, must_exist=False)
    if not ckpt_dir.is_dir():
        raise SystemExit(f"checkpoint directory not found: {ckpt_dir}")
    benchmark_path = checked_path(args.benchmark, must_exist=True)
    out_path = checked_path(args.out, must_exist=False)
    rows = schema.read_jsonl(benchmark_path)
    if args.language != "all":
        rows = [row for row in rows if row["language"] == args.language]
    if args.limit:
        rows = rows[: args.limit]
    if not rows:
        raise SystemExit("no benchmark rows selected")
    runner = Runner(ckpt_dir, args.device, window=args.window, overlap=args.overlap)
    if args.ignore_quotes:
        runner.has_quote_head = False
    print(
        f"eval device={runner.device} rows={len(rows)} language={args.language} "
        f"base={runner.checkpoint['base_name']} quote_head={runner.has_quote_head}",
        flush=True,
    )
    report = evaluate_rows(runner, rows, with_idempotency=not args.no_idempotency)
    report["meta"] = {
        "checkpoint": str(ckpt_dir),
        "benchmark": str(benchmark_path),
        "language": args.language,
        "limit": args.limit,
        "quote_head": runner.has_quote_head,
    }
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    if args.predictions:
        pred_path = checked_path(args.predictions, must_exist=False)
        pred_path.parent.mkdir(parents=True, exist_ok=True)
        with pred_path.open("w", encoding="utf-8") as handle:
            for detail in report["details"]:
                handle.write(json.dumps(detail, ensure_ascii=False) + "\n")
    print(json.dumps(report["summary"], indent=2, ensure_ascii=False))
    print(f"report written to {out_path}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
