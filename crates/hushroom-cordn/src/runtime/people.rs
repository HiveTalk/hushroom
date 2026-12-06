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
        // Through connections with no signer. Besides the relays set here,
        // this asks relays named in a link and, when chasing, relays the
        // people looked up list as theirs: none of them is owed this
        // account's key, which the signing pool gives any relay that asks.
        let (rows, _) = profiles::fetch_profiles(&self.lookups, pubkeys, &relay_urls, chase).await;
        let updated_pks = self.cache_profile_rows(rows)?;
        if !updated_pks.is_empty() {
            let _ = self
                .events_tx
                .send(RuntimeEvent::ProfilesUpdated(updated_pks.clone()));
        }
        Ok(updated_pks)
    }

    pub(super) fn cache_profile_rows(
        &self,
        rows: Vec<ProfileRow>,
    ) -> Result<Vec<String>, RuntimeError> {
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

    /// What `target` refers to, if it has been found. If it has not been
    /// looked for lately it is looked for now, and `gid`'s timeline is said
    /// to have changed once it is found.
    ///
    /// The look goes through connections that have no signer, to the relays
    /// this account asks about people and then to a few the reference names:
    /// see [`references`].
    pub fn referenced_or_fetch(self: &Arc<Self>, gid: &str, target: &Target) -> Option<Referenced> {
        let key = target.key();
        match self.referenced.lock().unwrap().get(&key) {
            Some(Looked::Found(found)) => return Some(found.clone()),
            Some(Looked::NotFound { at_ms })
                if now_unix_millis().saturating_sub(*at_ms) < NOT_FOUND_FOR_MS =>
            {
                return None;
            }
            _ => {}
        }
        if !matches!(self.transport_override, TransportOverride::RealRelays) {
            return None;
        }
        if !self.looking.lock().unwrap().insert(key.clone()) {
            return None;
        }
        let rt = self.clone();
        let gid = gid.to_string();
        let target = target.clone();
        tokio::spawn(async move {
            let known = rt.store_discovery_relays().unwrap_or_default();
            let found = match rt.looks.acquire().await {
                Ok(_slot) => references::fetch(&rt.lookups, &target, &known).await,
                Err(_) => None,
            };
            rt.keep_referenced(key.clone(), found.clone());
            rt.looking.lock().unwrap().remove(&key);
            let Some(found) = found else {
                return;
            };
            let author_unknown = rt
                .store
                .lock()
                .unwrap()
                .profile(&found.author_pubkey)
                .ok()
                .flatten()
                .is_none();
            if author_unknown {
                // By the same connections, and from the known relays alone.
                let (rows, _) =
                    profiles::fetch_profiles(&rt.lookups, &[found.author_pubkey], &known, false)
                        .await;
                let _ = rt.cache_profile_rows(rows);
            }
            let _ = rt.events_tx.send(RuntimeEvent::TimelineUpdated { gid });
        });
        None
    }

    fn keep_referenced(&self, key: String, found: Option<Referenced>) {
        let mut kept = self.referenced.lock().unwrap();
        if kept.len() >= REFERENCES_KEPT && !kept.contains_key(&key) {
            kept.clear();
        }
        kept.insert(
            key,
            match found {
                Some(found) => Looked::Found(found),
                None => Looked::NotFound {
                    at_ms: now_unix_millis(),
                },
            },
        );
    }
}
