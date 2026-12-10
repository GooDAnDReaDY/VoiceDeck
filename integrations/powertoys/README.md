# VoiceDeck for PowerToys Run

A PowerToys Run plugin (`vd`) for VoiceDeck on Windows. It reads the app's
status/history/settings files and sends control commands to `voicedeck.exe`;
the Tauri process stays the single owner of models and recordings.

## Build

Requirements: .NET SDK 9 or newer, PowerToys with PowerToys Run installed.

```powershell
.\build.ps1
```

The script builds the plugin and copies it to:

```
%LOCALAPPDATA%\Microsoft\PowerToys\PowerToys Run\Plugins\VoiceDeck
```

Restart PowerToys (tray icon → Exit, then start PowerToys again), open
PowerToys Run (`Alt+Space`), type `vd` and press Enter.

## Commands

| Query | Action |
|---|---|
| `vd` | status, start/stop, cancel, open Studio |
| `vd history` | latest transcripts; Enter copies |
| `vd history 20` | more entries (1–20) |
| `vd models` | installed models; Enter switches the active model |
| `vd lang` | language picker |
| `vd lang ru` | set dictation language |
| `vd word VoiceDeck` | add a custom word/name |
| `vd dict` | custom-word list; Enter copies |
| `vd studio` | open VoiceDeck Studio |
| `vd <text>` | search transcript history |

`Ctrl+C` in the context menu copies the selected transcript or model path.

## How it works

- Status: `%APPDATA%\com.goodandready.voicedeck\status.json`, refreshed by the
  app every 2 seconds. A file older than 12 seconds means the app is not
  running.
- History: `%APPDATA%\com.goodandready.voicedeck\history.jsonl`.
- Settings/models: `%APPDATA%\com.goodandready.voicedeck\settings.json` and
  `models\`.
- Commands: `voicedeck.exe --toggle|--cancel|--set-language|--set-model|
  --add-word|--studio`; the running instance handles them through its
  single-instance channel.

Set `VOICEDECK_EXE` if VoiceDeck is installed somewhere other than
`%LOCALAPPDATA%\VoiceDeck\voicedeck.exe`.

## Uninstall

Delete the `VoiceDeck` folder from the PowerToys Run `Plugins` directory and
restart PowerToys.
