# Open work

What was looked at and deliberately left, so it can be picked up without
finding it all again. Each section says what is known and what is undecided.
Every file and function of Hushroom's named here was looked for again on
2026-12-08 and found. A section's own dates say when what it claims was last
seen to be true.

## Message search

**What works, since 2026-12-06.** The search box in a conversation's header
searches that conversation or, with the switch at the top of the results,
every conversation. A message is found when its text holds every word
typed, whatever the case; the newest come first, 25 at a time, and "Load
More Results" adds 25. Clicking one jumps to it, in
whichever conversation it is. Notices and deleted messages are not found,
and an edited message is found by what it says now.

*This conversation* asks nothing of the backend. A Cordn room's whole
timeline is in memory while the room is open (`AppState::messages`), so
`Application::search` (`crates/hushroom-core/src/application/header.rs`)
reads through that, and the results follow the conversation: an edit or a
deletion that takes a message out of them does so at once. Measured on a
build with `--profile fast`, made-up messages of about 120 characters:
1.6 ms to search 10,000 of them and 15 ms for 100,000. It runs once for each
character typed.

*Every conversation* is read by the Cordn adapter
(`crates/hushroom-core/src/cordn_chat/search.rs`), because messages are held
in `<root>/staircase.sqlite3` with body and tags sealed column by column
(`content_enc`, `tags_enc`, AES-256-GCM under the key in `<root>/master.key`):
SQL cannot match them and SQLite's FTS5, though compiled in, has nothing
readable to index. `CordnCommand::Search` starts a pass on a blocking thread
that opens each group's messages in turn and answers once, with
`Event::SearchResults`; a newer query ends the pass at the next group. The
pass fetches nothing: it does not build timelines, so no picture, profile or
referred-to event is asked for on behalf of a message that only matched.
Both scopes share one rule for a match
(`crates/hushroom-core/src/message_search.rs`). Reading and matching 50,000
stored messages of about 120 characters in 20 groups took 0.34 s on a build
with `--profile fast` (timed on the store alone, without the edits and
mentions the pass also works out), and it runs once for each character
typed. That is why there is one answer for a pass and not one for each
group, as the earlier plan had it.

What the list of every conversation's results does not do: it is as the
backend last read it, so a message edited or deleted in a conversation that
is not open stays listed until the query changes or that conversation is
opened. A message that came since is not added until then either. Results
in the open conversation are brought up to it as it is now: one that is gone
or no longer matches is taken out, and one that was edited and still matches
shows its new text.

A pass that cannot read the conversations says so in the panel, in place of
"No matching messages found." (`Search::error`); a single group that cannot
be read is logged and left out, and the others are still searched.

One case is known and left: a message that arrives and matches between the
backend reading its group and the open conversation's timeline holding it is
taken out of the results as if it were gone, until the query changes. It
needs a message to land inside a pass that takes a fraction of a second.

Tested in the core (`application/tests.rs`: matching, order, pages,
following the conversation, a query typed before the messages have come,
the request for every conversation and its answers, old answers dropped, a
pass that failed, the list staying as results are opened and following the
open conversation's edits) and in the adapter (`search.rs`: one
group's matches, edits, deletions, notices, polls). **Not tested:** the pass
over a real account's store, which needs a signed-in runtime; and **not seen
on screen:** the panel was not opened in a running build, because the
machine it was written on had the app in use. That covers the switch between
"This chat" and "All chats", the conversation's name on each result of every
conversation, and two earlier changes: a result shows its day as well as its
time, and a long message shows its first six lines.

Opening a result in another conversation was the first thing to jump to a
message of a Cordn room that is not open. The adapter answered that with
the timeline before the notice that the window was ready, and the
application drops timelines until that notice, so the conversation would
have stayed empty until something else redrew it. The order is now the one
the application expects (`on_around` in `cordn_chat/commands.rs`). Nobody has
watched it happen.

**Jumping to a message, corrected on 2026-12-06 and not seen on screen.** A
review of the search found two faults in how the window carries out a jump
(`src/ui/views/timeline.rs`, `src/ui/store.rs`), both older than the search
and shared by everything that jumps: a search result, a pinned message, the
quote above a reply.

- The application counts a room's jumps from nothing each time it shows the
  room, and the window remembered the last count it had carried out across
  rooms. The first jump in a room has the count 0, which is what the window
  started with and what it still held after a first jump anywhere else, so
  that jump was marked as done without scrolling. The window now forgets
  the count when no jump is asked for and when the room changes
  (`NO_JUMP_SEEN`).
- A timeline at its newest message follows it, and a list that is following
  puts itself back at the end when it is next laid out. Revealing a message
  did not stop that, so the list could return to the end at once. It now
  stops following before it reveals the message, and follows again when it
  is scrolled back to the end.

Both were found by reading the code of the window and of GPUI's list, and
the corrections were made the same way: there is no test that scrolls a
window, and the app was in use. This is the first thing to try in a build:
search, click a result at the top of a long conversation, and see that the
timeline moves to it; then the same from "All chats" into another
conversation, and from a pinned message.

Opening a result of every conversation used to put the list of results back
at its top, because changing room resets the side panel's scroll. It now
stays where it was while that list is shown.

**What does not work yet**

- **An index, only if the pass measures too slow on a real account.** A
  plain-text index on disk would undo the sealing of the message columns, so
  the choices are an index built in memory at start (it costs memory and
  start-up time) or a sealed one of keyed word hashes (it matches whole
  words only, and shows how often a word occurs to anyone who reads the
  file).
- **The sample conversations of `--preview`** have no backend, so the switch
  is not shown there.
- **The header's search box keeps its text when another conversation is
  opened**, while a search of one conversation ends there. Found, not fixed.
- The search relays in settings are for finding people (NIP-50). Group
  messages are MLS ciphertext to every relay, so no relay can search them.

**Undecided:** whether attachment file names match; whether to offer filters
such as `from:`; whether a word should match only at a word's start
("art" finds "party" today).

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

**Built on 2026-12-06 and never seen.** macOS now gets a notification where
Linux and Windows do, and the two switches for it in settings are no longer
marked unavailable there. The code is `src/notify_macos.rs` and two places
in `src/ui/store.rs`: the `Effect::Notify` arm posts through GPUI's
`cx.show_system_notification` (`UNUserNotificationCenter` underneath), and
`cx.on_system_notification_response`, set when the store is made, raises
the window and opens the conversation of one that is clicked.

Banners have since been seen arriving from a bundled build (2026-12-07);
the points below have not been gone through one by one. It posts only from
an app bundle with a bundle id, so the build from a checkout shows nothing. What the tests cover is the tag
a notification carries, which is how a click finds its conversation. **To
check with the first bundled build:**

- macOS asks for permission when the first notification is posted. See that
  it asks, and that after "Allow" a message in another conversation shows a
  banner while Hushroom is behind another window, and while it is in front.
- Click the banner: the window should come forward on that conversation.
- Release builds are signed ad hoc. Whether the permission survives an
  update has not been tried.
- Two messages in one conversation should give two banners. Each is posted
  under a tag of its own because macOS replaces a notification whose tag is
  in use, and whether it shows a banner again when it does was not looked up.

**A banner can show an icon the bundle no longer has (2026-12-07).** The
bundle in `/Applications` had its icon file replaced twice while its
`Info.plist` stayed as it was, and banners went on showing the first
drawing through a restart of the Mac, although Finder's own call returned
the new one. Setting the bundle's version, registering it again with
`lsregister -f` and restarting `usernoted` and `NotificationCenter` changed
nothing. What did: removing `/Library/Caches/com.apple.iconservices.store`
(with `sudo`) and, in the user's cache folder (`getconf
DARWIN_USER_CACHE_DIR`), `com.apple.iconservices`,
`com.apple.dock.iconcache` and `com.apple.notificationcenterui`, then
restarting the Mac. Which of the four held the old picture was not found
out. A release installed from the disk image has not been seen to do this.

What it does not do:

- No picture: GPUI's notification has no field for one.
- A notification stays in Notification Center after its conversation is
  read. GPUI can withdraw one by tag (`cx.dismiss_system_notification`).
  Doing it when a room's unread count reaches nothing needs care, because
  the notification can arrive before the count that goes with it.
- No Dock badge for unread counts; that is separate work.
- A click that starts Hushroom, when it was not running, opens the window
  and most likely not the conversation: the rooms are not loaded yet when
  the click is handed over.

## A task that stops

A task that panics while it holds the account's store no longer leaves
every later use of the store panicking (`locks.rs` in the Cordn crate), and
since 2026-12-06 the task that reads a coordinator's stream is started
again when it panics, after a pause that grows from two seconds to five
minutes (`supervise.rs`). Before that, one bad record ended the reading of
that coordinator until the next start, while sending went on working.

What it does not do: a record that makes the reader panic every time is
met again at each new start of the task, since the place in the stream
moves only past records that were handled, so each run gets as far as that
record and no further. Each start is a line in the log and nothing on
screen. No such record is known; the tests feed damaged input to the
decoders and to a live group for this reason. Adding a coordinator in
Settings used to start a second task reading the same stream, one that
nothing could stop; it no longer does. The other long-lived
tasks (the watch on paired devices, look-ups of referred-to events) are not
kept running this way; a panic in one ends it until the next start.

## Newer releases, and updating from inside the app

How Hushroom looks for a release and installs one is in
[packaging](packaging.md#newer-releases). Left open on 2026-12-08, most
pressing first:

- **Nobody has seen an update install.** Releases carry a signature made
  with Hushroom's own key since 0.0.6, and 0.0.7 (2026-12-08) is the first
  release a released copy could move to. The signature on 0.0.7's
  `SHA256SUMS.txt` was checked by hand against `packaging/keys/stable.pub`,
  and the tests cover which file is chosen, the signature and the checksum
  (`src/update.rs`, `src/update/`). Pressing **Update and Restart** in a
  released copy has not been done on any system: the download, the app
  bundle put in place on macOS, the AppImage renamed over itself, the silent
  run of the Windows installer, and the new copy starting. To try: in a
  0.0.6 or 0.0.7 from its release, Settings, About, **Check for Updates**,
  then **Update and Restart** once a newer release is out. On macOS, see
  also whether the keychain asks for the login password after it (the next
  section) and whether notifications stay allowed.
- **The Windows and Linux files of a release have not been started by who
  wrote this.** CI builds and tests on both, and the release workflow
  packages them. Of 0.0.7, only the app inside the macOS disk image was run
  (`--version` and `--smoke-test`).
- **Looking when it starts, on by default, has not run in a release.** It
  is in `main` since 2026-12-08 for the release after 0.0.7. A build from a
  checkout keeps it off, so only the tests have run it: the default for
  each kind of build, a choice that is kept, and a `layout.json` from 0.0.7.
  An install that had the earlier switch off looks from then on, since that
  switch could not tell "off" from "never asked"; the notes for 0.0.8 say
  so.
- **Someone on 0.0.7 or earlier is not told of 0.0.8** unless they turned
  the look on themselves. A line on 0.0.7's release page asking them to was
  thought of and not written.
- **It looks when it starts and not again.** A copy left running for weeks
  hears of a release at its next start, or when **Check for Updates** is
  pressed.
- **The "Update" button for a release that is out is in Hushroom's own
  window bar.** A narrow window leaves it out, and the system's title bar
  takes that bar away, as it does the Events button. The message in the
  window and the About page still tell.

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
- **Hushroom no longer copies Umbra's or Yapfast's folder on a first
  start** (2026-12-06). The copy, its retry and its notice on the sign-in
  screen are gone, along with the `umbra:` link scheme and the `umbra`
  spelling of the client style in `layout.json`. A folder that 0.0.5 or
  earlier left half copied, with `staircase/` and a cut key file, is still
  reported as a damaged or missing key; the way out is the "Start over on
  this device" row and a backup file.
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
- **A tall video or picture was cut off when enlarged, corrected on
  2026-12-07 and not seen on screen.** The enlarged video player and the
  picture viewer asked GPUI's `img` to fill a wide box and show the picture
  whole. `img` gives its box the picture's own shape where it can, so for a
  picture taller than wide the box came out as wide as the place and far
  taller, and the place cut it off top and bottom; wide ones fitted. Both
  now draw the frame into the box as it is (`contained` in
  `src/ui/image_view.rs`). The fault was reported from a screenshot and the
  cause read from GPUI's code; what is tested is where a picture is put
  inside a box. To check: enlarge a phone's video and open a phone's photo.
  The same `img` call draws a video inside its message, where the frame
  around it already has the video's shape, and was left.
- **A linked video is held whole in memory before it plays,** as a sealed
  one is, and fetched again each time it is played. Past 100 MB it is
  refused and the card's link is the way to it. Playing while it downloads
  needs the player to read from a growing file.
- **A public name can resolve to an address inside the network.** The check
  on a picture's or relay's address reads the name, not what it resolves to.
  Closing that needs a resolver that refuses private addresses. What it
  leaves open is small: only `https` and `wss` addresses are followed and no
  client here accepts a certificate it cannot verify, so a name pointed at
  an inside address gets a connection and the start of a TLS handshake, and
  no request unless the inside server holds a certificate for that name.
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
- **Only a plain web address is opened, since 2026-12-06.** Every click
  that opens a page goes through `open` in `src/ui/browser.rs`: a link in a
  message, a card, the page a remote signer asks for while signing in, a
  link Hushroom was started with. It handed whatever it was given to the
  system, which gives a `file:` address or another program's kind of link
  to whatever takes it. The check for this was in the code Hushroom came
  from (`links::openable`) and nothing called it. It is called there now.
  A link it refuses does nothing and leaves a line in the log; the person
  who clicked is not told why. That covers an address with a name before
  the host (`https://name@host`) and one with an unseen character in it,
  which are refused because they can read as another site.
- **A file's name is the sender's, and is cleaned before it is shown,
  since 2026-12-06** (`shown_file_name` in the Cordn crate's
  `codec/imeta.rs`). It was offered as it came in the save box, and a
  system's save box takes a path typed into its name field as a path, so a
  name such as `..\..\run.bat` could have been saved somewhere other than
  the folder the box showed. Now it is the last part of a path, without
  characters that turn text round or that Windows refuses, with a run of
  blanks made one space (so that `photo.png`, forty spaces, `.exe` shows
  its ending) and a name Windows takes for a device (`NUL.txt`) given a
  `_` in front. Tested on names; what each system's box did with the old
  names was not tried.
- **A reference opens on njump.me.** That page is someone else's, and opening
  it tells them which event was opened. It is the same page the Git cards
  use; one constant each in `chat_markdown.rs` and `reference_cards.rs`.
- **Quotes and notifications read as the message does, since 2026-12-06.**
  The quote above a reply and a notification's text were made from the
  stored text, so a person mentioned by key showed as the whole
  `nostr:npub1…` and a referred-to event as the whole `nostr:nevent1…`.
  Both now name the person and cut the reference short
  (`cordn_chat/snippets.rs`), as do the bar over the composer while
  replying and the quote in the forward box (`reference_text.rs`). Tested
  on the text; not seen on screen. A person mentioned inside a referred-to
  note is named only if their profile is already known, and the same holds
  for these lines.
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

Left open in merging a backup, found by a review on 2026-12-06 and not
fixed, because each needs the backup to say more than it does:

- **A backup made while a change is unconfirmed holds the state after that
  change and no word that it is unconfirmed.** If the change never lands,
  whoever restores or merges that backup stands on an epoch the group never
  reached, with nothing to go back to. The window is the time between
  posting a change and reading it back, a second or so unless the
  coordinator cannot be reached. Writing the state from before would be
  wrong the other way, for the far more usual case in which the change
  does land. The backup would have to carry both.
- **A backup does not say when each setting in it was made,** so a merge
  cannot tell a newer name for a coordinator from an older one. It keeps
  what is on the device. Someone who merges a backup to bring over another
  device's relays for a coordinator has to set them by hand.
- **The number of groups a merge reports** counts every group in the
  backup, those whose state the device kept as well.
- **A change of this device's that was unconfirmed when a further-on
  backup was merged, and that did land,** passes in the stream without a
  word, and an invitation it was made for is not sent: the record that
  said one was owed went with the state it belonged to. A change already
  known to have landed keeps its record, and its invitation is sent after
  the merge. Both need two copies of one account changing a group at about
  the same time.
- **"Set on this device" is read as "a pairing is stored here".** A device
  that got its pairing from a backup, at sign-in or by an earlier merge,
  counts as having set it, so a later backup with another pairing does not
  replace it. Pairing again in Settings does.
- **A merge now waits for the backup's groups to be free** and holds them
  while it writes, since a read or a change of a group writes back the
  whole of what it loaded. That was reasoned from the code; no test makes
  the two meet.

## Dependencies

`.github/workflows/audit.yml` checks the locked dependencies against the
RustSec advisories and against where they may come from (`deny.toml`), when
they change and once a week. Its first run on GitHub, on 2026-12-06, read
`deny.toml` without complaint, passed the check of sources, and failed on
the advisories in the first entry below, which were updated the same day.
`cargo-deny` is not installed where this is written, so before a push the
lock file is checked by asking osv.dev instead.

What the advisory database lists for `Cargo.lock` (asked of osv.dev on
2026-12-06, for the 819 packages from crates.io):

- **Updated on 2026-12-06, and no longer listed.** `rustls` 0.23.48 (four
  advisories against 0.23.45: secrets in `Debug` output, memory taken before
  a certificate is checked, data sent after an ECH rejection, a downgrade of
  later key exchanges), `rustls-webpki` 0.103.17, `webpki-roots` and
  `webpki-root-certs` 1.0.12 (distrusted intermediates still trusted),
  `quinn-proto` 0.11.19 and `quinn-udp` 0.5.16, `url` 2.5.9,
  `pulldown-cmark` 0.13.6, and three that were reported as unsound: `tokio`
  1.54.1, `rustix` 1.1.6, `heapless` 0.9.4. With them, four versions that
  had been withdrawn from crates.io: `async-executor`, `clipboard-win`,
  `pin-project-lite`, `yoke-derive`. Nothing else in the lock file was
  moved. `serde_json` 1.0.157 followed on 2026-12-07, for two advisories
  the weekly check then reported.
- **`rusqlite` 0.41, for the SQLite it bundles.** The SQLite in
  `libsqlite3-sys` 0.38 can return stale memory when it opens a database
  beside a `-wal` file somebody else wrote; 0.39, which `rusqlite` 0.41
  asks for, bundles the fixed one. Hushroom opens only its own database, in
  its own folder, so the fault needed someone who could already write
  there. `rusqlite` 0.43 is the newest and was not taken: 0.41 is the
  smallest step that carries the fix.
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

- **Chess and the call code changed names on 2026-12-06, and 0.0.5 does not
  follow.** A chess move is carried under the tag `hushroom-chess` with the
  prefix `hushroom-chess:v1:`, and a call's code is made with the label
  `hushroom-e2ee-voice-sas-v1`; both had Umbra's name before. Hushroom
  0.0.5 and every Umbra build write and read the old names only. Between
  one of those and a later build a chess move still shows as a card with
  its game so far, or as raw text where it was sent as text, and moves no
  board; and the two ends of a call show different codes, which reads as
  a call that is not private when it is. Chess messages stored under the
  old tag show the same way. This is read from the code: no game or call
  was tried between an old build and a new one. The notes of 0.0.6 say
  that everyone in a group updates together. Nothing reads the old names,
  on purpose.

- **An invitation names its inviter from the invitation alone.** Since
  2026-12-06 an invitation shows its group's name, the member who made it
  and the number of members before it is answered. All three are read from
  the welcome. MLS proves that the member whose leaf signed it holds that
  leaf's key; the Nostr key the leaf names is what the leaf says. Cordn
  ties the two when a key package is published (spec/00 section 6), which
  the member who adds someone checks, and the leaf of the person who made
  a group was never published. So someone who makes a group can give their
  own leaf any name, and the invitation, the member list and their
  messages then show it. This is read from the code, where no further
  check was found before or after joining; no such group was made to try
  it. The card does not say so. A check would need the
  inviter's signed key package, which a welcome does not carry: a question
  for the Cordn spec.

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

- **A member who is no admin could add someone, and went on alone
  (2026-12-06).** Every client refuses a commit that adds or removes a
  member or changes the settings unless an admin made it. The coordinator
  cannot read a commit, stores it all the same, and the client that made
  it sees it land and follows it. Hushroom checked this before removing a
  member and before changing settings, and not before inviting or before
  letting in someone who asked to join. In a group of thirteen on
  `cordn.net` a member who was no admin invited someone: Hushroom moved to
  the next epoch by itself, the others stayed, and for 35 minutes nothing it
  sent could be opened by anyone (the reference client showed "Sealed
  payload decrypt failed: invalid tag" for each), while Hushroom went on
  showing the others' messages, which it opens with the keys it keeps for
  earlier epochs. It noticed only when an admin's commit moved the others
  on. Now inviting and letting someone in are refused with "Only group
  admins can add members" before a key package is taken, the group type
  refuses to make any such commit (`require_admin` in `mls/codecs.rs`), and
  the Invite buttons in the header's box are off for a member who is no
  admin, with a line that says to send the link (built, not seen on
  screen). Left open:
  - **Nothing notices a commit of this device's that nobody followed.**
    The same would happen with any commit the others refuse for a reason
    Hushroom does not share. A sign is there to read: after this device's
    commit lands, messages of other members that open only with the key of
    the epoch before it. One or two can have been sent before their sender
    read the commit; a run of them from several members cannot.
  - **The device that went on alone has no way back by itself.** It no
    longer holds the state from before its commit. An admin has to remove
    the member and add them again, or let them in from the group's link,
    which replaces their old place in the group. Whoever was invited by the
    refused commit got an invitation into a group nobody else is in, and
    has to leave it and be invited by an admin.
  - **The invite box opened from the sidebar or a call still offers its
    Invite buttons to a member who is no admin** (`src/ui/views/dialogs.rs`);
    pressing one shows the refusal as an error. The link in the same box
    is how such a member brings someone in, and that box does not say so.

- **A group's details, its admins and its sync state, set beside what
  `cordn.net` shows (2026-12-07, built and not seen on screen).** The
  reference web client has a page for each group (`src/routes/chat/[id]/info`
  in `Cordn-msg/cordn-web`). Hushroom had the member list, renaming, and
  removal in a member's right-click menu, and nothing else of it. Added:
  - **Admins.** An admin makes a member an admin or takes that away from
    the member's menu (`set_member_admin` in `runtime/groups.rs`): a change
    of `adminPubkeys` in the group's settings, as the web client's editor
    makes. The last admin is not taken off the list, because an empty list
    lets every member add and remove people; in a group that names none,
    naming one names whoever does it too. The timeline says who became an
    admin and who no longer is. Run against the reference client both ways
    (`the_reference_client_acts_as_the_admin_hushroom_made_it`).
  - **A Details tab beside the member list**
    (`src/ui/views/group_details.rs`): the group's name with what this
    account is in it, its description, epoch and member count on a card,
    how many admins there are, the coordinator, the group's id to copy,
    and under **Sync** the positions known and read, a
    sentence on what this device could not read, **Sync Now**, and **Clear
    Notices**, which takes the "could not be decrypted" lines out of this
    device's copy and reads nothing new.
  Not done, each a piece of its own:
  - **Asking to be let back in.** The web client's "Ask to rejoin" sends
    the group's admins a request that replaces this device's place in the
    group, and its "Repair this chat" replays the stream from a saved
    state. Hushroom keeps no earlier states of a group to replay from, and
    whether it takes an invitation into a group it still holds has not
    been tried. This is the way back for the member described above.
  - **Approving join requests by itself**, per group, as the web client's
    switch does.
  - **A group's icon and picture** could not be changed from Hushroom;
    they can since 2026-12-07 (see "The Cordn repository" below).
  - The list of saved states and the list of each unreadable message, which
    the web client shows under Advanced: Hushroom keeps neither, only one
    line in the timeline for each run of unreadable messages.
  - Making someone an admin or removing them is only in the right-click
    menu, with a line above the member list that says so. The Details tab
    carries a count while there is something on it to look into.

- **The web client's settings, set beside Hushroom's (2026-12-07, read
  from `src/routes/chat/config` in `Cordn-msg/cordn-web`; nothing built).**
  Hushroom has the identity, coordinators, backup, devices, media server,
  call service and appearance pages in some form. It has nothing of the
  last four below; the first two were built on 2026-12-07:
  - **Key packages: a page since 2026-12-07, not seen on screen.**
    Settings has a Key Packages page (`src/ui/views/settings/key_packages.rs`),
    with a card for each coordinator: the packages this device holds set
    beside the ones the coordinator lists for the account, each saying
    where invitations made with it open. It makes a one-use package,
    removes a package here and on the coordinator, publishes a new
    last-resort package in place of this device's, and clears the used
    ones. It differs from the web client's page in three ways. There is no
    switch for publishing by itself: Hushroom always keeps a last-resort
    package published, so the one in use can be replaced and not removed.
    A one-use package cannot be given a label. And a package no device
    here holds is listed as "another device holds it" and not as orphaned.
  - **Another device's last-resort package: asked about since
    2026-12-07, not seen on screen.** The reference coordinator keeps one
    last-resort package for an account by default
    (`maxLastResortPerIdentity: 1`), so publishing one replaces the one
    there. Hushroom now looks first, as the web client does
    (`reconcile_key_packages`). Where the coordinator serves a last-resort
    package this device does not hold, it publishes nothing and asks:
    "Use This Device" or "Not Now". "Not Now" is remembered for that
    package, in the account's store, and asked again only about another.
    The web client's third choice, linking the devices so that they share
    the package, is not offered: Hushroom has no linking
    ([multi-device.md](multi-device.md)). The question also comes after a
    backup is restored on a new machine while the old one's package is
    still served, since a backup carries no key packages; there "Use This
    Device" is the answer.
  - **Emoji packs:** adding one by `naddr`, searching relays for packs,
    removing one. Hushroom keeps a collection of saved pictures and has
    no page for packs.
  - **Chat and media switches:** what Enter does, reactions as rows in the
    timeline, folding long messages, turning note cards off, loading
    media only when asked, hiding avatars and banners.
  - **On a coordinator's page:** the server's own name and description,
    the groups that use it, its key packages, and fetching invitations
    from it by hand.
  - **Backup:** leaving message history out of an export.

## The Cordn repository, set beside Hushroom

Read on 2026-12-07 from `Cordn-msg/cordn` at `0a96e5b7`: the four core
specs (`spec/00.md` to `03.md`), the six application specs
(`spec/applications/`), the coordinator's contracts
(`packages/core/src/contracts.ts`), and the commands and change log of the
command-line client (`packages/cli`). Each item was then looked for in
Hushroom's code. Nothing was run against the reference client for this
list. What was missing and has been built since has a list of its own
below. What the web client (`Cordn-msg/cordn-web`) has is under "Other Cordn
clients" above, and is not repeated here.

### What Hushroom does not have

- **More than one device** (`spec/applications/multi-device.md`). The
  command-line client builds it (`packages/cli/src/multiDevice.ts`), and
  its 0.10.0 added the choice between forks, relay hints in a group's
  document, and the list of coordinators a last-resort package is
  published to. Hushroom has the tip,
  the pairing code, and sync of folders and read marks. The plan and the
  decisions it needs are in [multi-device](multi-device.md).

- **A group that moves to another coordinator.** This is a draft on the
  branch `feat/coordinator-handoff-spec`
  (`spec/applications/coordinator-handoff.md`, last changed on 2026-10-02
  and not merged), but the reference code on `master` already carries its
  field: `coordinator_routing`, after `image_url` in a group's settings,
  which names the coordinator in use and the ones the group may fall back
  to. Hushroom keeps those bytes and writes them back when it changes a
  group's settings (`mls/extensions.rs`), and reads none of them. It does
  not follow a group whose admins move it, try a fallback when a
  coordinator stops answering, write the `prev` tags the draft links
  messages with, or look for gaps. A group moved by another client would
  go quiet in Hushroom, which would go on reading and posting at the old
  coordinator. Whether any client makes such a move today was not checked.
  Worth waiting for the draft to be merged before building on it.

- **Blurred previews of media: left out on purpose (2026-12-07).** An
  attachment may carry `blurhash` or `thumbhash` to show while the file
  loads (`encrypted-media.md` section 5). Hushroom carries both through its
  codec (`codec/imeta.rs`), sends neither, and shows neither. The web
  client and the command-line client do the same, so nobody would see one
  that Hushroom sent, and nobody sends one for Hushroom to show.

### Built since, and what each leaves open

These were on the list above when it was made on 2026-12-07 and were
built that day; all of them are in 0.0.7. Each entry says what was built
and then what it still does not do.

- **Calendar events: built on 2026-12-07.** The cards, the form and the
  reminders were tried in the installed app that day by the person it is
  for; the reminders switch and the Events page of the window bar, added
  after, have not been seen on screen by who wrote them
  (`spec/applications/calendar-events.md`, a draft of 2026-11-18). A group
  is its own calendar: an event is a message of kind `31922` (whole days)
  or `31923` (a time), an answer to it is kind `31925`, and its author
  cancels it with a kind `5` that carries the event's `a` tag. A later
  message with the same `d` replaces the event in place. Hushroom reads
  and writes all four (`chat/calendar.rs` and `runtime/calendar.rs` in
  `hushroom-cordn`), with the checks of section 4 and the order of
  revisions (`created_at`, then the cursor). On screen
  (`src/ui/views/calendar.rs`):
  - An event is one row in the conversation, a card with its title, when
    it is, where, its link and description, the three answers (Going,
    Maybe, Can't go) with who gave each, and for its author Edit and Cancel
    Event. A changed event stays one row and says "changed"; a cancelled
    one stays, marked, and takes no more answers. An event that breaks the
    format's rules is a line that says it could not be read.
  - "New Event" is in the + menu beside the message box, under Create Poll.
    The form takes a title, All day, a start and an end, a location, a link
    and a description. A day is chosen from the kit's calendar
    (`DatePicker`), and a time from two lists, the hour and the minute in
    steps of five: the kit's `TimePicker` steps a minute at a time. A new
    event starts at the next full hour and lasts one; moving the start
    moves the end with it. The first build gave the minute list a box too
    narrow for two digits, which the kit then shows as `…` whatever is
    chosen, so that a chosen minute looked as if it had not been taken; the
    three boxes are now the kit's small size and as wide as what they name
    (`HOUR_LIST_WIDTH`, `MINUTE_LIST_WIDTH`). That cause was worked out
    from the kit's sizes and not seen on screen.
  - The members pane has an Events tab between Members and Details: what
    is coming up in the open group, by day, with its own "New Event".
    Choosing an event goes to its card.
  - The window bar has an Events button beside the Inbox's, with a count
    of what is coming up, which opens the Events page in the
    conversation's place (`src/ui/views/events_page.rs`): a calendar of
    every group's events, past and to come, by month, week or day. It is
    laid out as the web client's group calendar is (`GroupCalendar.svelte`,
    read on 2026-12-07): a month is a grid of days with a dot for each
    event, up to three, above the events of the day chosen, and a week and
    a day are lists. An event's row has its title, its hours, its group,
    this account's answer and how many answered what; choosing it opens
    its card in place, with the answers and, for its author, Edit and
    Cancel Event, and the arrow beside it opens its group at its row. One
    that is over is shown fainter. Where it differs from the web client's:
    it is of every group, with a list to narrow it to one, where theirs is
    of the one group; each of the three ranges has steps back and on,
    where theirs steps through months only; weeks start on Sunday whatever
    the system says, as the kit's calendar in the event form does; and an
    unanswered event shows its answers once opened, not on its row. "New
    Event in …" posts to the group the page is narrowed to, or else to the
    conversation it was opened over, on the day chosen. Escape, the button
    again or choosing a conversation closes it. The button is in the
    window bar and not in the side navigation on purpose, so that it stays
    where it is if the side navigation is one day laid out as the web
    client's is (see "Ideas raised and not started"). The page is fed by
    the read of each group's events that the reminders make
    (`Event::Calendar`, kept in `AppState::calendars`), which now follows
    an event, an answer or a cancellation by under a second and not by up
    to half a minute. A group whose events have not changed is not read
    again, so the names of who answered are as they were at that read. A
    floating panel listing only what is coming up was built first the same
    day and replaced by the page before it was released.
  - A reminder comes ten minutes before a timed event starts, as a desktop
    notification titled with the group and a sound, for an event this
    account answered Going or Maybe to, or posted and did not answer Can't
    go (`cordn_chat/reminders.rs` in `hushroom-core`). It is this device's
    alone: nothing is sent, and the web client has no reminders. It comes
    whether or not the group is muted or open on screen. "Event Reminders"
    under Settings, Notifications turns reminders off by themselves, banner
    and sound; with desktop notifications off the sound still comes, as a
    message's does; with message text hidden the banner says only that an
    event is about to start. Hushroom looks every half minute, so
    an event answered or posted inside its last ten minutes is reminded of
    within that. Each group's events are read once at sign-in and again
    when an event, an answer or a deletion arrives in it.

  Answers and cancellations no longer raise a group's unread count; an
  event and each change to it do. What it does not do:
  - **A grid of hours.** The Events page's week and day are lists, as the
    web client's are, not columns of hours with an event drawn as long as
    it lasts. A month's day shows dots, not titles.
  - **The Events page with the system's title bar.** Its button is in
    Hushroom's own window bar, which that setting takes away; the rail has
    a button for the Inbox and none for Events.
  - **A cancelled event on the Events page.** It stays in its
    conversation, marked, and is left off the page, as on the web client.
  - **Reminders only while Hushroom runs**, and with nothing to set but
    on or off: not how long before, not which events, and none for an
    all-day event,
    which has no moment to come before. What was reminded of is not kept,
    so closing and opening Hushroom inside an event's last ten minutes
    reminds of it a second time; an event whose start is moved is reminded
    of again on purpose. A reminder is not shown inside the window, only
    by the desktop.
  - **An all-day event's last day is chosen as the last day**, not as the
    day after it, which is what goes over the wire.
  - **An event cannot change between all-day and timed** once posted: the
    two are different kinds, and so different addresses. Cancel it and post
    another.
  - **A cover picture** cannot be set. One set by another client is kept
    when the event is changed, and is not shown.
  - **Time zones.** A time is sent with this device's zone and shown by
    the reader's clock; the author's zone is not shown. A zone's name is
    checked for its shape only, where the web client checks it against the
    list of zones.
  - **Reactions, pins and forwarding** are not offered on an event's row;
    a reply is.
  - **An answer cannot be taken back**, only changed for another: the
    format has no "no answer".
  - **Reviving a cancelled event** from Hushroom: a later version from
    another client revives it here, and Hushroom offers no Edit on a
    cancelled event.
  - It was run between two Hushroom accounts on the test relay
    (`tests/calendar.rs`) and through the app's backend
    (`application/tests/cordn.rs`), not against the web client.
  - **Where it and the web client would disagree**, from reading the web
    client's `calendar.ts` on 2026-12-07; none of it was tried:
    - Someone other than the author sends a cancellation after the
      author's. Hushroom ignores it, as section 6 says, and the event stays
      cancelled. The web client keeps only the latest cancellation for an
      address before it looks at who sent it, so there the event comes
      back. Worth reporting to `Cordn-msg/cordn-web`.
    - A time written as `1.7e9` or `1700000000.0`, which the web client's
      `Number()` takes and Hushroom refuses, and an all-day date in a year
      before 0100, which Hushroom takes and the web client refuses. Neither
      client writes either.
    - A link with a control or direction-changing character in it, which
      Hushroom refuses for what it would look like on a card.
  - A changed event or answer is stamped one second after the one it
    replaces when that one's time is ahead of this device's clock, since
    the later of two by their own times is the one that stands.

- **A key package for one invitation: built on 2026-12-07.** The Key
  Packages page makes one ("Make One-Use Package"), as the command-line
  client's `gen-kp` does without `--last-resort`. A coordinator hands a
  one-use package out before the last-resort one, and it is marked used
  when the invitation made with it is accepted (`runtime/inbox.rs`).

- **Taking a key package back: built on 2026-12-07** (`kp_remove`,
  spec/00 section 12). The Key Packages page removes one package, and
  signing out takes back every package this device holds
  (`withdraw_key_packages` in `runtime/key_packages.rs`), so that nobody is
  invited through a device that has stopped reading. A package another
  device published is left alone. Signing out waits four seconds at most
  for the coordinators; one that does not answer keeps its packages. The
  packages stay in the account's store, and signing in again publishes
  the same last-resort package. **Not handled:** a one-use package made
  for a request to join is taken back with the rest, so a request still
  waiting when its sender signs out cannot be approved, and has to be
  made again.

- **Asking for one account's key packages: built on 2026-12-07** (`search`
  on `kp_list`, in `@cordn/core` 0.8.0 of 2026-12-03). Hushroom names its
  own account when it asks what a coordinator lists (`kp_list_own` in
  `contextvm/coordinator.rs`), under the account's own key, which already
  publishes the packages and so gives away nothing more. It no longer
  reads every account's list. A coordinator from before `search` answers
  with everyone's, and what is not this account's is dropped. The call
  that lists every account (`kp_list`) is still there for
  `examples/probe_coordinators.rs` and is not used by the app.

- **A group's picture and icon: built on 2026-12-07, not seen on screen.**
  A group's emoji, or its picture once fetched, stands where the `#` did
  in the sidebar and the header, and heads the Details card (`group_mark`
  in `src/ui/views/group_details.rs`). An admin sets both in Edit Group:
  one emoji or letter, and a web address for the picture, as the web
  client has it; there is no upload. An address that is no `https://` or
  `http://` one is refused when set and not fetched when read, so a
  `data:` picture another client stored is not shown. A voice channel's
  icon is the word that makes it one (`is_voice_icon` in
  `cordn_chat.rs`), so its icon is neither shown nor offered for change.
  Saving the form with nothing changed no longer makes a commit. Fetching
  the picture tells its host that this device has the group, as fetching
  a profile picture tells that host; nothing turns it off.

- **Mended on 2026-12-07.** A `cordn1` link that names its group or its
  coordinator twice is refused, as `group-ref.md` section 5 asks
  (`group_ref.rs`). A message, a change to a group, or the invitation a
  change owes that is over the 1 MiB a coordinator takes is refused before
  anything is stored or sent, with a sentence that says so (`payload_fits`
  in `contextvm/coordinator.rs`); a refused message spends nothing of the
  group's keys. The limit is the reference server's and not the protocol's,
  so a coordinator that took more would be held to 1 MiB by Hushroom. A key
  package is a few hundred bytes and a group id comes from a link that
  cannot carry more than 255, so neither is checked.

### What Hushroom has

Each found in the code. `tests/interop_reference.rs` runs joining a group
from either side, messages, the live stream, a last-resort package used
twice, a change of admins, competing commits and files against the
reference client and coordinator; the rest of this list is not run
against them.

- All eleven coordinator calls by the names in `contracts.ts`, with reads in
  pages that follow the coordinator's `next`, acknowledgements and groups
  split at 500 to a request, and the live stream read as lines whatever
  the chunks (`contextvm/coordinator.rs`, `contextvm/records.rs`).
- Sealed payloads (spec/03), the message envelope with its id and its
  sender checked (spec/02), and the group settings extension with its
  admins (spec/01).
- Invitations with the `after` hint, and requests to join: sending one from
  a link, letting someone in, declining, and acknowledging.
- Encrypted media as `cordn-em-v1`, and `cordn1` group links.
- A published key package is checked against its signer before it is used
  (spec/00 section 9).
- Requests to a coordinator are gift-wrapped by default
  (`contextvm/client.rs`), which the command-line client does only when
  told `--transport-encryption required`.

### Where Hushroom differs on purpose

- **Keys of earlier epochs are kept.** spec/03 section 8 has a client keep
  no key of an epoch it has left, and gives the reading of late messages
  to the multi-device documents. Hushroom keeps what opens the five last
  epochs (`RETAIN_EPOCHS` in `mls/group.rs`, and
  [architecture](architecture.md)), so that a message sent just before a
  change still opens without those documents. It is one of the decisions
  listed in [multi-device](multi-device.md).

### Not for a desktop client

The command-line client's daemon, its folders of messages to send and
received for other programs to read, its use as a library, and everything
about running a coordinator (`packages/server`, the Docker image, its rate
limits).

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

- **A side navigation laid out as the web client's is.** Raised on
  2026-12-07 by the person Hushroom is for. Hushroom's is Discord's: a rail
  of coordinators, and beside it the groups of the one chosen. The web
  client lists every group in one column, which the person sorts into
  folders of their own, whatever coordinator each group is on. The idea is
  to let the person choose between the two. Hushroom already reads and
  writes the folder list (`chat/folders.rs`) and shows its folders as the
  headings of a coordinator's groups, so what is missing is the one column
  across coordinators. Nothing is designed. What is
  reached from the window bar (the Inbox, Events, Settings) would stay
  where it is under either.

- **Event cards laid out as Discord's are, and a link to an event.** Raised
  on 2026-12-07 by the person Hushroom is for, with screenshots, and set for
  the release after 0.0.7. The card: a line with the date and time, who
  posted it and how many are going at the top right, the title large, the
  description, and along the bottom the place or link at the left and a
  menu, Copy Link and the answer at the right. Cordn has three answers
  (Going, Maybe, Can't go) where Discord has one, and the card has to keep
  the three. The link, as decided that day: a web link in the style the
  person chose for invitations under Settings (cordn.net, staircase.chat or
  their own prefix), `<prefix>/chat/<group code>/e/<event id>`, which is the
  address the web client opens an event at. Not a bare `nevent`: an event
  is encrypted in its group and never reaches a public relay, so a `nevent`
  shows nothing in another Nostr app and cannot tell someone outside the
  group which group to ask to join. Pasted into a chat in Hushroom, the
  link should show the event's card to a member of that group, and to
  anyone else a card for the group with a way to ask to join; the link
  carries the group's code and the event's id and nothing the event says.
  What is there to build on: `links::message_share` makes such a link but
  only for the instance's own origin and nothing calls it; the link reader
  understands one (`GroupTarget::Message`) and nothing acts on the message
  it names; `Listed::item` is the row to jump to; `AppState::calendars` has
  every group's events to find the one linked.

## Leftovers found and not fixed

**Starting Hushroom again on Wayland.** A second launch now raises the first
window. On Wayland a window may be raised only with the launcher's activation
token; the second process sends it and the first ignores it
(`instance::give_next_window` and `tray::take_activation_token` have no
callers). The compositor may only flag the window as wanting attention.

**"Minimize to System Tray on Close" minimises.** The setting is offered on
Linux and Windows, where there is a tray icon. With it on, the close button
Hushroom draws in its own window bar calls `minimize_window`
(`src/ui/views/window_bar.rs`): the window goes to the taskbar, not out of
sight behind the tray icon, and a close that comes from the system (a
keyboard shortcut, the taskbar's menu) still quits
(`on_window_should_close` in `src/ui.rs`). With the system's title bar
turned on there is no such button, so the setting does nothing. Read from
the code on macOS, where neither the setting nor the button is shown;
nobody has tried it.

**Found on 2026-12-08, while the pages on [keybinds](keybinds.md) and
[the tray](tray.md) were written again from the code.** Each was read, not
seen, and none is fixed:

- **A `hushroom:` link opens nothing.** The Windows installer and the Linux
  desktop entry register that scheme for Hushroom and no other. A link under
  it is taken as a link and then dropped, because `written_link` in
  `src/main.rs` has a place only for `cordn1…`, `nostr:` and the web links
  of cordn.net and staircase.chat. Hushroom starts, or shows its window,
  and that is all. Either the scheme should carry a group link, or it should
  not be registered.
- **Escape does not stop the recording of a keybind,** and the page gives no
  other key that does. Escape is not a key that can be recorded, and while
  something records, such a key is taken and dropped
  (`handle_recorder_key` in `src/ui/views/mod.rs`). Pressing the record
  button again, or closing Settings by its button, stops it.
- **Keybinds fire while one is being recorded.** `keybinds::pause` is there
  to stop that and nothing calls it, so pressing a toggle's keys to record
  them toggles it.
- **Mouse 4 and Mouse 5 cannot be recorded.** The Windows hook still runs a
  keybind that holds one, and nothing in the window records a mouse button
  (`Key::mouse` and `handle_gpui_mouse` have no callers outside tests).
- **A modifier is always recorded as the left one,** since GPUI does not
  say which side was pressed, and a key outside the table in
  `map_gpui_key` (the number pad, F13 and above, the media keys) cannot be
  recorded at all. Whether GPUI's name for a key follows the keyboard
  layout was not looked up.
- **The Keybinds page does not say which keys a Wayland desktop gave a
  keybind.** It is worked out (`Status::given_note`) and not shown.
- **The window's size is not remembered.** A start reads `window` from
  `layout.json` and nothing writes it.
- **The sign-in entry is not kept up.** `autostart::refresh`, which wrote
  it again at each start so that a moved folder or an update kept it
  working, has no caller, and a failure to write the entry is not shown.
  `--background`, which the entry passes, no longer starts without a
  window: there is no start into the tray.
- **Nothing is done with whether a tray is there.** The Linux icon notes a
  watcher coming and going and nobody reads it.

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

**Docs.** Every page in `docs/` was read against the code on 2026-12-08.
[packaging](packaging.md), [the tray](tray.md), [keybinds](keybinds.md) and
[Windows](windows-beta.md) described the earlier client and were written
again from the workflows and the code; the others were corrected. None of it
was tried on Linux or Windows: those four pages say what the code does
there, and each lists what nobody has seen.

**What a release lost with the earlier packaging.** The workflows that build
a release replaced scripts that did more (read from both on 2026-12-08;
[packaging](packaging.md#left-from-the-earlier-client)):

- **No notices of third-party code.** The earlier packages carried the
  licences and notices of what they were built from and a list of it. A
  Hushroom release carries Hushroom's own licence and nothing for LiveKit's
  libwebrtc, the fonts or the crates. Worth a look by someone who knows
  what those licences ask of a binary.
- **Nothing holds the Linux build to an older glibc.** It is built on
  `ubuntu-latest` and uses the system's libraries, so it needs a system at
  least that new, and which distributions it runs on has not been tried.
- **`appimagetool` is fetched as its "continuous" build at each release,**
  with no version and no hash to hold it to.
- **The AppImage carries no update information,** so AppImage managers do
  not find a newer release. Hushroom's own update does.
- **Nothing puts the desktop entry in place for an AppImage,** so a Wayland
  desktop shows no icon for its window unless an AppImage manager made the
  entry. The code that wrote it at each start (`src/desktop_entry.rs`) is
  reached only from the link switch that is no longer shown.
- **`--renderer gpu|software` and `gpu_rendering` in `layout.json` are read
  and do nothing.** `--help` still lists the argument.
- **The comments at the top of `packaging/windows/hushroom.iss`,
  `src/build_info.rs`, `src/update/install.rs` and `src/protocol.rs`** still
  describe the earlier client: Inno Setup 7 under Wine, `yapfast --version`,
  two installs that replace themselves where there are three, a switch for
  Discord's links.

**Nix.** `scripts/check` and `scripts/warm-worktree` enter
`nix develop path:./nix` by themselves when `nix` is installed, as
`scripts/build-appimage` among the packaging scripts does. That shell
is the earlier client's and has not been tried with Hushroom, so on a
machine with Nix the check may fail before it starts. The commit hook no
longer does: it runs `scripts/check-format` with the tools installed.
