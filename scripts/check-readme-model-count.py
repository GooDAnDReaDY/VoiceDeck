#!/usr/bin/env python3
"""Keep the model count in the READMEs in sync with the catalog.

The badge, the feature table and the documentation table quote the number
of ASR models; this check fails when any of them drifts from
src-tauri/src/catalog.json. The language-ID detector is a component, not a
catalog entry, and is never counted.
"""

from __future__ import annotations

import json
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]
CATALOG = ROOT / "src-tauri" / "src" / "catalog.json"

# Patterns with {n} placeholders, one per quoted spot.
EXPECT = {
    "README.md": [
        r"Models-{asr}%20ASR",
        r"Catalog of {asr} ASR models",
        r"All {total} catalog entries",
    ],
    "README.ru.md": [
        r"Модели-{asr}%20ASR",
        r"Каталог из {asr} ASR-моделей",
        r"Все {total} записей каталога",
    ],
}
BADGE = re.compile(r"(?:Models|Модели)-(\d+)%20ASR")


def fail(message: str) -> None:
    print(f"readme-model-count: {message}", file=sys.stderr)
    raise SystemExit(1)


def main() -> int:
    catalog = json.loads(CATALOG.read_text(encoding="utf-8"))
    models = catalog if isinstance(catalog, list) else catalog.get("models", [])
    total = len(models)
    asr = sum(not str(m.get("id", "")).startswith("lang-id") for m in models)
    if asr <= 0:
        fail("catalog.json has no ASR models")
    for name, patterns in EXPECT.items():
        text = (ROOT / name).read_text(encoding="utf-8")
        for pattern in patterns:
            expected = pattern.format(asr=asr, total=total)
            if not re.search(expected, text):
                fail(f"{name}: expected '{expected}'")
        for found in BADGE.findall(text):
            if int(found) != asr:
                fail(f"{name}: stale badge count {found}, catalog has {asr} ASR models")
    print(f"readme-model-count: ok ({asr} ASR models, {total} catalog entries)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
