//! The documents an account's devices share its groups through (Cordn
//! multi-device 4 to 7): a group document for each live group, one meta
//! document, both sealed to the account's document key (the DEK) and kept
//! on Blossom under the SHA-256 of the sealed bytes; and what the tip lists
//! of them.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{DekSeal, MdError};
use crate::nostr::nip44;

/// The only schema version there is. A document of another is refused.
pub const SCHEMA_VERSION: u32 = 1;

/// One group's MLS state and the place in its stream that state is at
/// (Cordn multi-device 4.1).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupDocument {
    pub schema_version: u32,
    #[serde(rename = "type")]
    pub doc_type: String,
    #[serde(default)]
    pub issued_at: i64,
    /// The address of the group's document before this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prev: Option<String>,
    pub gid: String,
    pub coordinator: String,
    /// Where the coordinator is reached, as hints: taken only where this
    /// device has no relays of its own for it (9).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub coordinator_relays: Vec<String>,
    /// Base64 of the ts-mls `ClientState`.
    pub client_state: String,
    /// The last cursor the writer had read when it wrote `client_state`.
    pub cursor: i64,
}

/// A group the account stopped following, and the epoch it was at (4.2).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tombstone {
    pub gid: String,
    pub epoch: u64,
}

/// The account's last-resort key package with its private keys (4.2).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LastResortKeyPackageEntry {
    pub key_package: String,
    pub private_key_package: String,
    /// The coordinators it is published to now. Absent says nothing; empty
    /// says nowhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coordinators: Option<Vec<String>>,
}

/// What is the account's rather than any one group's (4.2).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetaDocument {
    pub schema_version: u32,
    #[serde(rename = "type")]
    pub doc_type: String,
    #[serde(default)]
    pub issued_at: i64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<Tombstone>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_resort_key_package: Option<LastResortKeyPackageEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Document {
    Group(GroupDocument),
    Meta(MetaDocument),
}

impl GroupDocument {
    pub fn new(
        gid: &str,
        coordinator: &str,
        coordinator_relays: Vec<String>,
        client_state: &[u8],
        cursor: i64,
        prev: Option<String>,
        issued_at_ms: i64,
    ) -> Self {
        use base64::Engine as _;
        Self {
            schema_version: SCHEMA_VERSION,
            doc_type: "group".into(),
            issued_at: issued_at_ms,
            prev,
            gid: gid.to_string(),
            coordinator: coordinator.to_string(),
            coordinator_relays,
            client_state: base64::engine::general_purpose::STANDARD.encode(client_state),
            cursor,
        }
    }

    /// The ts-mls `ClientState` bytes.
    pub fn client_state_bytes(&self) -> Result<Vec<u8>, MdError> {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD
            .decode(self.client_state.trim())
            .map_err(|_| MdError::Invalid("group document state is not base64".into()))
    }
}

impl MetaDocument {
    pub fn new(removed: Vec<Tombstone>, issued_at_ms: i64) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            doc_type: "meta".into(),
            issued_at: issued_at_ms,
            removed,
            last_resort_key_package: None,
        }
    }
}

impl Document {
    /// Reads a document's JSON. One of another schema version, or of a
    /// type that is neither, is refused.
    pub fn parse(json: &str) -> Result<Self, MdError> {
        let value: serde_json::Value = serde_json::from_str(json)
            .map_err(|_| MdError::Invalid("document is not JSON".into()))?;
        let version = value.get("schemaVersion").and_then(|v| v.as_u64());
        if version != Some(u64::from(SCHEMA_VERSION)) {
            return Err(MdError::Invalid(format!(
                "document schema version {version:?} is not {SCHEMA_VERSION}"
            )));
        }
        let invalid = |e: serde_json::Error| MdError::Invalid(format!("document: {e}"));
        match value.get("type").and_then(|v| v.as_str()) {
            Some("group") => Ok(Self::Group(serde_json::from_value(value).map_err(invalid)?)),
            Some("meta") => Ok(Self::Meta(serde_json::from_value(value).map_err(invalid)?)),
            other => Err(MdError::Invalid(format!("unknown document type {other:?}"))),
        }
    }

    pub fn to_json(&self) -> String {
        match self {
            Self::Group(doc) => serde_json::to_string(doc),
            Self::Meta(doc) => serde_json::to_string(doc),
        }
        .unwrap_or_default()
    }
}

/// A document's address: the SHA-256 of its sealed form, lowercase hex (6).
pub fn document_address(sealed: &str) -> String {
    hex::encode(Sha256::digest(sealed.as_bytes()))
}

/// Whether `bytes` fetched for `address` are what it names (6).
pub fn matches_address(address: &str, bytes: &[u8]) -> bool {
    hex::encode(Sha256::digest(bytes)).eq_ignore_ascii_case(address.trim())
}

impl DekSeal {
    /// Seals a document to the DEK (7).
    pub fn seal(&self, plaintext: &str) -> Result<String, MdError> {
        nip44::encrypt(plaintext, &self.conv_key).map_err(Into::into)
    }

    pub fn open(&self, sealed: &str) -> Result<String, MdError> {
        nip44::decrypt(sealed, &self.conv_key).map_err(Into::into)
    }
}

/// One live group document the tip lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TipGroupEntry {
    pub gid: String,
    pub address: String,
}

/// What a tip's sealed inner event says (6): the documents, the DEK when
/// there is one (a tip from before the DEK has none, and its documents are
/// sealed to the account's own key), and the servers they are kept on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TipContents {
    pub groups: Vec<TipGroupEntry>,
    pub meta: Option<String>,
    pub dek_private_key_hex: Option<String>,
    pub servers: Vec<String>,
}

impl TipContents {
    /// Reads the tags of an inner tip event. A tag this does not know is
    /// passed over; an address that is not 64 hex characters is dropped.
    pub fn from_tags(tags: &[Vec<String>]) -> Self {
        let mut out = Self::default();
        let is_address = |s: &str| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit());
        for tag in tags {
            match tag.first().map(String::as_str) {
                Some("x") if tag.len() >= 3 && is_address(&tag[1]) => {
                    let address = tag[1].to_ascii_lowercase();
                    match (tag[2].as_str(), tag.get(3)) {
                        ("group", Some(gid)) if !gid.is_empty() => {
                            out.groups.retain(|g| &g.gid != gid);
                            out.groups.push(TipGroupEntry {
                                gid: gid.clone(),
                                address,
                            });
                        }
                        ("meta", _) => out.meta = Some(address),
                        _ => {}
                    }
                }
                Some("dek") if tag.len() >= 2 => out.dek_private_key_hex = Some(tag[1].clone()),
                Some("server") if tag.len() >= 2 && !out.servers.contains(&tag[1]) => {
                    out.servers.push(tag[1].clone());
                }
                _ => {}
            }
        }
        out
    }

    /// The tags of an inner tip event listing these.
    pub fn to_tags(&self) -> Vec<Vec<String>> {
        let mut tags: Vec<Vec<String>> = self
            .groups
            .iter()
            .map(|g| vec!["x".into(), g.address.clone(), "group".into(), g.gid.clone()])
            .collect();
        if let Some(meta) = &self.meta {
            tags.push(vec!["x".into(), meta.clone(), "meta".into()]);
        }
        if let Some(dek) = &self.dek_private_key_hex {
            tags.push(vec!["dek".into(), dek.clone()]);
        }
        for s in &self.servers {
            tags.push(vec!["server".into(), s.clone()]);
        }
        tags
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group_doc() -> GroupDocument {
        GroupDocument::new(
            "gid-1",
            &"c0".repeat(32),
            vec!["wss://relay.example".into()],
            b"state bytes",
            42,
            Some("ab".repeat(32)),
            1_700_000_000_000,
        )
    }

    #[test]
    fn a_group_document_reads_as_cordn_net_writes_it() {
        // Field names and the omitted `prev`, as JSON.stringify writes them.
        let json = format!(
            r#"{{"schemaVersion":1,"type":"group","gid":"g","coordinator":"{c}","issuedAt":5,"clientState":"AQI=","cursor":7,"extra":true}}"#,
            c = "c0".repeat(32)
        );
        let Document::Group(doc) = Document::parse(&json).unwrap() else {
            panic!("not a group document");
        };
        assert_eq!(doc.gid, "g");
        assert_eq!(doc.prev, None);
        assert!(doc.coordinator_relays.is_empty());
        assert_eq!(doc.client_state_bytes().unwrap(), vec![1, 2]);
        assert_eq!(doc.cursor, 7);
    }

    #[test]
    fn documents_round_trip_and_others_are_refused() {
        let group = Document::Group(group_doc());
        assert_eq!(Document::parse(&group.to_json()).unwrap(), group);
        let meta = Document::Meta(MetaDocument::new(
            vec![Tombstone {
                gid: "gone".into(),
                epoch: 9,
            }],
            1,
        ));
        assert_eq!(Document::parse(&meta.to_json()).unwrap(), meta);
        for bad in [
            r#"{"schemaVersion":2,"type":"group"}"#,
            r#"{"schemaVersion":1,"type":"other"}"#,
            r#"{"schemaVersion":1,"type":"group","gid":"g"}"#,
            "not json",
        ] {
            assert!(Document::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_sealed_document_is_addressed_by_its_sealed_bytes() {
        let dek = DekSeal::generate();
        let json = Document::Group(group_doc()).to_json();
        let sealed = dek.seal(&json).unwrap();
        let address = document_address(&sealed);
        assert!(matches_address(&address, sealed.as_bytes()));
        assert!(!matches_address(&address, b"something else"));
        assert_eq!(dek.open(&sealed).unwrap(), json);
        // Sealing again gives other bytes, so another address.
        assert_ne!(document_address(&dek.seal(&json).unwrap()), address);
        assert!(DekSeal::generate().open(&sealed).is_err());
    }

    #[test]
    fn a_tips_tags_give_its_documents_key_and_servers() {
        let contents = TipContents {
            groups: vec![
                TipGroupEntry {
                    gid: "one".into(),
                    address: "aa".repeat(32),
                },
                TipGroupEntry {
                    gid: "two".into(),
                    address: "bb".repeat(32),
                },
            ],
            meta: Some("cc".repeat(32)),
            dek_private_key_hex: Some("11".repeat(32)),
            servers: vec!["https://a.example".into(), "https://b.example".into()],
        };
        let mut tags = contents.to_tags();
        tags.push(vec!["alt".into(), "anything".into()]);
        tags.push(vec![
            "x".into(),
            "not-hex".into(),
            "group".into(),
            "bad".into(),
        ]);
        assert_eq!(TipContents::from_tags(&tags), contents);
        // A tip from before the DEK.
        let legacy = TipContents::from_tags(&[vec!["x".into(), "dd".repeat(32), "meta".into()]]);
        assert_eq!(legacy.dek_private_key_hex, None);
        assert_eq!(legacy.meta, Some("dd".repeat(32)));
    }
}
