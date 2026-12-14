# Multi-device: a proposal

Status: decided on 2026-12-13 and being built; written 2026-12-06. Nothing here is built,
apart from [stage 0](#stage-0-stop-the-damage), [stage 1](#stage-1-read-what-another-device-published), [stage 2](#stage-2-publish), [stage 3](#stage-3-read-in-the-right-order), [stage 4](#stage-4-forks-and-repair), the account's key package, deleting old documents and a new pairing code in
[stage 5](#stage-5-the-rest) and the question about
another device's key package
([what goes wrong today](#what-goes-wrong-today), point 3). The decisions
it needs are [at the end](#decisions-this-needs). On 2026-12-07 the work
was set aside for a release after 0.0.7, and Settings said where devices
are paired that groups were not shared between them; since stage 4 it says
what linking cannot undo instead (stage 0, last point). On
2026-12-12 it was taken up again, stage 0 was finished, and the facts below
were checked against the spec and cordn.net as they are on that day: see
[what changed since the draft](#what-changed-since-the-draft).

The aim, as decided on 2026-12-05: one account used on two or more devices,
each seeing every group, reading and sending in all of them, with a new
device set up from an old one.

## Summary

- Cordn already defines multi-device, in `spec/applications/multi-device.md`
  of the reference repository, and it is **not** "each device joins the group
  as a member of its own". All of an account's devices share **one MLS
  leaf** in each group. They copy the group's state to each other through
  sealed documents on a Blossom server, found through a hidden pointer on
  Nostr relays (the *tip*). The coordinator is not changed and does not know.
- Hushroom has the pointer and the pairing code, and uses them only to sync
  folders and read marks. It has none of the state copying. A second device
  gets its groups today only by importing a backup, and two devices set up
  that way break each other's groups: see
  [what goes wrong today](#what-goes-wrong-today).
- The recommendation is to build what the spec defines, in the
  [stages below](#the-work-in-stages), because that is what the reference
  client and Staircase do and it needs nothing from coordinators. A leaf for
  each device is described [as the alternative](#the-alternative-a-leaf-for-each-device)
  and not recommended now.
- The three questions asked of this draft:
  - **How does a second device join a group?** It does not join. It is
    given a pairing code by a device that is in the group, reads the tip,
    fetches the group's document and takes over the same leaf, keys and
    all. No Welcome is sent and the other members see nothing.
  - **How does it get history?** From the documents it gets the group's
    state and the place in the stream that state is at, so it reads
    everything from there on. It does not get older messages: the spec
    carries none. For those the proposal is the backup file Hushroom
    already has, merged in (decision 5).
  - **What changes at the coordinator?** Nothing.

## What the spec defines

In one paragraph each; the section numbers are the spec's.

**One leaf, many copies (3).** Every device presents the same identity and
holds the same `ClientState` for a group. Other members see one member.
The price, which the spec states (13): no device can be removed on its
own, a stolen device is the account in every group until each group is
rekeyed, and anyone holding the account's `nsec` can read every document.

**Two kinds of document (4).** A *group document* for each group and epoch:
the serialized `ClientState`, the stream cursor that state is at, the
coordinator and where to reach it, and `prev`, the address of the group's
previous document. A *meta document* for the account: the groups it has
stopped tracking, as `{gid, epoch}` tombstones, and its last-resort key
package with the private keys, so any device can open a Welcome.

**Sealing and addressing (6, 7).** Each document is NIP-44 sealed to a
document key (the DEK) and stored under the SHA-256 of the sealed bytes.
The tip is a replaceable Nostr event signed by a throwaway key, whose
content is sealed to the owner and holds an owner-signed inner event: one
`x` tag for each live group document, one for the meta document, the DEK,
and the Blossom servers. Nothing public links it to the owner.

**Reconciling (8, 9).** For each group the fact with the highest epoch
wins: a group not held is seeded from its document, a group held at a lower
epoch moves forward, a tombstone at or above the local epoch drops the
group, and nothing ever moves a group back.

**Why state has to travel (10).** A commit made by one device gives that
device new leaf keys which are in no message. Its sibling must skip that
commit in the stream and take the new state from the document instead. Two
siblings committing at once fork the leaf; the spec says how to detect that
(by epoch, tree hash and transcript hash) and which branch wins (the one
the coordinator sequenced first).

**Discipline (10.5, 10.6).** Read the tip before publishing to it and
before opening the stream; never push blind; treat a message that will not
open as "I am behind", hold the cursor and fetch the document, and only
give up on it once the current state still cannot open it.

### What changed since the draft

Read on 2026-12-12: the spec at Cordn-msg/cordn `d4f50a1`, and cordn.net
(Cordn-msg/cordn-web) at `56cd7639`.

- **cordn.net builds all of it.** Its `multiDevice` services cover the
  documents, the tip with its `x` tags, reconciling, the `prev` chain and
  catching up through it, fork detection and the three steps that resolve
  one, the self-update repair, the held cursor and its rescue, and the
  last-resort key package in the meta document. Its Settings page turns it
  on, pairs by code or QR, makes a new pairing code, sets the tip relays and
  the document servers, and shows each group's health. It is the client a
  Hushroom user will pair with.
- **Its pairing code is Hushroom's.** cordn.net writes base64 of
  `{"naddr", "ephemeralPrivateKey"}`, the form Staircase and Hushroom write,
  and Hushroom reads one (a test reads one shaped as cordn.net's code writes
  it). Only the reference command-line client writes `naddr::nsec`.
- **Its MLS library is Hushroom's.** cordn.net is on ts-mls 2.0.0-rc.13,
  the version Hushroom's `ClientState` codec follows. The reference packages
  are still on rc.12, so the question under [stage 1](#stage-1-read-what-another-device-published)
  is about the interop test, not about cordn.net.
- **Its tip relays are Hushroom's**: `newlay.relay.tools`,
  `relay.nostr.net` and `relay.primal.net`. Its document servers are its
  own list (`cordn.feeds.relay.tools`, `newlay.relay.tools`,
  `nostr.download`), set apart from the servers it uses for media, and
  written into the tip.
- **The spec has grown**, in ways the stages below have to follow:
  - A group document may name where its coordinator is reached
    (`coordinatorRelays`, 4.1); a device takes those only where it has no
    relays of its own for that coordinator (9).
  - The last-resort key package in the meta document lists the coordinators
    it is published to, as the current set: taking it in takes removals too
    (4.2, 11.5).
  - A newer document whose `prev` chain reaches the device's epoch with
    another state is a fork, not a step forward (8).
  - Holding the cursor on a message that will not open is bounded: once the
    device has the current state and the message still will not open, it
    says so and moves on; and a run of such messages makes it read the tip
    again at once (10.6).
  - Whatever wraps MLS messages keeps its keys at least as long as MLS
    keeps the epoch's (14). cordn.net keeps the payload key of the epoch a
    document moved it off, so a late message from that epoch still opens.

## What Hushroom has

Found by reading the code on 2026-12-06; none of it was run for this.

| Part of the spec | In Hushroom | Where |
| --- | --- | --- |
| Tip: outer event, throwaway key, stable `d`, sealed owner-signed inner event | Yes, but the inner event holds only the DEK and servers: no `x` tags, and they are ignored when read | `crates/hushroom-cordn/src/md.rs` |
| Pairing code | Yes, in the form cordn.net and Staircase write (base64 of JSON); the reference command-line client writes `naddr::nsec`, which Hushroom does not read | `md.rs`, `runtime/multi_device.rs` |
| Group and meta documents, DEK sealing, storing and fetching by address | No | |
| Reconciling, seeding, moving forward, tombstones | No | |
| Skipping a sibling's commit | Yes: a commit from the device's own leaf is refused as `SiblingCommit` before its path is applied, and the cursor moves on | `mls/codecs.rs`, `runtime/catch_up.rs` |
| Publishing a document after a commit | No | |
| State saved before a commit is posted; a post with no answer settled from the stream | Yes | `runtime/commits.rs` |
| Catching up before staging a commit | Yes | `runtime/groups.rs`, `runtime/inbox.rs` |
| Holding the cursor on a message that will not open | No: it is passed over, with one notice in the timeline | `runtime/catch_up.rs` |
| A sibling's send at a key number this device used | Not counted as damage: the group is not marked stale, and the timeline says once that a message from another device could not be read (since 2026-12-12) | `mls/codecs.rs`, `runtime/catch_up.rs` |
| Fork detection and resolution, self-update repair | No | |
| Last-resort key package shared between devices | No: each device makes its own, and since 2026-12-07 asks before it takes the place of another device's; shared since [stage 5](#stage-5-the-rest) | `runtime/coordinators.rs`, `runtime/key_packages.rs` |
| Reading and writing ts-mls `ClientState` bytes | Yes, tested against states ts-mls rc.13 wrote, the version cordn.net uses; Hushroom's own output has never been read by ts-mls | `mls/codecs.rs`, `tests/mls_vectors.rs` |

Hushroom also syncs two things the spec does not define, as Staircase does:
folders and read marks, each a replaceable relay event under keys derived
from the DEK.

### What goes wrong today

A person can pair a second device in Settings, and folders and read marks
then follow. The groups do not: the only way to have them on the second
device is to restore or merge a backup, which makes a second copy of every
leaf with none of the rules above. Then:

1. **A commit on one device strands the other in that group.** The other
   skips it as a sibling's, stays at the old epoch, and can open nothing
   sent afterwards. Each such message is passed over for good, and the
   group is marked stale. Only leaving and being invited again mends it.
2. **Two devices sending at about the same time** use the same message
   key number. Each drops the other's message as unreadable. Until
   2026-12-12 each also marked the group stale for it; now each says once
   that a message from another device could not be read, and goes on.
3. **Each device publishes its own last-resort key package.** Where the
   coordinator keeps one for an account, only one device's is served, and
   a Welcome made for that device's package cannot be opened on the other.
   Until 2026-12-07 the devices replaced each other's at every start.
   Since then a device that finds another's package served leaves it and
   asks whether to take its place (`reconcile_key_packages`,
   `take_over_last_resort`), so invitations stay with one device until
   the person moves them. Since [stage 5](#stage-5-the-rest) linked
   devices share one package and are not asked.
4. **"Generate New Sync Key" after turning sync off** made no new key: it
   published the tip again at the address the device kept, without reading
   it first, and with none of the `x` tags. Once cordn.net wrote tips that
   list groups, and a Hushroom device could pair with one, that wiped
   cordn.net's list. Fixed on 2026-12-12: the button is now "Turn On
   Sync", and it reads the tip first; it takes the tip it finds, writes one
   only where the relays say there is none, and stays off where no relay
   answers or the tip will not open.
5. **Merging an older backup** used to put a group's keys back. Fixed:
   see stage 0.

## The alternative: a leaf for each device

Each device would be an MLS member in its own right, added with its own
key package and Welcome.

| | Shared leaf (the spec) | A leaf for each device |
| --- | --- | --- |
| Works with the reference client and Staircase | Yes | No: they would see two members with one identity, which nothing in Cordn defines |
| Coordinator and spec | Unchanged | Changed: a key package for each device, where a coordinator keeps one last-resort package for an account; a way to list an account's devices |
| A stolen device | Is the account in every group until each is rekeyed | Can be removed like a member, if its key is not the account's |
| What others learn | Nothing about devices | How many devices each person has |
| A new device | Takes over the state: no group operation | Needs a commit in every group, by someone allowed to add |
| Size of the tree | One leaf a person | One leaf a device |
| History for a new device | From the state's cursor on | From its Welcome on: no better |

The security argument for separate leaves is weaker here than it looks.
Every device holds the account's `nsec` unless a remote signer is used,
and whoever has the `nsec` can publish key packages as the account and be
invited as it. Removing one leaf does not remove that. Separate leaves
would be worth their cost with remote signing as the normal case, and as
something agreed with Cordn's authors, not built alone.

**Recommended: the shared leaf.** It is the protocol Hushroom speaks, the
people it has to interoperate with already do it, and most of the commit
handling it needs is already there.

## The work, in stages

Each stage can be finished, tested and released on its own. Until stage 3
is done the app should not suggest that groups sync between devices.

### Stage 0: stop the damage

Small, and worth doing whatever is decided.

- Done, `02ba9090`: merging a backup no longer replaces a group that is at
  the same or a later epoch.
- Done on 2026-12-06, after a review of that change: a merge that does
  replace a group's state also drops the records of this device's own
  unconfirmed changes to it, which would otherwise have put the group back
  on the state from before them at the next read; where the device keeps
  its own state, the backup's lines about changes this device has yet to
  read are not taken, since they made those changes look read and be
  passed over; a merge keeps the coordinators and the pairing as they were
  set on the device; and it is whole or not made. What is left open is in
  [open work](open-work.md#more-than-one-device).
- Done on 2026-12-12: "Generate New Sync Key" is "Turn On Sync", and it
  reads the tip before it writes one (`TipWrite` in
  `crates/hushroom-cordn/src/md.rs`): see
  [what goes wrong today](#what-goes-wrong-today), point 4.
- Done on 2026-12-12: a message from the device's own leaf at a key
  number it has used is a sibling's send, not damage (spec 10.1). The
  group is not marked stale for it; the timeline says once for a run of
  them that a message from another device could not be read
  (`ProcessOutcome::SiblingSend`). The same error from another member's
  leaf, which is that member's two devices colliding, is still counted as
  a lost message: see [open work](open-work.md#more-than-one-device).
- Done: Settings says, above the controls that pair devices, that using
  one account on several devices is not available yet and what a second
  device can break (`MULTI_DEVICE_NOTICE` in
  `src/ui/views/settings/account.rs`, 2026-12-07); the restore screen at
  sign-in and the import card in Settings say that a backup on a second
  device is a copy, not a linked device. Once stages 1 to 4 were merged
  (2026-12-13) the notice says instead what linking cannot undo or
  protect: a linked device cannot be removed short of a new account
  (decision 6), the pairing code reads the groups and is kept as secret
  as the account key, and the account is not used on a device with sync
  off. The two backup notices still say a backup is a copy, and that
  pairing is what links a device. The claim about the pairing code was
  wrong, and stage 5 corrected it: a leaked code holds sync back and shows
  when it runs, but does not read the groups, and it can be replaced.

### Stage 1: read what another device published

The receiving half, which can be tested against the reference client
before Hushroom publishes anything.

- The two document types, the DEK seal, fetching by address from the tip's
  servers with the hash checked.
- The tip's `x` tags, read and remembered for each group.
- Reconciling: seed, move forward only, tombstones, a failed fetch is not
  recorded as done and is tried again.
- Tests: documents and a tip written by the reference client, read by
  Hushroom, in `tests/interop_reference.rs`, whose Node process already
  has the reference packages.

Built on 2026-12-13:

- `crates/hushroom-cordn/src/md/documents.rs` has the documents, the DEK
  seal and the tip's tags; `crates/hushroom-cordn/src/runtime/md_documents.rs`
  reads the tip, fetches each document whose address changed from the
  tip's servers, then this device's own, checks its hash, opens it with the
  DEK or, for a tip without one, with the account's key (the reference
  client's tip, spec 7), and takes it in (`AccountRuntime::reconcile_tip`).
  What was taken in is kept under `md.state`: each group's last address,
  the meta document's, and the tombstones.
- A group this device does not have is set up from its document, its
  coordinator added if it is not known, with the document's relays only
  then. One it has moves forward only to a later epoch, and only when it
  has no unconfirmed change of its own; before it does, it reads what its
  epoch still holds for it, and after, it reads again from the document's
  cursor, so a message on either side of the commit is not lost. A
  document holding another account's leaf is refused. A tombstone at or
  above the local epoch stops the group being followed here (it is not
  left in MLS); a later document brings it back.
- The reference client's pairing code, `naddr::nsec`, is read as well as
  cordn.net's. With a tip that has no DEK, folders and read marks do not
  sync (`StoredMdConfig::owner_sealed`).
- It runs with the rest of the multi-device sync: on pairing, on turning
  sync on, and every 45 seconds while the app is open.
- Tests: `crates/hushroom-cordn/tests/multi_device.rs` (two devices of one
  account), and `hushroom_takes_in_the_groups_a_reference_device_publishes`
  in `tests/interop_reference.rs`, where the reference client publishes and
  Hushroom pairs with its code and reads. That answers the question this
  stage had to settle first for the reference: Hushroom reads the
  `ClientState` rc.12 writes. The other way is answered under
  [stage 2](#stage-2-publish).

Left for later stages:

- Messages of the later epoch between the sibling's commit and its
  document's cursor were not read here: the document's state has used their
  keys. Since [stage 3](#stage-3-read-in-the-right-order) they are read
  through the `prev` chain and the commit-point document (spec 8.5).
- The tip was read on a timer; since stage 2 it is followed as it changes.
- A group left on this device comes back if another device publishes a
  later epoch of it. That is the spec's rule (10): a tombstone stops a
  device following a group, not being in it, and any commit raises the
  epoch past it. Since [stage 2](#stage-2-publish) this device publishes
  its own tombstones, so the others stop following the group too.

### Stage 2: publish

- A group document after every commit of this device that landed, on
  creating a group, and on dropping one; the meta document when tombstones
  or the last-resort key package change.
- Upload to Blossom signed by the tip's throwaway key, never the account's
  (spec 12). The upload code signs with the account today, on purpose, for
  media: documents need the other signer.
- The rules of 10.5: read the tip and reconcile before every push, check
  again just before, queue while offline, keep `prev`, publish the
  commit-point document.

Built on 2026-12-13:

- `AccountRuntime::publish_multi_device`
  (`crates/hushroom-cordn/src/runtime/md_documents.rs`) reads the tip and
  takes it in, then sends what this device has that the tip does not: a
  group document for each group whose epoch is ahead of the tip's or that
  the tip does not list, and the meta document when the set of groups this
  device no longer follows changed. Each group document's `prev` is the
  tip's address for the group. The tip is read again just before it is
  written; if it moved, the publish starts again, three times at most. With
  no relay answering, or a document of the tip that cannot be read, nothing
  goes out and it waits.
- When a commit of this device's lands, the state just after it and its
  cursor are kept (`md.outbox`); if the group has moved on by the time it is
  published, that commit point goes out first and the live document is
  chained to it.
- Documents are sealed as the tip says: to its DEK, or to the account's own
  key when it has none (the reference client's tips). The tip's DEK is never
  replaced or taken away; this device's own is used only for a tip it makes.
  A device paired with a tip without a DEK takes the DEK another app later
  gives it. Uploads are signed by the tip's throwaway key
  (`BlossomClient::upload_signed_by`), to the tip's servers, then this
  device's own; one whose server keeps other bytes is refused. The default
  servers, which are cordn.net's document servers too, took a throwaway
  key's upload preflight on 2026-12-13.
- A republished meta document keeps what this device does not change: the
  tombstones it took in, and another app's last-resort key package.
- It runs when a commit of this device's lands, a group is made, joined or
  left (a task woken by `wake_md_publisher`), on pairing and turning sync on,
  and with the multi-device sync every 45 seconds, which also retries what
  could not go out. Turning sync on or pairing publishes the groups the tip
  does not list, so pairing two devices that each have groups gives both
  all of them.
- Each device follows the tip on its relays (`start_md_tip_watch`) and takes
  in a new one as it comes, so what another device publishes shows within
  seconds instead of at the next 45-second sync, which stays for a tip
  published while no relay was connected. Added after the first test
  against cordn.net, where a group deleted there could stay up to a minute.
- Tests: in `crates/hushroom-cordn/tests/multi_device.rs`, both devices
  publish: a group reaches a newly paired device; a commit on either reaches
  the other, chained by `prev`; the commit point goes out under the live
  state; nothing goes out while the tip cannot be read, and it goes out
  later; groups each device makes end up on both; a group left on one is
  left on the other; another app's last-resort key package is carried
  forward; no upload is signed by the account; the tip's DEK survives a
  publish; two devices publishing at once both end up listed. In
  `tests/interop_reference.rs`,
  `a_reference_device_takes_in_the_groups_hushroom_publishes`: the reference
  client, as another device of the account, seeds from Hushroom's documents,
  sends, and moves forward with Hushroom's next commit. So ts-mls rc.12 reads
  a `ClientState` Hushroom writes; rc.13, which cordn.net uses, was checked by
  hand on 2026-12-13 (it decodes one and encodes it back to the same bytes).

Left for later stages:

- Messages between a commit point and the live document's cursor were not
  read by a device that moves forward; since
  [stage 3](#stage-3-read-in-the-right-order) the walk back through `prev`
  reads them.
- Two devices committing in one group from the same epoch each published,
  and the later tip won. Since [stage 4](#stage-4-forks-and-repair) every
  device ends on the commit the coordinator took first.
- This device's own last-resort key package was not published in the meta
  document, only carried forward; since [stage 5](#stage-5-the-rest) it is.
- Old documents were not deleted from the servers (spec 12); since
  [stage 5](#stage-5-the-rest) a device deletes what it uploaded once
  nothing needs it.
- A document the tip lists that cannot be fetched holds every publish back,
  on every Hushroom device, until it can be: the spec's rule (never push
  without having taken the tip in). If a server drops a document for good,
  carrying that entry through unchanged may be the better choice. Stage 3
  left this as the spec has it; it is worth changing only if it is seen.
- The reference client's `readTip` closes its subscription before the relay
  has sent anything, so against a relay on a socket it never returns; the
  interop driver reads the tip itself. Worth reporting upstream.

### Stage 3: read in the right order

- Reconcile the tip before opening the stream, at start and on reconnect.
- A message that will not open holds the cursor and asks for the document;
  only when the current state still cannot open it is it passed over, with
  the notice there is today.
- No commit is staged from a state known to be behind.
- Catching up through `prev`, so that a device that was off through
  several epochs loses nothing those documents cover.

Built on 2026-12-13 (`runtime/catch_up.rs`, `runtime/md_documents.rs`):

- **Holding.** With sync on, a message this device cannot open stops the
  group's reading there instead of being passed over (`OnUnreadable::Hold`):
  the cursor stays below it, nothing after it is read first, and the tip is
  read at once (`md_rescue`, answered by the tip watch). A commit from this
  account's own place in the group is noted as another device having moved
  on (`StoredHold::sibling_commit`). The hold is kept per group in the store
  (`md.hold.<gid>`). A read of the tip that finds nothing newer for a held
  group marks it current as of when that read began; the message is then
  given up with the notice there was before, and reading goes on past it;
  the others this state cannot open at that epoch are then passed over at
  once, so a run of them costs one read of the tip. After another device's
  commit that waits until two minutes after the commit was seen, so that
  device has time to publish; one that never does (the account signed in
  somewhere without sync) does not stop the group's reading. A document that
  comes later still reads what was given up: moving forward reads again
  from the document's cursor. Without sync, or once a later state takes
  over, a message is passed over as before. The 45-second sync reads the
  tip again while any group is held, should a rescue have been missed. A read that stopped at a held message does not count as having
  reached the end, so a commit of this device's it did not see is not
  undone.
- **Behind, no commits.** A group with a hold, or behind another device's
  commit, refuses a change of this device's with "This group was changed on
  another of your devices, and that change has not reached this one yet",
  and the tip is read. It stays refused until that device's document comes:
  a commit from the epoch this device is at would split the group.
- **The tip first.** Each coordinator's stream reads the tip before it reads
  and whenever it opens again; streams opening together share one read, and
  one that cannot be had in ten seconds does not stop them, since a hold
  keeps what is unread.
- **Through `prev`.** A group moving forward walks its `prev` chain back to
  its own epoch, up to 64 documents, and keeps for each epoch between the
  document with the lowest cursor. The stream is read up to each one's
  cursor with the state before it, passing over only what that state cannot
  open, then that document's state is taken; last, the live document's, so
  this device sends from where the other device's ratchet is. A document
  further back that cannot be fetched ends the walk there, and the epochs
  before it are read as well as this device's state can. A read of the
  stream that fails leaves the group as it was, to be tried again.
- Tests: `crates/hushroom-cordn/tests/multi_device.rs` (a device away
  through two commits reads what was sent in each; a message another device
  has the key to waits for it, and a change made meanwhile is refused; a
  message nothing opens is given up once the tip has nothing newer; runs of
  bytes nothing opens, between Bob's messages, cost one read of the tip
  (seeded, `HUSHROOM_FUZZ_SEED` picks others); a stream
  opening after another device moved on reads the tip first), and
  `each_side_reads_through_the_others_commit_points` in
  `tests/interop_reference.rs`: the reference client walks Hushroom's chain
  across two commits with `walkGroupChain` and `catchUpGroupFromChain`, and
  Hushroom walks the reference's across one. Each test fails with its part
  switched off.

Left for later stages:

- Application sends are not held after a run of unreadable messages (a
  SHOULD in spec 10.6).
- A hold lasts while the tip cannot be read at all, as the spec has it: a
  group stays stopped at the message until a relay holding the tip answers.
- "Nothing newer" is what the relays answering within 600 ms of the first
  say. A slower relay with a newer tip can have a message given up early;
  it is read again when that tip is next read, as above.
- A group behind another device's commit that never publishes stays
  unable to take changes from this device; leaving and joining again is
  the way out.
- Whether a chain document is the state this device has (the epoch
  fingerprint) was not checked; since
  [stage 4](#stage-4-forks-and-repair) it is.

### Stage 4: forks and repair

- Detecting two branches at one epoch by fingerprint, and the three steps
  that pick one (spec 10).
- The self-update commit that mends two devices' diverged message keys,
  under the spec's limits (10.1).

Forks built on 2026-12-13 (`runtime/forks.rs`, `runtime/commits.rs`,
`runtime/md_documents.rs`), and the repair after them (`runtime/repair.rs`):

- **Losing on the stream.** A device that reads another device's commit
  from the same epoch ahead of its own (the same place in the group,
  sequenced first) knows its own lost: the change is not made ("you changed
  it on another of your devices at the same moment"), the group goes back
  to the state before, and the stage 3 hold waits for that device's
  document, taken in as a step forward. Before, the device took its own
  commit as landed and stayed on a branch nobody else followed. Between two
  Hushroom devices no fork then reaches the documents at all.
- **Fingerprints.** Each state a device holds is noted by its epoch
  fingerprint (epoch, tree hash, confirmed transcript hash), the last 16
  epochs, with the document it came from or went out as and a commit of
  its own the coordinator took first (`md.fork.<gid>`). A document at this
  device's epoch with the same fingerprint is a publish of the same state;
  with another, a fork. A later document whose `prev` chain passes a state
  other than the one this device held at that epoch, then one it held,
  parted from this branch there: a fork too, and not a step forward. A
  chain that only skips epochs nobody published (another member's commit)
  is a step forward.
- **Choosing.** As the reference client does: this device's own commit
  taken first keeps its branch; otherwise the first message from another
  member after this device's cursor that opens under one state only names
  it; otherwise a choice made before stands; otherwise the branch whose
  commit point has the lower cursor, then the live documents (higher
  cursor, then greater address). The device says which it did, once. One
  that keeps its branch publishes it over the other's document, chained to
  its own last document and not to the other branch's, so a device catching
  up through it never reads with the losing state; one that moves reads on
  from the winner's commit point.
- Tests: `tests/multi_device.rs` (two devices renaming at once both end on
  the first; the device whose change came first keeps it and publishes it
  again; a device on the other branch moves over on another member's word;
  with nothing else, devices taking the two documents in either order end
  on the earlier; a branch that parted further back is not taken for a step
  forward; another member's commit nobody published is no fork), and in `tests/interop_reference.rs`, Hushroom and a reference
  phone of one account racing in both orders: both, and Bob, end on the
  first commit's state, the reference by its own fork code. Each fails with
  its part switched off.

- **The repair.** Two devices sending at the same moment use the same key
  number, and each loses the other's message. That heals by itself: as
  each reads past the other's, they are in step again, with Hushroom and
  with the reference client alike (tested). So runs of lost messages are
  counted at the group's epoch, each once however often the stream is
  read, and at the second, the trouble having come back, a worker waits
  3 to 15 seconds (the other
  device saw the same, and one of them should go first) and commits an
  update of the account's own keys in the group: no proposal, which the
  admin rule lets any member make, Hushroom's and the reference client's
  alike. The new epoch gives the account's place fresh keys, and the
  devices take it through the document published after it. It is not made:
  - with sync off, which would leave the other device behind for good;
  - unless the tip was just read in full, every document in it taken in;
  - unless, after reading the stream again, the count still stands at the
    group's current epoch: any commit since, another device's repair
    included, already gave fresh keys;
  - while another device's commit waits for its document, a change of this
    device's is unconfirmed, or a proposal waits in the group, which the
    commit would carry;
  - more than once in ten minutes for a group, whatever the epochs.

  Two devices repairing at once settle as any two commits do, above; a
  repair that is not taken, or never reaches the coordinator, is dropped
  without a line in the timeline, since nobody asked for it, and nobody's
  timeline shows one that is.
- Tests: `tests/multi_device.rs` (two devices that lost each other's
  messages, with Alice no admin: one repair, and all three read each other
  after; both repairing at once make one change; a device that sees the
  other's repair waits for its document; a tip that cannot be read, a
  commit since, sync off, a proposal waiting, one run, which heals by
  itself: no repair;
  a repair that never reached the coordinator is undone without a word; a
  following device mends it by itself). Each guard's test fails with the
  guard switched off, except the ten-minute floor, which the epoch check
  already covers in them. In `tests/interop_reference.rs`, Hushroom, no
  admin, and a reference phone of the account send at the same moment
  twice; Hushroom leaves the first alone and repairs after the second; a
  reference Bob takes the commit and the phone takes the state after it
  from Hushroom's document.

Left for later:

- A device on the losing branch that sent messages in it: they are lost to
  the others, as the spec has it. A losing device that never publishes its
  state keeps the group stopped for itself only (stage 3).

### Stage 5: the rest

- The last-resort key package in the meta document, and the
  coordinator-by-coordinator resolution (11.5).
- A new pairing code when one has leaked (11).
- Deleting documents no longer needed (12).
- With sync on, a last-resort key package another device of the account
  put in the meta document, and that the coordinator serves, is taken in
  with no question asked ("Key Package Found on Another Device" is for an
  app that is not linked), and this device's own goes in the meta document
  coordinator by coordinator. Until then Hushroom carried another app's
  package forward and never took it in.
- With sync off, that question gets a third answer, "Link This Device",
  which opens the sync section of Settings, as cordn.net's does.

The account's key package, built on 2026-12-14 (`runtime/md_key_package.rs`,
`store.rs`, `runtime/coordinators.rs`, `runtime/key_packages.rs`):

- **One package for the account.** A device keeps one last-resort key
  package for every coordinator it uses, and notes which coordinators serve
  it (`key_package_claims`), where it used to make one for each. A device
  that finds a coordinator with none publishes the account's package there,
  not a new one. Removing a coordinator, or a package from one coordinator,
  keeps the package for the others.
- **In the meta document.** The meta document carries the package, its
  private half and the coordinators that serve it (`coordinators`, never an
  empty list a device did not mean). A change to that list is a reason to
  publish, like a tombstone.
- **Taken in.** A device reading a meta document takes the package in once
  it has checked it is the account's, a last-resort one, and that the
  private half belongs to it; one that is not is left out with a warning.
  Invitations that came before it are then read, and the key package views
  are asked again, so "Key Package Found on Another Device" goes away for
  a linked device's package. The meta document's list of coordinators
  replaces this device's, unless this device's own word on them has not
  gone out yet: each change of its own is counted (`md.kp_claims_changes`),
  and counted as sent once a meta document carrying it lands, or the tip
  already says the same. A package whose keys do not all match their
  private halves is refused; one not taken in for another reason, such as
  the store, leaves the meta document to be read again.
- **Signing out.** With sync on, signing out of a device takes its one-use
  packages back from the coordinators and leaves the last-resort one: it
  is the account's, and the other devices open invitations made with it.
- **The tip first.** With sync on, the app reads the tip before it asks
  the coordinators at start, for ten seconds at most, so a linked device's
  package is in before it could be taken for a stranger's.
- **Link This Device.** With sync off, the question has a button that opens
  Settings at the account page, where the sync section is. The question is
  not shown over Settings; it is asked again on leaving it only if the
  package is still another device's.
- Tests: `tests/multi_device.rs` (an invitation made with the desktop's
  package before the laptop is linked opens on the laptop once it is, with
  nothing asked; one package serves two coordinators, on both devices, and
  outlasts removing one; a list not yet sent is not taken back by another
  device's older one; another app's package is taken in and carried
  forward; a package that is another account's, not last-resort, or with
  another's private half, is refused; taking it off one of two
  coordinators reaches the other device; signing out of one linked device
  leaves the package for the other; removing a one-use package does not
  stop a device taking in the others' word). Each fails with its part switched
  off. In `tests/interop_reference.rs`,
  `an_invitation_opens_on_whichever_device_of_the_account_holds_its_key_package`:
  a reference phone takes Hushroom's package from its meta document and
  opens Bob's invitation made with it; Hushroom takes a reference device's
  newer package and opens the next. In `tests/key_package_directory.rs`, an
  account's package on two coordinators counts once.

Left for later:

- A coordinator serving a last-resort package of the account's that no
  device holds (spec 11.5, step 3) is still asked about rather than
  replaced: it may be an app of the account's that is not linked.
- Hushroom keeps a last-resort package published on every coordinator it
  uses, and makes a new one where a coordinator has none, so it never
  unpublishes the package everywhere and never sends the empty list that
  says so (spec 11.5). Removing it by hand from the last coordinator leaves
  the meta document's list as it was until the next one is published.
- Two devices that each published a package of their own before they were
  linked (any two from before this stage) settle on the one the
  coordinator serves: the device holding it notes it as the account's and
  publishes it, and the other takes it in. Until then the other device
  asks about it, as it did before; the question goes once the package is
  in. Tested in `two_devices_that_each_made_a_package_settle_on_the_one_served`,
  with the claims a store from before this stage is given when it is first
  opened (`a_store_from_before_claims_claims_its_last_resort_packages`).

Deleting old documents, built on 2026-12-14 (`runtime/md_cleanup.rs`):

- Each device notes what it uploads (`md.uploads`), one record a server:
  the address, the server, the group and epoch, the throwaway key that
  signed it, and whether a tip naming it, or chaining to it, was sent to
  the relays. That is noted just before the tip is sent, not once a relay
  says it took it: a slow relay may keep a tip it did not answer for in
  time, and a device stopped just after sending it never gets to note it.
- With the multi-device sync, it deletes from the server (BUD-02, signed
  by the key that uploaded it):
  - a meta document ten minutes after it first saw the tip list another
    (`CLEANUP_GRACE_MS`), for a device that read the tip before and is
    fetching it; the tombstones in it are not lost, the newer one carries
    them (spec 12);
  - a group document 1024 epochs or more behind the tip's for its group
    (`KEEP_EPOCHS`); a device further behind than that is caught up by the
    single document (spec 8.5). The spec asks only for as far back as a
    device catching up walks. Hushroom walks 64 links (`CHAIN_DEPTH`),
    but the reference client, and so cordn.net, walks up to 1000 links of
    the chain and stops with an error at the first that is gone
    (`walkGroupChain`), losing the group. Each epoch has at least one link, so 1000 links never reach
    further back than 1000 epochs, and with 1024 kept such a device never
    meets a deleted one. Group documents are small, so keeping that many
    costs little;
  - a document no tip was sent for, its publish having started again or
    stopped first, ten minutes after it was uploaded.
- Just before, it reads the tip, and deletes nothing it lists, whatever
  this device took in last. Nothing is deleted with sync off, or while the
  tip cannot be read. A blob the server no longer has counts as deleted; a
  delete that fails five times is given up. It runs at the end of the
  periodic sync; turning sync on and pairing do not wait for it.
- Tests: `tests/multi_device.rs` (an old meta document is kept for ten
  minutes, then deleted, and the current one kept; one the tip lists again
  is not deleted; nothing with sync off; of a group's documents, all but
  the last few epochs' are deleted with a small window standing in for
  `KEEP_EPOCHS`, none with the real one, and a device linked after still
  takes the group in; a document no tip listed is deleted after ten
  minutes, but not one whose tip a relay kept without answering in time; a
  device away while a link of its group's chain was deleted takes the
  tip's document, reads on, and publishes). Each fails with its part
  switched off. The test media server refuses a
  delete not signed by the key that uploaded the blob.

Left for later:

- Only what a device uploaded since this stage is deleted, and only by
  that device: documents from before, and those of a device that is no
  longer used, stay.
- The documents of a group the account left stay.
- `md.uploads` holds every group document of the last `KEEP_EPOCHS`
  epochs, and is read and written whole with each upload: with many busy
  groups that is a lot to rewrite each publish. A table a group would
  scale better.
- They are noted under the throwaway key that signed them. A new pairing
  code (spec 11) brings a new key; the device that makes it, and each
  device given it, keeps the old one for these deletes (below).
- The reference client's `walkGroupChain` throws when a link of the chain
  cannot be fetched, where Hushroom stops the walk and takes the tip's
  document (spec 8.5). `KEEP_EPOCHS` is set high enough that its walk
  never meets a deleted link, but another device of the account that
  deletes with a smaller window could still break it. Worth reporting
  upstream.
- Deleting has been tried on one real server only: on 2026-12-13,
  `tests/real_media_server.rs` uploaded one sealed document to
  cordn.feeds.relay.tools, the first of Hushroom's default media servers,
  signed by a fresh throwaway key; it was fetched (200), deleted with a
  request signed by the same key (200), and was gone after (404). Whether
  the other servers in use, cordn.net's included, take such a delete is not
  known. The test runs only when `HUSHROOM_REAL_MEDIA_SERVER` names a
  server.

A new pairing code, built on 2026-12-13 (`runtime/md_rotation.rs`):

- The pairing code holds where the tip is and the throwaway key that
  writes it. The tip's contents, and the document key in them, are sealed
  to the account's own key (spec 6, 7), so a code that leaked does not
  read the groups. Whoever has it can put an older tip back, which holds
  the devices' sync back, and see when they sync (spec 13). Settings said
  until now that the code reads the groups; it now says this, and that a
  code that leaked is replaced.
- "Make New Pairing Code", once sync is on, asks first, since the other
  devices stop syncing with this one until each is given the new code.
  This device publishes what it has, reads the tip, and puts the same
  groups, document key (or none, for a tip the reference client made) and
  servers in a tip at a new address (`d`) under a new throwaway key (spec
  11 has both change together). Each document the old tip lists is sent
  again under the new key, sealed afresh so at a new address, saying the
  same; a group's names the one it stands in for as the one before it.
  Whoever has the old code can delete what its key uploaded (a server
  lists a key's blobs, spec 12), and could otherwise take the new tip's
  documents away; and a device still on the old code that changes the meta
  document deletes the one before. Only once a relay has taken the new tip does the device
  switch to it; the new code is shown, to be pasted on the other devices.
  The old tip is left as it was.
- The old code is kept (`retired` in `md.config`: its key, `d` and
  relays), by the device that made the new code and by each device paired
  with it after another, only to delete what the device uploaded with its
  key once nothing needs it, and dropped once nothing it uploaded is left.
  Nothing the old code's own tip lists is deleted, and nothing at all
  under its key while that tip cannot be read: a device given back an
  older code than the one it made would otherwise delete the newer tip's
  documents, which the other devices are on. So devices still on the old
  code go on syncing with each other. A publish that waited for the tip
  while the code changed reads the new tip, not the old.
- A device still on the old code learns of it as spec 11 has it: another
  device moves a group on and that device's state never comes. When a
  message is given up after another device's commit (the two minutes of
  stage 3 past, and the tip read with nothing newer), the device notes
  that sync has stopped, and Settings says so: paste the new code if one
  was made on the other device, or there if it was made here, or turn sync
  on wherever the account is used without it, which looks the same. The
  chat says it too, once a stop, in a dialog that opens Settings or is
  put off; a stop found after this one went is shown there again. The
  chat waits 20 minutes first (`SYNC_STOPPED_SHOW_AFTER_MS`): a device
  that committed and was shut before its tip went out looks the same until
  its document comes. It
  shows only once a group moves on, so it can take a while; it goes when
  the device is paired again, makes a new code itself, turns sync off, is
  told to dismiss it, or takes in a document that moves a group on, as
  when the other device was only late. That last is loose: a third device
  still on the same code can clear it too. Both sides see it: the device
  that made the code sees the commits of one left on the old code the same
  way.
- Tests: `tests/multi_device.rs` (the new code differs in key and `d`, the
  new tip lists what the old did with each document sent again, a group's
  after the one it stands in for, the old tip is left as it was, the old
  code's key cannot delete what the new tip lists, and a device paired with the new code gets
  the group; no new code with sync off; a device on the old code finds
  sync stopped, but not before the wait is over, and once paired with the
  new code catches up, and a group it made in between reaches the other;
  the notice can be dismissed, and goes when a late document comes; it is
  shown over the chat once a stop, after the wait, and again for a stop
  found later; the meta document uploaded under the old key is deleted
  with it once the old tip lists it no more, by the device that made the
  new code and by one paired with it; a device given back the older code
  deletes nothing the newer tip lists; a device on the old code that
  changes the meta document and deletes its old one leaves the new tip
  readable by a device paired after).

Left for later:

- What the old tip lists stays on the servers until a device still on the
  old code moves it on, which may be never.
- The earlier links of a group's chain stay under the old key, so whoever
  has the old code can still delete them. A device of this account behind
  by a few epochs then takes the tip's document instead (spec 8.5); the
  reference client stops at a missing link.
- Sync found stopped after 20 minutes may still be a device that is only
  shut; its document ends the stop when it comes.
- Nothing tells the device that made the code which devices have taken it.
- A new code whose tip no relay took leaves the meta document sent for it
  on the server, under a key no device keeps.

## What is not known

- Whether ts-mls rc.12 and rc.13 read a `ClientState` written by Hushroom
  (above).
- Whether Staircase's tips carry `x` tags, and so whether a Staircase phone
  and a Hushroom desktop would share groups at all after this work.
  Staircase is not in this repository. cordn.net's do (2026-12-12).
- Whether the coordinators in use keep one last-resort key package for an
  account. The reference coordinator does unless it is set otherwise
  (`maxLastResortPerIdentity: 1`, read on 2026-12-07).
- How large a group's document is and how many a busy account writes in a
  day. Not measured. The keys kept for one past epoch measured about
  0.25 KB a member, and a whole state holds at least a leaf node for each
  member, so a group of 200 will be tens of kilobytes before sealing.

## Decisions this needs

All seven were decided on 2026-12-13, each as recommended: a shared leaf;
keep writing the pairing code there is and read the reference's too; a
seeded device may lose late messages from before its seed, and the Cordn
authors are to be asked about fields of Hushroom's own; documents on the
account's media servers, listed in the tip (a tip another app wrote is
read from the servers it lists); groups from pairing on, and older
messages from a backup file; and Settings says a device cannot be removed
short of a new account key.

1. **Shared leaf, as the spec has it, or a leaf for each device?**
   Recommended: shared leaf.
2. **Which pairing code?** Hushroom writes the form cordn.net and
   Staircase write; only the reference command-line client writes another
   (`naddr::nsec`). Recommended: keep writing the form there is, and read
   the reference's as well.
3. **What a seeded device may lose.** Hushroom keeps keys of the last five
   epochs so that late messages still open. They are beside the
   `ClientState`, not in it, so a device seeded from a document does not
   have them and cannot open a message that arrives late from an epoch
   before its seed. Either accept that, as the spec does, or carry them in
   a field of Hushroom's own in the group document, which needs the Cordn
   authors' word on unknown fields. Recommended: accept it, and ask them.
   cordn.net carries nothing extra in its documents either. What a device
   that moves forward from a document need not lose is the payload key of
   the epoch it left: cordn.net keeps that, and the spec now asks for it
   (14), so Hushroom keeps it too.
4. **Where documents are kept.** The Blossom servers the account already
   uses for media, with the throwaway signer, or servers chosen for this.
   Recommended: the same servers, listed in the tip.
5. **History on a new device.** Recommended: pairing gives the groups from
   now on, and the screen offers "bring my messages from a backup file"
   for what came before, which is the merge that exists.
6. **What the app says about removing a device.** With a shared leaf it
   cannot be done short of a new account key. Recommended: say so where
   devices are linked.
7. **Whether to start**, and whether stage 0's three remaining items go in
   ahead of that decision. Decided on 2026-12-12: start, with stage 0
   first; it is done.
