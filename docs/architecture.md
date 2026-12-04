# Application core and client UI

Umbra's Cargo workspace has six library members plus the root `umbra`
executable, all in one process. The root `umbra` package is the GPUI desktop
shell and the command-line entry point.
[`crates/umbra-core`](../crates/umbra-core) holds application behavior and the
native Staircase, Matrix and Discord backends.
[`crates/umbra-discord`](../crates/umbra-discord) holds the Discord protocol:
login, the gateway, the HTTP API and voice. [`crates/umbra-staircase`](../crates/umbra-staircase)
is the Staircase (Cordn) protocol: Nostr keys and relays, MLS `0x0001` groups,
ContextVM RPC, Blossom media and call announcements.
[`crates/chess-core`](../crates/chess-core) is the in-room chess engine —
rules, session state, NIP-64 PGN and an Alpha-Beta bot — and
[`crates/anthos-chess`](../crates/anthos-chess) its Anthos/GPUI widgets.
[`crates/feature-union`](../crates/feature-union) holds no code; `scripts/check`
uses it (see [building](building.md#checks)).

```mermaid
flowchart LR
    UI[GPUI views and Anthos Kit widgets] -->|Actions| App[Application model]
    App -->|State| UI
    App -->|Effects| Store[UmbraStore event loop]
    Store -->|Commands| Backend[Staircase, Matrix, Discord and voice backends]
    Backend -->|Events| Store
    Store -->|Apply events| App
```

The default build is `desktop` + `staircase`. `matrix` and `discord` are
optional cargo features on the root package and on `umbra-core`; a build
without `desktop` is the headless backend — the `umbra session` commands are
Matrix-only, and `umbra --smoke-test` checks whichever features a build has.

## Where things live

The interface is Rust on GPUI, pinned to a zed revision in the root
`Cargo.toml`, with components from `anthos-kit` — vendored under
`vendor/anthos/` as path dependencies and imported as `kit` in `src/`. There
is no `.slint` UI; `ui/` keeps only the assets Rust embeds: `ui/fonts/` (DM
Sans, registered by `src/ui/assets.rs`) and `ui/icons/` (brand and channel
SVGs).

[`src/ui.rs`](../src/ui.rs) opens the root window;
[`src/ui/store.rs`](../src/ui/store.rs) `UmbraStore` is the GPUI entity that
owns everything session-scoped: the `Application`, the `Backend` handle, the
composer `InputState`s, the image cache, devices, keybinds, tray and
notifications. [`src/ui/views/`](../src/ui/views) holds one module per area —
`rail`, `sidebar`, `timeline`, `composer`, `inbox`, `call_stage`,
`right_panels`, `settings`, `sign_in`, `dialogs`, `header`, `window_bar`,
`message_row`, `chat_markdown`, `activities` — rendered from `AppState` and
notifying through `cx.notify()`. Shared pieces are in `common.rs`; colours and
styles are `UmbraPalette`/`ClientStyle`/`CustomTheme` in
[`src/ui/theme.rs`](../src/ui/theme.rs).

The rest of `src/` is the desktop shell: `main.rs` parses arguments and starts
the runtime, `tray.rs`/`notify.rs`/`autostart.rs`/`instance.rs` are the
platform integration, `protocol.rs` handles `umbra:`/`yapfast:`/`nostr:`/
`cordn1`/`discord:` links (see `link_arguments` in `main.rs`), `keybinds.rs` maps keys to `Action`s, `paste.rs`/`copy.rs` the clipboard,
`update/` the minisign-verified self-updater, `build_info.rs` the version
stamp.

The Staircase backend is `crates/umbra-core/src/staircase_chat.rs` and
`staircase_voice.rs`, bridging `umbra_staircase::runtime::AccountRuntime` into
`chat`'s `Event`/`Command` with `staircase:<group_id>` room ids,
`staircase:coord:<coordinator_pubkey>` server ids and `s:<rumor_id>` item ids.
`staircase_chat.rs` holds the adapter's types and its event loop; its work is
in `staircase_chat/` by area: `commands` (the shared `Command`s),
`account_commands` (the ones only this network has), `snapshot`, `rooms`,
`timeline`, `expressions` and `video`.
`crates/umbra-staircase` itself is organized by protocol layer:
`nostr/` (keys, Schnorr, NIP-44, NIP-19/42, relays, profiles), `mls/` (the
`0x0001` Cordn group, mls-quartz compatible), `contextvm/` (RPC client,
coordinator, CEP-22/41 contracts, giftwrap), `codec/` (sealed envelopes,
IMeta, NIP-30, backups), `chat/` (kinds, mentions, polls, folders, read
marks), `blossom/` (media), `calls/` (call announcements), `group_ref.rs` (the
`cordn1` group reference), `links.rs` (share links), `md.rs` (multi-device
tips and pairing), plus `store.rs` (account persistence) and `runtime.rs`
(the account's operations, whose methods are in `runtime/` by area:
`coordinators`, `groups`, `inbox`, `messaging`, `catch_up`, `people`,
`multi_device` and `backup`).

The layers depend downwards only: `nostr/` knows nothing of the layers above
it, and neither the store nor the protocol modules name a server. Cordn
defines no servers of its own; a deployment supplies them, and
`instance.rs` holds what one supplies as an `InstanceProfile`: coordinators,
relays, media and call servers, and the web app its links open in.
`instance::STAIRCASE` is the deployment Umbra ships with, read through
`instance::active()`.

A client doesn't depend on the protocol crate. `umbra-core` gives it
`umbra_core::cordn` (share links, the `cordn1` group reference and the
built-in emoji packs) and `umbra_core::git_links` (NIP-34 and forge links,
commit headers and diffs, for the cards a message shows); everything else
about an account goes through `chat`'s commands and events.

The Discord connection is `crates/umbra-discord`, behind the `discord`
feature: `client.rs`/`gateway.rs`/`api.rs` for the protocol, `call_*`/`rtp`/
`opus` for voice. `crates/umbra-core/src/discord.rs`, `discord_text/`,
`discord_voice/`, `discord_audio.rs`, `discord_link.rs` and `discord_video.rs`
adapt it into `chat`. The Matrix backend is `matrix_chat.rs`, `matrix_voice.rs`,
`matrix_media.rs` and `matrix_video.rs` over the matrix-sdk crates, behind the
`matrix` feature.

Media in `crates/umbra-core/src/`: `playback.rs`/`video_player.rs` video in
the conversation view, `stream_worker.rs` runs Go Live and video playback in a
child process (`umbra --stream-worker`) so their memory goes when they stop,
`encode.rs`/`decode.rs` and the C/C++ in `native/` beside `src/` the codecs,
`audio_io/` Umbra's own sound devices outside LiveKit's calls.

`vendor/` holds patched and vendored sources: `webrtc-sys` (see its
`README.yapfast.md`), `davey`, `tungstenite`, `matrix-rtc-livekit`,
`x264-src`, `ffmpeg-src`, `twemoji`, and `anthos/` — the `anthos-kit`
component library and its crates as path dependencies. LiveKit itself comes
from crates.io.

## Shared application behavior

[`application.rs`](../crates/umbra-core/src/application.rs) owns navigation,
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
[`application/`](../crates/umbra-core/src/application); the `mod` lines at the
top of `application.rs` list them. For example, `compose` holds the composer,
`aside` shows a Discord thread beside the open channel, and `places` builds
the menus of servers, categories and channels.

`UmbraStore::dispatch` in `src/ui/store.rs` flushes the live composer buffer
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
backend sets ([`network.rs`](../crates/umbra-core/src/network.rs)). The
`Network` enum — `Staircase`, `Matrix`, `Discord` — is read from the room or
server id's prefix (`staircase:`, the Discord prefix, otherwise Matrix), so
the application and UI ask a room for these rather than reading its id.
What a room can do is a capability, not a question about its network: for
example `room_calls` (every room has a call) and `call_beside_chat` (a voice
room always shows its messages) are set for Cordn rooms. A room whose network
this build doesn't have is routed to no backend. Giving the three backends
one shape, and room ids that carry their network, is
[proposed separately](backend-abstraction.md).

## How a UI change flows through the code

A visible change usually touches each of these steps:

1. **View.** A module in `src/ui/views/` renders its area from the store's
   `AppState`. Shared row and panel pieces live in `common.rs`, `message_row.rs`
   and `right_panels.rs`; colours come from `UmbraPalette` in `theme.rs`.
2. **State.** `UmbraStore` owns the `Application` and exposes `AppState` to
   the views. GPUI re-renders an entity when its code calls `cx.notify()`;
   `UmbraStore` notifies after `Application::apply`/`dispatch` and after
   running effects.
3. **Input.** Keybinds arrive through `src/keybinds.rs` as
   `UiWakeEvent::KeybindAction`, and widgets build `Action`s — for example
   `UmbraStore::dispatch` for composer sends, which first flushes the live
   `InputState` buffer into `AppState::draft`.
4. **Application.** `UmbraStore::dispatch` calls `Application::dispatch`,
   executes the returned effects, then notifies. `Action` and `dispatch` are
   in `crates/umbra-core/src/application.rs`, which routes each action to the
   module for its area in `crates/umbra-core/src/application/`.
5. **Backend.** An `Effect::Backend(Command)` goes through `Backend::send` to
   the chat actor in `crates/umbra-core/src/chat.rs`, which routes it to the
   network its room id names, or to voice. Staircase lives in
   `staircase_chat.rs`/`staircase_voice.rs`; Discord in `discord.rs`,
   `discord_text/`, `discord_voice/`, `discord_audio.rs` and `discord_link.rs`;
   Matrix in `matrix_chat.rs` and `matrix_voice.rs`. The Discord protocol
   itself is in `crates/umbra-discord`, and `src/event.rs` there names the
   gateway's events. Backend events come back through `Application::apply`.

Umbra's own sound outside LiveKit's calls goes through
[`audio_io.rs`](../crates/umbra-core/src/audio_io.rs): Discord voice, the input
meter, ringing, Umbra's sounds, a watched stream's or a video's sound, and
what other applications play for Go Live. It opens a microphone or speakers
by the device id LiveKit lists, `None` being the system's default, and reads
or writes on the caller's thread in the caller's own buffers. On Linux that's
PulseAudio, or PipeWire's PulseAudio server; on Windows it's WASAPI in shared
mode, with WebRTC's device ids naming its endpoints.

## Native backend ownership

[`backend.rs`](../crates/umbra-core/src/backend.rs) starts the chat actor and owns
its command sender, background task and runtime reference. The client retains
this handle for the session, independently of the selected text or voice channel.
Incoming events arrive through a Tokio receiver, batched in
`UmbraStore::_backend_task`, so each UI framework can choose how to wake its
event loop.

The GPUI client waits on that receiver inside `cx.spawn` and applies events on
the UI thread. No timer polls the network or redraws an idle window. The store
retains one backend across navigation and cancels its event receiver before
releasing the backend.

The actor owns one session per enabled network. The voice controller leases
the same client and encrypted store. Encryption and device trust checks remain
authoritative in the backend. Explicit logout stops voice and sync before
revoking the session; failed logout retains the account. Dropping the backend
on the client thread cancels its work without revoking saved credentials.

The core has no UI-framework dependency. Its native services still depend on
Tokio, SQLite, OS credential storage and libwebrtc. A browser or mobile client
will need platform implementations for those services. This split shares app
behavior without claiming the native backend already runs on the web or
Android.

## Adding another native UI

1. Depend on `umbra-core` and render its `AppState`.
2. Dispatch user actions and execute returned effects. For a start effect, retain
   the `Backend` handle and receive its events. For a command effect, call `send`.
3. Feed rejected commands to `Application::backend_failed` and closed event streams
   to `Application::stopped`, then render the updated state.
4. Keep widget-specific work in the client. `selection_version` identifies a room
   change or re-selection; `reset_version` identifies a return to sign-in. Compare
   timeline `Arc` identities to detect timeline replacement without copying it.

Framework experiments can use the shared preview (`umbra --preview`) first and
connect to the same native backend afterward. They must preserve the model's
behavior rather than implement their own drafts, send handling or voice
lifecycle.

## Checks and packaging

`scripts/check [--fast] [--matrix]` runs fmt, doc links, Clippy, tests, a build
and `umbra --smoke-test` for the default features; `--matrix` adds the Matrix
combinations. Library tests keep disposable fixtures under the workspace's
ignored `.local` directory even though Cargo runs them from the crate
directory. Windows runtime checks are in the [Windows guide](windows-beta.md).
