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
- downloaded speech models, local translation models, and local LLM files;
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

VoiceDeck works offline for local dictation. It connects to other systems
only in these situations:

- **Model downloads** — when you choose to download a model, the application
  requests it from the configured Hugging Face endpoint or a custom URL you
  enter. The model provider receives your IP address and request metadata
  under its own privacy policy.
- **Update checks** — when update checks are enabled, VoiceDeck requests the
  signed update manifest from the configured release channel
  (`voicedeck.dev` / GitHub Releases). Update checks can be disabled in
  settings.
- **Optional AI and translation providers** — if you configure a remote
  post-processing, assistant, or translation provider, the text you send is
  transmitted to that provider only after you configure it and opt in to
  cloud processing. The provider's own privacy policy applies. You can keep
  processing fully local with local models.
- **Optional LAN sync** — if you configure a sync relay, your machines
  exchange an encrypted settings container through it. The relay receives an
  opaque lookup id and ciphertext, not your pairing code or plaintext
  settings.
- **Community links** — opening a link to GitHub, the website, or another
  service in your browser is a request made by your browser under that
  service's policy.

VoiceDeck does not run an external post-transcription hook unless you
configure one; such a hook is a local script or command you choose, and its
behavior is under your control.

## Third-party services

Downloads, updates, optional AI providers, and the website are operated by
third parties (for example GitHub, Hugging Face, or a provider you configure).
Their handling of data is governed by their own policies. VoiceDeck itself
does not receive copies of your audio, transcripts, settings, or usage data.

## Changes

We may update this policy when the application's data handling changes. The
current version is maintained in this file; material changes will be noted in
the release notes.

## Contact

Questions or requests about privacy can be opened as an issue at
<https://github.com/GooDAnDReaDY/VoiceDeck/issues> or reported privately for
security matters through the process in [SECURITY.md](SECURITY.md).
