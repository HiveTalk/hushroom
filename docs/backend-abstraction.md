# Proposal: one shape for network backends

> **Status:** proposal, not implemented. It describes where
> [`chat.rs`](../crates/umbra-core/src/chat.rs) and the three backends could
> go next, and in what order. The [architecture](architecture.md) page
> describes the code as it is.

## The problem

`umbra-core` carries three networks: Cordn (the `cordn` feature), Matrix
and Discord. Nothing in the code says what a network *is*. Each one is wired
into the chat actor by hand, behind `#[cfg(feature = ...)]`:

- `run_inner` in `chat.rs` opens each network in its own way, builds a
  `tokio::select!` with one arm per network, and matches a `Wake` enum with
  one variant per network.
- `Command::route` picks a network by reading the room id's prefix
  ([`Network::of`](../crates/umbra-core/src/network.rs)), and the actor then
  has one hand-written arm per `Route`.
- The application model asks `room.network == Network::Cordn` in places
  where it means "this room can do X".

`umbra-core` has about 100 `cordn`, 60 `matrix` and 540 `discord` feature
gates as a result. Three behaviours follow from the wiring and are easy to
get wrong:

1. **Any id without a prefix is Matrix.** `Network::of` falls through to
   `Network::Matrix`, so a malformed or stale id is routed to Matrix. In the
   default build, which has no Matrix, the actor drops such a command
   without saying so.
2. **A network that isn't compiled in was routed somewhere else.** With
   `cordn` off, `Command::route` sent a `staircase:` room's commands to
   `Route::Matrix`. This one is fixed: such a room now gets
   `Route::Unavailable`, and no backend is handed its commands.
3. **`Network::default()` depends on the build.** It is `Cordn` when that
   feature is on and `Matrix` otherwise, so a `ChatRoom` built with
   `..Default::default()` is on a different network in different builds.

## What the backends already share

The three backends were written separately and still ended up with the same
four operations. Only the signatures differ.

| | Cordn (`cordn_chat`) | Matrix (`matrix_chat`) | Discord (`discord_text`) |
|---|---|---|---|
| wait for its own events | `wait().await -> Wake` | `wait().await -> Wake` | `wait().await -> Wake` |
| apply one | `handle(wake, &events).await` | `handle(wake, &voice, &events).await` | `handle(wake, &events)` |
| carry out a command | `command(cmd, &events).await -> bool` | `command(cmd, &mut voice, &events).await -> bool` | `command(cmd, &events)` |
| shut down | `stop().await` | `stop().await` | dropped |

`false` from `command` means "the session ended, stop the actor".

```mermaid
flowchart TB
    subgraph today [Today]
        A1[chat actor] -->|cfg cordn| S1[Cordn]
        A1 -->|cfg matrix| M1[Matrix]
        A1 -->|cfg discord| D1[discord_text::Chat]
    end
    subgraph proposed [Proposed]
        A2[chat actor] --> T[NetworkBackend trait]
        T --> S2[Cordn backend]
        T --> M2[Matrix backend]
        T --> D2[Discord backend]
    end
```

## The proposal

### 1. A trait for what they share

```rust
/// One network's side of the chat actor.
pub(crate) trait NetworkBackend {
    /// Which rooms are this backend's.
    fn network(&self) -> Network;
    /// Waits for the network's next event. Cancel safe.
    async fn wait(&mut self) -> BackendWake;
    /// Applies what `wait` returned.
    async fn handle(&mut self, wake: BackendWake, cx: &mut ActorContext<'_>);
    /// Carries out a command for one of its rooms, or one every network hears.
    async fn command(&mut self, command: Command, cx: &mut ActorContext<'_>) -> Flow;
    async fn stop(self: Box<Self>);
}

pub(crate) enum Flow { Continue, SessionEnded }
```

`ActorContext` carries what the backends take separately today: the event
sender and the voice controller. `BackendWake` is either a boxed
`dyn Any`, or an enum that stays feature-gated but is the only place the
actor names the networks.

The actor then holds its backends in a list. `run_inner` becomes: build the
list (the one place with feature gates), then loop over `select_all` of
their `wait`s, `handle` the one that woke, and send each command to the
backend whose `network()` matches its route. The per-network `Route` arms,
the `pending()` stand-ins and most of the gates in the loop go away.

### 2. Room ids that carry their network

Replace prefix sniffing with a parsed id:

```rust
pub struct RoomId { pub network: Network, pub local: Arc<str> }

impl RoomId {
    /// `None` for an id no network of this build recognises.
    pub fn parse(id: &str) -> Option<Self>;
}
```

Matrix ids are recognised by their sigil (`!`, `#` or `@`) instead of by
being whatever is left over. An id that parses to no network is an error the
caller sees, which settles behaviours 1 and 2. `Network` loses its `Default`,
which settles 3: the few callers that relied on it name a network.

This is the widest change, since room ids are `String`s across the
application model and the UI. It can land in steps: `Network::of` first
returns `Option<Network>`, then the id type follows.

### 3. Capabilities instead of network checks

The application model has checks such as `room.network == Network::Cordn`
where it means "a room like this can do X". The first two are done:
`call_beside_chat` and `room_calls`. Each of the rest should likewise be a
field of [`Capabilities`](../crates/umbra-core/src/network.rs),
which rooms already carry, so the model asks what a room can do and a fourth
network needs no edits there.

### 4. Each network's types beside its backend

`chat.rs` is about 6,000 lines because it holds every network's command and
event types. `CordnCommand` already lives with its backend.
`DiscordCommand` and the more than 1,000 lines of Discord-only types (server
settings, audit log, roles, interactions, stickers) can move to a
`chat/discord.rs` the same way, leaving `chat.rs` with what all networks
share.

## Order and risk

| Step | Size | Risk | Needs |
|---|---|---|---|
| 3. Capabilities for the network checks | small | low | default build's tests |
| 4. Move Discord-only types out of `chat.rs` | large, mechanical | low | a Discord build to compile it |
| 1. `NetworkBackend` trait | medium | medium | all three builds, the fake Discord and Matrix stacks |
| 2. `RoomId` | large | medium to high | all three builds; persisted ids must still parse |

Steps 3 and 4 change no behaviour. Steps 1 and 2 touch the Matrix and
Discord paths, which the default build doesn't compile, so they need
`scripts/check --matrix` and `scripts/test-fake-discord` to verify.
