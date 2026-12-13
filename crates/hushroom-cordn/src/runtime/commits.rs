//! Commits this account makes, from before they are posted until the
//! group's stream has shown what became of them.
//!
//! A commit moves the group to a new epoch, and the keys it makes exist only
//! in the state after it. So that state is adopted and stored before the
//! post, together with the commit's exact bytes and the state before it
//! (Cordn multi-device section 10.5). The post's answer does not close the
//! matter: the stream does.
//!
//! - The commit comes back in the stream on the state it was made from: it
//!   landed.
//! - Another member's commit for the same epoch comes first: every other
//!   member follows that one and refuses ours, so this account goes back to
//!   the state before and follows it too.
//! - A whole read of the stream does not hold it: it never landed, and the
//!   group goes back to the state before. The record is kept, because a post
//!   that only seemed to fail may still arrive, and then the state after it
//!   is needed again.

use super::*;
use crate::mls::framing::ContentType;
use crate::store::{PendingCommitRecord, commit_status};
use serde::{Deserialize, Serialize};

/// Shown in a group where a change of this account's lost to another
/// member's and was settled after the fact.
pub const LOST_CHANGE_NOTICE: &str = "A change you made to this group was not applied, because someone else changed the group first. Make it again if it is still wanted.";
/// Shown in a group where a change made on this device lost to one made at
/// the same moment on another device of the account (Cordn multi-device 10).
pub const LOST_TO_SIBLING_NOTICE: &str = "A change you made to this group was not applied, because you changed it on another of your devices at the same moment, and that change came first. Make it again if it is still wanted.";
/// Shown in a group where a change of this account's never reached the
/// coordinator and was undone after the fact.
pub const UNDONE_CHANGE_NOTICE: &str = "A change you made to this group did not reach the coordinator and was undone. Make it again if it is still wanted.";
/// The event ids of the two notices above start with this.
pub const CHANGE_NOTICE_EVENT_PREFIX: &str = "sys-change-";

/// Said when a commit, or the welcome it owes, is larger than a
/// coordinator takes.
pub const TOO_LARGE_CHANGE: &str = "This change is too large for the coordinator to take, so it was not made. Adding fewer people at once may help.";

const LOST_CHANGE_ERROR: &str =
    "Someone else changed the group first, so this change was not applied. Try again.";
pub(super) const LOST_TO_SIBLING_ERROR: &str = "You changed this group on another of your devices at the same moment, and that change came first, so this one was not applied. Try again once it has reached this device.";
/// Said when a change is refused because this device is behind another
/// device of the same account in the group (Cordn multi-device 10.6).
pub const BEHIND_CHANGE_ERROR: &str = "This group was changed on another of your devices, and that change has not reached this one yet, so this change was not made. If it does not arrive, open the other device with sync on.";
pub(super) const UNSETTLED_CHANGE_ERROR: &str =
    "An earlier change to this group is still being confirmed. Try again in a moment.";

/// What is owed to others once a commit has landed.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct CommitFollowup {
    /// The welcome for the members the commit added.
    pub welcome_64: Option<String>,
    /// Who gets it: each identity with the key package it was made for.
    pub welcomes: Vec<(String, String)>,
    /// The join request the commit answers.
    pub join_request: Option<AnsweredJoinRequest>,
    /// A commit this device made by itself to mend its keys (multi-device
    /// 10.1), not a change the user made: nothing is said if it is not
    /// taken.
    #[serde(default)]
    pub repair: bool,
}

/// Whether a stored commit is a repair of this device's.
fn is_repair(commit: &PendingCommitRecord) -> bool {
    serde_json::from_slice::<CommitFollowup>(&commit.followup).is_ok_and(|f| f.repair)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct AnsweredJoinRequest {
    pub coordinator: String,
    pub requester_pk: String,
    pub at_ms: i64,
}

impl CommitFollowup {
    fn is_empty(&self) -> bool {
        self.welcome_64.is_none() && self.join_request.is_none()
    }
}

/// A commit made on a group and not yet posted.
pub(super) struct StagedCommit {
    /// The commit sealed for the stream.
    pub sealed: String,
    /// The id its echo is filed under.
    pub echo_event_id: String,
    /// What it did, in a few words.
    pub label: String,
    pub followup: CommitFollowup,
}

/// Where a commit sits in the stream.
pub(super) struct LandedCommit {
    pub cursor: i64,
    pub at: i64,
}

fn waiting(commit: &PendingCommitRecord) -> bool {
    commit.status == commit_status::PENDING || commit.status == commit_status::WITHDRAWN
}

impl AccountRuntime {
    /// Whether a commit of this account's is posted, or may be, with the
    /// stream not yet read far enough to say.
    pub(super) fn has_unsettled_commit(&self, gid: &str) -> Result<bool, RuntimeError> {
        let store = self.store.locked();
        Ok(store
            .pending_commits(gid)?
            .iter()
            .any(|commit| commit.status == commit_status::PENDING))
    }

    /// Posts a commit made on `record`'s state, `group` being the state
    /// after it, and reads the stream until its fate is known.
    ///
    /// The caller holds the group's lock and has just read the stream.
    pub(super) async fn post_commit_locked(
        &self,
        api: &CordnCoordinatorApi,
        record: &GroupRecord,
        group: &CordnGroup,
        staged: StagedCommit,
    ) -> Result<LandedCommit, RuntimeError> {
        let gid = record.gid.as_str();
        let own_pk = self.signer.pubkey_hex();
        // A device that knows it is behind another of this account's in the
        // group stages nothing from what it has: the commit would split the
        // group between the two (10.6). The tip is read so it catches up.
        let behind = self.on_unreadable() == super::catch_up::OnUnreadable::Hold
            && self
                .store
                .locked()
                .load_md_hold(gid)?
                .is_some_and(|h| h.cursor.is_some() || h.sibling_commit.is_some());
        if behind {
            self.md_rescue.notify_one();
            return Err(RuntimeError::Invalid(BEHIND_CHANGE_ERROR.into()));
        }
        // Before anything is stored: a commit the coordinator refuses for
        // its size would be undone at the next read anyway, and a welcome
        // it refuses would leave whoever the commit added with no way in.
        let welcome_fits = staged
            .followup
            .welcome_64
            .as_deref()
            .is_none_or(payload_fits);
        if !payload_fits(&staged.sealed) || !welcome_fits {
            return Err(RuntimeError::Invalid(TOO_LARGE_CHANGE.into()));
        }
        let post_state = group
            .snapshot()
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let followup = serde_json::to_vec(&staged.followup)
            .map_err(|e| RuntimeError::Invalid(e.to_string()))?;
        // Durable before visible: the record, then the echo, then the state
        // the group now runs on. Stopped anywhere in between, the next read
        // of the stream finds no such commit and goes back to the record's
        // state before, which is where the group still was.
        {
            let store = self.store.locked();
            for old in store.pending_commits(gid)? {
                if old.status == commit_status::WITHDRAWN && old.pre_epoch != record.epoch {
                    store.delete_pending_commit(gid, &old.sealed_b64)?;
                }
            }
            store.save_pending_commit(&PendingCommitRecord {
                gid: gid.to_string(),
                sealed_b64: staged.sealed.clone(),
                pre_epoch: record.epoch,
                pre_state: record.state_bytes.to_vec(),
                post_state: post_state.clone(),
                status: commit_status::PENDING.into(),
                landed_cursor: None,
                landed_at: None,
                followup,
                created_at: now_unix_millis(),
            })?;
            // Our own commit cannot be read back as a member's would be;
            // this lets it pass when the stream returns it.
            store.record_outbound_echo(&OutboundEchoRecord {
                sealed_b64: staged.sealed.clone(),
                gid: gid.to_string(),
                event_id: staged.echo_event_id,
                kind: KIND_SYSTEM,
                created_at: now_unix_secs(),
                content: staged.label,
                tags: Vec::new(),
                media_key: None,
            })?;
            store.save_group(&GroupRecord {
                epoch: group.epoch(),
                metadata: group.metadata(),
                state_bytes: post_state.into(),
                member_count: group.members().len(),
                other_member: group.other_member(own_pk),
                ..record.clone()
            })?;
        }

        // A post is never sent twice: the coordinator would keep both.
        let posted = api.msg_post(gid, &staged.sealed).await;
        let post_error = posted.as_ref().err().map(ToString::to_string);
        self.record_coordinator_result(
            &record.coordinator_pubkey,
            post_error.as_deref().map_or(Ok(()), Err),
        );

        // Whatever the post answered, the stream is the evidence: a post
        // that timed out may have landed, and one that landed may have come
        // after another member's commit.
        let read = self.read_group_locked(gid).await;
        if read.is_ok() && !self.reading_held(gid) {
            self.withdraw_unlanded_commit(gid, false)?;
        }
        let _ = self.events_tx.send(RuntimeEvent::GroupUpdated {
            gid: gid.to_string(),
        });

        let commit = {
            let store = self.store.locked();
            store
                .pending_commits(gid)?
                .into_iter()
                .find(|commit| commit.sealed_b64 == staged.sealed)
        };
        let Some(commit) = commit else {
            return Err(RuntimeError::Invalid(LOST_CHANGE_ERROR.into()));
        };
        let forget = || -> Result<(), RuntimeError> {
            let store = self.store.locked();
            Ok(store.delete_pending_commit(gid, &commit.sealed_b64)?)
        };
        match (commit.status.as_str(), commit.landed_cursor) {
            (commit_status::LANDED, Some(cursor)) => {
                // Left in place when it fails, so that it is tried again.
                self.deliver_followup(&record.coordinator_pubkey, gid, &staged.followup, cursor)
                    .await
                    .map_err(|e| {
                        RuntimeError::Coordinator(format!(
                            "The change was made, but the invitation could not be delivered yet and will be sent again: {e}"
                        ))
                    })?;
                forget()?;
                Ok(LandedCommit {
                    cursor,
                    at: commit.landed_at.unwrap_or_else(now_unix_millis),
                })
            }
            (commit_status::LOST, _) => {
                forget()?;
                Err(RuntimeError::Invalid(LOST_CHANGE_ERROR.into()))
            }
            (commit_status::LOST_TO_SIBLING, _) => {
                forget()?;
                Err(RuntimeError::Invalid(LOST_TO_SIBLING_ERROR.into()))
            }
            (commit_status::WITHDRAWN, _) => Err(RuntimeError::Coordinator(format!(
                "The change was not made: {}",
                post_error.unwrap_or_else(|| "the coordinator did not keep it".into())
            ))),
            _ => Err(RuntimeError::Coordinator(format!(
                "The change could not be confirmed and will be confirmed or undone when the coordinator answers: {}",
                read.err()
                    .map(|e| e.to_string())
                    .or(post_error)
                    .unwrap_or_default()
            ))),
        }
    }

    /// Looks at one record of the stream, before it is read as anyone
    /// else's would be, for what it says about this account's own commits.
    ///
    /// It may replace `group` with the state the group really stands on:
    /// the state after a commit of ours that arrived late, or the state
    /// before one that lost. The record is then read on that state.
    pub(super) fn settle_commits_at(
        &self,
        commits: &mut Vec<PendingCommitRecord>,
        msg: &GroupMessageRecord,
        group: &mut CordnGroup,
    ) -> Result<(), RuntimeError> {
        let pending = commits
            .iter()
            .position(|commit| commit.status == commit_status::PENDING);
        // The epoch the group stands on with what is unconfirmed set aside.
        let settled_epoch = pending.map_or(group.epoch(), |at| commits[at].pre_epoch);
        let store = self.store.locked();

        let own = commits
            .iter()
            .position(|commit| waiting(commit) && commit.sealed_b64 == msg.msg_64);
        if let Some(own) = own {
            if commits[own].pre_epoch != settled_epoch {
                // The group left that epoch by another commit: nobody takes
                // this one, and its echo passes in silence.
                store.delete_pending_commit(&commits[own].gid, &commits[own].sealed_b64)?;
                commits.remove(own);
                return Ok(());
            }
            if Some(own) != pending {
                // Withdrawn, and here after all. The others take it.
                *group = CordnGroup::restore_snapshot(&commits[own].post_state)
                    .map_err(|e| RuntimeError::Mls(e.to_string()))?;
            }
            for (at, commit) in commits.iter_mut().enumerate() {
                if at == own {
                    commit.status = commit_status::LANDED.into();
                    commit.landed_cursor = Some(msg.cursor);
                    commit.landed_at = Some(msg.at);
                    store.save_pending_commit(commit)?;
                    if record_commit_point(&store, commit, msg.cursor) {
                        self.wake_md_publisher();
                    }
                } else if Some(at) == pending {
                    // Made from the same epoch, and the other got there.
                    commit.status = commit_status::LOST.into();
                    store.save_pending_commit(commit)?;
                } else if waiting(commit) {
                    store.delete_pending_commit(&commit.gid, &commit.sealed_b64)?;
                    commit.status.clear();
                }
            }
            commits.retain(|commit| !commit.status.is_empty());
            return Ok(());
        }

        // Someone else's record while a commit of ours waits. Read on the
        // state the waiting commits were made from, it may be a commit the
        // group takes ahead of ours.
        if !commits.iter().any(waiting) {
            return Ok(());
        }
        let before = match pending {
            Some(at) => CordnGroup::restore_snapshot(&commits[at].pre_state)
                .map_err(|e| RuntimeError::Mls(e.to_string()))?,
            None => group.clone(),
        };
        let outcome = unseal_with_fallback(&before, &msg.msg_64).and_then(|bytes| {
            (CordnGroup::message_header(&bytes) == Some((settled_epoch, ContentType::Commit)))
                .then(|| before.clone().process_with_admin_policy(&bytes))
        });
        let lost_as = match outcome {
            // Another member's commit for the epoch: every other member
            // follows it and refuses ours.
            Some(ProcessOutcome::CommitApplied { .. }) => commit_status::LOST,
            // A commit from this account's own place that is none of this
            // device's: another device of the account committed from the
            // same epoch, and the coordinator took that one first. The
            // group follows it; this device goes back to the state before
            // and waits for that device's document (Cordn multi-device 10,
            // step 1).
            Some(ProcessOutcome::Rejected { reason, .. }) if reason == "SiblingCommit" => {
                commit_status::LOST_TO_SIBLING
            }
            _ => return Ok(()),
        };
        if pending.is_none() && lost_as == commit_status::LOST {
            // Only withdrawn commits wait, and the group is already on the
            // state before them: what follows reads as it would anyway.
            return Ok(());
        }
        if pending.is_some() {
            *group = before;
        }
        for (at, commit) in commits.iter_mut().enumerate() {
            if Some(at) == pending {
                commit.status = lost_as.into();
                store.save_pending_commit(commit)?;
            } else if waiting(commit) {
                store.delete_pending_commit(&commit.gid, &commit.sealed_b64)?;
                commit.status.clear();
            }
        }
        commits.retain(|commit| !commit.status.is_empty());
        Ok(())
    }

    /// After a whole read of the stream begun after the post: a commit
    /// still unconfirmed is not there, so it never landed, and the group
    /// goes back to the state before it.
    ///
    /// The caller holds the group's lock, and held it for the whole read.
    pub(super) fn withdraw_unlanded_commit(
        &self,
        gid: &str,
        say: bool,
    ) -> Result<(), RuntimeError> {
        let own_pk = self.signer.pubkey_hex();
        let notice = {
            let store = self.store.locked();
            let Some(mut commit) = store
                .pending_commits(gid)?
                .into_iter()
                .find(|commit| commit.status == commit_status::PENDING)
            else {
                return Ok(());
            };
            let Some(mut record) = store.load_group(gid)? else {
                return Ok(());
            };
            let before = CordnGroup::restore_snapshot(&commit.pre_state)
                .map_err(|e| RuntimeError::Mls(e.to_string()))?;
            record.epoch = before.epoch();
            record.metadata = before.metadata();
            record.member_count = before.members().len();
            record.other_member = before.other_member(own_pk);
            record.state_bytes = commit.pre_state.clone().into();
            store.save_group(&record)?;
            commit.status = commit_status::WITHDRAWN.into();
            store.save_pending_commit(&commit)?;
            let say = say && !is_repair(&commit);
            let notice = say.then(|| change_notice(gid, record.fetch_cursor, UNDONE_CHANGE_NOTICE));
            if let Some(notice) = &notice {
                store.insert_messages(std::slice::from_ref(notice))?;
            }
            notice
        };
        if let Some(notice) = notice {
            let _ = self.events_tx.send(RuntimeEvent::MessagesAdded {
                gid: gid.to_string(),
                messages: vec![notice],
            });
        }
        let _ = self.events_tx.send(RuntimeEvent::GroupUpdated {
            gid: gid.to_string(),
        });
        Ok(())
    }

    /// Closes the commits of `gid` whose fate was learned with nobody
    /// waiting for it: delivers what a landed one still owes, and says in
    /// the group that a lost one was not applied. A commit being posted
    /// right now holds the group's lock and closes its own.
    pub(super) async fn finish_settled_commits(&self, gid: &str) {
        let any = || -> Vec<PendingCommitRecord> {
            let store = self.store.locked();
            store.pending_commits(gid).unwrap_or_default()
        };
        if any().is_empty() {
            return;
        }
        let lock = self.group_lock(gid).await;
        let _guard = lock.lock().await;
        let Ok(Some(record)) = self.store_group(gid) else {
            return;
        };
        let commits = any();
        let unsettled = commits
            .iter()
            .any(|commit| commit.status == commit_status::PENDING);
        for commit in commits {
            let closed = match commit.status.as_str() {
                // The group has left the epoch it was made from, so it can
                // no longer arrive and be taken. While another commit is
                // unconfirmed the group's epoch is not yet known.
                commit_status::WITHDRAWN => !unsettled && commit.pre_epoch != record.epoch,
                commit_status::LOST | commit_status::LOST_TO_SIBLING if is_repair(&commit) => true,
                commit_status::LOST | commit_status::LOST_TO_SIBLING => {
                    let text = if commit.status == commit_status::LOST {
                        LOST_CHANGE_NOTICE
                    } else {
                        LOST_TO_SIBLING_NOTICE
                    };
                    let notice = change_notice(gid, record.fetch_cursor, text);
                    let stored = {
                        let store = self.store.locked();
                        store.insert_messages(std::slice::from_ref(&notice)).is_ok()
                    };
                    if stored {
                        let _ = self.events_tx.send(RuntimeEvent::MessagesAdded {
                            gid: gid.to_string(),
                            messages: vec![notice],
                        });
                    }
                    stored
                }
                commit_status::LANDED => {
                    let followup: CommitFollowup =
                        serde_json::from_slice(&commit.followup).unwrap_or_default();
                    match commit.landed_cursor {
                        Some(cursor) => self
                            .deliver_followup(&record.coordinator_pubkey, gid, &followup, cursor)
                            .await
                            .is_ok(),
                        None => true,
                    }
                }
                _ => false,
            };
            if closed {
                let store = self.store.locked();
                let _ = store.delete_pending_commit(gid, &commit.sealed_b64);
            }
        }
    }

    /// Does what a landed commit owes: the welcome to those it added, and
    /// the answer to the join request it took.
    async fn deliver_followup(
        &self,
        coordinator: &str,
        gid: &str,
        followup: &CommitFollowup,
        cursor: i64,
    ) -> Result<(), RuntimeError> {
        if followup.is_empty() {
            return Ok(());
        }
        if let Some(welcome_64) = &followup.welcome_64 {
            let api = self.session(coordinator).await?;
            for (pk, kp_ref) in &followup.welcomes {
                api.welcome_store(pk, kp_ref, welcome_64, Some(cursor))
                    .await
                    .map_err(|e| RuntimeError::Coordinator(e.to_string()))?;
            }
        }
        if let Some(join) = &followup.join_request {
            {
                let store = self.store.locked();
                store.set_join_request_status(
                    &join.coordinator,
                    gid,
                    &join.requester_pk,
                    join.at_ms,
                    "approved",
                )?;
                store.add_ack(&AckRecord {
                    coordinator: join.coordinator.clone(),
                    kind: "join".into(),
                    gid: gid.to_string(),
                    ref_id: join.requester_pk.clone(),
                    at_ms: join.at_ms,
                })?;
            }
            let _ = self.events_tx.send(RuntimeEvent::JoinRequestsUpdated);
        }
        Ok(())
    }
}

/// A line in the group about a change of this account's that did not hold.
/// It sits at the last record read, which no later read looks at again.
fn change_notice(gid: &str, cursor: i64, text: &str) -> MessageRecord {
    let now = now_unix_millis();
    MessageRecord {
        gid: gid.to_string(),
        cursor,
        event_id: format!("{CHANGE_NOTICE_EVENT_PREFIX}{now}"),
        sender: String::new(),
        kind: KIND_SYSTEM,
        created_at: now / 1000,
        at_ms: now,
        direction: "inbound".into(),
        content: text.into(),
        tags: Vec::new(),
        media_key: None,
    }
}

/// Keeps the state just after a commit of this device's landed, at its
/// cursor, for the group document that goes out for it (Cordn multi-device
/// 8.5, 10): the other devices of the account cannot take the commit from
/// the stream. Only while multi-device sync is on.
fn record_commit_point(store: &CordnStore, commit: &PendingCommitRecord, cursor: i64) -> bool {
    if !store.load_md_config().is_ok_and(|cfg| cfg.enabled) {
        return false;
    }
    let point = CordnGroup::restore_snapshot(&commit.post_state).and_then(|group| {
        Ok(crate::store::StoredCommitPoint {
            epoch: group.epoch(),
            cursor,
            client_state: B64.encode(group.ts_mls_client_state()?),
        })
    });
    let point = match point {
        Ok(point) => point,
        Err(e) => {
            tracing::warn!(gid = %commit.gid, %e, "commit point not kept");
            return true;
        }
    };
    // Nothing from another device of the account came before it, or it
    // would have lost: the group follows this state (10, step 1).
    if let Ok(after) = CordnGroup::restore_snapshot(&commit.post_state) {
        let mut fork = store.load_md_fork(&commit.gid).unwrap_or_default();
        fork.note(after.epoch(), after.epoch_fingerprint());
        fork.won = Some(crate::store::StoredWonCommit {
            epoch: after.epoch(),
            cursor,
        });
        if let Err(e) = store.save_md_fork(&commit.gid, &fork) {
            tracing::warn!(gid = %commit.gid, %e, "a commit's win not kept");
        }
    }
    let mut outbox = store.load_md_outbox().unwrap_or_default();
    let points = outbox.commit_points.entry(commit.gid.clone()).or_default();
    points.retain(|p| p.epoch != point.epoch);
    points.push(point);
    if let Err(e) = store.save_md_outbox(&outbox) {
        tracing::warn!(gid = %commit.gid, %e, "commit point not kept");
    }
    true
}
