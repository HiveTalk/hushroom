# Umbra

Umbra is a GPUI desktop chat client descended from Yapfast. The interface is
Rust — GPUI (a pinned zed revision) plus `anthos-kit` — not Slint; there are
no `.slint` files. `docs/architecture.md` describes how a UI change flows
through the code.

## Building

- `cargo build --bin umbra` builds the desktop app with the default features
  (`desktop` + `staircase`). Use `--profile fast` for local work and
  `--profile measure` (not `fast`) for measurements and profiling.
- `rust-toolchain.toml` pins Rust 1.98.1: the pinned GPUI revision needs it.
- Optional networks are cargo features: `--features discord`,
  `--features matrix`. `--no-default-features --features <networks>` builds
  the headless backend (`umbra session …` is Matrix-only).
- macOS builds with Command Line Tools alone — GPUI compiles shaders at
  runtime (`runtime_shaders`), no Xcode Metal toolchain needed.
- Linux needs the `-dev` packages in the release workflow's "Install Linux
  dependencies" step (wayland/x11, glib, fontconfig, libva, pulseaudio…).
- `umbra --smoke-test` checks the linked stack without a window;
  `umbra --preview` opens sample conversations with no network;
  `umbra session login|status|recover|logout` manages the Matrix session.
- Run `scripts/check --fast` once before the last commit of a piece of work,
  not before each commit; `--matrix` adds the Matrix feature combinations.
  In a new worktree, `scripts/warm-worktree` first copies the main
  checkout's build.

## Tests

- `cargo test -p umbra-core` covers the application model and backends;
  `cargo test --workspace` runs everything.
- Discord service tests: `scripts/test-fake-discord [FILTER]` runs
  `crates/umbra-discord`'s fake-server tests and umbra-core's ignored
  `discord_text`/`discord_voice` tests against `testing/fake_discord.ts`.
- Matrix and LiveKit: `scripts/test-stack up` (Docker).

## Conventions

- Logging: `UMBRA_LOG=debug` turns on Umbra's own diagnostics
  (`YAPFAST_LOG` still accepted); `RUST_LOG` is ignored and dependency logs
  stay off — they can carry tokens or message content. Typed text never
  enters the log.
- Docs describe how things work now; history and measurements go in the
  commit message. A change in behaviour updates its doc in the same commit.
  `scripts/check-doc-links` verifies doc links.
- Memory is a product goal. Keep every change lean without being asked, and
  check the code it runs through as well: share data held in two places
  (`Arc`, a borrow), make work that runs on every event or frame touch only
  what changed, and stream data to a file or socket as it's made. Fix a
  needless copy you find on that path, or report it. Targets, and how to
  measure: `docs/measurements/README.md`. A commit that saves memory gives
  the numbers it measured.
- Discord's API, as its own apps use it: https://docs.discord.food. Look up
  an endpoint, payload or gateway event there before adding or changing one,
  and give the fake the same shape. How Umbra does each Discord feature,
  one doc per area: `docs/discord/`; adding a feature, layer by layer:
  `docs/discord/adding-a-feature.md`.
- Start new branches from `origin/main` after `git fetch`.
