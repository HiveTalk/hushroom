# Windows

What Hushroom does on Windows that it does not do elsewhere, and how much of
it anyone has seen.

Written again on 2026-12-08 from the code and the release workflow. CI
builds Hushroom on Windows and runs its tests there for every push, and each
release carries an installer and a ZIP. **Nobody working on Hushroom has
started either on a Windows PC.** [One person outside the
project](#what-one-user-reports) has used Hushroom on Windows since 0.0.7
and reports no problems. Beyond what they report, everything below is what
the code does, and [what nobody has checked](#what-nobody-has-checked) is
most of it. This page used to walk through the earlier client's cross-build from
Linux and its tests under Wine; what became of those is
[at the end](#what-this-page-used-to-describe).

Hushroom is built for Intel and AMD PCs running 64-bit Windows 10 or 11.

## Installing

A release has two files for Windows
([packaging](packaging.md#what-a-release-holds)):

- **`Hushroom-VERSION-windows-x64-setup.exe`**, the installer. It needs no
  administrator rights: it installs for the current user into
  `%LOCALAPPDATA%\Programs\Hushroom`, adds Hushroom to the Start menu and,
  if asked, the desktop, and starts Hushroom when the person signs in to
  Windows unless they untick that. Uninstalling, from Settings, Apps,
  removes the program, the sign-in entry and what the installer registered,
  and keeps the data folder.
- **`Hushroom-VERSION-windows-x64.zip`**, which holds `hushroom.exe` and the
  licence. Extract it and run `hushroom.exe` from any folder. A copy from
  the ZIP does not update itself.

Neither is signed, so SmartScreen warns before either runs. Nothing else
has to be installed: the program links the C runtime statically.

The account, its messages and the settings are kept in the data folder,
which the `directories` crate puts at `%LOCALAPPDATA%\hivetalk\Hushroom\data`
(`user_directory` in `crates/hushroom-core/src/lib.rs`), or in the folder
`--data-dir` names. `hushroom.log` is there too: it grows across starts and
starts over past 4 MiB. Started from a console, Hushroom writes its log
lines there as well.

## The account's key

The key that seals the account's folder is itself sealed with a device key
kept in Windows Credential Manager, as a generic credential named "Hushroom
storage key" (`src/keychain.rs`). How that works, and what happens when the
credential is missing, is in
[architecture](architecture.md#where-things-live). Releases have sealed the
key this way since 0.0.6, so the one user's restarts and update without
trouble suggest that the key is stored and read again; nobody has looked in
Credential Manager. A fault there keeps a person out of their account
([open work](open-work.md#the-account-key-and-the-keychain)).

## Updating

A copy the installer put in place updates itself from Settings, About: it
downloads the next release's installer, checks it against the release's
signed sums, quits, runs the installer silently and starts again
([packaging](packaging.md#updating-itself)). One user has updated this way
and reports it working; nobody working on Hushroom has seen it.

## Notifications

Desktop notifications are WinRT toasts, shown from a thread of their own
(`src/notify.rs`). Windows shows a toast only from an app ID it knows, so
each start registers `org.hivetalk.Hushroom` under
`HKCU\Software\Classes\AppUserModelId`, with Hushroom's name and the
256-pixel picture from its icon, written to `notifications\icon.png` in the
data folder; uninstalling removes the key. Each toast's author picture goes
in `notifications\0.png` to `19.png`, in turn. Toasts are silent, since
Hushroom plays its own sounds.

Clicking a toast while Hushroom runs opens its conversation, for the last
20 shown. Hushroom registers no COM activator, so a toast clicked after it
quit does not start it.

## The tray, starting at sign-in, links and keybinds

- The notification-area icon, what a second start does, the sign-in entry
  and `hushroom:` links are in [the tray](tray.md). On Windows the icon is
  `Shell_NotifyIconW` on a hidden window, the sign-in entry is a value in
  the current user's `Run` key, and a second start finds the first through
  a named event.
- Keybinds are heard in other apps through a low-level keyboard hook
  ([keybinds](keybinds.md#hearing-keys-in-other-apps)).

## Cameras, sound and screens

Cameras film through libwebrtc's DirectShow capture
(`crates/hushroom-core/src/camera.rs` and `native/camera.cc`). Hushroom's
own sound outside calls goes through WASAPI in shared mode
([architecture](architecture.md#how-a-ui-change-flows-through-the-code)).

## Building

On a Windows PC, with Visual Studio's C++ build tools, a Windows SDK and
LLVM on `PATH`:

```powershell
cargo build --locked --release --bin hushroom
```

That is what CI and the releases run ([building](building.md#windows)).

## What one user reports

One person outside the project has used Hushroom on Windows since 0.0.7.
As of 2026-12-15 they have installed it with the installer, updated it
with **Update and Restart**, and restarted it, and report no problems so
far. Nobody working on Hushroom has seen their PC, and which releases they
updated between is not recorded.

## What nobody has checked

On a real Windows PC, nobody working on Hushroom has looked at any of
this. The [one user's report](#what-one-user-reports) covers installing,
updating and restarting in everyday use:

- what SmartScreen shows, and that uninstalling is clean;
- the "Hushroom storage key" credential itself, and what a start does when
  it is missing;
- a toast's name, icon and picture, a click bringing the window forward,
  Focus assist and Do Not Disturb, and Hushroom in Settings, System,
  Notifications;
- the tray icon at each display scaling, its dot, its menu, and its coming
  back after Explorer restarts;
- the sign-in entry, in Task Manager's Startup apps and after signing out
  and in;
- keybinds in another app, and keys that a game run as administrator keeps
  from the hook;
- a real camera, one in use by another app, the camera privacy setting
  turned off, and a laptop camera that only Media Foundation lists;
- calls, screen sharing and sound devices;
- text entry, selection, copy and paste, dragging and resizing the window,
  two monitors at different scales, and a window that was on a monitor
  since unplugged.

## What this page used to describe

All of it was the earlier client's and none of it applies:

- **Two flavours** of the package, one for Discord and one with Matrix.
  Hushroom has one.
- **The renderers.** `--renderer gpu|software` is still read from the
  command line and nothing uses it: GPUI draws the window and has no such
  choice here. The `gpu_rendering` line in `layout.json` is likewise read
  and not acted on.
- **Keeping the window alive while it is dragged**, and **putting the
  window back where it was**, which were code for the earlier window
  (`src/ui/move_loop.rs`, `src/ui/placement.rs`). Both files are gone.
  Hushroom opens centred at its default size
  ([the tray](tray.md#the-windows-size-and-place)).
- **The cross-build from Linux and the tests under Wine**
  (`scripts/build-windows`, `scripts/package-windows.py`,
  `scripts/prepare-windows-skia.py`, `scripts/release-env`,
  `scripts/ui-session`, `nix develop path:./nix#windows`). The files are
  still in the repository; they ask for features and a package that no
  longer exist and stop at once
  ([open work](open-work.md#leftovers-found-and-not-fixed)).
