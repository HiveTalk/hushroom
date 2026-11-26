# Umbra Desktop Agent Instructions (`AGENTS.md`)

**Umbra** (`v0.4.1`) is a native GPUI desktop client consuming `anthos-kit` and `anthos-chess` alongside pure-Rust Cordn MLS `0x0001` (`crates/umbra-staircase`), LiveKit E2EE calls, and Blossom `BUD-01..12`.

## Local Engineering & Verification Rules
- **Isolated Target Cache**: Always `Set-Location` into this repository root before running `cargo --offline -j 2`. Do **not** repoint `.cargo/config.toml` to a shared `target-dir`—Windows builds require `-C target-feature=+crt-static` for LiveKit `libwebrtc`.
- **Commit Provenance**: Stage only explicitly modified paths, write `Summary:` + `Verification:` in the commit body, and end with `Agent-Harness: antigravity` + `Scope: umbra`.
- **Ecosystem Context (if present)**: Reference `../anthos` for `anthos-kit` and `../../ecosystem/` for shared dossiers/wire fixtures (`umbra_chess_v1.json`, `nip78_folder_doc.json`, `cordn_rpc_v1.json`) when present.
