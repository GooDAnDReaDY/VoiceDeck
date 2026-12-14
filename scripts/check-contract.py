#!/usr/bin/env python3
"""Core <-> UI contract gate (#312).

The Rust core owns the Tauri commands and events; the React UI listens to the
events. Renaming one side silently breaks the other, so both sides are checked
against contract/core-ui.json:

- every command in src-tauri/build.rs must be listed;
- every event emitted from Rust or listened to in TypeScript must be listed;
- the contract may not contain stale entries.

Run with --write after an intentional change to regenerate the file.
"""
import io
import json
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
CONTRACT = os.path.join(ROOT, "contract", "core-ui.json")

COMMAND_RE = re.compile(r'"([a-z0-9_]+)",')
EMIT_RE = re.compile(r'\.emit(?:_to)?\(\s*(?:"[^"]*"\s*,\s*)?"([a-z0-9_:-]+)"')
LISTEN_RE = re.compile(r'listen(?:<[^>]*>)?\(\s*"([a-z0-9_:-]+)"')
ONCE_RE = re.compile(r'once(?:<[^>]*>)?\(\s*"([a-z0-9_:-]+)"')


def read(path):
    with io.open(path, encoding="utf-8") as handle:
        return handle.read()


def commands():
    raw = read(os.path.join(ROOT, "src-tauri", "build.rs"))
    start = raw.index("const APP_COMMANDS")
    end = raw.index("];", start)
    return sorted(set(COMMAND_RE.findall(raw[start:end])))


def handlers():
    raw = read(os.path.join(ROOT, "src-tauri", "src", "lib.rs"))
    start = raw.index("generate_handler![") + len("generate_handler![")
    end = raw.index("])", start)
    return sorted(set(re.findall(r"([a-z0-9_]+)\s*,", raw[start:end])))


def rust_events():
    found = set()
    base = os.path.join(ROOT, "src-tauri", "src")
    for name in os.listdir(base):
        if not name.endswith(".rs"):
            continue
        found.update(EMIT_RE.findall(read(os.path.join(base, name))))
    return found


def ui_events():
    found = set()
    for folder, _dirs, files in os.walk(os.path.join(ROOT, "src")):
        for name in files:
            if not name.endswith((".ts", ".tsx")):
                continue
            raw = read(os.path.join(folder, name))
            found.update(LISTEN_RE.findall(raw))
            found.update(ONCE_RE.findall(raw))
    return found


def main():
    want_write = "--write" in sys.argv
    built = commands()
    registered = handlers()
    emitted = rust_events()
    listened = ui_events()
    events = sorted(emitted | listened)
    contract = {"version": 1, "commands": built, "events": events}
    if want_write:
        os.makedirs(os.path.dirname(CONTRACT), exist_ok=True)
        with io.open(CONTRACT, "w", encoding="utf-8", newline="") as handle:
            handle.write(json.dumps(contract, indent=2, ensure_ascii=False) + "\n")
        print("contract written: %d commands, %d events" % (len(built), len(events)))
        return 0
    with io.open(CONTRACT, encoding="utf-8") as handle:
        stored = json.load(handle)
    if stored.get("version") != 1:
        print("contract: unsupported version %r" % stored.get("version"))
        return 1
    errors = []
    stored_commands = set(stored.get("commands", []))
    stored_events = set(stored.get("events", []))
    for name in built:
        if name not in stored_commands:
            errors.append("command not in contract: %s" % name)
    for name in sorted(stored_commands - set(built)):
        errors.append("stale command in contract: %s" % name)
    for name in sorted(events):
        if name not in stored_events:
            errors.append("event not in contract: %s" % name)
    for name in sorted(stored_events - set(events)):
        errors.append("stale event in contract: %s" % name)
    for name in sorted(set(registered) - set(built)):
        errors.append("command registered but missing from APP_COMMANDS: %s" % name)
    for name in sorted(set(built) - set(registered)):
        errors.append("command in APP_COMMANDS but not registered: %s" % name)
    if errors:
        for error in errors:
            print(error)
        print("run `python3 scripts/check-contract.py --write` after an intentional change")
        return 1
    print("core/UI contract ok: %d commands, %d events" % (len(built), len(events)))
    return 0


if __name__ == "__main__":
    sys.exit(main())
