# Cordn Feature Gap Analysis: Hushroom vs Protocol Spec & Web Client

This document details the features defined in the Cordn protocol specifications (`spec/` in the `Cordn-msg/cordn` repository) and implemented in the original reference web client ([`Cordn-msg/cordn-web`](https://github.com/Cordn-msg/cordn-web) / `cordn.net`) that are missing or incomplete in **Hushroom**.

Every claim below was checked against the code on 2026-12-23 (main at `3e252dec`). The first version of this document, written on 2026-12-20, was stale when it was written: it missed work that had landed on 2026-12-12 and 2026-12-13. What is built now is noted under "No longer gaps" at the end, so it is not mistaken for work still to do.

The aim, set on 2026-12-23, is parity with the web client's **settings pages**; its calendar and chat features are less urgent, and what a desktop cannot have is not a gap. The same list, with what was checked, is under "Cordn.net parity" in [open work](open-work.md).

---

## cordn.net settings pages

- **Emoji packs (NIP-30).** The web client has a settings page for them (`chatEmojiPacks.svelte.ts`, `PublishedEmojiPacks.svelte`, `chatEmojiCollection.svelte.ts`): discover, preview and install `kind: 30030` sets from relays, and keep a personal collection. Hushroom decodes `emoji-media` and renders standard palettes, but has no page to add a pack by `naddr`, search relays for one, or remove one.
- **A page per coordinator.** The web client has one: the server's own name and description, the groups that use it, its key packages, and fetching invitations from it by hand. Hushroom has the coordinators list and learns a coordinator's metadata (`ca89e5f5`), but not the page.
- **Backup export without history.** The export backend takes `include_messages`; the UI hardcodes it on (`settings/account.rs`), where the web client offers the choice.
- **Key-packages page.** Built, but differs three ways: no switch to publish a package by itself, no labels marking one-use packages, and a package another device holds reads "Open on another device" where the web client says "orphaned".
- **Group details.** The dialog exists (0.1.2), but the web client's also lists saved states and the messages that could not be opened (its Advanced section), and offers admin add/remove inside it; Hushroom keeps those on the right-click menu only.

## cordn.net calendar

The calendar itself is built; what is left:

- **A cover picture.** The wire format carries `image`; the event form has no field for it and the card does not render one.
- **Time zones.** A zone id is shape-checked only (`is_zone_name`); the author's zone is never shown.
- **Actions on an event row.** Reply exists; reactions, pins and forwarding do not.
- **Revive a cancelled event.** Edit is offered only while the event is not cancelled, though a later-version revive is already handled inbound.
- **Reminders.** A fixed ten-minute lead, kept in memory only, none for all-day events, and "what was reminded" is not persisted (`reminders.rs`).
- **All-day events.** The form picks the last covered day; the wire already sends the day after, so it is a form fix.

## cordn.net chat content

- **Event cards and event links.** The web client lays an event out Discord-style and links to it (`<prefix>/chat/<group>/e/<id>`), rendering the card for members and a join card for others. Hushroom has the pieces unused (`links::message_share`, `GroupTarget::Message`, `Listed::item`, `AppState::calendars`).
- **Recording a voice note.** Playing one is built — the waveform and seeking (`voice_waveform.rs`, `VoiceMessage`, `Action::ToggleVoiceMessage`), read from the `imeta` fields `is_voice_note()` and `duration_ms`. The web client also records one in the browser (`VoiceNotePlayer.svelte`); Hushroom has no capture UI.

## Other deltas still open

- **Remove-then-re-add on join approval.** When an admin accepts a request from a pubkey the group already lists (a member re-joining after losing local state), the web client removes and re-adds in one flow; Hushroom's `approve_join_request` takes the key package and adds, so the admin removes the member first. (Auto-approving requests themselves is built — see below.)
- **Rich cards for Nostr events.** Pasted `nevent1`, `naddr1` and `note1` pointers resolve to cards (`reference_cards.rs`), but a NIP-34 pull request gets only the generic kind card, not the web client's `GitPullRequestEmbed.svelte` (repository target, `branch → target` routing, commits, labels, collapsible description), and NIP-84 highlights get no formatted quote with attribution.
- **Product news feed and tip jar.** The web client's `/chat/news` — formatted release notes, unread marks, a Lightning donation page — has no counterpart.
- **Unopened-payload classification.** The web client's `chatGroupRecovery.ts` sorts what will not open into `behind`, `foreign-keys`, `catch-up` and `poisoned`. Hushroom keeps the last epochs (`RETAIN_EPOCHS = 5`) to open slightly delayed messages and marks the group stale, without classifying the cause.

## No longer gaps

Built on 2026-12-12 and 2026-12-13, after the reading the first version of this document was written from:

- **Multi-device state synchronization** (`spec/applications/multi-device.md`). Stages 0–5 of [multi-device](multi-device.md) are merged: linked devices share the groups and their MLS state through the tip and group/meta documents, with fork detection and repair, the account's one shared last-resort key package, deletion of old documents, and a new pairing code on leak. Settings gained the sync section in 0.1.4 (`cac035f9`). What remains is edge cases the spec itself leaves open, listed under "Left for later" in the plan.
- **Auto-approve join requests.** The folders document's `auto_admit` flag, a drain of new requests during inbox polling, `admit_pending_join_requests` for the backlog when the toggle goes on, and the toggle in the group-details dialog.
- **Local petnames.** `store_petnames`/`set_petname`, private display names that override profile names without reaching relays.
- **Timed muting.** 15 minutes to forever in the mute dialog, with `mute_until` synced in the folders document.
- **Nostr event embeds.** `reference_cards.rs` resolves and cards notes, articles and events of other kinds.
- **Voice-note playback.** Waveform and seeking, as above; only recording is missing.
