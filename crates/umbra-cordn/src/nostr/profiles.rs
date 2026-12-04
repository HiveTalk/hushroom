//! Nostr kind-0 profiles & NIP-65 kind-10002 relay list parsing and caching.

use crate::nostr::event::{Filter, NostrEvent};
use crate::nostr::nip19::EventRef;
use crate::nostr::relay::{normalize_relay_url, now_unix_millis, query_relays, RelayPool};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::time::Duration;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileDetails {
    pub name: Option<String>,
    pub display_name: Option<String>,
    pub about: Option<String>,
    pub picture: Option<String>,
    pub nip05: Option<String>,
    pub banner: Option<String>,
    pub website: Option<String>,
    pub lud16: Option<String>,
    pub lud06: Option<String>,
    pub bot: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileRow {
    pub pubkey: String,
    pub name: Option<String>,
    pub display_name: Option<String>,
    pub picture: Option<String>,
    pub nip05: Option<String>,
    pub about: Option<String>,
    pub raw_json: Option<String>,
    pub fetched_at: i64,
    pub created_at: Option<i64>,
}

impl ProfileRow {
    pub fn best_name(&self) -> Option<&str> {
        self.display_name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| self.name.as_deref().filter(|s| !s.trim().is_empty()))
    }

    pub fn details(&self) -> ProfileDetails {
        let Some(raw) = &self.raw_json else {
            return ProfileDetails {
                name: self.name.clone(),
                display_name: self.display_name.clone(),
                about: self.about.clone(),
                picture: self.picture.clone(),
                nip05: self.nip05.clone(),
                ..Default::default()
            };
        };
        let Ok(Value::Object(map)) = serde_json::from_str::<Value>(raw) else {
            return ProfileDetails::default();
        };
        let s = |k: &str| {
            map.get(k)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_string)
        };
        let bot = map.get("bot").is_some_and(|v| {
            v.as_bool() == Some(true) || v.as_str().is_some_and(|st| st == "true")
        });
        ProfileDetails {
            name: s("name"),
            display_name: s("display_name").or_else(|| s("displayName")),
            about: s("about"),
            picture: s("picture"),
            nip05: s("nip05"),
            banner: s("banner"),
            website: s("website"),
            lud16: s("lud16"),
            lud06: s("lud06"),
            bot,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelayListRow {
    pub pubkey: String,
    pub write: Vec<String>,
    pub read: Vec<String>,
    pub created_at: Option<i64>,
    pub fetched_at: i64,
}

pub fn parse_profile(pubkey: &str, content: &str, fetched_at: i64, created_at: Option<i64>) -> ProfileRow {
    let pk = pubkey.to_ascii_lowercase();
    if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(content) {
        let s = |k: &str| {
            map.get(k)
                .and_then(Value::as_str)
                .filter(|v| !v.trim().is_empty())
                .map(str::to_string)
        };
        ProfileRow {
            pubkey: pk,
            name: s("name"),
            display_name: s("display_name").or_else(|| s("displayName")),
            picture: s("picture"),
            nip05: s("nip05"),
            about: s("about"),
            raw_json: Some(content.to_string()),
            fetched_at,
            created_at,
        }
    } else {
        ProfileRow {
            pubkey: pk,
            name: None,
            display_name: None,
            picture: None,
            nip05: None,
            about: None,
            raw_json: Some(content.to_string()),
            fetched_at,
            created_at,
        }
    }
}

pub fn merge_profile(base: Option<&str>, edits: &[(&str, Option<&str>)]) -> String {
    let mut map: Map<String, Value> = base
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    for &(k, v) in edits {
        let cleaned = v.map(str::trim).filter(|s| !s.is_empty());
        let mut keys = vec![k];
        if k == "display_name" && map.contains_key("displayName") {
            keys.push("displayName");
        }
        for key in keys {
            match cleaned {
                Some(val) => {
                    map.insert(key.to_string(), Value::String(val.to_string()));
                }
                None => {
                    map.remove(key);
                }
            }
        }
    }
    Value::Object(map).to_string()
}

/// Parses NIP-65 kind-10002 `r` tags into write & read relay URLs.
pub fn parse_relay_list(
    pubkey: &str,
    tags: &[Vec<String>],
    created_at: i64,
    fetched_at: i64,
) -> RelayListRow {
    let mut write = Vec::new();
    let mut read = Vec::new();
    for t in tags {
        if t.len() < 2 || t[0] != "r" {
            continue;
        }
        let Some(url) = normalize_relay_url(&t[1]) else {
            continue;
        };
        let marker = t.get(2).map(String::as_str);
        if marker != Some("read") && !write.contains(&url) {
            write.push(url.clone());
        }
        if marker != Some("write") && !read.contains(&url) {
            read.push(url);
        }
    }
    RelayListRow {
        pubkey: pubkey.to_ascii_lowercase(),
        write,
        read,
        created_at: Some(created_at),
        fetched_at,
    }
}

pub fn is_newer_profile(created_at: i64, held: &ProfileRow) -> bool {
    match held.created_at {
        Some(prev) => created_at > prev,
        None => created_at * 1000 > held.fetched_at,
    }
}

pub const PROFILE_TTL_MS: i64 = 7 * 24 * 3600 * 1000;
pub const RELAY_LIST_TTL_MS: i64 = 24 * 3600 * 1000;
pub const MISSING_TTL_MS: i64 = 15 * 60 * 1000;

/// Two-pass network fetcher for NIP-65 relay lists (kind 10002) and profiles (kind 0).
pub async fn fetch_profiles(
    pool: &RelayPool,
    pubkeys: &[String],
    relays: &[String],
    chase_relay_lists: bool,
) -> (Vec<ProfileRow>, Vec<RelayListRow>) {
    let keys: Vec<String> = {
        let mut seen = HashSet::new();
        pubkeys
            .iter()
            .map(|k| k.trim().to_ascii_lowercase())
            .filter(|k| k.len() == 64 && seen.insert(k.clone()))
            .collect()
    };
    if keys.is_empty() || relays.is_empty() {
        return (Vec::new(), Vec::new());
    }

    let now = now_unix_millis();
    let mut found_profiles: HashMap<String, NostrEvent> = HashMap::new();
    let mut missing = Vec::new();

    for chunk in keys.chunks(100) {
        let filter = Filter {
            authors: Some(chunk.to_vec()),
            kinds: Some(vec![0]),
            ..Default::default()
        };
        let res = query_relays(
            pool,
            relays,
            filter,
            Duration::from_secs(6),
            Some(Duration::from_secs(1)),
        )
        .await;
        let newest = res.newest_by_author();
        for pk in chunk {
            if let Some(ev) = newest.get(pk) {
                found_profiles.insert(pk.clone(), ev.clone());
            } else {
                missing.push(pk.clone());
            }
        }
    }

    let mut relay_lists_out = Vec::new();
    if chase_relay_lists && !missing.is_empty() {
        let rl_filter = Filter {
            authors: Some(missing.clone()),
            kinds: Some(vec![10002]),
            ..Default::default()
        };
        let rl_res = query_relays(
            pool,
            relays,
            rl_filter,
            Duration::from_secs(6),
            Some(Duration::from_secs(1)),
        )
        .await;
        let rl_newest = rl_res.newest_by_author();
        let mut extra_relays = HashSet::new();
        for (pk, ev) in rl_newest {
            let row = parse_relay_list(&pk, &ev.tags, ev.created_at, now);
            for w in row.write.iter().take(3) {
                extra_relays.insert(w.clone());
            }
            relay_lists_out.push(row);
        }
        let chase_urls: Vec<String> = extra_relays.into_iter().collect();
        if !chase_urls.is_empty() {
            for chunk in missing.chunks(100) {
                let p_res = query_relays(
                    pool,
                    &chase_urls,
                    Filter {
                        authors: Some(chunk.to_vec()),
                        kinds: Some(vec![0]),
                        ..Default::default()
                    },
                    Duration::from_secs(6),
                    Some(Duration::from_secs(1)),
                )
                .await;
                for (pk, ev) in p_res.newest_by_author() {
                    let take = found_profiles
                        .get(&pk)
                        .is_none_or(|cur| ev.created_at > cur.created_at);
                    if take {
                        found_profiles.insert(pk, ev);
                    }
                }
            }
        }
    }

    let profiles_out = keys
        .into_iter()
        .map(|pk| match found_profiles.get(&pk) {
            Some(ev) => parse_profile(&pk, &ev.content, now, Some(ev.created_at)),
            None => ProfileRow {
                pubkey: pk,
                name: None,
                display_name: None,
                picture: None,
                nip05: None,
                about: None,
                raw_json: None,
                fetched_at: if chase_relay_lists {
                    now
                } else {
                    now - PROFILE_TTL_MS + MISSING_TTL_MS
                },
                created_at: None,
            },
        })
        .collect();

    (profiles_out, relay_lists_out)
}

pub fn merged_coordinator_relays(row: &RelayListRow) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for url in row.read.iter().chain(&row.write) {
        if let Some(norm) = normalize_relay_url(url)
            && seen.insert(norm.clone())
        {
            out.push(norm);
        }
    }
    out
}

/// Discovers a coordinator's NIP-65 relay list (kind 10002) using the configured discovery relays.
pub async fn fetch_coordinator_relays(
    pool: &RelayPool,
    pubkey_hex: &str,
    discovery_relays: &[String],
) -> Option<RelayListRow> {
    let pk = pubkey_hex.trim().to_ascii_lowercase();
    if pk.len() != 64 || discovery_relays.is_empty() {
        return None;
    }
    let res = query_relays(
        pool,
        discovery_relays,
        Filter {
            authors: Some(vec![pk.clone()]),
            kinds: Some(vec![10002]),
            limit: Some(5),
            ..Default::default()
        },
        Duration::from_secs(6),
        Some(Duration::from_secs(1)),
    )
    .await;
    let ev = res.newest_by_author().remove(&pk)?;
    Some(parse_relay_list(&pk, &ev.tags, ev.created_at, now_unix_millis()))
}

/// Performs a NIP-50 profile search (`{"kinds":[0],"search":...}`) across configured search relays.
pub async fn search_profiles_nip50(
    pool: &RelayPool,
    query: &str,
    search_relays: &[String],
    limit: u32,
) -> Vec<ProfileRow> {
    let q = query.trim();
    if q.is_empty() || search_relays.is_empty() {
        return Vec::new();
    }
    let res = query_relays(
        pool,
        search_relays,
        Filter {
            kinds: Some(vec![0]),
            search: Some(q.to_string()),
            limit: Some(limit.max(1)),
            ..Default::default()
        },
        Duration::from_secs(5),
        Some(Duration::from_secs(1)),
    )
    .await;
    let now = now_unix_millis();
    res.newest_by_author()
        .into_iter()
        .map(|(pk, ev)| parse_profile(&pk, &ev.content, now, Some(ev.created_at)))
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotePreviewRecord {
    pub event_id: String,
    pub author_pubkey: String,
    pub content: String,
    pub created_at: i64,
}

const BECH32_DATA_CHARS: &str = "023456789acdefghjklmnpqrstuvwxyz";

/// Extracts valid `nostr:nevent1...` references embedded in message text.
/// Bare `note1...` tokens carry no relay hints and are intentionally excluded from network fetches.
pub fn extract_nevent_tokens(text: &str) -> Vec<EventRef> {
    let mut out = Vec::new();
    let mut seen_ids = HashSet::new();
    let mut i = 0;
    while i < text.len() {
        let rem = &text[i..];
        if rem
            .get(..6)
            .is_some_and(|p| p.eq_ignore_ascii_case("nostr:"))
        {
            let after = &rem[6..];
            if after
                .get(..7)
                .is_some_and(|p| p.eq_ignore_ascii_case("nevent1"))
            {
                let data_len = after[7..]
                    .chars()
                    .take_while(|c| BECH32_DATA_CHARS.contains(c.to_ascii_lowercase()))
                    .map(char::len_utf8)
                    .sum::<usize>();
                if data_len > 0 {
                    let token = &after[..7 + data_len];
                    if let Some(mut ev_ref) = EventRef::decode(token) {
                        ev_ref.relays = crate::nostr::relay::normalize_relays(&ev_ref.relays);
                        if seen_ids.insert(ev_ref.id_hex.clone()) {
                            out.push(ev_ref);
                        }
                        i += 6 + 7 + data_len;
                        continue;
                    }
                }
            }
        }
        i += rem.chars().next().map_or(1, char::len_utf8);
    }
    out
}

/// Fetches a quoted kind-1 note strictly from the explicit `relays` encoded inside an `nevent1`.
/// Never falls back to profile, discovery, or user relays.
pub async fn fetch_note_from_relays(
    pool: &RelayPool,
    event_id: &str,
    relays: &[String],
) -> Option<NotePreviewRecord> {
    let id = event_id.trim().to_ascii_lowercase();
    let hinted = crate::nostr::relay::normalize_relays(relays);
    if id.len() != 64 || hinted.is_empty() {
        return None;
    }
    let res = query_relays(
        pool,
        &hinted,
        Filter {
            ids: Some(vec![id.clone()]),
            kinds: Some(vec![1]),
            limit: Some(1),
            ..Default::default()
        },
        Duration::from_secs(5),
        Some(Duration::from_secs(1)),
    )
    .await;
    let ev = res.events.into_iter().find(|ev| ev.id == id && ev.kind == 1)?;
    Some(NotePreviewRecord {
        event_id: ev.id,
        author_pubkey: ev.pubkey,
        content: ev.content,
        created_at: ev.created_at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nostr::nip19::encode_note;

    #[test]
    fn note_preview_extractor_ignores_bare_note1_and_extracts_nevent1_with_relays() {
        let eid = "11".repeat(32);
        let pk = "22".repeat(32);
        let note = encode_note(&eid).unwrap();
        let nevent_hintless = EventRef {
            id_hex: eid.clone(),
            relays: vec![],
            author_hex: Some(pk.clone()),
            kind: Some(1),
        }
        .encode()
        .unwrap();
        let eid2 = "33".repeat(32);
        let nevent_with_relay = EventRef {
            id_hex: eid2.clone(),
            relays: vec!["wss://relay.hint.example/".into()],
            author_hex: Some(pk),
            kind: Some(1),
        }
        .encode()
        .unwrap();

        let text = format!(
            "Check nostr:{note} and NOSTR:{nevent_hintless} and NoStR:{nevent_with_relay}!"
        );
        let refs = extract_nevent_tokens(&text);
        // Bare note1 is never extracted; hintless nevent1 has empty relays; hinted nevent1 carries normalized relay
        assert_eq!(refs.len(), 2);
        assert_eq!(refs[0].id_hex, eid);
        assert!(refs[0].relays.is_empty());
        assert_eq!(refs[1].id_hex, eid2);
        assert_eq!(refs[1].relays, vec!["wss://relay.hint.example"]);
    }
}
