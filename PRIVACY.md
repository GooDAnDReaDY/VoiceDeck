# Privacy Policy

VoiceDeck is a local-first desktop application. This policy describes what
the application stores on your computer and when it can connect to the
network. It applies to VoiceDeck releases distributed through this
repository, [voicedeck.dev](https://voicedeck.dev/), and our package
repositories.

## No accounts and no telemetry

VoiceDeck does not require an account and has no analytics, remote crash
reporting, advertising, or background telemetry. Crash reports are written
locally and are never uploaded automatically; only you can copy one or open a
prefilled GitHub issue, and the optional log tail is off by default. We do
not collect, sell, rent, or share personal data.

## Data kept on your computer

VoiceDeck stores the following locally in the Tauri application data
directory unless you change the settings:

- settings, including hotkeys, model selection, and appearance preferences;
- dictation history (`history.jsonl`) and optional WAV recordings;
- downloaded speech models, local text-polishing models, local translation models, and local LLM files;
- local logs, and optional recovery-buffer entries while a dictation is in
  progress;
- `delivery-queue.json`: pending transcript delivery items for crash recovery;
  transcript text is never written there for private apps or when history saving
  is disabled;
- audio of meeting recordings that could not be processed, kept in a
  `meeting-recovery` subfolder of the application data directory until you
  delete it;
- when the optional loopback API is enabled, an owner-only `local-api.json`
  discovery file with its local port and bearer token (removed when the API
  is disabled or the app exits).

Recording history, audio-retention limits, and favorites are user-configurable.
New dictation audio can be disabled in History settings; when a storage limit
is set, the oldest non-favorite recordings lose their audio while transcript
text stays.

### What uninstalling removes

Uninstalling VoiceDeck removes the program files, its shortcuts, its startup
entry and the file associations it registered. It does not delete your data:
settings, history, recordings, downloaded models, runtime components, logs
and crash reports stay where they are, so installing VoiceDeck again brings
them back. To delete them too, remove these folders after uninstalling:

- Windows: `%APPDATA%\com.goodandready.voicedeck` (settings, history,
  recordings, downloaded speech models, crash reports, meeting recovery) and
  `%LOCALAPPDATA%\VoiceDeck` (runtime components, polish, AI and translation
  models, logs);
- Linux: `~/.local/share/com.goodandready.voicedeck` and
  `~/.local/share/VoiceDeck`;
- macOS: `~/Library/Application Support/com.goodandready.voicedeck` and
  `~/Library/Application Support/VoiceDeck`.

OS-level credential storage (Windows Credential Manager or Linux Secret
Service) holds API keys you explicitly enter; keys are not written to
`settings.json`. Uninstalling does not touch them either: remove the keys in
Studio before uninstalling, or with your operating system's credential
manager.

## Network connections

VoiceDeck works offline for local dictation. It makes network requests only
in the situations listed below. Unless a row says otherwise, each request is
an HTTPS GET for a fixed file or manifest: it carries your IP address and
ordinary HTTP request metadata (destination host, URL path, User-Agent, time)
but no audio, transcripts, settings, or identifiers from your computer. The
destination's own privacy policy applies to what it logs.

| Module | Destination | When it runs | What leaves your device |
|---|---|---|---|
| Built-in text-polishing model (`cleanup_engine`) | `files.voicedeck.dev` (`/cleanup/ru-v38/...`, `/cleanup/en-v3/...`) | **Automatic on the first dictation** that runs the cleanup step (enabled by default). Downloads the RU model (~105 MB on Windows, ~117 MB Linux, ~133 MB macOS) or EN model (~41 MB Windows, ~53 MB Linux, ~68 MB macOS), including tokenizer and ONNX Runtime; an already installed ONNX Runtime is reused. To prevent it, switch Studio to **Expert**, open **Dictionary & Rules → Output pipeline**, turn off **Cleanup & fillers** before the cleanup step ever runs (for example, before your first dictation), and delete the `cleanup` folder under the VoiceDeck runtime directory. | Plain HTTPS GET of the model, tokenizer and one ONNX Runtime library; files are SHA-256 verified. No transcript or audio. |
| Cleanup model update check (`cleanup_engine`) | `files.voicedeck.dev` (`/cleanup/cleanup-latest.json.sig`, `/cleanup/cleanup-latest.json`) | **Automatic, no separate setting**: once per session ~25 s after start, only when a Russian cleanup model (`ru-v*`) is already installed and **Check for updates automatically** (next row) is on, and at most once per 24 h after a successful check. Installs a newer model if the signed index offers one. The **Check for update** button in **Dictionary & Rules** checks on demand, regardless of that switch. | Plain HTTPS GET of the detached minisign signature and signed index; the embedded minisign key is verified before installing anything. No transcript or audio. |
| App update check (`update_worker`) | GitHub Releases `github.com/GooDAnDReaDY/VoiceDeck/releases/latest/download/latest.json` (or `.../beta/beta.json` on beta), falling back to `voicedeck.dev/updates/latest.json` (or `beta.json`). On macOS: `api.github.com/repos/GooDAnDReaDY/VoiceDeck/releases?per_page=30`. | **On by default**: ~10 s after launch and every 3 hours while running, and throttled to once a minute when Studio or the flyout opens. Disable in **Studio → System & Logs → Application → Check for updates automatically** (`update_checks_enabled`). Beta may also check the stable manifest. Manual **Check for updates** always checks. | HTTPS GET of the manifest or release list (User-Agent `tauri-plugin-updater/<version>` or `VoiceDeck`). Manifests are minisign-verified before use. No transcript, audio or settings. |
| Update download and rollback (`update_worker`) | `github.com/GooDAnDReaDY/VoiceDeck/releases/download/<tag>/...` (package assets); on macOS also `SHA256SUMS` and the DMG; also `api.github.com` for the rollback list and `.../latest.json` for a chosen tag. | Only when an update is offered and you install it, or automatically when **Update automatically in the background** is on (off by default; enabling it also enables update checks). Rollback list/install only when you use it in Studio. | HTTPS GET of the signed package or DMG (and `SHA256SUMS`); bytes are signature- or SHA-256-verified before use. No transcript or audio. |
| Speech model downloads (`models`) | `huggingface.co/<repo>/resolve/<revision>/<file>` (including TinyASR support files) or the mirror set in `hf_endpoint`; for a custom GGUF, the HTTPS URL you enter. | Only when you click download in Studio. Adding a custom model sends one HEAD probe; downloading sends GET (resumable). The catalog itself is embedded and not fetched. | HTTPS GET (or HEAD for a custom URL) of the model file(s); SHA-256 is checked when the catalog or you supply it. No transcript or audio. |
| Runtime components (`runtime_packages`) | `files.voicedeck.dev/components-v1/...` for CUDA/Vulkan backends, CTranslate2 worker, OPUS-MT, M2M100, NLLB and Silero VAD; `huggingface.co/handy-computer/...` for the speaker-diarization GGUF. | Only when you click install in **Components**. | HTTPS GET of the component files; size and SHA-256 are checked before install. No transcript or audio. |
| Local LLM runtime (`local_llm`) | `github.com/ggml-org/llama.cpp/releases/download/b13047/...`. | Only when you click install for the built-in llama.cpp runtime in **SLM models** / **Components**. | HTTPS GET of the runtime archive; SHA-256 is checked after download. No transcript or audio. |
| Local LLM models (`local_llm`) | `huggingface.co/...` (curated GGUF list) or the mirror set in `hf_endpoint`. | Only when you click install for a model in **SLM models**. | HTTPS GET of the GGUF file; SHA-256 is checked. No transcript or audio. |
| Remote AI provider (`llm`, `postprocess`, `assistant`, `history_chat`, `meeting`, `vocab`) | The endpoint you configure (presets include `api.openai.com`, `api.z.ai`, `openrouter.ai`, `api.anthropic.com`, `api.groq.com`, `api.cerebras.ai`, `bedrock-runtime.us-east-1.amazonaws.com`; custom HTTPS or loopback allowed). | Only after you enable AI processing and configure a provider; for a remote endpoint you must also grant cloud consent (`cloud_consent`: `always` or `session`; default `never`). Sends when you trigger polish, an assistant command, voice edit, selection translation, history chat, meeting summary, vocabulary suggestions or the remote translation fallback (`allow_remote_translate_fallback`, off by default). An optional fallback provider (off by default) receives the same request only after a transient failure and only with consent. | HTTPS POST body with the prompt, the text being processed (dictation, selection, command/chat text, matched history snippets, meeting transcript or vocabulary candidates) and model name; the request header carries your API key. The provider also sees your IP address and request metadata. |
| LAN sync (`sync`) | The relay URL you configure (`sync_relay_url`; empty by default, no public relay preset). | Only when you click generate/push/pull in Studio sync settings. | `PUT` or `GET /sync/<sha256 lookup id>` with an AES-256-GCM envelope (salt, nonce, ciphertext, timestamp) of synced preferences. It contains no API keys, model paths, endpoints, audio or transcripts. The relay sees the lookup id, ciphertext, IP and request metadata, not the pairing code or plaintext. |
| Crash report issue and external links | `github.com` (issue form), `voicedeck.dev`, or another link you click. | Only when you click **Open GitHub issue** on a crash report or open a website/GitHub link. Nothing is uploaded automatically; crash reports stay local. | Your browser opens the URL. A crash-report issue URL contains the sanitized report text (and the log tail only if you enabled it; off by default). |

The Hugging Face mirror (`hf_endpoint`) rewrites `huggingface.co` URLs for
speech-model and local-LLM model downloads; the speaker-diarization component
and the `files.voicedeck.dev` downloads use their fixed URLs directly.

Local-only endpoints do not send data off the device: the optional loopback
API and MCP endpoint listen on `127.0.0.1`, the built-in llama.cpp server
listens on `127.0.0.1` with a random bearer token and its web UI disabled, and
the local translation worker communicates with the app over stdin/stdout.

VoiceDeck does not run an external post-transcription hook unless you
configure one; such a hook is a local script or command you choose, and its
behavior is under your control.

## Third-party services

Downloads, updates, optional AI providers, and the website are served by
external hosts (for example GitHub, Hugging Face, the project's model CDN
`files.voicedeck.dev`, or a provider you configure). Their handling of data is
governed by their own policies. VoiceDeck itself does not receive copies of
your audio, transcripts, settings, or usage data.

## Changes

We may update this policy when the application's data handling changes. The
current version is maintained in this file; material changes will be noted in
the release notes.

## Contact

Questions or requests about privacy can be opened as an issue at
<https://github.com/GooDAnDReaDY/VoiceDeck/issues> or reported privately for
security matters through the process in [SECURITY.md](SECURITY.md).
