# Native builds

> **Partly stale:** written for the earlier client. The sections on Matrix, Discord and
> the Slint renderer were removed; what remains has not been re-checked against the GPUI
> client. See [architecture](architecture.md) for how Hushroom is built now.

## Shells

Three Nix shells cover the work:

- `nix develop path:./nix` is the development shell. Run every `cargo` command
  in it, as `nix develop path:./nix --command cargo ...`. It also provides
  `bun` for the fake Discord.
- `nix-shell --impure testing/display/shell.nix` adds Weston,
  PulseAudio, the ALSA plugins and FFmpeg to it, for the private display that
  `scripts/ui-session` starts.
- `nix develop path:./nix#windows` cross-builds for Windows; see the
  [Windows beta guide](windows-beta.md).

The repository's own `flake.nix` builds no shell, only the package that
`nix profile add github:yapfast/yapfast#yapfast` installs: the Discord-only
release build, from `nix/package.nix`. It shares libwebrtc, Skia and the
system libraries with the development shell through `nix/native.nix`, and pins
the same nixpkgs in its own `flake.lock`. `nix build` puts it in `result`.
It also builds the AppDir that the [AppImage](packaging.md#linux-appimage) is packed from.
`nix/package.nix` holds one hash per Git dependency's repository and commit,
in `outputHashes`. Moving a Git dependency to another commit needs a new
hash there; a `nix build` with the old one prints it.

## Checks

`scripts/check` enters the development shell itself when Nix is installed, and
uses the tools already installed otherwise. `scripts/check --fast`
builds with the `fast` profile, as local work does. It runs, in order:
`scripts/check-format`, which holds Hushroom's own Rust to rustfmt (the
Cordn crate and the files that script lists; the code shared with Yapfast is
left as Yapfast has it); `scripts/check-doc-links`, which fails on a Markdown
link to a missing file or heading; Clippy on the Cordn crate with warnings
denied; the tests for the whole workspace; a build; and the desktop smoke
test, which runs `target/<profile>/hushroom` from that build. Each step prints `=== step` and `rc=N` when it ends,
with Rust's errors when it fails, and keeps its full log under `target/check/`.
The script runs every step and exits non-zero if any failed.

A new worktree starts with an empty `target/`, and its first check compiles
every dependency. `scripts/warm-worktree`, run inside it
before the first build, copies the main checkout's `target/fast/` and
`target/check-combinations/` as reflinks, which share disk space with the
originals, and cleans the crates whose sources are in the repository, so those
build from the worktree's own files. The first check then takes about 3.5
minutes. Reflinks need a filesystem such as btrfs.

After a change under `vendor/ffmpeg-src` or `vendor/x264-src`, each check
step compiles it again; Clippy alone takes about 4 minutes. Run Clippy on the
changed crate first, `cargo clippy --profile fast -p <crate> --all-targets --
-D warnings`, to catch lints in seconds before `scripts/check`.

`git config core.hooksPath .githooks` turns on the pre-commit hook, which
checks formatting only, so commits stay quick.

## Seeing the app

`scripts/ui-session` runs Hushroom on a private Weston display, for screenshots and
checks by hand, without touching the desktop or a real account:

```sh
scripts/ui-session start      # the preview; --discord for the fake Discord
scripts/ui-session do 'click 40 100' 'type hello' 'key enter' 'shot sent'
scripts/ui-session relaunch   # rebuild and restart Hushroom on the same display
scripts/ui-session stop
```


For UI work, `start --live` builds with the `live-preview` feature. Slint then
generates a wrapper around its interpreter instead of compiled code: the window
loads `ui/*.slint` at startup and reloads them under a second after each save,
keeping its state. An edit that took a two-minute rebuild of
`crates/yapfast-ui` shows without one. Slint's watcher misses a save that
renames a new file over the old one, as `sed -i`, Claude's Edit tool and some
editors' atomic saves do; `touch` the file after such a save. Rust
changes, and properties or callbacks that Rust code starts using, still need
`relaunch`. The interpreter is slower and bigger than compiled code, so
measurements and footage of motion come from a normal build.

For demo footage, the session records its display at 60 frames a second:

```sh
scripts/ui-session start --discord --size 1920x1080 --zoom 1.2 --cursor 32
scripts/ui-session do 'record start tour' 'glide 400 600' 'click 170 264 glide' \
  'glide 1000 500' 'scroll -1200 1.5' 'sleep 1' 'record stop'
```

`testing/record_host.rs` takes the frames through Weston's capture protocol
and ffmpeg encodes them to `.local/ui-session/videos/tour.mp4`, which later
starts keep. `--zoom` opens Hushroom at that zoom level, `--cursor` shows the
pointer, `glide` and `click … glide` move it as a hand would, and `scroll
PIXELS SECONDS` scrolls smoothly. Weston's headless display repaints about
58.5 times a second at most, so about one frame in 40 repeats the one
before.

## Windows

The Linux cross-build and portable ZIP route is documented in the
[Windows beta guide](windows-beta.md). It supplies the matching Windows WebRTC
archive and checksum-pinned Skia source through the Windows Nix shell.
`scripts/build-windows` prepares and caches a static-runtime Skia build before
compiling Hushroom. The executable uses static CRT linkage to match LiveKit.
`scripts/build-windows [discord|full] [options]` builds the Discord-only release,
the default, or the full preview with Matrix, and passes the options to
`scripts/package-windows.py`, such as `--no-installer`.
`scripts/package-windows.py`, which `scripts/build-windows` runs, makes the
flavour's portable ZIP and compiles the installer, `packaging/windows/yapfast.iss`, with
Inno Setup 7.1.0 under Wine. The first run downloads Inno Setup's installer,
pinned by SHA-256, and installs it into its own Wine prefix in
`.local/windows/inno-setup`, under `xvfb-run`, since it opens windows even
when silent. `--no-installer` makes only the ZIP.

Binaries people download name no folder of the machine that built them.
Rust embeds source paths for panic messages, and C's `__FILE__` reaches
AWS-LC's errors and asserts, so a plain build names its builder's home folder
thousands of times, through `~/.cargo`. `scripts/release-env TARGET`, sourced
before `cargo build --target TARGET`, maps the home folder, Cargo's folder and
the repository to `/home`, `/cargo` and `/yapfast` with `--remap-path-prefix`
and Clang's `-ffile-prefix-map`. On Windows it takes `cargo xwin env`'s
environment and adds the C flags to it, since `cargo xwin build` sets the
`CFLAGS_<target>` the `cc` crate reads first; `scripts/build-windows` uses it.
It also gives bindgen the real target: thorvg-sys's build script passes
`--target=x86_64-none-elf` on every cross build, which can't read the MSVC
headers.
`scripts/package-windows.py` refuses an executable holding the home folder's
path in UTF-8 or UTF-16. A Linux build from the dev shell needs the same, and
its linker also writes a RUNPATH of `$PWD/outputs/out/lib` and Nix store
folders into the binary; the [AppImage](packaging.md#linux-appimage) avoids both by
building in the Nix sandbox.

The supported and packaged build route remains the Linux MSVC cross-build.
A native Windows build is for development only: it names this machine's folders
and must not be shipped. It needs Rust 1.97.1, Visual Studio C++ tools and the
Windows 10/11 SDK, LLVM with `clang-cl`, `llvm-rc` and `libclang` on `PATH`
(the SDK's `rc.exe` can replace `llvm-rc`), and NASM on `PATH`. bindgen, which
`thorvg-sys` runs, finds `libclang` only through `LIBCLANG_PATH`, `llvm-config
--prefix` or `LIBRARY_PATH`, never `PATH`, so set `LIBCLANG_PATH` to LLVM's
`bin` where `llvm-config` is not on `PATH`. `skia-bindings` reads the LLVM
Skia's build needs from `LLVM_HOME`, then `C:\Program Files\LLVM`, `C:\LLVM`
and `%USERPROFILE%\scoop\apps\llvm\current`; the preparation script passes it
the LLVM it found on `PATH`. Skia preparation also needs Python 3 and Ninja;
Ninja comes with Visual Studio, and the script fetches its pinned GN. A network
connection is needed once for the pinned Skia source and libwebrtc archive.
`vendor/ffmpeg-src/build.rs` and `crates/yapfast-core/build.rs` select
`clang-cl` for MSVC targets only when `CC`/`CXX` are unset, because FFmpeg's x86
assembly and the camera shim's Clang warning flags need it; an explicitly
selected compiler wins.

Prepare a static-CRT Skia archive from the pinned source and seven
checksum-pinned externals; it is cached in `.local/windows/skia/` and takes
about 20–40 minutes once. rust-skia's Windows archive is not interchangeable:
it uses the dynamic CRT and different features, and its JPEG table conflicts
with libwebrtc's bundled libjpeg-turbo. Set `SKIA_BINARIES_URL` in the
PowerShell environment to the prepared archive (`--print-env` prints the
assignments); do not put it in the repository's `.cargo/config.toml`, where a
conflict with a user-level Cargo config would prevent Cargo from starting.

```powershell
python scripts/prepare-windows-skia.py
python scripts/prepare-windows-skia.py --print-env
cargo build --release
```

Or prepare Skia and build in one step with
`python scripts/prepare-windows-skia.py --build`, which sets the archive URL
and nothing else: the build that follows sees the environment the script ran
in, so `clang-cl`, `llvm-rc` and `LIBCLANG_PATH` have to be set here too, as
for a plain `cargo build --release`. The downloadable package
needs none of these tools to run.

Before accepting the Windows build, check text entry, selection, copy/paste,
keyboard focus, navigation, both renderers, resizing, normal close, and reopen
on the tester's actual GPU.

## Logs

Hushroom logs only its own operational events at info level and above. Dependency
logs are disabled on purpose, because they can expose authentication data or
message content. Hushroom ignores `RUST_LOG`; `YAPFAST_LOG=debug` turns on Hushroom's own
debug logs (`crates/yapfast-core/src/logging.rs`).
Typed text never enters the log. Future errors must use fixed event
names and safe classifications rather than raw protocol responses or SDK Debug
output.
