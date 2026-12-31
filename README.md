<p align="center">
  <img src="docs/images/hushroom.png" width="200" height="200" alt="Hushroom logo: a glowing mushroom house with a keyhole door, its cap shaped like a speech balloon">
</p>

<h1 align="center">Hushroom</h1>

<p align="center">
  <b>by <a href="https://hivetalk.org">HiveTalk</a></b>
</p>

<p align="center">
  <a href="#build-from-source"><img src="https://img.shields.io/badge/macOS%20%7C%20Linux%20%7C%20Windows-0078D4" alt="macOS, Linux, and Windows"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-GPL--3.0--or--later-blue" alt="License: GPL 3.0 or later"></a>
</p>

<p align="center">
  <b>Native GPUI desktop messenger for sovereign Cordn MLS messaging, coordinators, and E2EE LiveKit calls.</b><br>
  Pure Rust UI rendered with <a href="https://www.gpui.rs/">GPUI</a> and vendored <code>anthos-kit</code> &mdash; zero browser engine, instant startup, native desktop performance across macOS, Linux, and Windows.
</p>

---

## Highlights

- **Sovereign Group & DM Messaging (`crates/hushroom-cordn`)**: Native Cordn MLS (`RFC 9420`, cipher suite `0x0001`), ContextVM (`25910` / `NIP-59` gift wraps), Staircase `NIP-78` synced channel folders and categories, and **Blossom** (`BUD-01`..`12`) media uploads.
- **Voice, Video & Screen Sharing (`crates/hushroom-core`)**: LiveKit end-to-end encrypted audio/video calls, per-participant volume controls, camera capture, screen/window sharing, and DeepFilterNet / RNNoise audio options.
- **Embedded Room Activities (`anthos-chess`)**: Interactive in-call multiplayer chess synced over `NIP-64` PGN room messages.
- **Fast GPUI + Anthos Kit Interface (`src/ui`)**: 14 built-in palettes (the default is Hushroom, in the logo's colours, with a light twin) plus Anthos Theme Studio presets (light & dark), compact/cozy density modes, responsive collapsible drawer (`< 760px`), Quick Switcher (`Ctrl+K` / `⌘K`), floating Inbox, and native window chrome (including macOS traffic-light integration).

## Architecture

| Crate / Path | Role |
| --- | --- |
| `hushroom` (`src/`) | GPUI + `anthos-kit` desktop client, theme engine, shortcuts, clipboard, tray & notifications |
| `crates/hushroom-core` | Multi-network state machine (`Application`), audio/video shims, noise suppression, media cache |
| `crates/hushroom-cordn` | Pure-Rust Cordn MLS, ContextVM RPC, Coordinator discovery, Blossom media, LiveKit call bridge |
| `crates/chess-core` | Pure-Rust chess rules, FIDE draw detection, NIP-64 PGN, wire protocol, and Alpha-Beta CPU |
| `crates/anthos-chess` | Interactive GPUI chess board, clocks, move list, and room activity UI |
| `vendor/anthos/*` | Vendored `anthos-kit` GPUI component framework crates |

Upstream:
- [`Cordn-msg/cordn`](https://github.com/Cordn-msg/cordn): the Cordn protocol's specification and reference client
- [`zed-industries/zed`](https://github.com/zed-industries/zed) (`gpui`, `gpui_platform`): the UI foundation

## Build from Source

### Prerequisites

- **Rust toolchain**: Pinned in `rust-toolchain.toml` (`edition = "2024"`).
- **All platforms**: `cmake`, `git`, and C/C++ build tools (used by `libwebrtc`, `aws-lc-rs`, and native audio/video shims).

#### macOS (`aarch64-apple-darwin` / `x86_64-apple-darwin`)

```sh
brew install cmake protobuf
cargo build --release --bin hushroom
```

#### Linux (`x86_64-unknown-linux-gnu`)

On Debian / Ubuntu:

```sh
sudo apt-get update
sudo apt-get install -y --no-install-recommends \
  build-essential clang lld cmake pkg-config protobuf-compiler \
  libfontconfig1-dev libfreetype-dev libglib2.0-dev libva-dev libzstd-dev \
  libwayland-dev libx11-dev libx11-xcb-dev libxcb1-dev \
  libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev \
  libxkbcommon-dev libxkbcommon-x11-dev \
  libpulse-dev libasound2-dev libvulkan-dev libvulkan1 \
  libssl-dev libsqlite3-dev libdbus-1-dev
cargo build --release --bin hushroom
```

This is the list CI installs on Ubuntu (`.github/workflows/ci.yml`), which
adds `libstdc++-14-dev` on Ubuntu 24.04 and 24.10.

#### Windows (`x86_64-pc-windows-msvc`)

Install Visual Studio Build Tools (MSVC C++ workload + Windows 10/11 SDK) and LLVM (`clang-cl` + `llvm-rc` in `PATH`):

```powershell
cargo build --release --bin hushroom
```

> `.cargo/config.toml` automatically sets `-C target-feature=+crt-static` on `x86_64-pc-windows-msvc` to match `libwebrtc`'s static CRT linkage.

### Quick Run & Preview

```sh
# Launch UI preview without signing in
cargo run --bin hushroom -- --preview

# Launch the default desktop client
cargo run --bin hushroom
```

### Fedora RPM

To build and install an x86_64 Fedora package locally, use Docker or Podman:

```sh
scripts/build-rpm
sudo dnf install ./target/dist/rpm/hushroom-*.x86_64.rpm
```

See [Fedora RPM](docs/packaging.md#fedora-rpm) to choose Fedora 41, 42 or 43,
or to build directly on Fedora without a container.

### Tests

```sh
cargo test -p hushroom-core -p hushroom-cordn -p chess-core
cargo test --bin hushroom
```

`scripts/check --fast` runs the whole gate: formatting and Clippy for
Hushroom's own code, the docs' links, every test, a build and a smoke run.
See [Building](docs/building.md#checks).

## Documentation

- [Contributing](CONTRIBUTING.md)
- [Development](docs/development.md)
- [Architecture](docs/architecture.md)
- [Building](docs/building.md)
- [Cordn coverage](docs/cordn-coverage.md): what Hushroom has of the protocol
- [Open work](docs/open-work.md): what is outstanding

## License

Hushroom by [HiveTalk](https://hivetalk.org) is free software licensed under the [GNU General Public License v3.0 or later](LICENSE) (`GPL-3.0-or-later`). It is a fork of [Umbra](https://github.com/mycelium-apps/umbra); Umbra evolved from Yapfast onto GPUI + `anthos-kit` and Cordn MLS. The history of both is kept in this repository.
