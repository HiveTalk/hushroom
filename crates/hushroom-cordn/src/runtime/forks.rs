//! Two devices of one account committing in a group from the same epoch
//! (Cordn multi-device 10). The coordinator takes one of the two commits
//! first, and every other member follows that one: the group has one state
//! at the new epoch, and the other device's is a branch nobody else is on.
//!
//! A device of Hushroom's that loses such a race learns it from the stream
//! (`commits.rs`): the other device's commit comes before its own, so it
//! goes back to the state before and waits for that device's document.
//! What is left for here is a document at this device's epoch, or one that
//! descends from an earlier one, whose state is not this device's: the two
//! are told apart by the epoch fingerprint, never by the document's
//! address, and the branch the group follows is chosen in three steps all
//! clients share.
//!
//! 1. Coordinator order: a commit of this device's that landed with no
//!    commit from another device of the account before it is the one the
//!    group follows.
//! 2. A third party's word: the first message from another member, after
//!    this device's cursor, that opens under one of the two states only.
//! 3. The documents' rank: each branch by the lowest cursor among its
//!    documents at the fork's epoch (the commit point), the lower first;
//!    without those, the live documents, the higher cursor and then the
//!    greater address first.
//!
//! The choice is kept, and the documents alone do not undo it.

use super::md_documents::Opener;
use super::*;
use crate::md::GroupDocument;
use crate::mls::codecs::ProcessOutcome;
use crate::store::{StoredFork, StoredForkDecision};
use std::collections::BTreeMap;

/// Shown in a group where this device moved to the other side of a fork.
pub const FORK_ADOPTED_NOTICE: &str = "Two of your devices changed this group at the same moment. This device has moved to the change the group took; what it sent between the two may not have reached the others.";
/// Shown in a group where this device's side of a fork is the one kept.
pub const FORK_KEPT_NOTICE: &str = "Two of your devices changed this group at the same moment. The group took this device's change, and your other device will follow it.";
/// The event ids of the two notices above start with this.
pub const FORK_NOTICE_EVENT_PREFIX: &str = "sys-fork-";

/// How many messages past this device's cursor are looked at for a third
/// party's word.
const VERDICT_MESSAGES: usize = 1000;

/// Where a document's `prev` chain meets the states this device held.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Meet {
    /// It passes through this device's state at its epoch: a step forward.
    Descends,
    /// It passes through a state this device held at this earlier epoch,
    /// and not through the one it has now: the two branches parted after
    /// it.
    ForkedAt(u64),
    /// No state this device holds was found on it.
    Unknown,
}

/// What a walk back through a document's `prev` chain found.
pub(super) struct ChainWalk {
    /// For each epoch passed, the document with the lowest cursor, and its
    /// address.
    pub by_epoch: BTreeMap<u64, (GroupDocument, String)>,
    pub meet: Meet,
}

impl ChainWalk {
    pub fn empty() -> Self {
        Self {
            by_epoch: BTreeMap::new(),
            meet: Meet::Unknown,
        }
    }

    /// The documents to read through, oldest first: the lowest-cursor one
    /// of each epoch from `from` on, published before `below`.
    pub fn steps(&self, from: u64, below: i64) -> Vec<(GroupDocument, String)> {
        let mut steps: Vec<(GroupDocument, String)> = self
            .by_epoch
            .range(from..)
            .filter(|(_, (doc, _))| doc.cursor < below)
            .map(|(_, step)| step.clone())
            .collect();
        steps.sort_by_key(|(doc, _)| doc.cursor);
        steps
    }
}

/// What a message says about which of two states the group follows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Word {
    /// It does not open.
    Closed,
    /// It opens, and says nothing: from this account's own place, or sealed
    /// before the fork.
    Opens,
    /// Another member's message or commit that opens.
    Signal,
}

fn word(group: &mut CordnGroup, msg_64: &str) -> Word {
    let Some(bytes) = unseal_with_fallback(group, msg_64) else {
        return Word::Closed;
    };
    let own = group.own_leaf_index();
    match group.process_with_admin_policy(&bytes) {
        ProcessOutcome::Application {
            sender_leaf_index,
            former_epoch: false,
            ..
        }
        | ProcessOutcome::CommitApplied {
            sender_leaf_index, ..
        } if sender_leaf_index != own => Word::Signal,
        ProcessOutcome::Application { .. }
        | ProcessOutcome::CommitApplied { .. }
        | ProcessOutcome::ProposalStored { .. } => Word::Opens,
        _ => Word::Closed,
    }
}

impl AccountRuntime {
    /// Walks back from `doc` through `prev` (8, 8.5), keeping the
    /// lowest-cursor document of each epoch, until the chain passes a
    /// state this device held: at its own epoch it is a step forward, at an
    /// earlier one a fork. The walk ends there, after [`super::md_documents::CHAIN_DEPTH`]
    /// documents, below the oldest fingerprint this device kept, or at a
    /// document that cannot be had; one of those leaves where it meets
    /// unknown, and the document is then taken as a step forward, as the
    /// spec allows when the chain cannot be checked.
    pub(super) async fn walk_chain(
        &self,
        doc: &GroupDocument,
        local: &CordnGroup,
        servers: &[String],
        opener: &Opener,
    ) -> ChainWalk {
        let local_epoch = local.epoch();
        let mut held = self
            .store
            .locked()
            .load_md_fork(&doc.gid)
            .unwrap_or_default()
            .fingerprints;
        held.insert(local_epoch, local.epoch_fingerprint());
        let oldest = held.keys().next().copied().unwrap_or(local_epoch);
        let mut walk = ChainWalk::empty();
        // Whether the chain passed a state other than the one this device
        // held at that epoch: without it, meeting an earlier state is no
        // fork, only an epoch no device published (another member's
        // commit, say) between the two.
        let mut parted = false;
        let mut next = doc.prev.clone();
        for _ in 0..super::md_documents::CHAIN_DEPTH {
            let Some(address) = next.take() else { break };
            let older = match self.fetch_document(servers, &address, opener).await {
                Ok(crate::md::Document::Group(older)) if older.gid == doc.gid => older,
                Ok(_) => break,
                Err(e) => {
                    tracing::warn!(gid = %doc.gid, %e, "a document further back could not be read");
                    break;
                }
            };
            let Ok(group) = self.document_group(&older) else {
                break;
            };
            let epoch = group.epoch();
            let fingerprint = group.epoch_fingerprint();
            if epoch <= local_epoch {
                match held.get(&epoch) {
                    Some(ours) if *ours == fingerprint => {
                        walk.meet = if epoch == local_epoch {
                            Meet::Descends
                        } else if parted {
                            Meet::ForkedAt(epoch)
                        } else {
                            Meet::Unknown
                        };
                        break;
                    }
                    Some(_) => parted = true,
                    None => {}
                }
            }
            if epoch < oldest {
                break;
            }
            next = older.prev.clone();
            if walk
                .by_epoch
                .get(&epoch)
                .is_none_or(|(have, _)| older.cursor < have.cursor)
            {
                walk.by_epoch.insert(epoch, (older, address));
            }
        }
        walk
    }

    /// Which of two states at `fork_epoch` and after the group follows:
    /// `true` for `theirs`, the document's. Gives what decided it.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn resolve_fork(
        &self,
        record: &GroupRecord,
        local: &CordnGroup,
        theirs: &CordnGroup,
        fork_epoch: u64,
        doc: &GroupDocument,
        address: &str,
        walk: &ChainWalk,
        servers: &[String],
        opener: &Opener,
    ) -> (bool, &'static str) {
        let fork = self
            .store
            .locked()
            .load_md_fork(&record.gid)
            .unwrap_or_default();
        // 1. A commit of this device's the coordinator took first.
        if fork.won.as_ref().is_some_and(|w| w.epoch == fork_epoch) {
            return (false, "coordinator-order");
        }
        // 2. Another member's word.
        if let Some(theirs_followed) = self.third_party_verdict(record, local, theirs).await {
            return (theirs_followed, "third-party");
        }
        // A choice made already is not undone by the documents alone.
        if let Some(decision) = fork.decision.as_ref().filter(|d| d.epoch == fork_epoch)
            && let Some(at_fork) = self.their_fingerprint_at(theirs, fork_epoch, walk)
        {
            let by = match decision.by.as_str() {
                "coordinator-order" => "coordinator-order",
                "third-party" => "third-party",
                _ => "rank",
            };
            return (decision.fingerprint == at_fork, by);
        }
        // 3. The documents' rank.
        let theirs_followed = self
            .rank_branches(
                &fork, theirs, fork_epoch, doc, address, walk, servers, opener,
            )
            .await;
        (theirs_followed, "rank")
    }

    /// The fingerprint of the document's branch at `fork_epoch`.
    pub(super) fn their_fingerprint_at(
        &self,
        theirs: &CordnGroup,
        fork_epoch: u64,
        walk: &ChainWalk,
    ) -> Option<String> {
        if theirs.epoch() == fork_epoch {
            return Some(theirs.epoch_fingerprint());
        }
        let (doc, _) = walk.by_epoch.get(&fork_epoch)?;
        self.document_group(doc).ok().map(|g| g.epoch_fingerprint())
    }

    /// Step 2: reads what came after this device's cursor under both
    /// states. The first message from another member that opens under one
    /// only names it; `None` when none does.
    async fn third_party_verdict(
        &self,
        record: &GroupRecord,
        local: &CordnGroup,
        theirs: &CordnGroup,
    ) -> Option<bool> {
        let api = self.session(&record.coordinator_pubkey).await.ok()?;
        let mut pages = api.msg_fetch_pages(vec![GroupCursor {
            gid: record.gid.clone(),
            after: (record.fetch_cursor > 0).then_some(record.fetch_cursor),
        }]);
        let mut ours = local.clone();
        let mut other = theirs.clone();
        let mut seen = 0;
        while let Ok(Some(messages)) = pages.next_page().await {
            for msg in messages {
                seen += 1;
                if seen > VERDICT_MESSAGES {
                    return None;
                }
                match (word(&mut ours, &msg.msg_64), word(&mut other, &msg.msg_64)) {
                    (Word::Closed, Word::Signal) => return Some(true),
                    (Word::Signal, Word::Closed) => return Some(false),
                    _ => {}
                }
            }
        }
        None
    }

    /// Step 3: each branch ranked by where its commit landed, the lower
    /// first; without that, the live documents.
    #[allow(clippy::too_many_arguments)]
    async fn rank_branches(
        &self,
        fork: &StoredFork,
        theirs: &CordnGroup,
        fork_epoch: u64,
        doc: &GroupDocument,
        address: &str,
        walk: &ChainWalk,
        servers: &[String],
        opener: &Opener,
    ) -> bool {
        let mut their_rank: Option<(i64, String)> = walk
            .by_epoch
            .get(&fork_epoch)
            .map(|(d, a)| (d.cursor, a.clone()));
        if theirs.epoch() == fork_epoch && their_rank.as_ref().is_none_or(|(c, _)| doc.cursor < *c)
        {
            their_rank = Some((doc.cursor, address.to_string()));
        }
        let mut our_rank: Option<(i64, String)> = None;
        if let Some(applied) = &fork.applied {
            our_rank = self
                .lowest_on_chain(&doc.gid, &applied.address, fork_epoch, servers, opener)
                .await;
        }
        if let Some(won) = fork.won.as_ref().filter(|w| w.epoch == fork_epoch)
            && our_rank.as_ref().is_none_or(|(c, _)| won.cursor < *c)
        {
            our_rank = Some((won.cursor, String::new()));
        }
        if let (Some((theirs_at, theirs_addr)), Some((ours_at, ours_addr))) =
            (&their_rank, &our_rank)
        {
            return theirs_at < ours_at || (theirs_at == ours_at && theirs_addr > ours_addr);
        }
        match &fork.applied {
            None => true,
            Some(applied) => {
                doc.cursor > applied.cursor
                    || (doc.cursor == applied.cursor && address > applied.address.as_str())
            }
        }
    }

    /// The lowest-cursor document at `epoch` on the chain from `start`.
    async fn lowest_on_chain(
        &self,
        gid: &str,
        start: &str,
        epoch: u64,
        servers: &[String],
        opener: &Opener,
    ) -> Option<(i64, String)> {
        let mut best: Option<(i64, String)> = None;
        let mut next = Some(start.to_string());
        for _ in 0..super::md_documents::CHAIN_DEPTH {
            let Some(address) = next.take() else { break };
            let Ok(crate::md::Document::Group(doc)) =
                self.fetch_document(servers, &address, opener).await
            else {
                break;
            };
            if doc.gid != gid {
                break;
            }
            let Ok(group) = self.document_group(&doc) else {
                break;
            };
            if group.epoch() < epoch {
                break;
            }
            if group.epoch() == epoch && best.as_ref().is_none_or(|(c, _)| doc.cursor < *c) {
                best = Some((doc.cursor, address));
            }
            next = doc.prev.clone();
        }
        best
    }

    /// Keeps the choice made at a fork, and says it in the group once.
    pub(super) fn record_fork(
        &self,
        gid: &str,
        cursor: i64,
        fork_epoch: u64,
        winner: String,
        by: &str,
        adopted: bool,
    ) -> Result<(), RuntimeError> {
        let notice = {
            let store = self.store.locked();
            let mut fork = store.load_md_fork(gid)?;
            fork.decision = Some(StoredForkDecision {
                epoch: fork_epoch,
                fingerprint: winner,
                by: by.to_string(),
            });
            if adopted {
                // What this device noted of its own side is of a branch
                // nobody follows.
                fork.fingerprints.retain(|&epoch, _| epoch < fork_epoch);
                fork.won = None;
            }
            store.save_md_fork(gid, &fork)?;
            let event_id = format!("{FORK_NOTICE_EVENT_PREFIX}{fork_epoch}");
            if store.has_message_event(gid, &event_id)? {
                None
            } else {
                let now = now_unix_millis();
                let notice = MessageRecord {
                    gid: gid.to_string(),
                    cursor,
                    event_id,
                    sender: String::new(),
                    kind: KIND_SYSTEM,
                    created_at: now / 1000,
                    at_ms: now,
                    direction: "inbound".into(),
                    content: if adopted {
                        FORK_ADOPTED_NOTICE
                    } else {
                        FORK_KEPT_NOTICE
                    }
                    .into(),
                    tags: Vec::new(),
                    media_key: None,
                };
                store.insert_messages(std::slice::from_ref(&notice))?;
                Some(notice)
            }
        };
        if let Some(notice) = notice {
            let _ = self.events_tx.send(RuntimeEvent::MessagesAdded {
                gid: gid.to_string(),
                messages: vec![notice],
            });
        }
        tracing::info!(%gid, fork_epoch, by, adopted, "a fork between this account's devices was settled");
        Ok(())
    }
}
