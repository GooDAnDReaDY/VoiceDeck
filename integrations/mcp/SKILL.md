---
name: voicedeck-mcp
description: Use VoiceDeck's local MCP tools to search dictation history, read the dictionary, list models, and trigger dictation. Sensitive calls ask the user in the app.
---

# VoiceDeck MCP

VoiceDeck runs an authenticated local `/mcp` endpoint. Start the stdio bridge with
`voicedeck --mcp-stdio` (add `--mcp-stdio` to the client's MCP config).

## When to use a tool

- Use `voicedeck_status` to check recording/streaming state; it needs no approval.
- Use `voicedeck_history_search` with a short `query` to find past dictations.
- Use `voicedeck_dictionary` to read custom words and snippets.
- Use `voicedeck_models` to inspect the catalog and active model.
- Use `voicedeck_trigger` with `voicedeck://trigger/dictate|stop|cancel|toggle` to control dictation.

## Permission rules

Sensitive domains (`dictionary.read`, `history.read`, `models.read`, `dictation.trigger`,
`files.trigger`) are checked by the app before execution. If a domain is not granted,
VoiceDeck shows an approval card. If the user denies or the approval times out, the call
fails and no data is returned. Every decision and result is appended to `mcp-audit.jsonl`;
do not try to bypass the policy or read the audit file to infer hidden data.
