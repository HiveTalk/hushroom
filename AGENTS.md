# Umbra Desktop Agent Instructions (`AGENTS.md`)

**Umbra** (`v0.0.1`) is a native GPUI desktop client consuming vendored `anthos-kit` (`vendor/anthos/*`), `chess-core` (`crates/chess-core`), and `anthos-chess` (`crates/anthos-chess`) alongside pure-Rust Cordn MLS `0x0001` (`crates/umbra-staircase`), LiveKit E2EE calls, and Blossom `BUD-01..12`.

## Local Engineering & Verification Rules
- **Isolated Target Cache**: Always `Set-Location` into this repository root before running `cargo --offline -j 2`. Do **not** repoint `.cargo/config.toml` to a shared `target-dir`—Windows builds require `-C target-feature=+crt-static` for LiveKit `libwebrtc`.
- **Self-Contained Tests**: Run `cargo test -p umbra-core -p umbra-staircase -p chess-core` and `cargo test --bin umbra`. Keep all test fixtures self-contained inside `crates/*/tests/fixtures/` so GitHub CI runners never depend on external sibling checkouts.
- **Portable `Cargo.lock`**: The parent monorepo `.cargo/config.toml` `[patch]` rules strip git `source`/`checksum` entries for Zed and `cozy-chess` when Cargo runs locally; restore those `Cargo.lock` entries before committing.
- **Commit Provenance**: Stage only explicitly modified paths, write `Summary:` + `Verification:` in the commit body, and end with `Agent-Harness: antigravity` + `Scope: umbra`.
