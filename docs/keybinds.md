# Keybinds

Keys held together that do something while Hushroom runs: push to talk, push
to mute, toggling mute, toggling deafen and switching the input mode. On
Linux and Windows they are heard in any app; on macOS only while Hushroom's
window is in front.

Written again on 2026-12-08 from the code (`src/keybinds.rs`, the two
settings pages and the window's key handlers). The tests that press real
keys are ignored unless asked for, and nobody has tried the page on Linux or
Windows since the window became GPUI's, so what this page says of those two
is what the code does, not what was seen.

## In settings

**Settings, Keybinds** (`render_keybinds` in
`src/ui/views/settings/preferences.rs`) lists the keybinds under a line that
says where they work (see [Hearing keys in other apps](#hearing-keys-in-other-apps)).
**Add Keybind** adds one that does nothing, with no keys. Each row has a
list for its action, a button that shows its keys or "Unset" and records
new ones when pressed, a button that removes it, and a line on what the
action does. The actions are Unassigned, Push to Talk (Normal), Push to
Mute, Toggle Mute, Toggle Deafen and Toggle VAD, which switches between push
to talk and voice activity. The names and the lines under them are the
earlier client's, which took them from Discord.

**Settings, Voice & Video** records the push-to-talk key, beside "Shortcut
Key:", with **Record Keybind** and **Clear**. The row shows only while the
input mode is Push to Talk. This key and every keybind whose action is Push
to Talk are watched only in that mode.

Recording takes the keys pressed together, four at most, and ends once they
are all up again, or once no modifier is held. Pressing the record button a
second time, or closing Settings, stops it and changes nothing.

Two things the code means to do and does not:

- **Escape does not stop a recording.** It is not among the keys that can be
  recorded, and while something records, a key that cannot be recorded is
  taken and dropped (`handle_recorder_key` in `src/ui/views/mod.rs`), so the
  recording goes on.
- **Keybinds fire while one is being recorded.** `keybinds::pause` is there
  to stop them and nothing calls it, so pressing a toggle's keys to record
  them toggles it too.

Both are listed in [open work](open-work.md#leftovers-found-and-not-fixed).

## Which keys can be recorded

The window records from GPUI's key events. GPUI names a key and gives no
scan code, so `map_gpui_key` in `src/keybinds.rs` looks the name up in a
table: letters, digits, punctuation, F1 to F12, the arrows and the keys
around them, Space, Tab, Enter, Backspace and the modifiers. A key that is
not in the table cannot be recorded: Escape, the number pad, F13 and above,
and the media keys.

- GPUI does not say which side a modifier is on, so one is always recorded
  as the left key, and shown as "Left Ctrl" when it is a keybind by itself.
- The table gives the codes Windows uses on Windows and Linux's on every
  other system, macOS included.
- Mouse 4 and Mouse 5 have values of their own and the Windows hook runs a
  keybind that holds one, but the window no longer records them: nothing
  calls `Key::mouse` or `handle_gpui_mouse`. One written into `layout.json`
  by hand still works on Windows.
- Whether GPUI's name for a key follows the keyboard layout was not looked
  up. If it does, a keybind recorded on one layout is another key on the
  next.

## Kept in layout.json

A key is kept by its code and its name, and on Linux with the name the
desktop's shortcut portal takes (`trigger`). The keys of a keybind are kept
as its last key, with the others before it in `with`:

```json
"push_to_talk_key": { "scancode": 50, "name": "M", "trigger": "m",
                      "with": [{ "scancode": 29, "name": "Left Ctrl", "trigger": "Control_L" }] },
"keybinds": [{ "id": 1, "action": "toggle_deafen", "keys": { "scancode": 32, "name": "D" } }]
```

A `layout.json` that fails to read loses every setting, so nothing here may
fail on an older or newer file: a single key is kept as it was before
keybinds had more than one, and an action from a later build reads as
Unassigned. Each keybind's `id` names its shortcut for the portal
(`keybind-<id>`), so the desktop keeps what it allowed when others are
removed; the Voice page's is `push-to-talk`.

## Matching keys

`Matcher` in `src/keybinds.rs` turns key events into keybinds on whichever
thread hears them, looking through the few keys bound; it allocates only
when the keybinds change. Each rule has a test there.

- A keybind fires when its last key goes down with the others held. Other
  keys held as well do not stop it, so push to talk works while moving in a
  game. A key going down again before coming up is a repeat and changes
  nothing, so a toggle happens once a press.
- In a combination, Ctrl, Shift, Alt and Super hold on either side, and
  settings name them without one ("Ctrl + Shift + M").
- Among the keybinds one key completes, a toggling one gives way to one that
  holds all its keys and more, so Ctrl+Shift+D does not also fire Ctrl+D.
  Holding ones always hold.
- Two push-to-talk keybinds hold until both are up.
- Losing the keys, as when the window loses the focus, the X server goes or
  the portal's session ends, lets everything go.

Push to talk and push to mute set the atomics of
`hushroom_core::push_to_talk` from that thread, so the microphone never
waits on the window. Toggles go to the window's event loop
(`UiWakeEvent::KeybindAction`) and run what the mute and deafen buttons run;
Toggle VAD changes the input mode and starts the watcher again.

## Hearing keys in other apps

`Watcher::start` picks one way for the system it runs on. Where that way
fails, or there is none, the window's own key events stand in, so keybinds
work while Hushroom is in front, and the Keybinds page says so.

| System | How | Test |
| --- | --- | --- |
| Linux, Wayland | The xdg-desktop-portal GlobalShortcuts portal: one session binds a shortcut for each keybind, described by its action and offering its keys as the preferred trigger (`CTRL+SHIFT+m`), and runs it from Activated to Deactivated. The desktop matches the keys, and may ask to allow each shortcut or give it others. The page says only that the desktop runs them: which keys the desktop gave each is worked out (`Status::given_note`) and not shown. A desktop without the portal, such as Sway, gets the window's keys and not X11's | `the_portal_binds_the_keybinds_and_runs_them`, against a stand-in portal on a private bus |
| Linux, X11 | XInput 2's raw key events on the root window, which come whatever window has the focus and leave the keys to it | `x11_hears_the_keys_whatever_has_the_focus`, under a private X server with xdotool |
| Windows | A low-level keyboard hook (`WH_KEYBOARD_LL`), and a mouse hook (`WH_MOUSE_LL`) when Mouse 4 or 5 is bound, on a thread of their own, passing every event on | `the_hook_hears_the_keys_go_down_and_up`, which types into the desktop |
| macOS | Nothing yet: "Hushroom can't watch keys in other apps on this system yet", and the window's keys stand in | |

All three tests are ignored unless asked for by name, since each needs a
desktop set up for it, so neither `cargo test` nor CI runs them.

On Windows the hook takes the scan code the system gives, and for a key sent
with a scan code of 0, as keyboard software and remappers send, works it out
from the virtual key in the focused window's keyboard layout. The made-up
Left Ctrl that AltGr sends holds nothing.

Windows may never send a key-up: the secure desktop (UAC, the lock screen)
takes the keys, and Windows keeps input into a program run as administrator
from the hook. So the hook checks with `GetAsyncKeyState`, by the virtual
key the key last went down with: a held key that goes down again but reads
up lost its key-up, the other keys of a combination are checked as its last
key goes down, and while push to talk or push to mute holds, a timer checks
every 250 ms and lets go of a key that is up. `HUSHROOM_LOG=debug` logs a
few key events that might be a bound key heard as another (a scan code of 0,
or a bound key's virtual key with another scan code); other keys are never
logged.

The watcher runs while any keybind is set, in calls or not: a thread blocked
on the X server or in the hooks' message loop, or the portal's task on the
network runtime. Changing a keybind starts it again, which on Wayland is a
new portal session. It ends with the window, since closing the window quits
Hushroom ([development](development.md#build-and-run)).
