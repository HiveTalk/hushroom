//! MLS extensions, `AppDataDictionary` (0x0006), `LastResort` (component 0x0004 / ext 0x000A),
//! and `GroupMetadataCodec` (0xC04D, version 1).

use crate::mls::tls::{TlsEncode, TlsError, TlsReader, TlsWriter};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const RATCHET_TREE_EXTENSION_TYPE: u16 = 0x0002;
pub const REQUIRED_CAPABILITIES_EXTENSION_TYPE: u16 = 0x0003;
pub const EXTERNAL_PUB_EXTENSION_TYPE: u16 = 0x0004;
pub const APP_DATA_DICTIONARY_EXTENSION_TYPE: u16 = 0x0006;
pub const LAST_RESORT_DRAFT_EXTENSION_TYPE: u16 = 0x000A;
pub const GROUP_METADATA_EXTENSION_TYPE: u16 = 0xC04D;

pub const LAST_RESORT_COMPONENT_ID: u16 = 0x0004;
pub const APP_COMPONENTS_COMPONENT_ID: u16 = 0x0001;
pub const ACCOUNT_IDENTITY_PROOF_COMPONENT_ID: u16 = 0x8009;

pub const DEFAULT_RFC_EXTENSION_TYPES: &[u16] = &[0x0001, 0x0002, 0x0003, 0x0004, 0x0005];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Extension {
    pub extension_type: u16,
    pub extension_data: Vec<u8>,
}

impl TlsEncode for Extension {
    fn encode_tls(&self, w: &mut TlsWriter) {
        w.put_u16(self.extension_type);
        w.put_opaque_varint(&self.extension_data);
    }
}

impl Extension {
    pub fn decode_tls(r: &mut TlsReader<'_>) -> Result<Self, TlsError> {
        Ok(Self {
            extension_type: r.read_u16()?,
            extension_data: r.read_opaque_varint()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComponentData {
    pub component_id: u16,
    pub data: Vec<u8>,
}

impl TlsEncode for ComponentData {
    fn encode_tls(&self, w: &mut TlsWriter) {
        w.put_u16(self.component_id);
        w.put_opaque_varint(&self.data);
    }
}

impl ComponentData {
    pub fn decode_tls(r: &mut TlsReader<'_>) -> Result<Self, TlsError> {
        Ok(Self {
            component_id: r.read_u16()?,
            data: r.read_opaque_varint()?,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AppDataDictionary {
    pub entries: Vec<ComponentData>,
}

impl TlsEncode for AppDataDictionary {
    fn encode_tls(&self, w: &mut TlsWriter) {
        w.put_vector_varint(&self.entries);
    }
}

impl AppDataDictionary {
    pub fn new(mut entries: Vec<ComponentData>) -> Result<Self, String> {
        entries.sort_by_key(|e| e.component_id);
        for pair in entries.windows(2) {
            if pair[0].component_id == pair[1].component_id {
                return Err(format!(
                    "AppDataDictionary duplicate component 0x{:04x}",
                    pair[0].component_id
                ));
            }
        }
        Ok(Self { entries })
    }

    pub fn decode_tls(r: &mut TlsReader<'_>) -> Result<Self, TlsError> {
        let entries = r.read_vector_varint(ComponentData::decode_tls)?;
        for pair in entries.windows(2) {
            if pair[0].component_id >= pair[1].component_id {
                return Err(TlsError::InvalidValue(format!(
                    "AppDataDictionary out of order or duplicate component 0x{:04x} >= 0x{:04x}",
                    pair[0].component_id, pair[1].component_id
                )));
            }
        }
        Ok(Self { entries })
    }

    pub fn from_extensions(exts: &[Extension]) -> Result<Option<Self>, TlsError> {
        let Some(ext) = exts
            .iter()
            .find(|e| e.extension_type == APP_DATA_DICTIONARY_EXTENSION_TYPE)
        else {
            return Ok(None);
        };
        let mut r = TlsReader::new(&ext.extension_data);
        let dict = Self::decode_tls(&mut r)?;
        if r.has_remaining() {
            return Err(TlsError::TrailingBytes(r.remaining()));
        }
        Ok(Some(dict))
    }

    pub fn to_extension(&self) -> Extension {
        Extension {
            extension_type: APP_DATA_DICTIONARY_EXTENSION_TYPE,
            extension_data: self.to_tls_bytes(),
        }
    }

    pub fn contains(&self, component_id: u16) -> bool {
        self.entries.iter().any(|e| e.component_id == component_id)
    }

    pub fn get(&self, component_id: u16) -> Option<&[u8]> {
        self.entries
            .iter()
            .find(|e| e.component_id == component_id)
            .map(|e| e.data.as_slice())
    }

    pub fn with(&self, component_id: u16, data: Vec<u8>) -> Self {
        let mut entries: Vec<_> = self
            .entries
            .iter()
            .filter(|e| e.component_id != component_id)
            .cloned()
            .collect();
        entries.push(ComponentData { component_id, data });
        entries.sort_by_key(|e| e.component_id);
        Self { entries }
    }

    pub fn without(&self, component_id: u16) -> Self {
        Self {
            entries: self
                .entries
                .iter()
                .filter(|e| e.component_id != component_id)
                .cloned()
                .collect(),
        }
    }
}

pub fn last_resort_extension() -> Extension {
    AppDataDictionary {
        entries: vec![ComponentData {
            component_id: LAST_RESORT_COMPONENT_ID,
            data: Vec::new(),
        }],
    }
    .to_extension()
}

pub fn is_last_resort_extensions(exts: &[Extension]) -> bool {
    if exts
        .iter()
        .any(|e| e.extension_type == LAST_RESORT_DRAFT_EXTENSION_TYPE)
    {
        return true;
    }
    if let Ok(Some(dict)) = AppDataDictionary::from_extensions(exts) {
        return dict
            .entries
            .iter()
            .any(|e| e.component_id == LAST_RESORT_COMPONENT_ID && e.data.is_empty());
    }
    false
}

/// Cordn Account Identity Proof (component `0x8009` inside LeafNode `0x0006` `app_data_dictionary`).
/// Exactly 104 bytes: `signer_pubkey[32] || created_at (u64 be)[8] || signature[64]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CordnAccountIdentityProof {
    pub signer_pubkey: [u8; 32],
    pub created_at: u64,
    pub signature: [u8; 64],
}

impl CordnAccountIdentityProof {
    pub const LEN: usize = 104;

    pub fn to_bytes(&self) -> [u8; Self::LEN] {
        let mut out = [0u8; Self::LEN];
        out[..32].copy_from_slice(&self.signer_pubkey);
        out[32..40].copy_from_slice(&self.created_at.to_be_bytes());
        out[40..104].copy_from_slice(&self.signature);
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() != Self::LEN {
            return Err(format!(
                "Account identity proof invalid length: expected {}, got {}",
                Self::LEN,
                bytes.len()
            ));
        }
        let mut signer_pubkey = [0u8; 32];
        signer_pubkey.copy_from_slice(&bytes[..32]);
        let created_at = u64::from_be_bytes(
            bytes[32..40]
                .try_into()
                .map_err(|e: std::array::TryFromSliceError| e.to_string())?,
        );
        // Spec §3.1, §5: integer range 1 .. 2^53 - 1
        if created_at == 0 || created_at > (1u64 << 53) - 1 {
            return Err(format!(
                "Account identity proof created_at out of range: {created_at}"
            ));
        }
        let mut signature = [0u8; 64];
        signature.copy_from_slice(&bytes[40..104]);
        Ok(Self {
            signer_pubkey,
            created_at,
            signature,
        })
    }
}

/// Encodes a list of component IDs into TLS `ComponentsList` (varBytes of ascending unique uint16).
pub fn encode_app_components(mut component_ids: Vec<u16>) -> Vec<u8> {
    component_ids.sort_unstable();
    component_ids.dedup();
    let mut w = TlsWriter::default();
    w.put_vector_varint_fn(|inner| {
        for &id in &component_ids {
            inner.put_u16(id);
        }
    });
    w.into_bytes()
}

/// Decodes TLS `ComponentsList` into component IDs.
pub fn decode_app_components(data: &[u8]) -> Result<Vec<u16>, TlsError> {
    let mut r = TlsReader::new(data);
    let ids = r.read_vector_varint(|sub| sub.read_u16())?;
    if r.has_remaining() {
        return Err(TlsError::TrailingBytes(r.remaining()));
    }
    Ok(ids)
}

/// Reconstructs the canonical Nostr event hash (NIP-01 ID) for kind 450 account identity proof:
/// `[0, pubkey_hex, created_at, 450, [["component","0x8009"],["ciphersuite","0x0001"],["signature_scheme","0x0807"],["mls_signature_key", mls_sig_hex]], "Authorize this MLS leaf key for my account"]`
pub fn account_identity_proof_event_id(
    account_pubkey: &[u8; 32],
    created_at: u64,
    leaf_signature_key: &[u8; 32],
) -> [u8; 32] {
    let pk_hex = hex::encode(account_pubkey);
    let leaf_sig_hex = hex::encode(leaf_signature_key);
    let serialized = format!(
        r#"[0,"{}",{},450,[["component","0x8009"],["ciphersuite","0x0001"],["signature_scheme","0x0807"],["mls_signature_key","{}"]],"Authorize this MLS leaf key for my account"]"#,
        pk_hex, created_at, leaf_sig_hex
    );
    crate::mls::crypto::sha256(serialized.as_bytes())
}

/// Creates a BIP-340 signed account identity proof with the local Nostr keys.
pub fn create_account_identity_proof(
    keys: &crate::nostr::keys::NostrKeys,
    leaf_signature_key: &[u8; 32],
    created_at: u64,
) -> Result<CordnAccountIdentityProof, String> {
    if created_at == 0 || created_at > (1u64 << 53) - 1 {
        return Err(format!("created_at out of range: {created_at}"));
    }
    let msg32 =
        account_identity_proof_event_id(keys.public_key_bytes(), created_at, leaf_signature_key);
    let sig = keys.sign_schnorr(&msg32, None).map_err(|e| e.to_string())?;
    Ok(CordnAccountIdentityProof {
        signer_pubkey: *keys.public_key_bytes(),
        created_at,
        signature: sig,
    })
}

/// Embeds an account identity proof into an existing extension list's `0x0006` dictionary,
/// ensuring `0x8009` is also listed under `0x0001` (`app_components`).
pub fn build_leaf_app_data_dictionary_with_proof(
    existing_exts: &[Extension],
    proof: &CordnAccountIdentityProof,
) -> Vec<Extension> {
    let mut dict = AppDataDictionary::from_extensions(existing_exts)
        .ok()
        .flatten()
        .unwrap_or_default();

    dict = dict.with(
        ACCOUNT_IDENTITY_PROOF_COMPONENT_ID,
        proof.to_bytes().to_vec(),
    );

    let mut comps = dict
        .get(APP_COMPONENTS_COMPONENT_ID)
        .and_then(|d| decode_app_components(d).ok())
        .unwrap_or_default();
    if !comps.contains(&ACCOUNT_IDENTITY_PROOF_COMPONENT_ID) {
        comps.push(ACCOUNT_IDENTITY_PROOF_COMPONENT_ID);
        comps.sort_unstable();
    }
    dict = dict.with(APP_COMPONENTS_COMPONENT_ID, encode_app_components(comps));

    let mut exts: Vec<Extension> = existing_exts
        .iter()
        .filter(|e| e.extension_type != APP_DATA_DICTIONARY_EXTENSION_TYPE)
        .cloned()
        .collect();
    exts.push(dict.to_extension());
    exts
}

/// Extracts the account identity proof from a LeafNode, if present and well-formed.
pub fn get_leaf_account_identity_proof(
    leaf: &crate::mls::tree::LeafNode,
) -> Option<CordnAccountIdentityProof> {
    let dict = AppDataDictionary::from_extensions(&leaf.extensions).ok()??;
    let proof_bytes = dict.get(ACCOUNT_IDENTITY_PROOF_COMPONENT_ID)?;
    CordnAccountIdentityProof::from_bytes(proof_bytes).ok()
}

/// Verifies whether a LeafNode has a valid account identity proof matching its credential.
pub fn verify_leaf_account_identity_proof(leaf: &crate::mls::tree::LeafNode) -> bool {
    let Some(claimed_pk_hex) = leaf.credential.identity_hex() else {
        return false;
    };
    let Ok(claimed_pk_bytes) = hex::decode(&claimed_pk_hex) else {
        return false;
    };
    if claimed_pk_bytes.len() != 32 || leaf.signature_key.len() != 32 {
        return false;
    }
    let Some(proof) = get_leaf_account_identity_proof(leaf) else {
        return false;
    };
    if proof.signer_pubkey != claimed_pk_bytes.as_slice() {
        return false;
    }
    let leaf_sig_key: &[u8; 32] = match leaf.signature_key.as_slice().try_into() {
        Ok(k) => k,
        Err(_) => return false,
    };
    let msg32 =
        account_identity_proof_event_id(&proof.signer_pubkey, proof.created_at, leaf_sig_key);
    crate::nostr::keys::verify_schnorr(&proof.signature, &msg32, &proof.signer_pubkey)
}

/// Cordn `GroupMetadata` extension (`0xC04D`). Empty `admin_pubkeys` = egalitarian group.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupMetadata {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(rename = "adminPubkeys", default)]
    pub admin_pubkeys: Vec<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(rename = "imageUrl", default)]
    pub image_url: Option<String>,
    /// The fields after `image_url`, as they came: `coordinator_routing`,
    /// which current Cordn clients always write, and any a later version
    /// adds (Cordn spec/01 section 4). They are not read here, and an edit
    /// writes them back as they were.
    #[serde(skip)]
    pub trailing: Vec<u8>,
}

impl GroupMetadata {
    pub fn is_admin(&self, identity_hex: &str) -> bool {
        if self.admin_pubkeys.is_empty() {
            return true;
        }
        let target = identity_hex.trim().to_ascii_lowercase();
        self.admin_pubkeys
            .iter()
            .any(|a| a.trim().to_ascii_lowercase() == target)
    }

    pub fn encode(&self) -> Result<Vec<u8>, String> {
        let admins: Vec<String> = self
            .admin_pubkeys
            .iter()
            .map(|a| a.trim().to_ascii_lowercase())
            .collect();
        let uniq: HashSet<&String> = admins.iter().collect();
        if uniq.len() != admins.len() {
            return Err("Group metadata admin pubkeys must not contain duplicates".into());
        }
        let mut admin_bytes = Vec::with_capacity(admins.len() * 32);
        for hex_pk in &admins {
            let b =
                hex::decode(hex_pk).map_err(|_| format!("Invalid admin pubkey hex: {hex_pk}"))?;
            if b.len() != 32 {
                return Err(format!("Invalid admin pubkey len: {hex_pk}"));
            }
            admin_bytes.extend_from_slice(&b);
        }
        let mut out = Vec::with_capacity(64);
        let push_u16 = |buf: &mut Vec<u8>, v: u16| buf.extend_from_slice(&v.to_be_bytes());
        let push_field = |buf: &mut Vec<u8>, data: &[u8]| -> Result<(), String> {
            let len = u16::try_from(data.len()).map_err(|_| "field too long".to_string())?;
            buf.extend_from_slice(&len.to_be_bytes());
            buf.extend_from_slice(data);
            Ok(())
        };
        push_u16(&mut out, 1);
        push_field(&mut out, self.name.trim().as_bytes())?;
        push_field(
            &mut out,
            self.description
                .as_deref()
                .map(str::trim)
                .unwrap_or("")
                .as_bytes(),
        )?;
        push_field(&mut out, &admin_bytes)?;
        push_field(
            &mut out,
            self.icon.as_deref().map(str::trim).unwrap_or("").as_bytes(),
        )?;
        push_field(
            &mut out,
            self.image_url
                .as_deref()
                .map(str::trim)
                .unwrap_or("")
                .as_bytes(),
        )?;
        out.extend_from_slice(&self.trailing);
        Ok(out)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        let mut at = 0usize;
        let read_u16 = |pos: &mut usize| -> Result<u16, String> {
            if *pos + 2 > bytes.len() {
                return Err("Invalid Cordn metadata: unexpected end of data".into());
            }
            let v = u16::from_be_bytes([bytes[*pos], bytes[*pos + 1]]);
            *pos += 2;
            Ok(v)
        };
        let read_field = |pos: &mut usize| -> Result<&[u8], String> {
            let n = usize::from(read_u16(pos)?);
            if *pos + n > bytes.len() {
                return Err("Invalid Cordn metadata: field exceeds payload length".into());
            }
            let slice = &bytes[*pos..*pos + n];
            *pos += n;
            Ok(slice)
        };
        let version = read_u16(&mut at)?;
        if version != 1 {
            return Err(format!("Unsupported Cordn metadata version: {version}"));
        }
        let read_str = |pos: &mut usize| -> Result<String, String> {
            let f = read_field(pos)?;
            std::str::from_utf8(f)
                .map(|s| s.trim().to_string())
                .map_err(|_| "Invalid UTF-8 in metadata".to_string())
        };
        let name = read_str(&mut at)?;
        let desc = read_str(&mut at)?;
        let admin_bytes = read_field(&mut at)?;
        let icon = read_str(&mut at)?;
        let image_url = read_str(&mut at)?;
        // Later fields are appended and kept unread. The first of them must
        // still be a whole field, as the reference decoder requires.
        let trailing = bytes[at..].to_vec();
        if !trailing.is_empty() {
            read_field(&mut at)?;
        }
        if !admin_bytes.len().is_multiple_of(32) {
            return Err("Invalid Cordn metadata: admin pubkeys not 32-byte multiples".into());
        }
        let mut admin_pubkeys = Vec::new();
        for chunk in admin_bytes.as_chunks::<32>().0 {
            let hex_pk = hex::encode(chunk);
            if !admin_pubkeys.contains(&hex_pk) {
                admin_pubkeys.push(hex_pk);
            }
        }
        Ok(Self {
            name,
            description: (!desc.is_empty()).then_some(desc),
            admin_pubkeys,
            icon: (!icon.is_empty()).then_some(icon),
            image_url: (!image_url.is_empty()).then_some(image_url),
            trailing,
        })
    }

    pub fn to_extension(&self) -> Result<Extension, String> {
        Ok(Extension {
            extension_type: GROUP_METADATA_EXTENSION_TYPE,
            extension_data: self.encode()?,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RequiredCapabilities {
    pub extension_types: Vec<u16>,
    pub proposal_types: Vec<u16>,
    pub credential_types: Vec<u16>,
}

impl RequiredCapabilities {
    pub fn from_extensions(exts: &[Extension]) -> Option<Self> {
        let ext = exts
            .iter()
            .find(|e| e.extension_type == REQUIRED_CAPABILITIES_EXTENSION_TYPE)?;
        let mut r = TlsReader::new(&ext.extension_data);
        let read_u16_vec = |rd: &mut TlsReader<'_>| -> Result<Vec<u16>, TlsError> {
            let raw = rd.read_opaque_varint()?;
            let mut sub = TlsReader::new(&raw);
            let mut out = Vec::new();
            while sub.has_remaining() {
                out.push(sub.read_u16()?);
            }
            Ok(out)
        };
        let extension_types = read_u16_vec(&mut r).ok()?;
        let proposal_types = read_u16_vec(&mut r).ok()?;
        let credential_types = read_u16_vec(&mut r).ok()?;
        Some(Self {
            extension_types,
            proposal_types,
            credential_types,
        })
    }
}
