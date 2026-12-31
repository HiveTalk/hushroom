# Application core and client UI

Hushroom's Cargo workspace has four library members plus the root `hushroom`
executable, all in one process. The root `hushroom` package is the GPUI desktop
shell and the command-line entry point.
[`crates/hushroom-core`](../crates/hushroom-core) holds application behavior and the
native Cordn backend. [`crates/hushroom-cordn`](../crates/hushroom-cordn)
is the Cordn protocol: Nostr keys and relays, MLS `0x0001` groups,
ContextVM RPC, Blossom media and call announcements.
[`crates/chess-core`](../crates/chess-core) is the in-room chess engine —
rules, session state, NIP-64 PGN and an Alpha-Beta bot — and
[`crates/anthos-chess`](../crates/anthos-chess) its Anthos/GPUI widgets.
A fifth library, [`crates/hushroom-android`](../crates/hushroom-android), is
excluded from the default workspace (it builds for `aarch64-linux-android`
with the NDK, not for the host): the cdylib the Android shell loads, holding
the JNI bridge to the Kotlin side — Keystore sealing, Camera2 capture,
AAudio sound, the sync worker and the call foreground service. The Kotlin
shell itself is the Gradle project under [`android/`](../android).

```mermaid
flowchart LR
    UI[GPUI views and Anthos Kit widgets] -->|Actions| App[Application model]
    App -->|State| UI
    App -->|Effects| Store[HushroomStore event loop]
    Store -->|Commands| Backend[Cordn and voice backends]
    Backend -->|Events| Store
    Store -->|Apply events| App
```

The desktop build is `desktop` + `cordn`, the two cargo features of the root
package; `voice` (LiveKit calls, and the video decoding that shares
libwebrtc's codecs) is separate from `cordn` so that a build can ship
messaging without the libwebrtc binary. The Android cdylib builds with its
own feature set out of `crates/hushroom-android`. Hushroom once carried
Matrix and Discord backends too; they were
removed, and [what is still shaped by them](#what-matrix-and-discord-left-behind)
is listed below.

## Where things live

The interface is Rust on GPUI — crates.io `gpui`/`gpui_platform` `=0.3.0` on
the desktop, and `gpui-mobile` (wgpu/Vulkan) on Android — with components
from `anthos-kit` — vendored under
`vendor/anthos/` as path dependencies and imported as `kit` in `src/`. There
is no `.slint` UI; `ui/` keeps only the assets Rust embeds: `ui/fonts/` (DM
Sans, registered by `src/ui/assets.rs`) and `ui/icons/` (brand and channel
SVGs).

[`src/ui.rs`](../src/ui.rs) opens the root window;
[`src/ui/store.rs`](../src/ui/store.rs) `HushroomStore` is the GPUI entity that
owns everything session-scoped: the `Application`, the `Backend` handle, the
composer `InputState`s, the image cache, devices, keybinds, tray and
notifications. [`src/ui/views/`](../src/ui/views) holds one module per area —
`rail`, `sidebar`, `chat_list` (the sidebar layouts without the
coordinator rail), `timeline`, `composer`, `inbox`, `call_stage`,
`right_panels`, `group_details`, `calendar`, `events_page`, `settings`,
`sign_in`, `dialogs`, `header`, `window_bar`, `message_row`,
`chat_markdown`, `activities` — rendered from `AppState` and
notifying through `cx.notify()`. Shared pieces are in `common.rs`; colours and
styles are `HushroomPalette`/`ClientStyle`/`CustomTheme` in
[`src/ui/theme.rs`](../src/ui/theme.rs). The default theme, Hushroom, and its
light twin are in [`src/ui/hushroom_theme.rs`](../src/ui/hushroom_theme.rs); a
new install starts on it, and an install whose `layout.json` names no theme
stays on Yap, the default before it.

The rest of `src/` is the desktop shell: `main.rs` parses arguments and starts
the runtime, `tray.rs`/`notify.rs`/`notify_macos.rs`/`autostart.rs`/
`instance.rs` are the platform integration, `keychain.rs` asks the system
keychain for the device key, `protocol.rs` handles `hushroom:`/`yapfast:`/
`nostr:`/`cordn1`/`discord:` links (see `link_arguments` in `main.rs`),
`keybinds.rs` maps keys to `Action`s, `paste.rs`/`copy.rs` are the
clipboard, `update.rs` and `update/` look for a newer release and install
one whose signature holds ([packaging](packaging.md#newer-releases)), and
`build_info.rs` is the version stamp.

The Cordn backend is `crates/hushroom-core/src/cordn_chat.rs` and
`cordn_voice.rs`, bridging `hushroom_cordn::runtime::AccountRuntime` into
`chat`'s `Event`/`Command` with `staircase:<group_id>` room ids,
`staircase:coord:<coordinator_pubkey>` server ids and `s:<rumor_id>` item ids.
`cordn_chat.rs` holds the adapter's types and its event loop; its work is
in `cordn_chat/` by area: `commands` (the shared `Command`s),
`account_commands` (the ones only this network has), `accounts` (the
saved identities under `accounts/`), `snapshot`, `rooms`,
`timeline`, `expressions`, `video`, `search` (every conversation's stored
messages), `calendar` and `reminders` (a group's events and the notice
before one starts), `reference_cards` and `snippets` (what a referred-to
event and a quote show) and `key_package_answers` (which reading of a
coordinator's key packages is the latest).
`crates/hushroom-cordn` itself is organized by protocol layer:
`nostr/` (keys, Schnorr, NIP-44, NIP-19/42, relays, profiles, references), `mls/` (the
`0x0001` Cordn group, mls-quartz compatible; its `treekem` module holds the
path-secret rules that both the group and the RFC 9420 test vectors run), `contextvm/` (RPC client,
coordinator, CEP-22/41 contracts, giftwrap), `codec/` (sealed envelopes,
IMeta, NIP-30, backups), `chat/` (kinds, mentions, polls, calendar events, folders, read
marks), `blossom/` (media), `calls/` (call announcements), `group_ref.rs` (the
`cordn1` group reference), `links.rs` (share links), `md.rs` (multi-device
tips and pairing), plus `store.rs` (account persistence) and `runtime.rs`
(the account's operations, whose methods are in `runtime/` by area:
`coordinators`, `groups`, `inbox`, `messaging`, `catch_up`, `commits`,
`calendar`, `key_packages`, `people`, `multi_device` and `backup`).
`supervise.rs` starts a coordinator's reading task again when it panics,
and `locks.rs` keeps a panic from leaving the store unusable.

A group is its own calendar. An event, an answer to it and its
cancellation are messages of the group (`chat/calendar.rs` checks and
orders them, `runtime/calendar.rs` reads and posts them). The adapter reads
each group's events at sign-in and again when one arrives, and hands them
over as `Event::Calendar`; the application keeps them in
`AppState::calendars`, which the Events page, a group's Events tab and the
reminders are drawn from.

Each device keeps one last-resort key package published at each
coordinator, so that it can be invited. Looking for it and publishing it
happen under one lock for each coordinator
(`reconcile_key_packages` in `runtime/coordinators.rs`), since two looks at
once would each find none and each make one. Where a coordinator already
serves a package this device does not hold, nothing is published until the
person says which device invitations should reach
(`runtime/key_packages.rs`, and the Key Packages page in Settings).

A commit this account makes (an invite, a removal, a change of settings, an
approved join request) goes through `runtime/commits.rs`. The state after
the commit is stored before the post, with the commit's bytes and the state
before it. The group's stream then says what became of it: it comes back and
has landed, another member's commit came first and the group goes back and
follows that one, or a whole read does not hold it and the group goes back.
Welcomes are sent only for a commit that landed.

A welcome this account receives is read when the inbox is polled
(`read_pending_welcomes` in `runtime/inbox.rs`): it is opened and checked as
a join would, and the group's id, its name, the member who made the welcome
and the number of members are written beside it, so the invitation says what
it is for before it is answered. Reading sends nothing and leaves the key
package for the join. The inviter is the member whose leaf signed the
welcome's group information; as for every member, the name is the one that
leaf carries.

A join asked for by link is remembered as a sent join request
(`sent_join_requests` in the Cordn store — local to the device, never
exported as backup or sync): the coordinator, the group and the room name
the link carried. When the inbox is next polled, a pending welcome that
matches one of those pairs is accepted without asking, the request is
cleared and the room opens by itself (`accept_requested_welcomes` in
`runtime/inbox.rs`). The match is checked again under the store lock, so a
request stopped meanwhile — or a second poll racing the first — cannot
open a room twice. A welcome that matches no live request, including one
whose wait was stopped after the coordinator already approved it, stays
pending in the Inbox like any other invitation. If the admin is offline,
the request waits; if the Welcome arrived while this app was closed, it
opens the room on the next poll. `stop_waiting_for_join` clears only the
local record and sends nothing to the coordinator.

Each identity keeps its own folder under `accounts/` in the data folder,
named by its public key in lowercase hex: its database
`hushroom.sqlite3`, its key file `master.key` and its media. Earlier
releases kept one account in `account/` (called `staircase/` through
0.0.7). The first start that has the data folder to itself renames the
legacy folders (`adopt_names` and then `adopt_accounts`, in `cordn_chat`,
called from [`src/ui.rs`](../src/ui.rs) before anything opens an
account), each with one rename and the database only after the writes a
crash left beside it are folded in; `adopt_accounts` moves a legacy
account folder under `accounts/` by rename alone, never over a folder
already there, and a start that may not rename, or could not, reads the
account under the earlier names where it is (`target_dir`, and
`database_path` in the Cordn crate). A release from before the rename,
started after it, finds no account and offers to make one; the account
is untouched in `accounts/<pubkey>/`.

A `last-account` file beside `accounts/` names the identity a bare start
resumes. The sign-in screen lists every saved identity instead, the last
used first, each read where its folder keeps it (`saved_accounts` and
`inspect_account_dir` in `cordn_chat/accounts.rs` and the Cordn crate):
one whose key does not open it, or whose folder cannot be read as the
identity it claims, shows locked with the reason rather than another
account's details, and a folder named for one identity whose database
holds another is never opened. A locked identity can be set aside from
that row: its folder is renamed beside itself with a `.set-aside-` stamp,
nothing is deleted, and it opens again only if it is put back and its key
returns.

Sync setup is bound to the identity the same way: a `md.config` that does
not name the account row's public key is never this account's pairing.
What an unbound or foreign config left beside it — the folder document
and the sealed sync bookkeeping — is archived aside when the session
starts, kept, and the account pairs a device again before groups sync
through it.

Switching identities parks the session rather than ending it
(`Command::Park`): every key package stays published, the folder is
untouched, and invitations already waiting are picked up when the
account resumes — a parked account fetches nothing. Signing out is the
explicit end: the device's key packages are withdrawn from the
coordinators first — the last-resort one stays where another device of
the account still needs it — and the `last-account` marker is cleared so
a bare start offers the picker instead of resuming. A store found to
hold another identity's chats or invitations is refused as Locked with
its data kept.

An account with no rooms yet sees a "No chats yet." card in place of the
empty timeline (`render_starter_card` in `timeline.rs`). **Join The Hushroom**
is the only starter-room button (`starter_groups` in the Cordn crate's
`instance.rs`); it sends a join request by link. The other tiles open the
join dialog on a person search, a new group or a pasted link.

Coordinator icons chosen in Settings live in the active identity's
`coordinator-icons/` folder and are never uploaded or synced. The bundled
Cordn logo is used for `cordn.net` unless a local icon overrides it.

The store seals what it keeps (the account's secret key, each group's MLS
state, messages, cached media) with one key, `master.key`, in the account's
folder. That file is itself sealed with a device key that the system keychain
holds: the macOS login keychain, Windows Credential Manager, or the Secret
Service on Linux. So a copy of the data folder alone, from a backup or a
synced disk, opens nothing. [`src/keychain.rs`](../src/keychain.rs) asks the
keychain once at start, before anything looks for a saved account, through
the keychain's own calls, and hands the key to
[`device_key.rs`](../crates/hushroom-cordn/src/device_key.rs), which seals and
opens the file. What follows from that:

- One keychain item, "Hushroom storage key", serves every data folder of this
  user on this device. A folder moved to another device or user account does
  not open there, and Hushroom says so on the sign-in screen instead of
  offering a fresh start over it.
- The item carries that name in Keychain Access, in Windows Credential
  Manager and in the Linux keyring's viewer. macOS is reached through GPUI's
  credential calls; Windows (`CredReadW`, `CredWriteW`) and the Secret
  Service (the `oo7` crate) are called from `src/keychain.rs`, because GPUI
  names what it stores there as Zed's, and a person tidying their keychain
  would take the only key to their account for another program's leftover.
  The Secret Service item is found by its attributes, `application` =
  `org.hivetalk.Hushroom` and `purpose` = `storage-key`.
- A `master.key` written before this was 32 plain bytes. The first start
  that gets a device key seals it in place, with the same file name; the
  sealed form is longer and starts with `hushroom-key-1`, so a version from
  before this refuses it as corrupt instead of making a new key. Copies of
  the folder made before that start still hold the plain key. So does an
  Umbra folder that Hushroom 0.0.5 or earlier copied the account from: it
  was left as it was, plain key included, and removing it is up to the
  person. Hushroom no longer copies or reads another app's folder.
- The first key is made under a lock file, `keychain.lock` in Hushroom's
  default data folder, that every start of this user shares. Windows
  replaces a credential that is written twice, so without the lock two first
  starts could each store a key and leave one of them with a folder sealed
  under a key nothing holds. macOS keeps the first of two writes itself. The
  Secret Service is given a second item instead of a replacement, and every
  read takes the item stored first. Nothing is written where a read found a
  key, and no key is made for a folder that is already sealed: if its item
  is gone from the keychain, the folder stays shut and says so.
- A saved account that its key does not open can be set aside from the
  sign-in screen, after a question: its folder — under `accounts/`, or a
  legacy `account` folder — is renamed beside itself with a `.set-aside-`
  stamp, nothing is deleted, and another identity can then be made or a
  backup restored. An account that opens is never set aside this way.
- The keychain is asked before the main window exists. If no answer has come
  after two seconds, a small window says that the keychain is being waited
  for; there is no time limit, because the person may be typing a password
  into the system's own prompt.
- A key file is written beside `master.key` and moved into its place in one
  step, so a start that stops halfway leaves the old file whole. Writing it
  takes a lock, `master.key.lock`, because with several windows two
  processes share a data folder and would otherwise each make a first key.
  A file that is cut short is reported as damaged, and a database whose key
  file is gone gets no new key.
- A `master.key` that does not open the account the database holds is
  refused before the key file is rewritten or a table is changed. Signing in
  saves the account under
  whatever key the store holds, so a file put in the real one's place would
  otherwise be taken up silently. This is a check against a mistake or a
  crude swap, and no more: someone who can write to the data folder can
  still delete it or replace the whole of it.
- Where the keychain gives no key (a Linux session without a Secret Service,
  a request the person denied), a folder never sealed goes on as a plain file
  that only its owner can read, and a sealed one stays shut until the
  keychain answers. `HUSHROOM_KEYCHAIN=off` keeps Hushroom from asking.
- A build from a checkout does not ask unless the folder is already sealed
  or `HUSHROOM_KEYCHAIN=on` is set. macOS lets only the program that made a
  keychain item read it without asking, and tells programs without a
  developer certificate apart by their exact bytes, so each rebuild would be
  asked for the login password. For the same reason an updated release is
  asked once, until releases carry a Developer ID.
- The keychain keeps other people's copies of the folder out. It does not
  keep out a program already running as this user: Windows and the Secret
  Service give an item to any of the user's programs, and macOS asks first.
- Settings, Advanced, shows under the data folder which of the two holds.
- Not everything is sealed. The account's public key and the profiles the
  device keeps (names, picture addresses) are plain in its database, and a
  96-pixel copy of the account's own picture, `own-picture-<hash>.png`, is
  kept beside it once the picture has been fetched with Load avatars and
  banners on; turning that off removes it. The sign-in screen names each
  saved account from these, with no fetch, in the same reading that
  checks that `master.key` opens the account's sealed secret
  (`saved_accounts` in `cordn_chat/accounts.rs`).

In memory, the types that hold MLS secrets (the epoch's secrets, the secret
tree, path secrets, private keys, a key package's private part, a group's
serialized state) overwrite them with zeros when they drop:
[`mls/wipe.rs`](../crates/hushroom-cordn/src/mls/wipe.rs) names the fields per
type. A secret that is replaced or removed while its holder lives (a ratchet
step, a used node of the secret tree, the keys a commit retires) is wiped by
the helpers in the same file, which stand in for the plain assignment and map
calls. Working values are wiped as they go out of scope where they were
found and wrapped: those of the key schedule, the secret tree, the sender
data keys and the HPKE steps. The store's `master.key` is held the same way.
This narrows how long a secret stays readable in freed memory; it is not a
guarantee, and no test proves that every place a secret passes through is
covered. It does not reach bytes a growing buffer left behind, a value a
function returns before its caller stores it, copies the compiler makes when
it moves a value, what the cipher implementations keep, or what the keychain
call hands over before Hushroom wipes it.

A group keeps what it needs to read messages of its five last epochs
(`RETAIN_EPOCHS` in [`mls/group.rs`](../crates/hushroom-cordn/src/mls/group.rs)),
so a message sent just before a commit still opens after it. That is a
decision, taken on 2026-12-05, and it has two costs. Whoever gets a device's
saved state can read back that far, where a group that kept nothing would give
up only the current epoch. And the saved state grows by about a quarter of a
kilobyte per member for each kept epoch, measured on groups that had just made
six commits: 15 KB in all for 10 members, 240 KB for 200, 600 KB for 500. The
size does not grow with time, but the whole state is sealed and written again
each time it is saved.

**What a message can make Hushroom fetch.** A message may refer to a Nostr
event: `note1…`, `nevent1…` or `naddr1…`, bare or after `nostr:`.
`nostr/references.rs` finds them and fetches the event, of any kind, and
`cordn_chat/reference_cards.rs` in `hushroom-core` makes the card: what kind
of event it is, who wrote it, its title, and a few lines of what it says. An
event of a kind not known to hold prose shows only what its tags say of it,
never its content, which may be data or ciphertext. In the text the
reference shows short and opens on njump.me, as the Git cards do
(`src/ui/views/chat_markdown.rs`).

Asking a relay for an event tells it that this address is reading that event
now, so who is asked is decided here and not by the message. The runtime
keeps two relay pools. `relays` signs: it answers a relay's `AUTH` with the
account's key, which coordinators need. `lookups` has no signer and answers
no `AUTH`; referred-to events and profiles are fetched through it, so a relay
somebody else chose learns an address and never a key. A referred-to event is
asked for at the account's discovery relays first, and at relays the
reference names only when those do not have it: at most three of them, over
TLS, and not by number or by a name inside the local network. Four are looked
up at a time, and one that was not found is left for five minutes.

A note's pictures and videos show in its card: the web addresses in its text
that end as a picture or video, and the ones its `imeta` tags name, four at
most, and only for a kind whose content is shown. They become attachments of
the message after its own files, placed in the card (`Placement::Embed`), so
the viewer, saving and the video player work on them as on any attachment;
`MediaKey` in `cordn_chat.rs` says whether an attachment is unsealed with a
key or fetched in the open. `linked_media.rs` in `hushroom-cordn` does the
fetching: `https` at a public host only, the same of every redirect, no
cookie or name sent, a picture up to 20 MB and a video up to 100 MB, and
nothing kept on disk.

Saving a sealed attachment (`AccountRuntime::save_media`) streams it: each
piece from the media server is opened as it arrives (`MediaOpener` in
`codec/media.rs`, ChaCha20-Poly1305 put together piece by piece) and written
to a hidden `.part` file beside the chosen name (`part_file.rs`), which
takes that name only once the tag and the plaintext's hash have been
checked and every write has been flushed to the disk. A failed save leaves
nothing, and memory does not grow with the file. The part file is the
owner's alone while written and takes the usual mode as it is named. A copy the media
cache keeps is read instead when it is 16 MB or less, since the cache seals
each file whole.

The layers depend downwards only: `nostr/` knows nothing of the layers above
it, and neither the store nor the protocol modules name a server. Cordn
defines no servers of its own; a deployment supplies them, and
`instance.rs` holds what one supplies as an `InstanceProfile`: coordinators,
relays, media and call servers, and the web app its links open in.
`instance::HUSHROOM` is the instance Hushroom ships with, read through
`instance::active()`.

```mermaid
flowchart TB
    Runtime["runtime/ and store.rs<br/>the account's operations and its database"]
    Instance["instance.rs<br/>HUSHROOM: coordinators, relays, servers"]
    App["Conventions shared with Staircase<br/>md, chat/folders, chat/read_marks, backup extension"]
    Cordn["Cordn protocol<br/>mls, contextvm, codec, group_ref, links, calls"]
    Nostr["Nostr substrate<br/>nostr/, blossom"]
    Runtime --> Instance
    Runtime --> App
    Runtime --> Cordn
    App --> Cordn
    Cordn --> Nostr
    App --> Nostr
```

A client doesn't depend on the protocol crate. `hushroom-core` gives it
`hushroom_core::cordn` (share links, the `cordn1` group reference and the
built-in emoji packs) and `hushroom_core::git_links` (NIP-34 and forge links,
commit headers and diffs, for the cards a message shows); everything else
about an account goes through `chat`'s commands and events.

Media in `crates/hushroom-core/src/`: `video_player.rs` plays video in the
conversation view, in process; the C/C++ in `native/` beside `src/` reads
video files, converts pictures and opens cameras; `audio_io/` is Hushroom's own
sound devices outside LiveKit's calls.

`vendor/` holds patched and vendored sources: `webrtc-sys` (see its
`README.yapfast.md`), `twemoji`, and `anthos/` — the `anthos-kit` component
library and its crates as path dependencies. LiveKit itself comes from
crates.io.

## Shared application behavior

[`application.rs`](../crates/hushroom-core/src/application.rs) owns navigation,
remembered channels, per-room drafts, replies, the message being edited,
delete confirmation, selected timelines, account and trust status, history
loading, call controls and voice-switch confirmation. The backend saves drafts
in the encrypted session store and sends through the SDK's persistent send
queue, which owns retries. Its local preview uses the same model and emits no
network effects.

A client sends an `Action` to `Application::dispatch` and applies backend
events with `Application::apply`. These methods return effects for starting a
session or sending a backend command. `AppState` supplies ordinary Rust data
for rendering, including shared timeline storage through
`Arc<Vec<Arc<ChatMessage>>>`, whose rows a backend sends again unchanged when
they didn't change. Its rooms and servers are `Arc`s shared with each
network's own lists. `dispatch` routes each action to a method in the module
for its area, under
[`application/`](../crates/hushroom-core/src/application); the `mod` lines at the
top of `application.rs` list them. For example, `compose` holds the composer,
`members` the member list and what can be done to a member, and `places`
builds the menus of servers, categories and channels.

`HushroomStore::dispatch` in `src/ui/store.rs` flushes the live composer buffer
into the draft, calls `Application::dispatch`, executes the returned effects
(`run_effects`), then lets GPUI re-render what `cx.notify()` marks dirty.
A composer keystroke refreshes only the composer; a backend event shows only
what it can change.

Timeline rows retain text, attachment dimensions and message actions for all
loaded history. The timeline ends at the newest message, or is a window of
older messages that doesn't reach it (`AppState::detached`): `Action::Jump`
to a message that isn't loaded sends `Command::Around`, and the backend shows
the messages around it in place of the timeline, answering with
`Event::HistoryLoaded` before the window's `Event::Timeline`, so the
application can leave timelines meant for what showed before.
`Command::Earlier` and `Command::Later` add a page at either end, and each
`Event::HistoryLoaded` says whether the timeline reaches the room's first
message and its newest. `Command::Present` shows the newest again.

Each `ChatRoom` carries its `network` and its `capabilities`, which its
backend sets ([`network.rs`](../crates/hushroom-core/src/network.rs)). `Network`
has one variant, `Cordn`. What a room can do is a capability, not a question
about its network: for example `room_calls` (every room has a call) and
`call_beside_chat` (a voice room always shows its messages) are set for Cordn
rooms and not for the offline preview's sample rooms. A Cordn room's id starts
with `staircase:`; an id without that prefix still reaches the Cordn backend,
which refuses it.

## How a UI change flows through the code

A visible change usually touches each of these steps:

1. **View.** A module in `src/ui/views/` renders its area from the store's
   `AppState`. Shared row and panel pieces live in `common.rs`, `message_row.rs`
   and `right_panels.rs`; colours come from `HushroomPalette` in `theme.rs`.
2. **State.** `HushroomStore` owns the `Application` and exposes `AppState` to
   the views. GPUI re-renders an entity when its code calls `cx.notify()`;
   `HushroomStore` notifies after `Application::apply`/`dispatch` and after
   running effects.
3. **Input.** Keybinds arrive through `src/keybinds.rs` as
   `UiWakeEvent::KeybindAction`, and widgets build `Action`s — for example
   `HushroomStore::dispatch` for composer sends, which first flushes the live
   `InputState` buffer into `AppState::draft`.
4. **Application.** `HushroomStore::dispatch` calls `Application::dispatch`,
   executes the returned effects, then notifies. `Action` and `dispatch` are
   in `crates/hushroom-core/src/application.rs`, which routes each action to the
   module for its area in `crates/hushroom-core/src/application/`.
5. **Backend.** An `Effect::Backend(Command)` goes through `Backend::send` to
   the chat actor in `crates/hushroom-core/src/chat.rs`, which routes it to the
   network its room id names, or to voice. Cordn lives in
   `cordn_chat.rs`/`cordn_voice.rs`. Backend events come back through
   `Application::apply`.

Hushroom's own sound outside LiveKit's calls goes through
[`audio_io.rs`](../crates/hushroom-core/src/audio_io.rs): the input meter,
Hushroom's sounds and a video's sound. It opens a microphone or speakers
by the device id LiveKit lists, `None` being the system's default, and reads
or writes on the caller's thread in the caller's own buffers. On Linux that's
PulseAudio, or PipeWire's PulseAudio server (`pulse.rs`); on macOS CoreAudio
(`coreaudio.rs`); on Windows it's WASAPI in shared
mode (`wasapi.rs`), with WebRTC's device ids naming its endpoints; on Android
AAudio (`aaudio.rs`), bridged to the Kotlin audio helper.

## Native backend ownership

[`backend.rs`](../crates/hushroom-core/src/backend.rs) starts the chat actor and owns
its command sender, background task and runtime reference. The client retains
this handle for the session, independently of the selected text or voice channel.
Incoming events arrive through a Tokio receiver, batched in
`HushroomStore::_backend_task`, so each UI framework can choose how to wake its
event loop.

The GPUI client waits on that receiver inside `cx.spawn` and applies events on
the UI thread. No timer polls the network or redraws an idle window. The store
retains one backend across navigation and cancels its event receiver before
releasing the backend.

The actor owns the Cordn session, and the voice controller shares its
runtime. Encryption stays authoritative in the backend. Explicit logout stops voice and sync before
revoking the session; failed logout retains the account. Dropping the backend
on the client thread cancels its work without revoking saved credentials.

The core has no UI-framework dependency. Its native services still depend on
Tokio, SQLite, OS credential storage and libwebrtc. On Android those services
are already implemented: `crates/hushroom-android` compiles the same core for
`aarch64-linux-android` and fills the platform seams through JNI — Android
Keystore for the device key, the Camera2 and AAudio helpers, the sync worker
and the call foreground service — so the same `Application` model drives the
phone UI. A browser client would still need its own implementations of those
services.

## Adding another native UI

1. Depend on `hushroom-core` and render its `AppState`.
2. Dispatch user actions and execute returned effects. For a start effect, retain
   the `Backend` handle and receive its events. For a command effect, call `send`.
3. Feed rejected commands to `Application::backend_failed` and closed event streams
   to `Application::stopped`, then render the updated state.
4. Keep widget-specific work in the client. `selection_version` identifies a room
   change or re-selection; `reset_version` identifies a return to sign-in. Compare
   timeline `Arc` identities to detect timeline replacement without copying it.

Framework experiments can use the shared preview (`hushroom --preview`) first and
connect to the same native backend afterward. They must preserve the model's
behavior rather than implement their own drafts, send handling or voice
lifecycle.

## Checks and packaging

`scripts/check [--fast]` runs the check for secret keys, fmt, doc links,
Clippy, tests, a build and `hushroom --smoke-test`
([building](building.md#checks)). Library tests keep disposable fixtures
under the workspace's ignored `.local` directory even though Cargo runs
them from the crate directory. How a release is packaged is in
[packaging](packaging.md), and what is unseen on Windows in the
[Windows page](windows-beta.md).

## What Matrix and Discord left behind

The Matrix and Discord backends are gone, with their crates, features,
commands, routes, network variants and the application modules only they
used. What remains is smaller, and each item is its own change:

- **Controls that do nothing.** They were wired for the removed networks and
  the desktop still shows them: messaging a person with whom there is no DM
  yet, declining a call, closing a DM, mark unread and the reply's @ON /
  @OFF switch. What they wait for is in [open work](open-work.md). Search
  works, in the open conversation or in all of them; what it leaves out is
  there too.
- **Pickers shaped for Discord.** `cosmetics.rs` and `reactions.rs` under
  [`application/`](../crates/hushroom-core/src/application); `gifs.rs` and
  `stickers.rs` went with the composer's trim in 0.1.6, whose picker keeps
  the three kinds as tabs inside one panel.
- **State nothing sets.** `AppState` fields such as `account_status`,
  `account_decoration`, `profile_effects` and `favorite_gifs`; the
  `discord` flag on `ChatServer` and `Contact`; and branches on room and
  message fields Cordn never sets (`forum`, `parent`, `request`, `locked`,
  `thread`).
- **Commands nothing sends**, though the Cordn backend would carry them out:
  `Reactors`, `Voters` and `CopyAttachment`. `FindPeople` has been sent since
  0.1.6 (the invite popover's and join dialog's relay search), and `Later`
  is sent when a detached timeline pages toward the newest message.
- **The desktop.** The incoming-call banner, and `discord:` link handling in
  `src/protocol.rs` with the `--release-discord-links` option.
- **Comments** in `chat.rs` and elsewhere that still describe Discord's
  behaviour.
- **Scripts and rigs.** The packaging scripts, the Nix files and the UI
  session rigs still build and start a `yapfast` binary; which ones, and how
  each breaks, is in [open work](open-work.md#leftovers-found-and-not-fixed).
  The pages that described them were written again from the code on
  2026-12-08.
