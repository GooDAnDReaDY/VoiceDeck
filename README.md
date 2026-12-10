# VoiceDeck

[![CI](https://github.com/goodandready/voicedeck/actions/workflows/ci.yml/badge.svg)](https://github.com/goodandready/voicedeck/actions/workflows/ci.yml)

Local-first voice-to-text for Windows and Linux. Press a hotkey, speak, and
VoiceDeck transcribes on your machine and inserts the text at the cursor in
whatever application has focus.

Speech recognition and optional local translation run offline. Text leaves the
machine only when you explicitly configure a remote LLM provider or a sync
relay. There are no accounts, telemetry or cloud dependencies.

> **Status:** early development (`0.1.x`). Windows is the primary platform;
> Linux X11 is a working preview and Wayland support depends on the compositor.
> macOS is planned but not released. Builds are currently unsigned, so
> SmartScreen may warn on Windows.

## Download

Grab the latest build from [Releases](https://github.com/goodandready/voicedeck/releases/latest).

- **Windows:** `VoiceDeck_<version>_x64-setup.exe` — per-user install, no
  administrator rights required.
- **Linux:** `.deb` for Debian/Ubuntu, or the portable `.AppImage`.

The first launch downloads the selected speech model. Models are large; the app
shows progress and verifies model files before use.

## What it does

- **Dictation at the cursor.** Push-to-talk, toggle and hold-or-toggle global
  hotkeys; reliable paste with clipboard restore/leave modes and a typing
  fallback for non-text clipboards.
- **Microphone and system audio.** Select input/output devices, prioritize
  fallback microphones with hot-plug recovery, pause playing media during
  dictation, capture loopback audio, mute the default output during dictation,
  and use optional start/stop cues.
- **Local models with guidance.** A catalog of 79 entries (78 ASR models plus a language detector) with size,
  language scores and capability badges. Models can be filtered by language and
  by live-streaming support; custom GGUF models can be added by URL.
- **Live streaming where supported.** Parakeet, Moonshine Streaming, Nemotron
  and Voxtral Realtime models stream committed and tentative text into the
  recording island. Batch-only models use fast phrase segmentation.
- **Long-form transcription.** VAD-aware chunking with configurable overlap,
  duplicate-word stitching and streaming file decode.
- **Translation.** Whisper-to-English, optional local OPUS-MT / M2M100 / NLLB
  components, or any target language through a local/remote LLM.
- **Post-processing and assistant.** Provider presets for OpenAI-compatible
  APIs and Anthropic Messages, per-provider keys and models, a prompt library,
  and a second hotkey to force cleanup. A managed local LLM runtime with five
  curated models is available in Components; an opt-in online fallback handles
  transient local failures.
- **External hook.** Pipe the final text through your own command as JSON on
  stdin and read replacement JSON on stdout.
- **History and privacy.** Searchable transcript history with recordings and
  retention controls; credentials live in the OS credential store.
- **Seven UI languages.** EN, RU, DE, ES, FR, ZH and JA, following the system
  locale by default.

## Privacy

- Audio and transcripts stay on the machine by default.
- Remote post-processing and remote translation are disabled until you
  configure a provider and opt in.
- API keys are stored in Windows Credential Manager or the Linux Secret Service,
  not in `settings.json`.
- LAN sync is opt-in and has no public relay configured by default. The relay
  receives an opaque lookup id and an AES-256-GCM container, not the pairing
  code or plaintext settings.
- No analytics, crash reporting or background telemetry.

## Install

### Windows

Run the per-user installer and launch VoiceDeck from the Start menu. The app
lives in `%LOCALAPPDATA%\VoiceDeck`; settings and history live in the Tauri
app-data directory. WebView2 is required and is present on current Windows
10/11 systems.

### Linux

Debian/Ubuntu:

```bash
sudo apt install ./VoiceDeck_<version>_amd64.deb
```

AppImage:

```bash
chmod +x VoiceDeck_<version>_amd64.AppImage
./VoiceDeck_<version>_amd64.AppImage
# Without FUSE:
./VoiceDeck_<version>_amd64.AppImage --appimage-extract-and-run
```

The `.deb` needs WebKitGTK 4.1 and GTK 3:

```bash
sudo apt install libwebkit2gtk-4.1-0 libgtk-3-0 \
  libayatana-appindicator3-1 libasound2
```

For X11 cursor paste install `xdotool` and `xclip` or `xsel`. For Wayland
install `wtype` and `wl-clipboard`; compositors usually reserve global
shortcuts, so bind `voicedeck --record-start` to the key press and
`voicedeck --record-stop` to the release (or use `voicedeck --toggle`). The
optional state file for Waybar/Polybar defaults to
`$XDG_RUNTIME_DIR/voicedeck/status.json`. System audio uses `parec` from
`pulseaudio-utils` (PipeWire/PulseAudio).

## Build from source

Prerequisites: Node.js 22+, Rust stable, and the Tauri 2 system dependencies.

```bash
npm ci
npm run build
npm run tauri dev      # development
npm run tauri build    # release bundle for the current platform
```

Linux additionally needs:

```bash
sudo apt install libwebkit2gtk-4.1-dev libgtk-3-dev \
  libayatana-appindicator3-dev librsvg2-dev libasound2-dev
```

GPU builds are optional and platform-specific: enable the `vulkan` or `cuda`
Cargo features and provide the corresponding SDK/toolkit. CPU builds remain the
default and work everywhere. Release packaging, updater signatures and the
sanitized public tree are described in
[`.github/workflows/release.yml`](.github/workflows/release.yml).

## Architecture

- `src-tauri/` — Rust core: audio capture, VAD, model manager, worker process,
  paste/clipboard, history, settings, translation and sync.
- `src/` — React 18 + TypeScript + Tailwind UI: tray flyout, Studio window,
  recording island and translation window.
- The ASR engine runs in a separate worker process (`voicedeck --worker`) over
  a local JSON/binary pipe; the UI never loads model code.
- Data lives in `history.jsonl` and `recordings/`; settings use atomic writes.

## Model licenses

VoiceDeck does not bundle speech-model weights. Models are downloaded from the
URLs in the catalog and may carry their own licenses — check the upstream
repository before use. See [THIRD_PARTY.md](THIRD_PARTY.md) for the inventory,
including GigaAM, NVIDIA Parakeet, OPUS-MT, M2M100 and NLLB terms.

## PowerToys Run

Windows users can control VoiceDeck from PowerToys Run with the `vd` plugin:
status, start/stop/cancel, history, models, language and custom words. See
[`integrations/powertoys`](integrations/powertoys/README.md).

## Contributing

Bug reports and focused pull requests are welcome. Read
[CONTRIBUTING.md](CONTRIBUTING.md) first. For security issues use the private
advisory flow in [SECURITY.md](SECURITY.md), not a public issue.

## License

MIT — see [LICENSE](LICENSE). Third-party components are listed in
[THIRD_PARTY.md](THIRD_PARTY.md).
