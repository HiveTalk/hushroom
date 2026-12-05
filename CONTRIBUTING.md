# Contributing to Hushroom

Bug fixes and features are welcome. Before starting a large change, open an issue describing what you plan to build so work stays coordinated. Small fixes can go straight to a pull request.

## Build & Test

Hushroom is a self-contained Rust 2024 desktop workspace powered by GPUI and vendored `anthos-kit` (`vendor/anthos/*`), with Cordn MLS (`crates/hushroom-cordn`) and LiveKit E2EE calls (`crates/hushroom-core`) enabled by default.

See the [README](README.md#build-from-source) for per-platform system prerequisites (macOS, Linux, and Windows), then build and test directly with Cargo:

```sh
cargo fmt --all -- --check
cargo build --release --bin hushroom
cargo test -p hushroom-core -p hushroom-cordn -p chess-core
cargo test --bin hushroom
```

You can preview the desktop UI without signing in:

```sh
cargo run --bin hushroom -- --preview
```

Agent guidelines and local build notes live in [AGENTS.md](AGENTS.md).

## Memory & Performance

Keep memory and per-frame work lean:
- Share large immutable data (`Arc` or borrows) rather than cloning on UI frames.
- Only trigger downloads or heavy media decoding from explicit user actions or enabled preferences.
- Keep heavy work off the GPUI UI thread via `hushroom_core::runtime::BackgroundRuntime`.

## Pull Requests

- Base every pull request on `origin/main` and keep it focused on one feature or fix.
- Write commit subjects as Conventional Commits (for example, `feat(ui): ...` or `fix(cordn): ...`), with a concise summary and verification output in the commit body.
- List the exact test/build commands you ran and which OSes you verified on; attach screenshots for UI changes.
- Any contribution is licensed under the [GNU General Public License v3.0 or later](LICENSE).

## Reporting a Bug

Include the Hushroom version or commit, your OS and GPU/graphics driver (especially for voice/video or rendering issues), reproduction steps, and any relevant `hushroom.log` output.
