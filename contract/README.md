# Core <-> UI contract

`core-ui.json` lists every Tauri command and every event the Rust core and the
React UI share. `scripts/check-contract.py` (run in CI) fails when:

- a command in `src-tauri/build.rs` is missing from the file;
- an event emitted from Rust or listened to in TypeScript is missing;
- the file contains an entry that no longer exists on either side.

After an intentional change, regenerate it with:

```bash
python3 scripts/check-contract.py --write
```

`version` is bumped only for a breaking naming change that needs a migration
path on the UI side.
