# VoiceDeck MCP server (#317)

VoiceDeck exposes a local MCP endpoint over its loopback API. MCP is off by default
(`mcp_enabled=false`). Enable the loopback API and MCP in Studio → System → Loopback API.

## Client configuration

Use the stdio bridge; it forwards newline-delimited JSON-RPC to the running app's
authenticated loopback `/mcp` endpoint:

```json
{
  "mcpServers": {
    "voicedeck": {
      "command": "voicedeck",
      "args": ["--mcp-stdio"]
    }
  }
}
```

The running app must have the loopback API enabled and a stored loopback token
(shown in the Loopback API card). The bridge reads the port from `settings.json`
and the token from the OS credential store; it never prints the token.

## Permission domains

Every sensitive tool belongs to a domain:

| Domain | Tools |
| --- | --- |
| `dictionary.read` | `voicedeck_dictionary` |
| `history.read` | `voicedeck_last_transcript`, `voicedeck_history_search` |
| `models.read` | `voicedeck_models` |
| `dictation.trigger` | `voicedeck_start_dictation`, `voicedeck_stop_dictation`, `voicedeck_cancel_dictation`, `voicedeck_trigger` |
| `files.trigger` | `voicedeck_transcribe_file`, `voicedeck_file_job` |

`voicedeck_status` and `voicedeck_asr_stats` are metadata and need no grant.

## Approval and grants

The default mode asks in the app for the first call in a domain:

- `mcp_approval_mode` in `settings.json`: `prompt` (default), `session`, or `deny`.
- `mcp_granted_domains`: domains allowed without a prompt (`["history.read", ...]`).
- The approval card offers **Allow once**, **Allow this session**, **Allow always**, **Deny**.
- The legacy `mcp_allow_control=true` grants `dictation.trigger` and `files.trigger`.

Every decision is written to `<app data>/mcp-audit.jsonl` before the tool runs and
updated with safe outcome metadata: decision, status, a stable result code and a list
item count. Argument hashes, tool names and domains are stored; dictation text,
dictionary values, file paths and full error messages are never written. Audit writes
are serialized so parallel tool calls cannot lose each other's records. Legacy log
entries from earlier builds may still contain old 160-character result snippets; they
are never written again and are dropped when the file is next rewritten (or delete
`mcp-audit.jsonl` to remove them immediately). A missing or timed-out approval is a
denial.

## Trigger URLs

`voicedeck_trigger` accepts strict URLs:

- `voicedeck://trigger/dictate` (alias `/start`)
- `voicedeck://trigger/stop`
- `voicedeck://trigger/cancel`
- `voicedeck://trigger/toggle`

Unknown actions, hosts, extra path segments and queries are rejected.
