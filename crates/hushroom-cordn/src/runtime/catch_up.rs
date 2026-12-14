//! Receiving from a group's stream: catching up on what was missed, applying
//! commits and messages to the store, and following coordinators live.

use super::*;

/// What the timeline says where the stream held something this device could
/// not read.
pub const UNREADABLE_NOTICE: &str = "A message here could not be decrypted on this device. If more go missing, leave the group and join it again.";

/// How the stored row holding that notice is told from other system rows:
/// its event id starts with this.
pub const UNREADABLE_EVENT_PREFIX: &str = "sys-unreadable-";

/// What the timeline says where another device of this account sent a
/// message with a key this device had used too, so it could not be read
/// here (Cordn multi-device 10.1). The group is not behind for it.
pub const SIBLING_SEND_NOTICE: &str =
    "A message sent from this account on another device could not be read on this one.";

/// Records that `msg` could not be read. A device with nowhere else to fetch
/// the group's state from must say so in sight rather than pass over it
/// (Cordn multi-device section 10.6), so the timeline gets one line for each
/// run of them: the first puts it there and marks the group stale, and the
/// mark stays until the group is followed again.
fn note_unreadable(
    record: &mut GroupRecord,
    rows: &mut Vec<MessageRecord>,
    msg: &GroupMessageRecord,
) {
    if record.behind_cursor.is_some() {
        return;
    }
    record.behind_cursor = Some(msg.cursor);
    record.branch = Some("stale".into());
    rows.push(MessageRecord {
        gid: record.gid.clone(),
        cursor: msg.cursor,
        event_id: format!("{UNREADABLE_EVENT_PREFIX}{}", msg.cursor),
        sender: String::new(),
        kind: KIND_SYSTEM,
        created_at: msg.at / 1000,
        at_ms: msg.at,
        direction: "inbound".into(),
        content: UNREADABLE_NOTICE.into(),
        tags: Vec::new(),
        media_key: None,
    });
}

/// How a read treats a message this device cannot open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OnUnreadable {
    /// Say so in the timeline and read on: a device with nowhere else to
    /// get the group's state from, or a read that has every state there is.
    PassOver,
    /// Stop there and read the tip: another device of this account may hold
    /// the state that opens it (Cordn multi-device 10.6).
    Hold,
}

/// How long a hold that follows a commit from another device of this
/// account waits for that device's document before the message is given up.
/// That device publishes as soon as its commit lands; one that never does
/// (the account signed in elsewhere without sync) must not stop the group.
const SIBLING_GRACE_MS: i64 = 120_000;

/// What to do with a message that did not open, under a hold: `true` to
/// give it up and read on, `false` to stop at it. A message is given up
/// once a read of the tip that began after reading stopped there found
/// nothing newer for the group, and, after another device's commit, once
/// [`SIBLING_GRACE_MS`] has passed since that commit. Once one is given up,
/// the others this state cannot open at that epoch are passed over at once:
/// the tip was asked, and a document that comes later reads them again.
fn give_up(hold: &mut Option<StoredHold>, cursor: i64, epoch: u64, now: i64) -> bool {
    if let Some(h) = hold.as_mut() {
        if h.given_up_epoch == Some(epoch) {
            return true;
        }
        if h.cursor == Some(cursor) {
            let given_up = h.confirmed_ms.is_some_and(|c| {
                c >= h.since_ms
                    && (h.sibling_commit.is_none() || c >= h.sibling_since_ms + SIBLING_GRACE_MS)
            });
            if given_up {
                h.cursor = None;
                h.confirmed_ms = None;
                h.given_up_epoch = Some(epoch);
            }
            return given_up;
        }
    }
    let h = hold.get_or_insert_with(StoredHold::default);
    h.cursor = Some(cursor);
    h.since_ms = now;
    h.epoch = epoch;
    h.confirmed_ms = None;
    false
}

/// [`give_up`], noting in `sync_stopped` when the message is given up after
/// another device's commit: that device's state never reached this one, so
/// sync between them has stopped (multi-device 11).
fn give_up_after(
    hold: &mut Option<StoredHold>,
    cursor: i64,
    epoch: u64,
    now: i64,
    sync_stopped: &mut bool,
) -> bool {
    let after_sibling = hold
        .as_ref()
        .is_some_and(|h| h.sibling_commit.is_some() && h.given_up_epoch != Some(epoch));
    let given_up = give_up(hold, cursor, epoch, now);
    *sync_stopped |= given_up && after_sibling;
    given_up
}

/// Whether `row` is the line saying another device's message could not be
/// read here.
fn is_sibling_notice(row: &MessageRecord) -> bool {
    row.kind == KIND_SYSTEM && row.content == SIBLING_SEND_NOTICE
}

impl AccountRuntime {
    /// Takes the lines saying a message could not be read out of this
    /// device's copy of the conversation, and says how many there were.
    /// Nothing is read that was not before, and no other device is told:
    /// the group is no longer marked as having something unread in it, so
    /// the next message this device cannot open is said again.
    pub async fn clear_unreadable_notices(&self, gid: &str) -> Result<usize, RuntimeError> {
        let lock = self.group_lock(gid).await;
        let _guard = lock.lock().await;
        let cleared = {
            let store = self.store.locked();
            let Some(mut record) = store.load_group(gid)? else {
                return Err(RuntimeError::Invalid(format!("Group {gid} not found")));
            };
            let cleared = store.delete_messages_with_event_prefix(gid, UNREADABLE_EVENT_PREFIX)?;
            if record.behind_cursor.is_some() || record.branch.is_some() {
                record.behind_cursor = None;
                record.branch = None;
                store.save_group(&record)?;
            }
            cleared
        };
        let _ = self.events_tx.send(RuntimeEvent::GroupUpdated {
            gid: gid.to_string(),
        });
        Ok(cleared)
    }

    pub async fn catch_up_group(&self, gid: &str) -> Result<usize, RuntimeError> {
        let added = {
            let lock = self.group_lock(gid).await;
            let _guard = lock.lock().await;
            self.catch_up_group_locked(gid).await
        };
        self.finish_settled_commits(gid).await;
        added
    }

    /// Reads the group's stream to its end. A commit of this account's that
    /// the whole read did not hold never landed, and is undone.
    pub(super) async fn catch_up_group_locked(&self, gid: &str) -> Result<usize, RuntimeError> {
        let added = self.read_group_locked(gid).await?;
        // A read that stopped at a message held unread did not reach the
        // end, so it cannot say a commit never landed.
        if !self.reading_held(gid) {
            self.withdraw_unlanded_commit(gid, true)?;
        }
        Ok(added)
    }

    /// Reads the group's stream to its end and takes in what it holds.
    pub(super) async fn read_group_locked(&self, gid: &str) -> Result<usize, RuntimeError> {
        let record = self
            .store_group(gid)?
            .ok_or_else(|| RuntimeError::Invalid(format!("Group {gid} not found")))?;
        if record.status != "active" {
            return Ok(0);
        }
        let api = self.session(&record.coordinator_pubkey).await?;
        let mut pages = api.msg_fetch_pages(vec![GroupCursor {
            gid: gid.to_string(),
            after: (record.fetch_cursor > 0).then_some(record.fetch_cursor),
        }]);
        // Each page is taken in before the next is asked for: a long backlog
        // is not held whole, and a page that fails costs only what follows it.
        let mut added = 0;
        loop {
            match pages.next_page().await {
                Ok(Some(messages)) => {
                    self.record_coordinator_result(&record.coordinator_pubkey, Ok(()));
                    added += self.ingest_messages_locked(gid, &messages)?;
                    if self.reading_held(gid) {
                        return Ok(added);
                    }
                }
                Ok(None) => return Ok(added),
                Err(e) => {
                    let msg = e.to_string();
                    self.record_coordinator_result(&record.coordinator_pubkey, Err(&msg));
                    return Err(RuntimeError::Coordinator(msg));
                }
            }
        }
    }

    /// Reads the group's stream up to and including `until` with the state
    /// it has, passing over what that state cannot open: when a later state
    /// takes over at `until`, this is all this one will ever read (Cordn
    /// multi-device 8.5).
    pub(super) async fn read_group_until_locked(
        &self,
        gid: &str,
        until: i64,
    ) -> Result<usize, RuntimeError> {
        let record = self
            .store_group(gid)?
            .ok_or_else(|| RuntimeError::Invalid(format!("Group {gid} not found")))?;
        if record.fetch_cursor >= until {
            return Ok(0);
        }
        let api = self.session(&record.coordinator_pubkey).await?;
        let mut pages = api.msg_fetch_pages(vec![GroupCursor {
            gid: gid.to_string(),
            after: (record.fetch_cursor > 0).then_some(record.fetch_cursor),
        }]);
        let mut added = 0;
        loop {
            match pages.next_page().await {
                Ok(Some(messages)) => {
                    self.record_coordinator_result(&record.coordinator_pubkey, Ok(()));
                    let past = messages.iter().any(|m| m.cursor > until);
                    let within: Vec<GroupMessageRecord> =
                        messages.into_iter().filter(|m| m.cursor <= until).collect();
                    added += self.ingest_messages_with(gid, &within, OnUnreadable::PassOver)?;
                    if past {
                        return Ok(added);
                    }
                }
                Ok(None) => return Ok(added),
                Err(e) => {
                    let msg = e.to_string();
                    self.record_coordinator_result(&record.coordinator_pubkey, Err(&msg));
                    return Err(RuntimeError::Coordinator(msg));
                }
            }
        }
    }

    pub async fn catch_up_coordinator(
        &self,
        coordinator_pubkey: &str,
    ) -> Result<usize, RuntimeError> {
        let coord = coordinator_pubkey.trim().to_ascii_lowercase();
        let groups: Vec<GroupInfo> = self
            .store_group_infos()?
            .into_iter()
            .filter(|g| g.status == "active" && g.coordinator_pubkey.eq_ignore_ascii_case(&coord))
            .collect();
        if groups.is_empty() {
            return Ok(0);
        }
        let api = self.session(&coord).await?;
        let cursors: Vec<GroupCursor> = groups
            .iter()
            .map(|g| GroupCursor {
                gid: g.gid.clone(),
                after: (g.fetch_cursor > 0).then_some(g.fetch_cursor),
            })
            .collect();
        let mut pages = api.msg_fetch_pages(cursors);
        let mut total_added = 0;
        // A group whose page could not be taken in is left where it stood:
        // taking in its later pages would move it past what it missed.
        let mut stopped: HashSet<String> = HashSet::new();
        loop {
            let messages = match pages.next_page().await {
                Ok(Some(messages)) => {
                    self.record_coordinator_result(&coord, Ok(()));
                    messages
                }
                Ok(None) => break,
                Err(e) => {
                    let msg = e.to_string();
                    self.record_coordinator_result(&coord, Err(&msg));
                    return Err(RuntimeError::Coordinator(msg));
                }
            };
            let mut per_group: HashMap<String, Vec<GroupMessageRecord>> = HashMap::new();
            for m in messages {
                per_group.entry(m.gid.clone()).or_default().push(m);
            }
            for (gid, msgs) in per_group {
                if stopped.contains(&gid) {
                    continue;
                }
                let lock = self.group_lock(&gid).await;
                let _guard = lock.lock().await;
                match self.ingest_messages_locked(&gid, &msgs) {
                    Ok(added) => {
                        total_added += added;
                        // Its later pages wait for the message held unread.
                        if self.reading_held(&gid) {
                            stopped.insert(gid);
                        }
                    }
                    Err(_) => {
                        stopped.insert(gid);
                    }
                }
            }
        }
        // This read began at no known moment relative to a commit's post,
        // so it cannot say a commit never landed. A read of the one group
        // under its lock can.
        let with_commits = {
            let store = self.store.locked();
            store.groups_with_pending_commits().unwrap_or_default()
        };
        for gid in with_commits {
            if !groups.iter().any(|g| g.gid == gid) {
                continue;
            }
            if self.has_unsettled_commit(&gid).unwrap_or(false) {
                if let Ok(added) = self.catch_up_group(&gid).await {
                    total_added += added;
                }
            } else {
                self.finish_settled_commits(&gid).await;
            }
        }
        Ok(total_added)
    }

    pub async fn catch_up_all_groups(&self) -> Result<usize, RuntimeError> {
        let groups = self.store_group_infos()?;
        let mut coords: BTreeSet<String> = BTreeSet::new();
        for g in groups {
            if g.status == "active" {
                coords.insert(g.coordinator_pubkey.to_ascii_lowercase());
            }
        }
        let mut total_added = 0;
        for coord in coords {
            if let Ok(added) = self.catch_up_coordinator(&coord).await {
                total_added += added;
            }
        }
        Ok(total_added)
    }

    pub async fn ingest_stream_message(
        &self,
        msg: GroupMessageRecord,
    ) -> Result<usize, RuntimeError> {
        let gid = msg.gid.clone();
        let added = {
            let lock = self.group_lock(&gid).await;
            let _guard = lock.lock().await;
            self.ingest_messages_locked(&gid, &[msg])
        };
        self.finish_settled_commits(&gid).await;
        added
    }

    /// Whether reading the group's stream stopped at a message held unread.
    pub(super) fn reading_held(&self, gid: &str) -> bool {
        self.store
            .locked()
            .load_md_hold(gid)
            .ok()
            .flatten()
            .is_some_and(|h| h.cursor.is_some())
    }

    /// How this device treats a message it cannot open: it holds it while
    /// multi-device sync is on and its tip can be read, which is what ends a
    /// hold, and passes over it otherwise.
    pub(super) fn on_unreadable(&self) -> OnUnreadable {
        let cfg = self.store.locked().load_md_config();
        if cfg.is_ok_and(|cfg| self.md_ready(&cfg)) {
            OnUnreadable::Hold
        } else {
            OnUnreadable::PassOver
        }
    }

    pub(super) fn ingest_messages_locked(
        &self,
        gid: &str,
        incoming: &[GroupMessageRecord],
    ) -> Result<usize, RuntimeError> {
        self.ingest_messages_with(gid, incoming, self.on_unreadable())
    }

    pub(super) fn ingest_messages_with(
        &self,
        gid: &str,
        incoming: &[GroupMessageRecord],
        on_unreadable: OnUnreadable,
    ) -> Result<usize, RuntimeError> {
        if incoming.is_empty() {
            return Ok(0);
        }
        let mut sorted = incoming.to_vec();
        sorted.sort_by_key(|m| m.cursor);

        let info = self
            .store_group_info(gid)?
            .ok_or_else(|| RuntimeError::Invalid(format!("Group {gid} not found")))?;
        if sorted.last().is_none_or(|m| m.cursor <= info.fetch_cursor) {
            return Ok(0);
        }

        let mut record = self
            .store_group(gid)?
            .ok_or_else(|| RuntimeError::Invalid(format!("Group {gid} not found")))?;
        let prev_summary = (
            record.epoch,
            record.status.clone(),
            record.metadata.clone(),
            record.member_count,
            record.other_member.clone(),
            record.behind_cursor,
            record.branch.clone(),
        );
        let prev_cursors = (
            record.fetch_cursor,
            record.last_cursor,
            record.unread_count,
            record.mention_count,
        );
        let mut group = CordnGroup::restore_snapshot(&record.state_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let own_pk = self.signer.pubkey_hex();
        let mut new_rows = Vec::new();
        let mut new_unread = 0u32;
        let mut new_mentions = 0u32;
        // Commits of this account's whose fate the stream has yet to show.
        let mut commits = {
            let store = self.store.locked();
            store.pending_commits(gid)?
        };

        // The admins the group names, kept as the stream is read so that a
        // commit which changes them can be said in the timeline.
        let admins_of = |group: &CordnGroup| {
            group
                .metadata()
                .map(|m| m.admin_pubkeys)
                .unwrap_or_default()
        };
        let mut admins = admins_of(&group);

        // Where reading stopped for want of a state another device holds.
        // One from an epoch the group has since left is over.
        let hold_before = {
            let store = self.store.locked();
            store.load_md_hold(gid)?
        };
        let mut hold = match on_unreadable {
            OnUnreadable::Hold => hold_before.clone().filter(|h| group.epoch() <= h.epoch),
            OnUnreadable::PassOver => None,
        };
        let mut rescue = false;
        // Another device of the account moved the group on and its state
        // never came: sync between them has stopped (multi-device 11).
        let mut sync_stopped = false;
        let now = now_unix_millis();

        for msg in sorted {
            if msg.cursor <= record.fetch_cursor {
                continue;
            }
            // Nothing after a message held unread is read before it.
            if hold
                .as_ref()
                .and_then(|h| h.cursor)
                .is_some_and(|held| msg.cursor > held)
            {
                break;
            }
            if !commits.is_empty() {
                self.settle_commits_at(&mut commits, &msg, &mut group)?;
                admins = admins_of(&group);
            }
            // Check outbound echo first (MLS cannot self-decrypt own PrivateMessage).
            let echo = {
                let store = self.store.locked();
                store.take_outbound_echo(&msg.msg_64)?
            };
            if let Some(echo) = echo {
                let already = {
                    let store = self.store.locked();
                    store.has_message_event(gid, &echo.event_id)?
                        || store.has_message_cursor(gid, msg.cursor)?
                };
                if !already && echo.kind != KIND_SYSTEM {
                    new_rows.push(MessageRecord {
                        gid: gid.to_string(),
                        cursor: msg.cursor,
                        event_id: echo.event_id,
                        sender: own_pk.to_string(),
                        kind: echo.kind,
                        created_at: echo.created_at,
                        at_ms: msg.at,
                        direction: "outbound".into(),
                        content: echo.content,
                        tags: echo.tags,
                        media_key: echo.media_key,
                    });
                }
                record.fetch_cursor = msg.cursor;
                record.last_cursor = record.last_cursor.max(msg.cursor);
                continue;
            }

            {
                let store = self.store.locked();
                if store.has_message_cursor(gid, msg.cursor)? {
                    record.fetch_cursor = msg.cursor;
                    record.last_cursor = record.last_cursor.max(msg.cursor);
                    continue;
                }
            }

            // Unseal outer layer using current epoch or retained former epoch payload key.
            let mls_bytes = match unseal_with_fallback(&group, &msg.msg_64) {
                Some(bytes) => bytes,
                None => {
                    if on_unreadable == OnUnreadable::Hold
                        && !give_up_after(
                            &mut hold,
                            msg.cursor,
                            group.epoch(),
                            now,
                            &mut sync_stopped,
                        )
                    {
                        rescue = true;
                        break;
                    }
                    record.fetch_cursor = msg.cursor;
                    record.last_cursor = record.last_cursor.max(msg.cursor);
                    note_unreadable(&mut record, &mut new_rows, &msg);
                    continue;
                }
            };

            let members_before = group.members();
            let epoch_before = group.epoch();
            match group.process_with_admin_policy(&mls_bytes) {
                ProcessOutcome::Application {
                    sender_identity_hex,
                    authenticated_data,
                    payload,
                    former_epoch,
                    ..
                } => {
                    // A message of the current epoch opened: this device
                    // follows the group again.
                    if !former_epoch {
                        record.behind_cursor = None;
                        record.branch = None;
                    }
                    let Ok(aad_sender) = std::str::from_utf8(&authenticated_data) else {
                        record.fetch_cursor = msg.cursor;
                        continue;
                    };
                    if aad_sender.is_empty()
                        || !aad_sender.eq_ignore_ascii_case(&sender_identity_hex)
                    {
                        record.fetch_cursor = msg.cursor;
                        continue;
                    }
                    let Ok(env) = Envelope::decode(&payload) else {
                        record.fetch_cursor = msg.cursor;
                        continue;
                    };
                    if !env.pubkey.eq_ignore_ascii_case(&sender_identity_hex) {
                        record.fetch_cursor = msg.cursor;
                        continue;
                    }
                    let already = {
                        let store = self.store.locked();
                        store.has_message_event(gid, &env.id)?
                    };
                    if !already {
                        let media_key = carries_encrypted_media(&env.tags)
                            .then(|| group.exporter_encrypted_media().ok())
                            .flatten()
                            .map(|k| k.to_vec());
                        let is_own = sender_identity_hex.eq_ignore_ascii_case(own_pk);
                        let mentioned = !is_own
                            && parse_mentions(&env.tags, &env.content)
                                .iter()
                                .any(|p| p.eq_ignore_ascii_case(own_pk));
                        let env_kind = i32::from(env.kind);
                        if !is_own && !crate::chat::kinds::is_stream_hidden(env_kind) {
                            new_unread = new_unread.saturating_add(1);
                            if mentioned {
                                new_mentions = new_mentions.saturating_add(1);
                            }
                        }
                        new_rows.push(MessageRecord {
                            gid: gid.to_string(),
                            cursor: msg.cursor,
                            event_id: env.id,
                            sender: sender_identity_hex,
                            kind: env_kind,
                            created_at: env.created_at,
                            at_ms: msg.at,
                            direction: if is_own {
                                "outbound".into()
                            } else {
                                "inbound".into()
                            },
                            content: env.content,
                            tags: env.tags,
                            media_key,
                        });
                    }
                }
                ProcessOutcome::CommitApplied {
                    sender_identity_hex,
                    proposals,
                    removed_self,
                    ..
                } => {
                    if removed_self {
                        record.status = "removed".into();
                    }
                    // Each state this device holds is noted (Cordn
                    // multi-device 10), the ones a pass goes through too.
                    self.store.locked().note_md_fingerprint(
                        gid,
                        group.epoch(),
                        group.epoch_fingerprint(),
                    )?;
                    record.behind_cursor = None;
                    record.branch = None;
                    let admins_after = admins_of(&group);
                    let summary = summarize_commit(
                        sender_identity_hex.as_deref(),
                        &proposals,
                        &members_before,
                        &group.members(),
                        &admins,
                        &admins_after,
                    );
                    admins = admins_after;
                    if !summary.is_empty() {
                        new_rows.push(MessageRecord {
                            gid: gid.to_string(),
                            cursor: msg.cursor,
                            event_id: format!("sys-commit-{}-{}", msg.cursor, msg.at),
                            sender: sender_identity_hex.unwrap_or_default(),
                            kind: KIND_SYSTEM,
                            created_at: msg.at / 1000,
                            at_ms: msg.at,
                            direction: "inbound".into(),
                            content: summary,
                            tags: Vec::new(),
                            media_key: None,
                        });
                    }
                }
                ProcessOutcome::ProposalStored { .. } => {}
                // Another device of this account sent it, with a key this
                // one had used too. It is lost here, but this device is not
                // behind: the group is not marked stale, and the timeline
                // says so once for a run of them.
                ProcessOutcome::SiblingSend { .. } => {
                    let said_already = match new_rows.last() {
                        Some(row) => is_sibling_notice(row),
                        None => {
                            let store = self.store.locked();
                            store
                                .latest_messages(gid, 1)?
                                .last()
                                .is_some_and(is_sibling_notice)
                        }
                    };
                    if !said_already {
                        // A new run, counted at this epoch. One heals by
                        // itself; once they come again, this device mends
                        // it (multi-device 10.1).
                        let runs = self.store.locked().note_md_divergence(
                            gid,
                            group.epoch(),
                            msg.cursor,
                        )?;
                        if runs >= super::REPAIR_AFTER {
                            self.repair_due(gid);
                        }
                        new_rows.push(MessageRecord {
                            gid: gid.to_string(),
                            cursor: msg.cursor,
                            event_id: format!("{UNREADABLE_EVENT_PREFIX}{}", msg.cursor),
                            sender: String::new(),
                            kind: KIND_SYSTEM,
                            created_at: msg.at / 1000,
                            at_ms: msg.at,
                            direction: "inbound".into(),
                            content: SIBLING_SEND_NOTICE.into(),
                            tags: Vec::new(),
                            media_key: None,
                        });
                    }
                }
                // A commit the group's rules refuse is left out by every
                // member; what follows it, if others took it, shows below.
                ProcessOutcome::Rejected { reason, .. } => {
                    // A commit from this account's own place in the group:
                    // another device of it moved the group on, and this one
                    // is behind until that device's document comes (10).
                    if reason == "SiblingCommit" && on_unreadable == OnUnreadable::Hold {
                        let h = hold.get_or_insert_with(StoredHold::default);
                        h.sibling_commit = Some(msg.cursor);
                        h.sibling_since_ms = now;
                        h.epoch = group.epoch();
                        // What follows waits for that device's document.
                        h.given_up_epoch = None;
                        rescue = true;
                    }
                }
                ProcessOutcome::Failed(_) => {
                    use crate::mls::framing::ContentType;
                    // Words that could not be read, or a step of the group
                    // that could not be taken, are lost to this device. A
                    // commit or proposal of an epoch already left lost a
                    // race and is nobody's loss; bytes that are no MLS
                    // message are nobody's either.
                    let lost =
                        CordnGroup::message_header(&mls_bytes).is_some_and(|(epoch, content)| {
                            content == ContentType::Application || epoch >= epoch_before
                        });
                    if lost {
                        if on_unreadable == OnUnreadable::Hold
                            && !give_up_after(
                                &mut hold,
                                msg.cursor,
                                epoch_before,
                                now,
                                &mut sync_stopped,
                            )
                        {
                            rescue = true;
                            break;
                        }
                        note_unreadable(&mut record, &mut new_rows, &msg);
                    }
                }
            }
            record.fetch_cursor = msg.cursor;
            record.last_cursor = record.last_cursor.max(msg.cursor);
        }

        let snap = group
            .snapshot()
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        if group.epoch() != record.epoch {
            // Every state this device holds is noted, so a document of
            // another device's can be placed on this one's branch or off
            // it (Cordn multi-device 10).
            self.store.locked().note_md_fingerprint(
                gid,
                group.epoch(),
                group.epoch_fingerprint(),
            )?;
        }
        record.epoch = group.epoch();
        record.metadata = group.metadata();
        record.state_bytes = snap.into();
        record.member_count = group.members().len();
        record.other_member = group.other_member(own_pk);
        record.unread_count = record.unread_count.saturating_add(new_unread);
        record.mention_count = record.mention_count.saturating_add(new_mentions);

        // A held message read past (it opened, or was given up) is no longer
        // held; a hold the group's epoch has left behind is over.
        if let Some(h) = hold.as_mut() {
            if h.cursor.is_some_and(|held| record.fetch_cursor >= held) {
                h.cursor = None;
                h.confirmed_ms = None;
            }
            if group.epoch() > h.epoch {
                hold = None;
            }
        }
        let hold = hold.filter(|h| {
            h.cursor.is_some() || h.sibling_commit.is_some() || h.given_up_epoch.is_some()
        });
        if hold != hold_before {
            self.store.locked().save_md_hold(gid, hold.as_ref())?;
        }
        if rescue {
            self.md_rescue.notify_one();
        }
        if sync_stopped {
            self.note_md_sync_stopped(now)?;
        }

        let summary_changed = (
            record.epoch,
            &record.status,
            &record.metadata,
            record.member_count,
            &record.other_member,
            record.behind_cursor,
            &record.branch,
        ) != (
            prev_summary.0,
            &prev_summary.1,
            &prev_summary.2,
            prev_summary.3,
            &prev_summary.4,
            prev_summary.5,
            &prev_summary.6,
        );
        let cursors_changed = (
            record.fetch_cursor,
            record.last_cursor,
            record.unread_count,
            record.mention_count,
        ) != prev_cursors;

        if !summary_changed && !cursors_changed && new_rows.is_empty() {
            return Ok(0);
        }

        let inserted = {
            let store = self.store.locked();
            let count = store.insert_messages(&new_rows)?;
            store.save_group(&record)?;
            count
        };
        if !new_rows.is_empty() {
            let _ = self.events_tx.send(RuntimeEvent::MessagesAdded {
                gid: gid.to_string(),
                messages: new_rows,
            });
        }
        if summary_changed {
            let _ = self.events_tx.send(RuntimeEvent::GroupUpdated {
                gid: gid.to_string(),
            });
        }
        Ok(inserted)
    }

    // ---- Following coordinators live

    pub async fn start_stream_loop(
        self: &Arc<Self>,
        coordinator_pubkey: String,
    ) -> Result<tokio::task::JoinHandle<()>, RuntimeError> {
        let rt = self.clone();
        let coord_pk = coordinator_pubkey.trim().to_ascii_lowercase();
        // What a coordinator sends is handled here, and a panic over one
        // message must not end the reading of all that follow.
        Ok(crate::supervise::kept_running(
            "a coordinator's stream",
            move || rt.clone().stream_loop(coord_pk.clone()),
        ))
    }

    /// Reads one coordinator's groups for as long as the account runs:
    /// catches up, follows the live stream, and begins again when the
    /// stream ends or the set of groups changes.
    async fn stream_loop(self: Arc<Self>, coord_pk: String) {
        let rt = self;
        let mut rt_events = rt.subscribe();
        let active_groups = |runtime: &AccountRuntime| -> (BTreeSet<String>, Vec<GroupCursor>) {
            let mut gids = BTreeSet::new();
            let mut cursors = Vec::new();
            for g in runtime.store_group_infos().unwrap_or_default() {
                if g.coordinator_pubkey.eq_ignore_ascii_case(&coord_pk) && g.status == "active" {
                    gids.insert(g.gid.clone());
                    cursors.push(GroupCursor {
                        gid: g.gid,
                        after: (g.fetch_cursor > 0).then_some(g.fetch_cursor),
                    });
                }
            }
            (gids, cursors)
        };

        loop {
            let (gids, _) = active_groups(&rt);
            if gids.is_empty() {
                let mut deadline =
                    std::pin::pin!(tokio::time::sleep(std::time::Duration::from_secs(10)));
                loop {
                    tokio::select! {
                        _ = &mut deadline => break,
                        ev = rt_events.recv() => match ev {
                            Ok(RuntimeEvent::GroupUpdated { .. })
                            | Ok(RuntimeEvent::WelcomesUpdated)
                            | Ok(RuntimeEvent::CoordinatorsChanged)
                            | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => break,
                            Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                            _ => continue,
                        }
                    }
                }
                continue;
            }

            // The tip first, so that a group another device moved on is not
            // read with the state it left (multi-device 10.6).
            rt.reconcile_before_reading().await;
            let _ = rt.catch_up_coordinator(&coord_pk).await;
            let (current_gids, cursors) = active_groups(&rt);
            if current_gids.is_empty() {
                continue;
            }

            let Ok(api) = rt.session(&coord_pk).await else {
                tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                continue;
            };
            match api.msg_sub_many(cursors).await {
                Ok(mut stream) => {
                    let opened_at = tokio::time::Instant::now();
                    let mut groups_changed = false;
                    let mut sync_tick = tokio::time::interval(std::time::Duration::from_secs(20));
                    sync_tick.tick().await;
                    loop {
                        tokio::select! {
                            message = stream.next() => {
                                match message {
                                    Some(message) => {
                                        let _ = rt.ingest_stream_message(message).await;
                                    }
                                    None => break,
                                }
                            }
                            ev = rt_events.recv() => {
                                match ev {
                                    Ok(RuntimeEvent::GroupUpdated { .. })
                                    | Ok(RuntimeEvent::WelcomesUpdated)
                                    | Ok(RuntimeEvent::CoordinatorsChanged)
                                    | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                                        if active_groups(&rt).0 != current_gids {
                                            groups_changed = true;
                                            stream.abort("groups changed");
                                            break;
                                        }
                                    }
                                    Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                                        stream.abort("runtime closed");
                                        return;
                                    }
                                    _ => {}
                                }
                            }
                            _ = sync_tick.tick() => {
                                let _ = rt.catch_up_coordinator(&coord_pk).await;
                                if active_groups(&rt).0 != current_gids {
                                    groups_changed = true;
                                    stream.abort("groups changed");
                                    break;
                                }
                            }
                        }
                    }
                    if !groups_changed && opened_at.elapsed() < std::time::Duration::from_secs(2) {
                        let mut backoff =
                            std::pin::pin!(tokio::time::sleep(std::time::Duration::from_secs(2)));
                        loop {
                            tokio::select! {
                                _ = &mut backoff => break,
                                ev = rt_events.recv() => match ev {
                                    Ok(RuntimeEvent::GroupUpdated { .. })
                                    | Ok(RuntimeEvent::WelcomesUpdated)
                                    | Ok(RuntimeEvent::CoordinatorsChanged)
                                    | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                                        if active_groups(&rt).0 != current_gids {
                                            break;
                                        }
                                    }
                                    Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                                    _ => {}
                                }
                            }
                        }
                    }
                }
                Err(err) => {
                    tracing::debug!(%err, coordinator = %coord_pk, "msg_sub_many subscribe failed");
                    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                }
            }
        }
    }

    // ---- Nostr Profiles, NIP-50 People Search, & Note Previews
}
