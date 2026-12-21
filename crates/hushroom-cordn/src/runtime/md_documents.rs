//! Taking in what this account's other devices published (Cordn
//! multi-device 8 and 9): the tip is read, each document whose address
//! changed is fetched, its hash checked and opened, and the highest epoch
//! wins. A group this device does not have is seeded from its document; one
//! it has at a lower epoch moves forward; a tombstone at or above the local
//! epoch stops the group being followed here; nothing is ever moved back.

use super::forks::{ChainWalk, Meet};
use super::*;
use crate::md::{
    Document, GroupDocument, MetaDocument, TipContents, TipGroupEntry, Tombstone, document_address,
    matches_address,
};
use crate::nostr::event::NostrEvent;
use crate::store::{StoredAppliedDocument, StoredCommitPoint, StoredMdState};
use std::collections::BTreeMap;

/// How long one relay or server is waited for.
pub(super) const WAIT: std::time::Duration = std::time::Duration::from_secs(6);

/// What one read of the tip did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TipReconcile {
    /// Whether a tip was found and opened.
    pub found: bool,
    /// Groups this device did not have, set up from their documents.
    pub seeded: Vec<String>,
    /// Groups moved forward to a later epoch.
    pub advanced: Vec<String>,
    /// Groups no longer followed here, from the meta document's tombstones.
    pub dropped: Vec<String>,
    /// Documents that could not be fetched, opened or taken in this time.
    /// They are tried again at the next read.
    pub unresolved: Vec<String>,
}

/// What one group document did here.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Applied {
    Seeded,
    Advanced,
    /// At or below what this device has, or for a group it no longer
    /// follows at a later epoch: nothing to take.
    Ignored,
    /// Not taken now: this device has a change of its own to the group
    /// whose fate is not known yet. It is tried again.
    Deferred,
    /// Of the other side of a fork, which the group does not follow: this
    /// device keeps its own state and publishes it over the document (10).
    Kept,
}

/// How many documents back a group's `prev` chain is followed (8.5). A
/// device further behind reads the rest as well as its own state can.
pub(super) const CHAIN_DEPTH: usize = 64;

/// The lock held while the tip is read and taken in, or written.
pub(super) const MD_LOCK: &str = "\u{0}multi-device";

/// What the relays hold of the tip.
pub(super) struct TipRead {
    /// How many relays answered.
    pub(super) answered: usize,
    pub(super) outer: Option<NostrEvent>,
    /// Its contents, when it opens with this account.
    pub(super) contents: Option<TipContents>,
}

/// How documents are opened: with the tip's DEK, or, for a tip from
/// before the DEK, with the account's own key.
pub(super) enum Opener {
    Dek(DekSeal),
    Owner,
}

impl AccountRuntime {
    /// Whether the multi-device tip can be reached: always with the real
    /// relays; in tests, only once the tip's relays have been set.
    pub(super) fn md_live(&self, cfg: &StoredMdConfig) -> bool {
        match self.transport_override {
            TransportOverride::RealRelays => true,
            TransportOverride::Fixed(_) => !cfg.relays.is_empty(),
        }
    }

    /// Reads the tip and takes in every document in it this device has not
    /// taken in yet. Nothing is written anywhere but here.
    pub async fn reconcile_tip(&self) -> Result<TipReconcile, RuntimeError> {
        let cfg = self.md_config()?;
        if !self.md_ready(&cfg) {
            return Ok(TipReconcile::default());
        }
        let lock = self.group_lock(MD_LOCK).await;
        let _guard = lock.lock().await;
        let read_at = now_unix_millis();
        let tip = self.read_tip(&cfg).await?;
        self.note_tip_seen(read_at, &tip);
        if tip.answered == 0 {
            return Ok(TipReconcile::default());
        }
        let out = match tip.contents {
            Some(contents) => self.take_in(&cfg, &contents).await?,
            None if tip.outer.is_none() => TipReconcile::default(),
            None => {
                return Err(RuntimeError::Invalid(
                    "the sync key on the relays does not open with this account".into(),
                ));
            }
        };
        *self.md_reconciled.lock().unwrap_or_else(|e| e.into_inner()) =
            Some(tokio::time::Instant::now());
        self.settle_holds(read_at, &out).await;
        Ok(out)
    }

    /// Reads the tip before a coordinator's stream is read (10.6), unless it
    /// was read moments ago, and for no longer than a short wait: a group
    /// it could not catch up is held at what it cannot open, not passed over.
    pub(super) async fn reconcile_before_reading(&self) {
        let Ok(cfg) = self.md_config() else { return };
        if !self.md_ready(&cfg) {
            return;
        }
        let recent = self
            .md_reconciled
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some_and(|at| at.elapsed() < std::time::Duration::from_secs(5));
        if recent {
            return;
        }
        match tokio::time::timeout(std::time::Duration::from_secs(10), self.reconcile_tip()).await {
            Ok(Err(e)) => tracing::debug!(%e, "tip not read before reading the streams"),
            Err(_) => tracing::debug!("tip not read in time before reading the streams"),
            Ok(Ok(_)) => {}
        }
    }

    /// After a read of the tip that began at `read_at`: each group held at a
    /// message it could not open, for which the tip has nothing newer, is
    /// marked as current as of then, so the message can be given up; then
    /// each held group is read again.
    async fn settle_holds(&self, read_at: i64, out: &TipReconcile) {
        let held = self.store.locked().md_held_groups().unwrap_or_default();
        if held.is_empty() {
            return;
        }
        let state = self.store.locked().load_md_state().unwrap_or_default();
        for gid in &held {
            if out.unresolved.contains(gid) {
                continue;
            }
            let lock = self.group_lock(gid).await;
            let _guard = lock.lock().await;
            let store = self.store.locked();
            let (Ok(Some(mut hold)), Ok(Some(record))) =
                (store.load_md_hold(gid), store.load_group(gid))
            else {
                continue;
            };
            let newer = state.epochs.get(gid).is_some_and(|&e| e > record.epoch);
            if !newer && hold.confirmed_ms.is_none_or(|c| c < read_at) {
                hold.confirmed_ms = Some(read_at);
                let _ = store.save_md_hold(gid, Some(&hold));
            }
        }
        for gid in held {
            if let Err(e) = Box::pin(self.catch_up_group(&gid)).await {
                tracing::debug!(%gid, %e, "held group not read again");
            }
        }
    }

    /// Whether multi-device sync is on and its tip can be reached.
    pub(super) fn md_ready(&self, cfg: &StoredMdConfig) -> bool {
        cfg.enabled && !cfg.eph_hex.is_empty() && !cfg.d_tag.is_empty() && self.md_live(cfg)
    }

    /// What the relays hold of the tip now.
    pub(super) async fn read_tip(&self, cfg: &StoredMdConfig) -> Result<TipRead, RuntimeError> {
        let eph =
            NostrKeys::parse_secret(&cfg.eph_hex).map_err(|e| RuntimeError::Key(e.to_string()))?;
        let relays = self.effective_tip_relays(&cfg.relays);
        let (outer, answered) = self
            .relays
            .query_replaceable_with_answered(
                &relays,
                eph.public_key_hex(),
                TIP_OUTER_KIND,
                &cfg.d_tag,
                WAIT,
            )
            .await
            .map_err(RuntimeError::Coordinator)?;
        let contents = match &outer {
            Some(outer) => Tip::open_with_signer(outer, &self.signer).await,
            None => None,
        };
        Ok(TipRead {
            answered,
            outer,
            contents,
        })
    }

    /// Takes in every document `contents` lists that this device has not.
    pub(super) async fn take_in(
        &self,
        cfg: &StoredMdConfig,
        contents: &TipContents,
    ) -> Result<TipReconcile, RuntimeError> {
        let mut out = TipReconcile {
            found: true,
            ..TipReconcile::default()
        };
        let opener = match contents.dek_private_key_hex.as_deref() {
            Some(dek) => Opener::Dek(
                DekSeal::from_secret_hex(dek).map_err(|e| RuntimeError::Invalid(e.to_string()))?,
            ),
            None => Opener::Owner,
        };
        let servers = self.document_servers(cfg, contents);
        let mut state = self.store.locked().load_md_state()?;

        for entry in &contents.groups {
            if state.groups.get(&entry.gid) == Some(&entry.address) {
                continue;
            }
            let applied = match self.fetch_document(&servers, &entry.address, &opener).await {
                Ok(Document::Group(doc)) if doc.gid == entry.gid => {
                    self.apply_group_document(&doc, &entry.address, &mut state, &servers, &opener)
                        .await
                }
                Ok(_) => Err(RuntimeError::Invalid(format!(
                    "the tip's document for {} is not that group's",
                    entry.gid
                ))),
                Err(e) => Err(e),
            };
            match applied {
                Ok((Applied::Deferred, _)) => out.unresolved.push(entry.gid.clone()),
                // Not recorded as taken in, so this device's own document
                // goes out over it.
                Ok((Applied::Kept, _)) => self.wake_md_publisher(),
                Ok((applied, epoch)) => {
                    match applied {
                        Applied::Seeded => out.seeded.push(entry.gid.clone()),
                        Applied::Advanced => out.advanced.push(entry.gid.clone()),
                        _ => {}
                    }
                    state
                        .groups
                        .insert(entry.gid.clone(), entry.address.clone());
                    state.epochs.insert(entry.gid.clone(), epoch);
                }
                Err(e) => {
                    tracing::warn!(gid = %entry.gid, %e, "group document not taken in");
                    out.unresolved.push(entry.gid.clone());
                }
            }
        }

        // The meta document after the groups: where a group's document and
        // a tombstone stand at one epoch, the tombstone wins (8).
        let mut adopted_key_package = false;
        if let Some(address) = &contents.meta
            && state.meta.as_ref() != Some(address)
        {
            match self.fetch_document(&servers, address, &opener).await {
                Ok(Document::Meta(meta)) => {
                    out.dropped = self.apply_meta_document(&meta, &mut state).await?;
                    let mut read = true;
                    if let Some(entry) = &meta.last_resort_key_package {
                        match self.adopt_last_resort(entry) {
                            Ok(true) => adopted_key_package = true,
                            Ok(false) => {}
                            // Refused: reading it again changes nothing.
                            Err(e @ RuntimeError::Invalid(_)) => {
                                tracing::warn!(%e, "key package not taken in")
                            }
                            // Not kept here this time: read again next time.
                            Err(e) => {
                                tracing::warn!(%e, "key package not taken in yet");
                                out.unresolved.push("meta".into());
                                read = false;
                            }
                        }
                    }
                    if read {
                        state.meta = Some(address.clone());
                        state.last_meta = Some(meta);
                    }
                }
                Ok(_) => {
                    tracing::warn!("the tip's meta document is not a meta document");
                    out.unresolved.push("meta".into());
                }
                Err(e) => {
                    tracing::warn!(%e, "meta document not taken in");
                    out.unresolved.push("meta".into());
                }
            }
        }
        self.store.locked().save_md_state(&state)?;
        if adopted_key_package {
            self.after_last_resort_adopted();
        }
        // What came after each document's cursor is read with its state.
        for gid in out.seeded.iter().chain(&out.advanced) {
            if let Err(e) = Box::pin(self.catch_up_group(gid)).await {
                tracing::warn!(%gid, %e, "catch-up after taking a document failed");
            }
        }
        // Another device's state reached this one: sync with it goes on,
        // as when one whose document came late was taken for stopped (11).
        if !out.advanced.is_empty() {
            self.clear_md_sync_stopped()?;
        }
        Ok(out)
    }

    /// Where documents are fetched from: the servers the tip lists first,
    /// then this device's own.
    pub(super) fn document_servers(
        &self,
        cfg: &StoredMdConfig,
        contents: &TipContents,
    ) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let own = self.store_blossom_servers().unwrap_or_default();
        for s in contents.servers.iter().chain(&cfg.servers).chain(&own) {
            let s = s.trim().trim_end_matches('/').to_string();
            if !s.is_empty() && !out.contains(&s) {
                out.push(s);
            }
        }
        out
    }

    /// Fetches the document at `address` from the first server that has
    /// it, checks the bytes are what the address names, and opens it.
    pub(super) async fn fetch_document(
        &self,
        servers: &[String],
        address: &str,
        opener: &Opener,
    ) -> Result<Document, RuntimeError> {
        let mut last = String::from("no document servers");
        for server in servers {
            let bytes = match tokio::time::timeout(
                WAIT,
                self.blossom.fetch(&format!("{server}/{address}")),
            )
            .await
            {
                Ok(Ok(bytes)) => bytes,
                Ok(Err(e)) => {
                    last = e.to_string();
                    continue;
                }
                Err(_) => {
                    last = format!("{server} did not answer");
                    continue;
                }
            };
            if !matches_address(address, &bytes) {
                last = format!("{server} gave other bytes than the address names");
                continue;
            }
            let sealed = String::from_utf8(bytes)
                .map_err(|_| RuntimeError::Invalid("a sealed document is not text".into()))?;
            let json = match opener {
                Opener::Dek(dek) => dek.open(&sealed).map_err(|e| e.to_string()),
                Opener::Owner => {
                    let own = self.signer.pubkey_bytes();
                    self.signer
                        .nip44_decrypt(&own, &sealed)
                        .await
                        .map_err(|e| e.to_string())
                }
            }
            .map_err(|e| RuntimeError::Invalid(format!("a document did not open: {e}")))?;
            return Document::parse(&json).map_err(|e| RuntimeError::Invalid(e.to_string()));
        }
        Err(RuntimeError::Blossom(last))
    }

    /// Takes one group document in by the highest-epoch rule (8, 9). A
    /// group this device has at a lower epoch is moved forward through the
    /// documents its `prev` chain reaches (8.5): the stream is read up to
    /// each one's cursor with the state before it, so what was sent in the
    /// epochs between is read rather than lost. A document whose state is
    /// not on this device's branch, at its epoch or after a fork further
    /// back, is a fork, settled by the shared steps (10, `forks.rs`).
    async fn apply_group_document(
        &self,
        doc: &GroupDocument,
        address: &str,
        state: &mut StoredMdState,
        servers: &[String],
        opener: &Opener,
    ) -> Result<(Applied, u64), RuntimeError> {
        let incoming = self.document_group(doc)?;
        let epoch = incoming.epoch();
        let local = self.store_group(&doc.gid)?;
        let tracked = local.as_ref().is_some_and(|r| {
            r.status == "active" && epoch >= r.epoch && !state.removed.contains_key(&doc.gid)
        });
        // The chain is read before the group's lock is taken.
        let walk = match &local {
            Some(r) if tracked => match CordnGroup::restore_snapshot(&r.state_bytes) {
                // The same state, published again, has nothing to walk to.
                Ok(group) if group.epoch_fingerprint() == incoming.epoch_fingerprint() => {
                    ChainWalk::empty()
                }
                Ok(group) => self.walk_chain(doc, &group, servers, opener).await,
                Err(_) => ChainWalk::empty(),
            },
            _ => ChainWalk::empty(),
        };
        let lock = self.group_lock(&doc.gid).await;
        let _guard = lock.lock().await;

        // A tombstone this device took in stands unless the document is
        // later than it: a rejoin, or a sibling's commit after it (8).
        if let Some(&removed_at) = state.removed.get(&doc.gid) {
            if epoch <= removed_at {
                return Ok((Applied::Ignored, epoch));
            }
            state.removed.remove(&doc.gid);
        }

        let Some(mut record) = self.store_group(&doc.gid)? else {
            self.seed_group(doc, &incoming)?;
            self.note_applied(&doc.gid, address, doc.cursor, &incoming, true)?;
            return Ok((Applied::Seeded, epoch));
        };
        let followed = record.status == "active";
        // A group left here is a tombstone at its epoch; a group this
        // account was removed from has no leaf to move forward.
        if record.status == "removed"
            || epoch < record.epoch
            || (!followed && (record.status != "left" || epoch == record.epoch))
        {
            return Ok((Applied::Ignored, epoch));
        }
        let local_group = CordnGroup::restore_snapshot(&record.state_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        // The same state, published again: nothing to take.
        if epoch == record.epoch && incoming.epoch_fingerprint() == local_group.epoch_fingerprint()
        {
            self.note_applied(&doc.gid, address, doc.cursor, &incoming, false)?;
            return Ok((Applied::Ignored, epoch));
        }
        if !self.store.locked().pending_commits(&doc.gid)?.is_empty() {
            return Ok((Applied::Deferred, epoch));
        }
        let fork_at = match walk.meet {
            Meet::ForkedAt(parted) => Some(parted + 1),
            _ if epoch == record.epoch => Some(epoch),
            _ => None,
        };
        let from = match fork_at {
            Some(fork_epoch) if followed => {
                let (adopt, by) = self
                    .resolve_fork(
                        &record,
                        &local_group,
                        &incoming,
                        fork_epoch,
                        doc,
                        address,
                        &walk,
                        servers,
                        opener,
                    )
                    .await;
                let winner = if adopt {
                    self.their_fingerprint_at(&incoming, fork_epoch, &walk)
                } else {
                    self.store
                        .locked()
                        .load_md_fork(&doc.gid)?
                        .fingerprints
                        .get(&fork_epoch)
                        .cloned()
                        .or_else(|| {
                            (local_group.epoch() == fork_epoch)
                                .then(|| local_group.epoch_fingerprint())
                        })
                };
                self.record_fork(
                    &doc.gid,
                    record.fetch_cursor,
                    fork_epoch,
                    winner.unwrap_or_default(),
                    by,
                    adopt,
                )?;
                if !adopt {
                    return Ok((Applied::Kept, epoch));
                }
                Some(fork_epoch)
            }
            _ => None,
        };
        if followed {
            // Each epoch's part of the stream is read with that epoch's
            // state, the oldest the chain has, then its document's state is
            // taken; last, the live document's. After a fork, this device's
            // state is of the other branch and reads nothing first. A read
            // that fails leaves the group as it was, to be tried again.
            let steps = walk.steps(from.unwrap_or(record.epoch + 1), doc.cursor);
            let mut read_first = from.is_none();
            for (step, step_address) in steps
                .iter()
                .map(|(d, a)| (d, a.as_str()))
                .chain(std::iter::once((doc, address)))
            {
                if read_first
                    && let Err(e) = self.read_group_until_locked(&doc.gid, step.cursor).await
                {
                    tracing::warn!(gid = %doc.gid, %e, "the stream before a document could not be read");
                    return Ok((Applied::Deferred, epoch));
                }
                read_first = true;
                record = self
                    .store_group(&doc.gid)?
                    .ok_or_else(|| RuntimeError::Invalid(format!("Group {} not found", doc.gid)))?;
                if std::ptr::eq(step, doc) {
                    break;
                }
                self.adopt_document_state(&mut record, step, step_address)?;
            }
        }
        self.adopt_document_state(&mut record, doc, address)?;
        let _ = self.events_tx.send(RuntimeEvent::GroupUpdated {
            gid: doc.gid.clone(),
        });
        Ok((Applied::Advanced, epoch))
    }

    /// Notes that this device's state of `gid` is `group`, from or as the
    /// document at `address` (10): the fingerprint, for walks back through
    /// later documents, and the document, for the rank at a fork. An
    /// earlier document of the same state does not replace a later one.
    fn note_applied(
        &self,
        gid: &str,
        address: &str,
        cursor: i64,
        group: &CordnGroup,
        replace: bool,
    ) -> Result<(), RuntimeError> {
        let store = self.store.locked();
        let mut fork = store.load_md_fork(gid)?;
        let fingerprint = group.epoch_fingerprint();
        fork.note(group.epoch(), fingerprint.clone());
        let later = fork
            .applied
            .as_ref()
            .is_none_or(|a| replace || a.fingerprint != fingerprint || cursor > a.cursor);
        if later {
            fork.applied = Some(StoredAppliedDocument {
                address: address.to_string(),
                cursor,
                fingerprint,
            });
        }
        store.save_md_fork(gid, &fork)?;
        Ok(())
    }

    /// The group a document's state makes, checked to be the document's
    /// group and to hold this account's place in it.
    pub(super) fn document_group(&self, doc: &GroupDocument) -> Result<CordnGroup, RuntimeError> {
        let bytes = zeroize::Zeroizing::new(
            doc.client_state_bytes()
                .map_err(|e| RuntimeError::Invalid(e.to_string()))?,
        );
        let group = CordnGroup::from_ts_mls_client_state(&bytes, &BTreeMap::new())
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        if group.gid() != doc.gid {
            return Err(RuntimeError::Invalid(
                "a group document's state is of another group".into(),
            ));
        }
        let own_pk = self.signer.pubkey_hex();
        if !group
            .own_identity_hex()
            .is_some_and(|id| id.eq_ignore_ascii_case(own_pk))
        {
            return Err(RuntimeError::Invalid(
                "a group document holds another account's place in its group".into(),
            ));
        }
        Ok(group)
    }

    /// Takes the state `doc` carries in place of the group's, keeping the
    /// exporter secrets of the epochs it leaves so a late message sealed
    /// under them still opens, and reads on from the document's cursor.
    fn adopt_document_state(
        &self,
        record: &mut GroupRecord,
        doc: &GroupDocument,
        address: &str,
    ) -> Result<(), RuntimeError> {
        let bytes = zeroize::Zeroizing::new(
            doc.client_state_bytes()
                .map_err(|e| RuntimeError::Invalid(e.to_string()))?,
        );
        let local_group = CordnGroup::restore_snapshot(&record.state_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let advanced = CordnGroup::from_ts_mls_client_state(
            &bytes,
            &local_group.exporter_secrets_to_hand_on(),
        )
        .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let snap = advanced
            .snapshot()
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let own_pk = self.signer.pubkey_hex();
        record.state_bytes = snap.into();
        record.epoch = advanced.epoch();
        record.metadata = advanced.metadata();
        record.member_count = advanced.members().len();
        record.other_member = advanced.other_member(own_pk);
        // Read again from the document's cursor: what was passed over after
        // it, with keys that could not open it, is read now; what was read
        // is kept once, as messages are stored by cursor.
        record.fetch_cursor = doc.cursor;
        record.last_cursor = record.last_cursor.max(doc.cursor);
        record.status = "active".into();
        record.behind_cursor = None;
        record.branch = None;
        self.note_applied(&doc.gid, address, doc.cursor, &advanced, true)?;
        let store = self.store.locked();
        // Whatever reading held for, it is read again with this state.
        store.save_md_hold(&doc.gid, None)?;
        // The lines saying a message after the cursor could not be read go:
        // the message is read now, and would not be stored over them.
        store.delete_messages_with_event_prefix_after(
            &doc.gid,
            UNREADABLE_EVENT_PREFIX,
            doc.cursor,
        )?;
        store.save_group(record)?;
        Ok(())
    }

    /// Sets up a group this device did not have from its document (9): its
    /// state, its coordinator, and reading from the document's cursor on.
    fn seed_group(&self, doc: &GroupDocument, group: &CordnGroup) -> Result<(), RuntimeError> {
        let coordinator = doc.coordinator.trim().to_ascii_lowercase();
        let known = self
            .store_coordinators()?
            .into_iter()
            .any(|c| c.pubkey.eq_ignore_ascii_case(&coordinator));
        // The document's relays fill a gap; they never replace relays this
        // device has for the coordinator.
        if !known {
            self.add_coordinator(&coordinator, None, doc.coordinator_relays.clone(), false)?;
        }
        let own_pk = self.signer.pubkey_hex().to_string();
        let snap = group
            .snapshot()
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let record = GroupRecord {
            gid: doc.gid.clone(),
            coordinator_pubkey: coordinator,
            epoch: group.epoch(),
            last_cursor: doc.cursor,
            fetch_cursor: doc.cursor,
            join_epoch: group.epoch(),
            status: "active".into(),
            metadata: group.metadata(),
            state_bytes: snap.into(),
            created_at: now_unix_millis(),
            unread_count: 0,
            mention_count: 0,
            last_read_cursor: doc.cursor,
            member_count: group.members().len(),
            other_member: group.other_member(&own_pk),
            behind_cursor: None,
            branch: None,
        };
        self.store.locked().save_group(&record)?;
        let _ = self.events_tx.send(RuntimeEvent::GroupUpdated {
            gid: doc.gid.clone(),
        });
        Ok(())
    }

    /// Takes in the meta document's tombstones (8): a group this device
    /// follows at the tombstone's epoch or below is no longer followed here.
    /// It is not left in MLS: the account is still a member. Gives the
    /// groups no longer followed.
    async fn apply_meta_document(
        &self,
        meta: &MetaDocument,
        state: &mut StoredMdState,
    ) -> Result<Vec<String>, RuntimeError> {
        let mut dropped = Vec::new();
        for tomb in &meta.removed {
            let at = state.removed.entry(tomb.gid.clone()).or_insert(tomb.epoch);
            *at = (*at).max(tomb.epoch);
            let lock = self.group_lock(&tomb.gid).await;
            let _guard = lock.lock().await;
            let Some(record) = self.store_group(&tomb.gid)? else {
                continue;
            };
            if record.status == "active" && record.epoch <= tomb.epoch {
                self.store.locked().set_group_status(&tomb.gid, "left")?;
                let _ = self.events_tx.send(RuntimeEvent::GroupUpdated {
                    gid: tomb.gid.clone(),
                });
                dropped.push(tomb.gid.clone());
            } else if record.epoch > tomb.epoch {
                // Later than the tombstone here: it is stale.
                state.removed.remove(&tomb.gid);
            }
        }
        Ok(dropped)
    }
}

/// What one publish did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TipPublish {
    /// Groups whose documents went out, with the address of the last one.
    pub groups: Vec<(String, String)>,
    /// Groups taken off the tip, tombstoned in the meta document.
    pub dropped: Vec<String>,
    /// The address of the meta document that went out, if one did.
    pub meta: Option<String>,
    /// Why nothing went out though something was waiting, if so. What
    /// waits stays waiting and goes out at a later publish.
    pub deferred: Option<String>,
}

/// What a publish has to send.
#[derive(Default)]
struct PublishPlan {
    /// Groups whose state is ahead of the tip.
    groups: Vec<String>,
    /// Groups this device no longer follows, with the epoch they were at.
    tombstones: Vec<(String, u64)>,
}

/// How documents are sealed: to the tip's DEK, or, for a tip without one,
/// to the account's own key, as the reference client seals them.
pub(super) enum Sealer {
    Dek(DekSeal),
    Owner,
}

/// How many times a publish starts again when the tip moved under it.
const PUBLISH_ATTEMPTS: usize = 3;

impl AccountRuntime {
    /// Publishes what this device has that the tip does not (Cordn
    /// multi-device 10.5): a group document for each group whose epoch is
    /// ahead of the tip's, or that the tip does not list, with the commit
    /// points of this device's own commits before it; and the meta
    /// document when groups stop being followed here. The tip is read and
    /// taken in first, and read again just before it is written; with no
    /// relay answering, or a document of it that cannot be read, nothing
    /// goes out and it waits for the next publish.
    pub async fn publish_multi_device(&self) -> Result<TipPublish, RuntimeError> {
        let cfg = self.md_config()?;
        if !self.md_ready(&cfg) {
            return Ok(TipPublish::default());
        }
        let deferred = |why: &str| {
            Ok(TipPublish {
                deferred: Some(why.to_string()),
                ..TipPublish::default()
            })
        };
        let lock = self.group_lock(MD_LOCK).await;
        let _guard = lock.lock().await;
        // Read again under the lock: a new pairing code made while this
        // waited for it moved the tip, and the old one is read by no device
        // that has the new code (11).
        let cfg = self.md_config()?;
        if !self.md_ready(&cfg) {
            return Ok(TipPublish::default());
        }
        let eph =
            NostrKeys::parse_secret(&cfg.eph_hex).map_err(|e| RuntimeError::Key(e.to_string()))?;

        for _ in 0..PUBLISH_ATTEMPTS {
            let tip = self.read_tip(&cfg).await?;
            if tip.answered == 0 {
                return deferred("no relay answered");
            }
            let contents = match (&tip.outer, tip.contents) {
                (Some(_), None) => return deferred("the tip does not open with this account"),
                (Some(_), Some(contents)) => {
                    let taken = self.take_in(&cfg, &contents).await?;
                    if !taken.unresolved.is_empty() {
                        return deferred("a document the tip lists could not be read");
                    }
                    contents
                }
                (None, _) => TipContents {
                    groups: Vec::new(),
                    meta: None,
                    dek_private_key_hex: None,
                    servers: Vec::new(),
                },
            };
            // Documents are sealed as the tip says, whatever this device
            // holds: to its DEK, or to the account's key for a tip without
            // one. Only a tip not yet there takes this device's.
            let sealer = match (&tip.outer, contents.dek_private_key_hex.as_deref()) {
                (Some(_), Some(dek)) => Sealer::Dek(
                    DekSeal::from_secret_hex(dek)
                        .map_err(|e| RuntimeError::Invalid(e.to_string()))?,
                ),
                (Some(_), None) => Sealer::Owner,
                (None, _) if cfg.owner_sealed => Sealer::Owner,
                (None, _) if !cfg.dek_hex.is_empty() => Sealer::Dek(
                    DekSeal::from_secret_hex(&cfg.dek_hex)
                        .map_err(|e| RuntimeError::Invalid(e.to_string()))?,
                ),
                (None, _) => return deferred("this device has no document key"),
            };
            if tip.outer.is_some() {
                self.adopt_tip_key(&contents)?;
            }
            let mut state = self.store.locked().load_md_state()?;
            let plan = self.plan_publish(&state, &contents)?;
            let desired_removed = |state: &StoredMdState, live: &[TipGroupEntry]| {
                state
                    .removed
                    .iter()
                    .filter(|(gid, _)| !live.iter().any(|e| &e.gid == *gid))
                    .map(|(gid, &epoch)| (gid.clone(), epoch))
                    .collect::<BTreeMap<String, u64>>()
            };
            let published_removed: BTreeMap<String, u64> = state
                .last_meta
                .as_ref()
                .map(|m| m.removed.iter().map(|t| (t.gid.clone(), t.epoch)).collect())
                .unwrap_or_default();
            // The account's last-resort key package and where it is
            // published, a trigger of its own (11.5).
            let published_last_resort = state
                .last_meta
                .as_ref()
                .and_then(|m| m.last_resort_key_package.clone());
            // Counted before the entry is made: a change noted while this
            // publish runs is not taken as sent by it.
            let claims_changes = self.store.locked().md_claims_changes()?;
            let last_resort = self.md_last_resort_entry(published_last_resort.as_ref())?;
            if last_resort == published_last_resort {
                // The tip already says what this device would.
                self.store.locked().note_md_claims_sent(claims_changes)?;
            }

            // What goes out: the documents first, then the tip that lists
            // them. Documents are immutable, so one sent for a publish that
            // starts again is only unused.
            let mut servers = self.document_servers(&cfg, &contents);
            let mut next = contents.clone();
            let mut out = TipPublish::default();
            let mut staged: Vec<(String, String, u64, i64, Option<CordnGroup>)> = Vec::new();
            for gid in &plan.groups {
                // Chained to the last document this device took in or sent:
                // the tip's entry, unless this device kept its own branch
                // over it at a fork (10), when the tip's is the other
                // branch's and must not be on this one's chain.
                let prev = state.groups.get(gid).cloned().or_else(|| {
                    next.groups
                        .iter()
                        .find(|e| &e.gid == gid)
                        .map(|e| e.address.clone())
                });
                let Some(docs) = self.group_documents(gid, &state, prev)? else {
                    continue;
                };
                let mut last = None;
                for (doc, epoch) in docs {
                    let doc = GroupDocument {
                        prev: last.clone().or(doc.prev.clone()),
                        ..doc
                    };
                    let address = self
                        .upload_document(
                            &Document::Group(doc.clone()),
                            epoch,
                            &sealer,
                            &eph,
                            &mut servers,
                        )
                        .await?;
                    last = Some(address.clone());
                    let group = self.document_group(&doc).ok();
                    staged.push((gid.clone(), address, epoch, doc.cursor, group));
                }
                if let Some(address) = last {
                    next.groups.retain(|e| &e.gid != gid);
                    next.groups.push(TipGroupEntry {
                        gid: gid.clone(),
                        address: address.clone(),
                    });
                    out.groups.push((gid.clone(), address));
                }
            }
            for (gid, epoch) in &plan.tombstones {
                let at = state.removed.entry(gid.clone()).or_insert(*epoch);
                *at = (*at).max(*epoch);
                if next.groups.iter().any(|e| &e.gid == gid) {
                    next.groups.retain(|e| &e.gid != gid);
                    out.dropped.push(gid.clone());
                }
            }
            let removed = desired_removed(&state, &next.groups);
            let mut meta_doc = None;
            if removed != published_removed || last_resort != published_last_resort {
                let meta = MetaDocument {
                    removed: removed
                        .iter()
                        .map(|(gid, &epoch)| Tombstone {
                            gid: gid.clone(),
                            epoch,
                        })
                        .collect(),
                    last_resort_key_package: last_resort.clone(),
                    ..MetaDocument::new(Vec::new(), now_unix_millis())
                };
                let address = self
                    .upload_document(
                        &Document::Meta(meta.clone()),
                        0,
                        &sealer,
                        &eph,
                        &mut servers,
                    )
                    .await?;
                next.meta = Some(address.clone());
                out.meta = Some(address);
                meta_doc = Some(meta);
            }
            if out.groups.is_empty() && out.dropped.is_empty() && out.meta.is_none() {
                return Ok(out);
            }

            if tip.outer.is_none() {
                next.dek_private_key_hex = match &sealer {
                    Sealer::Dek(dek) => Some(dek.dek_private_key_hex()),
                    Sealer::Owner => None,
                };
            }
            for server in servers.iter().take(1) {
                if !next.servers.contains(server) {
                    next.servers.push(server.clone());
                }
            }

            // Pushing over a tip that moved since it was read would drop
            // what the other device put there (10.5): start again instead.
            let again = self.read_tip(&cfg).await?;
            if again.outer.as_ref().map(|e| &e.id) != tip.outer.as_ref().map(|e| &e.id) {
                continue;
            }
            let created_at = tip
                .outer
                .as_ref()
                .map_or(now_unix_secs(), |e| now_unix_secs().max(e.created_at + 1));
            let event = Tip::build_with_signer(&self.signer, &eph, &cfg.d_tag, &next, created_at)
                .await
                .map_err(|e| RuntimeError::Invalid(e.to_string()))?;
            // What goes out with the tip is no leftover of a publish that
            // stopped, from here on: a relay may keep the tip even if none
            // says so in time, and a device stopped here may never get to
            // note it after (12).
            let sent: Vec<String> = staged
                .iter()
                .map(|(_, address, ..)| address.clone())
                .chain(out.meta.clone())
                .collect();
            self.note_documents_sent(&sent)?;
            let relays = self.effective_tip_relays(&cfg.relays);
            if let Err(e) = self.relays.publish(&relays, event, WAIT).await {
                return deferred(&format!("no relay took the tip ({e})"));
            }

            // Recorded as taken in, so this device does not fetch back what
            // it sent; the commit points sent are done with.
            let mut outbox = self.store.locked().load_md_outbox()?;
            for (gid, address, epoch, cursor, group) in &staged {
                // What went out is this device's state's document now (10).
                if let Some(group) = group {
                    self.note_applied(gid, address, *cursor, group, true)?;
                }
                state.groups.insert(gid.clone(), address.clone());
                state.epochs.insert(gid.clone(), *epoch);
                if let Some(points) = outbox.commit_points.get_mut(gid) {
                    points.retain(|p| p.epoch > *epoch);
                }
            }
            outbox.commit_points.retain(|_, points| !points.is_empty());
            if let Some(meta) = meta_doc {
                state.meta = out.meta.clone();
                state.last_meta = Some(meta);
                // This device's word on its key package is out; another
                // device's later word is taken again.
                self.store.locked().note_md_claims_sent(claims_changes)?;
            }
            {
                let store = self.store.locked();
                store.save_md_state(&state)?;
                store.save_md_outbox(&outbox)?;
            }
            return Ok(out);
        }
        deferred("the tip kept moving")
    }

    /// Takes the tip's DEK where this device had none, as when it paired
    /// with a tip that had none and another app has since given it one:
    /// folders and read marks then sync too.
    fn adopt_tip_key(&self, contents: &TipContents) -> Result<(), RuntimeError> {
        let Some(dek) = &contents.dek_private_key_hex else {
            return Ok(());
        };
        let store = self.store.locked();
        let mut cfg = store.load_md_config()?;
        if cfg.owner_sealed || cfg.dek_hex.is_empty() {
            cfg.dek_hex = dek.clone();
            cfg.owner_sealed = false;
            store.save_md_config(&cfg)?;
        }
        Ok(())
    }

    /// What this device has that the tip does not.
    fn plan_publish(
        &self,
        state: &StoredMdState,
        contents: &TipContents,
    ) -> Result<PublishPlan, RuntimeError> {
        let mut plan = PublishPlan::default();
        let groups = self.store.locked().groups()?;
        for record in groups {
            let listed = contents.groups.iter().find(|e| e.gid == record.gid);
            match record.status.as_str() {
                "active" => {
                    let ahead = match listed {
                        Some(entry) => {
                            state.groups.get(&record.gid) != Some(&entry.address)
                                || state
                                    .epochs
                                    .get(&record.gid)
                                    .is_none_or(|&epoch| record.epoch > epoch)
                        }
                        None => state
                            .removed
                            .get(&record.gid)
                            .is_none_or(|&epoch| record.epoch > epoch),
                    };
                    if ahead {
                        plan.groups.push(record.gid);
                    }
                }
                "left" | "removed" => {
                    let tombstoned = state
                        .removed
                        .get(&record.gid)
                        .is_some_and(|&epoch| epoch >= record.epoch);
                    if listed.is_some() || !tombstoned {
                        plan.tombstones.push((record.gid, record.epoch));
                    }
                }
                _ => {}
            }
        }
        Ok(plan)
    }

    /// The documents that go out for `gid`, oldest first, each with its
    /// epoch: the commit points of this device's commits the tip has not
    /// seen, then the group as it stands. `None` while a commit of this
    /// device's to it is unconfirmed: its state is not settled.
    fn group_documents(
        &self,
        gid: &str,
        state: &StoredMdState,
        prev: Option<String>,
    ) -> Result<Option<Vec<(GroupDocument, u64)>>, RuntimeError> {
        let store = self.store.locked();
        if !store.pending_commits(gid)?.is_empty() {
            return Ok(None);
        }
        let Some(record) = store.load_group(gid)? else {
            return Ok(None);
        };
        let relays = store
            .coordinators()?
            .into_iter()
            .find(|c| c.pubkey == record.coordinator_pubkey)
            .map(|c| c.relays)
            .unwrap_or_default();
        let live = CordnGroup::restore_snapshot(&record.state_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let live_epoch = live.epoch();
        let live_state = live
            .ts_mls_client_state()
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let known = state.epochs.get(gid).copied();
        let outbox = store.load_md_outbox()?;
        let mut points: Vec<&StoredCommitPoint> = outbox
            .commit_points
            .get(gid)
            .map(|points| {
                points
                    .iter()
                    .filter(|p| known.is_none_or(|k| p.epoch > k))
                    .filter(|p| {
                        p.epoch < live_epoch
                            || (p.epoch == live_epoch && p.cursor < record.fetch_cursor)
                    })
                    .collect()
            })
            .unwrap_or_default();
        points.sort_by_key(|p| (p.epoch, p.cursor));
        let now = now_unix_millis();
        let mut docs = Vec::new();
        for point in points {
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(&point.client_state)
                .map_err(|e| RuntimeError::Invalid(e.to_string()))?;
            docs.push((
                GroupDocument::new(
                    gid,
                    &record.coordinator_pubkey,
                    relays.clone(),
                    &bytes,
                    point.cursor,
                    prev.clone(),
                    now,
                ),
                point.epoch,
            ));
        }
        docs.push((
            GroupDocument::new(
                gid,
                &record.coordinator_pubkey,
                relays,
                &live_state,
                record.fetch_cursor,
                prev,
                now,
            ),
            live_epoch,
        ));
        Ok(Some(docs))
    }

    /// Seals a document and puts it on the first of `servers` that takes
    /// it, signed by the tip's throwaway key, never the account's (Cordn
    /// multi-device 12). The server that took it goes first after.
    pub(super) async fn upload_document(
        &self,
        doc: &Document,
        epoch: u64,
        sealer: &Sealer,
        eph: &NostrKeys,
        servers: &mut Vec<String>,
    ) -> Result<String, RuntimeError> {
        let json = doc.to_json();
        let sealed = match sealer {
            Sealer::Dek(dek) => dek
                .seal(&json)
                .map_err(|e| RuntimeError::Invalid(e.to_string()))?,
            Sealer::Owner => {
                let own = self.signer.pubkey_bytes();
                self.signer
                    .nip44_encrypt(&own, &json)
                    .await
                    .map_err(|e| RuntimeError::Invalid(e.to_string()))?
            }
        };
        let address = document_address(&sealed);
        let mut errors = Vec::new();
        for at in 0..servers.len() {
            let server = servers[at].clone();
            match self
                .blossom
                .upload_signed_by(&server, sealed.as_bytes(), eph)
                .await
            {
                Ok(up) if !up.sha256_hex.eq_ignore_ascii_case(&address) => {
                    errors.push(format!("{server}: kept other bytes than were sent"));
                }
                Ok(_) => {
                    // Kept to be deleted once nothing needs it (12).
                    self.note_document_uploaded(doc, epoch, &address, &server, eph)?;
                    let took = servers.remove(at);
                    servers.insert(0, took);
                    return Ok(address);
                }
                Err(e) => errors.push(format!("{server}: {e}")),
            }
        }
        Err(RuntimeError::Blossom(if errors.is_empty() {
            "no document servers".into()
        } else {
            errors.join("; ")
        }))
    }
}
