# Changelog

All notable changes to VoiceDeck are documented here. The project is in the
`0.1.x` series; interfaces may still change before `0.2.0`.

## 0.2.0 — 2026-12-10

Первая публичная версия. Итог цикла 0.1.x (0.1.0 — 0.1.116) и пяти
последовательных релизов укрепления по итогам полного аудита 0.1.110
(#247): 0.1.111 — вставка/выход, 0.1.112 — аудио/главный поток,
0.1.113 — границы доверия, 0.1.114 — инфраструктура, 0.1.115 —
остаточные L4/L10/L12, 0.1.116 — хотфикс GUI-краша «Компонентов».

### Возможности

- Диктовка по глобальному хоткею с надёжной вставкой в курсор: clipboard
  restore/leave, прямая печать, обработка терминалов, очистка управляющих
  символов, отказ при elevated-окне, click-through остров.
- Захват микрофона и системного звука (WASAPI loopback / PipeWire monitor),
  mute с восстановлением после краша, пауза медиа, сигналы.
- Каталог 79 моделей с оценками по языкам, streaming-модели, свои GGUF,
  GPU-компоненты (Vulkan/CUDA), Silero VAD + long-form чанкинг.
- История с поиском, WAV, избранным и лимитом 2000 записей (0 = без лимита).
- Перевод: локальный MT (OPUS-MT / M2M100 / NLLB) и LLM/облачные провайдеры;
  локальный ассистент llama.cpp с bearer-ключом; Anthropic/OpenAI-совместимый
  post-processing; внешний hook; сниппеты, слова, филлеры, app modes.
- 7 языков интерфейса; CLI; LAN-sync с E2E-шифрованием; автообновления с
  minisign-подписью и защитой от даунгрейда.

### Безопасность

- Полный аудит 0.1.110 закрыт пятью релизами укрепления; все находки
  исправлены или явно задокументированы. llama-server изолирован
  (bearer-ключ, без web UI), деструктивные команды только из Studio,
  sync-пейлоады ограничены, ключи в OS credential store.

## 0.1.116 — 2026-12-10

### Fixed

- Opening the Components tab crashed the whole app with a stack overflow
  (0xc00000fd): `get_compute_info` re-ran the CUDA/Vulkan backend load on the
  main thread, and the second GPU-driver initialization overflowed the ~8 MB
  stack (same class as the 0.1.106 worker crash). Backend loading now happens
  exactly once, on a dedicated 64 MB-stack thread; later calls are no-ops.

## 0.1.115 — 2026-12-09

### Fixed

- The installed `llama-server` binary is verified against the SHA-256 recorded
  at install time before every spawn (cached by size and mtime; old installs
  are trusted once and the hash is recorded then). A modified runtime is
  refused with a reinstall hint (L4).
- `start_local_llm` finalization, `stop` and model removal share one operation
  lock, so a stop can no longer land between the ownership check and the
  published endpoint, and removal no longer races an in-flight start (L10).
- `capture_start`/`capture_stop`/`capture_cancel`, `restart_engine` and
  `assistant_insert` run in `spawn_blocking`, so device-open waits, the tail
  sleep, model reloads and paste delays no longer block runtime worker threads
  (L12).

## 0.1.114 — 2026-12-09

### Infrastructure

- CI branch protection for `main` (no direct pushes, no force pushes,
  status checks) and a `v*` tag protection rule with the release agent
  whitelisted.
- Public CI repaired: gitleaks verifies its downloaded asset basename, all
  third-party actions are pinned to commit SHAs, and `cargo-audit` is
  installed directly instead of through an unpinned action.
- The NSIS uninstaller removes the autostart Run value and the
  StartupApproved marker.
- Packaging templates (winget, Homebrew) point at the `goodandready`
  organization and 0.1.113 artifacts with their SHA-256; the PowerToys plugin
  version matches the app.
- The 17 issues from the 0.1.103 audit (#209–#224, #121) are closed with
  final reports; six fully merged worktrees and their branches were removed.

## 0.1.113 — 2026-12-09

### Security

- The local llama-server now requires a random bearer token (`--api-key`,
  stored in the OS credential store while it runs) and is started with
  `--no-webui`; readiness and model probes send the token. SECURITY.md now
  describes the loopback listener accurately.
- Destructive and configuration commands are Studio-only: runtime packages,
  local-LLM install/start/stop/remove, sync generate/push/pull, snippets, app
  modes, autostart, LLM key clearing, engine restart, hotkey configuration and
  `transcribe_file_bytes` reject calls from the tray flyout. `transcribe_file`,
  `install_available_update` and `check_updates_now` stay available because the
  flyout itself exposes those features.
- Synced payloads are capped (2000 words/64 chars, 200 snippets/4 KiB,
  500 fillers, 200 app modes); legacy 9-digit pairing codes now use the hashed
  lookup id so the raw code never appears in a relay URL; a plain-HTTP relay
  logs a warning.
- The local MT worker no longer holds its slot lock for a whole translation;
  shutdown gives up gracefully when a translation is running.

### Fixed

- Adding or removing custom models mutates fresh settings inside the update
  closure, so a concurrent download metadata write is no longer reverted.
- A foreign engine command during native streaming no longer resets the stream
  session; `StreamingWav` refuses to write past the 4 GiB RIFF limit.
- The translation window can read the UI language (capability gap); numeric
  preferences are clamped in the UI; a modifier-only keypress is ignored when
  capturing a hotkey.
- The local-LLM autostart check uses the parsed loopback policy instead of a
  raw string prefix.

## 0.1.112 — 2026-12-09

### Fixed

- Capture start no longer holds the audio mutex across settings reads, device
  enumeration, the 5 s device-open wait or the status-file fsync; the status
  file is written outside the lock like the stop path (L15).
- Capture sessions carry a generation: a stop racing a newer start no longer
  steals that session's audio (IPC stop + hotkey start within the tail window).
- Silero VAD runs outside the audio lock in the streaming drain, mirroring
  `vad_segments`.
- History read/write commands, vocabulary suggestions and model deletion run
  off the main thread (`spawn_blocking`); the vocabulary scan is capped at the
  last 8 MiB of history.
- WASAPI loopback confirms readiness after `Start()`, so a failed start cannot
  leave a silent "recording" session; `parec` stderr is drained for the whole
  session.
- Mute state survives an unclean exit: the previous sink state is persisted
  and reconciled at startup.
- Platform media pause/resume calls are bounded by a 3 s deadline, so one hung
  player cannot wedge the queue.
- The inference worker installs a logger (its `log::` output was discarded,
  L9); `engine-worker.log` and `llm-server.log` rotate at 5 MiB; a worker
  stdout line is capped at 1 MiB.
- History keeps the newest 2000 entries by default (owner decision: the limit
  is user-editable, favorites are always kept, 0 = unlimited); the Studio
  selector shows the estimated recordings size from `get_history_stats`.

## 0.1.111 — 2026-12-09

### Fixed

- Update install and every exit path run the shutdown cleanup, so llama-server
  and the MT worker are no longer orphaned and mute/media pause is restored
  (found after the 09.12 Defender quarantine left five orphan servers).
- Shutdown waits (bounded) for an in-flight transcription instead of killing
  the finished dictation.
- Linux typing paths flatten control characters like Windows: dictated
  newlines no longer press Enter in terminals and chat apps.
- Clipboard paste payloads are sanitized on both platforms (NUL/ESC stripped,
  line structure kept).
- Paste into an elevated window is refused with an error instead of being
  silently dropped by UIPI (token-open based detection).
- The recording island is click-through and never focusable again after
  show, so a click cannot steal focus from the dictation target.
- The hotkey dispatcher survives a panic.
- `paste_method = "none"` is honored on Windows like on Linux.

## 0.1.110 — 2026-12-09

### Fixed

- Silero VAD runs outside the audio mutex; system loopback uses the lazy-close
  worker too.
- Streaming sessions stop at the 30-minute limit even though the capture store
  is drained continuously.
- History recording names are validated before read/delete; WAV size is
  checked against the 4 GiB RIFF limit.
- Local llama-server and the optional MT worker are stopped on application
  exit; removing an active local-LLM model is rejected.
- Idle model unload timer starts for UI and CLI model activation.
- A partially registered hotkey set is rolled back before restoring the old
  pair.
- Overlay/translation capabilities can read the theme.
- gitleaks download is checksum-verified.

## 0.1.109 — 2026-12-09

### Security

- Destructive model and history commands are Studio-only; the flyout can no
  longer delete files, export history, change LLM endpoints or set a hook.
- `local:` model ids are restricted to `.gguf`/`.bin` files under the model
  directory or Hugging Face cache.
- Custom GGUF downloads require HTTPS, reject non-HTTPS redirects, and are not
  auto-activated when no SHA-256 was supplied.
- History export uses atomic replacement, escapes Markdown tags and is
  Studio-only. Transcribed files are limited to audio extensions and size.
- Direct typing, dotool input and submit keys flatten control characters.
- Sync accepts the 12-character code in the UI and strips behavior-changing
  fields from synced app modes.
- Linux state, recordings, models and logs use owner-only permissions.

### Fixed

- LLM requests refuse plaintext non-loopback endpoints and do not follow
  redirects.
- Short-hallucination logs no longer contain transcript text.

## 0.1.108 — 2026-12-09

### Fixed

- Hotkey press/release and mouse events are serialized through one dispatcher,
  removing the fast-tap race that could leave the microphone recording.
- Audio start has a five-second deadline and no longer holds the hotkey/audio
  locks across device I/O; the capture tail sleep and status-file fsync run
  outside the audio lock.
- `CaptureConfig` is validated and clamped (`tail_ms`, gain, VAD margin);
  `AudioPipeline` also defends against hostile values.
- Worker generations are checked by reader/timeout cleanup, so a stale thread
  cannot kill a newer worker. Worker `unload` now drops the model mapping.
- Streaming stop/cancel is bounded and can kill a wedged worker; native stream
  failures fall back to phrase mode instead of discarding the recording.
- Unknown worker commands consume their PCM payload to keep the protocol in
  sync; `ensure_model` reloads after a worker respawn.
- Unicode punctuation replacement is panic-free for length-changing case
  mappings; zero/out-of-range sample rates are rejected before resampling.
- Transient settings read errors no longer overwrite the file with defaults.

## 0.1.107 — 2026-12-09

### Security

- Updater now requires the version-bound signature and rejects downgrades in
  both internal and public configurations.
- The public release build uses the HTTPS public config on Windows as well;
  public bundles are built without the signing key, and artifacts are signed in
  a separate step.

### Fixed

- Release workflow copies Linux/macOS packages to the directory it uploads,
  publishes `.deb` and AppImage signatures, and emits separate updater entries
  for NSIS, AppImage and Debian packages.
- Release tags are validated as a full `vX.Y.Z` value and passed to shell steps
  through the environment instead of GitHub expression interpolation.
- CI and release preparation run fail-closed checks for updater configuration,
  artifact paths, manifest platforms and pinned GitHub Actions.

## 0.1.106 — 2026-12-09

### Fixed

- Windows inference worker now runs on a 64 MB stack. Loading GigaAM v4 with
  CUDA/Vulkan backends could overflow the default main-thread stack and kill
  the worker before it returned a model-load error.

## 0.1.105 — 2026-12-09

### Fixed

- Model cards: metadata and action buttons no longer overlap in the
  3-column grid; actions wrap to a right-aligned row, and Delete is hidden
  while a model is loading.
- Inference worker stderr is written to `logs/engine-worker.log`; a worker
  exit now points to that file instead of only reporting `engine worker exited`.

## 0.1.104 — 2026-12-09

### Fixed

- Audio: the system default microphone is tried after explicit candidates;
  switching System → Mic → System releases the old stream; gain, channel and
  VAD margin apply to an already open microphone; system capture updates the
  external status file; normal dictation stops at a 30-minute in-memory cap
  with a visible warning instead of growing without bound.
- Models: an active symlink opened through an aliased parent directory is
  cleared on deletion, and startup auto-load takes the shared model marker
  (#121).
- Safety: status-file paths are validated before saving and writing, old paths
  are retired to idle, Escape cancels instead of transcribing, and LLM API
  keys are allowed over HTTP only for parsed loopback hosts.
- Data: translations are saved to the history entry selected before the
  request; re-transcription clears a stale translation and original text.
- Engine: concurrent local LLM starts own their process attempts; quitting
  during dictation cancels capture and resumes media paused by VoiceDeck.
- Release workflow: builds checkout the requested tag and verify source
  versions; Linux/macOS assets use a dedicated directory; checksums cover
  files only; Windows updater signatures include the release version.

## 0.1.103 — 2026-12-09

### Fixed

- Deleting a model discovered through a symlink now removes the selected link
  instead of its shared target; Hugging Face cache blobs and sibling snapshot
  links remain intact (#203).
- Local model ids keep the selected entry, while activation and deletion share
  a lock key derived from the canonical target. Catalog and custom aliases now
  serialize with the underlying model (#121).
- Active model paths are normalized and compared canonically, so deleting a
  file activated through an equivalent path clears and unloads it (#121).

## 0.1.102 — 2026-12-08

### Added

- `--record-start` and `--record-stop` for compositor shortcuts: a key press
  starts dictation and a key release stops it without toggle state.
- Optional status file for Waybar/Polybar: `auto`, `disabled`, or a custom
  path. The JSON payload carries `state`, `text`, `class`, `tooltip`, `pid`
  and `updated_at`; auto resolves to
  `$XDG_RUNTIME_DIR/voicedeck/status.json` on Linux.
- Configurable island margin (0–500 px) for bottom and top placement.

## 0.1.101 — 2026-12-08

### Added

- Optional media auto-pause: playing media is paused while microphone
  dictation is active and resumed after the capture tail. Windows uses GSMTC;
  Linux follows MPRIS players on the session bus. System-audio capture is not
  affected.

## 0.1.100 — 2026-12-08

### Added

- Ordered microphone priority: the selected microphone is tried first, then
  each fallback from the priority list, then the system default.
- Hot-plug recovery: if the active microphone errors or stops delivering
  audio, capture rebuilds on the next available priority device without
  aborting the dictation session.
- Input & output settings can add, reorder and remove fallback microphones.

### Changed

- The audio watchdog now requests a fallback rebuild and waits for three
  checks before ending a stalled session.

## 0.1.99 — 2026-12-08

### Added

- App modes can override LLM formatting per application: enable/disable it and
  choose a built-in style or a prompt-library entry. The existing local LLM
  then formats dictation for the app (email, chat, notes, technical, etc.).
- Foreground-app matching now works on Linux/X11 via `xdotool`, not only on
  Windows.

## 0.1.98 — 2026-12-08

Follow-up verification of 0.1.97 (issue #121).

### Fixed

- Local (path-based) models now resolve to the same `local:<canonical-path>`
  busy marker for activation and deletion, so activating a local file cannot
  race deletion of that file.
- Catalogue/custom models are matched by their full installed path, not by
  file name; a same-named model in another directory is treated as a separate
  local model and no longer blocks activation with the wrong marker.
- Local model ids are canonicalised, so different path spellings map to the
  same id.

## 0.1.97 — 2026-12-08

Follow-up verification of 0.1.96 (issues #113, #121, #126 and new #200).

### Fixed

- Model activation now takes the busy marker for both the UI command and the
  CLI `--set-model` path (resolved by file name), and rejects a model whose
  download is still registered. Activation, deletion and new downloads can no
  longer overlap.
- A failed model-directory creation no longer leaves a fake `cancels` entry:
  the directory is created before the download is registered, so retrying the
  same id works.
- CI’s NSIS smoke invokes the Debian Wine loader at `/usr/lib/wine/wine64`
  (falling back to `wine64` in PATH) and installs `wine32:i386` for the PE32
  bootstrapper alongside the win64 prefix.

### Known limitation

- RUSTSEC-2026-0370/0371/0372 remain unmaintained-only advisories from zbus 5;
  the documented allowlist stays until the zbus 6 migration is possible.

## 0.1.96 — 2026-12-08

Follow-up verification of 0.1.95 (issues #111, #113, #121, #126).

### Fixed

- A fresh ASR worker strips the known managed CUDA/Vulkan directories from
  its inherited PATH even though this process never added them, so a failed
  hash check cannot leave a stale DLL directory reachable.
- The old download thread no longer cleans the cancellation/progress maps
  after its terminal event; state is released progress-first, cancels-last,
  so a new download of the same model cannot lose its registration.
- CI’s NSIS smoke installs the explicit `wine64:amd64` package with Xvfb and
  runs `wine64`, which creates the win64 prefix on the GitHub runner.

### Known limitation

- RUSTSEC-2026-0370/0371/0372 remain unmaintained-only advisories from zbus 5;
  the documented allowlist stays until the zbus 6 migration is possible.

## 0.1.95 — 2026-12-08

Follow-up verification of 0.1.94 (issues #104, #111, #113, #121, #126).

### Fixed

- A watchdog stall in a direct `capture_start` session now clears the backend
  recording flag, restores mute and hides the island; hotkey sessions keep
  their full cancel cleanup.
- PATH refresh removes runtime directories added by an earlier pass when the
  package no longer verifies, so a corrupt managed DLL is no longer reachable
  through an inherited PATH entry.
- Download completion events are emitted only after the cancellation/progress
  state is released; manual model activation now takes the same busy marker as
  deletion, closing the activation/delete race.
- CI’s NSIS smoke uses the Debian `wine` command with `wine32:i386` and Xvfb.

### Known limitation

- RUSTSEC-2026-0370/0371/0372 remain unmaintained-only advisories from zbus 5;
  the documented allowlist stays until the zbus 6 migration is possible.

## 0.1.94 — 2026-12-08

Follow-up verification of 0.1.92/0.1.93 (issues #104, #111, #113, #121,
#126 and regression #196).

### Fixed

- When the audio watchdog loses the stream it now cancels the hotkey session,
  unregisters Escape, restores mute and hides the island.
- The verified-file cache uses nanosecond mtimes, and managed CUDA/Vulkan
  directories are added to `PATH` only after their SHA-256 check passes.
- A delete marker blocks new downloads between the end of the download wait
  and file removal, closing the deletion/auto-activation race.
- If an update disappears after the badge appears, install now returns an
  error and re-enables the button; a new `update-available`/cleared event also
  resets the installing state (#196).
- CI's NSIS smoke uses `wine64`, `wine32:i386` and Xvfb, the combination that
  passes install, reinstall and uninstall with the current package set.

### Known limitation

- RUSTSEC-2026-0370/0371/0372 remain unmaintained-only advisories from zbus 5;
  no fixed 5.x exists. The documented allowlist stays until the zbus 6
  migration is possible.

## 0.1.93 — 2026-12-08

### Fixed

- The auto-started local `llama-server` no longer opens a console window:
  Windows launches it with `CREATE_NO_WINDOW` and a null stdin.

## 0.1.92 — 2026-12-08

Follow-up verification of 0.1.91 (issues #104, #109–#111, #113, #118, #121,
#125, #126 and regression #193).

### Fixed

- `app_info` is included in the app command manifest, so Studio shows the
  version again.
- The tray Flyout shows the same “Update available” action as Overview and
  installs from there.
- Changing only the hotkey mode (hold/toggle/hybrid) updates the config without
  unregistering and re-registering the global shortcuts, so the mode switch no
  longer fails on a transient shortcut conflict. The Russian label for the
  toggle mode is now “Нажатие”.
- A stalled audio watchdog now ends the backend capture state and releases the
  stream instead of only emitting an error.
- Studio/Flyout show warnings when history audio is capped at 10 minutes or
  when file transcription skipped undecodable packets.
- Runtime package status and dynamic `ggml-cuda`/`ggml-vulkan` modules are
  SHA-256 verified against the component manifest; same-size corruption is no
  longer accepted.
- A native streaming flush that only partially inserts the last committed text
  now reports an error instead of `done`.
- The download id stays in the cancellation/progress maps until auto-activation
  finishes, so deleting a model cannot race with its activation.
- The public `THIRD_PARTY.md` now carries the runtime asset/license manifest
  (the internal docs copy is not exported).
- CI builds and runs the NSIS installer under Wine (install, upgrade,
  uninstall) and checks the command permission manifest. The RustSec table
  names `zvariant_derive` correctly for RUSTSEC-2026-0372.

## 0.1.91 — 2026-12-08

Audit follow-up for 0.1.90 (issues #98, #99, #102–#104, #107, #109–#111,
#113, #115, #117, #118, #120, #121, #123, #125–#127, #184–#191).

### Fixed

- Retention never deletes favorite entries or their recordings; the index is
  committed before old WAVs are removed, and age cleanup skips favorites.
- History and settings saves use unique synced temp files; the remaining
  settings writers patch fields instead of replacing a stale full snapshot and
  report write failures.
- Live streaming checks Escape during a committed insert, retries partially
  typed phrases, and records sessions longer than the 10-minute audio buffer
  with their real duration and an `audio-truncated` tag.
- WASAPI loopback decodes IEEE float, PCM 16/24/32 and 8-bit audio using the
  stream subtype and block alignment instead of assuming 32-bit means float.
- Runtime components are SHA-256 verified before use; llama.cpp installs into
  a staging directory and is published only after validation, repairing
  interrupted installs. `zip` was upgraded to 9.x.
- The update button reports terminal install errors and becomes usable again;
  partial or failed SendInput is surfaced instead of being treated as success.
- External-hook stderr is redacted by default (`VOICEDECK_HOOK_STDERR=1`
  opts into content), and the MT worker has a total I/O deadline with process
  cleanup. File transcription tags skipped packets instead of hiding them.
- Model deletion waits for an in-flight download and unloads the worker before
  removing the GGUF; detected language is passed to the local MT router.
- Dark CTA and light bilingual highlight meet the 4.5:1 text contrast target.
- Own Tauri commands now have per-window permissions: `main`/`studio` get the
  full command set, `overlay` only `overlay_hide`, `translation` only its two
  commands.
- CI runs app unit tests, `cargo fmt --check`, strict Clippy, the pinned
  Rust 1.99.1 toolchain and a Linux RustSec audit with the documented
  zbus 5 exceptions. Internal docs now describe JSONL history and the CLI.

## 0.1.90 — 2026-12-08

### Fixed

- The “Update available” badge and tray label are refreshed when the user
  opens Overview, clicks the tray icon or runs a manual check, instead of
  waiting for the next three-hour background check.
- A manual check from System now also updates the tray label and the Overview
  badge.

## 0.1.89 — 2026-12-08

### Fixed

- Live streaming no longer drops words in Chromium/Electron-based targets.
  Committed text is typed character by character with a short pause instead of
  one large `SendInput` burst.
- When the target accepts only part of a streaming update, the remaining text
  is retried on the next update instead of being treated as inserted.

## 0.1.88 — 2026-12-08

### Added

- Overview shows a clickable “Update available” action when a new version is
  found; the tray menu changes “Check for updates” to “Update available”.
  Both start the update immediately.

### Changed

- Model cards reserve a fixed header, badge and description area; the quality
  bar is pinned to the bottom and action rows line up.

### Fixed

- Only real streaming models keep the Live badge. Offline Parakeet variants
  are marked non-streaming.
- A native streaming failure now falls back to phrase transcription, and the
  audio session/island is always closed, so live dictation cannot hang.

## 0.1.87 — 2026-12-08

### Added

- Hover hints for the speech-processing settings and each installable runtime
  component.

### Fixed

- Windows autostart now writes and verifies the `HKCU\...\Run` entry itself;
  a missing entry is restored on startup when the setting is enabled.
- OPUS-MT installation failed because `pair.json` was declared as 31 bytes
  while the served file is 30 bytes.
- Nemotron Labs Unified is no longer advertised as a live-streaming model; it
  is an offline model and produced no live text.
- Short silence/noise tails no longer insert ASR hallucinations such as
  `Ohh.` at the end of a dictation.

## 0.1.86 — 2026-12-08

### Added

- Automatic background updates: VoiceDeck checks every three hours, downloads
  and verifies the package, and installs it on the next launch.
- Startup installs a staged package before opening any window; turning the
  option off discards the staged update.
- System settings now show when an update is ready and explain the three-hour
  schedule.

### Fixed

- Live streaming now captures the insertion target before the island appears,
  so showing the overlay no longer aborts the first phrase on Windows.
- Finishing a session that used live streaming no longer falls back to batch
  transcription of an already-drained buffer and reports a false
  `no captured audio` error.

## 0.1.85 — 2026-12-08

### Changed

- Reorganized Input & Output settings into six focused cards: hotkeys, audio
  input, paste, language, sound/overlay and translation.
- Moved rarely used capture and insertion options into a collapsible Advanced
  section.
- Added hover/focus hints to every setting, with a dotted underline and a
  localized tooltip; no extra info icon.

## 0.1.84 — 2026-12-07

### Changed

- Wayland: the recording island is opt-in (`VOICEDECK_WAYLAND_ISLAND=1`) to
  avoid compositor-specific focus and positioning problems.
- Wayland input: `dotool` is now a typing fallback when `wtype` is missing.
- Added compositor recipes for GNOME, KDE, Sway/i3 and Hyprland.

## 0.1.83 — 2026-12-07

### Added

- Linux signal control: `SIGUSR1` toggles dictation and `SIGUSR2` toggles
  LLM post-processing, matching the existing CLI controls.

## 0.1.82 — 2026-12-07

### Added

- Complete command-line coverage: `--toggle-transcription`,
  `--toggle-post-process`, `--start-hidden`, `--no-tray`, `--debug`,
  `--help` and `--version` alongside the existing flags.

## 0.1.81 — 2026-12-07

### Added

- Fixed `Ctrl+Shift+Q` diagnostics shortcut that opens Studio on the
  System & Logs tab; skipped when the combination is already used for
  dictation.

## 0.1.80 — 2026-12-07

### Added

- Built-in local LLM runtime: pinned llama.cpp CPU server, downloaded from
  the official ggml-org release and managed by VoiceDeck.
- Curated local assistant models: Qwen2.5 1.5B/3B/7B, Phi-3.5 Mini and
  Llama 3.2 3B, with license, size and quality guidance.
- Components UI for runtime/model download, start, stop and removal.

## 0.1.79 — 2026-12-07

### Added

- Shared LLM client for post-processing, translation and assistant actions.
- Anthropic Messages support in assistant actions.
- Optional online fallback after a transient local LLM failure, off by default
  and visible in the LLM settings.

## 0.1.78 — 2026-12-07

### Added

- Windows Package Manager (winget) manifest templates for VoiceDeck.
- Homebrew formula for the Linux AppImage and a macOS cask placeholder for
  after #84.
- Publishing notes for winget and Homebrew submission after the public
  GitHub release exists.

## 0.1.77 — 2026-12-07

### Added

- GigaAM Multilingual v2 (21 languages, Russian-first).
- Cohere Transcribe 2.0 and Cohere Transcribe 2.0 Nano (14 languages, word
  timestamps).
- Nemotron Labs Unified ASR 0.6B (25 languages, streaming, punctuation).
- Model catalog now has 79 entries: 78 ASR models plus the VoxLingua107
  language detector.

### Changed

- Updated transcribe.cpp to the 0.6.0 binding and the current model catalog.
- Clarified GigaAM licensing: the upstream weights and GGUF conversions are
  MIT; VoiceDeck downloads them from Hugging Face and does not redistribute
  the weights.

## 0.1.76 — 2026-12-07

### Added

- Native live streaming for streaming-capable models (Parakeet, Moonshine
  Streaming, Nemotron, Voxtral Realtime), with tentative text in the recording
  island and phrase fallback for batch-only models.
- Capability badges for models (Live, translate, language ID); the model list
  adapts to live mode and preferred languages.
- Long-form file transcription with VAD-aware chunks, configurable overlap and
  streaming decode that keeps one chunk in memory.
- Clipboard handling modes (`restore` / `leave`), non-text-safe fallback, and a
  configurable post-paste delay.
- Tray/startup/logging controls, an Experimental tab, and an optional live
  tentative-text preview.
- GPU device selection with stable device keys and fallback to the backend
  policy.
- Custom filler words/phrases and a tunable fuzzy-correction threshold.
- Seven interface languages (EN, RU, DE, ES, FR, ZH, JA) with a tray language
  menu and system-locale default.
- Audio settings parity: input/output devices, mute, cues and always-on mic.
- Provider presets, prompt library and a second hotkey for forced
  post-processing.

### Changed

- Model catalog expanded to 79 entries (78 ASR models plus a language detector), including 20 streaming-capable models.
- `serde_json` updated to address RustSec advisories.

### Known limitations

- The Windows installer is unsigned; SmartScreen may warn.
- macOS is not part of this release.
- Wayland global shortcuts depend on the compositor; use `voicedeck --toggle`.
- Local translation worker and GPU components are Windows-only for now.
