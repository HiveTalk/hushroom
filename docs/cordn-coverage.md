# Cordn coverage

What Hushroom has of the Cordn protocol, where it differs from the specs on
purpose, and what it leaves out or keeps by decision. What is missing or
unfinished is in [open work](open-work.md), and is not repeated here.

The comparison was made on 2026-12-07 against `Cordn-msg/cordn` at
`0a96e5b7`: the four core specs (`spec/00.md` to `03.md`), the six
application specs (`spec/applications/`), the coordinator's contracts
(`packages/core/src/contracts.ts`), and the command-line client
(`packages/cli`). Each item was then looked for in Hushroom's code.
Looked at again on 2026-12-15: no file under `spec/` had changed on
`master`. The drafts in open pull requests then (live signals, typing
indicators, coordinator handoff) are in
[open work](open-work.md#draft-specs-open-on-2026-12-15).

## What Hushroom has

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

Built since the comparison, each in 0.0.7:

- Calendar events (`spec/applications/calendar-events.md`): an event, an
  answer to it and its cancellation, with the checks and the order of
  revisions the draft gives (`chat/calendar.rs`, `runtime/calendar.rs`).
- A key package for one invitation, taking a key package back (`kp_remove`),
  and asking a coordinator for one account's key packages (`search` on
  `kp_list`), in `runtime/key_packages.rs` and `contextvm/coordinator.rs`.
- Admins named and removed by a change of `adminPubkeys`, and a group's
  icon and picture set in its settings (`runtime/groups.rs`).
- A `cordn1` link that names its group or its coordinator twice is refused
  (`group_ref.rs`), and a payload over the 1 MiB a coordinator takes is
  refused before anything is stored or sent (`payload_fits`).

## Where Hushroom differs on purpose

- **Keys of earlier epochs are kept.** spec/03 section 8 has a client keep
  no key of an epoch it has left, and gives the reading of late messages
  to the multi-device documents. Hushroom keeps what opens the five last
  epochs (`RETAIN_EPOCHS` in `mls/group.rs`, and
  [architecture](architecture.md)), so that a message sent just before a
  change still opens without those documents. It is one of the decisions
  listed in [multi-device](multi-device.md).

- **Folders are Hushroom's own.** The web client keeps its folders, pinned
  chats and mutes in the browser alone (`cordn-chat-group-folders:<owner>`
  and its siblings in local storage): they reach no other device and no
  backup, a chat may be in several folders, and a folder may hold direct
  messages. Hushroom keeps one folder list for the account, one folder a
  group, with the mutes in it (`chat/folders.rs`, the format of the Staircase
  app), and its paired devices share it sealed under keys made from the
  multi-device key (`hushroom/folders/v1` in `md.rs`). Cordn's spec says
  nothing of folders, so neither client can read the other's: someone who
  uses both keeps two sets. Sharing them needs a folder document in the
  spec that both clients write.

- **Blurred previews of media: left out on purpose (2026-12-07).** An
  attachment may carry `blurhash` or `thumbhash` to show while the file
  loads (`encrypted-media.md` section 5). Hushroom carries both through its
  codec (`codec/imeta.rs`), sends neither, and shows neither. The web
  client and the command-line client do the same, so nobody would see one
  that Hushroom sent, and nobody sends one for Hushroom to show.

- **Braids: not built, by decision (2026-12-15).** The braid draft
  ([cordn#20](https://github.com/Cordn-msg/cordn/pull/20)) carries one chat
  in several groups, each on its own coordinator. Hushroom will not build
  it. It still writes back the fields at the end of a group's settings as
  they came (`trailing` in `mls/extensions.rs`), so editing a group here
  keeps another client's braid; a braided chat shows here as separate
  groups.

## Not for a desktop client

The command-line client's daemon, its folders of messages to send and
received for other programs to read, its use as a library, and everything
about running a coordinator (`packages/server`, the Docker image, its rate
limits).

## Names kept from Staircase

Hushroom came from the Staircase app's code. In 0.0.8 the account's folder
and database, the names an account's paired devices keep folders and read
marks under, the key of a backup's own part and the built-in sticker
scheme took Hushroom's names, each still read under its earlier one
([architecture](architecture.md) says how the folder and database are
renamed). Two names were kept on purpose:

- **`staircase-call-auth`** (`calls.rs`), from which each member of a call
  makes the key that asks the call service for a place and by which
  members know each other there. cordn.net's web client uses the same text
  (`src/lib/chat/calls.ts`), so renaming it would end calls between
  Hushroom and cordn.net. It is by now a name of the protocol.
- **The ids `staircase:<group>`, `staircase:coord:<key>` and
  `staircase:folder:<id>`** (`CORDN_PREFIX` in `network.rs`, and written
  out as text in about ten files of the window's code). They are made
  afresh at each start and kept only in `layout.json`. Those files are
  shared with Yapfast, so renaming the text in them makes each later change
  taken from Yapfast harder to apply, for a name nobody sees.

A group's Room ID is shown and copied without the prefix. Links Hushroom
writes are on cordn.net (`HUSHROOM_WEB_ORIGIN` in `instance.rs` says what a
site of Hushroom's own would take), and the invite link styles no longer
offer staircase.chat, which has diverged from the Cordn spec; a setting
saved with that style reads as cordn.net. Links from staircase.chat are
still read.
