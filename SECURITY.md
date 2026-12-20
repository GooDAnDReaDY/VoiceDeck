# Security policy

## Supported versions

VoiceDeck is early software. Security fixes are applied to the latest `0.2.x`
release; older builds are not maintained. The project is pre-1.0 and does not
yet have a formal LTS policy.

## Reporting a vulnerability

Please do **not** open a public issue for a suspected vulnerability.

Use GitHub's private vulnerability reporting on this repository
(**Security → Report a vulnerability**). If that is unavailable, contact the
maintainer through the address listed on the GitHub profile and include:

- affected version and platform;
- a short description of the impact;
- reproduction steps or a proof of concept;
- any suggested mitigation.

You will receive an acknowledgement, and coordinated disclosure will be
arranged after a fix is available. Please give the maintainer reasonable time
to investigate before publishing details.

## Scope

In scope:

- the desktop application and its local worker process;
- clipboard handling, paste and global-hotkey code;
- model/runtime download and signature verification;
- credential storage and sync encryption;
- the external-hook runner;
- the Tauri configuration, CSP and capabilities.

Out of scope for this policy:

- vulnerabilities in third-party speech models or GPU drivers;
- issues that require an already-compromised local account or administrator
  access;
- the unsigned status of development builds (code signing is a separate
  release-engineering task);
- denial of service caused by deliberately malformed local model files, unless
  it crosses a trust boundary.

## Security model (short)

VoiceDeck is a local-first desktop app. Audio, transcripts and settings stay on
the machine by default. Remote LLM calls are opt-in and API keys are stored in
the OS credential store. The updater verifies a minisign signature; optional
runtime packages are pinned by size and SHA-256. When the optional local LLM
runtime runs, it listens only on `127.0.0.1` with a random bearer token and its
web UI disabled. The optional loopback API and OpenAI-compatible transcription
endpoint also listen only on `127.0.0.1`, require the bearer token on every
request, and can be disabled in settings. While enabled, the owner-only
discovery file `local-api.json` in the application data directory contains
the port and token (0600 file / 0700 directory on Unix); it is removed when
the API is disabled or the app exits.
