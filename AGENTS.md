# Umbra Desktop Agent Instructions (`AGENTS.md`)

**Umbra** (`v0.0.1`) is a native GPUI desktop client consuming vendored `anthos-kit` (`vendor/anthos/*`, imported as `kit`), `chess-core` (`crates/chess-core`), and `anthos-chess` (`crates/anthos-chess`) alongside pure-Rust Cordn MLS `0x0001` (`crates/umbra-staircase`), LiveKit E2EE calls, and Blossom `BUD-01..12`. There is no Slint UI or `.slint` files; see [docs/architecture.md](docs/architecture.md) for the workspace architecture and data flow.

## Building & CLI Modes
- **Toolchain**: `rust-toolchain.toml` pins Rust `1.98.1` (matching CI and the pinned Zed `gpui` revision).
- **Default Desktop Build**: `cargo build --bin umbra` builds with `desktop` + `staircase` features enabled. Use `--profile fast` for local iteration and `--profile measure` (not `fast`) when profiling or measuring memory.
- **Optional Network Features**: `--features discord`, `--features matrix`. Passing `--no-default-features --features <networks>` builds headless (`umbra session login|status|recover|logout` is Matrix-only).
- **macOS Builds**: Builds with Xcode Command Line Tools alone — `gpui_platform` enables `runtime_shaders` so Metal shaders compile at runtime without requiring Xcode's offline Metal toolchain.
- **Utility Flags**: `umbra --smoke-test` verifies the linked stack without opening a window; `umbra --preview` launches offline sample conversations without signing in.

## Testing & Check Scripts
- **Targeted Suites**: Run `cargo test -p umbra-core -p umbra-staircase -p chess-core` and `cargo test --bin umbra`.
- **Full Check Gate (Linux/macOS)**: Run `scripts/check --fast` before the final commit of a feature (`--matrix` adds Matrix feature-matrix checks); `python scripts/check-doc-links` checks internal Markdown links and headings across `README.md`, `AGENTS.md`, `CONTRIBUTING.md`, and `docs/`.
- **Service Tests**: `scripts/test-fake-discord [FILTER]` runs Discord fake-server tests against `testing/fake_discord.ts`; `scripts/test-stack up` brings up the Docker Matrix/LiveKit stack.

## Conventions (Logging, Privacy & Performance)
- **Logging**: Set `UMBRA_LOG=debug` (`YAPFAST_LOG` still accepted for compatibility) to enable Umbra diagnostics; `RUST_LOG` is ignored so dependency logs stay off and never leak tokens, message content, or typed text.
- **Memory & Frame Budget**: Share immutable state across layers (`Arc` or borrows), restrict frame/event work to what changed, keep heavy media/network work off the GPUI UI thread, and stream large payloads rather than buffering copies.

## Local Workspace & Provenance Rules
- **Isolated Target Cache**: Always change into this repository root (`cd`, or `Set-Location` in PowerShell) before running `cargo --offline -j 2`. Do **not** repoint `.cargo/config.toml` to a shared `target-dir` — Windows builds require `-C target-feature=+crt-static` for LiveKit `libwebrtc`.
- **Self-Contained Fixtures**: Keep all test fixtures inside `crates/*/tests/fixtures/` so GitHub CI runners never depend on sibling checkouts.
- **Portable `Cargo.lock`**: The parent monorepo `.cargo/config.toml` `[patch]` rules strip Zed/`cozy-chess` `source` and `checksum` entries when Cargo runs locally without `--locked`; restore `Cargo.lock` (or `git checkout -- Cargo.lock` if dependencies didn't change) before committing.
- **Commit Provenance**: Stage only explicitly modified paths, write `Summary:` + `Verification:` in the commit body, and end with `Agent-Harness: <harness>` and `Scope: umbra`.
