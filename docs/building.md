# Native builds

What Hushroom is built with, the checks a change has to pass, and how the
releases are made. [Development](development.md) is the short way in.

Rewritten on 2026-12-06 from what the workflows in `.github/workflows/` do
and what was run on macOS; the checks and the releases were gone through
again on 2026-12-08, after 0.0.7 was made this way. The sections on Nix and on the older Windows
scripts say what is there and that it has not been run since Hushroom moved
to GPUI.

## What a build needs

- **The compiler** `rust-toolchain.toml` pins, with `clippy` and `rustfmt`.
  The workflows name the same version; change them together.
- **`cmake`, a C and C++ compiler and `protoc`**, for LiveKit's WebRTC
  bindings, `aws-lc` and the audio code. The first build downloads LiveKit's
  prebuilt `libwebrtc` for the target.
- **macOS:** the Xcode Command Line Tools are enough. GPUI compiles its Metal
  shaders when it starts, so Xcode itself is not needed. `brew install cmake
  protobuf`.
- **Linux:** the packages the "Install Linux dependencies" step of
  `.github/workflows/ci.yml` installs on Ubuntu. That list is the one that
  is tested, and the README repeats it.
- **Windows:** Visual Studio's C++ build tools with a Windows SDK, and LLVM
  on `PATH`. `.cargo/config.toml` links the C runtime statically on
  `x86_64-pc-windows-msvc`, as LiveKit's `libwebrtc` is built. Keep that
  file as it is: one replaced to set a shared `target-dir` loses the flag,
  and the Windows build with it.

Builds use `--locked`: `Cargo.lock` is committed whole and a change of
dependencies commits it too.

### Profiles

| Profile | For | Where it lands |
| --- | --- | --- |
| `--release` | CI and what people download: optimised, stripped | `target/release/` |
| `--profile fast` | Local work: as release, with symbols and incremental builds | `target/fast/` |
| `--profile measure` | Profiling and measuring memory: the same settings as `fast`, in a folder of its own | `target/measure/` |

The default features, `desktop` and `cordn`, are the only combination that
is built and tested.

## Shells

Nothing here needs Nix. The repository still carries the Nix files of the
client Hushroom came from, and they have not been brought along:

- `nix develop path:./nix` is a development shell with the Linux libraries,
  set up for the earlier client's renderer as well. Whether Hushroom builds
  in it has not been tried since the move to GPUI.
- `flake.nix`, `nix/package.nix` and `nix/appimage.nix` build a package
  named `yapfast` with features that no longer exist. They do not build.
  See [open work](open-work.md#leftovers-found-and-not-fixed).

`scripts/check` and `scripts/warm-worktree` enter that shell by themselves
when `nix` is installed, so on a machine with Nix they depend on it working.

## Checks

`scripts/check --fast` is the gate before the last commit of a change. It
runs every step and exits non-zero if any failed, printing `=== step` and
`rc=N` for each and keeping the full output under `target/check/`:

1. `scripts/check-secrets`: no file that git tracks or has staged holds a
   secret signing key or is named like one. The keys that sign releases are
   kept outside the repository ([packaging](packaging.md#signing-releases)).
2. `scripts/check-format`: rustfmt on Hushroom's own Rust, which is the
   Cordn crate and the files that script lists. The code shared with Yapfast
   (`src/`, most of `crates/hushroom-core`, `vendor/`) is left as Yapfast has
   it, so that its changes still apply. `cargo fmt --all` is therefore not
   the check, and would rewrite files that are meant to stay as they are.
3. `scripts/check-doc-links`: every Markdown link to a file or a heading in
   `README.md`, `AGENTS.md`, `CONTRIBUTING.md` and `docs/` resolves.
4. Clippy on the Cordn crate, with warnings refused.
5. The tests of the whole workspace.
6. A build of the whole workspace.
7. `hushroom --smoke-test`, on the binary that build made.

Without `--fast` it builds the `dev` profile, which nothing else uses.

CI (`.github/workflows/ci.yml`) runs steps 1 to 4 in its `lint` job, builds
a release and runs the two test suites on Linux, macOS and Windows, and in
its `interop` job runs Hushroom against the reference Cordn client at a
pinned commit. `.github/workflows/audit.yml` checks the dependencies against
the RustSec advisories and `deny.toml`, when they change and once a week.

`git config core.hooksPath .githooks` turns on a pre-commit hook that runs
`scripts/check-secrets` and `scripts/check-format` and nothing else, so
commits stay quick.

A new worktree starts with an empty `target/` and its first build compiles
every dependency. `scripts/warm-worktree` copies the main checkout's build
into it as reflinks; it needs a filesystem that has them, such as btrfs, and
Nix, and has not been run since the move to GPUI.

## Releases

Releases are built by GitHub, not on anybody's machine.
`.github/workflows/release.yml` runs when a tag `vX.Y.Z` is pushed, or by
hand with a tag: it builds `--release` on Linux, macOS and Windows with the
same steps as CI, packs a `tar.gz` and an AppImage, a `Hushroom.app` archive,
and a ZIP with an Inno Setup installer, writes `SHA256SUMS.txt`, signs it and
publishes the GitHub release. `.github/workflows/nightly.yml` does the same
for a pre-release when it is started by hand.

The version in `Cargo.toml` is set from the tag while the release builds.
Keep the committed one at the latest release, so a build from a checkout
says which release it follows.

To make release `X.Y.Z`:

1. Set the version in four places: `Cargo.toml`, the `hushroom` package in
   `Cargo.lock`, `pkgver` in `packaging/arch/PKGBUILD`, and a new
   `<release version="X.Y.Z" date="…"/>` line at the top of the releases in
   `packaging/linux/org.hivetalk.Hushroom.metainfo.xml`.
   `scripts/set-version X.Y.Z` does all four with GNU `sed`; on macOS, whose
   `sed` takes other arguments, they are edited by hand.
2. Write what changed in `docs/releases/vX.Y.Z.md`. The workflow puts it at
   the top of the release's page, above how to install each file, and the
   About page of an installed copy shows it when it offers the update.
   `python3 scripts/release_notes.py --tag vX.Y.Z --signed` prints the page
   as it will be.
3. Commit, push, and wait for CI and the audit to pass on that commit.
4. Tag that commit `vX.Y.Z` and push the tag. The workflow does the rest,
   and its publish job, which signs, runs in the repository's `release`
   environment.
5. Check what was published: that `SHA256SUMS.txt.minisig` verifies against
   `packaging/keys/stable.pub`, that a downloaded file matches its line in
   `SHA256SUMS.txt`, and that the app in it says the new version
   (`--version`) and passes `--smoke-test`.

[Packaging](packaging.md) says what each file of a release is, how the
sums are signed and how an installed copy updates itself. The signing keys
are Hushroom's own since 2026-12-06.

## Windows

CI builds and tests on `windows-latest` with nothing beyond the list above:
`cargo build --locked --release --target x86_64-pc-windows-msvc --bin
hushroom`. That is the supported way.

`scripts/build-windows`, `scripts/package-windows.py`,
`scripts/prepare-windows-skia.py` and `nix develop path:./nix#windows` are
the earlier client's cross-build from Linux. They ask for features and a
package name that no longer exist and stop at once. The
[Windows page](windows-beta.md) says what Hushroom does on Windows and how
little of it has been seen there.

A binary built on your own machine names its folders in its panic messages
and debug paths. `scripts/release-env TARGET`, sourced before a build, maps
them away. The release workflows do not use it: what they publish names the
runner's folders.

## Logs

Hushroom logs its own events at info level and above to `hushroom.log` in
the data folder, on every system, so an app started from the Dock or a
launcher leaves something to read and a panic is written down. The same
lines go to standard error when there is one. The file is the owner's alone
on macOS and Linux, each start adds to it, and a start that finds it past
4 MiB empties it first. The commands that open no window (`--version`,
`--smoke-test` and the like) write no file. Dependencies' logs are off on
purpose, because they can
hold tokens or message text, and `RUST_LOG` is ignored; only their errors
are kept. `HUSHROOM_LOG=debug` turns on Hushroom's own debug lines
(`YAPFAST_LOG` still works), in `crates/hushroom-core/src/logging.rs`. Typed
text never enters the log. New log lines use fixed event names and safe
fields, not raw protocol answers or a library's `Debug` output.
