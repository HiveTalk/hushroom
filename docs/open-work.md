# Open work

What was looked at and deliberately left, so it can be picked up without
finding it all again. Each section says what is known and what is undecided.
File references were right on 2026-12-04.

## Message search: a plan

The search box in a conversation's header opens a panel that says
"Searching..." and never fills. Nothing searches yet.

**What is there already**

- The header's search box dispatches `Action::Search(query)`
  (`src/ui/views/header.rs`).
- `Application::search` (`crates/hushroom-core/src/application/header.rs`) sets
  `state.search = Some(Search { loading: true, .. })` and emits nothing.
- The results panel (`src/ui/views/right_panels.rs`) draws a `Search`: its
  `total`, its `results` (`SearchHit { room, message }`), `next`, `loading`
  and `error`. Clicking a hit dispatches `Action::JumpInRoom { room, item }`,
  which works, because an open room's whole timeline is in memory.
- `Action::MoreResults` exists and does nothing.
- There is no `Command::Search` and no search event.

**What decides the design**

- Messages are held locally, in `<root>/staircase.sqlite3`. Their bodies and
  tags are sealed column by column (`content_enc`, `tags_enc`, AES-256-GCM
  with the key in `<root>/master.key`). SQL cannot match them, and SQLite's
  FTS5, though compiled in, has nothing readable to index.
- `CordnStore::messages(gid)` loads and decrypts a whole room at once, with
  no paging, and `build_timeline` keeps the open room's messages in memory.
- The search relays in settings are for finding people (NIP-50). Group
  messages are MLS ciphertext to every relay, so no relay can search them.

So search is a scan of decrypted messages on this device.

**Stage 1: search the open conversation.** This alone makes the control work.

1. Add `Command::Search { place, query, offset }` and
   `Event::SearchResults { place, query, result }` to `chat.rs`, where the
   result is a page (`total`, `hits`, `next`) or an error string.
2. In the Cordn adapter, answer it off the UI thread: decrypt the room with
   `store.messages(gid)`, build the same `ChatMessage`s the timeline shows,
   keep those whose body contains every word of the query (compared in lower
   case), skip deleted messages and notices, order newest first, and return
   25 from `offset` with the total.
3. `Application::search` emits the command. The event fills `state.search`
   only if its place and query are still the open search's, so an answer to
   an earlier query is dropped. `MoreResults` asks for the page at `next`.
   An error fills `error` and clears `loading`.
4. Tests: one in the core with a fake backend (results arrive, a stale answer
   is ignored, more results append), one in the adapter over a store of
   fixture messages (matching, order, paging).

Its cost is one decryption pass over one room per query. Measure it on the
largest room at hand before going further.

**Stage 2: search every conversation.** A scope switch in the panel, this
conversation or all of them. The adapter goes through the rooms one at a
time and sends an event per room, so the first hits show while the rest are
still being read; a newer query cancels the pass. `SearchHit` already names
its room and `JumpInRoom` already crosses rooms.

**Stage 3: an index, only if stage 2 measures too slow.** A plain-text index
on disk would undo the sealing of the message columns, so the choices are an
index built in memory at start (it costs memory and start-up time) or a
sealed one of keyed word hashes (it matches whole words only, and shows how
often a word occurs to anyone who reads the file). Neither is worth building
before a measurement says the scan is not enough.

**Undecided:** whether attachment file names match; whether to offer filters
such as `from:`; whether pressing Enter or typing starts a search.

## Controls waiting for a Cordn design

These are shown and do nothing. Each was wired for Matrix or Discord, and
each needs a decision about what it means in Cordn before any code. They
were postponed on 2026-12-04, to revisit as Cordn features.

- **Messaging a person with whom there is no DM yet.**
- **Declining a call.**
- **Closing a DM.**
- **Mark unread.**
- **The composer's @ON / @OFF switch on a reply.** It flips
  `Compose::Reply.ping`, which becomes `SendOptions.quiet_reply` on
  `Command::Send`; the Cordn adapter drops the options
  (`cordn_chat/commands.rs`). `Action::ReplyPing(bool)` and
  `AppState.reply_ping`, the default the switch starts from, have had no
  setter since the preference was removed, so every reply starts at @OFF. If
  Cordn replies should not notify differently, the switch, the action, the
  state and `SendOptions` can all go together.

## Desktop notifications on macOS

Possible, and not done. `src/notify.rs` does nothing on macOS, and settings
shows Notifications as unavailable there (`DESKTOP_ALERTS` in
`src/ui/views/settings/preferences.rs`).

GPUI at the pinned revision has what is needed: `cx.show_system_notification`
with a tag, a title, a body and buttons; `cx.dismiss_system_notification`;
and `cx.on_system_notification_response`, which gives the tag back when the
notification is clicked. On macOS it uses `UNUserNotificationCenter`.

What to know before building it:

- It works only from an app bundle with a bundle id. A bare `target/.../hushroom`
  shows nothing, so it cannot be tried with `cargo run`.
- macOS asks the user for permission the first time. Release builds are
  signed ad hoc; whether the permission then survives an update has not been
  tried.
- There is no picture field, so no avatar on the notification.
- The call site is the `Effect::Notify` arm in `src/ui/store.rs`. A click
  should open the room and raise the window (`raise_main_window`).
- There is no Dock badge for unread counts either; that is separate work.

## The account key and the keychain

How the key is kept is in [architecture](architecture.md). Left open on
2026-12-05, most pressing first:

- **Unverified on real systems.** The Windows Credential Manager and Secret
  Service calls in `src/keychain.rs` have been compiled by CI and never run:
  nobody has started a build that seals on Windows or Linux. Check there
  that a first start stores "Hushroom storage key", that a second start
  reads it, and what KWallet or KeePassXC as the Secret Service, and a Linux
  session with none, do. Also unseen: the macOS prompt after an update of an
  unsigned release. Nobody has looked at the waiting window
  (`src/ui/keychain_wait.rs`), which was only checked to open and to close,
  or at the "Start over on this device" row and its question on the sign-in
  screen, of which only the function behind them is tested.
- **A person who closes the waiting window on Windows or Linux ends
  Hushroom,** because closing the last window does there. It may be what
  they meant; it is not said anywhere.
- **A folder that an older Hushroom half copied from Umbra or Yapfast is
  not mended.** The copy is now made aside and moved into place whole, and
  a failed one is tried again at the next start and named on the sign-in
  screen (`default_directory` in `crates/hushroom-core/src/lib.rs`). A
  folder that 0.0.5 or earlier left with `staircase/` and a cut key file
  still counts as having an account, so nothing copies it again: the
  sign-in screen reports a damaged or missing key without saying that the
  whole one is in the older folder. The notice for a failed copy has never
  been seen on the screen, and no test covers it; the copy itself is tested.
- **The sign-in screen's "Saved Identity Available" row was not looked at**
  after it stopped asking the disk on every draw: the answer is kept in
  `HushroomStore::can_restore` until an action, the backend or setting the
  account aside could have changed it (`src/ui/kept.rs`).
- **A damaged account record reads as a wrong key.** `CordnStore::open`
  refuses a key that does not open the saved account, and cannot tell a
  damaged `secret_enc` from another key. The same refusal now meets a folder
  where Umbra 0.0.4 or earlier made a new `master.key` beside an old
  database: signing in used to replace the account there.

## What a message makes Hushroom fetch, and the image viewer

How references and their media are fetched is in
[architecture](architecture.md). Left open on 2026-12-05:

- **Seen working, and not.** On macOS the person whose app this is has
  dragged a zoomed picture in the viewer and seen notes and articles show as
  cards (2026-12-05). Nobody has yet looked at a card's pictures and videos,
  at the short links in the text, or at any of it on Windows or Linux. The
  fetching was run by hand against the public relays and one media host: a
  note with a 40 MB video came back, video and all, in about six seconds.
- **A linked video is held whole in memory before it plays,** as a sealed
  one is, and fetched again each time it is played. Past 100 MB it is
  refused and the card's link is the way to it. Playing while it downloads
  needs the player to read from a growing file.
- **A public name can resolve to an address inside the network.** The check
  on a picture's or relay's address reads the name, not what it resolves to.
  Closing that needs a resolver that refuses private addresses.
- **The signing pool answers any relay that asks who is there.**
  `run_peer_loop` in `nostr/relay.rs` signs a kind 22242 for every `AUTH`
  challenge. References and profile lookups no longer go through that pool,
  but whatever else reaches a relay somebody else named still would. Search
  (`search_people`) and publishing use relays set in the instance or by the
  person. Worth doing: let the pool sign only for relays the account has a
  reason to tell, and say no to the rest.
- **Profile lookups lost `AUTH`.** They moved to the pool with no signer. A
  discovery relay that wants `AUTH` before it answers a read now answers
  nothing; none of the four Hushroom ships with does.
- **There is no setting for remote content.** Pictures, link previews, media
  and now referred-to events load as a message is shown, from servers its
  sender chose. Each tells that server an address and a time. A setting to
  load on a click would cover them all.
- **A reference opens on njump.me.** That page is someone else's, and opening
  it tells them which event was opened. It is the same page the Git cards
  use; one constant each in `chat_markdown.rs` and `reference_cards.rs`.
- **Elsewhere a reference still shows whole:** in a reply's quote, a
  notification and the conversation list. A person mentioned inside a
  referred-to note is named only if their profile is already known.
- **Audio and other files a note links to are not shown,** only pictures and
  videos, and a picture shows its first frame if it moves.

## More than one device

Decided on 2026-12-05 that Hushroom should support it; not built. What
Cordn's own multi-device spec asks for, what Hushroom has of it (the tip,
the pairing code, and sync of folders and read marks only), what breaks
today when one account is on two devices through a backup, and a staged
plan with the decisions it needs are in [multi-device](multi-device.md).
Until that work is done, a backup restored on a second device is a copy
of the account, not a linked device, and the two copies break each other's
groups as soon as either changes a group.

## Dependencies

`.github/workflows/audit.yml` checks the locked dependencies against the
RustSec advisories and against where they may come from (`deny.toml`), when
they change and once a week. **It has not run on GitHub yet**, and
`cargo-deny` is not installed where it was written, so `deny.toml` is
unproven: its first run may fail on the file itself.

What the advisory database listed for `Cargo.lock` on 2026-12-05 (asked of
osv.dev, for the 819 packages from crates.io):

- **Fixed by an update inside the versions already asked for, and not yet
  updated.** `rustls` 0.23.45 (four advisories: secrets in `Debug` output,
  memory taken before a certificate is checked, data sent after an ECH
  rejection, a downgrade of later key exchanges; fixed in 0.23.46),
  `rustls-webpki` 0.103.15, `webpki-roots` and `webpki-root-certs` 1.0.9
  (distrusted intermediates still trusted), `quinn-proto` 0.11.18 and
  `quinn-udp` 0.5.15, `url` 2.5.8, `pulldown-cmark` 0.13.4, and three
  reported as unsound: `tokio` 1.53.1, `rustix` 1.1.5, `heapless` 0.9.3.
  `cargo update` for these needs the network and a rebuild of nearly
  everything, and had not been agreed when this was written. Until it is
  done the audit fails, which is the truth.
- **Fixed by a newer `rusqlite`.** The SQLite that `libsqlite3-sys` 0.38
  bundles can return stale memory when it opens a database beside a `-wal`
  file somebody else wrote; `rusqlite` 0.41 bundles the fixed one. Hushroom
  opens only its own database, in its own folder, so this needs someone who
  can already write there. Not yet updated, for the same reason.
- **No fix that fits: `crypto-bigint` 0.5.5** (operations meant to take the
  same time whatever the secret may not). `k256` 0.13, which signs and does
  the key agreement for Nostr, holds it at 0.5; the fix is in 0.7, with
  `k256` 0.14. Ignored in `deny.toml`. Taking `k256` 0.14 changes the
  types the Nostr and NIP-44 code is written against.
- **Not built: `curve25519-dalek` 4.1.3's AVX-512 fault.** That backend is
  compiled by a nightly compiler only, and the toolchain is pinned to a
  stable one. Ignored in `deny.toml`, with that reason.
- **Build time only: `zip` 0.6.6** (six advisories about unpacking an
  archive). LiveKit's `webrtc-sys-build`, which the build scripts of
  `hushroom-core` and the vendored `webrtc-sys` call, uses it to unpack the
  prebuilt libwebrtc while Hushroom is built; it is not in the program.
  Ignored in `deny.toml`. The archive is the one LiveKit publishes on GitHub
  for the pinned version, fetched over HTTPS; nothing checks its hash.
- **Unmaintained, no fault reported:** `chrono` (named by `hushroom-core`,
  in code shared with Yapfast; ignored in `deny.toml`), and `paste`,
  `ttf-parser`, `rustybuzz`, `zvariant`, `zvariant_derive`, `zbus_names`,
  which come in through GPUI and are reported without failing the check.

Licences and duplicate versions of one crate are not checked.

## Other Cordn clients

- **A message posted without the group's seal is not read.** Until
  2026-12-06 an MLSMessage posted bare was taken in if MLS accepted it. The
  spec has every payload sealed, and the reference client has sent none bare
  since its 0.5.0, whose change log says the window for older readers is
  closed. Hushroom now passes one over like any payload its keys do not
  open, with the "could not be decrypted" line in the timeline. **Not checked:**
  whether any Staircase or Umbra build still in use sends bare messages.
  Neither is in this repository. If one does, its messages show here as that
  line and nothing else.

- **A reference client that loses a commit race goes on alone.** When two
  members commit from the same epoch the coordinator's order decides, and
  the group follows the first. Hushroom, when its commit is second, takes
  its change back, follows the first and tells the person. The reference
  client at the commit CI pins keeps its own commit and says nothing: from
  then on it reads nothing the group sends, and what it sends shows in
  Hushroom as the "could not be decrypted" line. The spec leaves this to a
  new invitation (multi-device section 10). Removing that member and
  inviting them again does mend it, and `tests/interop_reference.rs` runs
  the whole of it. Hushroom does not suggest that mend to anyone: the line
  in the timeline tells the reader to leave and join again, which is right
  when this device is the one behind and wrong when it is the sender who
  is. Telling the two apart needs the sender's name, and a message that
  does not open does not give it.

## Ideas raised and not started

- **Skip the catch-up before a send when the room is current.** Each send
  asks the coordinator for anything new before it posts, a round trip that
  measured 0.2 to 0.6 seconds on most coordinators and about 1.6 on
  `cordn.net`. The message now shows at once as sending, so the delay is no
  longer felt, but the post itself would leave sooner if a room whose live
  subscription is up to date skipped the catch-up.
- **Queue a second message in a room while one is sending.** A send holds its
  own room's composer until the coordinator answers. A queue would let the
  next message be typed and sent meanwhile, kept in order.
- **Close idle relay connections.** Looked at on 2026-12-04 and left, because
  it does not slow the app. A connected relay's task sleeps until a command
  or a frame arrives: there is no keep-alive timer and no polling, so an idle
  connection costs a socket and a parked task. What did cost time was a relay
  that could not be reached, retried for ever while every query waited out
  its timeout on it; that is fixed (a relay never reached in its first five
  seconds is left alone until asked, see `nostr/relay.rs`). Closing idle
  connections would save sockets on coordinators not in use, at the price of
  a reconnect before the next send to them. This was reasoned from the code,
  not measured.

## Leftovers found and not fixed

**Starting Hushroom again on Wayland.** A second launch now raises the first
window. On Wayland a window may be raised only with the launcher's activation
token; the second process sends it and the first ignores it
(`instance::give_next_window` and `tray::take_activation_token` have no
callers). The compositor may only flag the window as wanting attention.

**`--release-discord-links`.** The Windows uninstaller still runs it
(`packaging/windows/hushroom.iss`) and `src/protocol.rs` still handles
`discord:` links, which Hushroom then drops. Removing it touches Windows
registry code that cannot be built on the machine this was written on.

**Packaging, nix and the test rigs still build `yapfast`.** None of this can
be run on macOS, so none of it was changed. It breaks as it stands:

- Features that no longer exist (`discord`, `matrix`, `live-preview`) are
  passed by `packaging/arch/PKGBUILD`, `scripts/build-windows`,
  `scripts/ui-session`, `scripts/package-windows.py` and `nix/package.nix`.
- A `yapfast` binary, package or id is expected by
  `scripts/install-desktop-entry`, `scripts/ui-session`,
  `scripts/package-linux.py`, `scripts/package-windows.py`,
  `scripts/package-arch`, `packaging/arch/PKGBUILD`, `nix/package.nix`,
  `nix/appimage.nix` and the measuring scripts in `testing/`. The two
  `package-*.py` scripts stop at once: they look for a cargo package named
  `yapfast`.
- `nix/skia-windows-builder/Cargo.lock` names the builder
  `yapfast-skia-static-builder`; its `Cargo.toml` says `hushroom-...`, and it is
  built with `--locked`.
- `testing/ui_session.py` and the `measure_*.py` scripts drive Hushroom through
  environment variables that no code reads any more.

Names that only have to agree with each other (`YAPFAST_SKIA_*`,
`YAPFAST_FRAMEWORK_*`) work and are cosmetic. Names kept on purpose are in
[architecture](architecture.md#what-matrix-and-discord-left-behind).

**Docs.** [building](building.md), [development](development.md) and
[windows-beta](windows-beta.md) are marked partly stale.
[tray](tray.md), [packaging](packaging.md) and [keybinds](keybinds.md) are
marked now too: they still describe closing to the tray (closing the window
quits), `yapfast` file names, Discord links and the Slint window.
