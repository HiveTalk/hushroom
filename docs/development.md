# Development

> **Partly stale:** written for the earlier client. The sections on Matrix, Discord and
> the Slint renderer were removed; what remains has not been re-checked against the GPUI
> client. See [architecture](architecture.md) for how Hushroom is built now.

How to build Hushroom, try it, and test it locally. [Building](building.md)
covers the toolchain, Cargo features and packaging in depth; the
[architecture](architecture.md) shows how the code fits together.

## The development shell

On NixOS, or anywhere with Nix, enter the pinned environment from the project
folder:

```sh
nix develop path:./nix
cargo run --locked
```

`path:./nix` also works before files are tracked and keeps Cargo output out of
the Nix source snapshot. Run the `cargo` commands below inside the shell;
[the shells](building.md#shells) says what each one provides. Local work
builds with `--profile fast`.

```sh
scripts/check --fast
cargo build --locked --release
```

`scripts/check` enters the Nix shell itself when Nix is installed; [building](building.md#checks)
lists what it covers.

## Try the UI without an account

```sh
nix develop path:./nix --command cargo run --locked -- --preview
```

Use the upper-left DM button for direct messages. Server buttons sit below it;
the sidebar shows only the selected server's channels. Filter that list, and
send local preview messages with Enter or the Send button. Preview messages
disappear when you leave the preview. "Back to sign in" opens real Matrix
sign-in. Normal launch restores your saved session. Use `--data-dir PATH` for
a separate test session. Passwords and recovery keys are entered in masked
native fields.

Closing the window leaves Hushroom running in the system tray, with any call,
where its icon opens it again or quits; without a tray it quits Hushroom
([the tray](tray.md)). For Hushroom's icon on its window and in the launcher,
run `scripts/install-desktop-entry` once after a release build
([the app icon](packaging.md#the-app-icon)).


## Windows

Build the Windows packages from this Linux checkout:

```sh
nix develop path:./nix#windows --command scripts/build-windows        # Discord release
nix develop path:./nix#windows --command scripts/build-windows full   # full preview
```

The ZIP and an installer appear in `target/dist/discord` or
`target/dist/full`. The full preview's sign-in screen defaults to
`https://matrix.org`. See the [Windows guide](windows-beta.md) for
two-machine checks, and [building](building.md#windows) for the options and
native Windows prerequisites.
