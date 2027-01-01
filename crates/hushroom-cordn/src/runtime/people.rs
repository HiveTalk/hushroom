//! Nostr profiles: the account's own, other people's, searching for them, and
//! previews of the notes messages link to.

use super::*;
use crate::nostr::event::NostrEvent;

impl AccountRuntime {
    pub async fn publish_profile(&self, details: &ProfileDetails) -> Result<(), RuntimeError> {
        let content_json = json!({
            "name": details.name,
            "display_name": details.display_name,
            "picture": details.picture,
            "about": details.about,
            "nip05": details.nip05,
            "banner": details.banner,
            "lud16": details.lud16,
        })
        .to_string();
        let ev = self
            .signer
            .sign_event_now(0, Vec::new(), &content_json)
            .await
            .map_err(|e| RuntimeError::Key(e.to_string()))?;
        let mut relay_urls = self.store_discovery_relays()?;
        if let Ok(coordinators) = self.store_coordinators() {
            for c in coordinators {
                for r in c.relays {
                    if !relay_urls.contains(&r) {
                        relay_urls.push(r);
                    }
                }
            }
        }
        let _ = self
            .relays
            .publish(&relay_urls, ev, std::time::Duration::from_secs(5))
            .await;
        let own_pk = self.signer.pubkey_hex().to_string();
        {
            let store = self.store.locked();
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
        let store = self.store.locked();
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

    /// The account's own newest NIP-65 relay list (`kind: 10002`) on the
    /// discovery relays, and how many of them answered.
    async fn own_relay_list(&self) -> Result<(Option<NostrEvent>, usize), RuntimeError> {
        let own_pk = self.signer.pubkey_hex().to_string();
        let mut relay_urls = self.store_discovery_relays()?;
        if let Ok(coordinators) = self.store_coordinators() {
            for c in coordinators {
                for r in c.relays {
                    if !relay_urls.contains(&r) {
                        relay_urls.push(r);
                    }
                }
            }
        }
        let filter = Filter {
            kinds: Some(vec![10002]),
            authors: Some(vec![own_pk]),
            limit: Some(1),
            ..Default::default()
        };
        let res = crate::nostr::relay::query_relays(
            &self.lookups,
            &relay_urls,
            filter,
            std::time::Duration::from_secs(5),
            Some(std::time::Duration::from_millis(500)),
        )
        .await;
        let latest = res.events.into_iter().max_by_key(|e| e.created_at);
        Ok((latest, res.answered))
    }

    /// Adds the relays of the account's own NIP-65 relay list (`kind: 10002`)
    /// to the discovery relays. Nothing is removed, and the search relays and
    /// Blossom servers are left as they are.
    pub async fn fetch_nip65_relays(&self) -> Result<Nip65Sync, RuntimeError> {
        let (latest, answered) = self.own_relay_list().await?;
        if answered == 0 {
            return Err(RuntimeError::Invalid("no discovery relay answered".into()));
        }
        let Some(latest) = latest else {
            return Ok(Nip65Sync::default());
        };
        let row = profiles::parse_relay_list(
            &latest.pubkey,
            &latest.tags,
            latest.created_at,
            now_unix_millis(),
        );
        let mut listed = row.write;
        for r in row.read {
            if !listed.contains(&r) {
                listed.push(r);
            }
        }
        let current = self.store_discovery_relays()?;
        let (merged, added) = merge_relay_urls(&current, &listed);
        if added > 0 {
            self.store.locked().set_discovery_relays(&merged)?;
            let _ = self.events_tx.send(RuntimeEvent::SettingsChanged);
        }
        Ok(Nip65Sync {
            found: true,
            listed: listed.len(),
            added,
        })
    }

    /// Adds the discovery relays to the account's NIP-65 relay list
    /// (`kind: 10002`) and publishes it. A relay list is replaceable, so the
    /// list already published is read first and kept whole, markers and all;
    /// when no relay answers that read, nothing is published, so a list
    /// that couldn't be seen is never replaced.
    pub async fn publish_nip65_relays(&self) -> Result<Nip65Publish, RuntimeError> {
        let relays = self.store_discovery_relays()?;
        if relays.is_empty() {
            return Err(RuntimeError::Invalid(
                "there are no discovery relays".into(),
            ));
        }
        let (latest, answered) = self.own_relay_list().await?;
        if answered == 0 {
            return Err(RuntimeError::Invalid(
                "no discovery relay answered, so the relay list already published couldn't be \
                 read and wasn't replaced"
                    .into(),
            ));
        }
        let existing = latest.as_ref().map(|e| e.tags.as_slice()).unwrap_or(&[]);
        let (tags, added) = merge_relay_list_tags(existing, &relays);
        if added == 0 {
            return Ok(Nip65Publish { added: 0 });
        }
        // Where the list goes: the discovery relays, and the relays the list
        // itself says the account writes to.
        let mut targets = relays.clone();
        if let Some(latest) = &latest {
            let row = profiles::parse_relay_list(
                &latest.pubkey,
                &latest.tags,
                latest.created_at,
                now_unix_millis(),
            );
            targets = merge_relay_urls(&targets, &row.write).0;
        }
        let ev = self
            .signer
            .sign_event_now(10002, tags, "")
            .await
            .map_err(|e| RuntimeError::Key(e.to_string()))?;
        let ok = self
            .relays
            .publish(&targets, ev, std::time::Duration::from_secs(5))
            .await
            .map_err(RuntimeError::Invalid)?;
        if !ok.accepted {
            return Err(RuntimeError::Invalid(format!(
                "no relay accepted the relay list: {}",
                ok.message
            )));
        }
        Ok(Nip65Publish { added })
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
        let store = self.store.locked();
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
        match self.referenced.locked().get(&key) {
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
        if !self.looking.locked().insert(key.clone()) {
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
            rt.looking.locked().remove(&key);
            let Some(found) = found else {
                return;
            };
            let author_unknown = rt
                .store
                .locked()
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
        let mut kept = self.referenced.locked();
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

/// What [`AccountRuntime::fetch_nip65_relays`] found.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Nip65Sync {
    /// Whether the account has a relay list published.
    pub found: bool,
    /// How many relays it lists.
    pub listed: usize,
    /// How many of them were new to the discovery relays.
    pub added: usize,
}

/// What [`AccountRuntime::publish_nip65_relays`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Nip65Publish {
    /// How many discovery relays the published list gained; none means the
    /// list already had them all and nothing was published.
    pub added: usize,
}

/// `current` with the relays of `found` it lacks after it, compared as
/// normalized addresses; and how many were added.
pub(crate) fn merge_relay_urls(current: &[String], found: &[String]) -> (Vec<String>, usize) {
    let mut merged = normalize_relays(current);
    let mut added = 0;
    for url in found
        .iter()
        .filter_map(|r| crate::nostr::relay::normalize_relay_url(r))
    {
        if !merged.contains(&url) {
            merged.push(url);
            added += 1;
        }
    }
    (merged, added)
}

/// A relay list's tags with an `r` tag, for reading and writing, for each of
/// `relays` it doesn't name yet; every tag it had stays as it was. Also how
/// many were added.
pub(crate) fn merge_relay_list_tags(
    existing: &[Vec<String>],
    relays: &[String],
) -> (Vec<Vec<String>>, usize) {
    let mut tags = existing.to_vec();
    let mut named: HashSet<String> = existing
        .iter()
        .filter(|t| t.len() >= 2 && t[0] == "r")
        .filter_map(|t| crate::nostr::relay::normalize_relay_url(&t[1]))
        .collect();
    let mut added = 0;
    for url in relays
        .iter()
        .filter_map(|r| crate::nostr::relay::normalize_relay_url(r))
    {
        if named.insert(url.clone()) {
            tags.push(vec!["r".to_string(), url]);
            added += 1;
        }
    }
    (tags, added)
}

#[cfg(test)]
mod nip65_tests {
    use super::*;

    fn v(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn merging_relays_adds_only_new_addresses() {
        let (merged, added) = merge_relay_urls(
            &v(&["wss://a.example", "wss://b.example/"]),
            &v(&[
                "wss://b.example",
                "wss://c.example/",
                "https://not-a-relay",
                "wss://a.example",
            ]),
        );
        assert_eq!(
            merged,
            v(&["wss://a.example", "wss://b.example", "wss://c.example"])
        );
        assert_eq!(added, 1);
    }

    #[test]
    fn publishing_keeps_the_published_list_and_its_markers() {
        let existing = vec![
            v(&["r", "wss://inbox.example", "read"]),
            v(&["r", "wss://outbox.example/", "write"]),
            v(&["r", "wss://both.example"]),
        ];
        let (tags, added) = merge_relay_list_tags(
            &existing,
            &v(&["wss://outbox.example", "wss://index.example"]),
        );
        assert_eq!(added, 1);
        assert_eq!(&tags[..3], &existing[..]);
        assert_eq!(tags[3], v(&["r", "wss://index.example"]));
    }

    #[test]
    fn publishing_a_list_that_has_every_relay_adds_nothing() {
        let existing = vec![v(&["r", "wss://a.example", "write"])];
        let (tags, added) = merge_relay_list_tags(&existing, &v(&["wss://a.example/"]));
        assert_eq!(added, 0);
        assert_eq!(tags, existing);
    }
}
