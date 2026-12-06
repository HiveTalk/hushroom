//! Cordn application envelope (spec/02): an UNSIGNED Nostr-shaped event carried inside MLS Application payloads.

use crate::nostr::event::compute_id_bytes;
use serde_json::{Value, json};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum EnvelopeError {
    #[error("Invalid cordn message envelope: {0}")]
    Invalid(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Envelope {
    pub id: String,
    pub pubkey: String,
    pub created_at: i64,
    pub kind: u16,
    pub tags: Vec<Vec<String>>,
    pub content: String,
}

impl Envelope {
    pub fn build(
        pubkey: impl Into<String>,
        kind: u16,
        tags: Vec<Vec<String>>,
        content: impl Into<String>,
        created_at: i64,
    ) -> Self {
        let pubkey = pubkey.into().trim().to_ascii_lowercase();
        let content = content.into();
        let id = hex::encode(compute_id_bytes(&pubkey, created_at, kind, &tags, &content));
        Self {
            id,
            pubkey,
            created_at,
            kind,
            tags,
            content,
        }
    }

    pub fn to_json_value(&self) -> Value {
        json!({
            "id": self.id,
            "pubkey": self.pubkey,
            "created_at": self.created_at,
            "kind": self.kind,
            "tags": self.tags,
            "content": self.content,
        })
    }

    pub fn encode(&self) -> Vec<u8> {
        self.to_json_value().to_string().into_bytes()
    }

    /// Rejects any `"sig"` field, missing fields, non-string tags, or canonical ID mismatch.
    pub fn decode(bytes: &[u8]) -> Result<Self, EnvelopeError> {
        let val: Value = serde_json::from_slice(bytes)
            .map_err(|_| EnvelopeError::Invalid("not valid JSON".into()))?;
        let obj = val
            .as_object()
            .ok_or_else(|| EnvelopeError::Invalid("not a JSON object".into()))?;
        if obj.contains_key("sig") {
            return Err(EnvelopeError::Invalid(
                "Cordn message envelope must not include sig".into(),
            ));
        }
        let id = obj
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| EnvelopeError::Invalid("missing id".into()))?
            .to_string();
        let pubkey = obj
            .get("pubkey")
            .and_then(Value::as_str)
            .ok_or_else(|| EnvelopeError::Invalid("missing pubkey".into()))?
            .to_string();
        let created_at = obj
            .get("created_at")
            .and_then(Value::as_i64)
            .ok_or_else(|| EnvelopeError::Invalid("missing created_at".into()))?;
        let kind_i64 = obj
            .get("kind")
            .and_then(Value::as_i64)
            .ok_or_else(|| EnvelopeError::Invalid("missing kind".into()))?;
        let kind = u16::try_from(kind_i64)
            .map_err(|_| EnvelopeError::Invalid("kind out of range".into()))?;
        let tags_arr = obj
            .get("tags")
            .and_then(Value::as_array)
            .ok_or_else(|| EnvelopeError::Invalid("missing tags".into()))?;
        let mut tags = Vec::with_capacity(tags_arr.len());
        for row_v in tags_arr {
            let row = row_v
                .as_array()
                .ok_or_else(|| EnvelopeError::Invalid("tag is not an array".into()))?;
            let mut items = Vec::with_capacity(row.len());
            for item in row {
                let s = item
                    .as_str()
                    .ok_or_else(|| EnvelopeError::Invalid("tag element is not string".into()))?;
                items.push(s.to_string());
            }
            tags.push(items);
        }
        let content = obj
            .get("content")
            .and_then(Value::as_str)
            .ok_or_else(|| EnvelopeError::Invalid("missing content".into()))?
            .to_string();

        let expected = hex::encode(compute_id_bytes(&pubkey, created_at, kind, &tags, &content));
        if expected != id {
            return Err(EnvelopeError::Invalid("envelope id mismatch".into()));
        }
        Ok(Self {
            id,
            pubkey,
            created_at,
            kind,
            tags,
            content,
        })
    }

    pub fn first_tag(&self, name: &str) -> Option<&str> {
        self.tags
            .iter()
            .find(|t| t.len() >= 2 && t[0] == name)
            .map(|t| t[1].as_str())
    }
}
