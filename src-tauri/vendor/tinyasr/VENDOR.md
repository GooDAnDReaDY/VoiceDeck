# Vendored TinyASR source

Upstream: <https://github.com/dkaraush/tinyasr>
Revision: `c2e03f26442ab2e4b9e14c3919a85eede2f86d84` (Apache-2.0)

Only the crate source (`src/`, `include/`), `Cargo.toml`, `LICENSE` and
`README.md` are vendored. Upstream `models/`, `web/`, benchmark assets and
`.git` are intentionally omitted.

## Local patch against the upstream revision

The upstream Git tree at this revision is byte-identical except for:

1. `src/lib.rs`: added `#![allow(clippy::all, dead_code)]` after the crate
   documentation so the root Clippy gate can lint the embedded crate without
   unrelated third-party warnings. No logic changes.
2. `Cargo.toml`: removed the upstream `[profile.release]` section. Cargo
   ignores profiles declared by a path dependency and warns about them; the
   VoiceDeck release profile governs the final binary.
3. `cargo fmt --all` formatting applied to the crate (the repository's rustfmt
   gate formats path dependencies too). Formatting-only changes; no
   behavioural edits.

`SHA256SUMS` records the SHA-256 of every vendored file after those local
changes, so the tree can be checked mechanically. To verify the patch against
upstream, compare the files with the upstream commit above: the two semantic
edits are in `src/lib.rs` and `Cargo.toml`; all other differing files are
rustfmt-only.
