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
        r"Models-{n}%20ASR",
        r"Catalog of {n} ASR models",
        r"All {n} catalog entries",
    ],
    "README.ru.md": [
        r"Модели-{n}%20ASR",
        r"Каталог из {n} ASR-моделей",
        r"Все {n} записей каталога",
    ],
}
BADGE = re.compile(r"(?:Models|Модели)-(\d+)%20ASR")


def fail(message: str) -> None:
    print(f"readme-model-count: {message}", file=sys.stderr)
    raise SystemExit(1)


def main() -> int:
    catalog = json.loads(CATALOG.read_text(encoding="utf-8"))
    models = catalog if isinstance(catalog, list) else catalog.get("models", [])
    n = len(models)
    if n <= 0:
        fail("catalog.json has no models")
    for name, patterns in EXPECT.items():
        text = (ROOT / name).read_text(encoding="utf-8")
        for pattern in patterns:
            expected = pattern.format(n=n)
            if not re.search(expected, text):
                fail(f"{name}: expected '{expected}'")
        for found in BADGE.findall(text):
            if int(found) != n:
                fail(f"{name}: stale badge count {found}, catalog has {n}")
    print(f"readme-model-count: ok ({n} ASR models)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
