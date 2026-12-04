//! Nostr profiles: the account's own, other people's, searching for them, and
//! previews of the notes messages link to.

use super::*;

impl AccountRuntime {
    pub async fn publish_profile(&self, details: &ProfileDetails) -> Result<(), RuntimeError> {
        let content_json = json!({
            "name": details.name,
            "display_name": details.display_name,
            "picture": details.picture,
            "about": details.about,
            "nip05": details.nip05,
            "lud16": details.lud16,
        })
        .to_string();
        let ev = self
            .signer
            .sign_event_now(0, Vec::new(), &content_json)
            .await
            .map_err(|e| RuntimeError::Key(e.to_string()))?;
        let relay_urls = self.store_discovery_relays()?;
        let _ = self
            .relays
            .publish(&relay_urls, ev, std::time::Duration::from_secs(5))
            .await;
        let own_pk = self.signer.pubkey_hex().to_string();
        {
            let store = self.store.lock().unwrap();
            store.upsert_profile(&own_pk, details, now_unix_secs())?;
        }
        let _ = self
            .events_tx
            .send(RuntimeEvent::ProfilesUpdated(vec![own_pk]));
        Ok(())
    }

    pub async fn fetch_profiles(&self, pubkeys: &[String]) -> Result<Vec<String>, RuntimeError> {
        self.fetch_profiles_with_hints(pubkeys, &[]).await
    }

    pub async fn fetch_profiles_with_hints(
        &self,
        pubkeys: &[String],
        extra_relays: &[String],
    ) -> Result<Vec<String>, RuntimeError> {
        if pubkeys.is_empty() {
            return Ok(Vec::new());
        }
        let mut relay_urls = self.store_discovery_relays()?;
        for r in normalize_relays(extra_relays) {
            if !relay_urls.contains(&r) {
                relay_urls.push(r);
            }
        }
        let chase = !matches!(self.transport_override, TransportOverride::Fixed(_));
        let (rows, _) = profiles::fetch_profiles(&self.relays, pubkeys, &relay_urls, chase).await;
        let updated_pks = self.cache_profile_rows(rows)?;
        if !updated_pks.is_empty() {
            let _ = self
                .events_tx
                .send(RuntimeEvent::ProfilesUpdated(updated_pks.clone()));
        }
        Ok(updated_pks)
    }

    pub(super) fn cache_profile_rows(&self, rows: Vec<ProfileRow>) -> Result<Vec<String>, RuntimeError> {
        let mut updated_pks = Vec::new();
        if rows.is_empty() {
            return Ok(updated_pks);
        }
        let store = self.store.lock().unwrap();
        for row in rows {
            if row.raw_json.is_some()
                || row.name.is_some()
                || row.display_name.is_some()
                || row.picture.is_some()
            {
                let details = row.details();
                store.upsert_profile(
                    &row.pubkey,
                    &details,
                    row.created_at.unwrap_or(row.fetched_at),
                )?;
                updated_pks.push(row.pubkey);
            }
        }
        Ok(updated_pks)
    }

    pub async fn search_people(&self, query: &str) -> Result<Vec<ProfileRecord>, RuntimeError> {
        let q = query.trim();
        if q.is_empty() {
            return Ok(Vec::new());
        }
        let search_relays = self.store_search_relays()?;
        let rows = profiles::search_profiles_nip50(&self.relays, q, &search_relays, 25).await;
        let updated_pks = self.cache_profile_rows(rows)?;
        if !updated_pks.is_empty() {
            let _ = self
                .events_tx
                .send(RuntimeEvent::ProfilesUpdated(updated_pks.clone()));
        }
        let store = self.store.lock().unwrap();
        let mut found = Vec::new();
        for pk in updated_pks {
            if let Ok(Some(rec)) = store.profile(&pk) {
                found.push(rec);
            }
        }
        Ok(found)
    }

    /// Returns a cached quoted note preview for `ev_ref` or initiates a relay fetch strictly to
    /// `ev_ref.relays` (never querying user/discovery relays for hintless references).
    pub fn note_preview_or_fetch(
        self: &Arc<Self>,
        gid: &str,
        ev_ref: &EventRef,
    ) -> Option<NotePreviewRecord> {
        let id = ev_ref.id_hex.to_ascii_lowercase();
        if let Some(entry) = self.note_cache.lock().unwrap().get(&id).cloned() {
            match entry {
                CachedNote::Hit(rec) => return Some(rec),
                CachedNote::Miss { at_ms }
                    if now_unix_millis().saturating_sub(at_ms) < NOTE_MISS_TTL_MS =>
                {
                    return None;
                }
                CachedNote::Miss { .. } => {}
            }
        }
        let hinted = normalize_relays(&ev_ref.relays);
        if hinted.is_empty() || !matches!(self.transport_override, TransportOverride::RealRelays) {
            return None;
        }
        if !self.note_inflight.lock().unwrap().insert(id.clone()) {
            return None;
        }
        let rt = self.clone();
        let gid = gid.to_string();
        tokio::spawn(async move {
            let fetched = profiles::fetch_note_from_relays(&rt.relays, &id, &hinted).await;
            {
                let mut cache = rt.note_cache.lock().unwrap();
                match &fetched {
                    Some(rec) => {
                        cache.insert(id.clone(), CachedNote::Hit(rec.clone()));
                    }
                    None => {
                        cache.insert(
                            id.clone(),
                            CachedNote::Miss {
                                at_ms: now_unix_millis(),
                            },
                        );
                    }
                }
            }
            rt.note_inflight.lock().unwrap().remove(&id);
            if let Some(rec) = fetched {
                let missing_author = rt
                    .store
                    .lock()
                    .unwrap()
                    .profile(&rec.author_pubkey)
                    .ok()
                    .flatten()
                    .is_none();
                if missing_author {
                    let _ = rt
                        .fetch_profiles_with_hints(&[rec.author_pubkey], &hinted)
                        .await;
                }
                let _ = rt.events_tx.send(RuntimeEvent::TimelineUpdated { gid });
            }
        });
        None
    }
}
