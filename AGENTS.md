# Hushroom Desktop Agent Instructions (`AGENTS.md`)

**Hushroom** is a native GPUI desktop client consuming vendored `anthos-kit` (`vendor/anthos/*`, imported as `kit`), `chess-core` (`crates/chess-core`), and `anthos-chess` (`crates/anthos-chess`) alongside pure-Rust Cordn MLS `0x0001` (`crates/hushroom-cordn`), LiveKit E2EE calls, and Blossom `BUD-01..12`. There is no Slint UI or `.slint` files; see [docs/architecture.md](docs/architecture.md) for the workspace architecture and data flow.

## Building & CLI Modes
- **Toolchain**: `rust-toolchain.toml` pins Rust `1.100.0` (matching CI; `gpui`/`gpui_platform` are crates.io `=0.3.0`, not a pinned Zed revision).
- **Default Desktop Build**: `cargo build --bin hushroom` builds with `desktop` + `cordn` features enabled. Use `--profile fast` for local iteration and `--profile measure` (not `fast`) when profiling or measuring memory.
- **macOS Builds**: Builds with Xcode Command Line Tools alone — `gpui_platform` enables `runtime_shaders` so Metal shaders compile at runtime without requiring Xcode's offline Metal toolchain.
- **Utility Flags**: `hushroom --smoke-test` verifies the linked stack without opening a window; `hushroom --preview` launches offline sample conversations without signing in.

## Testing & Check Scripts
- **Targeted Suites**: Run `cargo test -p hushroom-core -p hushroom-cordn -p chess-core` and `cargo test --bin hushroom`.
- **Fuzz Tests**: `crates/hushroom-cordn/tests/fuzz_decoders.rs` and the member-commit test in `mls/group.rs` feed damaged input to the decoders and to a live group under plain `cargo test`; after changing a decoder or message handling, run them long with `HUSHROOM_FUZZ_ITERS=400000 cargo test --profile fast -p hushroom-cordn` (`HUSHROOM_FUZZ_SEED=<n>` picks other cases).
- **Reference Client**: `crates/hushroom-cordn/tests/interop_reference.rs` runs Hushroom against the reference Cordn client and coordinator on a local relay, each side running the group in turn, with files sent both ways and two commits made from one epoch in either order; it does nothing unless `HUSHROOM_CORDN_REFERENCE` names a checkout of `Cordn-msg/cordn` with `pnpm install --frozen-lockfile --ignore-scripts` run in it, and it needs `node` 22.18 or later. CI's `interop` job runs it against the commit pinned in `.github/workflows/ci.yml`; run it locally after changing MLS, the coordinator calls, the message envelope or how media is sealed.
- **Full Check Gate (Linux/macOS)**: Run `scripts/check --fast` before the final commit of a feature; `python scripts/check-doc-links` checks internal Markdown links and headings across `README.md`, `AGENTS.md`, `CONTRIBUTING.md`, and `docs/`.
- **Lint Scope**: CI's `lint` job holds Hushroom's own code to rustfmt (`scripts/check-format`: the Cordn crate and the files it lists) and the Cordn crate to `cargo clippy -p hushroom-cordn --all-targets -- -D warnings`. The code shared with Yapfast (`src/`, most of `hushroom-core`, `vendor/`) is not reformatted, so that Yapfast's changes still apply; add a new file of Hushroom's own there to the list in `scripts/check-format`. `.github/workflows/audit.yml` checks the dependencies against `deny.toml`.

## Conventions (Logging, Privacy & Performance)
- **Logging**: Set `HUSHROOM_LOG=debug` (`YAPFAST_LOG` still accepted for compatibility) to enable Hushroom diagnostics; `RUST_LOG` is ignored so dependency logs stay off and never leak tokens, message content, or typed text.
- **Account Key**: A release seals the account's `master.key` with a key the system keychain holds; a build from a checkout leaves it a plain file unless the folder is already sealed or `HUSHROOM_KEYCHAIN=on` is set (`off` never asks), because macOS asks for the login password whenever an unsigned program other than the one that made the keychain item reads it. Tests install no device key, so stores they make are plain; see "Where things live" in [docs/architecture.md](docs/architecture.md).
- **Memory & Frame Budget**: Share immutable state across layers (`Arc` or borrows), restrict frame/event work to what changed, keep heavy media/network work off the GPUI UI thread, and stream large payloads rather than buffering copies.

## Local Workspace & Provenance Rules
- **Isolated Target Cache**: Always change into this repository root (`cd`, or `Set-Location` in PowerShell) before running `cargo --offline -j 2`. Do **not** repoint `.cargo/config.toml` to a shared `target-dir` — Windows builds require `-C target-feature=+crt-static` for LiveKit `libwebrtc`.
- **Self-Contained Fixtures**: Keep all test fixtures inside `crates/*/tests/fixtures/` so GitHub CI runners never depend on sibling checkouts.
- **Locked `Cargo.lock`**: CI and the release workflows build with `--locked`, so `Cargo.lock` has to be complete as committed (it includes the `[[patch.unused]]` entry Cargo writes for the `calloop` patch, which nothing in the graph uses) and a dependency change has to commit it. If Cargo rewrites it when no dependency changed, restore it (`git checkout -- Cargo.lock`) and say what it changed.
- **Commit Provenance**: Stage only explicitly modified paths, write `Summary:` + `Verification:` in the commit body, and end with `Agent-Harness: <harness>` and `Scope: hushroom`.
