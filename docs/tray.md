# The tray, starting again, links and starting at sign-in

How Hushroom sits on the desktop outside its window: the tray icon on Linux
and Windows, what a second start does, the links other apps hand it, and
starting when the person signs in.

Written again on 2026-12-08 from the code. This page described the earlier
client, whose window could be closed while the app went on in the tray;
Hushroom's cannot. Nothing here was tried on Linux or Windows for this
page, so it says what the code does there, and
[what is left over](#left-over-from-the-earlier-client) lists the code that
is still in the tree and no longer reached.

## Closing the window

Closing the window quits Hushroom, on every system: the handler for a close
that comes from the system (`on_window_should_close` in `src/ui.rs`) quits
whatever the settings say. Hushroom never runs without a window.

**Settings, Notifications, "Minimize to System Tray on Close"**
(`close_to_tray` in `layout.json`, off unless turned on) is offered on Linux
and Windows. With it on, the close button Hushroom draws in its own window
bar minimises the window (`src/ui/views/window_bar.rs`): it goes to the
taskbar, not out of sight behind the tray icon. A close from the system (a
keyboard shortcut, the taskbar's menu) still quits, and with the system's
title bar turned on there is no such button, so the setting does nothing.
macOS has neither the setting nor the button.

## The tray icon

Linux and Windows have one (`src/tray.rs`); macOS has none. It is Hushroom's
mushroom in violet, with a red dot in its corner while a mention or a direct
message waits unread. Clicking it brings the window forward. Its menu has
**Open Hushroom**, **Disconnect** during a call, and **Quit**.

- **Linux:** a StatusNotifierItem through
  [`ksni`](https://crates.io/crates/ksni), on a thread named
  `hushroom-tray`. KDE Plasma and most bars such as Waybar show one; GNOME
  needs the AppIndicator extension. Hushroom notes whether a watcher is
  there and does nothing with it: without a tray the icon is not shown and
  everything else is as it was.
- **Windows:** `Shell_NotifyIconW` on a hidden window of its own. A left
  click opens Hushroom, a right click shows the menu at the pointer, and
  when Explorer starts again the icon is added again. Whether GPUI's
  message loop reaches that hidden window was not looked up, and the icon
  has not been tried on Windows.

## Starting again

Starting Hushroom while it runs on the same data folder brings the running
one's window forward and the new start ends (`src/instance.rs`). A start can
carry one link (see [Links from other apps](#links-from-other-apps)), which
the running Hushroom opens. **Settings, Advanced, "Allow Multiple Windows"**
(`multiple_windows` in `layout.json`, off unless turned on) starts another
Hushroom instead. Each folder is its own: another `--data-dir` always
starts. The preview never asks.

The first start holds a lock on `instance.lock` in the folder, which the
system lets go of when the process ends, so a crash leaves nothing to clean
up. It listens on `instance.socket` beside it on Linux and macOS; on Windows
on a named event, `Local\hushroom-` and a hash of the folder's path, with a
link waiting as a small file in `instance-links` for the first to take. A
later start that finds the lock taken asks for the window there, trying for
five seconds while the first may still be starting, and starts anyway if
nothing answers.

On Wayland a window may be raised only with the token the launcher gave the
new start. The second start sends it (`XDG_ACTIVATION_TOKEN`, or
`DESKTOP_STARTUP_ID` on X11) and the first does not use it, so the
compositor may only mark the window as wanting attention
([open work](open-work.md#leftovers-found-and-not-fixed)).

## Links from other apps

The desktop hands Hushroom a link after `--open-link`: the Windows installer
registers `"…\hushroom.exe" --open-link "%1"` for `hushroom:` links, and the
Linux desktop entry `hushroom --open-link %u` for the same. Windows puts the
link into that command line as it comes, quotes included, so one link can
split into several arguments; nothing after `--open-link` is read as an
option, and when more than one argument follows it, Hushroom starts, or
shows the running one's window, without the link (`src/main.rs`). A link
given on its own, as in `hushroom cordn1…`, opens too.

What is opened (`written_link` in `src/main.rs`): a `cordn1…` group link, a
`nostr:` link, the app's own `hushroom:` and `cordn:` schemes, and a web
link under `https://cordn.net/`, `https://staircase.chat/` or
`https://hush.hivetalk.org/` — or any other web link the parser resolves,
which a checksummed `cordn1` does on any host. `hushroom://chat/…` reads
the routes `cordn://` names (`links.rs`). A group link opens the group if
the account is in it and asks to join it if not. A first start keeps the
link until an account is signed in.

macOS is the one platform that hands a running app a link without argv:
`application:openURLs:` fills the same queue Android's JNI callbacks do
(`app.on_open_urls` in `src/ui.rs`, drained by the store's external-intent
task). Of what still parses to nothing, only a web link falls through to
the browser; an app scheme is dropped rather than handed back to the OS,
which would only relaunch Hushroom with it. A `yapfast:` or `discord:`
link is still taken and dropped — it only starts Hushroom or shows its
window.

## Starting at sign-in

**Settings, Advanced, "Start Hushroom on Login"** is offered on Linux and
Windows (`src/autostart.rs`); macOS has no such row. The entry is the
setting, not `layout.json`: on Windows a value named `Hushroom` in
`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, on Linux
`org.hivetalk.Hushroom.desktop` in `$XDG_CONFIG_HOME/autostart`. The page
reads it, so turning Hushroom off in Task Manager's Startup apps, or a
desktop setting `Hidden=true` or deleting the file, shows as off. Turning it
on here clears Task Manager's record too. The entry keeps `--data-dir` if
Hushroom had one, and an AppImage's entry names the AppImage, not its
temporary mount. The Windows installer's "Start Hushroom automatically when
Windows starts" writes the same value, and uninstalling removes it.

The entry starts Hushroom with `--background`. That argument does one thing
today: a start with it that finds Hushroom already running just ends. A
first start with it opens the window like any other; there is no start into
the tray.

Two things the earlier client did and Hushroom does not: the entry is not
written again at each start, so moving Hushroom's folder leaves an entry
that names the old place until the switch is turned off and on
(`autostart::refresh` has no caller); and a failure to write the entry is
not shown.

## The window's size and place

`layout.json` can hold the window's size and whether it was maximised
(`window`), and a start reads them, clamps the size and centres the window.
Nothing writes them any more, so every start opens at the default size
unless the file was edited by hand.

## Left over from the earlier client

Still in the tree, and reached by nothing or by one command:

- `instance::give_next_window` and `tray::take_activation_token`, the two
  halves of raising a window on Wayland.
- `autostart::refresh`, which rewrote the sign-in entry at each start.
- `src/protocol.rs`, which claimed `discord:` links for the earlier client.
  The only way into it is `--release-discord-links`, which the Windows
  uninstaller still runs to give `discord:` back to whatever had it; there
  is no switch for it in Settings.
- `scripts/ui-session`, `testing/tray_host.rs` and `testing/measure_tray.py`,
  the rig that stood in for a desktop's tray. They build and start a
  `yapfast` binary and drive it through variables no code reads.

What to check on a real Linux or Windows desktop, none of it done: the icon
and its dot, a left and a right click, Disconnect during a call, the icon
coming back after Explorer restarts and going when Hushroom quits, a second
start raising the window, and the sign-in entry starting Hushroom and
showing in Task Manager's Startup apps.
