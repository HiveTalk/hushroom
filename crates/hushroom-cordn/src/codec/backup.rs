//! `cordn-web-backup` v1 JSON document codec and PBKDF2/NIP-44 AES-256-GCM envelope.

use crate::nostr::NostrKeys;
use crate::nostr::bech32::normalize_pubkey;
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use pbkdf2::pbkdf2_hmac;
use rand::RngCore;
use serde_json::{Map, Value, json};
use sha2::Sha256;
use std::collections::BTreeMap;
use thiserror::Error;

pub const BACKUP_MAGIC: &str = "cordn-web-backup";
pub const SCHEMA_VERSION: i64 = 1;
pub const PBKDF2_ITERATIONS: u32 = 600_000;
pub const PBKDF2_HASH: &str = "SHA-256";
pub const SALT_BYTES: usize = 16;
pub const IV_BYTES: usize = 12;
pub const KEY_BYTES: usize = 32;
pub const KDF_PASSPHRASE: &str = "PBKDF2";
pub const KDF_NIP44: &str = "nip44";
pub const CIPHER_AES_GCM: &str = "AES-GCM";

#[derive(Debug, Error)]
pub enum BackupError {
    #[error("{0}")]
    Message(String),
}

/// The key of a backup file under which Hushroom's own part is written.
pub const EXTENSION_KEY: &str = "hushroom";

/// That key up to 0.0.7, which is also the one the Staircase app writes.
/// Read where the present one is absent, and never written.
pub const EXTENSION_KEY_BEFORE: &str = "staircase";

#[derive(Clone, Debug, PartialEq)]
pub struct BackupDocument {
    pub manifest: BackupManifest,
    pub accounts: Vec<BackupAccount>,
    pub active_account_id: Option<String>,
    pub coordinators: Vec<BackupCoordinator>,
    pub groups: Vec<BackupGroup>,
    /// What Hushroom keeps beside the reference format: the pairing and
    /// each group's extras. Written under [`EXTENSION_KEY`], and read from
    /// there or, in a backup made up to 0.0.7 or by the Staircase app, from
    /// [`EXTENSION_KEY_BEFORE`].
    pub extension: Option<BackupExtension>,
    pub extra: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BackupManifest {
    pub magic: String,
    pub schema_version: i64,
    pub created_at: i64,
    pub app_version: String,
    pub owner_pubkey: String,
    pub include_messages: bool,
    pub extra: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BackupAccount {
    pub id: String,
    pub kind: String,
    pub pubkey: String,
    pub raw: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BackupCoordinator {
    pub id: String,
    pub pubkey: String,
    pub label: String,
    pub relays: Vec<String>,
    pub is_default: bool,
    pub created_at: i64,
    pub raw: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BackupGroup {
    pub id: String,
    pub coordinator_key: String,
    pub created_at: i64,
    pub state_base64: String,
    pub last_cursor: i64,
    pub fetch_cursor: i64,
    pub join_epoch: String,
    pub status: Option<String>,
    pub metadata: Option<Map<String, Value>>,
    pub epoch_fingerprints: BTreeMap<String, String>,
    pub messages: Vec<BackupMessage>,
    pub raw: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BackupMessage {
    pub cursor: i64,
    pub created_at: i64,
    pub direction: String,
    pub sender: String,
    pub id: String,
    pub kind: i32,
    pub tags: Vec<Vec<String>>,
    pub content: String,
    pub media_key_base64: Option<String>,
    pub raw: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BackupExtension {
    pub format_version: i64,
    pub multi_device: Option<MultiDeviceBackup>,
    pub groups: BTreeMap<String, BackupGroupExtension>,
    pub extra: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MultiDeviceBackup {
    pub connection: String,
    pub blossom_servers: Vec<String>,
    pub extra: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BackupGroupExtension {
    pub extras: String,
    pub extra: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BackupLock {
    None,
    Passphrase,
    Nip44 { pubkey: String },
}

pub struct BackupCodec;

impl BackupCodec {
    pub fn encode(doc: &BackupDocument) -> Result<String, BackupError> {
        serde_json::to_string_pretty(&Self::encode_object(doc))
            .map_err(|e| BackupError::Message(format!("Failed to encode backup: {e}")))
    }

    pub fn encode_object(doc: &BackupDocument) -> Value {
        let mut root = doc.extra.clone();
        let mut manifest = doc.manifest.extra.clone();
        manifest.insert("magic".into(), Value::String(doc.manifest.magic.clone()));
        manifest.insert("schemaVersion".into(), json!(doc.manifest.schema_version));
        manifest.insert("createdAt".into(), json!(doc.manifest.created_at));
        manifest.insert(
            "appVersion".into(),
            Value::String(doc.manifest.app_version.clone()),
        );
        manifest.insert(
            "ownerPubkey".into(),
            Value::String(doc.manifest.owner_pubkey.clone()),
        );
        manifest.insert(
            "includeMessages".into(),
            json!(doc.manifest.include_messages),
        );
        manifest.insert("encrypted".into(), json!(false));

        root.insert("manifest".into(), Value::Object(manifest));
        root.insert(
            "accounts".into(),
            Value::Array(
                doc.accounts
                    .iter()
                    .map(|a| Value::Object(a.raw.clone()))
                    .collect(),
            ),
        );
        root.insert(
            "activeAccountId".into(),
            doc.active_account_id
                .as_ref()
                .map(|s| Value::String(s.clone()))
                .unwrap_or(Value::Null),
        );
        root.insert(
            "coordinators".into(),
            Value::Array(doc.coordinators.iter().map(encode_coordinator).collect()),
        );
        root.insert(
            "groups".into(),
            Value::Array(doc.groups.iter().map(encode_group).collect()),
        );
        if let Some(extension) = &doc.extension {
            root.insert(EXTENSION_KEY.into(), encode_extension(extension));
        }
        Value::Object(root)
    }

    pub fn decode(text: &str) -> Result<BackupDocument, BackupError> {
        let val: Value = serde_json::from_str(text)
            .map_err(|_| BackupError::Message("File is not valid JSON".into()))?;
        let root = val
            .as_object()
            .ok_or_else(|| BackupError::Message("Not a Cordn backup file".into()))?;
        Self::decode_object(root)
    }

    pub fn decode_object(root: &Map<String, Value>) -> Result<BackupDocument, BackupError> {
        let manifest_obj = root
            .get("manifest")
            .and_then(Value::as_object)
            .ok_or_else(|| BackupError::Message("Not a Cordn backup file".into()))?;
        if manifest_obj.get("magic").and_then(Value::as_str) != Some(BACKUP_MAGIC) {
            return Err(BackupError::Message("Not a Cordn backup file".into()));
        }
        let schema_version = manifest_obj
            .get("schemaVersion")
            .and_then(Value::as_i64)
            .unwrap_or(SCHEMA_VERSION);
        if schema_version > SCHEMA_VERSION {
            return Err(BackupError::Message(format!(
                "Backup schema v{schema_version} is newer than this client supports (v{SCHEMA_VERSION})"
            )));
        }

        let manifest = BackupManifest {
            magic: BACKUP_MAGIC.to_string(),
            schema_version,
            created_at: manifest_obj
                .get("createdAt")
                .and_then(Value::as_i64)
                .unwrap_or(0),
            app_version: manifest_obj
                .get("appVersion")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            owner_pubkey: manifest_obj
                .get("ownerPubkey")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            include_messages: manifest_obj
                .get("includeMessages")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            extra: without_keys(
                manifest_obj,
                &[
                    "magic",
                    "schemaVersion",
                    "createdAt",
                    "appVersion",
                    "ownerPubkey",
                    "includeMessages",
                    "encrypted",
                ],
            ),
        };

        let accounts = root
            .get("accounts")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| {
                        let o = v.as_object()?;
                        let pubkey = o.get("pubkey").and_then(Value::as_str)?.to_string();
                        Some(BackupAccount {
                            id: o
                                .get("id")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string(),
                            kind: o
                                .get("type")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string(),
                            pubkey,
                            raw: o.clone(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();

        let coordinators = root
            .get("coordinators")
            .and_then(Value::as_array)
            .map(|arr| arr.iter().filter_map(decode_coordinator).collect())
            .unwrap_or_default();

        let groups = root
            .get("groups")
            .and_then(Value::as_array)
            .map(|arr| arr.iter().filter_map(decode_group).collect())
            .unwrap_or_default();

        // One key or the other; where a file has both, the present one.
        let extension = root
            .get(EXTENSION_KEY)
            .and_then(Value::as_object)
            .or_else(|| root.get(EXTENSION_KEY_BEFORE).and_then(Value::as_object))
            .map(decode_extension);

        Ok(BackupDocument {
            manifest,
            accounts,
            active_account_id: root
                .get("activeAccountId")
                .and_then(Value::as_str)
                .map(str::to_string),
            coordinators,
            groups,
            extension,
            extra: without_keys(
                root,
                &[
                    "manifest",
                    "accounts",
                    "activeAccountId",
                    "coordinators",
                    "groups",
                    EXTENSION_KEY,
                    EXTENSION_KEY_BEFORE,
                ],
            ),
        })
    }
}

pub struct BackupEnvelope;

impl BackupEnvelope {
    pub fn is_encrypted(text: &str) -> bool {
        Self::lock_kind(text) != BackupLock::None
    }

    pub fn lock_kind(text: &str) -> BackupLock {
        let Ok(Value::Object(root)) = serde_json::from_str::<Value>(text) else {
            return BackupLock::None;
        };
        if root.get("magic").and_then(Value::as_str) != Some(BACKUP_MAGIC) {
            return BackupLock::None;
        }
        if root.get("encrypted").and_then(Value::as_bool) != Some(true) {
            return BackupLock::None;
        }
        let kdf = root.get("kdf").and_then(Value::as_object);
        match kdf.and_then(|k| k.get("algorithm")).and_then(Value::as_str) {
            Some(KDF_NIP44) => BackupLock::Nip44 {
                pubkey: kdf
                    .and_then(|k| k.get("pubkey"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            },
            _ => BackupLock::Passphrase,
        }
    }

    pub fn seal_with_passphrase(plain: &str, passphrase: &str) -> Result<String, BackupError> {
        let mut salt = [0u8; SALT_BYTES];
        let mut iv = [0u8; IV_BYTES];
        rand::rng().fill_bytes(&mut salt);
        rand::rng().fill_bytes(&mut iv);
        let mut key = [0u8; KEY_BYTES];
        pbkdf2_hmac::<Sha256>(passphrase.as_bytes(), &salt, PBKDF2_ITERATIONS, &mut key);
        let ciphertext = aes_gcm_encrypt(&key, &iv, plain.as_bytes())?;
        envelope_json(
            &iv,
            &ciphertext,
            json!({
                "algorithm": KDF_PASSPHRASE,
                "hash": PBKDF2_HASH,
                "iterations": PBKDF2_ITERATIONS,
                "salt": B64.encode(salt),
            }),
        )
    }

    pub fn open_with_passphrase(text: &str, passphrase: &str) -> Result<String, BackupError> {
        let root: Map<String, Value> = serde_json::from_str(text)
            .map_err(|_| BackupError::Message("File is not valid JSON".into()))?;
        let kdf = require_supported(&root, KDF_PASSPHRASE)?;
        let salt = decode_b64_field(kdf, "salt")?;
        let iterations = kdf
            .get("iterations")
            .and_then(Value::as_u64)
            .map(|n| n as u32)
            .unwrap_or(PBKDF2_ITERATIONS);
        let mut key = [0u8; KEY_BYTES];
        pbkdf2_hmac::<Sha256>(passphrase.as_bytes(), &salt, iterations, &mut key);
        decrypt_envelope(&root, &key, "Wrong passphrase or corrupted backup")
    }

    pub fn seal_with_signer(
        plain: &str,
        signer: &NostrKeys,
        pubkey_hex: &str,
    ) -> Result<String, BackupError> {
        let target_hex = normalize_pubkey(pubkey_hex).ok_or_else(|| {
            BackupError::Message(format!("Not a 32-byte public key: {pubkey_hex}"))
        })?;
        let target_bytes: [u8; 32] = hex::decode(&target_hex)
            .map_err(|_| BackupError::Message("Not a 32-byte public key".into()))?
            .try_into()
            .map_err(|_| BackupError::Message("Not a 32-byte public key".into()))?;
        let mut file_key = [0u8; KEY_BYTES];
        let mut iv = [0u8; IV_BYTES];
        rand::rng().fill_bytes(&mut file_key);
        rand::rng().fill_bytes(&mut iv);
        let wrapped = signer
            .nip44_encrypt(&target_bytes, &hex::encode(file_key))
            .map_err(|e| {
                BackupError::Message(format!("The signer could not wrap the backup's key: {e}"))
            })?;
        let ciphertext = aes_gcm_encrypt(&file_key, &iv, plain.as_bytes())?;
        envelope_json(
            &iv,
            &ciphertext,
            json!({
                "algorithm": KDF_NIP44,
                "pubkey": target_hex,
                "wrappedKey": wrapped,
            }),
        )
    }

    pub fn open_with_signer(text: &str, signer: &NostrKeys) -> Result<String, BackupError> {
        let root: Map<String, Value> = serde_json::from_str(text)
            .map_err(|_| BackupError::Message("File is not valid JSON".into()))?;
        let kdf = require_supported(&root, KDF_NIP44)?;
        let file_for = kdf.get("pubkey").and_then(Value::as_str).ok_or_else(|| {
            BackupError::Message("Unsupported encryption parameters in backup".into())
        })?;
        let signer_pk = signer.public_key_hex();
        if !file_for.eq_ignore_ascii_case(signer_pk) {
            return Err(BackupError::Message(format!(
                "This backup is locked to {file_for} — sign in as that account to open it"
            )));
        }
        let wrapped = kdf
            .get("wrappedKey")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                BackupError::Message("Unsupported encryption parameters in backup".into())
            })?;
        let target_bytes: [u8; 32] = hex::decode(file_for)
            .ok()
            .and_then(|v| v.try_into().ok())
            .ok_or_else(|| BackupError::Message(format!("Not a 32-byte public key: {file_for}")))?;
        let key_hex = signer.nip44_decrypt(&target_bytes, wrapped).map_err(|e| {
            BackupError::Message(format!("The signer could not unwrap the backup's key: {e}"))
        })?;
        let key_vec = hex::decode(key_hex.trim()).map_err(|_| {
            BackupError::Message("The backup's key did not unwrap to 32 bytes".into())
        })?;
        let key: [u8; KEY_BYTES] = key_vec.try_into().map_err(|_| {
            BackupError::Message("The backup's key did not unwrap to 32 bytes".into())
        })?;
        decrypt_envelope(
            &root,
            &key,
            "The backup did not open with that key — the file may be corrupted",
        )
    }
}

fn envelope_json(iv: &[u8], ciphertext: &[u8], kdf: Value) -> Result<String, BackupError> {
    let val = json!({
        "magic": BACKUP_MAGIC,
        "encrypted": true,
        "kdf": kdf,
        "cipher": {
            "algorithm": CIPHER_AES_GCM,
            "iv": B64.encode(iv),
        },
        "ciphertext": B64.encode(ciphertext),
    });
    serde_json::to_string_pretty(&val)
        .map_err(|e| BackupError::Message(format!("Failed to serialize backup envelope: {e}")))
}

fn require_supported<'a>(
    root: &'a Map<String, Value>,
    expected_kdf: &str,
) -> Result<&'a Map<String, Value>, BackupError> {
    let kdf = root.get("kdf").and_then(Value::as_object).ok_or_else(|| {
        BackupError::Message("Unsupported encryption parameters in backup".into())
    })?;
    let cipher = root
        .get("cipher")
        .and_then(Value::as_object)
        .ok_or_else(|| {
            BackupError::Message("Unsupported encryption parameters in backup".into())
        })?;
    if kdf.get("algorithm").and_then(Value::as_str) != Some(expected_kdf)
        || cipher.get("algorithm").and_then(Value::as_str) != Some(CIPHER_AES_GCM)
    {
        return Err(BackupError::Message(
            "Unsupported encryption parameters in backup".into(),
        ));
    }
    Ok(kdf)
}

fn decode_b64_field(obj: &Map<String, Value>, key: &str) -> Result<Vec<u8>, BackupError> {
    let s = obj.get(key).and_then(Value::as_str).ok_or_else(|| {
        BackupError::Message("Unsupported encryption parameters in backup".into())
    })?;
    B64.decode(s)
        .map_err(|_| BackupError::Message("Unsupported encryption parameters in backup".into()))
}

fn aes_gcm_encrypt(key: &[u8; 32], iv: &[u8], plain: &[u8]) -> Result<Vec<u8>, BackupError> {
    let iv_arr: [u8; IV_BYTES] = iv
        .try_into()
        .map_err(|_| BackupError::Message("Unsupported encryption parameters in backup".into()))?;
    Aes256Gcm::new_from_slice(key)
        .map_err(|_| BackupError::Message("Unsupported encryption parameters in backup".into()))?
        .encrypt(
            Nonce::from_slice(&iv_arr),
            Payload {
                msg: plain,
                aad: &[],
            },
        )
        .map_err(|_| BackupError::Message("Backup encryption failed".into()))
}

fn decrypt_envelope(
    root: &Map<String, Value>,
    key: &[u8; 32],
    on_mismatch: &str,
) -> Result<String, BackupError> {
    let cipher = root
        .get("cipher")
        .and_then(Value::as_object)
        .ok_or_else(|| {
            BackupError::Message("Unsupported encryption parameters in backup".into())
        })?;
    let iv = decode_b64_field(cipher, "iv")?;
    let ciphertext = decode_b64_field(root, "ciphertext")?;
    let iv_arr: [u8; IV_BYTES] = iv
        .try_into()
        .map_err(|_| BackupError::Message("Unsupported encryption parameters in backup".into()))?;
    let plain = Aes256Gcm::new_from_slice(key)
        .map_err(|_| BackupError::Message("Unsupported encryption parameters in backup".into()))?
        .decrypt(
            Nonce::from_slice(&iv_arr),
            Payload {
                msg: &ciphertext,
                aad: &[],
            },
        )
        .map_err(|_| BackupError::Message(on_mismatch.to_string()))?;
    String::from_utf8(plain).map_err(|_| BackupError::Message(on_mismatch.to_string()))
}

fn without_keys(obj: &Map<String, Value>, keys: &[&str]) -> Map<String, Value> {
    obj.iter()
        .filter(|(k, _)| !keys.contains(&k.as_str()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

fn decode_coordinator(v: &Value) -> Option<BackupCoordinator> {
    let o = v.as_object()?;
    let pubkey = o.get("pubkey").and_then(Value::as_str)?.to_string();
    let relays = o
        .get("relays")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    Some(BackupCoordinator {
        id: o
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        pubkey,
        label: o
            .get("label")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        relays,
        is_default: o.get("isDefault").and_then(Value::as_bool).unwrap_or(false),
        created_at: o.get("createdAt").and_then(Value::as_i64).unwrap_or(0),
        raw: o.clone(),
    })
}

fn encode_coordinator(c: &BackupCoordinator) -> Value {
    let mut o = c.raw.clone();
    o.insert("id".into(), Value::String(c.id.clone()));
    o.insert("pubkey".into(), Value::String(c.pubkey.clone()));
    o.insert("label".into(), Value::String(c.label.clone()));
    o.insert(
        "relays".into(),
        Value::Array(c.relays.iter().cloned().map(Value::String).collect()),
    );
    o.insert("isDefault".into(), Value::Bool(c.is_default));
    o.insert("createdAt".into(), json!(c.created_at));
    Value::Object(o)
}

fn decode_group(v: &Value) -> Option<BackupGroup> {
    let o = v.as_object()?;
    let id = o.get("id").and_then(Value::as_str)?.to_string();
    let epoch_fingerprints = o
        .get("epochFingerprints")
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                .collect()
        })
        .unwrap_or_default();
    let messages = o
        .get("messages")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(decode_message).collect())
        .unwrap_or_default();
    let join_epoch = match o.get("joinEpoch") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => "0".to_string(),
    };
    Some(BackupGroup {
        id,
        coordinator_key: o
            .get("coordinatorKey")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        created_at: o.get("createdAt").and_then(Value::as_i64).unwrap_or(0),
        state_base64: o
            .get("stateBase64")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        last_cursor: o.get("lastCursor").and_then(Value::as_i64).unwrap_or(0),
        fetch_cursor: o.get("fetchCursor").and_then(Value::as_i64).unwrap_or(0),
        join_epoch,
        status: o.get("status").and_then(Value::as_str).map(str::to_string),
        metadata: o.get("metadata").and_then(Value::as_object).cloned(),
        epoch_fingerprints,
        messages,
        raw: o.clone(),
    })
}

fn encode_group(g: &BackupGroup) -> Value {
    let mut o = g.raw.clone();
    o.insert("id".into(), Value::String(g.id.clone()));
    o.insert(
        "coordinatorKey".into(),
        Value::String(g.coordinator_key.clone()),
    );
    o.insert("createdAt".into(), json!(g.created_at));
    o.insert("stateBase64".into(), Value::String(g.state_base64.clone()));
    o.insert("lastCursor".into(), json!(g.last_cursor));
    o.insert("fetchCursor".into(), json!(g.fetch_cursor));
    o.insert("joinEpoch".into(), Value::String(g.join_epoch.clone()));
    if let Some(status) = &g.status {
        o.insert("status".into(), Value::String(status.clone()));
    }
    if let Some(meta) = &g.metadata {
        o.insert("metadata".into(), Value::Object(meta.clone()));
    }
    if !g.epoch_fingerprints.is_empty() {
        let map: Map<String, Value> = g
            .epoch_fingerprints
            .iter()
            .map(|(k, v)| (k.clone(), Value::String(v.clone())))
            .collect();
        o.insert("epochFingerprints".into(), Value::Object(map));
    }
    o.insert(
        "messages".into(),
        Value::Array(g.messages.iter().map(encode_message).collect()),
    );
    Value::Object(o)
}

fn decode_message(v: &Value) -> Option<BackupMessage> {
    let o = v.as_object()?;
    let tags = o
        .get("tags")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|t| {
                    t.as_array()
                        .map(|inner| {
                            inner
                                .iter()
                                .filter_map(|x| x.as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default()
                })
                .collect()
        })
        .unwrap_or_default();
    Some(BackupMessage {
        cursor: o.get("cursor").and_then(Value::as_i64).unwrap_or(0),
        created_at: o.get("createdAt").and_then(Value::as_i64).unwrap_or(0),
        direction: o
            .get("direction")
            .and_then(Value::as_str)
            .unwrap_or("inbound")
            .to_string(),
        sender: o
            .get("sender")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        id: o
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        kind: o.get("kind").and_then(Value::as_i64).unwrap_or(0) as i32,
        tags,
        content: o
            .get("content")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        media_key_base64: o
            .get("mediaKeyBase64")
            .and_then(Value::as_str)
            .map(str::to_string),
        raw: o.clone(),
    })
}

fn encode_message(m: &BackupMessage) -> Value {
    let mut o = m.raw.clone();
    o.insert("cursor".into(), json!(m.cursor));
    o.insert("createdAt".into(), json!(m.created_at));
    o.insert("direction".into(), Value::String(m.direction.clone()));
    o.insert("sender".into(), Value::String(m.sender.clone()));
    o.insert("id".into(), Value::String(m.id.clone()));
    o.insert("kind".into(), json!(m.kind));
    o.insert("tags".into(), json!(m.tags));
    o.insert("content".into(), Value::String(m.content.clone()));
    if let Some(mk) = &m.media_key_base64 {
        o.insert("mediaKeyBase64".into(), Value::String(mk.clone()));
    }
    Value::Object(o)
}

fn decode_extension(o: &Map<String, Value>) -> BackupExtension {
    let multi_device = o
        .get("multiDevice")
        .and_then(Value::as_object)
        .and_then(|md| {
            let connection = md.get("connection").and_then(Value::as_str)?.to_string();
            let blossom_servers = md
                .get("blossomServers")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            Some(MultiDeviceBackup {
                connection,
                blossom_servers,
                extra: without_keys(md, &["connection", "blossomServers"]),
            })
        });
    let groups = o
        .get("groups")
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .filter_map(|(gid, v)| {
                    let go = v.as_object()?;
                    let extras = go.get("extras").and_then(Value::as_str)?.to_string();
                    Some((
                        gid.clone(),
                        BackupGroupExtension {
                            extras,
                            extra: without_keys(go, &["extras"]),
                        },
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    BackupExtension {
        format_version: o.get("formatVersion").and_then(Value::as_i64).unwrap_or(1),
        multi_device,
        groups,
        extra: without_keys(o, &["formatVersion", "multiDevice", "groups"]),
    }
}

fn encode_extension(s: &BackupExtension) -> Value {
    let mut o = s.extra.clone();
    o.insert("formatVersion".into(), json!(s.format_version));
    o.insert(
        "multiDevice".into(),
        match &s.multi_device {
            Some(md) => {
                let mut mo = md.extra.clone();
                mo.insert("connection".into(), Value::String(md.connection.clone()));
                mo.insert("blossomServers".into(), json!(md.blossom_servers));
                Value::Object(mo)
            }
            None => Value::Null,
        },
    );
    let mut groups_map = Map::new();
    for (gid, g) in &s.groups {
        let mut go = g.extra.clone();
        go.insert("extras".into(), Value::String(g.extras.clone()));
        groups_map.insert(gid.clone(), Value::Object(go));
    }
    o.insert("groups".into(), Value::Object(groups_map));
    Value::Object(o)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn backup_with(own_part: Value) -> String {
        let mut root = json!({
            "manifest": {
                "magic": BACKUP_MAGIC,
                "schemaVersion": SCHEMA_VERSION,
                "createdAt": 1,
                "appVersion": "0.0.7",
                "ownerPubkey": "ab".repeat(32),
                "includeMessages": true,
                "encrypted": false,
            },
            "accounts": [],
            "coordinators": [],
            "groups": [],
        });
        for (key, value) in own_part.as_object().unwrap() {
            root[key] = value.clone();
        }
        root.to_string()
    }

    fn own_part(connection: &str) -> Value {
        json!({
            "formatVersion": 1,
            "multiDevice": { "connection": connection, "blossomServers": ["https://files.example"] },
            "groups": { "aa": { "extras": "kept" } },
        })
    }

    #[test]
    fn a_backup_of_an_earlier_release_keeps_its_pairing_and_is_written_under_the_new_key() {
        let earlier = backup_with(json!({ EXTENSION_KEY_BEFORE: own_part("nostr+md://one") }));
        let doc = BackupCodec::decode(&earlier).unwrap();
        let read = doc.extension.as_ref().expect("the earlier key is read");
        assert_eq!(
            read.multi_device.as_ref().map(|md| md.connection.as_str()),
            Some("nostr+md://one")
        );
        assert_eq!(read.groups["aa"].extras, "kept");
        // It is not also carried along as a field nobody knows.
        assert!(!doc.extra.contains_key(EXTENSION_KEY_BEFORE));

        let written = BackupCodec::encode_object(&doc);
        assert_eq!(written[EXTENSION_KEY], own_part("nostr+md://one"));
        assert!(written.get(EXTENSION_KEY_BEFORE).is_none());
        assert_eq!(BackupCodec::decode(&written.to_string()).unwrap(), doc);
    }

    #[test]
    fn a_backup_with_both_keys_is_read_by_the_present_one() {
        let both = backup_with(json!({
            EXTENSION_KEY: own_part("nostr+md://new"),
            EXTENSION_KEY_BEFORE: own_part("nostr+md://old"),
        }));
        let doc = BackupCodec::decode(&both).unwrap();
        let connection = doc
            .extension
            .as_ref()
            .and_then(|own| own.multi_device.as_ref())
            .map(|md| md.connection.as_str());
        assert_eq!(connection, Some("nostr+md://new"));
        let written = BackupCodec::encode_object(&doc);
        assert!(written.get(EXTENSION_KEY_BEFORE).is_none());
    }
}
