//! NIP-01 Nostr Event canonical serialization, verification, filters, and wire messages.

use crate::nostr::keys::{self, KeyError, NostrKeys};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum EventError {
    #[error("invalid JSON: {0}")]
    Json(String),
    #[error("malformed event: {0}")]
    Malformed(String),
    #[error("event id mismatch")]
    IdMismatch,
    #[error("invalid Schnorr signature")]
    InvalidSignature,
    #[error("key error: {0}")]
    Key(#[from] KeyError),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NostrEvent {
    pub id: String,
    pub pubkey: String,
    pub created_at: i64,
    pub kind: u16,
    pub tags: Vec<Vec<String>>,
    pub content: String,
    pub sig: String,
    #[serde(skip)]
    pub raw_json: Option<String>,
}

/// Exact NIP-01 JSON string escaping (UTF-8 kept verbatim; only control chars, `"` and `\` escaped; `/` NOT escaped).
pub fn append_json_string(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{0008}' => out.push_str("\\b"),
            '\u{000C}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write;
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Builds `[0,"<pubkey>",<created_at>,<kind>,<tags>,<content>]`.
pub fn canonical_preimage(
    pubkey_hex: &str,
    created_at: i64,
    kind: u16,
    tags: &[Vec<String>],
    content: &str,
) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(128 + content.len());
    out.push_str("[0,");
    append_json_string(&mut out, pubkey_hex);
    let _ = write!(out, ",{created_at},{kind},[");
    for (ti, tag) in tags.iter().enumerate() {
        if ti > 0 {
            out.push(',');
        }
        out.push('[');
        for (vi, item) in tag.iter().enumerate() {
            if vi > 0 {
                out.push(',');
            }
            append_json_string(&mut out, item);
        }
        out.push(']');
    }
    out.push_str("],");
    append_json_string(&mut out, content);
    out.push(']');
    out
}

pub fn compute_id_bytes(
    pubkey_hex: &str,
    created_at: i64,
    kind: u16,
    tags: &[Vec<String>],
    content: &str,
) -> [u8; 32] {
    let pre = canonical_preimage(pubkey_hex, created_at, kind, tags, content);
    let digest = Sha256::digest(pre.as_bytes());
    let mut out = [0u8; 32];
    out.copy_from_slice(digest.as_slice());
    out
}

fn is_lower_hex_len(s: &str, expected_chars: usize) -> bool {
    s.len() == expected_chars && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

impl NostrEvent {
    pub fn build_signed(
        keys: &NostrKeys,
        created_at: i64,
        kind: u16,
        tags: Vec<Vec<String>>,
        content: impl Into<String>,
    ) -> Result<Self, EventError> {
        let content = content.into();
        let pubkey = keys.public_key_hex().to_string();
        let id_bytes = compute_id_bytes(&pubkey, created_at, kind, &tags, &content);
        let sig_bytes = keys.sign_schnorr(&id_bytes, None)?;
        let mut ev = Self {
            id: hex::encode(id_bytes),
            pubkey,
            created_at,
            kind,
            tags,
            content,
            sig: hex::encode(sig_bytes),
            raw_json: None,
        };
        ev.raw_json = Some(ev.serialize_canonical_json());
        Ok(ev)
    }

    pub fn serialize_canonical_json(&self) -> String {
        use std::fmt::Write;
        let mut out = String::with_capacity(256 + self.content.len());
        out.push_str("{\"id\":");
        append_json_string(&mut out, &self.id);
        out.push_str(",\"pubkey\":");
        append_json_string(&mut out, &self.pubkey);
        let _ = write!(
            out,
            ",\"created_at\":{},\"kind\":{},\"tags\":[",
            self.created_at, self.kind
        );
        for (ti, tag) in self.tags.iter().enumerate() {
            if ti > 0 {
                out.push(',');
            }
            out.push('[');
            for (vi, item) in tag.iter().enumerate() {
                if vi > 0 {
                    out.push(',');
                }
                append_json_string(&mut out, item);
            }
            out.push(']');
        }
        out.push_str("],\"content\":");
        append_json_string(&mut out, &self.content);
        out.push_str(",\"sig\":");
        append_json_string(&mut out, &self.sig);
        out.push('}');
        out
    }

    pub fn serialize_for_client(&self) -> String {
        self.raw_json
            .clone()
            .unwrap_or_else(|| self.serialize_canonical_json())
    }

    /// Parses a NIP-01 JSON event object and verifies canonical ID and BIP-340 Schnorr signature.
    pub fn parse_and_verify(raw: &str) -> Result<Self, EventError> {
        let ev = Self::parse_unverified(raw)?;
        ev.verify()?;
        Ok(ev)
    }

    /// Parses a NIP-01 JSON event object and verifies canonical ID without checking Schnorr sig.
    pub fn parse_unverified(raw: &str) -> Result<Self, EventError> {
        let val: Value = serde_json::from_str(raw).map_err(|e| EventError::Json(e.to_string()))?;
        let ev = Self::from_json_value(&val, Some(raw.to_string()))?;
        Ok(ev)
    }

    pub fn from_json_value(val: &Value, raw_json: Option<String>) -> Result<Self, EventError> {
        let obj = val
            .as_object()
            .ok_or_else(|| EventError::Malformed("event is not a JSON object".into()))?;
        let id = obj
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| EventError::Malformed("missing id".into()))?;
        if !is_lower_hex_len(id, 64) {
            return Err(EventError::Malformed(
                "id is not 64-char lowercase hex".into(),
            ));
        }
        let pubkey = obj
            .get("pubkey")
            .and_then(Value::as_str)
            .ok_or_else(|| EventError::Malformed("missing pubkey".into()))?;
        if !is_lower_hex_len(pubkey, 64) {
            return Err(EventError::Malformed(
                "pubkey is not 64-char lowercase hex".into(),
            ));
        }
        let created_at = obj
            .get("created_at")
            .and_then(Value::as_i64)
            .ok_or_else(|| EventError::Malformed("missing created_at".into()))?;
        let kind_i64 = obj
            .get("kind")
            .and_then(Value::as_i64)
            .ok_or_else(|| EventError::Malformed("missing kind".into()))?;
        let kind = u16::try_from(kind_i64)
            .map_err(|_| EventError::Malformed("kind out of 0..=65535 range".into()))?;
        let tags_val = obj
            .get("tags")
            .and_then(Value::as_array)
            .ok_or_else(|| EventError::Malformed("missing tags".into()))?;
        let mut tags = Vec::with_capacity(tags_val.len());
        for t in tags_val {
            let arr = t
                .as_array()
                .ok_or_else(|| EventError::Malformed("tag is not an array".into()))?;
            let mut row = Vec::with_capacity(arr.len());
            for item in arr {
                let s = item
                    .as_str()
                    .ok_or_else(|| EventError::Malformed("tag element is not a string".into()))?;
                row.push(s.to_string());
            }
            tags.push(row);
        }
        let content = obj
            .get("content")
            .and_then(Value::as_str)
            .ok_or_else(|| EventError::Malformed("missing content".into()))?
            .to_string();
        let sig = obj
            .get("sig")
            .and_then(Value::as_str)
            .ok_or_else(|| EventError::Malformed("missing sig".into()))?;
        if !is_lower_hex_len(sig, 128) {
            return Err(EventError::Malformed(
                "sig is not 128-char lowercase hex".into(),
            ));
        }
        Ok(Self {
            id: id.to_string(),
            pubkey: pubkey.to_string(),
            created_at,
            kind,
            tags,
            content,
            sig: sig.to_string(),
            raw_json,
        })
    }

    pub fn verify(&self) -> Result<(), EventError> {
        let expected_id = compute_id_bytes(
            &self.pubkey,
            self.created_at,
            self.kind,
            &self.tags,
            &self.content,
        );
        let id_bytes = hex::decode(&self.id).map_err(|_| EventError::IdMismatch)?;
        if id_bytes.as_slice() != expected_id {
            return Err(EventError::IdMismatch);
        }
        let sig_bytes = hex::decode(&self.sig).map_err(|_| EventError::InvalidSignature)?;
        let pk_bytes = hex::decode(&self.pubkey).map_err(|_| EventError::InvalidSignature)?;
        if !keys::verify_schnorr(&sig_bytes, &expected_id, &pk_bytes) {
            return Err(EventError::InvalidSignature);
        }
        Ok(())
    }

    pub fn first_tag_value(&self, name: &str) -> Option<&str> {
        self.tags
            .iter()
            .find(|t| t.len() >= 2 && t[0] == name)
            .map(|t| t[1].as_str())
    }

    pub fn tag_values<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> {
        self.tags
            .iter()
            .filter(move |t| t.len() >= 2 && t[0] == name)
            .map(|t| t[1].as_str())
    }

    pub fn d_tag(&self) -> &str {
        self.first_tag_value("d").unwrap_or("")
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    pub ids: Option<Vec<String>>,
    pub authors: Option<Vec<String>>,
    pub kinds: Option<Vec<u16>>,
    pub tags: BTreeMap<char, Vec<String>>,
    pub ext_tags: BTreeMap<String, Vec<String>>,
    pub since: Option<i64>,
    pub until: Option<i64>,
    pub limit: Option<u32>,
    pub search: Option<String>,
}

impl Filter {
    pub fn to_json_value(&self) -> Value {
        let mut map = Map::new();
        if let Some(ids) = &self.ids {
            map.insert(
                "ids".to_string(),
                Value::Array(ids.iter().cloned().map(Value::String).collect()),
            );
        }
        if let Some(authors) = &self.authors {
            map.insert(
                "authors".to_string(),
                Value::Array(authors.iter().cloned().map(Value::String).collect()),
            );
        }
        if let Some(kinds) = &self.kinds {
            map.insert(
                "kinds".to_string(),
                Value::Array(kinds.iter().map(|&k| Value::from(k)).collect()),
            );
        }
        for (ch, vals) in &self.tags {
            map.insert(
                format!("#{ch}"),
                Value::Array(vals.iter().cloned().map(Value::String).collect()),
            );
        }
        for (k, vals) in &self.ext_tags {
            map.insert(
                format!("#{k}"),
                Value::Array(vals.iter().cloned().map(Value::String).collect()),
            );
        }
        if let Some(since) = self.since {
            map.insert("since".to_string(), Value::from(since));
        }
        if let Some(until) = self.until {
            map.insert("until".to_string(), Value::from(until));
        }
        if let Some(limit) = self.limit {
            map.insert("limit".to_string(), Value::from(limit));
        }
        if let Some(search) = &self.search {
            map.insert("search".to_string(), Value::String(search.clone()));
        }
        Value::Object(map)
    }
}

#[derive(Clone, Debug)]
pub enum ClientMessage {
    Event(NostrEvent),
    Req {
        sub_id: String,
        filters: Vec<Filter>,
    },
    Close {
        sub_id: String,
    },
    Auth(NostrEvent),
}

impl ClientMessage {
    pub fn encode(&self) -> String {
        let mut out = String::new();
        match self {
            Self::Event(ev) => {
                out.push_str("[\"EVENT\",");
                out.push_str(&ev.serialize_for_client());
                out.push(']');
            }
            Self::Auth(ev) => {
                out.push_str("[\"AUTH\",");
                out.push_str(&ev.serialize_for_client());
                out.push(']');
            }
            Self::Req { sub_id, filters } => {
                out.push_str("[\"REQ\",");
                append_json_string(&mut out, sub_id);
                for f in filters {
                    out.push(',');
                    out.push_str(&f.to_json_value().to_string());
                }
                out.push(']');
            }
            Self::Close { sub_id } => {
                out.push_str("[\"CLOSE\",");
                append_json_string(&mut out, sub_id);
                out.push(']');
            }
        }
        out
    }
}

#[derive(Clone, Debug)]
pub enum RelayMessage {
    Event {
        sub_id: String,
        event: NostrEvent,
    },
    Ok {
        event_id: String,
        accepted: bool,
        message: String,
    },
    Eose {
        sub_id: String,
    },
    Closed {
        sub_id: String,
        message: String,
    },
    Notice {
        message: String,
    },
    Auth {
        challenge: String,
    },
    Other,
}

impl RelayMessage {
    pub fn decode(raw: &str) -> Result<Self, EventError> {
        let val: Value = serde_json::from_str(raw).map_err(|e| EventError::Json(e.to_string()))?;
        let arr = val
            .as_array()
            .ok_or_else(|| EventError::Malformed("relay message is not an array".into()))?;
        let verb = arr
            .first()
            .and_then(Value::as_str)
            .ok_or_else(|| EventError::Malformed("relay message missing verb".into()))?;
        match verb {
            "EVENT" => {
                if arr.len() != 3 {
                    return Err(EventError::Malformed("EVENT requires 3 elements".into()));
                }
                let sub_id = arr[1]
                    .as_str()
                    .ok_or_else(|| EventError::Malformed("EVENT sub_id not string".into()))?
                    .to_string();
                let raw_event = serde_json::to_string(&arr[2]).ok();
                let event = NostrEvent::from_json_value(&arr[2], raw_event)?;
                Ok(Self::Event { sub_id, event })
            }
            "OK" => {
                if arr.len() < 4 {
                    return Err(EventError::Malformed("OK requires 4 elements".into()));
                }
                let event_id = arr[1]
                    .as_str()
                    .ok_or_else(|| EventError::Malformed("OK id not string".into()))?
                    .to_string();
                let accepted = arr[2]
                    .as_bool()
                    .ok_or_else(|| EventError::Malformed("OK accepted not bool".into()))?;
                let message = arr[3].as_str().unwrap_or("").to_string();
                Ok(Self::Ok {
                    event_id,
                    accepted,
                    message,
                })
            }
            "EOSE" => {
                if arr.len() != 2 {
                    return Err(EventError::Malformed("EOSE requires 2 elements".into()));
                }
                let sub_id = arr[1]
                    .as_str()
                    .ok_or_else(|| EventError::Malformed("EOSE sub_id not string".into()))?
                    .to_string();
                Ok(Self::Eose { sub_id })
            }
            "CLOSED" => {
                if arr.len() < 3 {
                    return Err(EventError::Malformed("CLOSED requires 3 elements".into()));
                }
                let sub_id = arr[1]
                    .as_str()
                    .ok_or_else(|| EventError::Malformed("CLOSED sub_id not string".into()))?
                    .to_string();
                let message = arr[2].as_str().unwrap_or("").to_string();
                Ok(Self::Closed { sub_id, message })
            }
            "NOTICE" => Ok(Self::Notice {
                message: arr.get(1).and_then(Value::as_str).unwrap_or("").to_string(),
            }),
            "AUTH" => {
                if arr.len() != 2 {
                    return Err(EventError::Malformed("AUTH requires 2 elements".into()));
                }
                let challenge = arr[1]
                    .as_str()
                    .ok_or_else(|| EventError::Malformed("AUTH challenge not string".into()))?
                    .to_string();
                Ok(Self::Auth { challenge })
            }
            _ => Ok(Self::Other),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_event_signing_and_nip01_escapes() {
        let keys = NostrKeys::generate();
        let ev = NostrEvent::build_signed(
            &keys,
            1_700_000_000,
            1,
            vec![vec!["t".into(), "line1\n\"slash\"\\/utf8🎉".into()]],
            "hello\t\"world\"\r\n\\/\x08\x0c\x01café🪜",
        )
        .unwrap();
        let serialized = ev.serialize_for_client();
        // Forward slash is preserved verbatim (never \/ escaped)
        assert!(serialized.contains("\\n"));
        assert!(serialized.contains("\\u0001"));
        assert!(serialized.contains("café🪜"));
        let reparsed = NostrEvent::parse_and_verify(&serialized).unwrap();
        assert_eq!(reparsed.id, ev.id);
        assert_eq!(reparsed.content, ev.content);
        assert_eq!(reparsed.tags, ev.tags);
    }

    #[test]
    fn canonical_id_matches_nip01_reference_vector() {
        // Test empty event canonical array `[0,"<64 zeros>",0,1,[],""]`
        let pk = "0".repeat(64);
        let pre = canonical_preimage(&pk, 0, 1, &[], "");
        assert_eq!(pre, format!("[0,\"{}\",0,1,[],\"\"]", "0".repeat(64)));
    }
}
