# Cordn Feature Gap Analysis: Hushroom vs Protocol Spec & Web Client

This document details the features defined in the Cordn protocol specifications ([`spec/`](/Users/bk/github/cordn/spec)) and implemented in the original reference web client ([`Cordn-msg/cordn-web`](https://github.com/Cordn-msg/cordn-web) / `cordn.net`) that are currently missing or incomplete in **Hushroom**.

---

## 1. Multi-Device State Synchronization (Full Spec Gap)

*References: [`spec/applications/multi-device.md`](/Users/bk/github/cordn/spec/applications/multi-device.md), Hushroom [`docs/multi-device.md`](/Users/bk/github/hushroom/docs/multi-device.md)*

- **Protocol Spec & Cordn Web:**
  - All devices belonging to an account share a **single MLS leaf** per group (one `ClientState`, one membership, shared per-epoch secrets).
  - Devices synchronize state using two types of NIP-44 encrypted documents uploaded to Blossom storage with throwaway key signatures:
    - **Group Documents:** Snapshot of `ClientState`, monotonic stream cursor, coordinator endpoint info, and `prev` address for offline catch-up.
    - **Meta Documents:** Tombstones for soft-deleted groups and the account's last-resort KeyPackages with private keys.
  - A mutable Nostr **Tip** (signed with an ephemeral key, content sealed to owner) lists `x` tags pointing to active document SHA-256 hashes.
  - When a sibling device commits, other devices fast-forward their `ClientState` from the newly published document without receiving a Welcome.
  - Includes leaf fork detection (by tree hash and transcript hash) and convergence discipline.
- **Current Hushroom Implementation:**
  - Only uses the tip/pairing mechanism to synchronize folder layouts and read marks.
  - **Does not synchronize MLS group states or documents across devices** (tracked as Stages 1–5 in `docs/multi-device.md`). Two active devices sharing an account will fork and corrupt group state upon committing.

---

## 2. Group Administration & Membership Flow

- **Auto-Approve Join Requests:**
  - **Cordn Web:** Features a dedicated background engine (`chatAutoApprove.svelte.ts`, `chatAutoApprovePolicy.ts`) allowing group admins to toggle "Auto-approve join requests". Requests are drained in serial batches of up to 15 per MLS Commit with strict safety guards (ignoring already-added members and previously removed pubkeys).
  - **Hushroom:** Only provides manual, one-by-one join request approval or rejection.
- **Auto-Eviction / Re-Add Handling:**
  - **Cordn Web:** When an admin accepts a join request from a pubkey that is already recorded as an existing member (e.g., re-joining after losing local device state), it automatically initiates a remove-then-re-add commit sequence.
  - **Hushroom:** Fails or requires the administrator to manually kick/remove the user first before approving.

---

## 3. Rich Messaging & External Nostr Embeds

- **NIP-34 Git Pull Requests & Issues:**
  - **Cordn Web:** Renders rich interactive cards (`GitPullRequestEmbed.svelte`) for NIP-34 PR events (`kind: 1618` / `1617`), displaying repository target, branch routing (`branch → target`), commit hashes, labels, and collapsible descriptions.
  - **Hushroom:** Contains static link parsing helpers in `git_links.rs` (inherited from Staircase), but does not fetch or render live Nostr event cards for NIP-34 pull requests or issues.
- **NIP-84 Highlights & Event Pointer Embeds:**
  - **Cordn Web:** Resolves pasted `nevent1`, `naddr1`, and `note1` pointers over Nostr relays (`NostrEventEmbed.svelte`). Supports NIP-84 highlights (formatted quotes, context sentences, author attributions, source links), long-form articles (`kind: 30023`), and profile metadata.
  - **Hushroom:** Renders Markdown links and plain text; does not resolve or embed external Nostr event cards in message timelines.
- **Voice Notes (IMETA Audio with Waveforms):**
  - **Cordn Web:** In-browser audio recording and interactive voice note player (`VoiceNotePlayer.svelte`) rendering seekable waveform bars precomputed from `imeta` metadata.
  - **Hushroom:** Defines `is_voice_note()` and `duration_ms` in `imeta.rs`, but has no audio recording UI or interactive waveform playback in its Cordn message views (only legacy Discord voice hooks).

---

## 4. Custom Emoji Packs & Collections (NIP-30)

- **Cordn Web:**
  - Full support for NIP-30 custom emoji sets (`kind: 30030`) via `chatEmojiPacks.svelte.ts` and `PublishedEmojiPacks.svelte`.
  - Allows discovering, previewing, and installing emoji packs from relays.
  - Personal emoji collections (`chatEmojiCollection.svelte.ts`) with custom shortcodes that embed images directly via `emoji-media` tags.
- **Hushroom:**
  - Supports decoding `emoji-media` and standard Discord emoji palettes, but lacks UI and relay querying for NIP-30 emoji pack subscription and management.

---

## 5. Local Client & UX Conveniences

- **Local-First Petnames:**
  - **Cordn Web:** Local-first nickname assignment (`chatPetnames.svelte.ts`) allowing users to assign private display names to any pubkey/npub (e.g., "Alice (Work)"), which immediately overrides headers, bubbles, and mentions without leaking to relays.
  - **Hushroom:** Displays Nostr profile names and NIP-05 handles directly; no local petname override system.
- **Granular Group Muting:**
  - **Cordn Web:** Supports timed mutes (`1 hour`, `8 hours`, `1 day`, `1 week`, `Always`) that suppress notifications while tracking mute cutoffs to prevent notification floods upon unmute.
  - **Hushroom:** Has binary mute toggles for channels/folders, but lacks timed or scheduled muting.
- **Integrated Product News Feed & In-App Tip Jar:**
  - **Cordn Web:** Dedicated `/chat/news` feed showing formatted release notes, unread indicators, and a built-in Lightning donation interface for supporters.
  - **Hushroom:** Uses native system notifications, GitHub release tags, and local markdown docs.

---

## 6. Diagnostics, Group Recovery & Unopened Payloads

- **Unopened Message Classification (`chatGroupRecovery.ts`):**
  - **Cordn Web:** Classifies unopenable payloads into distinct diagnosis states:
    - `behind`: local device missed an epoch transition and must fetch state documents.
    - `foreign-keys`: other members advanced on an alternate fork/line.
    - `catch-up`: the message was sequenced before an adopted document boundary.
    - `poisoned`: internal MLS cryptographic state failure.
  - **Hushroom:** Keeps the last 5 epochs (`RETAIN_EPOCHS = 5`) in memory to open slightly delayed messages, but displays a generic unopenable message placeholder without classifying fork or catch-up states.
