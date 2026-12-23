# Development

How to build Hushroom, try it, and test it on your own machine.
[Building](building.md) has the checks, the build profiles and how the
releases are made; [architecture](architecture.md) shows how the code fits
together.

Checked on macOS on 2026-12-06, and again on 2026-12-08. Linux and Windows are built and tested by CI
for every push, with the commands in `.github/workflows/ci.yml`; nobody has
followed this page by hand on either.

## Build and run

The [README](../README.md#build-from-source) lists what each system needs
installed. `rust-toolchain.toml` pins the compiler, and `rustup` fetches it
on the first build. Then, from the repository's folder:

```sh
cargo build --profile fast --bin hushroom
target/fast/hushroom
```

`--profile fast` is the one for local work: optimised, with incremental
builds. The first build compiles every dependency, GPUI and LiveKit's WebRTC
bindings among them, and takes a long while; later ones compile what
changed. `cargo build --release --bin hushroom` is what CI and the releases
build.

A build from a checkout keeps the account's key as a plain file in the data
folder. A release seals it with a key the system keychain holds; see
"Where things live" in [architecture](architecture.md#where-things-live) and
`HUSHROOM_KEYCHAIN` in [AGENTS.md](../AGENTS.md). It also does not look
for a newer release when it starts, as a release does, unless **Check for
Updates on Launch** is turned on in Settings, About: it would never be
offered one ([packaging](packaging.md#newer-releases)).

## Try it without an account

```sh
target/fast/hushroom --preview
```

The preview shows sample conversations and signs in to nothing. What is
typed there is gone when it closes. Some things have no sample to work on:
searching every conversation, for one, needs an account's stored messages.

Other ways to start it:

| Argument | What it does |
| --- | --- |
| `--data-dir PATH` | Keeps the accounts and settings in `PATH`, not the usual folder: more identities for testing, apart from your own. It goes with `--preview` too |
| `--smoke-test` | Checks that the build's parts are linked and exits, opening no window |
| `--audio-devices` | Lists the microphones, speakers and cameras it finds, recording nothing |
| `--version` | Says which version it is, whether a release, a nightly or a development build, and its commit |

`hushroom --help` lists them all.

Without `--data-dir` the folder is the system's place for an app's local
data, named for Hushroom (`user_directory` in
`crates/hushroom-core/src/lib.rs`; on macOS it is
`~/Library/Application Support/org.hivetalk.Hushroom`). Hushroom reads no other app's folder:
an account kept by Umbra comes over as a backup file, exported there and
restored on Hushroom's sign-in screen.

One data folder holds every identity signed in on it: the sign-in screen
resumes the last one used or lists them all, and the sidebar or Settings
switches between them without signing out. Windows of one install share
that folder, so they share its accounts and its `last-account` marker.

Do not run two copies on one account at the same time, a development build
beside the installed app included: each would move the same groups forward
without the other knowing. Use `--data-dir` and another account.

Closing the window quits Hushroom. On Linux and Windows the setting
"Minimize to System Tray on Close" makes the window's own close button
minimise it instead (`src/ui/views/window_bar.rs`); see
[open work](open-work.md#leftovers-found-and-not-fixed) for what that does
not do.

## Test

```sh
cargo test --profile fast -p hushroom-core -p hushroom-cordn -p chess-core
cargo test --profile fast --bin hushroom
scripts/check --fast
```

The first two are the suites CI runs. `scripts/check --fast` is the whole
gate, to run before the last commit of a change:
[building](building.md#checks) says what it covers. The tests that damage
input on purpose, and the ones that run Hushroom against the reference Cordn
client, are described in [AGENTS.md](../AGENTS.md).

`HUSHROOM_LOG=debug` turns on Hushroom's own debug lines; see
[building](building.md#logs).
