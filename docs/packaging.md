# Packaging and releases

What a release is made of, how the workflows build and sign it, how an
installed copy finds the next one and installs it, and the app's icon.
Building and checking Hushroom for development is in [building](building.md),
with the steps that make a release.

Written again on 2026-12-08 from `.github/workflows/release.yml`,
`.github/workflows/nightly.yml` and the code, after 0.0.7 was published.
The sections on signing and on looking for a newer release were already
Hushroom's own. The rest described the earlier client's releases, which were
built with Nix on one machine; none of that is how Hushroom is released, and
[what is left of it](#left-from-the-earlier-client) is at the end. Of what
0.0.7 published, only the macOS disk image was started by whoever wrote this.

## What a release holds

`release.yml` runs when a tag `vX.Y.Z` is pushed, or by hand with a tag. A
version with a `-` in it is published as a pre-release. Three jobs build
`cargo build --locked --release --bin hushroom` with the default features,
on GitHub's Ubuntu, macOS (Apple silicon) and Windows runners, and a last
job publishes:

| File | What it is |
| --- | --- |
| `Hushroom-VERSION-linux-x86_64.tar.gz` | The program and the licence, in a folder |
| `Hushroom-VERSION-x86_64.AppImage` | The same program as an AppImage |
| `Hushroom-VERSION-macos-arm64.dmg` | `Hushroom.app` beside a link to Applications |
| `Hushroom-VERSION-macos-arm64.tar.gz` | `Hushroom.app` alone; this is the file an installed copy updates from |
| `Hushroom-VERSION-windows-x64-setup.exe` | The installer |
| `Hushroom-VERSION-windows-x64.zip` | `hushroom.exe` and the licence, to run from any folder |
| `SHA256SUMS.txt` | The SHA-256 of each file above |
| `SHA256SUMS.txt.minisig` | The signature of those sums ([Signing releases](#signing-releases)) |

There is no build for Intel Macs or for ARM Linux or Windows, no source
archive beyond the one GitHub attaches to a tag, and no package for a
distribution.

The version in `Cargo.toml` and `Cargo.lock` is set from the tag while the
release builds. The release's page is titled `Hushroom vX.Y.Z`, and its text
is `docs/releases/vX.Y.Z.md`, when there is one, above how to install each
file (`scripts/release_notes.py`) and the list of changes GitHub makes. If
the release is already there, a second run only replaces its files and
leaves its text.

### Linux

The AppImage is put together in the workflow: the program as
`usr/bin/hushroom`, the desktop entry
`packaging/linux/org.hivetalk.Hushroom.desktop`, `packaging/icon.svg`, the
AppStream metainfo `packaging/linux/org.hivetalk.Hushroom.metainfo.xml` and
an `AppRun` that starts the program, packed by `appimagetool`. The
AppImage's own icon, `.DirIcon`, is `packaging/linux/org.hivetalk.Hushroom.png`,
`icon.svg` drawn at 256 pixels: `appimagetool` warns about an SVG there, and
says a future version will refuse to build with one.

- **Nothing is bundled but the program.** It uses the libraries of the
  system it runs on, which have to be at least as new as the runner's:
  `ubuntu-latest`, whatever that is on the day. The earlier client's build
  refused to ask for a glibc newer than 2.39; nothing checks that now, and
  which distributions a release runs on has not been tried.
- **`appimagetool` is fetched as its "continuous" build each time,** with no
  version and no hash to hold it to.
- **The AppImage carries no update information,** so AppImageUpdate and
  managers such as Gear Lever do not find a newer release. Hushroom's own
  update does ([Updating itself](#updating-itself)).

### macOS

The workflow makes `Hushroom.app` by hand: the program, the icon
`packaging/macos/hushroom.icns`, and an `Info.plist` written in the
workflow (the bundle id `org.hivetalk.Hushroom`, macOS 13 or later, the
sentences shown when the microphone and the camera are asked for, and the
`hushroom:` link scheme). It is signed ad hoc (`codesign --sign -`) and not
notarised: macOS asks before it opens the app the first time, and asks for
the login password when a new build first reads the account's key from the
keychain ([architecture](architecture.md#where-things-live)).

### Windows

The installer is `packaging/windows/hushroom.iss`, compiled by Inno Setup 6
on the runner. It needs no administrator rights: it installs for the
current user into `%LOCALAPPDATA%\Programs\Hushroom`, adds Hushroom to the
Start menu and, if asked, the desktop, starts it when the person signs in
unless they untick that ([the tray](tray.md#starting-at-sign-in)), and
registers `hushroom:` links. Uninstalling removes the program, the sign-in
entry and what it registered, and keeps the data folder. Neither the
installer nor the ZIP is signed, so SmartScreen warns before either runs.
More in [Windows](windows-beta.md).

## Nightly releases

`.github/workflows/nightly.yml` is started by hand (Actions, Nightly, Run
workflow); nothing runs it on a schedule. It builds the same files as a
release from the commit it is started on, and publishes them as a
pre-release titled `Hushroom VERSION`, with one sentence naming the commit
as its text.

The version is the next one with the day (UTC) and the workflow's run
number: while the version is `0.0.N` it is `0.0.N+1-nightly.YYYYMMDD.RUN`,
and from `0.1.0` on the next minor version, `X.Y+1.0-nightly.YYYYMMDD.RUN`.
The run number puts two nightlies of one day in order and gives a second
run on one commit a tag of its own. The sums are signed with the nightly
key, in a job that runs outside the `release` environment. A pre-release is
never GitHub's "latest", and an installed stable copy is offered a nightly
only with **Include Pre-Release Nightly Builds** on. No nightly has been
made yet.

## Which build is running

Settings, About shows which build it is in, as the title of its first card
and the line under it, and `hushroom --version` prints the same as one line,
so a report says at once whether it comes from a stable release, a nightly
or a build from a checkout:

```
Hushroom v0.0.7 · Stable · c3637550 · 2026-12-08
```

The channel is Stable, Nightly, Pre-release (a release whose version has
some other prerelease part, such as `0.5.0-rc.1`) or Development build, and
the commit and its day, in UTC, follow. In About, a development build's
title names its commit and not the version of the release it grew from:
`Hushroom 64a51680`. `src/build_info.rs` makes the text.

A build is a release only when its packaging says so. `Cargo.toml` holds a
stable release's version between releases too, so the version alone would
call every build from a checkout a stable release. The two workflows set
`HUSHROOM_RELEASE=1` and `HUSHROOM_COMMIT` for the build, and `build.rs`
passes them on; a plain `cargo build` sets neither, is a development build,
and takes its commit and day from Git. A build outside a repository names no
commit, and a build does not look for edits on top of its commit, so a
development build cannot say it has them.

## Newer releases

Settings' About page says whether a newer release is out. When one is, it
shows what is new in it (see below) and offers **Update and Restart** when
this copy can replace itself and **Download Release** when it cannot,
**View Release**, which opens the release's page in the browser, and
**Skip Version**, which hides that release until a newer one comes. Outside
Settings, a button in Hushroom's own window bar, "Update" with the tag,
opens About; a narrow window and the system's title bar leave it out.

A release looks for a newer one each time it starts, unless a person turned
off Check for Updates on Launch in About. It looks once, not again while it
runs, with one request for the list of releases
(`api.github.com/repos/HiveTalk/hushroom/releases`) that carries only
`Hushroom/VERSION` as its user agent and no account or identifier. A build
from a checkout does not look when it starts unless the switch was turned on,
and `--preview` never does. A look that finds a newer release says so in a
message in the window, once for each release (`announced_update` in
`layout.json`), unless the release was skipped or Settings is open, where
About shows it already. Check for Updates looks once, whatever the switch
says. Nightlies count as newer only with Include Pre-Release Nightly Builds,
so a stable install isn't offered one. A build from source is never offered
an update: its version is that of the release it grew from, so every later
release would look new. A nightly is offered the stable release that follows
it.

Up to and including 0.0.7 the look was off until a person turned it on, so
someone who installed a release was never told of the next one. That switch
(`check_for_updates`) could not tell "off" from "never asked", so it is no
longer read: an install that had it off looks from 0.0.8 on, until it is
turned off again.

`src/update.rs` compares versions as SemVer does and decides from the list
what to offer, in functions the tests call without a network;
`src/ui/updates.rs` keeps the last list for the session. The saved choices
are `update_check_on_launch` (unset until a person chooses),
`update_nightlies` and `skipped_update` in `layout.json`.

It also works out how Hushroom was installed, from the program's path and the
`APPIMAGE` and `FLATPAK_ID` variables: Scoop, Chocolatey, WinGet, the Microsoft
Store, Nix, Snap, Homebrew, Flatpak and a distribution's `/usr` are managed, and
About then says to update through that package manager. None of those carries
Hushroom today.

### What's new

The text comes from the release's own description on GitHub, which the
release workflow writes. `update::notes_of` makes plain lines of it: it
leaves out the Install section, anything folded away, the link to the full
comparison and what follows it, and it takes the `feat(scope):` before a
commit line and the `by @name in <sha>` after it off, keeping 4,000
characters at most. Only the newest stable release and the newest nightly
keep their text in memory. The release's page has the rest.

### Updating itself

**Update and Restart** is shown only when this copy can replace itself, and
installs only what a person asked for: nothing is installed by itself.
`src/update/install.rs` does the work, for three installs. In each, the
signature of the release's `SHA256SUMS.txt` is checked before anything is
downloaded (`src/update/signature.rs`), so a release someone changed on
GitHub is not installed; the file is then hashed as it arrives and used only
if its sum is the signed one.

- **A Linux AppImage** that the person can write to. The release's AppImage
  streams to `.hushroom-update.part` beside the old one. It then runs once
  with `--smoke-test` (a minute at most), so a build that cannot start on
  this computer never replaces one that can. It is renamed over the old
  file, which is atomic on one filesystem, and Hushroom starts again from
  that path.
- **A macOS app bundle** in a folder the person can write to. The release's
  `-macos-arm64.tar.gz` is downloaded to a folder of its own in the
  temporary folder and unpacked beside the bundle. The new program runs
  `--smoke-test`, the old bundle is moved aside, the new one is moved into
  its place (the old one goes back if that fails), and Hushroom starts
  again. The new bundle is the one the workflow signed ad hoc; nothing here
  signs it again.
- **Windows' installer**, when `unins000.exe` is beside the program (the
  installer wrote it) and the folder can be written to. The release's
  `-windows-x64-setup.exe` is downloaded to `%TEMP%\hushroom-update`.
  Hushroom quits, and a hidden `cmd` runs the installer with `/SILENT
  /SUPPRESSMSGBOXES /NORESTART /CLOSEAPPLICATIONS` and a log beside it,
  waits for it, starts Hushroom again and deletes the installer. A silent
  run of the installer starts nothing itself, so that `cmd` does. A path
  that holds a `%` or `"` is refused, as `cmd` would read it as more than a
  name. If `cmd` cannot start, the old Hushroom starts again.

Everything else is left alone, with the reason on the page: a package
manager's or Flatpak's copy (it updates it), a portable ZIP or a build of
one's own, a release without the file for this install, a release without
`SHA256SUMS.txt` or its signature, and a folder that cannot be written to.
Any failure (no network, a signature or sum that does not match, a failed
start-up check) is shown on the page with the old Hushroom still running.
**Cancel Update** stops a download that is still going.

The window ends with `ui::Exit::Update`, and `main::finish_update` does the
last step once the window is gone. The tests are run by `cargo test --bin
hushroom update`: they serve files from a local HTTP server, and on Unix
start a script as the AppImage. **Nobody has seen any of the three installs
happen in a released copy**; that and what else is open is in
[open work](open-work.md#newer-releases-and-updating-from-inside-the-app).

## Signing releases

A release publishes `SHA256SUMS.txt.minisig`, a
[minisign](https://jedisct1.github.io/minisign/) signature of its sums, and
Update and restart installs nothing without it. The app carries the public
keys, `packaging/keys/*.pub`, and checks with the `minisign-verify` crate.

The keys are Hushroom's own since 2026-12-06. Builds up to 0.0.5 carry the
keys of the app Hushroom came from, whose secret halves Hushroom never had,
and 0.0.5 was published without a signature: those builds cannot update
themselves, and the first release built with the new keys has to be
downloaded by hand. From that release on, a build updates itself to the next.

Two kinds of key sign, and the app takes each only for its own releases:

- **Stable**, `stable.pub`, for every version that isn't a nightly. Its secret
  key has no password. It is in `~/.minisign/hushroom-stable.key` on the
  maintainer's machine, and it is the `HUSHROOM_SIGNING_KEY` secret of the
  repository's `release` environment, in which the Release workflow's
  publish job runs. Whoever can run a job in that environment can sign a
  release. Which branches and tags may, and whether someone has to approve
  the run first, is set on GitHub under Settings, Environments, and is not
  recorded in this repository.
- `stable-backup.pub` is a second stable key, whose secret half is kept
  offline apart from the first and never on GitHub, for when the first is
  lost or has to be retired: without it, installs would have to be updated
  by hand.
- **Nightly**, `nightly.pub`, for nightlies only. Its secret key, without a
  password, is the `NIGHTLY_SIGNING_KEY` secret of the repository, which
  every workflow run in the repository can read. Whoever gets it can sign
  nightlies, which reach only the people who turned nightlies on.

The trusted comment, which the signature covers, is `hushroom TAG
SHA256SUMS.txt`, and the app requires the tag of the release it is
installing, so one release's signed sums can't stand in for another's. The
app still takes `yapfast TAG SHA256SUMS.txt` as well.

Both workflows sign their own sums once they are final, with
`scripts/sign_release.py sign`, which is plain Python and needs nothing
installed. To sign by hand, say a release built elsewhere:
`scripts/sign-release DIR TAG` signs `DIR/SHA256SUMS.txt` with
`~/.minisign/hushroom-stable.key` (or the file `HUSHROOM_SIGNING_KEY_FILE`
names) and checks the result against `packaging/keys/stable.pub`.

A release with no signature is still published: a workflow whose secret is
not set says so in a warning and goes on. Its notes then say so, and
tell people to update by downloading: the Release workflow writes the top of
every release's notes with `scripts/release_notes.py`, which puts what changed
(`docs/releases/TAG.md`, when the release has one) above how to install each
file on a system that asks before running an uncertified build, and adds the
paragraph about updating that fits whether `SHA256SUMS.txt.minisig` is there.

A new key is made with `python3 scripts/sign_release.py keygen --name NAME
--secret-out ~/.minisign/hushroom-NAME.key --pub-out packaging/keys/NAME.pub`.
The secret key it writes has no password and is readable by its owner
alone, and the command refuses to write over a secret key that is already
there or to write one inside the repository. No secret key belongs in the
repository: `*.key` is ignored outside the tests' data, and
`scripts/check-secrets`, which the commit hook, `scripts/check` and CI's
lint job run, fails when a staged or tracked file holds a minisign secret
key or is named like one. A build trusts the keys it was built with, so
a key added now signs releases only once the builds that carry it are what
people run; a key retired from the list stops releases it signed from
installing in builds made after.

The tests sign with their own keys in `src/update/testdata`, without a
password; `src/update/testdata/sign` remakes their signatures after a test
changes what it serves.

## Fedora RPM

Build an x86_64 RPM locally with Docker or Podman:

```sh
scripts/build-rpm
```

The script copies the working tree into a temporary directory and builds it
in a Fedora 42 container. It does not change the checkout. Use `--fedora 41`,
`--fedora 42` or `--fedora 43` to choose the container version. The script
refuses a binary that needs a glibc newer than 2.40, so the package runs on
Fedora 41 (glibc 2.40), 42 (2.41), 43 (2.42) and newer.

On Fedora, you can also build without a container:

```sh
sudo dnf install rpm-build binutils desktop-file-utils tar gzip findutils python3 \
  gcc gcc-c++ clang lld cmake pkgconf-pkg-config protobuf-compiler \
  fontconfig-devel freetype-devel glib2-devel libva-devel libzstd-devel \
  wayland-devel libX11-devel libxcb-devel libxkbcommon-devel \
  libxkbcommon-x11-devel pulseaudio-libs-devel alsa-lib-devel \
  vulkan-loader-devel openssl-devel sqlite-devel dbus-devel
scripts/build-rpm --local
```

The local build uses the Rust toolchain that `rust-toolchain.toml` pins.

The version comes from an exact `vX.Y.Z` tag on `HEAD`; `--version`
overrides it. Without a tag, the script derives a snapshot version from
`git describe` — after a stable tag, the next patch number as a
pre-release, so `0.1.9-dev.2.gfe45c868` two commits after `v0.1.8`; after
a pre-release tag, that pre-release continued, such as
`0.1.8-rc.2.dev.5.g…`. RPM writes a prerelease's dash as a tilde
(`0.1.9~dev.2.g…`), which sorts after the tag the snapshot grew from and
before every later release, so `dnf` upgrades a snapshot install when the
release it leads to lands. The version in `Cargo.toml` is only the
fallback when no version tag exists behind `HEAD` at all. To package an
existing compatible release binary, use `scripts/build-rpm --binary PATH`.
`--output DIR` changes the output directory. Temporary files go under
`TMPDIR`, or `/tmp` if it is unset; a full build needs several gigabytes.

A binary compiled in this build has release semantics only when `HEAD` is
exactly a clean `vX.Y.Z` tag: it seals the account's `master.key` with a
key the system keychain holds, and it checks for updates when it starts.
Anything else is a development build, which leaves `master.key` a plain
file and never looks for updates, so nobody running it learns that a
security release exists; the self-updater stays out of a package manager's
files either way. The script prints which semantics the package will have
before it builds, and it warns about a development build, including one
passed with `--binary` when the host can run it. Check a release tag out
before building a package for anyone but yourself; a published release
binary already has release semantics.

The RPM and its SHA-256 checksum are written to `target/dist/rpm/`. It
installs `/usr/bin/hushroom`, the desktop entry, both icons, the AppStream
metainfo, the license and the README, using `packaging/linux/hushroom.spec`.

```sh
sudo dnf install ./target/dist/rpm/hushroom-*.x86_64.rpm
hushroom --smoke-test
```

Install a newer RPM with the same `sudo dnf install` command, and remove it
with `sudo dnf remove hushroom`. The RPM is built locally and is not one of
the published release files.

## The app icon

`packaging/icon.svg` is Hushroom's icon: a glowing mushroom house with a
keyhole door, on a dark rounded tile. The artwork is a painted picture, not
line art, so the file is the tile's shape round that picture at 1024 pixels.
`packaging/icon-light.svg` is the same on a light tile, for light pages; no
package uses it. The UI draws the one-colour mark, `ui/icons/logo.svg`, in
the theme's own colours, and the tray icon is drawn from
`ui/icons/logo-256.png`. The README's picture is `docs/images/hushroom.png`,
which is `icon.svg` drawn at 400 pixels.

On Linux the window's app ID is `org.hivetalk.Hushroom` (`src/icon.rs`).
Wayland desktops show a window's icon only through the desktop entry of that
name, `packaging/linux/org.hivetalk.Hushroom.desktop`. The AppImage holds
that entry and installs nothing, so a desktop shows Hushroom's icon for an
AppImage only once something has put the entry where the desktop looks: an
AppImage manager such as Gear Lever does. The earlier client wrote the entry
itself at each start (`src/desktop_entry.rs`); that code is still there and
nothing calls it at a start any more. Notifications name the entry, so the
notification server shows the same name and icon where the entry is found.

On Windows, `build.rs` compiles `packaging/windows/hushroom.rc` with
`llvm-rc`, or the Windows SDK's `rc.exe` where there is none, and links the
icon into `hushroom.exe`, for Explorer and shortcuts. Whether the window
takes it from there for its title bar and the taskbar was not looked up.
After changing `icon.svg`, run `scripts/make-windows-icon` (it needs
ImageMagick) to draw `hushroom.ico` again, and `scripts/make-macos-icon` on
a Mac for `packaging/macos/hushroom.icns` and the AppImage's
`packaging/linux/org.hivetalk.Hushroom.png`; the README's picture is drawn by
hand.

## Left from the earlier client

The earlier client's releases were built on one machine, with Nix for Linux
and a cross-build with Wine for Windows. The files for that are still in
the repository. No workflow calls them, they ask for features and a package
named `yapfast` that no longer exist, and they do not run as they stand:

- `scripts/build-appimage`, `scripts/package-linux.py`,
  `scripts/release_package.py`, `nix/package.nix` and `nix/appimage.nix`,
  which made the AppImage with its `.zsync` file, a source snapshot and
  the third-party notices.
- `packaging/arch/PKGBUILD`, `packaging/arch/release.PKGBUILD` and
  `scripts/package-arch`, which made an Arch package. `pkgver` in the
  PKGBUILD is still set at each release, and nothing builds it.
- `scripts/build-windows`, `scripts/package-windows.py`,
  `scripts/prepare-windows-skia.py` and `scripts/release-env`, the Windows
  cross-build.
- `scripts/install-desktop-entry`, which looks for a desktop entry under
  the earlier client's name.
- `.github/nightly-notes.jq`, which wrote a nightly's list of commits.

`scripts/set-version` and `scripts/sign-release` are in use, the first
with GNU `sed` only ([building](building.md#releases)). What a
release lost with the old packaging is the notices of third-party code, a
check on the glibc the Linux build asks for, and the AppImage's update
information. Each is in [open work](open-work.md#leftovers-found-and-not-fixed).
