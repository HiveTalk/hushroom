# Multi-device: a proposal

Status: a draft to decide from, written 2026-12-06. Nothing here is built,
apart from what is marked done under [stage 0](#stage-0-stop-the-damage)
and the question about another device's key package
([what goes wrong today](#what-goes-wrong-today), point 3). The decisions
it needs are [at the end](#decisions-this-needs). On 2026-12-07 the work
was set aside for a release after 0.0.7; until it is done, Settings says
where devices are paired that groups are not shared between them.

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

## What Hushroom has

Found by reading the code on 2026-12-06; none of it was run for this.

| Part of the spec | In Hushroom | Where |
| --- | --- | --- |
| Tip: outer event, throwaway key, stable `d`, sealed owner-signed inner event | Yes, but the inner event holds only the DEK and servers: no `x` tags, and they are ignored when read | `crates/hushroom-cordn/src/md.rs` |
| Pairing code | Yes, in Staircase's form (base64 of JSON); the reference client writes `naddr::nsec`, and neither reads the other's | `md.rs`, `runtime/multi_device.rs` |
| Group and meta documents, DEK sealing, storing and fetching by address | No | |
| Reconciling, seeding, moving forward, tombstones | No | |
| Skipping a sibling's commit | Yes: a commit from the device's own leaf is refused as `SiblingCommit` before its path is applied, and the cursor moves on | `mls/codecs.rs`, `runtime/catch_up.rs` |
| Publishing a document after a commit | No | |
| State saved before a commit is posted; a post with no answer settled from the stream | Yes | `runtime/commits.rs` |
| Catching up before staging a commit | Yes | `runtime/groups.rs`, `runtime/inbox.rs` |
| Holding the cursor on a message that will not open | No: it is passed over, with one notice in the timeline | `runtime/catch_up.rs` |
| Fork detection and resolution, self-update repair | No | |
| Last-resort key package shared between devices | No: each device makes its own, and since 2026-12-07 asks before it takes the place of another device's | `runtime/coordinators.rs`, `runtime/key_packages.rs` |
| Reading and writing ts-mls `ClientState` bytes | Yes, tested against states ts-mls wrote; Hushroom's own output has never been read by ts-mls | `mls/codecs.rs`, `tests/mls_vectors.rs` |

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
   key number. Each drops the other's message as unreadable.
3. **Each device publishes its own last-resort key package.** Where the
   coordinator keeps one for an account, only one device's is served, and
   a Welcome made for that device's package cannot be opened on the other.
   Until 2026-12-07 the devices replaced each other's at every start.
   Since then a device that finds another's package served leaves it and
   asks whether to take its place (`reconcile_key_packages`,
   `take_over_last_resort`), so invitations stay with one device until
   the person moves them.
4. **"Generate New Sync Key" after pairing or after turning sync off**
   makes no new key: it publishes the tip again, without reading it first.
   Today that loses nothing, as the tip holds no inventory. Once tips do,
   it would wipe another client's.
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
- Still to do: make "Generate New Sync Key" read the tip before it writes
  one, and name it for what it does.
- Still to do: a message from the device's own leaf at a key number it
  has used is a sibling's send, not damage. Do not mark the group stale
  for it (spec 10.1).
- Done in part on 2026-12-07: Settings says, above the controls that pair
  devices, that using one account on several devices is not available yet
  and what a second device can break (`MULTI_DEVICE_NOTICE` in
  `src/ui/views/settings/account.rs`). Still to do: say in the restore and
  merge screens that a backup on a second device is a copy, not a linked
  device, until the stages below exist.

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

**To settle first, because the rest depends on it:** whether the two sides
can read each other's `ClientState`. Hushroom's codec follows ts-mls
2.0.0-rc.13 and the reference pins rc.12. Hushroom reads states that
ts-mls wrote; nothing has ever given ts-mls a state Hushroom wrote. One
test in the interop job answers it.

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

### Stage 3: read in the right order

- Reconcile the tip before opening the stream, at start and on reconnect.
- A message that will not open holds the cursor and asks for the document;
  only when the current state still cannot open it is it passed over, with
  the notice there is today.
- No commit is staged from a state known to be behind.
- Catching up through `prev`, so that a device that was off through
  several epochs loses nothing those documents cover.

### Stage 4: forks and repair

- Detecting two branches at one epoch by fingerprint, and the three steps
  that pick one (spec 10).
- The self-update commit that mends two devices' diverged message keys,
  under the spec's limits (10.1).

### Stage 5: the rest

- The last-resort key package in the meta document, and the
  coordinator-by-coordinator resolution (11.5).
- A new pairing code when one has leaked (11).
- Deleting documents no longer needed (12).

## What is not known

- Whether ts-mls rc.12 reads a `ClientState` written by Hushroom (above).
- Whether Staircase's tips carry `x` tags, and so whether a Staircase phone
  and a Hushroom desktop would share groups at all after this work.
  Staircase is not in this repository.
- Whether the coordinators in use keep one last-resort key package for an
  account. The reference coordinator does unless it is set otherwise
  (`maxLastResortPerIdentity: 1`, read on 2026-12-07).
- How large a group's document is and how many a busy account writes in a
  day. Not measured. The keys kept for one past epoch measured about
  0.25 KB a member, and a whole state holds at least a leaf node for each
  member, so a group of 200 will be tens of kilobytes before sealing.

## Decisions this needs

1. **Shared leaf, as the spec has it, or a leaf for each device?**
   Recommended: shared leaf.
2. **Which pairing code?** Hushroom writes Staircase's form and the
   reference client another. Recommended: read both, and keep writing
   Staircase's until it is known what Staircase reads.
3. **What a seeded device may lose.** Hushroom keeps keys of the last five
   epochs so that late messages still open. They are beside the
   `ClientState`, not in it, so a device seeded from a document does not
   have them and cannot open a message that arrives late from an epoch
   before its seed. Either accept that, as the spec does, or carry them in
   a field of Hushroom's own in the group document, which needs the Cordn
   authors' word on unknown fields. Recommended: accept it, and ask them.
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
   ahead of that decision. Recommended: yes to stage 0 now.
