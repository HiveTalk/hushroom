//! Staircase Multi-Device Tip (`kind: 30078` / `178`), `DekSeal`, `TipDocKeys`, and
//! `FolderSync` (`salt = "hushroom/folders/v1"`; Staircase and Hushroom up to 0.0.7 use `staircase/folders/v1`).

use crate::nostr::event::NostrEvent;
use crate::nostr::keys::NostrKeys;
use crate::nostr::nip44::{self, Nip44Error};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use hkdf::Hkdf;
use serde_json::json;
use sha2::Sha256;
use thiserror::Error;
use zeroize::{Zeroize, ZeroizeOnDrop};

pub use crate::nostr::nip19::Naddr;

pub const TIP_OUTER_KIND: u16 = 30078;
pub const TIP_INNER_KIND: u16 = 178;
/// What the keys to an account's folder list are derived with.
pub const FOLDER_SALT: &str = "hushroom/folders/v1";
/// The same up to 0.0.7, which is also what the Staircase app derives them
/// with. A list found only under it is read once; nothing is written there.
pub const FOLDER_SALT_BEFORE: &str = "staircase/folders/v1";
pub const SIGNING_ALT: &str = "private index that lets your other devices find the same chats";

/// What a pairing connection string carries: where the multi-device tip is, and the
/// private key that opens it. Treat the string and this as secrets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectionPayload {
    pub naddr: Naddr,
    pub ephemeral_private_key_hex: String,
}

pub fn encode_connection_string(naddr: &Naddr, ephemeral_private_key_hex: &str) -> Option<String> {
    let encoded_naddr = naddr.encode()?;
    let payload = json!({
        "naddr": encoded_naddr,
        "ephemeralPrivateKey": ephemeral_private_key_hex,
    })
    .to_string();
    Some(B64.encode(payload.as_bytes()))
}

/// The scheme a pairing code may be pasted with. Devices show the bare code;
/// Hushroom's own pairing field used to ask for it with this in front.
const CONNECTION_SCHEMES: [&str; 2] = ["nostr+md://", "nostr+md:"];

/// A pairing code as its devices write it: without the scheme and the
/// whitespace it may have been pasted with.
pub fn bare_connection_string(s: &str) -> &str {
    let s = s.trim();
    for scheme in CONNECTION_SCHEMES {
        if let Some(head) = s.get(..scheme.len())
            && head.eq_ignore_ascii_case(scheme)
        {
            return s[scheme.len()..].trim();
        }
    }
    s
}

pub fn decode_connection_string(s: &str) -> Result<ConnectionPayload, String> {
    let decoded = B64
        .decode(bare_connection_string(s).as_bytes())
        .map_err(|_| {
            "That isn't a pairing code: copy it whole from the other device".to_string()
        })?;
    let json_text = String::from_utf8(decoded)
        .map_err(|_| "Connection string is not UTF-8 JSON".to_string())?;
    let val: serde_json::Value = serde_json::from_str(&json_text)
        .map_err(|_| "Connection string is not JSON".to_string())?;
    let naddr_text = val
        .get("naddr")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Connection string is missing the naddr or ephemeral key".to_string())?;
    let ephem_hex = val
        .get("ephemeralPrivateKey")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Connection string is missing the naddr or ephemeral key".to_string())?;
    let naddr = Naddr::decode(naddr_text)
        .ok_or_else(|| "Connection string naddr is invalid".to_string())?;
    if naddr.kind != u32::from(TIP_OUTER_KIND) {
        return Err("Connection string naddr does not point at a multi-device tip".to_string());
    }
    let key_bytes = hex::decode(ephem_hex.trim())
        .map_err(|_| "Connection string ephemeral key is invalid".to_string())?;
    if key_bytes.len() != 32 {
        return Err("Connection string ephemeral key is invalid".to_string());
    }
    Ok(ConnectionPayload {
        naddr,
        ephemeral_private_key_hex: ephem_hex.trim().to_ascii_lowercase(),
    })
}

#[derive(Debug, Error)]
pub enum MdError {
    #[error("multi-device data is invalid: {0}")]
    Invalid(String),
    #[error("document unseal failed: {0}")]
    Crypto(String),
}

impl From<Nip44Error> for MdError {
    fn from(e: Nip44Error) -> Self {
        Self::Crypto(e.to_string())
    }
}

/// NIP-44 v2 self-seal to the DEK's own pubkey (`cordn` multi-device spec §7).
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct DekSeal {
    dek_secret: [u8; 32],
    #[zeroize(skip)]
    dek_pubkey_hex: String,
    conv_key: [u8; 32],
}

impl DekSeal {
    pub fn generate() -> Self {
        let keys = NostrKeys::generate();
        let sec = *keys.secret_bytes();
        Self::from_secret_bytes(sec).expect("generated NostrKeys always valid")
    }

    pub fn from_secret_bytes(dek_secret: [u8; 32]) -> Result<Self, MdError> {
        let keys = NostrKeys::from_secret_bytes(dek_secret)
            .map_err(|e| MdError::Invalid(e.to_string()))?;
        let conv_key = nip44::conversation_key(&dek_secret, keys.public_key_bytes())?;
        Ok(Self {
            dek_secret,
            dek_pubkey_hex: keys.public_key_hex().to_string(),
            conv_key,
        })
    }

    pub fn from_secret_hex(hex_str: &str) -> Result<Self, MdError> {
        let raw = hex::decode(hex_str.trim())
            .map_err(|_| MdError::Invalid("DEK secret is not valid hex".into()))?;
        let arr: [u8; 32] = raw
            .try_into()
            .map_err(|_| MdError::Invalid("DEK secret must be 32 bytes".into()))?;
        Self::from_secret_bytes(arr)
    }

    pub fn dek_private_key_hex(&self) -> String {
        hex::encode(self.dek_secret)
    }

    pub fn dek_pubkey_hex(&self) -> &str {
        &self.dek_pubkey_hex
    }
}

/// Zero-prompt HKDF-derived keys for tip-shaped companion documents (`FolderSync`),
/// matching Staircase `TipDocKeys` (`TipDocTransport.kt`).
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct TipDocKeys {
    author: NostrKeys,
    #[zeroize(skip)]
    pub d_tag: String,
    conv_key: [u8; 32],
}

impl TipDocKeys {
    pub fn derive(dek_private_key_hex: &str, salt: &str) -> Option<Self> {
        let dek = hex::decode(dek_private_key_hex.trim()).ok()?;
        if dek.len() != 32 {
            return None;
        }
        let (_, hk) = Hkdf::<Sha256>::extract(Some(salt.as_bytes()), &dek);
        let expand32 = |label: &str| -> Option<[u8; 32]> {
            let mut okm = [0u8; 32];
            hk.expand(label.as_bytes(), &mut okm).ok()?;
            Some(okm)
        };
        let secret_key = |base: &str| -> Option<NostrKeys> {
            (0..8u8).find_map(|i| {
                let mut bytes = expand32(&format!("{base}/{i}"))?;
                let res = NostrKeys::from_secret_bytes(bytes).ok();
                bytes.zeroize();
                res
            })
        };
        let author = secret_key("author")?;
        let seal_keys = secret_key("seal")?;
        let d_raw = expand32("d")?;
        let d_tag = hex::encode(&d_raw[..16]);
        let conv_key =
            nip44::conversation_key(seal_keys.secret_bytes(), seal_keys.public_key_bytes()).ok()?;
        Some(Self {
            author,
            d_tag,
            conv_key,
        })
    }

    pub fn author_pubkey_hex(&self) -> &str {
        self.author.public_key_hex()
    }

    pub fn seal(&self, plaintext: &str) -> Result<String, MdError> {
        nip44::encrypt(plaintext, &self.conv_key).map_err(Into::into)
    }

    pub fn open(&self, payload: &str) -> Result<String, MdError> {
        nip44::decrypt(payload, &self.conv_key).map_err(Into::into)
    }

    pub fn build_event(
        &self,
        created_at: i64,
        kind: u16,
        plaintext: &str,
    ) -> Result<NostrEvent, MdError> {
        let sealed = self.seal(plaintext)?;
        NostrEvent::build_signed(
            &self.author,
            created_at,
            kind,
            vec![vec!["d".into(), self.d_tag.clone()]],
            sealed,
        )
        .map_err(|e| MdError::Invalid(e.to_string()))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedTipDek {
    pub dek_private_key_hex: String,
    pub relays: Vec<String>,
    pub servers: Vec<String>,
}

pub struct Tip;

impl Tip {
    /// Builds an owner-signed inner kind `178` tip + owner->owner NIP-44 outer kind `30078` event
    /// so paired devices (Staircase / Umbra Android) can discover the shared DEK & folder sync relays.
    pub fn build_outer_dek_tip(
        owner: &NostrKeys,
        ephemeral_keys: &NostrKeys,
        d_tag: &str,
        dek_private_key_hex: &str,
        servers: &[String],
        now_secs: i64,
    ) -> Result<NostrEvent, MdError> {
        let mut tags = vec![vec!["dek".into(), dek_private_key_hex.to_string()]];
        for s in servers {
            tags.push(vec!["server".into(), s.clone()]);
        }
        tags.push(vec!["alt".into(), SIGNING_ALT.to_string()]);
        let inner = NostrEvent::build_signed(owner, now_secs, TIP_INNER_KIND, tags, "")
            .map_err(|e| MdError::Invalid(e.to_string()))?;
        let sealed =
            owner.nip44_encrypt(owner.public_key_bytes(), &inner.serialize_for_client())?;
        NostrEvent::build_signed(
            ephemeral_keys,
            now_secs,
            TIP_OUTER_KIND,
            vec![vec!["d".into(), d_tag.to_string()]],
            sealed,
        )
        .map_err(|e| MdError::Invalid(e.to_string()))
    }

    pub async fn build_outer_dek_tip_with_signer(
        owner: &crate::nostr::signer::AccountSigner,
        ephemeral_keys: &NostrKeys,
        d_tag: &str,
        dek_private_key_hex: &str,
        servers: &[String],
        now_secs: i64,
    ) -> Result<NostrEvent, MdError> {
        let mut tags = vec![vec!["dek".into(), dek_private_key_hex.to_string()]];
        for s in servers {
            tags.push(vec!["server".into(), s.clone()]);
        }
        tags.push(vec!["alt".into(), SIGNING_ALT.to_string()]);
        let inner = owner
            .sign_event(now_secs, TIP_INNER_KIND, tags, "")
            .await
            .map_err(|e| MdError::Invalid(e.to_string()))?;
        let owner_pk32 = owner.pubkey_bytes();
        let sealed = owner
            .nip44_encrypt(&owner_pk32, &inner.serialize_for_client())
            .await
            .map_err(|e| MdError::Invalid(e.to_string()))?;
        NostrEvent::build_signed(
            ephemeral_keys,
            now_secs,
            TIP_OUTER_KIND,
            vec![vec!["d".into(), d_tag.to_string()]],
            sealed,
        )
        .map_err(|e| MdError::Invalid(e.to_string()))
    }

    /// Decrypts outer tip event with `owner`, verifies inner author/signature, and extracts the DEK.
    pub fn parse_dek_from_outer(outer: &NostrEvent, owner: &NostrKeys) -> Option<ParsedTipDek> {
        if outer.kind != TIP_OUTER_KIND {
            return None;
        }
        let inner_json = owner
            .nip44_decrypt(owner.public_key_bytes(), &outer.content)
            .ok()?;
        let inner = NostrEvent::parse_and_verify(&inner_json).ok()?;
        if !inner.pubkey.eq_ignore_ascii_case(owner.public_key_hex()) {
            return None;
        }
        Self::extract_dek_from_inner(&inner)
    }

    pub async fn parse_dek_from_outer_with_signer(
        outer: &NostrEvent,
        owner: &crate::nostr::signer::AccountSigner,
    ) -> Option<ParsedTipDek> {
        if outer.kind != TIP_OUTER_KIND {
            return None;
        }
        let owner_pk32 = owner.pubkey_bytes();
        let inner_json = owner
            .nip44_decrypt(&owner_pk32, &outer.content)
            .await
            .ok()?;
        let inner = NostrEvent::parse_and_verify(&inner_json).ok()?;
        if !inner.pubkey.eq_ignore_ascii_case(owner.pubkey_hex()) {
            return None;
        }
        Self::extract_dek_from_inner(&inner)
    }

    fn extract_dek_from_inner(inner: &NostrEvent) -> Option<ParsedTipDek> {
        let mut dek = None;
        let mut servers = Vec::new();
        for t in &inner.tags {
            if t.len() >= 2 && t[0] == "dek" {
                dek = Some(t[1].clone());
            } else if t.len() >= 2 && t[0] == "server" {
                servers.push(t[1].clone());
            }
        }
        Some(ParsedTipDek {
            dek_private_key_hex: dek?,
            relays: Vec::new(),
            servers,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tip_doc_keys_derive_deterministic_keys_and_roundtrip_seal() {
        let dek = "11".repeat(32);
        let a = TipDocKeys::derive(&dek, FOLDER_SALT).unwrap();
        let b = TipDocKeys::derive(&dek, FOLDER_SALT).unwrap();
        assert_eq!(a.d_tag, b.d_tag);
        assert_eq!(a.author_pubkey_hex(), b.author_pubkey_hex());
        let sealed = a.seal("{\"v\":1,\"folders\":[],\"chats\":[]}").unwrap();
        let opened = b.open(&sealed).unwrap();
        assert_eq!(opened, "{\"v\":1,\"folders\":[],\"chats\":[]}");
    }

    #[test]
    fn the_earlier_salt_gives_other_keys_that_still_open_what_was_sealed_with_them() {
        let dek = "11".repeat(32);
        let now = TipDocKeys::derive(&dek, FOLDER_SALT).unwrap();
        let before = TipDocKeys::derive(&dek, FOLDER_SALT_BEFORE).unwrap();
        // Another address and another author: the two do not meet on a relay.
        assert_ne!(now.d_tag, before.d_tag);
        assert_ne!(now.author_pubkey_hex(), before.author_pubkey_hex());
        // What an earlier release sealed is read with the earlier keys only.
        let sealed = before
            .seal("{\"v\":1,\"folders\":[],\"chats\":[]}")
            .unwrap();
        assert_eq!(
            before.open(&sealed).unwrap(),
            "{\"v\":1,\"folders\":[],\"chats\":[]}"
        );
        assert!(now.open(&sealed).is_err());
    }

    #[test]
    fn tip_outer_dek_tip_roundtrips_with_owner_keys() {
        let owner = NostrKeys::generate();
        let eph = NostrKeys::generate();
        let dek = DekSeal::generate();
        let outer = Tip::build_outer_dek_tip(
            &owner,
            &eph,
            "my-dtag",
            &dek.dek_private_key_hex(),
            &["https://newlay.relay.tools".into()],
            1_700_000_000,
        )
        .unwrap();
        let parsed = Tip::parse_dek_from_outer(&outer, &owner).unwrap();
        assert_eq!(parsed.dek_private_key_hex, dek.dek_private_key_hex());
    }

    #[test]
    fn connection_string_round_trip() {
        let naddr = Naddr {
            kind: u32::from(TIP_OUTER_KIND),
            pubkey_hex: "3b".repeat(32),
            identifier: "tip-d-tag".into(),
            relays: vec!["wss://relay.example".into()],
        };
        let cs = encode_connection_string(&naddr, &"1".repeat(64)).unwrap();
        let parsed = decode_connection_string(&cs).unwrap();
        assert_eq!(parsed.naddr, naddr);
        assert_eq!(parsed.ephemeral_private_key_hex, "1".repeat(64));
    }

    #[test]
    fn a_pairing_code_reads_with_its_scheme_and_spaces() {
        let naddr = Naddr {
            kind: u32::from(TIP_OUTER_KIND),
            pubkey_hex: "3b".repeat(32),
            identifier: "tip-d-tag".into(),
            relays: vec!["wss://relay.example".into()],
        };
        let cs = encode_connection_string(&naddr, &"1".repeat(64)).unwrap();
        for pasted in [
            format!("nostr+md://{cs}"),
            format!("  NOSTR+MD://{cs}\n"),
            format!("nostr+md:{cs}"),
            format!(" {cs} "),
        ] {
            assert_eq!(bare_connection_string(&pasted), cs);
            assert_eq!(decode_connection_string(&pasted).unwrap().naddr, naddr);
        }
        assert!(decode_connection_string("nostr+md://not a code").is_err());
    }
}
