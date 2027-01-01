#!/usr/bin/env python3
"""Core <-> UI contract gate (#312).

The Rust core owns the Tauri commands and events; the React UI listens to the
events. Renaming one side silently breaks the other, so both sides are checked
against contract/core-ui.json:

- every command in src-tauri/build.rs must be listed;
- every event emitted from Rust or listened to in TypeScript must be listed;
- `window_gates` lists the commands whose Rust body calls
  `require_studio(&window)` or `require_desktop(&window)`, so the e2e mock
  rejects the same calls the application rejects. Commands that check
  `window.label()` by hand (the picker, preview, result and live-caption
  windows) are gated in Rust only: they are absent from the contract and
  this script does not verify them (#714);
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
INVOKE_RE = re.compile(r'invoke(?:<[^>\n]*>)?\(\s*["\']([a-z0-9_]+)["\']')
INVOKE_OBJECT_RE = re.compile(
    r'invoke(?:<[^>\n]*>)?\(\s*["\']([a-z0-9_]+)["\']\s*,\s*\{([^{}]*)\}', re.S
)
COMMAND_DEF_RE = re.compile(
    r'#\[tauri::command(?P<attrs>[^\]]*)\]\s*'
    r'(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+(?P<name>[a-z0-9_]+)\s*\((?P<params>[^)]*)\)',
    re.S,
)
# First-level end of a command body: a closing brace in column 0.
FN_END_RE = re.compile(r"\n}")
GATE_RE = re.compile(r"require_(studio|desktop)\(&window\)")
SKIP_PARAM_TYPES = (
    "tauri::Window",
    "tauri::AppHandle",
    "tauri::State",
    "tauri::WebviewWindow",
    "tauri::ipc::Channel",
)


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


def ui_files():
    for folder, _dirs, files in os.walk(os.path.join(ROOT, "src")):
        for name in files:
            if not name.endswith((".ts", ".tsx")):
                continue
            yield os.path.join(folder, name)


def ui_events():
    found = set()
    for path in ui_files():
        raw = read(path)
        found.update(LISTEN_RE.findall(raw))
        found.update(ONCE_RE.findall(raw))
    return found


def ui_invokes():
    found = set()
    for path in ui_files():
        found.update(INVOKE_RE.findall(read(path)))
    return found


def command_arguments():
    """Map command -> (argument case, Rust parameter names)."""
    # Keyed by the command name: the values start with the source file, and a
    # map keyed by files made the argument check below skip every command.
    return {
        name: (case, params)
        for name, (_file, _gate, case, params) in command_definitions().items()
    }


def command_definitions():
    """Map command -> (file, gate, argument case, Rust parameter names).

    `gate` is "studio" or "desktop" for a command whose own body calls the
    corresponding window check, otherwise None.
    """
    found = {}
    base = os.path.join(ROOT, "src-tauri", "src")
    for folder, _dirs, files in os.walk(base):
        for name in files:
            if not name.endswith(".rs"):
                continue
            raw = read(os.path.join(folder, name))
            for match in COMMAND_DEF_RE.finditer(raw):
                attrs = match.group("attrs")
                case = "snake" if 'rename_all = "snake_case"' in attrs else "camel"
                params = []
                for part in match.group("params").split(","):
                    if ":" not in part:
                        continue
                    param, typ = part.split(":", 1)
                    param = param.strip()
                    typ = typ.strip()
                    if not re.fullmatch(r"[a-z_][a-z0-9_]*", param):
                        continue
                    if any(skip in typ for skip in SKIP_PARAM_TYPES):
                        continue
                    params.append(param)
                body_end = FN_END_RE.search(raw, match.end())
                body = raw[match.end() : body_end.start()] if body_end else ""
                gate = GATE_RE.search(body)
                found[match.group("name")] = (
                    os.path.join(folder, name),
                    gate.group(1) if gate else None,
                    case,
                    params,
                )
    return found


def window_gates():
    """Map command -> window gate for the contract and the e2e mock."""
    return {
        name: gate
        for name, (_file, gate, _case, _params) in command_definitions().items()
        if gate
    }


def ui_invoke_object_keys():
    found = []
    for path in ui_files():
        raw = read(path)
        for match in INVOKE_OBJECT_RE.finditer(raw):
            cmd = match.group(1)
            body = match.group(2)
            keys = re.findall(r"([A-Za-z_][A-Za-z0-9_]*)\s*:", body)
            found.append((cmd, keys))
    return found


def main():
    want_write = "--write" in sys.argv
    built = commands()
    registered = handlers()
    emitted = rust_events()
    listened = ui_events()
    events = sorted(emitted | listened)
    gates = dict(sorted(window_gates().items()))
    contract = {"version": 1, "commands": built, "events": events, "window_gates": gates}
    if want_write:
        os.makedirs(os.path.dirname(CONTRACT), exist_ok=True)
        with io.open(CONTRACT, "w", encoding="utf-8", newline="") as handle:
            handle.write(json.dumps(contract, indent=2, ensure_ascii=False) + "\n")
        print(
            "contract written: %d commands, %d events, %d window gates"
            % (len(built), len(events), len(gates))
        )
        return 0
    with io.open(CONTRACT, encoding="utf-8") as handle:
        stored = json.load(handle)
    if stored.get("version") != 1:
        print("contract: unsupported version %r" % stored.get("version"))
        return 1
    errors = []
    stored_commands = set(stored.get("commands", []))
    stored_events = set(stored.get("events", []))
    stored_gates = stored.get("window_gates", {})
    for name in sorted(set(gates) ^ set(stored_gates)):
        errors.append(
            "window gate out of sync for %s: contract %r, code %r"
            % (name, stored_gates.get(name), gates.get(name))
        )
    for name in sorted(set(gates) & set(stored_gates)):
        if gates[name] != stored_gates[name]:
            errors.append(
                "window gate out of sync for %s: contract %r, code %r"
                % (name, stored_gates[name], gates[name])
            )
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
    for name in sorted(ui_invokes() - set(built)):
        errors.append("UI invokes a command missing from the Rust core: %s" % name)
    arg_specs = command_arguments()
    invoked = ui_invokes()
    if not set(arg_specs) & invoked:
        errors.append(
            "argument check covers no UI command: command_arguments() must be keyed by command name"
        )
    for name in sorted(invoked):
        if name not in arg_specs:
            continue
        case, params = arg_specs[name]
        if case != "camel":
            continue
        for cmd, keys in ui_invoke_object_keys():
            if cmd != name:
                continue
            for key in keys:
                if "_" in key and key in params:
                    errors.append(
                        "UI passes snake_case key %r to %s, but Tauri expects camelCase"
                        % (key, name)
                    )
    if errors:
        for error in errors:
            print(error)
        print("run `python3 scripts/check-contract.py --write` after an intentional change")
        return 1
    print(
        "core/UI contract ok: %d commands, %d events, %d window gates"
        % (len(built), len(events), len(gates))
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
