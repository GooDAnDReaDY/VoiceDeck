#!/usr/bin/env python3
"""Fail when an enabled UI locale is missing keys or breaks placeholders."""
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
LOCALES = ROOT / "src" / "i18n" / "locales"
LANGUAGES = ["en", "ru", "zh", "hi", "es", "fr", "ar", "pt", "de", "ja"]
PLACEHOLDER_RE = re.compile(r"\{\{\s*([^{}]+?)\s*\}\}")


def flatten(value, prefix=""):
    if isinstance(value, dict):
        for key, item in value.items():
            path = f"{prefix}.{key}" if prefix else key
            yield from flatten(item, path)
    elif isinstance(value, list):
        for index, item in enumerate(value):
            yield from flatten(item, f"{prefix}[{index}]")
    else:
        yield prefix, value


def load(language):
    path = LOCALES / f"{language}.json"
    if not path.is_file():
        return None
    return dict(flatten(json.loads(path.read_text(encoding="utf-8"))))


def placeholders(value):
    if not isinstance(value, str):
        return set()
    return set(PLACEHOLDER_RE.findall(value))


def main():
    source = load("en")
    if source is None:
        print("locales: en.json is missing", file=sys.stderr)
        return 1
    errors = []
    source_keys = set(source)
    # A key stored as "onboarding.recommended" inside the "onboarding" object
    # resolves as "onboarding.onboarding.recommended" in i18next, so callers
    # asking for "onboarding.recommended" silently render the raw key (#579).
    for language in LANGUAGES:
        data = load(language)
        if data is None:
            continue
        for key in sorted(data):
            parts = key.split(".")
            if any(parts[i] == parts[i - 1] for i in range(1, len(parts))):
                errors.append(f"{language}:{key}: repeated namespace prefix")
    # Verify literal t("key") calls used by the UI exist in the English source.
    t_call = re.compile(r"\bt\(\s*[\"']([^\"']+)[\"']")
    for path in sorted((ROOT / "src").rglob("*")):
        if path.suffix not in {".ts", ".tsx"}:
            continue
        for match in t_call.finditer(path.read_text(encoding="utf-8")):
            key = match.group(1)
            if key in source_keys or any(
                candidate.startswith(key + ".") or candidate.startswith(key + "[")
                for candidate in source_keys
            ):
                continue
            errors.append(f"{path.relative_to(ROOT)}: unknown locale key {key!r}")
    for language in LANGUAGES[1:]:
        data = load(language)
        if data is None:
            errors.append(f"{language}: file missing")
            continue
        missing = sorted(set(source) - set(data))
        extra = sorted(set(data) - set(source))
        if missing:
            errors.append(f"{language}: missing {len(missing)} keys (e.g. {missing[0]})")
        if extra:
            errors.append(f"{language}: extra {len(extra)} keys (e.g. {extra[0]})")
        for key in sorted(set(source) & set(data)):
            expected = placeholders(source[key])
            actual = placeholders(data[key])
            if expected != actual:
                errors.append(
                    f"{language}:{key}: placeholders {sorted(actual)} != {sorted(expected)}"
                )
            if isinstance(source[key], str) and source[key].strip():
                if not isinstance(data[key], str) or not data[key].strip():
                    errors.append(f"{language}:{key}: empty translation")
            elif source[key] != data[key]:
                errors.append(f"{language}:{key}: value differs from English but English is empty")
    # Notice codes published from Rust (#738): each one is either translated
    # under notices.<code> or listed here because its backend message is
    # already localized or carries dynamic detail that is shown as sent.
    DYNAMIC_NOTICE_CODES = {
        "asr.decoder_loop",
        "asr.failed",
        "audio.quiet_mic",
        "capture.failed",
        "cleanup.sanity_rejected",
        "cleanup.timeout",
        "delivery.manual",
        "delivery.not_durable",
        "dictation.blocked",
        "dictation.cancel_armed",
        "dictation.cancelled",
        "dictation.discarded",
        "doctor.problems",
        "file.failed",
        "history.retranscribe_failed",
        "history.retranscribed",
        "history.variant_added",
        "hotkey.corrupt",
        "hotkey.portal_confirm",
        "insert.stopped",
        "live-captions.failed",
        "meeting.confirm",
        "meeting.confirm_cancelled",
        "meeting.decoder_loop",
        "meeting.recovered",
        "meeting.storage_failed",
        "meeting.truncated",
        "paste.clipboard-fallback",
        "paste.failed",
        "paste.window-changed",
        "transcribe.panic",
        "update.ready",
    }
    translated_codes = sorted(
        key[len("notices.") :] for key in source_keys if key.startswith("notices.")
    )
    rust_sources = "\n".join(
        path.read_text(encoding="utf-8")
        for path in sorted((ROOT / "src-tauri" / "src").glob("*.rs"))
    )
    rust_codes = set(
        re.findall(
            # Hyphenated codes are codes too: a hyphen must not hide a notice
            # from this check (#738).
            r'notices::publish\(\s*(?:&?[A-Za-z_][A-Za-z0-9_]*\s*,\s*)?"([a-z0-9_.-]+)"',
            rust_sources,
            re.S,
        )
    )
    for code in sorted(rust_codes):
        if "notices." + code not in source_keys and code not in DYNAMIC_NOTICE_CODES:
            errors.append(f"notice code {code} has no notices.{code} translation")
    if errors:
        print("locale key check failed:", file=sys.stderr)
        for error in errors:
            print(f" - {error}", file=sys.stderr)
        return 1
    print(f"locale keys ok ({len(LANGUAGES)} languages, {len(source)} keys)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
