# Open work

What was looked at and deliberately left, so it can be picked up without
finding it all again. Each section says what is known and what is undecided.
Every file and function of Hushroom's named here was looked for again on
2026-12-08 and found, and the list was gone through once more on
2026-12-30, when the newest release was 0.1.7. A section's own dates say
when what it claims was last seen to be true.

Only what is outstanding is listed. What was built and has nothing left
open is in the notes of each release (`docs/releases/`) and in
[architecture](architecture.md); what Hushroom has of the Cordn specs, and
what it leaves out or keeps on purpose, is in
[Cordn coverage](cordn-coverage.md). Finished entries were taken out on
2026-12-08, and the history of this file has them.

## Message search

Built on 2026-12-06 and in every release since 0.0.6: the search box in a
conversation's header searches that conversation in memory
(`Application::search`) or, with the switch at the top of the results, every
conversation's stored messages (`cordn_chat/search.rs`), which are sealed
column by column and so read and matched one group at a time.

**Not tested, and not seen on screen**

- The pass over a real account's store, which needs a signed-in runtime.
  Reading and matching 50,000 made-up messages in 20 groups took 0.34 s on a
  build with `--profile fast`, and it runs once for each character typed.
- The panel itself was not opened in a running build by who wrote it: the
  switch between "This chat" and "All chats", the conversation's name on
  each result of every conversation, a result's day beside its time, and a
  long message cut to its first six lines.
- **Jumping to a message.** Two faults in how the window carries out a jump
  were corrected on 2026-12-06 by reading the code of the window and of
  GPUI's list (`NO_JUMP_SEEN`, and a timeline that stops following its
  newest message before it reveals another), and a jump into a Cordn room
  that is not open was given the order the application expects (`on_around`
  in `cordn_chat/commands.rs`). There is no test that scrolls a window. To
  try: search, click a result at the top of a long conversation, and see
  that the timeline moves to it; then the same from "All chats" into another
  conversation, from a pinned message, and from the quote above a reply.

**What it does not do**

- The list of every conversation's results is as the backend last read it:
  a message edited or deleted in a conversation that is not open stays
  listed until the query changes or that conversation is opened, and one
  that came since is not added until then.
- A message that arrives and matches between the backend reading its group
  and the open conversation's timeline holding it is taken out of the
  results as if it were gone, until the query changes. It needs a message
  to land inside a pass that takes a fraction of a second.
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
were postponed on 2026-12-04, to revisit as Cordn features; the list was
checked again on 2026-12-30.

Messaging a person with whom there is no DM yet was built on 2026-12-12:
`CordnCommand::StartDm` opens or makes the conversation, offered by the
New DM dialog, the people directory, the right panel and a profile's card.
What is left of it: `Action::MessagePerson` still does nothing where no DM
exists (`message_person` in `application/rooms.rs`), which the "Message"
item of a voice participant's menu reaches.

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

Built on 2026-12-06 (`src/notify_macos.rs` and the `Effect::Notify` arm in
`src/ui/store.rs`); banners were seen arriving from a bundled build on
2026-12-07. It posts only from an app bundle with a bundle id, so the build
from a checkout shows nothing. The points below have not been gone through
one by one:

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

Since 2026-12-06 the task that reads a coordinator's stream is started again
when it panics, after a pause that grows from two seconds to five minutes
(`supervise.rs`), and a panic while the account's store is held no longer
breaks every later use of it (`locks.rs` in the Cordn crate).

What it does not do: a record that makes the reader panic every time is
met again at each new start of the task, since the place in the stream
moves only past records that were handled, so each run gets as far as that
record and no further. Each start is a line in the log and nothing on
screen. No such record is known; the tests feed damaged input to the
decoders and to a live group for this reason. The other long-lived
tasks (the watch on paired devices, look-ups of referred-to events) are not
kept running this way; a panic in one ends it until the next start.

## Newer releases, and updating from inside the app

How Hushroom looks for a release and installs one is in
[packaging](packaging.md#newer-releases). Left open on 2026-12-08 and
looked at again on 2026-12-30, when the newest release was 0.1.7, most
pressing first:

- **An update installing has been seen only on Windows,** by one user
  outside the project who reports **Update and Restart** working there
  ([Windows](windows-beta.md#what-one-user-reports)). Nobody working on
  Hushroom has seen one install on any system. Releases carry a signature
  made
  with Hushroom's own key since 0.0.6, and 0.0.7 (2026-12-08) is the first
  release a released copy could move to. The signature on 0.0.7's
  `SHA256SUMS.txt` was checked by hand against `packaging/keys/stable.pub`,
  and the tests cover which file is chosen, the signature and the checksum
  (`src/update.rs`, `src/update/`). Pressing **Update and Restart** in a
  released copy has not been done on any system: the download, the app
  bundle put in place on macOS, the AppImage renamed over itself, the silent
  run of the Windows installer, and the new copy starting. To try: in a
  released copy from 0.0.6 on, Settings, About, **Check for Updates**,
  then **Update and Restart** once a newer release is out. On macOS, see
  also whether the keychain asks for the login password after it (the next
  section) and whether notifications stay allowed.
- **The Windows files of a release have not been started by who wrote
  this.** The Linux files now have: the tar.gz and the AppImage of the
  0.1.7 release candidates and of 0.1.7 itself were installed and used on
  Ubuntu 24.04 under Wayland, where dragging, resizing, the panel icon and
  the self-installed menu entry were checked, and the same fixes were
  verified on macOS. CI builds and tests on Windows and the release
  workflow packages it, but nobody working on Hushroom has started one of
  its Windows files.
- **Looking when it starts, on by default, has not run in a release.** It
  has been in every release since 0.0.8, through 0.1.7. A build from a
  checkout keeps it off, so only the tests have run it: the default for
  each kind of build, a choice that is kept, and a `layout.json` from 0.0.7.
  An install that had the earlier switch off looks from then on, since that
  switch could not tell "off" from "never asked"; the notes for 0.0.8 say
  so.
- **Someone on 0.0.7 or earlier is not told of the releases since** unless
  they turned the look on themselves. The notes of 0.0.8 say how to ask by
  hand; a line on 0.0.7's release page was thought of and not written.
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
  Service calls in `src/keychain.rs` have been compiled by CI. On Windows,
  one user outside the project has run sealing releases since 0.0.7,
  restarted and updated, and reports no problems
  ([Windows](windows-beta.md#what-one-user-reports)); nobody has started a
  build that seals on Linux, or looked at the credential on Windows. Check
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
- **A folder that 0.0.5 or earlier left half copied from Umbra,** with
  an account folder and a cut key file, is reported as a damaged or missing key.
  Nothing copies another client's folder any more; the way out is the
  "Start over on this device" row and a backup file.
- **The sign-in screen's saved-identity picker** was driven end to end on
  Linux under headless Wayland for 0.1.5 — multi-account creation, parking,
  in-place switching, sign-out and locked-account set-aside — but not
  looked at on a real locked account on a real desktop: locked rows come
  from `inspect_account_dir` in the Cordn crate. Manual checking remains
  for picker scrolling, a locked row's reason and Set Aside, and the
  per-identity picture cache (`HushroomStore::saved_pictures`).
- **Two windows on one account are not kept apart.** Several windows of
  one install share the data folder and its accounts; nothing stops two
  of them opening the same identity at once, the race
  [development](development.md#try-it-without-an-account) warns about.
  Per-account window locking is deferred.
- **A damaged account record reads as a wrong key.** `CordnStore::open`
  refuses a key that does not open the saved account, and cannot tell a
  damaged `secret_enc` from another key — the picker now shows such a
  folder as Locked with the reason inspection found, but opening it still
  fails the same way. The same refusal now meets a folder
  where Umbra 0.0.4 or earlier made a new `master.key` beside an old
  database: signing in used to replace the account there.

## What a message makes Hushroom fetch, and the image viewer

How references and their media are fetched is in
[architecture](architecture.md). Left open on 2026-12-05, and the claims
below were looked for in the code again on 2026-12-23:

- **Seen working, and not.** On macOS the person whose app this is has
  dragged a zoomed picture in the viewer and seen notes and articles show as
  cards (2026-12-05). Nobody has yet looked at a card's pictures and videos,
  at the short links in the text, or at any of it on Windows or Linux. The
  fetching was run by hand against the public relays and one media host: a
  note with a 40 MB video came back, video and all, in about six seconds.
- **A tall video or picture enlarged, corrected on 2026-12-07 and not seen
  on screen.** The enlarged video player and the picture viewer now draw
  the frame into the box as it is (`contained` in `src/ui/image_view.rs`);
  before, one taller than wide was cut off top and bottom. The cause was
  read from GPUI's code and what is tested is where a picture is put inside
  a box. To check: enlarge a phone's video and open a phone's photo.
- **A photo zoomed past its viewing size is decoded again larger
  (2026-12-13), not seen on screen.** The viewer holds a picture at
  1920 by 1200 at most (`VIEW_WIDTH`, `VIEW_HEIGHT`). Zoomed past 100% so
  far that this copy would be stretched on the screen's pixels, the picture
  in front is decoded again, off the window's thread, with its long side
  as many pixels as it is drawn across, in steps of 512, at most as large
  as sent and 4096 (`sharper_side` in `src/ui/image_view.rs`,
  `Viewer::sharp`), and to 12 Mi pixels at most (`SHARP_VIEW_PIXELS`), so
  a square photo is held at 3547 a side. It is made into the window's own
  image as it is decoded, off the window's thread (`set_shown_pixels`), and
  drawn from outside the image cache, so it is held once, 4 bytes a pixel:
  48 MiB at the most, and as much again for its texture on the GPU. One
  decode runs at a time, whichever picture it is of and even across
  closing the viewer; the largest asked for meanwhile is decoded next. It goes when another picture comes to the
  front or the viewer closes, at a frame asked for then. A sealed photo is
  read from the media cache; a picture a message links to is fetched from
  its host again. At 100% on a Retina screen a large photo is
  still drawn from the smaller copy, a little soft; decoding it larger
  there too would cost that memory for every photo opened. To check: zoom
  a phone's photo to 300% and see it sharpen a moment after.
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
- **Remote content has two switches, and they leave some of it out
  (2026-12-12).** Settings → Preferences has cordn.net's "Auto-load media"
  and "Load avatars and banners". With the first off, attached pictures and
  the pictures a message links to wait for a Load button, and custom emoji
  in messages show as their shortcode; with the second off, initials show in
  place of profile pictures, group pictures and banners. A picture you sent
  shows without the button, read from the copy this device kept in its media
  cache as it sent it (`PreviewJob::Kept` in `cordn_chat.rs`); one a linked
  device sent, or whose copy the cache let go, waits like the rest. The events a
  message refers to are still fetched from relays as it shows, and a video
  still loads when it is played. Each tells that server an address and a
  time.
- **A link that is refused does nothing.** Only a plain web address is
  opened (`open` in `src/ui/browser.rs`); an address with a name before the
  host or an unseen character in it leaves a line in the log, and the
  person who clicked is not told why.
- **What a system's save box does with a sender's file name was not
  tried.** The name is cleaned before it is offered (`shown_file_name` in
  the Cordn crate's `codec/imeta.rs`), tested on names only.
- **A save cut short by a crash leaves a hidden file.** A saved attachment
  is written to `.hushroom-*.part` beside the chosen name and renamed when
  done (`part_file.rs` in the Cordn crate); if Hushroom is killed partway,
  that file stays, the owner's alone, and a synced folder such as iCloud
  Drive or Dropbox may copy it. Nothing clears it at the next start.
- **A reference opens on njump.me.** That page is someone else's, and opening
  it tells them which event was opened. It is the same page the Git cards
  use; one constant each in `chat_markdown.rs` and `reference_cards.rs`.
- **A person mentioned inside a referred-to note is named only if their
  profile is already known,** in the note's card and in the quote above a
  reply, a notification's text, the bar over the composer and the forward
  box, which read as the message does since 2026-12-06
  (`cordn_chat/snippets.rs`, `reference_text.rs`). Those four were tested
  on the text and not seen on screen.
- **Audio and other files a note links to are not shown,** only pictures and
  videos, and a picture shows its first frame if it moves.

## More than one device

Decided on 2026-12-05 that Hushroom should support it. Stages 0 to 4 of
the plan in [multi-device](multi-device.md) are built: linked devices
share the groups and their state through the tip, as Cordn's multi-device
spec has it, and Settings says what linking cannot undo (a linked device
cannot be removed short of a new account) and asks that the pairing code
be kept private and the account not be used on a device with sync off.
The parts of stage 5 are built too, with what is left of each listed in
[multi-device](multi-device.md): the account's one last-resort key
package, shared through the meta document, so an invitation opens on
whichever linked device reads it; deleting old documents from the media
servers; and making a new pairing code when one has leaked. A backup restored on a second device is
still a copy of the account, not a linked device: pairing is what links
it.

- **A message from another member's two devices at one key number** (spec
  10.1; possible once that member uses one account on two devices, as
  cordn.net allows) is still taken as a lost message: the timeline says so
  and the group is marked stale until a message opens, though this device
  is not behind for it. A message from this account's own other device is
  no longer counted so (2026-12-12). Left for stage 3, where messages that
  will not open are handled as the spec has them.

Left open in merging a backup, found by a review on 2026-12-06, looked
for in the code again on 2026-12-23 and still not fixed, because each
needs the backup to say more than it does:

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
they change and once a week. `cargo-deny` is not installed where this is
written, so before a push the lock file is checked by asking osv.dev
instead.

What the advisory database still lists for `Cargo.lock` (asked of osv.dev
on 2026-12-06, for the 819 packages from crates.io; what was updated since
is not listed):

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
- **No fix that fits: `zbus` 5.19.0** (a crafted D-Bus message with an
  unknown header field can cut a program off from the bus; a local denial
  of service, patched in 6.9.0). The 6.x line is updated; the 5.x line is
  named by `accesskit_unix`, `ashpd`, `atspi`, `oo7` and `ksni`, none of
  which has a release on zbus 6 yet. Ignored in `deny.toml`.

Licences and duplicate versions of one crate are not checked.

## Other Cordn clients

- **A message posted without the group's seal is not read,** since
  2026-12-06: it shows as the "could not be decrypted" line, like any
  payload the keys do not open. The spec has every payload sealed and the
  reference client has sent none bare since its 0.5.0. **Not checked:**
  whether any Staircase or Umbra build still in use sends bare messages.
  Neither is in this repository.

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
  was tried between an old build and a new one. Nothing reads the old
  names, on purpose.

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

- **A commit of this device's that the others refuse (2026-12-06).** Every
  client refuses a commit that adds or removes a member or changes the
  settings unless an admin made it; the coordinator cannot read a commit
  and stores it all the same. A member who was no admin invited someone
  from Hushroom in a group of thirteen on `cordn.net`, and Hushroom went
  on alone for 35 minutes. Inviting and letting someone in are now refused
  for a member who is no admin, before a key package is taken
  (`require_admin` in `mls/codecs.rs`), and the Invite buttons in the
  header's box are off for them (built, not seen on screen). Left open:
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

- **A group's details, its admins and its sync state.** Making a member an
  admin or taking that away from the member's menu, and the Details tab
  beside the member list (`src/ui/views/group_details.rs`) with **Sync Now**
  and **Clear Notices**, came in 0.0.7. 0.1.2 added the Group Details
  dialog, opened from a group's name in the chat header, which was seen on
  screen on macOS on 2026-12-15; its banner's menu was not tried. Approving
  join requests by itself, per group, has been built since 2026-12-12
  (`CordnCommand::SetAutoApprove`), with its switch in both places. Set
  beside the page the reference web client has
  for each group (`src/routes/chat/[id]/info` in `Cordn-msg/cordn-web`),
  not done, each a piece of its own:
  - **Asking to be let back in.** The web client's "Ask to rejoin" sends
    the group's admins a request that replaces this device's place in the
    group, and its "Repair this chat" replays the stream from a saved
    state. Hushroom keeps no earlier states of a group to replay from, and
    whether it takes an invitation into a group it still holds has not
    been tried. This is the way back for the member described above.
  - The list of saved states and the list of each unreadable message, which
    the web client shows under Advanced: Hushroom keeps neither, only one
    line in the timeline for each run of unreadable messages.
  - Making someone an admin or removing them is only in the right-click
    menu, with a line above the member list that says so. The Details tab
    carries a count while there is something on it to look into.

- **Web links in the style of each site (2026-12-08, read from
  `Cordn-msg/cordn-web` and not tried in a browser beyond one page).**
  cordn.net routes by path from its root (`/chat/cordn1…`,
  `/chat/coordinators?c=<nprofile>`) and answers 404 at `/app/`, which was
  seen; Staircase's routes hang off a fragment under `/app/`. An invite and
  a coordinator's link in the cordn.net style are now written as cordn.net
  writes them (`restyle_group_link`, `restyle_coordinator_link` in
  `links.rs`). Left open:
  - **Nobody opened either link at cordn.net.** The forms are the ones its
    own share buttons make, read from its source.
  - **A prefix of the person's own** is taken for a Staircase-like site for
    an invite (`<prefix>#cordn1…`) and for a deployment of the web client
    for a coordinator (`<prefix>chat/coordinators?c=…`). A deployment of
    the web client does not open the first. The setting does not ask which
    kind of site the prefix is.
  - **The staircase.chat forms were not opened either**; they are as
    Hushroom has always written them.
  - `links::profile_link` and `links::message_share` still write only the
    instance's own address, staircase.chat, and nothing calls them.

- **The web client's settings, set beside Hushroom's (2026-12-07, read
  from `src/routes/chat/config` in `Cordn-msg/cordn-web`).**
  Hushroom has the identity, coordinators, backup, devices, media server,
  call service and appearance pages in some form. It has nothing of the
  last four below but most of the chat and media switches; the first
  was built on 2026-12-07:
  - **Key packages: a page and a question since 2026-12-07, neither seen
    on screen by who wrote them.** The Key Packages page
    (`src/ui/views/settings/key_packages.rs`) differs from the web client's
    in three ways: there is no switch for publishing by itself, a one-use
    package cannot be given a label, and a package no device here holds is
    listed as "another device holds it" and not as orphaned. Where a
    coordinator serves a last-resort package this device does not hold,
    Hushroom asks "Use This Device", "Link This Device" or "Not Now"
    before it publishes one; the link choice, added on 2026-12-13, opens
    Settings, Account, where the two devices are paired
    ([multi-device.md](multi-device.md)).
  - **Emoji packs:** adding one by `naddr`, searching relays for packs,
    removing one. Hushroom keeps a collection of saved pictures and has
    no page for packs.
  - **Chat and media switches:** cordn.net's "Show reactions in the
    timeline", which adds a row to the timeline for each reaction as it
    happened, is not built, by choice (2026-12-13): Hushroom shows
    reactions only under the message, always, and has no switch for them. What
    Enter does, folding long messages and turning note cards off came on
    2026-12-13, in a Chat card under Settings → Messages
    (`render_chat` in `src/ui/views/settings/preferences.rs`). Loading media only when asked and hiding avatars and
    banners came on 2026-12-12, as "Auto-load media" and "Load avatars and
    banners" under Messages, Privacy & Media.
  - **On a coordinator's page:** the server's own name and description,
    the groups that use it, its key packages, and fetching invitations
    from it by hand.
  - **Backup:** leaving message history out of an export.

- **Recording a voice note.** Playing one is built — the waveform and
  seeking (`src/ui/views/voice_waveform.rs`, `VoiceMessage`,
  `Action::ToggleVoiceMessage`), read from the `imeta` fields
  `is_voice_note()` and `duration_ms`. cordn.net also records one in the
  browser (`VoiceNotePlayer.svelte` in `Cordn-msg/cordn-web`); Hushroom
  has no capture UI. [Cordn feature
  gaps](cordn-feature-gaps.md) listed playback as missing too before it
  was built; that entry is stale on playback.

## The Cordn repository, set beside Hushroom

Looked at again on 2026-12-15: `master` was at `d4f50a14`, and no file
under `spec/` had changed since the reading below. Looked at once more on
2026-12-23: `master` was at `4b9e6a4`, and `coordinator_routing` — which
the reading below says `master` carries — had been dropped from it on
2026-12-22; the handoff item says where it is now. Looked at once more on
2026-12-30: `master` was at `5ab0964`, which refines the multi-device spec
(the cursor a fast-forward adopts is now the document's own with a
re-fetch above it, a device must not publish a group document while it is
behind, unopenable payloads on a proven line are moved past rather than
held, and chain retention may be bounded by a window). Whether Hushroom's
sync follows these rules has not been checked; they bear on the
multi-device sections above, and the pin CI tests the reference client
against may not carry them.

Read on 2026-12-07 from `Cordn-msg/cordn` at `0a96e5b7`: the four core
specs (`spec/00.md` to `03.md`), the six application specs
(`spec/applications/`), the coordinator's contracts
(`packages/core/src/contracts.ts`), and the commands and change log of the
command-line client (`packages/cli`). Each item was then looked for in
Hushroom's code. Nothing was run against the reference client for this
list. What Hushroom has of them, where it differs on purpose and what
is not for a desktop client are in [Cordn coverage](cordn-coverage.md).
What the web client (`Cordn-msg/cordn-web`) has is under "Other Cordn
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
  and not merged). Its field, `coordinator_routing` after `image_url` in
  a group's settings — the coordinator in use and the ones the group may
  fall back to — was merged to `master` by accident and dropped again on
  2026-12-22 (`4699416` in `Cordn-msg/cordn`), so the draft's branch is
  the only place it is carried now. Hushroom keeps those bytes and writes
  them back when it changes a
  group's settings (`mls/extensions.rs`), and reads none of them. It does
  not follow a group whose admins move it, try a fallback when a
  coordinator stops answering, write the `prev` tags the draft links
  messages with, or look for gaps. A group moved by another client would
  go quiet in Hushroom, which would go on reading and posting at the old
  coordinator. Whether any client makes such a move today was not checked.
  Worth waiting for the draft to be merged before building on it.

### Left open by what was built in 0.0.7

- **Calendar events** (`spec/applications/calendar-events.md`, a draft of
  2026-11-18; `src/ui/views/calendar.rs`, `src/ui/views/events_page.rs`,
  `cordn_chat/reminders.rs`). The cards, the form and the reminders were
  tried in the installed app on 2026-12-07 by the person it is for; the
  reminders switch and the Events page have not been seen on screen by who
  wrote them. The width of the form's hour and minute lists was corrected
  from the kit's sizes, not from the screen. What it does not do, checked
  against the code again on 2026-12-23 — all of it still holds:
  - **A grid of hours.** The Events page's week and day are lists, as the
    web client's are, not columns of hours with an event drawn as long as
    it lasts. A month's day shows dots, not titles.
  - **The Events page with the system's title bar, much narrowed.** Its
    button was in Hushroom's own window bar alone, which that setting takes
    away; since 0.1.6 every rail carries a pinned Events squircle beside
    the Inbox's, with the upcoming-event count, so the page has a way in
    wherever a rail shows. What is left is the window with the system's
    title bar and the rail folded away, where no button reaches it.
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

- **Taking a key package back when signing out: one case not handled.** A
  one-use package made for a request to join is taken back with the rest
  (`withdraw_key_packages` in `runtime/key_packages.rs`), so a request
  still waiting when its sender signs out cannot be approved, and has to be
  made again. A coordinator that does not answer within four seconds keeps
  its packages.

- **A group's picture and icon: not seen on screen.** An admin sets one
  emoji or letter and a web address for the picture in Edit Group; there is
  no upload. Fetching the picture tells its host that this device has the
  group, as fetching a profile picture tells that host; nothing turns it
  off.

### Not run against the reference client

`tests/interop_reference.rs` runs joining a group from either side,
messages, the live stream, a last-resort package used twice, a change of
admins, competing commits and files against the reference client and
coordinator. The rest of what Hushroom has of the specs
([Cordn coverage](cordn-coverage.md)) was found in the code and is run
only against Hushroom itself: reads in pages and requests
split at 500, requests to join and declining one, the `after` hint on an
invitation, the check of a published key package against its signer, and
requests to a coordinator gift-wrapped by default.

## Names left from Staircase

Asked for on 2026-12-08 by the person Hushroom is for: move off the names
Staircase left, with a way across for the two accounts in use (their own,
and one still on 0.0.5). Built that day, in 0.0.8, for every name but two,
which are kept on purpose
([Cordn coverage](cordn-coverage.md#names-kept-from-staircase)). Who else
reads each name was looked up in the code and in `Cordn-msg/cordn-web` and
`Cordn-msg/cordn` (GitHub's code search, which may miss a file); the
Staircase app's own source was not read. What is left to see:

- **The folder `staircase/` is `account/`, and `staircase.sqlite3` is
  `hushroom.sqlite3`.** Tested on stores made by the tests, among them one
  copied while open, as a crash leaves it. Run on one real account, on
  macOS, on 2026-12-08, from a build of the source with a plain key file:
  both were renamed, with the writes a stopped copy had left beside the
  database, and the account opened on its conversations. **Not run** on
  Windows or Linux, on the other account in use (still on 0.0.5), or from
  a release, whose key file is sealed. A copy of the data folder made
  before that start is the way back.
- **`staircase/folders/v1` and `staircase/read/v1` are `hushroom/…`**
  (`md.rs`, `chat/read_marks.rs`): what an account's paired devices derive
  the keys to its folder list and read marks from. Where nothing is found
  under the new name, what is under the earlier one is read and merged, and
  the result is written under the new. **Not run:** sync talks to real
  relays only, so no test reaches this; what is tested is that the two
  names give different keys. A device on 0.0.7 or earlier and one on a
  later release no longer see each other's folders and read marks, and the
  same holds for the Staircase app on that account, which is why the
  pairing box no longer names it.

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
  2026-12-07 by the person Hushroom is for. Built on 2026-12-13 as two
  choices beside the coordinator rail, under Settings › Appearance ›
  Sidebar Layout (`SidebarLayout` in `layout_prefs.rs`, drawn by
  `views/chat_list.rs` and `views/sidebar.rs`). Folder Sections is one list
  of every chat: direct messages, then a section for each folder, then the
  groups in none; a folder's heading is dragged onto another's to reorder them. Folder Rail puts All, DMs, Groups and each folder where
  the coordinators were, beside the chats of the one picked, two lines a
  chat with its newest message (`last_message` on `ChatRoom`, read once a
  group moves, `cordn_chat/rooms.rs`); collapsing it folds the rail of folders away and keeps the list, as Signal does. The coordinator rail stays the
  default. Left: the web client's own look (filter chips across the top
  of one list) was drawn and set aside; no command switches the layout;
  a group is filed from its settings, and direct messages can't be put in a folder, as the web client's can, since
  Hushroom's folder list holds groups only in what it shows (`direct`
  rooms are never given a `category_id`, `cordn_chat/rooms.rs`). Folders made
  on cordn.net don't reach Hushroom (see
  [Cordn coverage](cordn-coverage.md#where-hushroom-differs-on-purpose)).

- **Event cards laid out as Discord's are, and a link to an event.** Raised
  on 2026-12-07 by the person Hushroom is for, with screenshots, and set on
  2026-12-08 for the release after 0.0.8. The card: a line with the date and time, who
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
  only for the instance's own origin and nothing calls it (cordn.net wants
  the path form, as `restyle_group_link` now writes for an invite); the link reader
  understands one (`GroupTarget::Message`) and nothing acts on the message
  it names; `Listed::item` is the row to jump to; `AppState::calendars` has
  every group's events to find the one linked.

## Android

The first public build ships in 0.1.7 as `Hushroom-…-android-arm64.apk`, an
alpha: the full GPUI client and Cordn core on Android, with Keystore
sealing, Camera2 capture, AAudio sound, MediaExtractor/MediaCodec media
and a foreground service for calls. The plan and its phases are in
[ANDROID-PORT-PLAN](../ANDROID-PORT-PLAN.md). What is open, most pressing
first:

- **Nothing on a phone has been driven by the project as a daily
  carry.** Bring-up proved booting, rendering, sign-in and messaging as
  it went, but this build exists for testers: what breaks in real use —
  lifecycle across days, the soft keyboard in every field, scrolling,
  memory — is not yet known.
- **Voice calls are unproven on hardware.** The pipeline is built
  (AAudio, the call foreground service and its audio routing, Camera2
  capture, the WebRTC worker-thread marshalling) and compiles into the
  apk, but no call has been run end to end on a device: capture, playout,
  Bluetooth routing and a call's survival of backgrounding are all to try.
- **There is no push.** A periodic worker syncs every 15 minutes — the
  shortest cadence WorkManager allows — and posts local notifications, so
  a message can wait a quarter of an hour while the app is away. True
  push (FCM, or UnifiedPush for the de-Googled users Obtainium and Zapp
  reach) is an open decision in the plan; the relay-side infrastructure
  for it does not exist either.
- **No in-app updater.** A newer apk installs over the old by hand, or an
  updater such as Obtainium tracks the releases page. Play Store
  distribution is out of scope for v1.
- **arm64 only.** No 32-bit devices, no x86_64 emulator image in the
  release set.

## iOS

Not merged: the port lives on the `ios-port` branch
(`crates/hushroom-ios` plus the `ios/` shell), which builds an unsigned
device `.ipa` for sideloading through AltStore or SideStore. Voice
signaling is proven end to end in the simulator — token grant, the nostr
call announcement, the LiveKit SFU join, the E2EE mic track publishing —
but starting capture crashes the process there: the voice-processing
audio unit's RPC to mediaserverd times out, a documented simulator-only
WebRTC fault real hardware is not expected to share. What is open: the
first voice call on a real device (the .ipa is built and ready for it),
then the merge to `main`, CI signing and a release leg. Until the merge
there is no iOS artifact of any release, on purpose.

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

**Found while mending 0.1.7's sign-in and settings fixes (2026-12-29):**

- **A QR payload past version 14 is still cut without a word.** The
  vendored encoder (`vendor/anthos/anthos-ui/src/qr_code/encoder.rs`)
  covered only versions 1–6 until 0.1.7, which is what truncated the Amber
  sign-in's connection string. It now covers versions 1–14, but a payload
  past their largest capacity — about 450 bytes in byte mode at the lowest
  error correction — is still truncated rather than refused. The
  nostrconnect URI with the default three relays is about 290 bytes, so
  this is headroom rather than a current break; a flow with many relays
  could reach it. The honest fix is to fail loudly, or extend the tables
  further.
- **The vendored modal constrains width and never height.** `ModalPortal`
  in `vendor/anthos/anthos-primitives` clamps a centered panel's width to
  the viewport less a margin and has no height constraint at all, so a
  fixed-height dialog taller than its window overflows it — the Settings
  dialog did, until 0.1.7 sized it from the window instead. Every other
  fixed-size dialog carries the same risk. The primitive should clamp
  height as it does width, or each dialog should size itself from the
  viewport as Settings now does.

**Found on 2026-12-08, while the pages on [keybinds](keybinds.md) and
[the tray](tray.md) were written again from the code; the callers named
below were looked for again on 2026-12-30 and still have none.** Each was
read, not seen, and none is fixed:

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

**What a release lost with the earlier packaging.** The workflows that build
a release replaced scripts that did more (read from both on 2026-12-08;
[packaging](packaging.md#left-from-the-earlier-client)):

- **No notices of third-party code.** The earlier packages carried the
  licences and notices of what they were built from and a list of it. A
  Hushroom release carries Hushroom's own licence and nothing for LiveKit's
  libwebrtc, the fonts or the crates. Worth a look by someone who knows
  what those licences ask of a binary.
- **The Linux build is pinned to Ubuntu 24.04, and both artifacts link
  the system's libraries.** Since 0.1.7 the release builds on
  `ubuntu-24.04` rather than `ubuntu-latest`, so the build host stops
  drifting — but the floor stays as new as the pin, the AppImage's AppDir
  carries the binary and nothing else (no bundled libraries, and glibc
  cannot be bundled), and which distributions either artifact runs on has
  not been tried. A genuinely portable Linux build would have to bundle
  or statically link what it needs.
- **`appimagetool` is fetched as its "continuous" build at each release,**
  with no version and no hash to hold it to.
- **The AppImage carries no update information,** so AppImage managers do
  not find a newer release. Hushroom's own update does.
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
is the earlier client's and has not been tried with Hushroom.

## Cordn.net parity, aimed for on 2026-12-23

The aim is the web client's **settings pages**; its calendar and chat
features are less urgent, and what a desktop cannot have — a dock badge,
a window bar the system's title bar takes away — is not a parity gap.

Two things found while the list was checked, both still open:

- **Direct messages in folders.** The folder document's `move_chat`
  takes any group id, and the overview dialog's folder picker is not
  closed to a DM its person is no admin of, so a DM can be filed — but
  `cordn_chat/rooms.rs` gives a `direct` room no `category_id`, and the
  edit dialog hides the picker for one (`is_dm`), so a filed DM never
  shows in its folder in Hushroom. It would show there on cordn.net,
  whose folders hold chats of either kind. Whether filing one was ever
  seen working end to end is not known.
- **What cordn.net has is as last read on 2026-12-07/08.** Each parity
  item was checked against Hushroom's code on 2026-12-23 and is absent
  there; that the web client still has the feature rests on the
  earlier reading of `Cordn-msg/cordn-web`, not a fresh look.
