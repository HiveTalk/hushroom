//! Mending two devices' keys when they keep sending over each other (Cordn
//! multi-device 10.1).
//!
//! Devices of one account share its place in a group, and with it the
//! numbered keys that place sends with. Two that send before reading each
//! other use the same numbers, and from then on neither can read what the
//! other sends in that epoch. A new epoch gives the place fresh keys, so a
//! device that sees this go on commits an update of its own keys, the
//! smallest change that makes one, and publishes the state after it for
//! the others.
//!
//! A repair is itself a commit, and two devices repairing at once would
//! split the group as any two commits would, so it is made only from a
//! state just checked against the tip and the stream, only while the
//! trouble is still there at the group's current epoch, and only with
//! nothing else of this device's waiting in the group.

use super::commits::{CommitFollowup, LOST_TO_SIBLING_ERROR, StagedCommit};
use super::*;

/// How many runs of messages from another device of the account this one
/// could not read, at one epoch, before it mends it. One run is the
/// ordinary cost of two sending at once, and heals by itself as each reads
/// past the other's; a second shows it goes on.
pub const REPAIR_AFTER: u32 = 2;

/// A device mends one group at most this often, whatever the epochs: two
/// devices talking fast would otherwise move every member on an epoch
/// every few seconds. The spec's own limit is one an epoch.
const REPAIR_FLOOR_MS: i64 = 10 * 60 * 1000;

/// What [`AccountRuntime::repair_divergence`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Repair {
    /// The commit landed; the state after it is published for the others.
    Made,
    /// Nothing to mend, and why.
    NotNeeded(&'static str),
    /// Not mended now, and why. A later message the device cannot read
    /// asks again.
    Deferred(&'static str),
}

impl AccountRuntime {
    /// Asks the repair worker to look at `gid`.
    pub(super) fn repair_due(&self, gid: &str) {
        self.md_repair_due
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(gid.to_string());
        self.md_repair.notify_one();
    }

    /// Whether `gid` still needs mending: enough runs of messages this
    /// device could not read at the group's current epoch, and no repair of this
    /// device's in the last while.
    fn divergence_due(&self, gid: &str) -> Result<bool, RuntimeError> {
        let store = self.store.locked();
        let Some(record) = store.load_group(gid)? else {
            return Ok(false);
        };
        let fork = store.load_md_fork(gid)?;
        let recent = fork
            .repaired_ms
            .is_some_and(|at| now_unix_millis().saturating_sub(at) < REPAIR_FLOOR_MS);
        Ok(record.status == "active"
            && !recent
            && fork
                .divergence
                .is_some_and(|d| d.epoch == record.epoch && d.count >= REPAIR_AFTER))
    }

    /// Mends `gid` if it still needs it: commits an update of this
    /// account's own keys in the group, with no proposal in it, which any
    /// member may make. The repair worker calls this after a short random
    /// wait; it can be called directly.
    pub async fn repair_divergence(&self, gid: &str) -> Result<Repair, RuntimeError> {
        let cfg = self.md_config()?;
        // Without sync the other device can never take the state after it,
        // and would be left behind for good.
        if !self.md_ready(&cfg) {
            return Ok(Repair::NotNeeded("multi-device sync is off"));
        }
        if !self.divergence_due(gid)? {
            return Ok(Repair::NotNeeded("nothing to mend at this epoch"));
        }
        // Never from a state that may be stale: the tip read in full first,
        // with no time limit waiving it (10.1, 10.5).
        match self.reconcile_tip().await {
            Ok(read) if read.found && read.unresolved.is_empty() => {}
            Ok(_) => return Ok(Repair::Deferred("the tip could not be read in full")),
            Err(e) => {
                tracing::debug!(%gid, %e, "repair waits for the tip");
                return Ok(Repair::Deferred("the tip could not be read"));
            }
        }
        let lock = self.group_lock(gid).await;
        let _guard = lock.lock().await;
        if let Err(e) = self.catch_up_group_locked(gid).await {
            tracing::debug!(%gid, %e, "repair waits for the stream");
            return Ok(Repair::Deferred("the group could not be read"));
        }
        // Checked again on what was just read: another device's repair, or
        // anyone's commit, moved the epoch on, and that is the mending.
        if !self.divergence_due(gid)? {
            return Ok(Repair::NotNeeded("the group moved on"));
        }
        if self.store.locked().load_md_hold(gid)?.is_some() {
            return Ok(Repair::Deferred("waiting for another device's state"));
        }
        if self.has_unsettled_commit(gid)? {
            return Ok(Repair::Deferred("a change of this device's is unconfirmed"));
        }
        let record = self
            .store_group(gid)?
            .ok_or_else(|| RuntimeError::Invalid(format!("Group {gid} not found")))?;
        let mut group = CordnGroup::restore_snapshot(&record.state_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        // A commit takes in the proposals waiting in the group: a repair
        // must carry nobody's change but its own keys.
        if !group.inner.pending_proposals.is_empty() {
            return Ok(Repair::Deferred("proposals are waiting in the group"));
        }
        let pre_key = group
            .exporter_group_payload()
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let commit = group
            .commit_self_update()
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let sealed = SealedPayload::seal(&pre_key, &commit.framed_commit_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let api = self.session(&record.coordinator_pubkey).await?;
        // Noted before the post: one that times out may land all the same.
        {
            let store = self.store.locked();
            let mut fork = store.load_md_fork(gid)?;
            fork.repaired_ms = Some(now_unix_millis());
            store.save_md_fork(gid, &fork)?;
        }
        let posted = self
            .post_commit_locked(
                &api,
                &record,
                &group,
                StagedCommit {
                    sealed,
                    echo_event_id: format!("repair-{}", now_unix_millis()),
                    label: "Refreshed this device's keys".into(),
                    followup: CommitFollowup {
                        repair: true,
                        ..CommitFollowup::default()
                    },
                },
            )
            .await;
        match posted {
            Ok(_) => {
                let store = self.store.locked();
                let mut fork = store.load_md_fork(gid)?;
                fork.divergence = None;
                store.save_md_fork(gid, &fork)?;
                tracing::info!(%gid, "mended this account's keys in the group");
                Ok(Repair::Made)
            }
            // Another device of the account mended it first.
            Err(RuntimeError::Invalid(why))
                if why == LOST_TO_SIBLING_ERROR || why == BEHIND_CHANGE_ERROR =>
            {
                Ok(Repair::NotNeeded("another device mended it first"))
            }
            Err(e) => Err(e),
        }
    }

    /// Mends the groups asked for, each after a short random wait: the
    /// other device saw the same at about the same moment, and the wait
    /// makes it likely one of them goes first and the other sees it.
    pub(super) fn start_md_repairer(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        let wake = self.md_repair.clone();
        tokio::spawn(async move {
            loop {
                let woken =
                    tokio::time::timeout(std::time::Duration::from_secs(300), wake.notified())
                        .await
                        .is_ok();
                if weak.strong_count() == 0 {
                    return;
                }
                if !woken {
                    continue;
                }
                let wait = rand::random_range(3_000..15_000);
                tokio::time::sleep(std::time::Duration::from_millis(wait)).await;
                let Some(rt) = weak.upgrade() else { return };
                let due = std::mem::take(
                    &mut *rt.md_repair_due.lock().unwrap_or_else(|e| e.into_inner()),
                );
                for gid in due {
                    match rt.repair_divergence(&gid).await {
                        Ok(done) => tracing::debug!(%gid, ?done, "multi-device repair"),
                        Err(e) => tracing::debug!(%gid, %e, "multi-device repair failed"),
                    }
                }
            }
        });
    }
}
