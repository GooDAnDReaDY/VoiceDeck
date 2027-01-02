<div align="center">
  <img src=".github/assets/banner.png" alt="VoiceDeck — offline voice typing for Windows, Linux, and macOS" width="100%" />
</div>

<div align="center">
  <p>
    <a href="https://github.com/GooDAnDReaDY/VoiceDeck/releases/latest"><img src="https://img.shields.io/github/v/release/GooDAnDReaDY/VoiceDeck?style=for-the-badge&labelColor=1e1b4b&color=6366f1" alt="Latest release" /></a>
    <a href="https://github.com/GooDAnDReaDY/VoiceDeck/releases"><img src="https://img.shields.io/github/downloads/GooDAnDReaDY/VoiceDeck/total?style=for-the-badge&labelColor=1e3a8a&color=3b82f6" alt="Downloads" /></a>
    <a href="https://github.com/GooDAnDReaDY/VoiceDeck/stargazers"><img src="https://img.shields.io/github/stars/GooDAnDReaDY/VoiceDeck?style=for-the-badge&labelColor=451a03&color=f59e0b" alt="Stars" /></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/License-GPL%20v3-blue?style=for-the-badge&labelColor=1e3a8a" alt="GPL-3.0-or-later license" /></a>
    <img src="https://img.shields.io/badge/Windows%20%7C%20Linux%20%7C%20macOS-x64%20%2F%20arm64-8b5cf6?style=for-the-badge&labelColor=2e1065" alt="Windows x64, Linux x64, macOS arm64" />
  </p>
  <p>
    <a href="https://github.com/GooDAnDReaDY/VoiceDeck/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/GooDAnDReaDY/VoiceDeck/ci.yml?branch=main&style=for-the-badge&label=build&labelColor=27272a&color=52525b" alt="Build status" /></a>
    <a href="src-tauri/src/catalog.json"><img src="https://img.shields.io/badge/Models-99%20ASR-0ea5e9?style=for-the-badge&labelColor=082f49" alt="99 ASR models" /></a>
    <a href="https://huggingface.co/goodandready"><img src="https://img.shields.io/badge/Hugging%20Face-Cleanup%20ONNX-ffcc00?style=for-the-badge&logo=huggingface&logoColor=black&labelColor=1c1917" alt="VoiceDeck Cleanup ONNX models on Hugging Face" /></a>
    <a href="https://goodandready.app/"><img src="https://img.shields.io/badge/GooDAnDReaDY-projects-ff4500?style=for-the-badge&logo=rocket&logoColor=white&labelColor=1a1a2e" alt="GooDAnDReaDY projects" /></a>
  </p>
  <a id="readme-languages"></a>
  <p><sub>
    <strong lang="en">🇬🇧 English</strong> · <a href="README.ru.md" lang="ru">🇷🇺 Русский</a>
  </sub></p>
  <p>
    <a href="https://voicedeck.dev/en/"><b>Website</b></a> ·
    <a href="https://voicedeck.dev/en/blog/"><b>Guides</b></a> ·
    <a href="https://voicedeck.dev/en/workflows/"><b>Workflows</b></a> ·
    <a href="https://voicedeck.dev/en/choose/"><b>Comparisons</b></a> ·
    <a href="https://voicedeck.dev/en/benchmarks/"><b>Benchmarks</b></a> ·
    <a href="https://voicedeck.dev/en/docs/"><b>Wiki / FAQ</b></a> ·
    <a href="https://goodandready.github.io/VoiceDeck/"><b>Live demo</b></a> ·
    <a href="https://github.com/GooDAnDReaDY/VoiceDeck/releases/latest"><b>Download</b></a> ·
    <a href="https://github.com/GooDAnDReaDY/VoiceDeck/discussions"><b>Discussions</b></a>
  </p>
  <br />
</div>

<p align="center">
  <img src=".github/assets/voicedeck-demo-en.gif" alt="VoiceDeck workflow: global shortcut, local speech recognition, local ONNX text polishing on CPU, pasted at cursor" width="92%" /><br />
  <sub>Global shortcut → local speech recognition → self-trained ONNX text polishing on CPU → clean text at cursor (0 bytes sent)</sub>
</p>

<p align="center">
  <img src=".github/assets/voicedeck-ui-showcase-en.png" alt="VoiceDeck Studio — Command Deck theme" width="92%" /><br />
  <sub>VoiceDeck Studio · tray flyout · dark Command Deck theme · SLM models section</sub>
</p>

<table align="center">
  <tr><td align="center">
    ⭐ <strong>If VoiceDeck saves you time, star the repository</strong> — stars directly motivate the author to keep developing the project.<br /><br />
    🐛 <strong>Found a bug or missing a feature?</strong> Open an <a href="https://github.com/GooDAnDReaDY/VoiceDeck/issues">issue</a> or join <a href="https://github.com/GooDAnDReaDY/VoiceDeck/discussions">Discussions</a> — pull requests with new functionality are very welcome.
  </td></tr>
</table>

**VoiceDeck — open-source offline voice typing for Windows, Linux, and macOS.** Dictate into any app, clean up raw transcripts with compact self-trained local ONNX polishing models, record meetings with on-device speaker diarization, and translate or refine text locally. No subscription. No mandatory account. Your hardware, your data.

Press or hold a global shortcut and speak — finished, punctuated text lands at the cursor in Codex, Claude Code, Cursor, Telegram, or any editor. Recognition, text polishing, translation, and optional local LLM editing run on your machine: audio and transcripts stay local, with no accounts and no telemetry.

<p align="center">
  <img src=".github/assets/demo-en.gif" alt="Hold Ctrl+Space and speak — VoiceDeck types at the cursor" width="80%" />
</p>

Written in Rust, Tauri 2, React, and TypeScript (`transcribe.cpp` / `ggml` + ONNX Runtime). Releases ship after repeated security audits covering IPC permissions, runtime checksum verification, and signed update artifacts with version-bound, downgrade-protected minisign signatures. Windows is the primary platform; Linux X11 and Wayland are supported (Wayland binds shortcuts through the desktop portal, with compositor key bindings as a fallback). macOS is available as an experimental Apple Silicon (`arm64`) DMG: it is ad-hoc signed and not notarized (no Apple Developer ID), so Gatekeeper will warn on first launch, and it is enabled per release by the maintainers. Windows installers are unsigned, so SmartScreen may display a warning — see the [code signing policy](#code-signing-policy).

## What you can do

| Feature | What it gives you |
|---|---|
| Local recognition on transcribe.cpp (ggml) and TinyASR (CPU SIMD) | Speech and text stay on your computer by default, with no mandatory cloud accounts |
| Self-trained local text-polishing models (RU & EN, ONNX) | Removes filler words, restores punctuation and casing on CPU in milliseconds without needing a heavy LLM, with optional preview before pasting (`corrected` vs `original`) |
| Catalog of 99 ASR models + a language-ID detector + custom GGUF by URL (SHA-256) | Pick a model for your language and hardware, or plug in your own verified GGUF file |
| Native live streaming (8 models) + phrase segmentation | Tentative text appears during dictation where the model supports it; other models return finished phrases. Only stable words are typed, and a `WordStream` reconciles revised hypotheses word by word, stopping on an ambiguous revision instead of rewriting the field |
| Meetings mode & on-device speaker diarization | Two-channel microphone + system-audio recording with local speaker diarization (Nemotron-3 up to 8 voices, Sortformer fallback) and MD / SRT / VTT / TXT export |
| Voice editing (`Ctrl+Alt+E`) & local project context | Edit selected text by voice and extract domain terms from your working folder so technical vocabulary transcribes cleanly |
| Microphone and system audio capture + media pause and mute | Dictate notes or transcribe audio from a window without clashing with background music or video |
| Silero VAD and long-form chunking with overlap | Long recordings and audio files split cleanly at pauses without dropping words at boundaries |
| History (2000 entries / unlimited), ranked search & local chat | Search past dictations, replay WAV audio, re-transcribe variants, chat over your history, and export to MD / JSON / TXT |
| Local OPUS-MT / M2M100 / NLLB, translation LLMs and llama.cpp assistant | Local translation runs in an optional CTranslate2 worker process installed from Components; translation-only local models (Hy-MT3, Index-Translate, MiniTranslator) and the built-in assistant and rewriting run on a loopback llama.cpp server with a bearer token and no web interface |
| Local OpenAI-compatible API (`/v1/audio/transcriptions`) & MCP | Connect VoiceDeck's local speech-to-text directly to scripts, editors, and AI coding agents |
| LLM post-processing (opt-in) + second hotkey + JSON hook | Run text through an LLM preset on a second hotkey, or wire your own post-processing script |
| PowerToys Run (`vd`), CLI commands, LAN sync (AES-256-GCM) | Fast keyboard control plus encrypted settings transfer between your own machines by pairing code |

## Install

### One command

Windows (PowerShell) — downloads the latest installer, verifies its pinned updater signature and SHA-256, and runs the per-user setup silently:

```powershell
irm https://raw.githubusercontent.com/GooDAnDReaDY/VoiceDeck/main/scripts/install.ps1 | iex
```

Linux (Debian/Ubuntu x86_64) — adds the signed APT repository and installs `voice-deck`; other x86_64 distributions receive the latest AppImage with pinned updater signature and SHA-256 verification in `~/.local/bin/voicedeck`:

```bash
curl -fsSL https://goodandready.github.io/VoiceDeck/install.sh | sh
```

The [interactive demo](https://goodandready.github.io/VoiceDeck/) and signed APT repository are hosted on GitHub Pages; the installer scripts live in [`scripts/`](scripts/).

### Windows

Download `VoiceDeck_<version>_x64-setup.exe` from the [latest release](https://github.com/GooDAnDReaDY/VoiceDeck/releases/latest), run the per-user installer and launch VoiceDeck from the Start menu. The app lives in `%LOCALAPPDATA%\VoiceDeck`; settings and history live in the Tauri app-data directory. WebView2 is required and is present on current Windows 10/11 systems.

To verify the installer against the release checksums before running it (stop if either check fails):

```powershell
Invoke-WebRequest -UseBasicParsing https://github.com/GooDAnDReaDY/VoiceDeck/releases/download/v<version>/SHA256SUMS -OutFile SHA256SUMS
$entry = Select-String -Path SHA256SUMS -Pattern '  VoiceDeck_<version>_x64-setup\.exe$' | Select-Object -First 1
if (-not $entry) { throw "Installer is not listed in SHA256SUMS" }
$expected = ($entry.Line -split '\s+')[0]
$actual = (Get-FileHash .\VoiceDeck_<version>_x64-setup.exe -Algorithm SHA256).Hash
if ($actual.ToLowerInvariant() -ne $expected.ToLowerInvariant()) { throw "SHA-256 mismatch — do not run the installer" }
```

### Linux

Debian/Ubuntu — either use the one-command installer above or add the APT repository manually:

If the key checksum check fails, stop — do not install the key.

```bash
sudo install -d /usr/share/keyrings
tmp_key="$(mktemp)"
curl -fsSL https://goodandready.github.io/VoiceDeck/apt/voicedeck.gpg -o "$tmp_key"
echo "8c0023ccdc04b4f3ad802f9f503413ac41ff770a92400718aaeb1b67d283d3b7  $tmp_key" | sha256sum -c - &&
sudo install -m 0644 "$tmp_key" /usr/share/keyrings/voicedeck-archive-keyring.gpg &&
rm -f "$tmp_key"
echo "deb [signed-by=/usr/share/keyrings/voicedeck-archive-keyring.gpg] https://goodandready.github.io/VoiceDeck/apt stable main" | sudo tee /etc/apt/sources.list.d/voicedeck.list
sudo apt update && sudo apt install voice-deck
```

Homebrew on Linux x86_64:

```bash
brew tap GooDAnDReaDY/voicedeck
brew install voicedeck
```

Or install a downloaded package — verify it against the release `SHA256SUMS` first; both checks are chained to the install and stop if either fails:

```bash
curl -fsSLO https://github.com/GooDAnDReaDY/VoiceDeck/releases/download/v<version>/SHA256SUMS
grep -Eq "^[0-9a-f]{64}  VoiceDeck_<version>_amd64\.deb$" SHA256SUMS &&
sha256sum -c --strict --ignore-missing SHA256SUMS &&
sudo apt install ./VoiceDeck_<version>_amd64.deb
```

AppImage:

```bash
chmod +x VoiceDeck_<version>_amd64.AppImage
./VoiceDeck_<version>_amd64.AppImage
# Without FUSE:
./VoiceDeck_<version>_amd64.AppImage --appimage-extract-and-run
```

<details>
<summary><strong>Dependencies and Wayland notes</strong></summary>

The `.deb` needs WebKitGTK 4.1 and GTK 3; the AppImage additionally
needs the ALSA library, whose package name differs between Ubuntu
releases (`libasound2t64` on 24.04 and newer, `libasound2` on 22.04):

```bash
sudo apt update
sudo apt install libwebkit2gtk-4.1-0 libgtk-3-0   libayatana-appindicator3-1 libasound2t64
```

For X11 cursor paste install `xdotool` and `xclip` or `xsel`. For Wayland install `wtype` and `wl-clipboard`; VoiceDeck asks the desktop portal to bind shortcuts in a system dialog. KDE Plasma 6 binds the shortcuts; KDE Plasma 5.27 (Ubuntu 24.04) has an incomplete GlobalShortcuts portal, so VoiceDeck reports that binding is unavailable. If your compositor has no working GlobalShortcuts portal, bind `voicedeck --toggle` to the key press and `voicedeck --record-stop` to the release (or use `voicedeck --toggle`). System audio uses `parec` from `pulseaudio-utils` (PipeWire/PulseAudio).

</details>

### macOS (Apple Silicon)

Install via Homebrew Cask:

```bash
brew tap GooDAnDReaDY/voicedeck
brew install --cask voicedeck
```

Or download `VoiceDeck_<version>_aarch64.dmg` from [Releases](https://github.com/GooDAnDReaDY/VoiceDeck/releases) and drag `VoiceDeck.app` to `/Applications`. Because the build is ad-hoc signed and not notarized, macOS Gatekeeper warns on first launch — allow it via **System Settings → Privacy & Security → Open Anyway**, or clear quarantine after inspecting the checksum:

```bash
xattr -dr com.apple.quarantine /Applications/VoiceDeck.app
```

VoiceDeck needs Microphone and Accessibility permissions to capture audio and paste at the cursor. The setup card requests them and opens the matching **System Settings → Privacy & Security** pane when a permission is missing. Screen Recording is requested on the first system-audio capture. Basic dictation works on macOS 11+; system-audio capture and Meetings need macOS 13+ (Apple Silicon).

## Privacy

- Audio and transcripts stay on the machine by default.
- Built-in text polishing is on by default, so the first dictation downloads the local polish model from `files.voicedeck.dev` (open GPL-3.0 ONNX weights also mirrored on Hugging Face: [`voicedeck-cleanup-ru-v38`](https://huggingface.co/goodandready/voicedeck-cleanup-ru-v38) and [`voicedeck-cleanup-en-v3`](https://huggingface.co/goodandready/voicedeck-cleanup-en-v3)) (about 105 MB for Russian or 41 MB for English on Windows, including tokenizer and ONNX Runtime; other platforms differ). No transcript leaves the machine. To skip the download, switch Studio to **Expert**, open **Dictionary & Rules → Output pipeline** and turn off **Cleanup & fillers** before dictating. After the Russian polish model is installed, a background check looks for a newer signed polish model at most once a day.
- Update checks are on by default: about 10 s after launch and every 3 hours VoiceDeck fetches the signed update manifest from GitHub Releases, falling back to `voicedeck.dev`. Turn them off in **Studio → System & Logs → Application → Check for updates automatically**.
- Other downloads (speech models, components, local LLM runtime and models) happen only when you click download and come from Hugging Face, GitHub, or `files.voicedeck.dev` (or your mirror/custom URL).
- Remote post-processing and remote translation are disabled until you configure a provider and opt in.
- API keys are stored in Windows Credential Manager, Linux Secret Service, or macOS Keychain — not in `settings.json`.
- LAN sync is opt-in and has no public relay configured by default. The relay receives an opaque lookup id and an AES-256-GCM container, not the pairing code or plaintext settings.
- No analytics, automatic crash reporting or background telemetry. Crash reports stay on disk locally; nothing is sent unless you copy one or open a prefilled GitHub issue, and the optional log tail is off by default.

See [PRIVACY.md](PRIVACY.md) for the full privacy policy.

## Platform support

| | Windows 10/11 (x64) | Linux (x64) | macOS (Apple Silicon, arm64) |
|---|---|---|---|
| Dictation → paste at the cursor | ✓ | ✓ (X11; Wayland via portal/CLI) | ✓ (Accessibility permission) |
| Local text polishing (RU & EN ONNX) | ✓ | ✓ | ✓ (ONNX, arm64) |
| System-audio capture & Meetings | ✓ WASAPI loopback | ✓ PipeWire monitor | ✓ ScreenCaptureKit (macOS 13+) |
| Native live-streaming models | ✓ | ✓ | ✓ (microphone) |
| Local translation (OPUS-MT / M2M100 / NLLB, Hy-MT3 / Index-Translate / MiniTranslator) | ✓ | ✓ | ✓ (arm64) |
| Local llama.cpp assistant | ✓ | ✓ | ✓ Metal (arm64) |
| GPU backends | ✓ Vulkan / CUDA | ✓ Vulkan (CUDA optional) | Metal / CPU |
| Media pause during dictation | ✓ GSMTC | ✓ MPRIS | ✓ MediaRemote (when available) |
| Signed background auto-updates | ✓ | ✓ | Manual DMG with SHA-256 check (ad-hoc signed) |
| Global hotkey | ✓ | X11 ✓ · Wayland: portal dialog + `voicedeck --toggle` fallback | ✓ (Accessibility permission) |

The macOS arm64 DMG is experimental: it is ad-hoc signed and not notarized,
and TCC permissions can reset after replacing the app. macOS 11–12 support
basic dictation; system audio, Meetings and the cleanup/translation runtime
need macOS 13+ (arm64).

CUDA packages have hardware requirements and are checked before download:
the CUDA 13 runtime needs compute capability 7.5 or newer (Turing+) and
NVIDIA driver R580 or newer; the Windows CUDA backend package (`ggml-cuda.dll`)
is built for Ada Lovelace (sm_89, e.g. RTX 40 series). VoiceDeck shows the
reason and refuses to download an incompatible package.

### Punto Switcher on Windows

Punto Switcher and similar keyboard-layout switchers watch every keystroke and
may rewrite the words VoiceDeck types with the "Direct" method. While a Punto
Switcher process (`Punto.exe`, `PuntoSwitcher.exe`) is running, VoiceDeck types
through the clipboard instead, and the insertion settings show a hint to add
VoiceDeck to Punto's exceptions.

## Benchmarks

Quality and speed are measured with the harness in
[`benchmarks/`](benchmarks/README.md): corpus-level WER/CER and RTF on a fixed
manifest, scored from JSONL results.

| Benchmark | Entries | WER | CER | RTF |
| --- | ---: | ---: | ---: | ---: |
| GigaAM v4 Q5_K_M · CPU Linux · FLEURS-ru | 100 | 3.94% | 1.09% | 0.020 |
| GigaAM v4 Q5_K_M · CPU Windows · FLEURS-ru | 100 | 3.99% | 1.06% | 0.020 |
| GigaAM v4 Q5_K_M · CUDA Windows · FLEURS-ru | 100 | 4.04% | 1.05% | 0.012 |
| GigaAM v4 Q5_K_M · CPU Linux · FLEURS-en | 100 | 5.59% | 2.59% | 0.019 |
| GigaAM v4 Q5_K_M · CPU Windows · FLEURS-en | 100 | 5.41% | 2.49% | 0.020 |
| GigaAM v4 Q5_K_M · CUDA Windows · FLEURS-en | 100 | 5.55% | 2.60% | 0.014 |
| GigaAM Multilingual v2 Q5_K_M · CPU Windows · FLEURS-ru | 100 | 3.73% | 1.16% | 0.061 |
| GigaAM Multilingual v2 Q5_K_M · CPU Windows · FLEURS-en | 100 | 4.85% | 2.13% | 0.061 |
| TinyASR EN/RU/UK INT4 · CPU Windows · FLEURS-ru | 100 | 6.78% | 1.95% | 0.007 |
| TinyASR EN/RU/UK INT4 · CPU Windows · FLEURS-en | 100 | 7.46% | 3.69% | 0.007 |
| TinyASR EN/RU/UK INT4 · CPU Windows · FLEURS-uk | 100 | 7.24% | 2.13% | 0.006 |
| Whisper Base Q5_K_M · CPU Linux · FLEURS-ru | 100 | 23.10% | 6.08% | 0.028 |
| Whisper Base Q5_K_M · CPU Linux · FLEURS-en | 100 | 10.58% | 5.22% | 0.029 |
| Whisper Tiny Q5_K_M · CPU Linux · FLEURS-ru | 100 | 34.65% | 8.95% | 0.018 |
| Whisper Tiny Q5_K_M · CPU Windows · FLEURS-ru | 100 | 34.49% | 8.77% | 0.014 |
| Whisper Tiny Q5_K_M · CUDA Windows · FLEURS-ru | 100 | 34.23% | 8.70% | 0.007 |
| Whisper Tiny Q5_K_M · CPU Linux · FLEURS-en | 100 | 14.63% | 6.69% | 0.017 |
| Whisper Tiny Q5_K_M · CPU Windows · FLEURS-en | 100 | 15.10% | 6.80% | 0.013 |
| Whisper Tiny Q5_K_M · CUDA Windows · FLEURS-en | 100 | 15.42% | 7.05% | 0.006 |
| GigaAM v4 Legal Q8_0 · CPU Windows · FLEURS-ru | 100 | 5.13% | 1.44% | 0.025 |
| Ribbon-1 Clean Q5_K_M · CPU Windows · FLEURS-en | 100 | 4.94% | 2.54% | 0.025 |
| Ribbon-1 Clean Q5_K_M · CPU Windows · FLEURS-ru | 100 | 5.23% | 1.36% | 0.025 |
| Fluid Speech Pro Q8_0 · CPU Windows · FLEURS-en | 100 | 4.24% | 2.13% | 0.057 |
| Fluid Speech Pro Q8_0 · CPU Windows · FLEURS-ru | 100 | 4.71% | 1.18% | 0.036 |
| Qwen3-ASR-Enhanced 0.6B Q8_0 · CPU Windows · FLEURS-en | 100 | 3.91% | 2.28% | 0.078 |
| Qwen3-ASR-Enhanced 0.6B Q8_0 · CPU Windows · FLEURS-ru | 100 | 9.01% | 3.06% | 0.096 |
| Fluid Speech Pro Q8_0 · CPU Windows · FLEURS-en | 100 | 4.24% | 2.13% | 0.057 |
| Fluid Speech Pro Q8_0 · CPU Windows · FLEURS-ru | 100 | 4.71% | 1.18% | 0.036 |

Linux rows: Ubuntu 26.04 VM, 4 vCPU, CPU backend. Windows rows: Windows PC,
CPU backend and NVIDIA CUDA backend on RTX 4070 Ti SUPER 16 GB. Each row uses 100
FLEURS test utterances per language (pinned corpus and runner in
[`benchmarks/README.md`](benchmarks/README.md)).

## Model licenses

VoiceDeck does not bundle speech-model weights. Models are downloaded from the URLs in the catalog and may carry their own licenses — check the upstream repository before use. See [THIRD_PARTY.md](THIRD_PARTY.md) for the full inventory.

## Documentation

| Document | Contents |
|---|---|
| [Guides on voicedeck.dev](https://voicedeck.dev/en/blog/) | Offline dictation on Windows & Linux, local text polishing, model selection, local translation, privacy & network check |
| [Workflows on voicedeck.dev](https://voicedeck.dev/en/workflows/) | Coding agents (Claude Code, Codex, Cursor), offline meetings, voice-to-text for writers, local voice assistant |
| [Comparisons on voicedeck.dev](https://voicedeck.dev/en/choose/) | VoiceDeck vs Wispr Flow, Superwhisper, MacWhisper, Handy, Vibe, Speech Note, and Windows Voice Access |
| [Model catalog](src-tauri/src/catalog.json) | All 100 catalog entries (99 ASR + 1 language-ID) with language ratings and Live / translate / language-ID badges |
| [CHANGELOG](CHANGELOG.md) | Release history in English and Russian |
| [THIRD_PARTY](THIRD_PARTY.md) | Third-party components and licenses |
| [CONTRIBUTING](CONTRIBUTING.md) | How to build, test and contribute |
| [SECURITY](SECURITY.md) | Private vulnerability reporting |

## Contributing

Contributions of any size are welcome: code, documentation, translations, testing, ideas. Feedback shapes the roadmap. Share VoiceDeck with someone who works by voice.

For security issues use the private advisory flow in [SECURITY.md](SECURITY.md), not a public issue.

## Code signing policy

VoiceDeck intends to use free code signing provided by [SignPath.io](https://about.signpath.io/), certificate by [SignPath Foundation](https://signpath.org/), once the project meets the Foundation's public-visibility criteria.

The project is not code-signed yet. An application to the SignPath Foundation's open-source program was reviewed and declined at the project's current stage of public visibility: the Foundation issues certificates to projects with broader community adoption and external references. Windows installers and Linux packages remain unsigned, so SmartScreen or antivirus software may show a warning; the project may reapply as adoption grows and keeps this policy and the signing configuration ready for that point.

Only files built from this repository by its GitHub Actions [release workflow](.github/workflows/release.yml) are signed, and every release is approved by hand before it is signed. Programs from other projects that ship alongside VoiceDeck are not signed by us.

- **Artifacts:** `voicedeck.exe` and the Windows NSIS installer `VoiceDeck_<version>_x64-setup.exe` built by the release workflow (artifact configurations in [.signpath/](.signpath/)). Signing runs only when the SignPath project credentials are configured; releases remain unsigned otherwise.
- **Committers, reviewers and signing approvers:** [GooDAnDReaDY](https://github.com/GooDAnDReaDY) (Vadim). Pull requests from other contributors are reviewed before merging.
- **Privacy:** VoiceDeck has no telemetry. Outgoing requests are limited to the downloads, update checks and optional providers listed in the [privacy policy](PRIVACY.md).

Linux packages and release artifacts continue to use the existing minisign signatures; update manifests reference those signed artifacts and bind the signed version, which enforces the downgrade check. Post-quantum ML-DSA-65 signatures for installers are planned next to them.

## License

GPL-3.0-or-later — see [LICENSE](LICENSE). Third-party components are listed in [THIRD_PARTY.md](THIRD_PARTY.md).
