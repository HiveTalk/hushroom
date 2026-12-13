//! Taking in what this account's other devices published (Cordn
//! multi-device 8 and 9): the tip is read, each document whose address
//! changed is fetched, its hash checked and opened, and the highest epoch
//! wins. A group this device does not have is seeded from its document; one
//! it has at a lower epoch moves forward; a tombstone at or above the local
//! epoch stops the group being followed here; nothing is ever moved back.

use super::*;
use crate::md::{Document, GroupDocument, MetaDocument, TipContents, matches_address};
use crate::store::StoredMdState;
use std::collections::BTreeMap;

/// How long one relay or server is waited for.
const WAIT: std::time::Duration = std::time::Duration::from_secs(6);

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
}

/// How documents are opened: with the tip's DEK, or, for a tip from
/// before the DEK, with the account's own key.
enum Opener {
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
        let mut out = TipReconcile::default();
        if !cfg.enabled || cfg.eph_hex.is_empty() || cfg.d_tag.is_empty() || !self.md_live(&cfg) {
            return Ok(out);
        }
        let eph =
            NostrKeys::parse_secret(&cfg.eph_hex).map_err(|e| RuntimeError::Key(e.to_string()))?;
        let relays = self.effective_tip_relays(&cfg.relays);
        let (found, _) = self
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
        let Some(outer) = found else {
            return Ok(out);
        };
        let contents = Tip::open_with_signer(&outer, &self.signer)
            .await
            .ok_or_else(|| {
                RuntimeError::Invalid(
                    "the sync key on the relays does not open with this account".into(),
                )
            })?;
        out.found = true;
        let opener = match contents.dek_private_key_hex.as_deref() {
            Some(dek) => Opener::Dek(
                DekSeal::from_secret_hex(dek).map_err(|e| RuntimeError::Invalid(e.to_string()))?,
            ),
            None => Opener::Owner,
        };
        let servers = self.document_servers(&cfg, &contents);
        let mut state = self.store.locked().load_md_state()?;

        for entry in &contents.groups {
            if state.groups.get(&entry.gid) == Some(&entry.address) {
                continue;
            }
            let applied = match self.fetch_document(&servers, &entry.address, &opener).await {
                Ok(Document::Group(doc)) if doc.gid == entry.gid => {
                    self.apply_group_document(&doc, &mut state).await
                }
                Ok(_) => Err(RuntimeError::Invalid(format!(
                    "the tip's document for {} is not that group's",
                    entry.gid
                ))),
                Err(e) => Err(e),
            };
            match applied {
                Ok(Applied::Deferred) => out.unresolved.push(entry.gid.clone()),
                Ok(applied) => {
                    match applied {
                        Applied::Seeded => out.seeded.push(entry.gid.clone()),
                        Applied::Advanced => out.advanced.push(entry.gid.clone()),
                        _ => {}
                    }
                    state
                        .groups
                        .insert(entry.gid.clone(), entry.address.clone());
                }
                Err(e) => {
                    tracing::warn!(gid = %entry.gid, %e, "group document not taken in");
                    out.unresolved.push(entry.gid.clone());
                }
            }
        }

        // The meta document after the groups: where a group's document and
        // a tombstone stand at one epoch, the tombstone wins (8).
        if let Some(address) = &contents.meta
            && state.meta.as_ref() != Some(address)
        {
            match self.fetch_document(&servers, address, &opener).await {
                Ok(Document::Meta(meta)) => {
                    out.dropped = self.apply_meta_document(&meta, &mut state).await?;
                    state.meta = Some(address.clone());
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
        // What came after each document's cursor is read with its state.
        for gid in out.seeded.iter().chain(&out.advanced) {
            if let Err(e) = Box::pin(self.catch_up_group(gid)).await {
                tracing::warn!(%gid, %e, "catch-up after taking a document failed");
            }
        }
        Ok(out)
    }

    /// Where documents are fetched from: the servers the tip lists first,
    /// then this device's own.
    fn document_servers(&self, cfg: &StoredMdConfig, contents: &TipContents) -> Vec<String> {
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
    async fn fetch_document(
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

    /// Takes one group document in by the highest-epoch rule (8, 9).
    async fn apply_group_document(
        &self,
        doc: &GroupDocument,
        state: &mut StoredMdState,
    ) -> Result<Applied, RuntimeError> {
        let bytes = zeroize::Zeroizing::new(
            doc.client_state_bytes()
                .map_err(|e| RuntimeError::Invalid(e.to_string()))?,
        );
        let incoming = CordnGroup::from_ts_mls_client_state(&bytes, &BTreeMap::new())
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        if incoming.gid() != doc.gid {
            return Err(RuntimeError::Invalid(
                "a group document's state is of another group".into(),
            ));
        }
        let own_pk = self.signer.pubkey_hex().to_string();
        if !incoming
            .own_identity_hex()
            .is_some_and(|id| id.eq_ignore_ascii_case(&own_pk))
        {
            return Err(RuntimeError::Invalid(
                "a group document holds another account's place in its group".into(),
            ));
        }
        let epoch = incoming.epoch();
        // Before leaving the epoch it is in, this device reads what that
        // epoch still has for it: the document's state has used up the keys
        // of what came before its cursor.
        let moving_on = self.store_group(&doc.gid)?.is_some_and(|r| {
            r.status == "active" && epoch > r.epoch && !state.removed.contains_key(&doc.gid)
        });
        if moving_on
            && self.store.locked().pending_commits(&doc.gid)?.is_empty()
            && let Err(e) = Box::pin(self.catch_up_group(&doc.gid)).await
        {
            tracing::warn!(gid = %doc.gid, %e, "catch-up before moving forward failed");
        }
        let lock = self.group_lock(&doc.gid).await;
        let _guard = lock.lock().await;

        // A tombstone this device took in stands unless the document is
        // later than it: a rejoin, or a sibling's commit after it (8).
        if let Some(&removed_at) = state.removed.get(&doc.gid) {
            if epoch <= removed_at {
                return Ok(Applied::Ignored);
            }
            state.removed.remove(&doc.gid);
        }

        let local = self.store_group(&doc.gid)?;
        let Some(mut record) = local else {
            self.seed_group(doc, &incoming)?;
            return Ok(Applied::Seeded);
        };
        let followed = record.status == "active";
        // A group left here is a tombstone at its epoch; a group this
        // account was removed from has no leaf to move forward.
        if record.status == "removed"
            || epoch <= record.epoch
            || (!followed && record.status != "left")
        {
            return Ok(Applied::Ignored);
        }
        if !self.store.locked().pending_commits(&doc.gid)?.is_empty() {
            return Ok(Applied::Deferred);
        }
        // Forward: the state the document carries, keeping the exporter
        // secrets of the epochs this device leaves, so a late message sealed
        // under them still opens.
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
        record.state_bytes = snap.into();
        record.epoch = advanced.epoch();
        record.metadata = advanced.metadata();
        record.member_count = advanced.members().len();
        record.other_member = advanced.other_member(&own_pk);
        // Read again from the document's cursor. The catch-up above may have
        // gone past it with keys that could not open the later epoch; what
        // it did read is kept once, as messages are stored by cursor.
        record.fetch_cursor = doc.cursor;
        record.last_cursor = record.last_cursor.max(doc.cursor);
        record.status = "active".into();
        record.behind_cursor = None;
        record.branch = None;
        {
            let store = self.store.locked();
            // The lines saying a message after the cursor could not be read
            // go: the message is read now, and would not be stored over them.
            store.delete_messages_with_event_prefix_after(
                &doc.gid,
                UNREADABLE_EVENT_PREFIX,
                doc.cursor,
            )?;
            store.save_group(&record)?;
        }
        let _ = self.events_tx.send(RuntimeEvent::GroupUpdated {
            gid: doc.gid.clone(),
        });
        Ok(Applied::Advanced)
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
