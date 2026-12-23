//! Linked devices: the multi-device tip, pairing, and the folders and read marks
//! it carries between an account's devices.

use super::md_documents::{TipRead, WAIT};
use super::*;
use crate::md::TipWrite;
use crate::nostr::event::NostrEvent;
use crate::store::{MD_TIP_HISTORY_KEPT, StoredTipObs};

/// What a pairing code's tip says when it cannot be opened with the
/// account in use: it may belong to another account, or be damaged —
/// the message does not claim which.
const UNREADABLE_PAIRING_TIP: &str = "This sync tip could not be opened with the current \
     Cordn account. If the pairing code belongs to another account, sign into that account \
     first or use a code from a device signed into this one.";

/// What the dev-mode panel shows of this device's sync setup, all of it
/// read from the local stores: nothing here leaves the device.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MdDevInfo {
    /// Whether sync is on.
    pub enabled: bool,
    /// The public half of the throwaway key that signs the tip.
    pub eph_pubkey: Option<String>,
    /// The tip's addressable `d` tag.
    pub d_tag: String,
    /// The relays the tip is published to and read from; empty means the
    /// live relay set is used.
    pub relays: Vec<String>,
    /// The document servers this device uploads to.
    pub servers: Vec<String>,
    /// Whether the tip carries no document key (7).
    pub owner_sealed: bool,
    /// When a tip last came or went, Unix seconds.
    pub last_synced_at: Option<i64>,
    /// Earlier tip keys kept for deleting what they uploaded.
    pub retired_keys: usize,
    /// Group documents taken in at their addresses.
    pub docs_taken_in: usize,
    /// Tombstones recorded against them.
    pub docs_removed: usize,
    /// The meta document last taken in or published, as an address.
    pub meta_address: Option<String>,
    /// Outbound commits and removals still owed a republish.
    pub outbox_commit_points: usize,
    /// Uploaded documents not yet deleted under this device's key.
    pub uploads_tracked: usize,
    /// Groups held from apply by unconfirmed outbound commits (8.4).
    pub held_groups: Vec<String>,
    /// The tips this device has read, newest first.
    pub tip_history: Vec<StoredTipObs>,
}

/// What the dev-mode health check reads: each tip relay's copy of the
/// tip, the newest tip opened, and a `HEAD` of every address the tip
/// names on every document server (BUD-01). It reads only.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MdHealth {
    /// Each asked relay's answer, in the order asked.
    pub relays: Vec<MdRelayProbe>,
    /// The newest tip any relay answered with. None when none answered.
    pub tip: Option<MdTip>,
    /// Each document address on each document server.
    pub blobs: Vec<MdBlobProbe>,
}

/// What one relay answered for the tip.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MdRelayProbe {
    pub relay: String,
    /// Whether the relay answered at all.
    pub answered: bool,
    /// The tip event it holds, when it does.
    pub event_id: Option<String>,
    /// That event's `created_at`, Unix seconds.
    pub created_at: Option<i64>,
}

/// The newest tip, opened with this account.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MdTip {
    /// The outer tip event's id and `created_at`.
    pub event_id: String,
    pub created_at: i64,
    /// Each group's document address, as `(gid, address)`.
    pub groups: Vec<(String, String)>,
    /// The meta document's address, when listed.
    pub meta: Option<String>,
    /// The document servers the tip advertises.
    pub servers: Vec<String>,
    /// Whether it carries the document key.
    pub has_document_key: bool,
}

/// Whether one document address answered `HEAD` on one server.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MdBlobProbe {
    pub server: String,
    /// The document's sha256 address.
    pub address: String,
    /// The group it is for, or none for the meta document.
    pub gid: Option<String>,
    /// The HTTP status the server answered, when it answered.
    pub status: Option<u16>,
    /// The blob's `Content-Length`, when the server sent one.
    pub size: Option<u64>,
    /// The network error instead of a status, when the server never
    /// answered.
    pub error: Option<String>,
}

impl AccountRuntime {
    pub fn store_folders(&self) -> Result<FolderDoc, RuntimeError> {
        let store = self.store.locked();
        Ok(store.load_folders()?)
    }

    pub fn save_folders(&self, doc: &FolderDoc) -> Result<(), RuntimeError> {
        let store = self.store.locked();
        store.save_folders(doc)?;
        Ok(())
    }

    pub fn md_config(&self) -> Result<StoredMdConfig, RuntimeError> {
        let store = self.store.locked();
        Ok(store.load_md_config()?)
    }

    /// Sets the relays the multi-device tip is kept on. Those of a pairing
    /// come from its code; these are for a device that makes its own.
    pub fn set_md_relays(&self, relays: Vec<String>) -> Result<(), RuntimeError> {
        let mut cfg = self.md_config()?;
        cfg.relays = relays;
        self.store.locked().save_md_config(&cfg)?;
        Ok(())
    }

    pub fn disable_multi_device(&self) -> Result<(), RuntimeError> {
        let mut cfg = self.md_config()?;
        cfg.enabled = false;
        {
            let store = self.store.locked();
            store.save_md_config(&cfg)?;
            store.set_md_sync_stopped(None)?;
        }
        let _ = self.events_tx.send(RuntimeEvent::SettingsChanged);
        Ok(())
    }

    /// Whether the dev-mode panel stays open in Settings.
    pub fn set_md_dev_mode(&self, on: bool) -> Result<(), RuntimeError> {
        let mut cfg = self.md_config()?;
        cfg.dev_mode = on;
        self.store.locked().save_md_config(&cfg)?;
        let _ = self.events_tx.send(RuntimeEvent::SettingsChanged);
        Ok(())
    }

    /// Stops syncing and drops the whole pairing this device holds: the
    /// tip's address, its throwaway key and the document key, so a later
    /// link or pairing code starts a fresh setup rather than resuming
    /// this one. What this device uploaded still gets deleted under the
    /// retired key when nothing needs it (12); the account's other
    /// devices keep syncing on. Link again with a connection string.
    pub fn unlink_multi_device(&self) -> Result<(), RuntimeError> {
        let mut cfg = self.md_config()?;
        cfg.retire_current("");
        cfg.enabled = false;
        cfg.dek_hex.clear();
        cfg.eph_hex.clear();
        cfg.d_tag.clear();
        cfg.relays.clear();
        cfg.servers.clear();
        cfg.connection_string = None;
        cfg.owner_sealed = false;
        cfg.last_synced_at = None;
        {
            let store = self.store.locked();
            store.save_md_config(&cfg)?;
            store.set_md_sync_stopped(None)?;
        }
        let _ = self.events_tx.send(RuntimeEvent::SettingsChanged);
        Ok(())
    }

    /// What the dev-mode panel shows, all of it read from the local
    /// stores: nothing here leaves the device.
    pub fn md_dev_info(&self) -> Result<MdDevInfo, RuntimeError> {
        let cfg = self.md_config()?;
        let store = self.store.locked();
        let state = store.load_md_state().unwrap_or_default();
        let outbox = store.load_md_outbox().unwrap_or_default();
        let uploads = store.load_md_uploads().unwrap_or_default();
        let held_groups = store.md_held_groups().unwrap_or_default();
        Ok(MdDevInfo {
            enabled: cfg.enabled,
            eph_pubkey: NostrKeys::parse_secret(&cfg.eph_hex)
                .ok()
                .map(|k| k.public_key_hex().to_string()),
            d_tag: cfg.d_tag.clone(),
            relays: cfg.relays.clone(),
            servers: cfg.servers.clone(),
            owner_sealed: cfg.owner_sealed,
            last_synced_at: cfg.last_synced_at,
            retired_keys: cfg.retired.len(),
            docs_taken_in: state.groups.len(),
            docs_removed: state.removed.len(),
            meta_address: state.meta.clone(),
            outbox_commit_points: outbox.commit_points.values().map(Vec::len).sum(),
            uploads_tracked: uploads.len(),
            held_groups,
            tip_history: state.tip_history,
        })
    }

    /// The dev-mode health check: each tip relay is asked for the tip, the
    /// newest answer is opened, and every address it names is `HEAD`ed on
    /// every document server (BUD-01). It reads only — nothing is
    /// published, uploaded or deleted — so it is safe to run whenever.
    pub async fn md_health(&self) -> Result<MdHealth, RuntimeError> {
        let cfg = self.md_config()?;
        if cfg.eph_hex.is_empty() || cfg.d_tag.is_empty() {
            return Err(RuntimeError::Invalid(
                "no sync tip is set up to check".into(),
            ));
        }
        let eph = NostrKeys::parse_secret(&cfg.eph_hex)
            .map_err(|e| RuntimeError::Invalid(e.to_string()))?;
        let eph_pub = eph.public_key_hex().to_string();
        let mut relays = self.effective_tip_relays(&cfg.relays);
        if relays.is_empty() {
            return Err(RuntimeError::Invalid("no relays to check".into()));
        }
        relays.dedup();
        let mut join = tokio::task::JoinSet::new();
        for relay in relays {
            let pool = self.relays.clone();
            let (pk, d_tag) = (eph_pub.clone(), cfg.d_tag.clone());
            join.spawn(async move {
                let out = pool
                    .query_replaceable_with_answered(
                        std::slice::from_ref(&relay),
                        &pk,
                        TIP_OUTER_KIND,
                        &d_tag,
                        WAIT,
                    )
                    .await;
                (relay, out)
            });
        }
        let mut probes = Vec::new();
        let mut newest: Option<NostrEvent> = None;
        while let Some(done) = join.join_next().await {
            let Ok((relay, out)) = done else {
                continue;
            };
            let (outer, answered) = out.unwrap_or_default();
            if let Some(outer) = &outer
                && newest
                    .as_ref()
                    .is_none_or(|n| (outer.created_at, &outer.id) > (n.created_at, &n.id))
            {
                newest = Some(outer.clone());
            }
            probes.push(MdRelayProbe {
                relay,
                answered: answered > 0,
                event_id: outer.as_ref().map(|o| o.id.clone()),
                created_at: outer.map(|o| o.created_at),
            });
        }
        probes.sort_by(|a, b| a.relay.cmp(&b.relay));
        let contents = match &newest {
            Some(outer) => Tip::open_with_signer(outer, &self.signer).await,
            None => None,
        };
        let mut blobs = Vec::new();
        if let Some(contents) = &contents {
            let servers = self.document_servers(&cfg, contents);
            let mut join = tokio::task::JoinSet::new();
            for (gid, address) in contents
                .groups
                .iter()
                .map(|g| (Some(g.gid.clone()), g.address.clone()))
                .chain(contents.meta.iter().map(|m| (None, m.clone())))
            {
                for server in &servers {
                    let blossom = self.blossom.clone();
                    let url = format!("{server}/{address}");
                    let (server, address, gid) = (server.clone(), address.clone(), gid.clone());
                    join.spawn(async move {
                        let (status, size, error) = match blossom.head(&url).await {
                            Ok((status, size)) => (Some(status), size, None),
                            Err(e) => (None, None, Some(e.to_string())),
                        };
                        MdBlobProbe {
                            server,
                            address,
                            gid,
                            status,
                            size,
                            error,
                        }
                    });
                }
            }
            while let Some(done) = join.join_next().await {
                if let Ok(probe) = done {
                    blobs.push(probe);
                }
            }
            blobs.sort_by(|a, b| {
                (a.gid.as_deref().unwrap_or(""), &a.address, &a.server).cmp(&(
                    b.gid.as_deref().unwrap_or(""),
                    &b.address,
                    &b.server,
                ))
            });
        }
        Ok(MdHealth {
            relays: probes,
            tip: contents.as_ref().map(|c| MdTip {
                event_id: newest.as_ref().map(|o| o.id.clone()).unwrap_or_default(),
                created_at: newest.as_ref().map(|o| o.created_at).unwrap_or_default(),
                groups: c
                    .groups
                    .iter()
                    .map(|g| (g.gid.clone(), g.address.clone()))
                    .collect(),
                meta: c.meta.clone(),
                servers: c.servers.clone(),
                has_document_key: c.dek_private_key_hex.is_some(),
            }),
            blobs,
        })
    }

    /// What a dev-mode sighting of the tip leaves in the history: the
    /// newest first, the same tip seen again updating rather than
    /// repeating. `seen_ms` is the read's own timestamp.
    pub(super) fn note_tip_seen(&self, seen_ms: i64, tip: &TipRead) {
        let obs = StoredTipObs {
            seen_ms,
            event_id: tip.outer.as_ref().map(|o| o.id.clone()).unwrap_or_default(),
            tip_created_at: tip.outer.as_ref().map(|o| o.created_at),
            groups: tip.contents.as_ref().map(|c| c.groups.len()).unwrap_or(0),
            meta: tip.contents.as_ref().is_some_and(|c| c.meta.is_some()),
            opened: tip.outer.is_some() && tip.contents.is_some(),
            answered: tip.answered,
        };
        let store = self.store.locked();
        let Ok(mut state) = store.load_md_state() else {
            return;
        };
        if let Some(first) = state.tip_history.first_mut()
            && !obs.event_id.is_empty()
            && first.event_id == obs.event_id
        {
            first.seen_ms = obs.seen_ms;
            first.answered = obs.answered;
            let _ = store.save_md_state(&state);
            return;
        }
        state.tip_history.insert(0, obs);
        state.tip_history.truncate(MD_TIP_HISTORY_KEPT);
        let _ = store.save_md_state(&state);
    }

    pub(super) fn effective_tip_relays(&self, configured: &[String]) -> Vec<String> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        // In tests the tip is on the relays set for it and nowhere else.
        if matches!(self.transport_override, TransportOverride::Fixed(_)) {
            for r in configured {
                if let Some(norm) = crate::nostr::relay::normalize_relay_url(r)
                    && seen.insert(norm.clone())
                {
                    out.push(norm);
                }
            }
            return out;
        }
        let disc = self.store_discovery_relays().unwrap_or_default();
        for src in [
            configured.to_vec(),
            instance::active()
                .tip_relays
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            disc,
        ] {
            for r in src {
                if let Some(norm) = crate::nostr::relay::normalize_relay_url(&r)
                    && seen.insert(norm.clone())
                {
                    out.push(norm);
                }
            }
        }
        out.truncate(6);
        out
    }

    pub async fn enable_multi_device(&self) -> Result<String, RuntimeError> {
        let mut cfg = self.md_config()?;
        if cfg.dek_hex.is_empty() {
            cfg.dek_hex = DekSeal::generate().dek_private_key_hex();
        }
        let eph_keys = if cfg.eph_hex.is_empty() {
            let k = NostrKeys::generate();
            cfg.eph_hex = k.secret_hex();
            k
        } else {
            NostrKeys::parse_secret(&cfg.eph_hex).unwrap_or_else(|_| {
                let k = NostrKeys::generate();
                cfg.eph_hex = k.secret_hex();
                k
            })
        };
        if cfg.d_tag.is_empty() {
            cfg.d_tag = crate::chat::folders::random_id();
        }
        let relays = self.effective_tip_relays(&cfg.relays);
        let servers = if cfg.servers.is_empty() {
            self.store_blossom_servers().unwrap_or_default()
        } else {
            cfg.servers.clone()
        };
        cfg.enabled = true;
        cfg.relays = relays.clone();
        cfg.servers = servers.clone();

        let naddr = Naddr {
            kind: u32::from(TIP_OUTER_KIND),
            pubkey_hex: eph_keys.public_key_hex().to_string(),
            identifier: cfg.d_tag.clone(),
            relays: relays.clone(),
        };
        let conn = encode_connection_string(&naddr, &cfg.eph_hex)
            .ok_or_else(|| RuntimeError::Invalid("Failed to encode connection string".into()))?;
        cfg.connection_string = Some(conn.clone());
        cfg.last_synced_at = Some(now_unix_secs());
        // The tip is read before it is written: after sync was turned off
        // this device still has the address, and another app of the account
        // may have listed its groups there since, which a fresh tip would
        // wipe. What is there is taken; a fresh one goes out only where the
        // relays say there is none. And the tip has to be on a relay before
        // sync is on: another device pairs by fetching it, and with none
        // holding it the pairing code would open nothing.
        let real = self.md_live(&cfg);
        if real {
            let (found, answered) = self
                .relays
                .query_replaceable_with_answered(
                    &relays,
                    eph_keys.public_key_hex(),
                    TIP_OUTER_KIND,
                    &cfg.d_tag,
                    std::time::Duration::from_secs(6),
                )
                .await
                .map_err(RuntimeError::Coordinator)?;
            // A tip with no document key (the reference client's) is taken
            // too: its documents are sealed to the account's own key.
            let opened = match &found {
                Some(outer) => Some(Tip::open_with_signer(outer, &self.signer).await.map(
                    |contents| crate::md::ParsedTipDek {
                        dek_private_key_hex: contents.dek_private_key_hex.unwrap_or_default(),
                        relays: Vec::new(),
                        servers: contents.servers,
                    },
                )),
                None => None,
            };
            match TipWrite::decide(answered, opened) {
                TipWrite::Adopt(parsed) => {
                    cfg.owner_sealed = parsed.dek_private_key_hex.is_empty();
                    cfg.dek_hex = parsed.dek_private_key_hex;
                    if !parsed.servers.is_empty() {
                        cfg.servers = parsed.servers;
                    }
                }
                TipWrite::PublishFresh => {
                    let outer = Tip::build_outer_dek_tip_with_signer(
                        &self.signer,
                        &eph_keys,
                        &cfg.d_tag,
                        &cfg.dek_hex,
                        &servers,
                        now_unix_secs(),
                    )
                    .await
                    .map_err(|e| RuntimeError::Invalid(e.to_string()))?;
                    self.relays
                        .publish(&relays, outer, std::time::Duration::from_secs(6))
                        .await
                        .map_err(|e| {
                            RuntimeError::Invalid(format!(
                                "no relay took the sync key, so sync stays off ({e})"
                            ))
                        })?;
                }
                TipWrite::RefuseUnreadable => {
                    return Err(RuntimeError::Invalid(UNREADABLE_PAIRING_TIP.into()));
                }
                TipWrite::RefuseUnreached => {
                    return Err(RuntimeError::Invalid(
                        "no relay answered, so sync stays off: it is turned on only once this device can see what is already there".into(),
                    ));
                }
            }
        }
        {
            self.store.locked().save_md_config(&cfg)?;
        }
        if real {
            let _ = Box::pin(self.sync_multi_device_parts()).await;
        }
        let _ = self.events_tx.send(RuntimeEvent::SettingsChanged);
        Ok(conn)
    }

    pub async fn pair_multi_device(&self, raw_input: &str) -> Result<(), RuntimeError> {
        let conn_str = match links::parse(raw_input).link {
            Some(links::CordnLink::Connection {
                connection_string, ..
            }) => connection_string,
            _ => crate::md::bare_connection_string(raw_input).to_string(),
        };
        let payload = decode_connection_string(&conn_str).map_err(RuntimeError::Invalid)?;
        let query_relays = self.effective_tip_relays(&payload.naddr.relays);
        let (outer_opt, _) = self
            .relays
            .query_replaceable_with_answered(
                &query_relays,
                &payload.naddr.pubkey_hex,
                TIP_OUTER_KIND,
                &payload.naddr.identifier,
                std::time::Duration::from_secs(6),
            )
            .await
            .map_err(RuntimeError::Coordinator)?;
        let outer = outer_opt.ok_or_else(|| {
            RuntimeError::Invalid("No Multi-Device tip found on relays for that link code".into())
        })?;
        let parsed = Tip::open_with_signer(&outer, &self.signer)
            .await
            .ok_or_else(|| RuntimeError::Invalid(UNREADABLE_PAIRING_TIP.into()))?;
        // The key of the code this device had is kept to delete what it
        // uploaded with it (12), as when it makes a new code itself.
        let mut before = self.md_config()?;
        before.retire_current(&payload.ephemeral_private_key_hex);
        let cfg = StoredMdConfig {
            enabled: true,
            dev_mode: before.dev_mode,
            account: before.account.clone(),
            owner_sealed: parsed.dek_private_key_hex.is_none(),
            dek_hex: parsed.dek_private_key_hex.unwrap_or_default(),
            eph_hex: payload.ephemeral_private_key_hex,
            d_tag: payload.naddr.identifier,
            relays: query_relays,
            servers: parsed.servers,
            connection_string: Some(conn_str),
            last_synced_at: Some(now_unix_secs()),
            retired: before.retired,
        };
        {
            let store = self.store.locked();
            store.save_md_config(&cfg)?;
            store.set_md_sync_stopped(None)?;
        }
        let _ = Box::pin(self.sync_multi_device_parts()).await;
        let _ = self.events_tx.send(RuntimeEvent::SettingsChanged);
        Ok(())
    }

    /// What a companion document held under the salt its keys were derived
    /// with up to 0.0.7, for a pairing none of whose devices has written
    /// under the present one yet. It is read and merged; nothing is written
    /// under that salt again.
    async fn doc_under_earlier_salt(
        &self,
        dek_hex: &str,
        salt: &str,
        kind: u16,
        relays: &[String],
    ) -> Option<String> {
        let keys = TipDocKeys::derive(dek_hex, salt)?;
        let (found, _) = self
            .relays
            .query_replaceable_with_answered(
                relays,
                keys.author_pubkey_hex(),
                kind,
                &keys.d_tag,
                std::time::Duration::from_secs(6),
            )
            .await
            .ok()?;
        keys.open(&found?.content).ok()
    }

    /// Syncs `FolderDoc` categories with this account's paired devices (`kind: 30078`, `salt: hushroom/folders/v1`).
    pub async fn sync_folders(&self) -> Result<bool, RuntimeError> {
        let mut cfg = self.md_config()?;
        if !cfg.enabled {
            return Ok(false);
        }
        if cfg.dek_hex.is_empty()
            && !cfg.owner_sealed
            && let Some(conn) = cfg.connection_string.clone()
            && self.pair_multi_device(&conn).await.is_ok()
        {
            cfg = self.md_config()?;
        }
        if cfg.dek_hex.is_empty() {
            return Ok(false);
        }
        if !self.md_live(&cfg) {
            return Ok(false);
        }
        let keys = TipDocKeys::derive(&cfg.dek_hex, FOLDER_SALT)
            .ok_or_else(|| RuntimeError::Invalid("Invalid Multi-Device folder sync DEK".into()))?;
        let relays = self.effective_tip_relays(&cfg.relays);
        let (existing, answered) = self
            .relays
            .query_replaceable_with_answered(
                &relays,
                keys.author_pubkey_hex(),
                FOLDER_EVENT_KIND,
                &keys.d_tag,
                std::time::Duration::from_secs(6),
            )
            .await
            .map_err(RuntimeError::Coordinator)?;
        if answered == 0 && existing.is_none() {
            return Ok(false);
        }

        let remote_raw = match &existing {
            Some(ev) => match keys.open(&ev.content) {
                Ok(raw) => Some(raw),
                Err(e) => {
                    tracing::warn!(%e, "skipping folder sync: unreadable remote folder copy");
                    return Ok(false);
                }
            },
            None => None,
        };
        let earlier_raw = if existing.is_none() {
            self.doc_under_earlier_salt(
                &cfg.dek_hex,
                FOLDER_SALT_BEFORE,
                FOLDER_EVENT_KIND,
                &relays,
            )
            .await
        } else {
            None
        };
        let remote_doc = remote_raw
            .as_deref()
            .or(earlier_raw.as_deref())
            .map(FolderDoc::decode)
            .unwrap_or_default();
        let local_doc = self.store_folders()?;
        let now_s = now_unix_secs();
        let merged = FolderDoc::merge(&remote_doc, &local_doc).prune(now_s);
        let wanted = merged.encode();
        let changed_locally = merged != local_doc;
        if changed_locally {
            self.save_folders(&merged)?;
        }

        if remote_raw.as_deref() != Some(wanted.as_str())
            && !(existing.is_none() && merged.folders.is_empty() && merged.chats.is_empty())
        {
            let at = now_s.max(existing.map(|e| e.created_at + 1).unwrap_or(0));
            let ev = keys
                .build_event(at, FOLDER_EVENT_KIND, &wanted)
                .map_err(|e| RuntimeError::Invalid(e.to_string()))?;
            let _ = self
                .relays
                .publish(&relays, ev, std::time::Duration::from_secs(6))
                .await;
        }
        cfg.last_synced_at = Some(now_s);
        let _ = self.store.locked().save_md_config(&cfg);
        if changed_locally {
            let _ = self.events_tx.send(RuntimeEvent::SettingsChanged);
        }
        Ok(changed_locally)
    }

    /// Syncs per-chat `last_read_cursor` with this account's paired devices (`kind: 30078`, `salt: hushroom/read/v1`).
    pub async fn sync_read_marks(&self) -> Result<bool, RuntimeError> {
        let mut cfg = self.md_config()?;
        if !cfg.enabled || cfg.dek_hex.is_empty() {
            return Ok(false);
        }
        if !self.md_live(&cfg) {
            return Ok(false);
        }
        let keys = TipDocKeys::derive(&cfg.dek_hex, READ_SALT).ok_or_else(|| {
            RuntimeError::Invalid("Invalid Multi-Device read-mark sync DEK".into())
        })?;
        let relays = self.effective_tip_relays(&cfg.relays);
        let (existing, answered) = self
            .relays
            .query_replaceable_with_answered(
                &relays,
                keys.author_pubkey_hex(),
                READ_EVENT_KIND,
                &keys.d_tag,
                std::time::Duration::from_secs(6),
            )
            .await
            .map_err(RuntimeError::Coordinator)?;
        if answered == 0 && existing.is_none() {
            return Ok(false);
        }

        let remote_raw = match &existing {
            Some(ev) => match keys.open(&ev.content) {
                Ok(raw) => Some(raw),
                Err(e) => {
                    tracing::warn!(%e, "skipping read-mark sync: unreadable remote copy");
                    return Ok(false);
                }
            },
            None => None,
        };
        let earlier_raw = if existing.is_none() {
            self.doc_under_earlier_salt(&cfg.dek_hex, READ_SALT_BEFORE, READ_EVENT_KIND, &relays)
                .await
        } else {
            None
        };
        let remote_doc = remote_raw
            .as_deref()
            .or(earlier_raw.as_deref())
            .map(read_marks::decode)
            .unwrap_or_default();

        let (changed_gids, rows) = {
            let store = self.store.locked();
            let before = store.read_mark_rows()?;
            let changed = if read_marks::ahead(&remote_doc, &before) {
                store.raise_read_marks(&remote_doc, self.signer.pubkey_hex())?
            } else {
                Vec::new()
            };
            let rows = if changed.is_empty() {
                before
            } else {
                store.read_mark_rows()?
            };
            (changed, rows)
        };
        for gid in &changed_gids {
            let _ = self
                .events_tx
                .send(RuntimeEvent::GroupUpdated { gid: gid.clone() });
        }

        let outgoing = read_marks::outgoing(&rows, &remote_doc, now_unix_millis());
        let wanted = read_marks::encode(&outgoing);
        let should_publish = if existing.is_none() && outgoing.marks.is_empty() {
            false
        } else {
            !read_marks::covers(&remote_doc, &rows)
                || remote_raw.as_deref() != Some(wanted.as_str())
        };
        if should_publish {
            let at = now_unix_secs().max(existing.map(|e| e.created_at + 1).unwrap_or(0));
            let ev = keys
                .build_event(at, READ_EVENT_KIND, &wanted)
                .map_err(|e| RuntimeError::Invalid(e.to_string()))?;
            let _ = self
                .relays
                .publish(&relays, ev, std::time::Duration::from_secs(6))
                .await;
        }
        cfg.last_synced_at = Some(now_unix_secs());
        let _ = self.store.locked().save_md_config(&cfg);
        Ok(!changed_gids.is_empty())
    }

    pub async fn sync_multi_device_all(&self) -> Result<(), RuntimeError> {
        self.sync_multi_device_parts().await?;
        // Last, as nothing waits on it: what this device uploaded and
        // nothing needs any more (12).
        if let Err(e) = self.clean_up_documents().await {
            tracing::debug!(%e, "old documents not deleted");
        }
        // Sync found stopped a while ago, not yet shown over the chat: the
        // app reads it again, as nothing else changed to make it.
        if self.md_sync_stopped_unshown().ok().flatten().is_some() {
            let _ = self.events_tx.send(RuntimeEvent::SettingsChanged);
        }
        Ok(())
    }

    /// [`Self::sync_multi_device_all`] but for deleting old documents,
    /// which can take a while and which turning sync on and pairing do not
    /// wait for.
    async fn sync_multi_device_parts(&self) -> Result<(), RuntimeError> {
        // Taking the tip in is part of publishing, which sends only what
        // this device has that the tip does not.
        match self.publish_multi_device().await {
            Ok(TipPublish {
                deferred: Some(why),
                ..
            }) => tracing::debug!(%why, "multi-device publish waits"),
            Ok(_) => {}
            Err(e) => tracing::warn!(%e, "the multi-device tip was not taken in or published"),
        }
        // A group held at a message it cannot open has the tip read for it
        // here too, should its rescue have been missed (10.6).
        let held = self.store.locked().md_held_groups().unwrap_or_default();
        if !held.is_empty()
            && let Err(e) = self.reconcile_tip().await
        {
            tracing::debug!(%e, "tip not read for held groups");
        }
        let _ = self.sync_folders().await;
        let _ = self.sync_read_marks().await;
        Ok(())
    }

    /// Background live Multi-Device follow subscription (`kind: 30078` for folders + read markers).
    /// Asks the publisher to send what this device has for its other
    /// devices. It does so in the background; nothing waits on it.
    pub(super) fn wake_md_publisher(&self) {
        self.md_wake.notify_one();
    }

    /// Publishes for the other devices of the account whenever woken (Cordn
    /// multi-device 10.5). What could not go out then goes out with the
    /// multi-device sync the app runs every 45 seconds. Ends with the
    /// runtime.
    fn start_md_publisher(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        let wake = self.md_wake.clone();
        tokio::spawn(async move {
            loop {
                let woken =
                    tokio::time::timeout(std::time::Duration::from_secs(300), wake.notified())
                        .await
                        .is_ok();
                let Some(rt) = weak.upgrade() else { return };
                if !woken {
                    continue;
                }
                match rt.publish_multi_device().await {
                    Ok(TipPublish {
                        deferred: Some(why),
                        ..
                    }) => tracing::debug!(%why, "multi-device publish waits"),
                    Ok(_) => {}
                    Err(e) => tracing::warn!(%e, "multi-device publish failed"),
                }
            }
        });
    }

    /// Follows the tip, so that what another device publishes is taken in
    /// as it comes rather than at the next periodic sync: a group made,
    /// moved on or left elsewhere shows here within seconds. The periodic
    /// sync stays, for a tip published while no relay was connected.
    fn start_md_tip_watch(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        let mut events = self.subscribe();
        let rescue = self.md_rescue.clone();
        tokio::spawn(async move {
            loop {
                let Some(rt) = weak.upgrade() else { return };
                let cfg = rt.md_config().unwrap_or_default();
                let author = NostrKeys::parse_secret(&cfg.eph_hex)
                    .ok()
                    .map(|k| k.public_key_hex().to_string());
                let peers = match &author {
                    Some(_) if cfg.enabled && !cfg.d_tag.is_empty() => {
                        let relays = rt.effective_tip_relays(&cfg.relays);
                        rt.relays.peers_for(&relays).await
                    }
                    _ => Vec::new(),
                };
                drop(rt);
                let watched = (
                    cfg.enabled,
                    cfg.eph_hex.clone(),
                    cfg.d_tag.clone(),
                    cfg.relays.clone(),
                );
                let (tx, mut rx) =
                    tokio::sync::mpsc::unbounded_channel::<crate::nostr::event::NostrEvent>();
                let mut subs = Vec::with_capacity(peers.len());
                if let Some(author) = author.filter(|_| !peers.is_empty()) {
                    let mut filter = Filter {
                        kinds: Some(vec![TIP_OUTER_KIND]),
                        authors: Some(vec![author]),
                        since: Some(now_unix_secs().saturating_sub(30)),
                        ..Default::default()
                    };
                    filter.tags.insert('d', vec![cfg.d_tag.clone()]);
                    for peer in peers {
                        let mut sub = peer.subscribe(vec![filter.clone()]);
                        let tx = tx.clone();
                        subs.push(tokio::spawn(async move {
                            while let Some(item) = sub.recv().await {
                                if let SubscriptionItem::Event(ev) = item
                                    && ev.verify().is_ok()
                                    && tx.send(ev).is_err()
                                {
                                    break;
                                }
                            }
                        }));
                    }
                }
                drop(tx);
                let mut seen = HashSet::new();
                // Without a subscription, settings changing (sync turned on,
                // a pairing) is what starts one; so is a minute passing.
                let retry = tokio::time::sleep(std::time::Duration::from_secs(60));
                tokio::pin!(retry);
                let ended = loop {
                    tokio::select! {
                        got = rx.recv(), if !subs.is_empty() => match got {
                            Some(ev) => {
                                if !seen.insert(ev.id.clone()) {
                                    continue;
                                }
                                let Some(rt) = weak.upgrade() else { break true };
                                match rt.reconcile_tip().await {
                                    Ok(r) if !r.unresolved.is_empty() => {
                                        tracing::debug!(groups = r.unresolved.len(), "multi-device tip read in part")
                                    }
                                    Ok(_) => {}
                                    Err(e) => tracing::warn!(%e, "multi-device tip not taken in"),
                                }
                            }
                            None => {
                                // Every relay closed the subscription.
                                tokio::time::sleep(std::time::Duration::from_secs(10)).await;
                                break false;
                            }
                        },
                        _ = &mut retry, if subs.is_empty() => break false,
                        // A group stopped at a message it could not open:
                        // the tip now, after a moment to gather a run of them.
                        _ = rescue.notified() => {
                            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                            let Some(rt) = weak.upgrade() else { break true };
                            if let Err(e) = rt.reconcile_tip().await {
                                tracing::debug!(%e, "tip not read for a held group");
                            }
                        }
                        ev = events.recv() => match ev {
                            Ok(RuntimeEvent::SettingsChanged)
                            | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                                let Some(rt) = weak.upgrade() else { break true };
                                let now = rt.md_config().unwrap_or_default();
                                if (now.enabled, now.eph_hex, now.d_tag, now.relays) != watched {
                                    break false;
                                }
                            }
                            Err(tokio::sync::broadcast::error::RecvError::Closed) => break true,
                            _ => {}
                        },
                    }
                };
                for h in subs {
                    h.abort();
                }
                if ended {
                    return;
                }
            }
        });
    }

    pub fn start_multi_device_follow(self: &Arc<Self>) -> tokio::task::JoinHandle<()> {
        self.start_md_publisher();
        self.start_md_tip_watch();
        self.start_md_repairer();
        let rt = self.clone();
        tokio::spawn(async move {
            let mut rt_events = rt.subscribe();
            loop {
                if !matches!(rt.transport_override, TransportOverride::RealRelays) {
                    return;
                }
                let cfg = rt.md_config().unwrap_or_default();
                if !cfg.enabled || cfg.dek_hex.is_empty() {
                    let mut deadline =
                        std::pin::pin!(tokio::time::sleep(std::time::Duration::from_secs(15)));
                    loop {
                        tokio::select! {
                            _ = &mut deadline => break,
                            ev = rt_events.recv() => match ev {
                                Ok(RuntimeEvent::SettingsChanged)
                                | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => break,
                                Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                                _ => continue,
                            }
                        }
                    }
                    continue;
                }

                let Some(folder_keys) = TipDocKeys::derive(&cfg.dek_hex, FOLDER_SALT) else {
                    tokio::time::sleep(std::time::Duration::from_secs(15)).await;
                    continue;
                };
                let Some(read_keys) = TipDocKeys::derive(&cfg.dek_hex, READ_SALT) else {
                    tokio::time::sleep(std::time::Duration::from_secs(15)).await;
                    continue;
                };
                let relays = rt.effective_tip_relays(&cfg.relays);
                let mut filter = Filter {
                    kinds: Some(vec![FOLDER_EVENT_KIND]),
                    authors: Some(vec![
                        folder_keys.author_pubkey_hex().to_string(),
                        read_keys.author_pubkey_hex().to_string(),
                    ]),
                    since: Some(now_unix_secs().saturating_sub(30)),
                    ..Default::default()
                };
                filter.tags.insert(
                    'd',
                    vec![folder_keys.d_tag.clone(), read_keys.d_tag.clone()],
                );

                let peers = rt.relays.peers_for(&relays).await;
                if peers.is_empty() {
                    tokio::time::sleep(std::time::Duration::from_secs(10)).await;
                    continue;
                }
                let (ev_tx, mut ev_rx) = tokio::sync::mpsc::unbounded_channel();
                let mut sub_tasks = Vec::with_capacity(peers.len());
                for peer in peers {
                    let mut sub = peer.subscribe(vec![filter.clone()]);
                    let tx = ev_tx.clone();
                    sub_tasks.push(tokio::spawn(async move {
                        while let Some(item) = sub.recv().await {
                            if let SubscriptionItem::Event(ev) = item
                                && ev.verify().is_ok()
                                && tx.send(ev).is_err()
                            {
                                break;
                            }
                        }
                    }));
                }
                drop(ev_tx);

                let _ = rt.sync_multi_device_all().await;
                let mut seen = HashSet::new();
                let mut poll_tick = tokio::time::interval(std::time::Duration::from_secs(90));
                poll_tick.tick().await;
                loop {
                    tokio::select! {
                        maybe_ev = ev_rx.recv() => {
                            let Some(ev) = maybe_ev else { break; };
                            if !seen.insert(ev.id.clone()) {
                                continue;
                            }
                            if ev.pubkey == folder_keys.author_pubkey_hex() && ev.d_tag() == folder_keys.d_tag {
                                if let Ok(raw) = folder_keys.open(&ev.content) {
                                    let remote = FolderDoc::decode(&raw);
                                    let changed = {
                                        let store = rt.store.locked();
                                        let local = store.load_folders().unwrap_or_default();
                                        let merged = FolderDoc::merge(&remote, &local).prune(now_unix_secs());
                                        let changed = merged != local;
                                        if changed {
                                            let _ = store.save_folders(&merged);
                                        }
                                        changed
                                    };
                                    if changed {
                                        let _ = rt.events_tx.send(RuntimeEvent::SettingsChanged);
                                    }
                                }
                            } else if ev.pubkey == read_keys.author_pubkey_hex() && ev.d_tag() == read_keys.d_tag
                                && let Ok(raw) = read_keys.open(&ev.content) {
                                    let doc = read_marks::decode(&raw);
                                    let changed_gids = rt
                                        .store
                                        .locked()
                                        .raise_read_marks(&doc, rt.signer.pubkey_hex())
                                        .unwrap_or_default();
                                    for gid in changed_gids {
                                        let _ = rt.events_tx.send(RuntimeEvent::GroupUpdated { gid });
                                    }
                                }
                        }
                        ev = rt_events.recv() => match ev {
                            Ok(RuntimeEvent::SettingsChanged)
                            | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                                let new_cfg = rt.md_config().unwrap_or_default();
                                if !new_cfg.enabled || new_cfg.dek_hex != cfg.dek_hex {
                                    break;
                                }
                            }
                            Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                                for h in sub_tasks { h.abort(); }
                                return;
                            }
                            _ => {}
                        },
                        _ = poll_tick.tick() => {
                            let _ = rt.sync_multi_device_all().await;
                        }
                    }
                }
                for h in sub_tasks {
                    h.abort();
                }
            }
        })
    }

    pub fn mark_group_read(&self, gid: &str) -> Result<(), RuntimeError> {
        let store = self.store.locked();
        store.mark_group_read(gid)?;
        Ok(())
    }

    pub fn mark_group_read_through(&self, gid: &str, event_id: &str) -> Result<bool, RuntimeError> {
        let store = self.store.locked();
        let Some(row) = store.message(gid, event_id)? else {
            return Ok(false);
        };
        Ok(store.advance_read_mark(gid, row.cursor, self.signer.pubkey_hex())?)
    }
}
