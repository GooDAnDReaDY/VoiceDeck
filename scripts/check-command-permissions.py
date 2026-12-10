#!/usr/bin/env python3
"""Fail when a command registered in lib.rs is missing from the app manifest
or the default capability. Prevents the 0.1.91 app_info regression."""
import json
import re
import sys
from pathlib import Path

root = Path(__file__).resolve().parents[1]
lib = (root / "src-tauri" / "src" / "lib.rs").read_text(encoding="utf-8")
build = (root / "src-tauri" / "build.rs").read_text(encoding="utf-8")
cap = json.loads(
    (root / "src-tauri" / "capabilities" / "default.json").read_text(encoding="utf-8")
)

start = lib.index("generate_handler![")
end = lib.index("])", start)
block = lib[start:end]
registered = set()
for line in block.splitlines():
    line = line.strip().rstrip(",")
    if not line:
        continue
    name = line.rsplit("::", 1)[-1]
    if re.fullmatch(r"[a-z_][a-z_0-9]*", name):
        registered.add(name)

manifest_block = build[build.index("const APP_COMMANDS") : build.index("];", build.index("const APP_COMMANDS"))]
manifest = set(re.findall(r'"([a-z_0-9]+)"', manifest_block))
allowed = {
    p[len("allow-") :].replace("-", "_")
    for p in cap["permissions"]
    if p.startswith("allow-")
}

errors = []
missing_manifest = registered - manifest
missing_capability = registered - allowed
extra_manifest = manifest - registered
if missing_manifest:
    errors.append(f"missing from APP_COMMANDS: {sorted(missing_manifest)}")
if missing_capability:
    errors.append(f"missing from default capability: {sorted(missing_capability)}")
if extra_manifest:
    errors.append(f"stale APP_COMMANDS entries: {sorted(extra_manifest)}")
if errors:
    print("command permission check failed")
    for err in errors:
        print(" -", err)
    sys.exit(1)
print(f"command permissions ok ({len(registered)} commands)")
