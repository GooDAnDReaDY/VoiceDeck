#!/usr/bin/env python3
"""Stage 2: train the token-classification cleanup model.

Trains three heads (delete risk tier, punctuation after, case) on labeled
pairs from align_labels.py. Uses class-weighted focal cross-entropy against
filler/rare-punctuation imbalance, validation early stopping and saves the
best PyTorch checkpoint plus tokenizer/config for evaluation/export.
"""
from __future__ import annotations

import argparse
import json
import math
import random
import time
from collections import Counter
from pathlib import Path

import torch
import torch.nn as nn
import torch.nn.functional as F
from safetensors.torch import load_file, save_file
from torch.utils.data import DataLoader, Dataset
from transformers import AutoModel, AutoTokenizer

import align_labels as align
import schema

DELETE_LABELS = schema.DELETE_LABELS
PUNCT_LABELS = schema.PUNCT_LABELS
CASE_LABELS = schema.CASE_LABELS
QUOTE_LABELS = schema.QUOTE_LABELS
DELETE_TO_ID = {name: i for i, name in enumerate(DELETE_LABELS)}
PUNCT_TO_ID = {name: i for i, name in enumerate(PUNCT_LABELS)}
CASE_TO_ID = {name: i for i, name in enumerate(CASE_LABELS)}
QUOTE_TO_ID = {name: i for i, name in enumerate(QUOTE_LABELS)}
LINE_LABELS = schema.LINE_LABELS
LINE_TO_ID = {name: i for i, name in enumerate(LINE_LABELS)}


def checked_path(raw: str, must_exist: bool) -> Path:
    candidate = Path(raw).expanduser()
    if ".." in candidate.parts:
        raise SystemExit("parent-directory traversal is not allowed")
    resolved = candidate.resolve()
    if must_exist and not resolved.is_file():
        raise SystemExit(f"input file not found: {resolved}")
    return resolved


class CleanupDataset(Dataset):
    def __init__(self, rows):
        self.rows = rows

    def __len__(self):
        return len(self.rows)

    def __getitem__(self, index):
        return self.rows[index]


class LoRALinear(nn.Module):
    def __init__(self, base: nn.Linear, rank: int, alpha: float):
        super().__init__()
        self.base = base
        for param in self.base.parameters():
            param.requires_grad = False
        self.lora_a = nn.Linear(base.in_features, rank, bias=False)
        self.lora_b = nn.Linear(rank, base.out_features, bias=False)
        nn.init.kaiming_uniform_(self.lora_a.weight, a=math.sqrt(5))
        nn.init.zeros_(self.lora_b.weight)
        self.scaling = alpha / max(1, rank)
        self.dropout = nn.Dropout(0.05)

    def forward(self, x):
        return self.base(x) + self.lora_b(self.lora_a(self.dropout(x))) * self.scaling


def inject_lora(model, rank: int, alpha: float) -> int:
    for param in model.encoder.parameters():
        param.requires_grad = False
    count = 0
    for layer in model.encoder.encoder.layer:
        attention = layer.attention
        attention.self.query = LoRALinear(attention.self.query, rank, alpha)
        attention.self.value = LoRALinear(attention.self.value, rank, alpha)
        attention.output.dense = LoRALinear(attention.output.dense, rank, alpha)
        count += 3
    return count


class CleanupModel(nn.Module):
    def __init__(self, base_name: str):
        super().__init__()
        self.encoder = AutoModel.from_pretrained(base_name)
        hidden = self.encoder.config.hidden_size
        self.dropout = nn.Dropout(0.1)
        self.delete_head = nn.Linear(hidden, len(DELETE_LABELS))
        self.punct_head = nn.Linear(hidden, len(PUNCT_LABELS))
        self.case_head = nn.Linear(hidden, len(CASE_LABELS))
        self.quote_head = nn.Linear(hidden, len(QUOTE_LABELS))
        self.line_head = nn.Linear(hidden, len(LINE_LABELS))
        self.accepts_token_type_ids = "token_type_ids" in getattr(
            self.encoder.forward, "__code__", None
        ).co_varnames if hasattr(getattr(self.encoder.forward, "__code__", None), "co_varnames") else True
        if self.accepts_token_type_ids is False:
            # Fallback for wrapped forwards: inspect signature.
            import inspect

            self.accepts_token_type_ids = "token_type_ids" in inspect.signature(
                self.encoder.forward
            ).parameters

    def forward(self, input_ids, attention_mask, token_type_ids=None):
        kwargs = {"input_ids": input_ids, "attention_mask": attention_mask}
        if token_type_ids is not None and self.accepts_token_type_ids:
            kwargs["token_type_ids"] = token_type_ids
        output = self.encoder(**kwargs)
        hidden = self.dropout(output.last_hidden_state)
        return (
            self.delete_head(hidden),
            self.punct_head(hidden),
            self.case_head(hidden),
            self.quote_head(hidden),
            self.line_head(hidden),
        )


def focal_cross_entropy(logits, targets, weight=None, gamma=0.0, ignore_index=-100):
    mask = targets.ne(ignore_index)
    if not mask.any():
        return logits.sum() * 0.0
    logits = logits[mask]
    targets = targets[mask]
    log_probs = F.log_softmax(logits, dim=-1)
    log_pt = log_probs.gather(1, targets.unsqueeze(1)).squeeze(1)
    loss = -log_pt
    if weight is not None:
        loss = loss * weight[targets]
    if gamma > 0:
        loss = loss * (1.0 - log_pt.exp()).pow(gamma)
    return loss.mean()


def build_rows(
    pairs_path: Path,
    language: str | None,
    drop_mismatch: bool,
    mask_punct_sources: set[str] | None = None,
):
    rows = []
    total = 0
    skipped_mismatch = 0
    mask_sources = mask_punct_sources or set()
    with pairs_path.open(encoding="utf-8") as handle:
        for line in handle:
            line = line.strip()
            if not line:
                continue
            row = json.loads(line)
            if language and row.get("language", language) != language:
                continue
            total += 1
            labels = align.align_pair(row["raw_text"], row["target_text"])
            reconstructed = align.cleanup_from_labels(row["raw_text"], labels)
            if reconstructed != row["target_text"]:
                skipped_mismatch += 1
                if drop_mismatch:
                    continue
            units = [unit["text"] for unit in align.extract_units(row["raw_text"])]
            if not units:
                continue
            if len(units) != len(labels):
                raise RuntimeError("unit/label count mismatch")
            rows.append(
                {
                    "id": row.get("id", f"row-{total}"),
                    "units": units,
                    "labels": labels,
                    "mask_punct": bool(row.get("source") in mask_sources),
                }
            )
    return rows, total, skipped_mismatch


def class_weight_tensor(counts, labels, device, max_weight=20.0):
    total = sum(counts.get(name, 0) for name in labels)
    weights = []
    for name in labels:
        count = counts.get(name, 0)
        weights.append(
            min(max_weight, total / max(1, len(labels) * count)) if count else 1.0
        )
    return torch.tensor(weights, dtype=torch.float32, device=device)


def collate_factory(tokenizer, max_length):
    def collate(batch):
        encoded = tokenizer(
            [row["units"] for row in batch],
            is_split_into_words=True,
            padding=True,
            truncation=True,
            max_length=max_length,
            return_tensors="pt",
        )
        batch_size, seq_len = encoded["input_ids"].shape
        delete_ids = torch.full((batch_size, seq_len), -100, dtype=torch.long)
        punct_ids = torch.full((batch_size, seq_len), -100, dtype=torch.long)
        case_ids = torch.full((batch_size, seq_len), -100, dtype=torch.long)
        quote_ids = torch.full((batch_size, seq_len), -100, dtype=torch.long)
        line_ids = torch.full((batch_size, seq_len), -100, dtype=torch.long)
        for b, row in enumerate(batch):
            seen_words = set()
            for position, word_id in enumerate(encoded.word_ids(b)):
                if word_id is None or word_id in seen_words:
                    continue
                seen_words.add(word_id)
                if word_id >= len(row["labels"]):
                    continue
                label = row["labels"][word_id]
                if label["delete"] not in DELETE_TO_ID:
                    continue
                delete_ids[b, position] = DELETE_TO_ID[label["delete"]]
                if not row.get("mask_punct"):
                    punct_ids[b, position] = PUNCT_TO_ID[label["punct_after"]]
                case_ids[b, position] = CASE_TO_ID[label["case"]]
                quote_ids[b, position] = QUOTE_TO_ID[label.get("quote", "O")]
                line_ids[b, position] = LINE_TO_ID[label.get("line", "none")]
        encoded["delete_ids"] = delete_ids
        encoded["punct_ids"] = punct_ids
        encoded["case_ids"] = case_ids
        encoded["quote_ids"] = quote_ids
        encoded["line_ids"] = line_ids
        return encoded

    return collate


def evaluate(model, loader, weights, device, quote_loss_weight=1.0, line_loss_weight=1.0):
    model.eval()
    totals = Counter()
    losses = []
    with torch.no_grad():
        for batch in loader:
            batch = {key: value.to(device) for key, value in batch.items()}
            del_logits, punct_logits, case_logits, quote_logits, line_logits = model(
                batch["input_ids"], batch["attention_mask"], batch.get("token_type_ids")
            )
            loss_del = focal_cross_entropy(
                del_logits, batch["delete_ids"], weights["delete"], gamma=1.0
            )
            loss_punct = focal_cross_entropy(
                punct_logits, batch["punct_ids"], weights["punct"], gamma=0.5
            )
            loss_case = focal_cross_entropy(case_logits, batch["case_ids"], gamma=0.0)
            loss_quote = focal_cross_entropy(
                quote_logits, batch["quote_ids"], weights["quote"], gamma=0.0
            )
            loss_line = focal_cross_entropy(
                line_logits, batch["line_ids"], weights["line"], gamma=0.0
            )
            loss = (
                loss_del
                + loss_punct
                + (0.3 * loss_case)
                + quote_loss_weight * loss_quote
                + line_loss_weight * loss_line
            )
            losses.append(loss.item())
            totals["n"] += 1
            totals["del_ok"] += (
                del_logits.argmax(-1)[batch["delete_ids"].ne(-100)]
                == batch["delete_ids"][batch["delete_ids"].ne(-100)]
            ).sum().item()
            totals["del_n"] += int(batch["delete_ids"].ne(-100).sum().item())
            totals["punct_ok"] += (
                punct_logits.argmax(-1)[batch["punct_ids"].ne(-100)]
                == batch["punct_ids"][batch["punct_ids"].ne(-100)]
            ).sum().item()
            totals["punct_n"] += int(batch["punct_ids"].ne(-100).sum().item())
            totals["quote_ok"] += (
                quote_logits.argmax(-1)[batch["quote_ids"].ne(-100)]
                == batch["quote_ids"][batch["quote_ids"].ne(-100)]
            ).sum().item()
            totals["quote_n"] += int(batch["quote_ids"].ne(-100).sum().item())
            totals["line_ok"] += (
                line_logits.argmax(-1)[batch["line_ids"].ne(-100)]
                == batch["line_ids"][batch["line_ids"].ne(-100)]
            ).sum().item()
            totals["line_n"] += int(batch["line_ids"].ne(-100).sum().item())
    return {
        "loss": sum(losses) / max(1, len(losses)),
        "delete_acc": totals["del_ok"] / max(1, totals["del_n"]),
        "punct_acc": totals["punct_ok"] / max(1, totals["punct_n"]),
        "quote_acc": totals["quote_ok"] / max(1, totals["quote_n"]),
        "line_acc": totals["line_ok"] / max(1, totals["line_n"]),
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--pairs", required=True, help="raw/target pairs JSONL")
    parser.add_argument("--base", default="cointegrated/rubert-tiny2")
    parser.add_argument(
        "--init",
        default="",
        help="optional previous CleanupModel checkpoint directory to initialize weights",
    )
    parser.add_argument("--language", default="ru", choices=["ru", "en"])
    parser.add_argument("--out", required=True, help="checkpoint directory")
    parser.add_argument("--epochs", type=int, default=3)
    parser.add_argument("--batch-size", type=int, default=16)
    parser.add_argument("--max-length", type=int, default=160)
    parser.add_argument("--lr", type=float, default=3e-4)
    parser.add_argument("--max-train", type=int, default=0, help="limit rows (0 = all)")
    parser.add_argument("--val-fraction", type=float, default=0.08)
    parser.add_argument("--seed", type=int, default=42)
    parser.add_argument("--threads", type=int, default=8)
    parser.add_argument("--device", choices=["auto", "cpu", "cuda"], default="auto")
    parser.add_argument("--keep-mismatch", action="store_true")
    parser.add_argument(
        "--mask-punct-sources",
        default="",
        help="comma-separated pair sources whose punctuation loss is masked",
    )
    parser.add_argument("--log-every", type=int, default=50)
    parser.add_argument(
        "--freeze-encoder",
        action="store_true",
        help="train only output heads; keep the encoder weights frozen",
    )
    parser.add_argument(
        "--freeze-core-heads",
        action="store_true",
        help="keep delete/punct/case heads frozen and train only quote heads",
    )
    parser.add_argument(
        "--quote-loss-weight",
        type=float,
        default=1.0,
        help="multiplier for the quote BIO-head loss",
    )
    parser.add_argument(
        "--line-loss-weight",
        type=float,
        default=1.0,
        help="multiplier for the newline/bullet head loss",
    )
    parser.add_argument(
        "--lora-rank",
        type=int,
        default=0,
        help="inject rank-r LoRA adapters into encoder attention (0 = disabled)",
    )
    parser.add_argument("--lora-alpha", type=float, default=16.0)
    parser.add_argument(
        "--distill-core-weight",
        type=float,
        default=0.0,
        help="KL weight keeping core heads close to the initial checkpoint",
    )
    parser.add_argument(
        "--distill-nonquote-only",
        action="store_true",
        help="apply core KL distillation only to rows without quote targets",
    )
    args = parser.parse_args()
    pairs_path = checked_path(args.pairs, must_exist=True)
    out_dir = checked_path(args.out, must_exist=False)
    out_dir.mkdir(parents=True, exist_ok=True)
    random.seed(args.seed)
    torch.manual_seed(args.seed)
    torch.set_num_threads(args.threads)
    if args.device == "cuda" or (args.device == "auto" and torch.cuda.is_available()):
        if not torch.cuda.is_available():
            raise SystemExit("CUDA requested but torch.cuda.is_available() is false")
        device = torch.device("cuda")
        torch.cuda.manual_seed_all(args.seed)
        torch.backends.cudnn.benchmark = True
    else:
        device = torch.device("cpu")

    mask_punct_sources = {
        item.strip()
        for item in args.mask_punct_sources.split(",")
        if item.strip()
    }
    rows, total, skipped = build_rows(
        pairs_path,
        args.language,
        drop_mismatch=not args.keep_mismatch,
        mask_punct_sources=mask_punct_sources,
    )
    random.Random(args.seed).shuffle(rows)
    if args.max_train and len(rows) > args.max_train:
        rows = rows[: args.max_train]
    if len(rows) < 10:
        raise SystemExit(f"not enough labeled rows: {len(rows)} (read {total}, mismatch skipped {skipped})")
    val_size = max(1, int(len(rows) * args.val_fraction))
    val_rows = rows[:val_size]
    train_rows = rows[val_size:]
    print(
        f"labeled rows={len(rows)} total_pairs={total} mismatch_skipped={skipped} "
        f"train={len(train_rows)} val={len(val_rows)}",
        flush=True,
    )

    tokenizer = AutoTokenizer.from_pretrained(args.base)
    model = CleanupModel(args.base).to(device)
    init_state = None
    if args.init:
        init_candidate = Path(args.init).expanduser()
        if ".." in init_candidate.parts:
            raise SystemExit("parent-directory traversal is not allowed")
        init_dir = init_candidate.resolve()
        init_weights = init_dir / "model.safetensors"
        if not init_weights.is_file():
            raise SystemExit(f"init checkpoint not found: {init_weights}")
        init_state = load_file(str(init_weights), device=str(device))
        # A head whose label set grew (punctuation, line, delete) keeps its
        # old shape in the checkpoint; keep every tensor that still fits and
        # let the new rows start from scratch.
        model_state = model.state_dict()
        merged_state = {}
        for key, value in init_state.items():
            target = model_state.get(key)
            if target is None:
                continue
            if target.shape == value.shape:
                merged_state[key] = value
            elif (
                value.dim() == target.dim()
                and value.shape[1:] == target.shape[1:]
                and value.shape[0] < target.shape[0]
            ):
                # The label set grew: keep the learned rows and let the
                # new classes start from scratch.
                grown = target.clone()
                grown[: value.shape[0]] = value
                merged_state[key] = grown
        init_state = merged_state
        missing, unexpected = model.load_state_dict(init_state, strict=False)
        print(
            f"initialized model weights from {init_dir} "
            f"missing={len(missing)} unexpected={len(unexpected)}",
            flush=True,
        )
    teacher = None
    if args.distill_core_weight > 0.0:
        if init_state is None:
            raise SystemExit("--distill-core-weight requires --init")
        teacher = CleanupModel(args.base).to(device)
        teacher.load_state_dict(init_state, strict=False)
        for param in teacher.parameters():
            param.requires_grad = False
        teacher.eval()
    if args.lora_rank > 0:
        if args.freeze_encoder:
            raise SystemExit("--lora-rank cannot be combined with --freeze-encoder")
        injected = inject_lora(model, args.lora_rank, args.lora_alpha)
        model.to(device)
        print(f"injected LoRA r={args.lora_rank} alpha={args.lora_alpha} into {injected} layers", flush=True)
    if args.freeze_encoder:
        for param in model.encoder.parameters():
            param.requires_grad = False
    if args.freeze_core_heads:
        for module in (model.delete_head, model.punct_head, model.case_head):
            for param in module.parameters():
                param.requires_grad = False
    trainable = sum(p.numel() for p in model.parameters() if p.requires_grad)
    total_params = sum(p.numel() for p in model.parameters())
    print(
        f"device={device} ({torch.cuda.get_device_name(0) if device.type == 'cuda' else 'CPU'}) "
        f"base={args.base} trainable={trainable}/{total_params}",
        flush=True,
    )
    collate = collate_factory(tokenizer, args.max_length)
    train_loader = DataLoader(
        CleanupDataset(train_rows),
        batch_size=args.batch_size,
        shuffle=True,
        collate_fn=collate,
        num_workers=0,
        pin_memory=device.type == "cuda",
    )
    val_loader = DataLoader(
        CleanupDataset(val_rows),
        batch_size=args.batch_size,
        shuffle=False,
        collate_fn=collate,
        num_workers=0,
        pin_memory=device.type == "cuda",
    )

    delete_counts = Counter()
    punct_counts = Counter()
    quote_counts = Counter()
    line_counts = Counter()
    for row in train_rows:
        for label in row["labels"]:
            delete_counts[label["delete"]] += 1
            punct_counts[label["punct_after"]] += 1
            quote_counts[label.get("quote", "O")] += 1
            line_counts[label.get("line", "none")] += 1
    weights = {
        "delete": class_weight_tensor(delete_counts, DELETE_LABELS, device),
        "punct": class_weight_tensor(punct_counts, PUNCT_LABELS, device),
        "quote": class_weight_tensor(
            quote_counts, QUOTE_LABELS, device, max_weight=100.0
        ),
        "line": class_weight_tensor(
            line_counts, LINE_LABELS, device, max_weight=100.0
        ),
    }
    print(
        f"delete_counts={dict(delete_counts)} punct_counts={dict(punct_counts)} "
        f"quote_counts={dict(quote_counts)}",
        f"line_counts={dict(line_counts)}",
        flush=True,
    )

    optimizer = torch.optim.AdamW(
        [param for param in model.parameters() if param.requires_grad],
        lr=args.lr,
        weight_decay=0.01,
    )
    total_steps = max(1, args.epochs * len(train_loader))
    warmup_steps = max(1, int(total_steps * 0.1))

    def lr_lambda(step):
        if step < warmup_steps:
            return (step + 1) / warmup_steps
        progress = (step - warmup_steps) / max(1, total_steps - warmup_steps)
        return 0.1 + 0.9 * 0.5 * (1.0 + math.cos(math.pi * progress))

    scheduler = torch.optim.lr_scheduler.LambdaLR(optimizer, lr_lambda)
    best_val = float("inf")
    history = []
    started = time.time()
    step = 0
    for epoch in range(1, args.epochs + 1):
        model.train()
        running = []
        for batch_index, batch in enumerate(train_loader, 1):
            step += 1
            batch = {key: value.to(device) for key, value in batch.items()}
            optimizer.zero_grad(set_to_none=True)
            del_logits, punct_logits, case_logits, quote_logits, line_logits = model(
                batch["input_ids"], batch["attention_mask"], batch.get("token_type_ids")
            )
            loss_del = focal_cross_entropy(
                del_logits, batch["delete_ids"], weights["delete"], gamma=1.0
            )
            loss_punct = focal_cross_entropy(
                punct_logits, batch["punct_ids"], weights["punct"], gamma=0.5
            )
            loss_case = focal_cross_entropy(case_logits, batch["case_ids"], gamma=0.0)
            loss_quote = focal_cross_entropy(
                quote_logits, batch["quote_ids"], weights["quote"], gamma=0.0
            )
            loss_line = focal_cross_entropy(
                line_logits, batch["line_ids"], weights["line"], gamma=0.0
            )
            loss = (
                loss_del
                + loss_punct
                + (0.3 * loss_case)
                + args.quote_loss_weight * loss_quote
                + args.line_loss_weight * loss_line
            )
            if teacher is not None:
                with torch.no_grad():
                    t_del, t_punct, t_case, _ = teacher(
                        batch["input_ids"],
                        batch["attention_mask"],
                        batch.get("token_type_ids"),
                    )
                mask = batch["attention_mask"].bool()
                if args.distill_nonquote_only:
                    has_quote = (batch["quote_ids"] > 0).any(dim=1)
                    mask = mask & (~has_quote).unsqueeze(1)
                if mask.any():
                    temp = 2.0
                    distill = (
                        F.kl_div(
                            F.log_softmax(del_logits[mask] / temp, dim=-1),
                            F.softmax(t_del[mask] / temp, dim=-1),
                            reduction="batchmean",
                        )
                        + F.kl_div(
                            F.log_softmax(punct_logits[mask] / temp, dim=-1),
                            F.softmax(t_punct[mask] / temp, dim=-1),
                            reduction="batchmean",
                        )
                        + F.kl_div(
                            F.log_softmax(case_logits[mask] / temp, dim=-1),
                            F.softmax(t_case[mask] / temp, dim=-1),
                            reduction="batchmean",
                        )
                    ) * (temp * temp) / 3.0
                    loss = loss + args.distill_core_weight * distill
            loss.backward()
            torch.nn.utils.clip_grad_norm_(model.parameters(), 1.0)
            optimizer.step()
            scheduler.step()
            running.append(loss.item())
            if batch_index % args.log_every == 0:
                print(
                    f"epoch {epoch} step {batch_index}/{len(train_loader)} "
                    f"loss={sum(running[-args.log_every:]) / min(len(running), args.log_every):.4f} "
                    f"elapsed={time.time() - started:.1f}s",
                    flush=True,
                )
        metrics = evaluate(
            model, val_loader, weights, device, args.quote_loss_weight, args.line_loss_weight
        )
        print(f"epoch {epoch} val={metrics} elapsed={time.time() - started:.1f}s", flush=True)
        history.append({"epoch": epoch, "train_loss": sum(running) / max(1, len(running)), **metrics})
        if metrics["loss"] < best_val:
            best_val = metrics["loss"]
            tokenizer.save_pretrained(out_dir)
            state = {
                key: value.detach().cpu().contiguous()
                for key, value in model.state_dict().items()
            }
            save_file(state, str(out_dir / "model.safetensors"))
            config = {
                "base_name": args.base,
                "max_length": args.max_length,
                "labels": {
                    "delete": DELETE_LABELS,
                    "punct_after": PUNCT_LABELS,
                    "case": CASE_LABELS,
                    "line": LINE_LABELS,
                    "quote": QUOTE_LABELS,
                },
                "args": vars(args),
                "epoch": epoch,
                "val": metrics,
                "dataset": {
                    "rows": len(rows),
                    "train_rows": len(train_rows),
                    "val_rows": len(val_rows),
                    "delete_counts": dict(delete_counts),
                    "punct_counts": dict(punct_counts),
                    "quote_counts": dict(quote_counts),
                },
                "history": history,
            }
            (out_dir / "config.json").write_text(
                json.dumps(config, indent=2, ensure_ascii=False) + "\n",
                encoding="utf-8",
            )
            print(f"saved best checkpoint (val_loss={best_val:.4f}) to {out_dir}", flush=True)
    print(f"training done in {time.time() - started:.1f}s; best_val={best_val:.4f}", flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
