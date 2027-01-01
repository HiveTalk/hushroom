#!/usr/bin/env python3
"""Writes the top of a release's notes: what changed, then how to install it.

    scripts/release_notes.py --tag v0.0.5 [--signed] > notes.md

What changed comes from `docs/releases/TAG.md`, when the release has one. The
install section names the release's own files, and says what each system asks
before it runs a build that carries no Apple or Microsoft certificate. Without
`--signed` it also says that the in-app updater will not install the release,
because its `SHA256SUMS.txt` has no minisign signature.

The Release workflow puts this above the notes GitHub generates.
"""
from __future__ import annotations

import argparse
from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parent.parent

INSTALL = """\
## Install

| File | For |
|---|---|
| `Hushroom-{v}-macos-arm64.dmg` | macOS 13 or later on Apple Silicon |
| `Hushroom-{v}-macos-arm64.tar.gz` | macOS: the same app as an archive |
| `Hushroom-{v}-windows-x64-setup.exe` | Windows 10 or 11, 64-bit: installer for the current user, no administrator rights needed |
| `Hushroom-{v}-windows-x64.zip` | Windows: portable, nothing installed |
| `Hushroom-{v}-x86_64.AppImage` | Linux x86_64: one file to run |
| `Hushroom-{v}-linux-x86_64.tar.gz` | Linux x86_64: the program alone |
| `Hushroom-{v}-android-arm64.apk` | Android 8.0 or later, arm64: alpha build |
| `Hushroom.ipa` | iOS 16.0 or later: unsigned, sideload with AltStore Classic or SideStore |

These builds carry no Apple or Microsoft developer certificate, so macOS and
Windows ask before they run one for the first time. The steps below get past
that. To be sure a download is the file published here, check it against
`SHA256SUMS.txt` first, as the last part of this section shows.

### macOS

1. Open the `.dmg` and drag **Hushroom** onto **Applications**.
2. Open Hushroom. macOS says it could not verify the app; choose **Done**.
3. Open **System Settings → Privacy & Security**, scroll to **Security**, and
   choose **Open Anyway** beside the line about Hushroom. Confirm with your
   password or Touch ID. macOS asks this once.

On macOS 14 or earlier, right-clicking the app and choosing **Open** does the
same. So does one line in Terminal, on any version:

```bash
xattr -dr com.apple.quarantine /Applications/Hushroom.app
```

Hushroom keeps the key to your account in the macOS keychain. After an update
macOS may ask for your login password so that the new version can read it:
choose **Always Allow**, and it asks once per version.

### Windows

Run `Hushroom-{v}-windows-x64-setup.exe`. When SmartScreen says
**Windows protected your PC**, choose **More info**, then **Run anyway**.

For the portable build, extract the whole `.zip` and run `hushroom.exe` from
the extracted folder; SmartScreen asks the same once.

### Linux

```bash
chmod +x Hushroom-{v}-x86_64.AppImage
./Hushroom-{v}-x86_64.AppImage
```

Where FUSE is missing, add `--appimage-extract-and-run`. Both Linux builds use
the system's desktop libraries, under Wayland or X11. On a minimal system,
install your distribution's packages for these: `libwayland-client0`
`libxkbcommon0` `libglib2.0-0` `libfontconfig1` `libva2` `libpulse0`
`libsqlite3-0` `libdbus-1-3` (the names vary).

### Android

Copy `Hushroom-{v}-android-arm64.apk` to the phone or download it there, then
open it. Android asks once whether the browser or file manager may install
apps. The apk is signed with Hushroom's own key — not a Google Play
certificate — and does not update itself: install a newer apk over it the
same way, or track this repository's releases with an updater such as
Obtainium. It is an alpha build for testers.

### iOS

`Hushroom.ipa` is unsigned: it is not from the App Store. Add this
repository's source to AltStore Classic or SideStore — the source URL is
`https://raw.githubusercontent.com/HiveTalk/hushroom/main/ios/source.json` —
and install Hushroom from it like any other listed app. The ipa does not
update itself; a newer release appears in the same source.

### Check a download

`SHA256SUMS.txt` lists the SHA-256 of every file here. With it beside your
download:

```bash
shasum -a 256 -c SHA256SUMS.txt --ignore-missing    # macOS
sha256sum -c SHA256SUMS.txt --ignore-missing        # Linux
```

On Windows, `Get-FileHash FILE -Algorithm SHA256` in PowerShell prints the
value to compare with the file's line.
"""

UNSIGNED = """\
### Updating

This release's checksums are not signed (there is no
`SHA256SUMS.txt.minisig`), so Hushroom's own **Update and restart** will not
install it: the app says the release isn't signed. To update, download the
newer release from this page and install it over the one you have. Your
account, groups and messages stay where they are.
"""

SIGNED = """\
### Updating

`SHA256SUMS.txt.minisig` signs this release's checksums, and Hushroom checks
it before **Update and restart** installs anything. Installing a download over
the version you have works as well, and keeps your account, groups and
messages.
"""


def notes(tag: str, signed: bool) -> str:
    if not re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?", tag):
        raise SystemExit(f"not a release tag: {tag}")
    parts = []
    changes = ROOT / "docs" / "releases" / f"{tag}.md"
    if changes.is_file():
        parts.append(changes.read_text(encoding="utf-8").strip() + "\n")
    parts.append(INSTALL.replace("{v}", tag[1:]))
    parts.append(SIGNED if signed else UNSIGNED)
    return "\n".join(parts)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--tag", required=True, help="the release's tag, such as v0.0.5")
    parser.add_argument(
        "--signed",
        action="store_true",
        help="the release publishes SHA256SUMS.txt.minisig",
    )
    args = parser.parse_args()
    sys.stdout.write(notes(args.tag, args.signed))


if __name__ == "__main__":
    main()
