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

    /// Fetches profile metadata for `pubkey_or_npub`.
    ///
    /// First queries major Nostr index relays (`relay.primal.net`, `relay.damus.io`,
    /// `purplepag.es`, `nos.lol`, `search.brainstorm.world`) for cryptographic kind 0 metadata.
    /// If major relays return no profile details, and the profile is new or empty (lacks a
    /// display name in the local store), it falls back to web scraping gateways (`nostr.at`
    /// with `njump.me` fallback) to minimize overhead.
    ///
    /// Updates the local store, sets the petname if a name was found, triggers relay fetching
    /// with any newly discovered relay hints, and broadcasts `RuntimeEvent::ProfilesUpdated`.
    pub async fn fetch_and_apply_web_profile(
        self: &Arc<Self>,
        pubkey_or_npub: &str,
    ) -> Result<WebProfileData, RuntimeError> {
        let (pk, _) = crate::links::parse_user_target(pubkey_or_npub)
            .ok_or_else(|| RuntimeError::Invalid("invalid pubkey or npub".into()))?;
        let npub = crate::nostr::bech32::encode_npub(&pk)
            .ok_or_else(|| RuntimeError::Invalid("failed to encode pubkey to npub".into()))?;

        let is_new_or_empty = {
            let store = self.store.locked();
            match store.profile(&pk) {
                Ok(Some(existing)) => {
                    existing
                        .details
                        .name
                        .as_ref()
                        .is_none_or(|n| n.trim().is_empty())
                        && existing
                            .details
                            .display_name
                            .as_ref()
                            .is_none_or(|d| d.trim().is_empty())
                }
                _ => true,
            }
        };

        let big_relays = vec![
            "wss://relay.primal.net".to_string(),
            "wss://relay.damus.io".to_string(),
            "wss://purplepag.es".to_string(),
            "wss://nos.lol".to_string(),
            "wss://search.brainstorm.world".to_string(),
        ];

        // 1. Query major relays first.
        let _ = self
            .fetch_profiles_with_hints(std::slice::from_ref(&pk), &big_relays)
            .await;

        let mut web_data_res = {
            let store = self.store.locked();
            if let Ok(Some(rec)) = store.profile(&pk)
                && (rec
                    .details
                    .name
                    .as_ref()
                    .is_some_and(|n| !n.trim().is_empty())
                    || rec
                        .details
                        .display_name
                        .as_ref()
                        .is_some_and(|d| !d.trim().is_empty())
                    || rec
                        .details
                        .picture
                        .as_ref()
                        .is_some_and(|p| !p.trim().is_empty()))
            {
                Some(WebProfileData {
                    name: rec.details.name.clone(),
                    display_name: rec.details.display_name.clone(),
                    about: rec.details.about.clone(),
                    picture: rec.details.picture.clone(),
                    relays: Vec::new(),
                })
            } else {
                None
            }
        };

        // 2. If major relays returned no profile data, fall back to web scraping for new/empty profiles.
        if web_data_res.is_none()
            && is_new_or_empty
            && let Ok(scraped) = fetch_web_profile_data(&npub).await
        {
            web_data_res = Some(scraped);
        }

        let web_data = web_data_res.ok_or_else(|| {
            RuntimeError::Invalid(
                "No profile information found on major relays or web gateways".into(),
            )
        })?;

        let now = now_unix_secs();
        {
            let store = self.store.locked();
            let mut details = if let Ok(Some(existing)) = store.profile(&pk) {
                existing.details
            } else {
                ProfileDetails::default()
            };
            if let Some(ref n) = web_data.name {
                details.name = Some(n.clone());
            }
            if let Some(ref d) = web_data.display_name {
                details.display_name = Some(d.clone());
            } else if let Some(ref n) = web_data.name
                && details.display_name.is_none()
            {
                details.display_name = Some(n.clone());
            }
            if let Some(ref pic) = web_data.picture {
                details.picture = Some(pic.clone());
            }
            if let Some(ref abt) = web_data.about {
                details.about = Some(abt.clone());
            }
            store.upsert_profile(&pk, &details, now)?;
        }

        if let Some(name) = web_data.name.as_ref().or(web_data.display_name.as_ref()) {
            let _ = self.set_petname(&pk, Some(name));
        }

        let _ = self
            .events_tx
            .send(RuntimeEvent::ProfilesUpdated(vec![pk.clone()]));

        if !web_data.relays.is_empty() {
            let rt = self.clone();
            let pk_clone = pk.clone();
            let relays = web_data.relays.clone();
            tokio::spawn(async move {
                let _ = rt
                    .fetch_profiles_with_hints(std::slice::from_ref(&pk_clone), &relays)
                    .await;
            });
        }

        Ok(web_data)
    }
}

/// Details and relays extracted from a web profile gateway (`nostr.at` / `njump.me`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WebProfileData {
    pub name: Option<String>,
    pub display_name: Option<String>,
    pub about: Option<String>,
    pub picture: Option<String>,
    pub relays: Vec<String>,
}

/// Fetches web profile data from `https://nostr.at/{npub}` with fallback to
/// `https://njump.me/{npub}`.
pub async fn fetch_web_profile_data(npub: &str) -> Result<WebProfileData, RuntimeError> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .user_agent(
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like \
             Gecko) Chrome/120.0.0.0 Safari/537.36",
        )
        .build()
        .map_err(|e| RuntimeError::Invalid(format!("HTTP client error: {e}")))?;

    let urls = [
        format!("https://nostr.at/{npub}"),
        format!("https://njump.me/{npub}"),
    ];

    let mut last_err = String::new();
    for url in urls {
        match client.get(&url).send().await {
            Ok(resp) if resp.status().is_success() => {
                if let Ok(html) = resp.text().await {
                    let data = parse_web_profile_html(&html, npub);
                    if data.name.is_some() || data.picture.is_some() || data.about.is_some() {
                        return Ok(data);
                    }
                }
            }
            Ok(resp) => {
                last_err = format!("{url} returned status {}", resp.status());
            }
            Err(e) => {
                last_err = format!("{url} request failed: {e}");
            }
        }
    }

    if last_err.is_empty() {
        Err(RuntimeError::Invalid(
            "No profile information found on web gateways".into(),
        ))
    } else {
        Err(RuntimeError::Invalid(last_err))
    }
}

/// Parses OpenGraph tags and relay links from gateway HTML.
pub fn parse_web_profile_html(html: &str, npub: &str) -> WebProfileData {
    let mut data = WebProfileData::default();

    if let Some(title) = extract_meta_content(html, "og:title") {
        let trimmed = title.trim();
        if !trimmed.is_empty()
            && !trimmed.eq_ignore_ascii_case(npub)
            && !trimmed.starts_with("npub1")
            && trimmed != "Nostr"
            && trimmed != "Untitled"
        {
            data.name = Some(trimmed.to_string());
            data.display_name = Some(trimmed.to_string());
        }
    }

    if let Some(image) = extract_meta_content(html, "og:image") {
        let trimmed = image.trim();
        if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            data.picture = Some(trimmed.to_string());
        }
    }

    if let Some(desc) = extract_meta_content(html, "og:description") {
        let trimmed = desc.trim();
        if !trimmed.is_empty() {
            data.about = Some(trimmed.to_string());
        }
    }

    data.relays = extract_relays_from_html(html);
    data
}

fn decode_html_entities(s: &str) -> String {
    s.replace("&quot;", "\"")
        .replace("&#34;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
        .replace("&#x2F;", "/")
        .replace("&#47;", "/")
}

fn extract_meta_content(html: &str, property_or_name: &str) -> Option<String> {
    let prop_lower = property_or_name.to_ascii_lowercase();
    let mut rest = html;
    while let Some(start_idx) = rest.find("<meta") {
        let after_meta = &rest[start_idx..];
        let Some(end_idx) = after_meta.find('>') else {
            break;
        };
        let tag = &after_meta[..end_idx];
        rest = &after_meta[end_idx + 1..];

        let tag_lower = tag.to_ascii_lowercase();
        let matches_prop = tag_lower.contains(&format!("property=\"{prop_lower}\""))
            || tag_lower.contains(&format!("property='{prop_lower}'"))
            || tag_lower.contains(&format!("name=\"{prop_lower}\""))
            || tag_lower.contains(&format!("name='{prop_lower}'"));

        if matches_prop && let Some(content) = extract_attribute_value(tag, "content") {
            return Some(decode_html_entities(&content));
        }
    }
    None
}

fn extract_attribute_value(tag: &str, attr: &str) -> Option<String> {
    let tag_lower = tag.to_ascii_lowercase();
    let mut search_from = 0;
    while let Some(idx) = tag_lower[search_from..].find(attr) {
        let real_idx = search_from + idx;
        search_from = real_idx + attr.len();
        if real_idx > 0 {
            let prev = tag.as_bytes()[real_idx - 1];
            if !prev.is_ascii_whitespace() {
                continue;
            }
        }
        let after = &tag[real_idx + attr.len()..];
        let trimmed = after.trim_start();
        if !trimmed.starts_with('=') {
            continue;
        }
        let after_eq = trimmed[1..].trim_start();
        let quote_char = after_eq.chars().next()?;
        if quote_char == '"' || quote_char == '\'' {
            let content_start = &after_eq[1..];
            let end_idx = content_start.find(quote_char)?;
            return Some(content_start[..end_idx].to_string());
        } else {
            let end_idx = after_eq
                .find(|c: char| c.is_whitespace() || c == '>')
                .unwrap_or(after_eq.len());
            return Some(after_eq[..end_idx].to_string());
        }
    }
    None
}

fn extract_relays_from_html(html: &str) -> Vec<String> {
    let mut relays = Vec::new();
    let mut rest = html;
    while let Some(idx) = rest.find("/r/") {
        let after = &rest[idx + 3..];
        let end = after
            .find(|c: char| {
                c == '"'
                    || c == '\''
                    || c == '?'
                    || c == '#'
                    || c.is_whitespace()
                    || c == '<'
                    || c == '>'
            })
            .unwrap_or(after.len());
        let relay_host = after[..end].trim();
        if !relay_host.is_empty() && relay_host.contains('.') {
            let full_url = if relay_host.starts_with("wss://") || relay_host.starts_with("ws://") {
                relay_host.to_string()
            } else {
                format!("wss://{relay_host}")
            };
            if let Some(norm) = crate::nostr::relay::normalize_relay_url(&full_url)
                && !relays.contains(&norm)
            {
                relays.push(norm);
            }
        }
        rest = &after[end..];
    }
    relays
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

    #[test]
    fn parse_web_profile_html_extracts_og_tags_and_relays() {
        let html = r#"
            <!doctype html><html><head>
            <meta property="og:title" content="A Testy Beaver">
            <meta property="og:image" content="https://image.nostr.build/test.jpg">
            <meta property="og:description" content="This is a test bio &amp; more.">
            </head><body>
            <a itemprop="url" href="/r/theforest.nostr1.com">relay</a>
            <a itemprop="url" href="/r/relay.snort.social">relay2</a>
            </body></html>
        "#;
        let data = parse_web_profile_html(
            html,
            "npub1536gt8hmq3p03j09cetvwnwjk6qflc7jnnncsa62end44n7c7tpqrva04l",
        );
        assert_eq!(data.name.as_deref(), Some("A Testy Beaver"));
        assert_eq!(data.display_name.as_deref(), Some("A Testy Beaver"));
        assert_eq!(
            data.picture.as_deref(),
            Some("https://image.nostr.build/test.jpg")
        );
        assert_eq!(data.about.as_deref(), Some("This is a test bio & more."));
        assert_eq!(
            data.relays,
            vec![
                "wss://theforest.nostr1.com".to_string(),
                "wss://relay.snort.social".to_string()
            ]
        );
    }
}
