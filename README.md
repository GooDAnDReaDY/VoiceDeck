# VoiceDeck

[![CI](https://github.com/GooDAnDReaDY/VoiceDeck/actions/workflows/ci.yml/badge.svg)](https://github.com/GooDAnDReaDY/VoiceDeck/actions/workflows/ci.yml)

![VoiceDeck Studio — Command Deck (EN)](.github/assets/voicedeck-ui-showcase-en.png)

VoiceDeck is a local-first voice-to-text desktop application for Windows and Linux. Press or hold a global shortcut, dictate from your microphone or capture system audio, and VoiceDeck transcribes speech on your machine and inserts text at the cursor in the active application. By default, audio and transcripts stay local, with no user accounts and no telemetry.

Written in Rust, Tauri 2, React, and TypeScript (transcribe.cpp / ggml), release 0.2.0 ships after five security-hardening updates covering IPC permissions, runtime checksum verification, and signed update manifests. Windows is the primary platform, Linux X11 is a working preview, Wayland depends on compositor key bindings (`voicedeck --toggle`, `--record-start/--record-stop`), and macOS builds are not currently released. Windows installers are unsigned, so SmartScreen may display a warning.

- 79 catalog entries (78 ASR models plus VoxLingua107 language detection) with language quality ratings, Live / translate / language ID badges, and custom GGUF URL import with optional SHA-256 verification
- Native live streaming for supported models (Parakeet streaming variants, Moonshine Streaming, Nemotron, Voxtral Realtime) with phrase segmentation fallback for all other models
- Microphone and system audio capture (WASAPI loopback / PipeWire monitor) with auto-restored mute, automatic media pause during dictation, start/stop cues, and Silero VAD long-form chunking
- Built-in translation and assistant: local OPUS-MT, M2M100, and NLLB workers, five curated local llama.cpp models on a bearer-authenticated loopback server (`--no-webui`), plus opt-in Anthropic/OpenAI-compatible post-processing and a second cleanup shortcut
- Searchable history (2000 entries by default, configurable or unlimited, WAV audio, favorites, Markdown/JSON/TXT export), external JSON stdin/stdout hook, CLI control, and PowerToys Run (`vd`) plugin
- Opt-in AES-256-GCM LAN settings sync by pairing code, signed background auto-updates with downgrade protection, OS credential-store secrets, and seven UI languages (EN, RU, DE, ES, FR, ZH, JA)

## Install

### Windows

Run the per-user installer and launch VoiceDeck from the Start menu. The app lives in `%LOCALAPPDATA%\VoiceDeck`; settings and history live in the Tauri app-data directory. WebView2 is required and is present on current Windows 10/11 systems.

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

For X11 cursor paste install `xdotool` and `xclip` or `xsel`. For Wayland install `wtype` and `wl-clipboard`; compositors usually reserve global shortcuts, so bind `voicedeck --toggle` to the key press and `voicedeck --record-stop` to the release (or use `voicedeck --toggle`). System audio uses `parec` from `pulseaudio-utils` (PipeWire/PulseAudio).

## Privacy

- Audio and transcripts stay on the machine by default.
- Remote post-processing and remote translation are disabled until you configure a provider and opt in.
- API keys are stored in Windows Credential Manager or the Linux Secret Service, not in `settings.json`.
- LAN sync is opt-in and has no public relay configured by default. The relay receives an opaque lookup id and an AES-256-GCM container, not the pairing code or plaintext settings.
- No analytics, crash reporting or background telemetry.

## Function → benefit

| Function | What it gives you |
|---|---|
| Local recognition on transcribe.cpp (ggml) | Speech and text stay on your computer by default, no mandatory cloud accounts |
| Catalog of 79 entries + custom GGUF by URL (SHA-256) | Pick a model for your language and hardware, or plug in your own verified GGUF file |
| Native live streaming (7 models) + phrase segmentation | Tentative text appears during dictation where the model supports it, other models return finished phrases |
| Microphone and system audio capture + media pause and mute | Dictate notes or transcribe audio from a window without interrupting background music or video |
| Silero VAD and long-form chunking with overlap | Long recordings and audio files are split at pauses without losing words at fragment boundaries |
| History (2000 entries / unlimited) and MD/JSON/TXT export | Search past dictations, replay WAV audio, mark favourites, export your archive in the format you need |
| Local OPUS-MT / M2M100 / NLLB and llama.cpp assistant | Local translation and editing run on a loopback server with a bearer token and no web interface |
| LLM post-processing (opt-in) + second hotkey + JSON hook | Run text through an LLM preset with a second hotkey, or plug in your own post-processing script |
| PowerToys Run (`vd`), CLI commands, LAN sync (AES-256-GCM) | Fast keyboard control, plus encrypted settings transfer between your own machines by pairing code |

## Model licenses

VoiceDeck does not bundle speech-model weights. Models are downloaded from the URLs in the catalog and may carry their own licenses — check the upstream repository before use. See [THIRD_PARTY.md](THIRD_PARTY.md) for the full inventory.

## Contributing

⭐ If VoiceDeck saves you time, please star the repository — stars directly motivate the author to keep developing the project.

Found a bug or missing a feature? Open an issue. Pull requests with new features are very welcome — they make the project grow faster.

Contributions of any size are welcome: code, documentation, translations, testing, ideas. Feedback shapes the roadmap. Share VoiceDeck with someone who works by voice.

For security issues use the private advisory flow in [SECURITY.md](SECURITY.md), not a public issue.

## License

MIT — see [LICENSE](LICENSE). Third-party components are listed in [THIRD_PARTY.md](THIRD_PARTY.md).
