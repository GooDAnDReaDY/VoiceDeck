# Contributing

Thanks for taking a look at VoiceDeck. The project is early and the surface is
still moving, so please open an issue before starting a large change.

## Development setup

Prerequisites: Node.js 22+, Rust stable, and the Tauri 2 system dependencies
for your platform.

```bash
npm ci
npm run build
```

Linux (Debian/Ubuntu):

```bash
sudo apt install libwebkit2gtk-4.1-dev libgtk-3-dev \
  libayatana-appindicator3-dev librsvg2-dev libasound2-dev
npm run tauri dev
```

Windows: install the Rust MSVC toolchain and WebView2 (bundled with current
Windows 10/11), then run `npm run tauri dev`.

The first build compiles transcribe.cpp and can take several minutes. Release
builds must include the `custom-protocol` feature; the Tauri CLI adds it
automatically.

## Checks

```bash
npm run build
npm audit --audit-level=high
cargo test --locked --manifest-path src-tauri/Cargo.toml -p vd-core
cargo check --locked --manifest-path src-tauri/Cargo.toml
```

CI also runs `cargo audit` for both Rust lockfiles, a secret scan, and a
sanitized-public-export check. GPU builds (`vulkan`/`cuda` features) are
optional and must be tested on hardware that supports them. `clippy` and
`cargo fmt` run on Linux and Windows.

The unit tests run on the rule-based cleanup whatever model is installed on
the machine. A real cleanup model is an explicit opt-in through environment
variables:

```bash
# neural cleanup model for the pipeline tests
VOICEDECK_CLEANUP_MODEL_DIR=/path/to/ru-v38 \
  cargo test --locked --manifest-path src-tauri/Cargo.toml -p voicedeck --lib cleanup
# end-to-end cleanup evaluation: cases.jsonl holds {"id", "raw"} objects
VD_EVAL_MODEL_DIR=/path/to/ru-v38 VD_EVAL_CASES=cases.jsonl VD_EVAL_OUT=out.jsonl \
  cargo test --locked --manifest-path src-tauri/Cargo.toml -p voicedeck --lib pipeline_regression_run -- --ignored
```

## Pull requests

- Keep changes focused; one issue or concern per PR.
- Use Conventional Commits in English, for example
  `fix(paste): bound the clipboard text scan (#123)`.
- Add or update tests for parser, state-machine, resampling and VAD changes.
- Bug fixes come with a regression test: write a test that fails before the fix
  and passes after it, and name it in the commit or the issue. If a test is not
  practical (hardware, audio device, external service), say so in the issue and
  describe the manual check. Tests that need local fixtures are marked
  `#[ignore = "..."]` with the exact reason; Linux-only ones without fixtures
  (the MPRIS pause tests) run in CI under `dbus-run-session`.
- Do not commit API keys, signing keys, installers, recordings or model files.
- UI strings belong in `src/i18n/locales/*.json`; keep every locale catalog in
  sync with the English source (`scripts/check-locale-keys.py` enforces the
  same key set and placeholders across all locales).
- By contributing you agree that your contribution is licensed under the
  project's GPL-3.0-or-later license.

## Translations

The UI ships 10 locales: EN, RU, ZH, HI, ES, FR, AR, PT, DE and JA. Adding a
locale requires a full key set and a native-speaker review; partial locales
are not merged.

## Security

Please follow [SECURITY.md](SECURITY.md) instead of opening a public issue for
a vulnerability.
