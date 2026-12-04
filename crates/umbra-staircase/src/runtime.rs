//! Native Rust Staircase/Cordn account runtime:
//! KeyPackage reconciliation, MLS group creation/DMs, inbox/join-requests,
//! outbound sealing + self-echo correlation, inbound ingestion, Blossom encrypted media,
//! profile sync, backups, and live ContextVM streaming.

use crate::blossom::BlossomClient;
use crate::chat::folders::{FolderDoc, FOLDER_EVENT_KIND};
use crate::chat::read_marks::{self, READ_EVENT_KIND, READ_SALT};
use crate::md::{
    decode_connection_string, encode_connection_string, DekSeal, Naddr, Tip, TipDocKeys,
    FOLDER_SALT, TIP_OUTER_KIND,
};
use crate::chat::kinds::KIND_SYSTEM;
use crate::chat::mentions;
use crate::chat::polls::{self, PollDefinition, PollDraft};
use crate::chat::references::{
    delete_tags, edit_tags, mention_tags, parse_mentions, pin_tags, reaction_tags, text_outbound,
    MessageTarget, PinOp,
};
use crate::codec::backup::{BackupCodec, BackupDocument, BackupEnvelope, BackupLock};
use crate::codec::imeta::{carries_encrypted_media, Imeta, MediaReference};
use crate::codec::media::{encrypt as encrypt_media, decrypt_ref as decrypt_media_ref, MEDIA_VERSION};
use crate::codec::sealed::{SealedPayload, UnsealedPayload};
use crate::codec::Envelope;
use crate::contextvm::client::{
    ContextVmClient, ContextVmConfig, ContextVmTransport, RelayTransport, StreamItem,
};
use crate::contextvm::contracts::{
    ConsumedJoinRequest, ConsumedWelcome, GroupCursor, GroupMessageRecord,
};
use crate::contextvm::coordinator::{verify_taken_key_package, CordnCoordinatorApi};
use crate::instance;
use crate::links::{self, CordnLink};
use crate::mls::codecs::{
    generate_cordn_key_package, inspect_key_package, CordnGroup, GroupMetadata, ProcessOutcome,
};
use crate::mls::messages::ProposalSummary;
use crate::nostr::bech32::normalize_pubkey;
use crate::nostr::event::Filter;
use crate::group_ref::GroupRef;
use crate::nostr::nip19::EventRef;
use crate::nostr::nip46::{
    parse_bunker_or_nip05, AuthUrlCallback, Nip46Client, Nip46SessionConfig,
};
use crate::nostr::profiles::{self, NotePreviewRecord, ProfileDetails, ProfileRow};
use crate::nostr::relay::{
    normalize_relays, now_unix_millis, now_unix_secs, RelayPool, SubscriptionItem,
};
use crate::nostr::signer::AccountSigner;
use crate::nostr::NostrKeys;
use crate::secret::SecretString;
use crate::store::{
    AckRecord, CoordinatorRecord, GroupRecord, JoinRequestRecord,
    KeyPackageRecord, MessageRecord, OutboundEchoRecord, ProfileRecord, StaircaseStore,
    StoredAccountAuth, StoredMdConfig, WelcomeRecord,
};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex as StdMutex};
use thiserror::Error;
use tokio::sync::{broadcast, Mutex as AsyncMutex};

#[derive(Debug, Error)]
pub enum RuntimeError {
    #[error("store error: {0}")]
    Store(#[from] crate::store::StoreError),
    #[error("key error: {0}")]
    Key(String),
    #[error("MLS error: {0}")]
    Mls(String),
    #[error("ContextVM error: {0}")]
    Coordinator(String),
    #[error("Blossom error: {0}")]
    Blossom(String),
    #[error("backup error: {0}")]
    Backup(String),
    #[error("{0}")]
    Invalid(String),
}

#[derive(Clone, Debug)]
pub enum RuntimeEvent {
    GroupUpdated { gid: String },
    MessagesAdded { gid: String, messages: Vec<MessageRecord> },
    TimelineUpdated { gid: String },
    WelcomesUpdated,
    JoinRequestsUpdated,
    CoordinatorsChanged,
    SettingsChanged,
    ProfilesUpdated(Vec<String>),
    Notice(String),
}

#[derive(Clone)]
pub enum TransportOverride {
    RealRelays,
    Fixed(Arc<dyn ContextVmTransport>),
}

#[derive(Clone)]
enum CachedNote {
    Hit(NotePreviewRecord),
    Miss { at_ms: i64 },
}

const NOTE_MISS_TTL_MS: i64 = 60_000;

pub struct AccountRuntime {
    store: Arc<StdMutex<StaircaseStore>>,
    signer: AccountSigner,
    ephemeral: Arc<NostrKeys>,
    relays: Arc<RelayPool>,
    blossom: BlossomClient,
    transport_override: TransportOverride,
    sessions: AsyncMutex<HashMap<String, CordnCoordinatorApi>>,
    group_locks: AsyncMutex<HashMap<String, Arc<AsyncMutex<()>>>>,
    note_cache: Arc<StdMutex<HashMap<String, CachedNote>>>,
    note_inflight: Arc<StdMutex<HashSet<String>>>,
    events_tx: broadcast::Sender<RuntimeEvent>,
}

impl AccountRuntime {
    pub fn open_existing(
        dir: impl AsRef<Path>,
        transport: TransportOverride,
    ) -> Result<Arc<Self>, RuntimeError> {
        let store = StaircaseStore::open(dir)?;
        let keys = store
            .load_account()?
            .ok_or_else(|| RuntimeError::Invalid("No active Staircase account found".into()))?;
        Self::from_store_and_keys(store, keys, transport)
    }

    pub async fn open_existing_async(
        dir: impl AsRef<Path>,
        transport: TransportOverride,
        auth_url_cb: Option<AuthUrlCallback>,
    ) -> Result<Arc<Self>, RuntimeError> {
        let store = StaircaseStore::open(dir)?;
        let auth = store
            .load_account_auth()?
            .ok_or_else(|| RuntimeError::Invalid("No active Staircase account found".into()))?;
        match auth {
            StoredAccountAuth::Local { secret } => {
                let keys = NostrKeys::from_secret_bytes(secret)
                    .map_err(|e| RuntimeError::Key(e.to_string()))?;
                Self::from_store_and_keys(store, keys, transport)
            }
            StoredAccountAuth::Nip46(cfg) => {
                let client = Nip46Client::from_saved(cfg, auth_url_cb)
                    .await
                    .map_err(|e| RuntimeError::Key(e.to_string()))?;
                Self::from_store_and_signer(store, AccountSigner::from(client), transport)
            }
        }
    }

    pub fn login_secret(
        dir: impl AsRef<Path>,
        secret: &str,
        transport: TransportOverride,
    ) -> Result<Arc<Self>, RuntimeError> {
        let keys = NostrKeys::parse_secret(secret).map_err(|e| RuntimeError::Key(e.to_string()))?;
        let store = StaircaseStore::open(dir)?;
        store.set_account(&keys, now_unix_secs())?;
        Self::from_store_and_keys(store, keys, transport)
    }

    pub async fn login_nip46_bunker(
        dir: impl AsRef<Path>,
        input: &str,
        transport: TransportOverride,
        auth_url_cb: Option<AuthUrlCallback>,
    ) -> Result<Arc<Self>, RuntimeError> {
        let target = parse_bunker_or_nip05(input)
            .await
            .map_err(|e| RuntimeError::Key(e.to_string()))?;
        let client = Nip46Client::connect_bunker(target, auth_url_cb)
            .await
            .map_err(|e| RuntimeError::Key(e.to_string()))?;
        Self::login_nip46_client(dir, client, transport)
    }

    pub fn login_nip46_client(
        dir: impl AsRef<Path>,
        client: Arc<Nip46Client>,
        transport: TransportOverride,
    ) -> Result<Arc<Self>, RuntimeError> {
        let store = StaircaseStore::open(dir)?;
        let cfg: Nip46SessionConfig = client.session_config();
        store.set_nip46_account(&cfg, now_unix_secs())?;
        Self::from_store_and_signer(store, AccountSigner::from(client), transport)
    }

    pub fn create_identity(
        dir: impl AsRef<Path>,
        display_name: Option<&str>,
        transport: TransportOverride,
    ) -> Result<Arc<Self>, RuntimeError> {
        let keys = NostrKeys::generate();
        let store = StaircaseStore::open(dir)?;
        store.set_account(&keys, now_unix_secs())?;
        if let Some(name) = display_name.map(str::trim).filter(|s| !s.is_empty()) {
            store.upsert_profile(
                &keys.public_key_hex(),
                &ProfileDetails {
                    name: Some(name.to_string()),
                    display_name: Some(name.to_string()),
                    ..Default::default()
                },
                now_unix_secs(),
            )?;
        }
        Self::from_store_and_keys(store, keys, transport)
    }

    pub fn restore_backup(
        dir: impl AsRef<Path>,
        backup_json: &str,
        passphrase: Option<&str>,
        secret_override: Option<&str>,
        transport: TransportOverride,
    ) -> Result<Arc<Self>, RuntimeError> {
        let override_keys = secret_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| NostrKeys::parse_secret(s).map_err(|e| RuntimeError::Key(e.to_string())))
            .transpose()?;

        let plain_json = match BackupEnvelope::lock_kind(backup_json) {
            BackupLock::None => backup_json.to_string(),
            BackupLock::Passphrase => {
                let pass = passphrase
                    .filter(|p| !p.is_empty())
                    .ok_or_else(|| RuntimeError::Backup("This backup requires a passphrase".into()))?;
                BackupEnvelope::open_with_passphrase(backup_json, pass)
                    .map_err(|e| RuntimeError::Backup(e.to_string()))?
            }
            BackupLock::Nip44 { .. } => {
                let k = override_keys.as_ref().ok_or_else(|| {
                    RuntimeError::Backup(
                        "This backup is locked to your Nostr key; enter your nsec to open it".into(),
                    )
                })?;
                BackupEnvelope::open_with_signer(backup_json, k)
                    .map_err(|e| RuntimeError::Backup(e.to_string()))?
            }
        };

        let doc =
            BackupCodec::decode(&plain_json).map_err(|e| RuntimeError::Backup(e.to_string()))?;
        let store = StaircaseStore::open(dir)?;
        let keys = store.import_backup(&doc, override_keys.as_ref(), now_unix_millis())?;
        Self::from_store_and_keys(store, keys, transport)
    }

    fn from_store_and_keys(
        store: StaircaseStore,
        keys: NostrKeys,
        transport_override: TransportOverride,
    ) -> Result<Arc<Self>, RuntimeError> {
        Self::from_store_and_signer(store, AccountSigner::from(Arc::new(keys)), transport_override)
    }

    fn from_store_and_signer(
        store: StaircaseStore,
        signer: AccountSigner,
        transport_override: TransportOverride,
    ) -> Result<Arc<Self>, RuntimeError> {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        if matches!(transport_override, TransportOverride::RealRelays) {
            store.ensure_default_coordinators(now_unix_millis())?;
        }
        let ephemeral = Arc::new(NostrKeys::generate());
        let relays = Arc::new(RelayPool::with_signer(Some(signer.clone())));
        let blossom =
            BlossomClient::new().map_err(|e| RuntimeError::Blossom(e.to_string()))?;
        let (events_tx, _) = broadcast::channel(256);
        Ok(Arc::new(Self {
            store: Arc::new(StdMutex::new(store)),
            signer,
            ephemeral,
            relays,
            blossom,
            transport_override,
            sessions: AsyncMutex::new(HashMap::new()),
            group_locks: AsyncMutex::new(HashMap::new()),
            note_cache: Arc::new(StdMutex::new(HashMap::new())),
            note_inflight: Arc::new(StdMutex::new(HashSet::new())),
            events_tx,
        }))
    }

    pub fn subscribe(&self) -> broadcast::Receiver<RuntimeEvent> {
        self.events_tx.subscribe()
    }

    pub fn signer(&self) -> &AccountSigner {
        &self.signer
    }

    pub fn is_remote_signer(&self) -> bool {
        self.signer.is_remote()
    }

    pub fn nip46_relays(&self) -> Vec<String> {
        self.signer.nip46_relays().unwrap_or_default()
    }

    pub fn pubkey_hex(&self) -> String {
        self.signer.pubkey_hex().to_string()
    }

    pub fn npub(&self) -> String {
        self.signer.npub()
    }

    /// This account's secret key, when this device holds it rather than a
    /// remote signer.
    pub fn nsec(&self) -> Option<SecretString> {
        self.signer
            .local_keys()
            .map(|k| SecretString::new(k.nsec()))
    }

    pub fn keys(&self) -> &Arc<NostrKeys> {
        self.signer.local_keys().unwrap_or(&self.ephemeral)
    }

    pub fn blossom_client(&self) -> &BlossomClient {
        &self.blossom
    }

    pub fn store_snapshot_groups(&self) -> Result<Vec<GroupRecord>, RuntimeError> {
        let store = self.store.lock().unwrap();
        Ok(store
            .groups()?
            .into_iter()
            .filter(|g| g.status == "active")
            .collect())
    }

    pub fn store_discovery_relays(&self) -> Result<Vec<String>, RuntimeError> {
        let store = self.store.lock().unwrap();
        Ok(store.discovery_relays()?)
    }

    pub fn store_search_relays(&self) -> Result<Vec<String>, RuntimeError> {
        let store = self.store.lock().unwrap();
        Ok(store.search_relays()?)
    }

    pub fn store_blossom_servers(&self) -> Result<Vec<String>, RuntimeError> {
        let store = self.store.lock().unwrap();
        Ok(store.blossom_servers()?)
    }

    pub fn store_call_servers(&self) -> Result<Vec<String>, RuntimeError> {
        let store = self.store.lock().unwrap();
        Ok(store.call_servers()?)
    }

    pub fn store_call_service_active(&self) -> Result<String, RuntimeError> {
        let store = self.store.lock().unwrap();
        Ok(store.call_service_active()?)
    }

    pub fn set_call_settings(
        &self,
        servers: &[String],
        active: &str,
    ) -> Result<(), RuntimeError> {
        {
            let store = self.store.lock().unwrap();
            store.set_call_servers(servers)?;
            store.set_call_service_active(active)?;
        }
        let _ = self.events_tx.send(RuntimeEvent::SettingsChanged);
        Ok(())
    }

    pub fn set_relay_settings(
        &self,
        discovery_relays: &[String],
        search_relays: &[String],
        blossom_servers: &[String],
    ) -> Result<(), RuntimeError> {
        {
            let store = self.store.lock().unwrap();
            store.set_discovery_relays(discovery_relays)?;
            store.set_search_relays(search_relays)?;
            store.set_blossom_servers(blossom_servers)?;
        }
        let _ = self.events_tx.send(RuntimeEvent::SettingsChanged);
        Ok(())
    }

    pub fn reset_relay_settings(&self) -> Result<(), RuntimeError> {
        {
            let store = self.store.lock().unwrap();
            store.set_discovery_relays(&[])?;
            store.set_search_relays(&[])?;
            store.set_blossom_servers(&[])?;
        }
        let _ = self.events_tx.send(RuntimeEvent::SettingsChanged);
        Ok(())
    }

    pub fn store_group(&self, gid: &str) -> Result<Option<GroupRecord>, RuntimeError> {
        let store = self.store.lock().unwrap();
        Ok(store.load_group(gid)?)
    }

    pub fn store_messages(&self, gid: &str) -> Result<Vec<MessageRecord>, RuntimeError> {
        let store = self.store.lock().unwrap();
        Ok(store.messages(gid)?)
    }

    pub fn store_coordinators(&self) -> Result<Vec<CoordinatorRecord>, RuntimeError> {
        let store = self.store.lock().unwrap();
        Ok(store.coordinators()?)
    }

    pub fn store_profiles(&self) -> Result<HashMap<String, ProfileRecord>, RuntimeError> {
        let store = self.store.lock().unwrap();
        Ok(store.profiles()?)
    }

    pub fn store_pending_welcomes(&self) -> Result<Vec<WelcomeRecord>, RuntimeError> {
        let store = self.store.lock().unwrap();
        Ok(store.pending_welcomes()?)
    }

    pub fn store_pending_join_requests(&self) -> Result<Vec<JoinRequestRecord>, RuntimeError> {
        let store = self.store.lock().unwrap();
        Ok(store.pending_join_requests()?)
    }

    pub fn store_folders(&self) -> Result<FolderDoc, RuntimeError> {
        let store = self.store.lock().unwrap();
        Ok(store.load_folders()?)
    }

    pub fn save_folders(&self, doc: &FolderDoc) -> Result<(), RuntimeError> {
        let store = self.store.lock().unwrap();
        store.save_folders(doc)?;
        Ok(())
    }

    pub fn md_config(&self) -> Result<StoredMdConfig, RuntimeError> {
        let store = self.store.lock().unwrap();
        Ok(store.load_md_config()?)
    }

    pub fn disable_multi_device(&self) -> Result<(), RuntimeError> {
        let mut cfg = self.md_config()?;
        cfg.enabled = false;
        self.store.lock().unwrap().save_md_config(&cfg)?;
        let _ = self.events_tx.send(RuntimeEvent::SettingsChanged);
        Ok(())
    }

    fn effective_tip_relays(&self, configured: &[String]) -> Vec<String> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let disc = self.store_discovery_relays().unwrap_or_default();
        for src in [
            configured.to_vec(),
            instance::active()
                .tip_relays
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            disc,
        ] {
            for r in src {
                if let Some(norm) = crate::nostr::relay::normalize_relay_url(&r)
                    && seen.insert(norm.clone())
                {
                    out.push(norm);
                }
            }
        }
        out.truncate(6);
        out
    }

    pub async fn enable_multi_device(&self) -> Result<String, RuntimeError> {
        let mut cfg = self.md_config()?;
        if cfg.dek_hex.is_empty() {
            cfg.dek_hex = DekSeal::generate().dek_private_key_hex();
        }
        let eph_keys = if cfg.eph_hex.is_empty() {
            let k = NostrKeys::generate();
            cfg.eph_hex = k.secret_hex();
            k
        } else {
            NostrKeys::parse_secret(&cfg.eph_hex).unwrap_or_else(|_| {
                let k = NostrKeys::generate();
                cfg.eph_hex = k.secret_hex();
                k
            })
        };
        if cfg.d_tag.is_empty() {
            cfg.d_tag = crate::chat::folders::random_id();
        }
        let relays = self.effective_tip_relays(&cfg.relays);
        let servers = if cfg.servers.is_empty() {
            self.store_blossom_servers().unwrap_or_default()
        } else {
            cfg.servers.clone()
        };
        cfg.enabled = true;
        cfg.relays = relays.clone();
        cfg.servers = servers.clone();

        let outer = Tip::build_outer_dek_tip_with_signer(
            &self.signer,
            &eph_keys,
            &cfg.d_tag,
            &cfg.dek_hex,
            &servers,
            now_unix_secs(),
        )
        .await
        .map_err(|e| RuntimeError::Invalid(e.to_string()))?;
        let naddr = Naddr {
            kind: u32::from(TIP_OUTER_KIND),
            pubkey_hex: eph_keys.public_key_hex().to_string(),
            identifier: cfg.d_tag.clone(),
            relays: relays.clone(),
        };
        let conn = encode_connection_string(&naddr, &cfg.eph_hex)
            .ok_or_else(|| RuntimeError::Invalid("Failed to encode connection string".into()))?;
        cfg.connection_string = Some(conn.clone());
        cfg.last_synced_at = Some(now_unix_secs());
        {
            self.store.lock().unwrap().save_md_config(&cfg)?;
        }
        if matches!(self.transport_override, TransportOverride::RealRelays) {
            let _ = self
                .relays
                .publish(&relays, outer, std::time::Duration::from_secs(6))
                .await;
            let _ = Box::pin(self.sync_multi_device_all()).await;
        }
        let _ = self.events_tx.send(RuntimeEvent::SettingsChanged);
        Ok(conn)
    }

    pub async fn pair_multi_device(&self, raw_input: &str) -> Result<(), RuntimeError> {
        let conn_str = match links::parse(raw_input).link {
            Some(links::CordnLink::Connection {
                connection_string, ..
            }) => connection_string,
            _ => raw_input.trim().to_string(),
        };
        let payload = decode_connection_string(&conn_str).map_err(RuntimeError::Invalid)?;
        let query_relays = self.effective_tip_relays(&payload.naddr.relays);
        let (outer_opt, _) = self
            .relays
            .query_replaceable_with_answered(
                &query_relays,
                &payload.naddr.pubkey_hex,
                TIP_OUTER_KIND,
                &payload.naddr.identifier,
                std::time::Duration::from_secs(6),
            )
            .await
            .map_err(RuntimeError::Coordinator)?;
        let outer = outer_opt.ok_or_else(|| {
            RuntimeError::Invalid("No Multi-Device tip found on relays for that link code".into())
        })?;
        let parsed = Tip::parse_dek_from_outer_with_signer(&outer, &self.signer)
            .await
            .ok_or_else(|| {
                RuntimeError::Invalid(
                    "Multi-Device tip could not be decrypted with this account".into(),
                )
            })?;
        let cfg = StoredMdConfig {
            enabled: true,
            dek_hex: parsed.dek_private_key_hex,
            eph_hex: payload.ephemeral_private_key_hex,
            d_tag: payload.naddr.identifier,
            relays: query_relays,
            servers: parsed.servers,
            connection_string: Some(conn_str),
            last_synced_at: Some(now_unix_secs()),
        };
        self.store.lock().unwrap().save_md_config(&cfg)?;
        let _ = Box::pin(self.sync_multi_device_all()).await;
        let _ = self.events_tx.send(RuntimeEvent::SettingsChanged);
        Ok(())
    }

    /// Syncs `FolderDoc` categories with Staircase & Umbra Android (`kind: 30078`, `salt: staircase/folders/v1`).
    pub async fn sync_folders(&self) -> Result<bool, RuntimeError> {
        let mut cfg = self.md_config()?;
        if !cfg.enabled {
            return Ok(false);
        }
        if cfg.dek_hex.is_empty()
            && let Some(conn) = cfg.connection_string.clone()
            && self.pair_multi_device(&conn).await.is_ok()
        {
            cfg = self.md_config()?;
        }
        if cfg.dek_hex.is_empty() {
            return Ok(false);
        }
        if !matches!(self.transport_override, TransportOverride::RealRelays) {
            return Ok(false);
        }
        let keys = TipDocKeys::derive(&cfg.dek_hex, FOLDER_SALT)
            .ok_or_else(|| RuntimeError::Invalid("Invalid Multi-Device folder sync DEK".into()))?;
        let relays = self.effective_tip_relays(&cfg.relays);
        let (existing, answered) = self
            .relays
            .query_replaceable_with_answered(
                &relays,
                keys.author_pubkey_hex(),
                FOLDER_EVENT_KIND,
                &keys.d_tag,
                std::time::Duration::from_secs(6),
            )
            .await
            .map_err(RuntimeError::Coordinator)?;
        if answered == 0 && existing.is_none() {
            return Ok(false);
        }

        let remote_raw = match &existing {
            Some(ev) => match keys.open(&ev.content) {
                Ok(raw) => Some(raw),
                Err(e) => {
                    tracing::warn!(%e, "skipping folder sync: unreadable remote folder copy");
                    return Ok(false);
                }
            },
            None => None,
        };
        let remote_doc = remote_raw
            .as_deref()
            .map(FolderDoc::decode)
            .unwrap_or_default();
        let local_doc = self.store_folders()?;
        let now_s = now_unix_secs();
        let merged = FolderDoc::merge(&remote_doc, &local_doc).prune(now_s);
        let wanted = merged.encode();
        let changed_locally = merged != local_doc;
        if changed_locally {
            self.save_folders(&merged)?;
        }

        if remote_raw.as_deref() != Some(wanted.as_str())
            && !(existing.is_none() && merged.folders.is_empty() && merged.chats.is_empty())
        {
            let at = now_s.max(existing.map(|e| e.created_at + 1).unwrap_or(0));
            let ev = keys
                .build_event(at, FOLDER_EVENT_KIND, &wanted)
                .map_err(|e| RuntimeError::Invalid(e.to_string()))?;
            let _ = self
                .relays
                .publish(&relays, ev, std::time::Duration::from_secs(6))
                .await;
        }
        cfg.last_synced_at = Some(now_s);
        let _ = self.store.lock().unwrap().save_md_config(&cfg);
        if changed_locally {
            let _ = self.events_tx.send(RuntimeEvent::SettingsChanged);
        }
        Ok(changed_locally)
    }

    /// Syncs per-chat `last_read_cursor` with Staircase & paired devices (`kind: 30078`, `salt: staircase/read/v1`).
    pub async fn sync_read_marks(&self) -> Result<bool, RuntimeError> {
        let mut cfg = self.md_config()?;
        if !cfg.enabled || cfg.dek_hex.is_empty() {
            return Ok(false);
        }
        if !matches!(self.transport_override, TransportOverride::RealRelays) {
            return Ok(false);
        }
        let keys = TipDocKeys::derive(&cfg.dek_hex, READ_SALT)
            .ok_or_else(|| RuntimeError::Invalid("Invalid Multi-Device read-mark sync DEK".into()))?;
        let relays = self.effective_tip_relays(&cfg.relays);
        let (existing, answered) = self
            .relays
            .query_replaceable_with_answered(
                &relays,
                keys.author_pubkey_hex(),
                READ_EVENT_KIND,
                &keys.d_tag,
                std::time::Duration::from_secs(6),
            )
            .await
            .map_err(RuntimeError::Coordinator)?;
        if answered == 0 && existing.is_none() {
            return Ok(false);
        }

        let remote_raw = match &existing {
            Some(ev) => match keys.open(&ev.content) {
                Ok(raw) => Some(raw),
                Err(e) => {
                    tracing::warn!(%e, "skipping read-mark sync: unreadable remote copy");
                    return Ok(false);
                }
            },
            None => None,
        };
        let remote_doc = remote_raw
            .as_deref()
            .map(read_marks::decode)
            .unwrap_or_default();

        let (changed_gids, rows) = {
            let store = self.store.lock().unwrap();
            let before = store.read_mark_rows()?;
            let changed = if read_marks::ahead(&remote_doc, &before) {
                store.raise_read_marks(&remote_doc)?
            } else {
                Vec::new()
            };
            let rows = if changed.is_empty() {
                before
            } else {
                store.read_mark_rows()?
            };
            (changed, rows)
        };
        for gid in &changed_gids {
            let _ = self.events_tx.send(RuntimeEvent::GroupUpdated { gid: gid.clone() });
        }

        let outgoing = read_marks::outgoing(&rows, &remote_doc, now_unix_millis());
        let wanted = read_marks::encode(&outgoing);
        let should_publish = if existing.is_none() && outgoing.marks.is_empty() {
            false
        } else {
            !read_marks::covers(&remote_doc, &rows)
                || remote_raw.as_deref() != Some(wanted.as_str())
        };
        if should_publish {
            let at = now_unix_secs().max(existing.map(|e| e.created_at + 1).unwrap_or(0));
            let ev = keys
                .build_event(at, READ_EVENT_KIND, &wanted)
                .map_err(|e| RuntimeError::Invalid(e.to_string()))?;
            let _ = self
                .relays
                .publish(&relays, ev, std::time::Duration::from_secs(6))
                .await;
        }
        cfg.last_synced_at = Some(now_unix_secs());
        let _ = self.store.lock().unwrap().save_md_config(&cfg);
        Ok(!changed_gids.is_empty())
    }

    pub async fn sync_multi_device_all(&self) -> Result<(), RuntimeError> {
        let _ = self.sync_folders().await;
        let _ = self.sync_read_marks().await;
        Ok(())
    }

    pub fn answered_join_requests_count(&self) -> Result<usize, RuntimeError> {
        let store = self.store.lock().unwrap();
        Ok(store.answered_join_requests_count()?)
    }

    pub fn dismiss_answered_join_requests(&self) -> Result<usize, RuntimeError> {
        let n = {
            let store = self.store.lock().unwrap();
            store.dismiss_answered_join_requests()?
        };
        if n > 0 {
            let _ = self.events_tx.send(RuntimeEvent::JoinRequestsUpdated);
        }
        Ok(n)
    }

    /// Background live Multi-Device follow subscription (`kind: 30078` for folders + read markers).
    pub fn start_multi_device_follow(self: &Arc<Self>) -> tokio::task::JoinHandle<()> {
        let rt = self.clone();
        tokio::spawn(async move {
            let mut rt_events = rt.subscribe();
            loop {
                if !matches!(rt.transport_override, TransportOverride::RealRelays) {
                    return;
                }
                let cfg = rt.md_config().unwrap_or_default();
                if !cfg.enabled || cfg.dek_hex.is_empty() {
                    let mut deadline =
                        std::pin::pin!(tokio::time::sleep(std::time::Duration::from_secs(15)));
                    loop {
                        tokio::select! {
                            _ = &mut deadline => break,
                            ev = rt_events.recv() => match ev {
                                Ok(RuntimeEvent::SettingsChanged)
                                | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => break,
                                Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                                _ => continue,
                            }
                        }
                    }
                    continue;
                }

                let Some(folder_keys) = TipDocKeys::derive(&cfg.dek_hex, FOLDER_SALT) else {
                    tokio::time::sleep(std::time::Duration::from_secs(15)).await;
                    continue;
                };
                let Some(read_keys) = TipDocKeys::derive(&cfg.dek_hex, READ_SALT) else {
                    tokio::time::sleep(std::time::Duration::from_secs(15)).await;
                    continue;
                };
                let relays = rt.effective_tip_relays(&cfg.relays);
                let mut filter = Filter {
                    kinds: Some(vec![FOLDER_EVENT_KIND]),
                    authors: Some(vec![
                        folder_keys.author_pubkey_hex().to_string(),
                        read_keys.author_pubkey_hex().to_string(),
                    ]),
                    since: Some(now_unix_secs().saturating_sub(30)),
                    ..Default::default()
                };
                filter.tags.insert(
                    'd',
                    vec![folder_keys.d_tag.clone(), read_keys.d_tag.clone()],
                );

                let peers = rt.relays.peers_for(&relays).await;
                if peers.is_empty() {
                    tokio::time::sleep(std::time::Duration::from_secs(10)).await;
                    continue;
                }
                let (ev_tx, mut ev_rx) = tokio::sync::mpsc::unbounded_channel();
                let mut sub_tasks = Vec::with_capacity(peers.len());
                for peer in peers {
                    let mut sub = peer.subscribe(vec![filter.clone()]);
                    let tx = ev_tx.clone();
                    sub_tasks.push(tokio::spawn(async move {
                        while let Some(item) = sub.recv().await {
                            if let SubscriptionItem::Event(ev) = item {
                                if ev.verify().is_ok() && tx.send(ev).is_err() {
                                    break;
                                }
                            }
                        }
                    }));
                }
                drop(ev_tx);

                let _ = rt.sync_multi_device_all().await;
                let mut seen = HashSet::new();
                let mut poll_tick = tokio::time::interval(std::time::Duration::from_secs(90));
                poll_tick.tick().await;
                loop {
                    tokio::select! {
                        maybe_ev = ev_rx.recv() => {
                            let Some(ev) = maybe_ev else { break; };
                            if !seen.insert(ev.id.clone()) {
                                continue;
                            }
                            if ev.pubkey == folder_keys.author_pubkey_hex() && ev.d_tag() == folder_keys.d_tag {
                                if let Ok(raw) = folder_keys.open(&ev.content) {
                                    let remote = FolderDoc::decode(&raw);
                                    let changed = {
                                        let store = rt.store.lock().unwrap();
                                        let local = store.load_folders().unwrap_or_default();
                                        let merged = FolderDoc::merge(&remote, &local).prune(now_unix_secs());
                                        let changed = merged != local;
                                        if changed {
                                            let _ = store.save_folders(&merged);
                                        }
                                        changed
                                    };
                                    if changed {
                                        let _ = rt.events_tx.send(RuntimeEvent::SettingsChanged);
                                    }
                                }
                            } else if ev.pubkey == read_keys.author_pubkey_hex() && ev.d_tag() == read_keys.d_tag {
                                if let Ok(raw) = read_keys.open(&ev.content) {
                                    let doc = read_marks::decode(&raw);
                                    let changed_gids = rt
                                        .store
                                        .lock()
                                        .unwrap()
                                        .raise_read_marks(&doc)
                                        .unwrap_or_default();
                                    for gid in changed_gids {
                                        let _ = rt.events_tx.send(RuntimeEvent::GroupUpdated { gid });
                                    }
                                }
                            }
                        }
                        ev = rt_events.recv() => match ev {
                            Ok(RuntimeEvent::SettingsChanged)
                            | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                                let new_cfg = rt.md_config().unwrap_or_default();
                                if !new_cfg.enabled || new_cfg.dek_hex != cfg.dek_hex {
                                    break;
                                }
                            }
                            Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                                for h in sub_tasks { h.abort(); }
                                return;
                            }
                            _ => {}
                        },
                        _ = poll_tick.tick() => {
                            let _ = rt.sync_multi_device_all().await;
                        }
                    }
                }
                for h in sub_tasks {
                    h.abort();
                }
            }
        })
    }

    pub fn mark_group_read(&self, gid: &str) -> Result<(), RuntimeError> {
        let store = self.store.lock().unwrap();
        store.mark_group_read(gid)?;
        Ok(())
    }

    pub fn export_backup_json(
        &self,
        passphrase: Option<&str>,
        include_messages: bool,
        app_version: &str,
    ) -> Result<String, RuntimeError> {
        let doc: BackupDocument = {
            let store = self.store.lock().unwrap();
            store.export_backup(include_messages, app_version, now_unix_millis())?
        };
        let plain =
            BackupCodec::encode(&doc).map_err(|e| RuntimeError::Backup(e.to_string()))?;
        match passphrase.map(str::trim).filter(|p| !p.is_empty()) {
            Some(pass) => BackupEnvelope::seal_with_passphrase(&plain, pass)
                .map_err(|e| RuntimeError::Backup(e.to_string())),
            None => Ok(plain),
        }
    }

    /// Merges a backup document into the live session without replacing the
    /// account identity: coordinators, groups (with their MLS ratchet state),
    /// and messages are upserted into the store. The backup must belong to the
    /// signed-in identity — restoring someone else's backup would leak their
    /// messages into a foreign account, so owner mismatch is an error.
    pub fn merge_backup_json(
        &self,
        backup_json: &str,
        passphrase: Option<&str>,
    ) -> Result<crate::store::BackupMergeStats, RuntimeError> {
        let plain_json = match BackupEnvelope::lock_kind(backup_json) {
            BackupLock::None => backup_json.to_string(),
            BackupLock::Passphrase => {
                let pass = passphrase
                    .map(str::trim)
                    .filter(|p| !p.is_empty())
                    .ok_or_else(|| {
                        RuntimeError::Backup("This backup requires a passphrase".into())
                    })?;
                BackupEnvelope::open_with_passphrase(backup_json, pass)
                    .map_err(|e| RuntimeError::Backup(e.to_string()))?
            }
            BackupLock::Nip44 { .. } => {
                let keys = self.signer.local_keys().ok_or_else(|| {
                    RuntimeError::Backup(
                        "This backup is locked to a Nostr key and this session uses a remote signer; restore it at sign-in instead".into(),
                    )
                })?;
                BackupEnvelope::open_with_signer(backup_json, &keys)
                    .map_err(|e| RuntimeError::Backup(e.to_string()))?
            }
        };
        let doc =
            BackupCodec::decode(&plain_json).map_err(|e| RuntimeError::Backup(e.to_string()))?;
        let owner = doc.manifest.owner_pubkey.to_ascii_lowercase();
        let own = self.pubkey_hex().to_ascii_lowercase();
        if !owner.is_empty() && owner != own {
            let prefix: String = owner.chars().take(8).collect();
            return Err(RuntimeError::Backup(format!(
                "This backup belongs to a different identity ({prefix}…); sign in with that identity to restore it"
            )));
        }
        let store = self.store.lock().unwrap();
        Ok(store.merge_backup(&doc, &own, now_unix_millis())?)
    }

    pub fn add_coordinator(
        &self,
        pubkey_or_npub: &str,
        label: Option<&str>,
        relays: Vec<String>,
        is_default: bool,
    ) -> Result<CoordinatorRecord, RuntimeError> {
        let (pk, hint_relays, hint_label) = links::parse_coordinator_target(pubkey_or_npub)
            .ok_or_else(|| RuntimeError::Invalid("Invalid coordinator public key or link".into()))?;
        let explicit = normalize_relays(&relays);
        let pinned = !explicit.is_empty();
        let chosen = if pinned {
            explicit
        } else {
            let hints = normalize_relays(&hint_relays);
            if !hints.is_empty() {
                hints
            } else {
                instance::active()
                    .default_coordinator()
                    .relays
                    .iter()
                    .map(|s| s.to_string())
                    .collect()
            }
        };
        let label_final = label
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or(hint_label)
            .or_else(|| instance::active().coordinator_label(&pk).map(str::to_string))
            .unwrap_or_else(|| pk[..8].to_string());
        let rec = CoordinatorRecord {
            pubkey: pk,
            label: label_final,
            relays: chosen,
            is_default,
            created_at: now_unix_millis(),
            relays_pinned: pinned,
            last_ok_at: None,
            last_error: None,
        };
        {
            let store = self.store.lock().unwrap();
            store.upsert_coordinator(&rec)?;
        }
        let _ = self.events_tx.send(RuntimeEvent::CoordinatorsChanged);
        Ok(rec)
    }

    pub async fn add_coordinator_with_discovery(
        &self,
        input: &str,
        label: Option<&str>,
        relays: Vec<String>,
        relays_pinned: bool,
        is_default: bool,
    ) -> Result<CoordinatorRecord, RuntimeError> {
        let (pk, hint_relays, hint_label) = links::parse_coordinator_target(input)
            .ok_or_else(|| RuntimeError::Invalid("Invalid coordinator public key or link".into()))?;
        let explicit = normalize_relays(&relays);
        let pinned = relays_pinned || !explicit.is_empty();
        let mut chosen = if !explicit.is_empty() {
            explicit
        } else {
            normalize_relays(&hint_relays)
        };
        if chosen.is_empty()
            && !pinned
            && matches!(self.transport_override, TransportOverride::RealRelays)
        {
            let discovery = self.store_discovery_relays().unwrap_or_default();
            if let Some(rl) = profiles::fetch_coordinator_relays(&self.relays, &pk, &discovery).await
            {
                chosen = profiles::merged_coordinator_relays(&rl);
            }
        }
        if chosen.is_empty() {
            chosen = instance::active()
                .default_coordinator()
                .relays
                .iter()
                .map(|s| s.to_string())
                .collect();
        }
        let label_final = label
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or(hint_label)
            .or_else(|| instance::active().coordinator_label(&pk).map(str::to_string))
            .unwrap_or_else(|| pk[..8].to_string());
        let rec = CoordinatorRecord {
            pubkey: pk.clone(),
            label: label_final,
            relays: chosen,
            is_default,
            created_at: now_unix_millis(),
            relays_pinned: pinned,
            last_ok_at: None,
            last_error: None,
        };
        {
            let store = self.store.lock().unwrap();
            store.upsert_coordinator(&rec)?;
        }
        self.sessions.lock().await.remove(&pk);
        let _ = self.events_tx.send(RuntimeEvent::CoordinatorsChanged);
        Ok(rec)
    }

    pub async fn set_default_coordinator(&self, pubkey: &str) -> Result<(), RuntimeError> {
        let pk = normalize_pubkey(pubkey)
            .ok_or_else(|| RuntimeError::Invalid("Invalid coordinator public key".into()))?;
        {
            let store = self.store.lock().unwrap();
            store.set_default_coordinator(&pk)?;
        }
        let _ = self.events_tx.send(RuntimeEvent::CoordinatorsChanged);
        Ok(())
    }

    pub async fn update_coordinator_relays(
        &self,
        pubkey: &str,
        relays: Vec<String>,
        pinned: bool,
    ) -> Result<(), RuntimeError> {
        let pk = normalize_pubkey(pubkey)
            .ok_or_else(|| RuntimeError::Invalid("Invalid coordinator public key".into()))?;
        let norm = normalize_relays(&relays);
        if norm.is_empty() {
            return Err(RuntimeError::Invalid(
                "Enter at least one valid ws:// or wss:// relay URL".into(),
            ));
        }
        {
            let store = self.store.lock().unwrap();
            store.update_coordinator_relays(&pk, &norm, pinned)?;
        }
        self.sessions.lock().await.remove(&pk);
        let _ = self.events_tx.send(RuntimeEvent::CoordinatorsChanged);
        Ok(())
    }

    pub async fn rediscover_coordinator_relays(
        &self,
        pubkey: &str,
    ) -> Result<Vec<String>, RuntimeError> {
        let pk = normalize_pubkey(pubkey)
            .ok_or_else(|| RuntimeError::Invalid("Invalid coordinator public key".into()))?;
        let discovery = self.store_discovery_relays()?;
        let row = profiles::fetch_coordinator_relays(&self.relays, &pk, &discovery)
            .await
            .ok_or_else(|| {
                RuntimeError::Invalid(
                    "No NIP-65 kind-10002 relay list found for this coordinator on discovery relays"
                        .into(),
                )
            })?;
        let discovered = profiles::merged_coordinator_relays(&row);
        if discovered.is_empty() {
            return Err(RuntimeError::Invalid(
                "Coordinator NIP-65 relay list contained no valid relay URLs".into(),
            ));
        }
        {
            let store = self.store.lock().unwrap();
            store.update_coordinator_relays(&pk, &discovered, false)?;
        }
        self.sessions.lock().await.remove(&pk);
        let _ = self.events_tx.send(RuntimeEvent::CoordinatorsChanged);
        Ok(discovered)
    }

    pub async fn remove_coordinator(&self, pubkey: &str) -> Result<(), RuntimeError> {
        let pk = pubkey.to_ascii_lowercase();
        {
            let store = self.store.lock().unwrap();
            store.remove_coordinator(&pk)?;
        }
        let mut sessions = self.sessions.lock().await;
        sessions.remove(&pk);
        let _ = self.events_tx.send(RuntimeEvent::CoordinatorsChanged);
        Ok(())
    }

    fn record_coordinator_result(&self, coord_pk: &str, ok: Result<(), &str>) {
        let updated = {
            let store = self.store.lock().unwrap();
            match ok {
                Ok(()) => store
                    .set_coordinator_health(coord_pk, Some(now_unix_millis()), None)
                    .is_ok(),
                Err(err) => store
                    .set_coordinator_health(coord_pk, None, Some(err))
                    .is_ok(),
            }
        };
        if updated {
            let _ = self.events_tx.send(RuntimeEvent::CoordinatorsChanged);
        }
    }

    pub fn default_coordinator_pubkey(&self) -> Result<String, RuntimeError> {
        let coords = self.store_coordinators()?;
        Ok(coords
            .into_iter()
            .find(|c| c.is_default)
            .map(|c| c.pubkey)
            .unwrap_or_else(|| instance::active().default_coordinator().pubkey.to_string()))
    }

    pub async fn session(&self, coordinator_pubkey: &str) -> Result<CordnCoordinatorApi, RuntimeError> {
        let pk = coordinator_pubkey.trim().to_ascii_lowercase();
        {
            let sessions = self.sessions.lock().await;
            if let Some(api) = sessions.get(&pk) {
                return Ok(api.clone());
            }
        }
        let relays = {
            let store = self.store.lock().unwrap();
            store
                .coordinators()?
                .into_iter()
                .find(|c| c.pubkey == pk)
                .map(|c| c.relays)
                .filter(|r| !r.is_empty())
                .unwrap_or_else(|| vec!["wss://relay.damus.io".into(), "wss://nos.lol".into()])
        };
        let transport: Arc<dyn ContextVmTransport> = match &self.transport_override {
            TransportOverride::RealRelays => {
                Arc::new(RelayTransport::new((*self.relays).clone(), relays))
            }
            TransportOverride::Fixed(t) => t.clone(),
        };
        let cfg = ContextVmConfig::default();
        let stable = ContextVmClient::with_signer(
            pk.clone(),
            self.signer.clone(),
            transport.clone(),
            cfg.clone(),
        );
        let ephemeral =
            ContextVmClient::new(pk.clone(), self.ephemeral.clone(), transport, cfg);
        let api = CordnCoordinatorApi::new(stable, ephemeral);
        let mut sessions = self.sessions.lock().await;
        Ok(sessions.entry(pk).or_insert(api).clone())
    }

    async fn group_lock(&self, gid: &str) -> Arc<AsyncMutex<()>> {
        let mut locks = self.group_locks.lock().await;
        locks
            .entry(gid.to_string())
            .or_insert_with(|| Arc::new(AsyncMutex::new(())))
            .clone()
    }

    // ---- KeyPackages

    pub async fn publish_key_package(
        &self,
        coordinator_pubkey: &str,
        last_resort: bool,
    ) -> Result<KeyPackageRecord, RuntimeError> {
        let pk = coordinator_pubkey.to_ascii_lowercase();
        let gen_kp = generate_cordn_key_package(&self.signer.pubkey_hex(), last_resort)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let kp_64 = B64.encode(&gen_kp.kp_bytes);
        let api = self.session(&pk).await?;
        if let Err(e) = api.kp_publish(&gen_kp.kp_ref_hex, &kp_64).await {
            let msg = e.to_string();
            self.record_coordinator_result(&pk, Err(&msg));
            return Err(RuntimeError::Coordinator(msg));
        }
        self.record_coordinator_result(&pk, Ok(()));
        let rec = KeyPackageRecord {
            kp_ref: gen_kp.kp_ref_hex,
            coordinator_pubkey: pk,
            kp_bytes: gen_kp.kp_bytes,
            priv_bytes: gen_kp.bundle_bytes,
            is_last_resort: gen_kp.is_last_resort,
            consumed: false,
            created_at: now_unix_millis(),
        };
        {
            let store = self.store.lock().unwrap();
            store.save_key_package(&rec)?;
        }
        Ok(rec)
    }

    pub async fn reconcile_key_packages(
        &self,
        coordinator_pubkey: &str,
    ) -> Result<KeyPackageRecord, RuntimeError> {
        let pk = coordinator_pubkey.to_ascii_lowercase();
        let api = self.session(&pk).await?;
        let existing_local = {
            let store = self.store.lock().unwrap();
            store.last_resort_key_package(&pk)?
        };
        if let Some(rec) = existing_local {
            // Check if server still lists a key package matching this ref.
            match api.kp_list().await {
                Ok(list) => {
                    self.record_coordinator_result(&pk, Ok(()));
                    let own_pk = self.signer.pubkey_hex();
                    let served = list
                        .key_packages
                        .iter()
                        .any(|k| k.pk.eq_ignore_ascii_case(&own_pk) && k.kp_ref == rec.kp_ref);
                    if served {
                        return Ok(rec);
                    }
                }
                Err(e) => {
                    let msg = e.to_string();
                    self.record_coordinator_result(&pk, Err(&msg));
                    return Err(RuntimeError::Coordinator(msg));
                }
            }
            // Republish existing or mint new if missing on coordinator.
            let kp_64 = B64.encode(&rec.kp_bytes);
            if api.kp_publish(&rec.kp_ref, &kp_64).await.is_ok() {
                self.record_coordinator_result(&pk, Ok(()));
                tracing::info!(
                    coord = &pk[..pk.len().min(8)],
                    uploaded = false,
                    "reconciled coordinator key package"
                );
                return Ok(rec);
            }
        }
        let published = self.publish_key_package(&pk, true).await;
        match &published {
            Ok(_) => tracing::info!(
                coord = &pk[..pk.len().min(8)],
                uploaded = true,
                "published replacement coordinator key package"
            ),
            Err(err) => tracing::warn!(
                coord = &pk[..pk.len().min(8)],
                error = %err,
                "failed to reconcile coordinator key package"
            ),
        }
        published
    }

    pub async fn reconcile_all_coordinators(&self) -> Vec<(String, Result<(), String>)> {
        let coords = self.store_coordinators().unwrap_or_default();
        futures_util::future::join_all(coords.into_iter().map(|c| async move {
            let pk = c.pubkey;
            let r = self
                .reconcile_key_packages(&pk)
                .await
                .map(|_| ())
                .map_err(|e| e.to_string());
            (pk, r)
        }))
        .await
    }

    // ---- Groups, DMs & Invites

    pub async fn create_group(
        &self,
        coordinator_pubkey: Option<&str>,
        name: &str,
        description: &str,
        extra_admins: Vec<String>,
        gid: Option<String>,
    ) -> Result<GroupRecord, RuntimeError> {
        self.create_group_with_icon(coordinator_pubkey, name, description, extra_admins, gid, None)
            .await
    }

    pub async fn create_group_with_icon(
        &self,
        coordinator_pubkey: Option<&str>,
        name: &str,
        description: &str,
        extra_admins: Vec<String>,
        gid: Option<String>,
        icon: Option<String>,
    ) -> Result<GroupRecord, RuntimeError> {
        let coord = match coordinator_pubkey {
            Some(c) => normalize_pubkey(c)
                .ok_or_else(|| RuntimeError::Invalid("Invalid coordinator pubkey".into()))?,
            None => self.default_coordinator_pubkey()?,
        };
        let gid = gid.unwrap_or_else(new_random_gid);
        let own_pk = self.signer.pubkey_hex().to_string();
        let mut admins = vec![own_pk.clone()];
        for a in extra_admins {
            if let Some(norm) = normalize_pubkey(&a)
                && !admins.contains(&norm)
            {
                admins.push(norm);
            }
        }
        let desc = description.trim();
        let meta = GroupMetadata {
            name: name.trim().to_string(),
            description: (!desc.is_empty()).then(|| desc.to_string()),
            admin_pubkeys: admins,
            icon,
            image_url: None,
        };
        let group = CordnGroup::create(&gid, &own_pk, Some(&meta))
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let snap = group.snapshot().map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let now = now_unix_millis();
        let rec = GroupRecord {
            gid,
            coordinator_pubkey: coord,
            epoch: group.epoch(),
            last_cursor: 0,
            fetch_cursor: 0,
            join_epoch: group.epoch(),
            status: "active".into(),
            metadata: Some(meta),
            state_bytes: snap,
            created_at: now,
            unread_count: 0,
            mention_count: 0,
            last_read_cursor: 0,
            member_count: 1,
            other_member: None,
            behind_cursor: None,
            branch: None,
        };
        {
            let store = self.store.lock().unwrap();
            store.save_group(&rec)?;
        }
        let _ = self.events_tx.send(RuntimeEvent::GroupUpdated {
            gid: rec.gid.clone(),
        });
        Ok(rec)
    }

    pub async fn create_dm(
        &self,
        target_pubkey_or_npub: &str,
        coordinator_pubkey: Option<&str>,
    ) -> Result<GroupRecord, RuntimeError> {
        let (target_pk, hint_relays) = links::parse_user_target(target_pubkey_or_npub)
            .ok_or_else(|| {
                RuntimeError::Invalid("Enter a valid npub, nprofile, nostr: link, or 64-hex pubkey".into())
            })?;
        if target_pk == self.signer.pubkey_hex() {
            return Err(RuntimeError::Invalid("Cannot start a DM with yourself".into()));
        }
        if !hint_relays.is_empty() && matches!(self.transport_override, TransportOverride::RealRelays) {
            let _ = self
                .fetch_profiles_with_hints(&[target_pk.clone()], &hint_relays)
                .await;
        }
        // Return existing active 2-member DM if present.
        if let Some(existing) = self
            .store_snapshot_groups()?
            .into_iter()
            .find(|g| g.status == "active" && g.other_member.as_deref() == Some(target_pk.as_str()))
        {
            return Ok(existing);
        }

        let created = self
            .create_group(
                coordinator_pubkey,
                "",
                "",
                vec![target_pk.clone()],
                None,
            )
            .await?;
        if let Err(err) = self.invite_members(&created.gid, &[target_pk]).await {
            // Mark aborted group inactive so empty failed DM doesn't clutter rail.
            let mut failed = created.clone();
            failed.status = "inactive".into();
            let store = self.store.lock().unwrap();
            let _ = store.save_group(&failed);
            return Err(err);
        }
        self.store_group(&created.gid)?
            .ok_or_else(|| RuntimeError::Invalid("Group disappeared after invite".into()))
    }

    pub async fn invite_members(
        &self,
        gid: &str,
        target_pubkeys: &[String],
    ) -> Result<Vec<String>, RuntimeError> {
        let lock = self.group_lock(gid).await;
        let _guard = lock.lock().await;
        let record = self
            .store_group(gid)?
            .ok_or_else(|| RuntimeError::Invalid(format!("Group {gid} not found")))?;
        if record.status != "active" {
            return Err(RuntimeError::Invalid(format!("Group {gid} is {}", record.status)));
        }

        let mut group = CordnGroup::restore_snapshot(&record.state_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let existing_pks: HashSet<String> = group
            .members()
            .into_iter()
            .map(|(_, pk)| pk.to_ascii_lowercase())
            .collect();
        let mut wanted = Vec::new();
        let mut extra_relays = Vec::new();
        for p in target_pubkeys {
            if let Some((pk, hints)) = links::parse_user_target(p)
                && !existing_pks.contains(&pk)
                && !wanted.contains(&pk)
            {
                wanted.push(pk);
                extra_relays.extend(hints);
            }
        }
        if wanted.is_empty() {
            return Ok(Vec::new());
        }
        if !extra_relays.is_empty()
            && matches!(self.transport_override, TransportOverride::RealRelays)
        {
            let _ = self.fetch_profiles_with_hints(&wanted, &extra_relays).await;
        }

        let api = self.session(&record.coordinator_pubkey).await?;
        let mut taken = Vec::new();
        for pk in &wanted {
            let out = match api.kp_take(pk).await {
                Ok(out) => out,
                Err(e) => {
                    let msg = e.to_string();
                    self.record_coordinator_result(&record.coordinator_pubkey, Err(&msg));
                    return Err(RuntimeError::Coordinator(msg));
                }
            };
            let Some(pkg) = out.key_package else {
                continue;
            };
            let kp_bytes = verify_taken_key_package(&pkg, pk)
                .map_err(|e| RuntimeError::Invalid(format!("Invalid key package for {pk}: {e}")))?;
            let info = inspect_key_package(&kp_bytes)
                .map_err(|e| RuntimeError::Mls(format!("Malformed key package: {e}")))?;
            taken.push((pk.clone(), info.kp_ref_hex, kp_bytes));
        }
        if taken.is_empty() {
            return Err(RuntimeError::Invalid(
                "No valid KeyPackages available on coordinator for target user(s)".into(),
            ));
        }

        let pre_key = group
            .exporter_group_payload()
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let kp_slices: Vec<&[u8]> = taken.iter().map(|(_, _, b)| b.as_slice()).collect();
        let commit_res = group
            .commit_add_members(&kp_slices)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let sealed_commit = SealedPayload::seal(&pre_key, &commit_res.framed_commit_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;

        // Persist post-commit MLS state BEFORE posting commit.
        let own_pk = self.signer.pubkey_hex();
        let post_snap = group.snapshot().map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let members_now = group.members();
        let other = group.other_member(&own_pk);
        let meta = group.metadata();
        {
            let store = self.store.lock().unwrap();
            store.save_group(&GroupRecord {
                gid: gid.to_string(),
                coordinator_pubkey: record.coordinator_pubkey.clone(),
                epoch: group.epoch(),
                last_cursor: record.last_cursor,
                fetch_cursor: record.fetch_cursor,
                join_epoch: record.join_epoch,
                status: record.status.clone(),
                metadata: meta.clone(),
                state_bytes: post_snap,
                created_at: record.created_at,
                unread_count: record.unread_count,
                mention_count: record.mention_count,
                last_read_cursor: record.last_read_cursor,
                member_count: members_now.len(),
                other_member: other,
                behind_cursor: record.behind_cursor,
                branch: record.branch.clone(),
            })?;
            // Store empty echo record so our own echoed commit advances cleanly without decryption error.
            store.record_outbound_echo(&OutboundEchoRecord {
                sealed_b64: sealed_commit.clone(),
                gid: gid.to_string(),
                event_id: format!("commit-{}", now_unix_millis()),
                kind: KIND_SYSTEM,
                created_at: now_unix_secs(),
                content: format!(
                    "Added {}",
                    taken
                        .iter()
                        .map(|(pk, _, _)| format!("nostr:{}", crate::nostr::bech32::encode_npub(pk).unwrap_or_else(|| pk.clone())))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                tags: Vec::new(),
                media_key: None,
            })?;
        }

        let posted = match api.msg_post(gid, &sealed_commit).await {
            Ok(p) => {
                self.record_coordinator_result(&record.coordinator_pubkey, Ok(()));
                p
            }
            Err(e) => {
                let msg = e.to_string();
                self.record_coordinator_result(&record.coordinator_pubkey, Err(&msg));
                return Err(RuntimeError::Coordinator(msg));
            }
        };

        if let Some(welcome_bytes) = commit_res.welcome_bytes.as_deref() {
            let welcome_64 = B64.encode(welcome_bytes);
            for (pk, kp_ref, _) in &taken {
                api.welcome_store(pk, kp_ref, &welcome_64, Some(posted.cursor))
                    .await
                    .map_err(|e| RuntimeError::Coordinator(e.to_string()))?;
            }
        }

        // Persist local system message + updated cursor.
        let sys_msg = MessageRecord {
            gid: gid.to_string(),
            cursor: posted.cursor,
            event_id: format!("sys-add-{}-{}", posted.cursor, now_unix_millis()),
            sender: own_pk.to_string(),
            kind: KIND_SYSTEM,
            created_at: now_unix_secs(),
            at_ms: posted.at,
            direction: "outbound".into(),
            content: format!("Invited {} member(s)", taken.len()),
            tags: Vec::new(),
            media_key: None,
        };
        {
            let store = self.store.lock().unwrap();
            store.insert_messages(&[sys_msg.clone()])?;
            if let Some(mut g) = store.load_group(gid)? {
                g.last_cursor = g.last_cursor.max(posted.cursor);
                g.fetch_cursor = g.fetch_cursor.max(posted.cursor);
                store.save_group(&g)?;
            }
        }
        let _ = self.events_tx.send(RuntimeEvent::MessagesAdded {
            gid: gid.to_string(),
            messages: vec![sys_msg],
        });
        let _ = self.events_tx.send(RuntimeEvent::GroupUpdated {
            gid: gid.to_string(),
        });
        Ok(taken.into_iter().map(|(pk, _, _)| pk).collect())
    }

    pub async fn update_group_metadata(
        &self,
        gid: &str,
        name: Option<&str>,
        description: Option<&str>,
    ) -> Result<GroupMetadata, RuntimeError> {
        let lock = self.group_lock(gid).await;
        let _guard = lock.lock().await;
        let record = self
            .store_group(gid)?
            .ok_or_else(|| RuntimeError::Invalid(format!("Group {gid} not found")))?;
        let mut group = CordnGroup::restore_snapshot(&record.state_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let mut meta = group.metadata().unwrap_or_else(|| GroupMetadata {
            name: String::new(),
            description: None,
            admin_pubkeys: vec![self.signer.pubkey_hex().to_string()],
            icon: None,
            image_url: None,
        });
        if let Some(n) = name {
            meta.name = n.trim().to_string();
        }
        if let Some(d) = description {
            let trimmed = d.trim();
            meta.description = (!trimmed.is_empty()).then(|| trimmed.to_string());
        }
        let pre_key = group
            .exporter_group_payload()
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let commit_res = group
            .commit_metadata(&meta)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let sealed_commit = SealedPayload::seal(&pre_key, &commit_res.framed_commit_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let snap = group.snapshot().map_err(|e| RuntimeError::Mls(e.to_string()))?;
        {
            let store = self.store.lock().unwrap();
            let mut updated = record.clone();
            updated.epoch = group.epoch();
            updated.metadata = Some(meta.clone());
            updated.state_bytes = snap;
            store.save_group(&updated)?;
            store.record_outbound_echo(&OutboundEchoRecord {
                sealed_b64: sealed_commit.clone(),
                gid: gid.to_string(),
                event_id: format!("meta-{}", now_unix_millis()),
                kind: KIND_SYSTEM,
                created_at: now_unix_secs(),
                content: "Updated group details".into(),
                tags: Vec::new(),
                media_key: None,
            })?;
        }
        let api = self.session(&record.coordinator_pubkey).await?;
        let posted = match api.msg_post(gid, &sealed_commit).await {
            Ok(p) => {
                self.record_coordinator_result(&record.coordinator_pubkey, Ok(()));
                p
            }
            Err(e) => {
                let msg = e.to_string();
                self.record_coordinator_result(&record.coordinator_pubkey, Err(&msg));
                return Err(RuntimeError::Coordinator(msg));
            }
        };
        {
            let store = self.store.lock().unwrap();
            if let Some(mut g) = store.load_group(gid)? {
                g.last_cursor = g.last_cursor.max(posted.cursor);
                g.fetch_cursor = g.fetch_cursor.max(posted.cursor);
                store.save_group(&g)?;
            }
        }
        let _ = self.events_tx.send(RuntimeEvent::GroupUpdated {
            gid: gid.to_string(),
        });
        Ok(meta)
    }

    pub async fn remove_member(
        &self,
        gid: &str,
        member_pubkey_or_npub: &str,
    ) -> Result<GroupRecord, RuntimeError> {
        let (target_pk, _) = links::parse_user_target(member_pubkey_or_npub).ok_or_else(|| {
            RuntimeError::Invalid("Enter a valid npub, nprofile, or 64-hex pubkey".into())
        })?;
        let own_pk = self.signer.pubkey_hex().to_string();
        if target_pk.eq_ignore_ascii_case(&own_pk) {
            return Err(RuntimeError::Invalid(
                "Use Leave Group to remove yourself".into(),
            ));
        }

        let lock = self.group_lock(gid).await;
        let _guard = lock.lock().await;
        let record = self
            .store_group(gid)?
            .ok_or_else(|| RuntimeError::Invalid(format!("Group {gid} not found")))?;
        if record.status != "active" {
            return Err(RuntimeError::Invalid(format!(
                "Group {gid} is {}",
                record.status
            )));
        }

        let mut group = CordnGroup::restore_snapshot(&record.state_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        if !group.is_admin(&own_pk) {
            return Err(RuntimeError::Invalid(
                "Only group admins can remove members".into(),
            ));
        }
        let leaf_idx = group
            .members()
            .into_iter()
            .find(|(_, pk)| pk.eq_ignore_ascii_case(&target_pk))
            .map(|(leaf, _)| leaf)
            .ok_or_else(|| RuntimeError::Invalid("That user is not a member of this group".into()))?;

        let pre_key = group
            .exporter_group_payload()
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let commit_res = group
            .commit_remove_member(leaf_idx)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let sealed_commit = SealedPayload::seal(&pre_key, &commit_res.framed_commit_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;

        let post_snap = group.snapshot().map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let members_now = group.members();
        let other = group.other_member(&own_pk);
        let meta = group.metadata();
        {
            let store = self.store.lock().unwrap();
            store.save_group(&GroupRecord {
                gid: gid.to_string(),
                coordinator_pubkey: record.coordinator_pubkey.clone(),
                epoch: group.epoch(),
                last_cursor: record.last_cursor,
                fetch_cursor: record.fetch_cursor,
                join_epoch: record.join_epoch,
                status: record.status.clone(),
                metadata: meta,
                state_bytes: post_snap,
                created_at: record.created_at,
                unread_count: record.unread_count,
                mention_count: record.mention_count,
                last_read_cursor: record.last_read_cursor,
                member_count: members_now.len(),
                other_member: other,
                behind_cursor: record.behind_cursor,
                branch: record.branch.clone(),
            })?;
            store.record_outbound_echo(&OutboundEchoRecord {
                sealed_b64: sealed_commit.clone(),
                gid: gid.to_string(),
                event_id: format!("rm-{}", now_unix_millis()),
                kind: KIND_SYSTEM,
                created_at: now_unix_secs(),
                content: "Removed member".into(),
                tags: Vec::new(),
                media_key: None,
            })?;
        }

        let api = self.session(&record.coordinator_pubkey).await?;
        let posted = match api.msg_post(gid, &sealed_commit).await {
            Ok(p) => {
                self.record_coordinator_result(&record.coordinator_pubkey, Ok(()));
                p
            }
            Err(e) => {
                let msg = e.to_string();
                self.record_coordinator_result(&record.coordinator_pubkey, Err(&msg));
                return Err(RuntimeError::Coordinator(msg));
            }
        };

        let sys_msg = MessageRecord {
            gid: gid.to_string(),
            cursor: posted.cursor,
            event_id: format!("sys-rm-{}-{}", posted.cursor, now_unix_millis()),
            sender: own_pk,
            kind: KIND_SYSTEM,
            created_at: now_unix_secs(),
            at_ms: posted.at,
            direction: "outbound".into(),
            content: "Removed member".into(),
            tags: Vec::new(),
            media_key: None,
        };
        {
            let store = self.store.lock().unwrap();
            store.insert_messages(&[sys_msg.clone()])?;
            if let Some(mut g) = store.load_group(gid)? {
                g.last_cursor = g.last_cursor.max(posted.cursor);
                g.fetch_cursor = g.fetch_cursor.max(posted.cursor);
                store.save_group(&g)?;
            }
        }
        let _ = self.events_tx.send(RuntimeEvent::MessagesAdded {
            gid: gid.to_string(),
            messages: vec![sys_msg],
        });
        let _ = self.events_tx.send(RuntimeEvent::GroupUpdated {
            gid: gid.to_string(),
        });
        self.store_group(gid)?
            .ok_or_else(|| RuntimeError::Invalid(format!("Group {gid} missing after remove")))
    }

    pub async fn leave_group(&self, gid: &str) -> Result<(), RuntimeError> {
        let lock = self.group_lock(gid).await;
        let _guard = lock.lock().await;
        {
            let store = self.store.lock().unwrap();
            if store.load_group(gid)?.is_none() {
                return Err(RuntimeError::Invalid(format!("Group {gid} not found")));
            }
            store.set_group_status(gid, "left")?;
        }
        let _ = self.events_tx.send(RuntimeEvent::GroupUpdated {
            gid: gid.to_string(),
        });
        Ok(())
    }

    pub async fn request_join_link(&self, input: &str) -> Result<GroupRef, RuntimeError> {
        let parsed = links::parse(input);
        let group_ref = match parsed.link {
            Some(CordnLink::Group { reference, .. }) => reference,
            _ => {
                return Err(RuntimeError::Invalid(
                    parsed.error.unwrap_or_else(|| {
                        "Enter a valid cordn1... invite code or https://staircase.chat link".into()
                    }),
                ));
            }
        };
        let coord_pk = group_ref
            .coordinator_pubkey
            .clone()
            .unwrap_or(self.default_coordinator_pubkey()?);
        if !group_ref.relays.is_empty() {
            let _ = self.add_coordinator(&coord_pk, None, group_ref.relays.clone(), false);
        }
        let kp = self.publish_key_package(&coord_pk, false).await?;
        let api = self.session(&coord_pk).await?;
        api.join_request_store(&group_ref.gid, &kp.kp_ref)
            .await
            .map_err(|e| RuntimeError::Coordinator(e.to_string()))?;
        Ok(group_ref)
    }

    pub fn share_group_link(&self, gid: &str, web_link: bool) -> Result<String, RuntimeError> {
        let g = self
            .store_group(gid)?
            .ok_or_else(|| RuntimeError::Invalid(format!("Group {gid} not found")))?;
        let coords = self.store_coordinators()?;
        let relays = coords
            .into_iter()
            .find(|c| c.pubkey == g.coordinator_pubkey)
            .map(|c| c.relays)
            .unwrap_or_default();
        let gref = GroupRef::new(gid, Some(g.coordinator_pubkey), relays);
        let name = g
            .metadata
            .as_ref()
            .map(|m| m.name.as_str())
            .filter(|s| !s.is_empty());
        let icon = g.metadata.as_ref().and_then(|m| m.icon.as_deref());
        let result = if web_link {
            links::group_share(&gref, name, icon)
        } else {
            links::group_code(&gref, name, icon)
        };
        result.ok_or_else(|| RuntimeError::Invalid("Failed to encode group invite".into()))
    }

    // ---- Inbox & Join Requests

    pub async fn poll_inbox(&self) -> Result<(usize, usize), RuntimeError> {
        let coords = self.store_coordinators()?;
        let own_pk = self.signer.pubkey_hex().to_string();
        let outcomes = futures_util::future::join_all(
            coords
                .into_iter()
                .map(|c| self.poll_coordinator_inbox(c.pubkey, own_pk.clone())),
        )
        .await;
        let mut new_welcomes = 0usize;
        let mut new_joins = 0usize;
        for outcome in outcomes {
            if let Ok((nw, nj)) = outcome {
                new_welcomes += nw;
                new_joins += nj;
            }
        }
        if new_welcomes > 0 {
            let _ = self.events_tx.send(RuntimeEvent::WelcomesUpdated);
        }
        if new_joins > 0 {
            let _ = self.events_tx.send(RuntimeEvent::JoinRequestsUpdated);
        }
        Ok((new_welcomes, new_joins))
    }

    async fn poll_coordinator_inbox(
        &self,
        coord_pk: String,
        own_pk: String,
    ) -> Result<(usize, usize), RuntimeError> {
        let mut new_welcomes = 0usize;
        let mut new_joins = 0usize;
        let api = self.session(&coord_pk).await?;
        let w_acks = {
            let store = self.store.lock().unwrap();
            store.acks(&coord_pk, "welcome")?
        };
        let consumed_w: Vec<ConsumedWelcome> = w_acks
            .iter()
            .map(|a| ConsumedWelcome {
                kp_ref: a.ref_id.clone(),
                at: a.at_ms,
            })
            .collect();
        let mut any_error: Option<String> = None;
        match api.welcome_take(consumed_w).await {
            Ok(w_out) => {
                let store = self.store.lock().unwrap();
                for a in &w_acks {
                    let _ = store.remove_ack(a);
                }
                for w in w_out.welcomes {
                    store.upsert_welcome(&WelcomeRecord {
                        coordinator: coord_pk.clone(),
                        kp_ref: w.kp_ref,
                        at_ms: w.at,
                        after_cursor: w.after,
                        welcome_b64: w.welcome_64,
                        status: "pending".into(),
                        gid: None,
                        sender_pk: None,
                        group_name: None,
                    })?;
                    new_welcomes += 1;
                }
            }
            Err(e) => {
                any_error = Some(e.to_string());
            }
        }

        let admin_gids: Vec<String> = {
            let store = self.store.lock().unwrap();
            store
                .groups()?
                .into_iter()
                .filter(|g| {
                    g.coordinator_pubkey == coord_pk
                        && g.status == "active"
                        && g.metadata.as_ref().is_none_or(|m| m.is_admin(&own_pk))
                })
                .map(|g| g.gid)
                .collect()
        };
        if !admin_gids.is_empty() {
            let j_acks = {
                let store = self.store.lock().unwrap();
                store.acks(&coord_pk, "join")?
            };
            let consumed_j: Vec<ConsumedJoinRequest> = j_acks
                .iter()
                .map(|a| ConsumedJoinRequest {
                    gid: a.gid.clone(),
                    pk: a.ref_id.clone(),
                    at: a.at_ms,
                })
                .collect();
            match api.join_request_take_many(admin_gids, consumed_j).await {
                Ok(j_out) => {
                    let mut to_auto_admit: Vec<(JoinRequestRecord, Option<String>)> = Vec::new();
                    {
                        let folders = self.store_folders().unwrap_or_default();
                        let store = self.store.lock().unwrap();
                        for a in &j_acks {
                            let _ = store.remove_ack(a);
                        }
                        for req in j_out.requests {
                            if req.pk.eq_ignore_ascii_case(&own_pk) {
                                continue;
                            }
                            let rec = JoinRequestRecord {
                                coordinator: coord_pk.clone(),
                                gid: req.gid,
                                requester_pk: req.pk,
                                at_ms: req.at,
                                kp_ref: (!req.kp_ref.is_empty()).then_some(req.kp_ref),
                                status: "pending".into(),
                            };
                            store.upsert_join_request(&rec)?;
                            new_joins += 1;
                            if let Some(fid) = folders.folder_of(&rec.gid)
                                && folders.auto_admit_of(fid)
                            {
                                let greeting = folders
                                    .greet_of(fid)
                                    .then(|| folders.greet_text_of(fid).trim())
                                    .filter(|s| !s.is_empty())
                                    .map(ToString::to_string);
                                to_auto_admit.push((rec, greeting));
                            }
                        }
                    }
                    for (rec, greeting) in to_auto_admit {
                        if self.approve_join_request(&rec).await.is_ok() {
                            if let Some(text) = greeting {
                                let _ = self.send_envelope(&rec.gid, 1, &text, Vec::new()).await;
                            }
                        }
                    }
                }
                Err(e) => {
                    if any_error.is_none() {
                        any_error = Some(e.to_string());
                    }
                }
            }
        }
        match any_error {
            Some(err) => {
                self.record_coordinator_result(&coord_pk, Err(&err));
            }
            None => {
                self.record_coordinator_result(&coord_pk, Ok(()));
            }
        }
        Ok((new_welcomes, new_joins))
    }

    pub async fn accept_welcome(&self, w: &WelcomeRecord) -> Result<GroupRecord, RuntimeError> {
        let kp = {
            let store = self.store.lock().unwrap();
            store.load_key_package(&w.kp_ref)?
        }
        .ok_or_else(|| RuntimeError::Invalid(format!("Missing local key package for welcome {}", w.kp_ref)))?;

        let welcome_bytes = B64
            .decode(&w.welcome_b64)
            .map_err(|_| RuntimeError::Invalid("Invalid welcome base64".into()))?;
        let group = CordnGroup::join_from_welcome(&welcome_bytes, &kp.kp_bytes, &kp.priv_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;

        let gid = group.gid();
        let own_pk = self.signer.pubkey_hex();
        let after = w.after_cursor.unwrap_or(0);
        let snap = group.snapshot().map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let members = group.members();
        let other = group.other_member(&own_pk);
        let meta = group.metadata();
        let rec = GroupRecord {
            gid: gid.clone(),
            coordinator_pubkey: w.coordinator.clone(),
            epoch: group.epoch(),
            last_cursor: after,
            fetch_cursor: after,
            join_epoch: group.epoch(),
            status: "active".into(),
            metadata: meta,
            state_bytes: snap,
            created_at: w.at_ms,
            unread_count: 0,
            mention_count: 0,
            last_read_cursor: 0,
            member_count: members.len(),
            other_member: other,
            behind_cursor: None,
            branch: None,
        };
        {
            let store = self.store.lock().unwrap();
            store.save_group(&rec)?;
            if !kp.is_last_resort {
                store.mark_key_package_consumed(&kp.kp_ref)?;
            }
            store.set_welcome_status(&w.coordinator, &w.kp_ref, w.at_ms, "accepted", Some(&gid))?;
            store.add_ack(&AckRecord {
                coordinator: w.coordinator.clone(),
                kind: "welcome".into(),
                gid: String::new(),
                ref_id: w.kp_ref.clone(),
                at_ms: w.at_ms,
            })?;
        }
        let _ = self.catch_up_group(&gid).await;
        let _ = self.events_tx.send(RuntimeEvent::GroupUpdated { gid: gid.clone() });
        let _ = self.events_tx.send(RuntimeEvent::WelcomesUpdated);
        self.store_group(&gid)?
            .ok_or_else(|| RuntimeError::Invalid("Joined group missing from store".into()))
    }

    pub fn decline_welcome(&self, w: &WelcomeRecord) -> Result<(), RuntimeError> {
        let store = self.store.lock().unwrap();
        store.set_welcome_status(&w.coordinator, &w.kp_ref, w.at_ms, "declined", None)?;
        store.add_ack(&AckRecord {
            coordinator: w.coordinator.clone(),
            kind: "welcome".into(),
            gid: String::new(),
            ref_id: w.kp_ref.clone(),
            at_ms: w.at_ms,
        })?;
        let _ = self.events_tx.send(RuntimeEvent::WelcomesUpdated);
        Ok(())
    }

    pub async fn approve_join_request(&self, req: &JoinRequestRecord) -> Result<(), RuntimeError> {
        let target = req.kp_ref.as_deref().unwrap_or(&req.requester_pk).to_string();
        let lock = self.group_lock(&req.gid).await;
        let _guard = lock.lock().await;
        let record = self
            .store_group(&req.gid)?
            .ok_or_else(|| RuntimeError::Invalid(format!("Group {} not found", req.gid)))?;
        let mut group = CordnGroup::restore_snapshot(&record.state_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let api = self.session(&req.coordinator).await?;
        let taken = api
            .kp_take(&target)
            .await
            .map_err(|e| RuntimeError::Coordinator(e.to_string()))?;
        let Some(pkg) = taken.key_package else {
            let store = self.store.lock().unwrap();
            store.set_join_request_status(
                &req.coordinator,
                &req.gid,
                &req.requester_pk,
                req.at_ms,
                "consumed-elsewhere",
            )?;
            store.add_ack(&AckRecord {
                coordinator: req.coordinator.clone(),
                kind: "join".into(),
                gid: req.gid.clone(),
                ref_id: req.requester_pk.clone(),
                at_ms: req.at_ms,
            })?;
            let _ = self.events_tx.send(RuntimeEvent::JoinRequestsUpdated);
            return Ok(());
        };
        let kp_bytes = verify_taken_key_package(&pkg, &req.requester_pk)
            .map_err(RuntimeError::Invalid)?;
        let info = inspect_key_package(&kp_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let pre_key = group
            .exporter_group_payload()
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;

        let existing_leaf = group
            .members()
            .into_iter()
            .find(|(_, id)| id.eq_ignore_ascii_case(&req.requester_pk))
            .map(|(l, _)| l);
        let commit_res = match existing_leaf {
            Some(leaf) if leaf != group.own_leaf_index() => group
                .commit_replace_members(&[leaf], &[&kp_bytes])
                .map_err(|e| RuntimeError::Mls(e.to_string()))?,
            Some(_) => return Err(RuntimeError::Invalid("Cannot replace self".into())),
            None => group
                .commit_add_members(&[&kp_bytes])
                .map_err(|e| RuntimeError::Mls(e.to_string()))?,
        };
        let sealed_commit = SealedPayload::seal(&pre_key, &commit_res.framed_commit_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let own_pk = self.signer.pubkey_hex();
        let post_snap = group.snapshot().map_err(|e| RuntimeError::Mls(e.to_string()))?;
        {
            let store = self.store.lock().unwrap();
            store.save_group(&GroupRecord {
                gid: req.gid.clone(),
                coordinator_pubkey: record.coordinator_pubkey.clone(),
                epoch: group.epoch(),
                last_cursor: record.last_cursor,
                fetch_cursor: record.fetch_cursor,
                join_epoch: record.join_epoch,
                status: record.status.clone(),
                metadata: group.metadata(),
                state_bytes: post_snap,
                created_at: record.created_at,
                unread_count: record.unread_count,
                mention_count: record.mention_count,
                last_read_cursor: record.last_read_cursor,
                member_count: group.members().len(),
                other_member: group.other_member(&own_pk),
                behind_cursor: record.behind_cursor,
                branch: record.branch.clone(),
            })?;
            store.record_outbound_echo(&OutboundEchoRecord {
                sealed_b64: sealed_commit.clone(),
                gid: req.gid.clone(),
                event_id: format!("join-{}", now_unix_millis()),
                kind: KIND_SYSTEM,
                created_at: now_unix_secs(),
                content: "Approved join request".into(),
                tags: Vec::new(),
                media_key: None,
            })?;
        }
        let posted = api
            .msg_post(&req.gid, &sealed_commit)
            .await
            .map_err(|e| RuntimeError::Coordinator(e.to_string()))?;
        if let Some(wb) = commit_res.welcome_bytes.as_deref() {
            api.welcome_store(
                &req.requester_pk,
                &info.kp_ref_hex,
                &B64.encode(wb),
                Some(posted.cursor),
            )
            .await
            .map_err(|e| RuntimeError::Coordinator(e.to_string()))?;
        }
        {
            let store = self.store.lock().unwrap();
            store.set_join_request_status(
                &req.coordinator,
                &req.gid,
                &req.requester_pk,
                req.at_ms,
                "approved",
            )?;
            store.add_ack(&AckRecord {
                coordinator: req.coordinator.clone(),
                kind: "join".into(),
                gid: req.gid.clone(),
                ref_id: req.requester_pk.clone(),
                at_ms: req.at_ms,
            })?;
        }
        let _ = self.events_tx.send(RuntimeEvent::GroupUpdated {
            gid: req.gid.clone(),
        });
        let _ = self.events_tx.send(RuntimeEvent::JoinRequestsUpdated);
        Ok(())
    }

    pub fn decline_join_request(&self, req: &JoinRequestRecord) -> Result<(), RuntimeError> {
        let store = self.store.lock().unwrap();
        store.set_join_request_status(
            &req.coordinator,
            &req.gid,
            &req.requester_pk,
            req.at_ms,
            "declined",
        )?;
        store.add_ack(&AckRecord {
            coordinator: req.coordinator.clone(),
            kind: "join".into(),
            gid: req.gid.clone(),
            ref_id: req.requester_pk.clone(),
            at_ms: req.at_ms,
        })?;
        let _ = self.events_tx.send(RuntimeEvent::JoinRequestsUpdated);
        Ok(())
    }

    // ---- Chat Sends & Media

    pub async fn send_text(
        &self,
        gid: &str,
        content: &str,
        reply_to: Option<&MessageTarget>,
    ) -> Result<MessageRecord, RuntimeError> {
        self.send_text_with_extra_tags(gid, content, reply_to, Vec::new())
            .await
    }

    pub async fn send_text_with_extra_tags(
        &self,
        gid: &str,
        content: &str,
        reply_to: Option<&MessageTarget>,
        extra_tags: Vec<Vec<String>>,
    ) -> Result<MessageRecord, RuntimeError> {
        let shape = text_outbound(content, reply_to, extra_tags);
        self.send_envelope(gid, shape.kind, &shape.content, shape.tags)
            .await
    }

    /// Encrypts and uploads a custom emoji or inline shrunk GIF to Blossom under the group's
    /// current `encrypted-media` exporter key and returns the `["emoji-media", ...]` tag.
    pub async fn prepare_emoji_media_tag(
        &self,
        gid: &str,
        shortcode: &str,
        filename: &str,
        mime: &str,
        plaintext: &[u8],
    ) -> Result<Vec<String>, RuntimeError> {
        let record = self
            .store_group(gid)?
            .ok_or_else(|| RuntimeError::Invalid(format!("Group {gid} not found")))?;
        let group = CordnGroup::restore_snapshot(&record.state_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let media_key = group
            .exporter_encrypted_media()
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let enc = encrypt_media(&media_key, plaintext, mime, filename)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let servers = {
            let store = self.store.lock().unwrap();
            let _ = store.save_media_cache(&enc.plaintext_hash_hex(), plaintext);
            Self::media_upload_servers(store.blossom_servers()?)
        };
        let uploaded = self
            .blossom
            .upload_with_fallback(&servers, &enc.blob, Some(&self.signer), true)
            .await
            .map_err(|e| RuntimeError::Blossom(e.to_string()))?;
        let mref = MediaReference {
            url: uploaded.url,
            mime: mime.to_string(),
            filename: filename.to_string(),
            plaintext_hash_hex: enc.plaintext_hash_hex(),
            nonce_hex: enc.nonce_hex(),
            version: MEDIA_VERSION.to_string(),
            dim: None,
            blurhash: None,
            thumbhash: None,
            alt: None,
            duration_ms: None,
            waveform: None,
        };
        Ok(crate::codec::imeta::EmojiMedia::build(shortcode, &mref))
    }

    /// Sends a NIP-53 `kind 30312` call announcement (`open` or `closed`) inside the MLS group.
    pub async fn send_call_announcement(
        &self,
        gid: &str,
        announcement: &crate::calls::CallAnnouncement,
    ) -> Result<MessageRecord, RuntimeError> {
        tracing::info!(
            gid = &gid[..gid.len().min(8)],
            status = announcement.status.wire(),
            has_strand = announcement.strand.is_some(),
            "sending Cordn call announcement"
        );
        self.send_envelope(
            gid,
            crate::chat::kinds::KIND_CALL,
            "",
            announcement.tags(),
        )
        .await
    }

    /// Returns `(epoch, e2ee_call_exporter_32, member_pubkeys)` for a group to derive LiveKit E2EE keys.
    pub fn group_call_material(
        &self,
        gid: &str,
    ) -> Result<(u64, [u8; 32], Vec<String>), RuntimeError> {
        let record = self
            .store_group(gid)?
            .ok_or_else(|| RuntimeError::Invalid(format!("Group {gid} not found")))?;
        if record.status != "active" {
            return Err(RuntimeError::Invalid(format!(
                "Group {gid} is {}",
                record.status
            )));
        }
        let group = CordnGroup::restore_snapshot(&record.state_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let exporter = group
            .exporter_call_key()
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let mut members: Vec<String> = group.members().into_iter().map(|(_, pk)| pk).collect();
        if let Some(other) = record.other_member
            && !members.iter().any(|m| m.eq_ignore_ascii_case(&other))
        {
            members.push(other);
        }
        tracing::debug!(
            gid = &gid[..gid.len().min(8)],
            epoch = group.epoch(),
            members = members.len(),
            "derived Cordn group call exporter material"
        );
        Ok((group.epoch(), exporter, members))
    }

    /// Fetches the user's NIP-30 custom emoji packs and GIFs from discovery/search relays.
    pub async fn fetch_user_expressions(
        &self,
    ) -> (Vec<crate::codec::nip30::EmojiPack>, Vec<crate::codec::nip30::UserGif>) {
        if !matches!(self.transport_override, TransportOverride::RealRelays) {
            return (Vec::new(), Vec::new());
        }
        let mut relays = self.store_discovery_relays().unwrap_or_default();
        for sr in self.store_search_relays().unwrap_or_default() {
            if !relays.contains(&sr) {
                relays.push(sr);
            }
        }
        crate::codec::nip30::fetch_user_expressions(&self.relays, &self.pubkey_hex(), &relays).await
    }

    pub async fn send_edit(
        &self,
        gid: &str,
        target: &MessageTarget,
        new_content: &str,
    ) -> Result<MessageRecord, RuntimeError> {
        let tags = edit_tags(target, mention_tags(&mentions::pubkeys_in(new_content)));
        self.send_envelope(
            gid,
            crate::chat::kinds::KIND_EDIT,
            new_content.trim(),
            tags,
        )
        .await
    }

    pub async fn send_delete(
        &self,
        gid: &str,
        target: &MessageTarget,
    ) -> Result<MessageRecord, RuntimeError> {
        self.send_envelope(
            gid,
            crate::chat::kinds::KIND_DELETION,
            "",
            delete_tags(target),
        )
        .await
    }

    pub async fn send_react(
        &self,
        gid: &str,
        target: &MessageTarget,
        emoji: &str,
    ) -> Result<MessageRecord, RuntimeError> {
        self.send_react_with_extra_tags(gid, target, emoji, Vec::new())
            .await
    }

    pub async fn send_react_with_extra_tags(
        &self,
        gid: &str,
        target: &MessageTarget,
        emoji: &str,
        extra_tags: Vec<Vec<String>>,
    ) -> Result<MessageRecord, RuntimeError> {
        let mut tags = reaction_tags(target);
        tags.extend(extra_tags);
        self.send_envelope(
            gid,
            crate::chat::kinds::KIND_REACTION,
            emoji.trim(),
            tags,
        )
        .await
    }

    pub async fn send_pin(
        &self,
        gid: &str,
        target: &MessageTarget,
        pin: bool,
    ) -> Result<MessageRecord, RuntimeError> {
        let op = if pin { PinOp::Add } else { PinOp::Remove };
        self.send_envelope(gid, crate::chat::kinds::KIND_PIN, "", pin_tags(target, op))
            .await
    }

    pub async fn send_poll(
        &self,
        gid: &str,
        draft: &PollDraft,
    ) -> Result<MessageRecord, RuntimeError> {
        let tags = polls::poll_tags(draft, now_unix_secs()).map_err(RuntimeError::Invalid)?;
        self.send_envelope(gid, crate::chat::kinds::KIND_POLL, &draft.question, tags)
            .await
    }

    pub async fn send_vote(
        &self,
        gid: &str,
        target: &MessageTarget,
        option_ids: &[String],
        def: Option<&PollDefinition>,
    ) -> Result<MessageRecord, RuntimeError> {
        let tags = polls::response_tags(target, option_ids).map_err(RuntimeError::Invalid)?;
        let fallback = polls::describe_vote(def, option_ids);
        self.send_envelope(
            gid,
            crate::chat::kinds::KIND_POLL_RESPONSE,
            &fallback,
            tags,
        )
        .await
    }

    /// Blossom servers for uploads: the user's configured servers first,
    /// then any missing defaults as a safety net. Blossom blobs are
    /// encrypted, content-addressed ciphertext, so a fallback server learns
    /// nothing beyond size; configured servers keep priority for everything
    /// they can actually accept, and large media no longer fails outright
    /// when a stale or trimmed server list caps out below video sizes.
    fn media_upload_servers(configured: Vec<String>) -> Vec<String> {
        let mut out = configured;
        for server in instance::active().blossom_servers {
            let trimmed = server.trim_end_matches('/');
            if !out.iter().any(|s| s.trim_end_matches('/') == trimmed) {
                out.push(server.to_string());
            }
        }
        out
    }

    pub async fn send_media(
        &self,
        gid: &str,
        filename: &str,
        mime: &str,
        plaintext: &[u8],
        caption: &str,
        dim: Option<&str>,
        reply_to: Option<&MessageTarget>,
    ) -> Result<MessageRecord, RuntimeError> {
        let lock = self.group_lock(gid).await;
        let _guard = lock.lock().await;
        let _ = self.catch_up_group_locked(gid).await;
        let record = self
            .store_group(gid)?
            .ok_or_else(|| RuntimeError::Invalid(format!("Group {gid} not found")))?;
        let group = CordnGroup::restore_snapshot(&record.state_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let media_key = group
            .exporter_encrypted_media()
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let enc = encrypt_media(&media_key, plaintext, mime, filename)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;

        let servers = {
            let store = self.store.lock().unwrap();
            let _ = store.save_media_cache(&enc.plaintext_hash_hex(), plaintext);
            Self::media_upload_servers(store.blossom_servers()?)
        };
        let uploaded = self
            .blossom
            .upload_with_fallback(&servers, &enc.blob, Some(&self.signer), true)
            .await
            .map_err(|e| RuntimeError::Blossom(e.to_string()))?;
        let mref = MediaReference {
            url: uploaded.url,
            mime: mime.to_string(),
            filename: filename.to_string(),
            plaintext_hash_hex: enc.plaintext_hash_hex(),
            nonce_hex: enc.nonce_hex(),
            version: MEDIA_VERSION.to_string(),
            dim: dim.map(str::to_string),
            blurhash: None,
            thumbhash: None,
            alt: None,
            duration_ms: None,
            waveform: None,
        };
        let shape = text_outbound(caption, reply_to, vec![Imeta::build(&mref)]);
        self.send_envelope_locked(gid, shape.kind, &shape.content, shape.tags)
            .await
    }

    pub async fn download_media(
        &self,
        media_ref: &MediaReference,
        media_key: &[u8],
    ) -> Result<Vec<u8>, RuntimeError> {
        let cache = self.store.lock().unwrap().media_cache();
        let hash_hex = media_ref.plaintext_hash_hex.clone();
        let cached = tokio::task::spawn_blocking(move || {
            let res = cache.load(&hash_hex);
            (cache, res)
        })
        .await
        .map_err(|e| RuntimeError::Blossom(format!("media cache task failed: {e}")))?;
        let (cache, cached_res) = cached;
        if let Some(bytes) = cached_res? {
            return Ok(bytes);
        }
        let blob = self
            .blossom
            .fetch(&media_ref.url)
            .await
            .map_err(|e| RuntimeError::Blossom(e.to_string()))?;
        let key_owned = media_key.to_vec();
        let mref_owned = media_ref.clone();
        tokio::task::spawn_blocking(move || {
            let plain = decrypt_media_ref(&key_owned, &blob, &mref_owned)
                .map_err(|e| RuntimeError::Blossom(e.to_string()))?;
            drop(blob);
            let _ = cache.save(&mref_owned.plaintext_hash_hex, &plain);
            Ok(plain)
        })
        .await
        .map_err(|e| RuntimeError::Blossom(format!("media decrypt task failed: {e}")))?
    }

    pub async fn send_envelope(
        &self,
        gid: &str,
        kind: i32,
        content: &str,
        tags: Vec<Vec<String>>,
    ) -> Result<MessageRecord, RuntimeError> {
        let lock = self.group_lock(gid).await;
        let _guard = lock.lock().await;
        let _ = self.catch_up_group_locked(gid).await;
        self.send_envelope_locked(gid, kind, content, tags).await
    }

    async fn send_envelope_locked(
        &self,
        gid: &str,
        kind: i32,
        content: &str,
        tags: Vec<Vec<String>>,
    ) -> Result<MessageRecord, RuntimeError> {
        let record = self
            .store_group(gid)?
            .ok_or_else(|| RuntimeError::Invalid(format!("Group {gid} not found")))?;
        if record.status != "active" {
            return Err(RuntimeError::Invalid(format!(
                "Group {gid} is {}",
                record.status
            )));
        }
        let mut group = CordnGroup::restore_snapshot(&record.state_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let own_pk = self.signer.pubkey_hex().trim().to_ascii_lowercase();
        let now_secs = now_unix_secs();
        let env = Envelope::build(
            &own_pk,
            u16::try_from(kind).unwrap_or(crate::chat::kinds::KIND_TEXT as u16),
            tags.clone(),
            content,
            now_secs,
        );
        let env_bytes = env.encode();
        let mls_msg = group
            .encrypt_application(&env_bytes, own_pk.as_bytes())
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let key = group
            .exporter_group_payload()
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let sealed = SealedPayload::seal(&key, &mls_msg)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let media_key = carries_encrypted_media(&tags)
            .then(|| group.exporter_encrypted_media().ok())
            .flatten()
            .map(|k| k.to_vec());

        // Persist updated ratchet BEFORE posting so generation can never be reused.
        let snap = group.snapshot().map_err(|e| RuntimeError::Mls(e.to_string()))?;
        {
            let store = self.store.lock().unwrap();
            store.save_group(&GroupRecord {
                state_bytes: snap,
                epoch: group.epoch(),
                member_count: group.members().len(),
                other_member: group.other_member(&own_pk),
                metadata: group.metadata(),
                ..record.clone()
            })?;
            store.record_outbound_echo(&OutboundEchoRecord {
                sealed_b64: sealed.clone(),
                gid: gid.to_string(),
                event_id: env.id.clone(),
                kind,
                created_at: env.created_at,
                content: content.to_string(),
                tags: tags.clone(),
                media_key: media_key.clone(),
            })?;
        }

        let api = self.session(&record.coordinator_pubkey).await?;
        let posted = match api.msg_post(gid, &sealed).await {
            Ok(p) => {
                self.record_coordinator_result(&record.coordinator_pubkey, Ok(()));
                p
            }
            Err(e) => {
                let msg = e.to_string();
                self.record_coordinator_result(&record.coordinator_pubkey, Err(&msg));
                return Err(RuntimeError::Coordinator(msg));
            }
        };
        let msg_row = MessageRecord {
            gid: gid.to_string(),
            cursor: posted.cursor,
            event_id: env.id,
            sender: own_pk,
            kind,
            created_at: env.created_at,
            at_ms: posted.at,
            direction: "outbound".into(),
            content: content.to_string(),
            tags,
            media_key,
        };
        {
            let store = self.store.lock().unwrap();
            store.insert_messages(&[msg_row.clone()])?;
            if let Some(mut g) = store.load_group(gid)? {
                g.last_cursor = g.last_cursor.max(posted.cursor);
                g.fetch_cursor = g.fetch_cursor.max(posted.cursor);
                store.save_group(&g)?;
            }
        }
        let _ = self.events_tx.send(RuntimeEvent::MessagesAdded {
            gid: gid.to_string(),
            messages: vec![msg_row.clone()],
        });
        Ok(msg_row)
    }

    // ---- Sync & Ingestion

    pub async fn catch_up_group(&self, gid: &str) -> Result<usize, RuntimeError> {
        let lock = self.group_lock(gid).await;
        let _guard = lock.lock().await;
        self.catch_up_group_locked(gid).await
    }

    async fn catch_up_group_locked(&self, gid: &str) -> Result<usize, RuntimeError> {
        let record = self
            .store_group(gid)?
            .ok_or_else(|| RuntimeError::Invalid(format!("Group {gid} not found")))?;
        if record.status != "active" {
            return Ok(0);
        }
        let api = self.session(&record.coordinator_pubkey).await?;
        let out = match api
            .msg_fetch_many(vec![GroupCursor {
                gid: gid.to_string(),
                after: (record.fetch_cursor > 0).then_some(record.fetch_cursor),
            }])
            .await
        {
            Ok(out) => {
                self.record_coordinator_result(&record.coordinator_pubkey, Ok(()));
                out
            }
            Err(e) => {
                let msg = e.to_string();
                self.record_coordinator_result(&record.coordinator_pubkey, Err(&msg));
                return Err(RuntimeError::Coordinator(msg));
            }
        };
        self.ingest_messages_locked(gid, &out.messages)
    }

    pub async fn catch_up_coordinator(&self, coordinator_pubkey: &str) -> Result<usize, RuntimeError> {
        let coord = coordinator_pubkey.trim().to_ascii_lowercase();
        let groups: Vec<GroupRecord> = self
            .store_snapshot_groups()?
            .into_iter()
            .filter(|g| g.status == "active" && g.coordinator_pubkey.eq_ignore_ascii_case(&coord))
            .collect();
        if groups.is_empty() {
            return Ok(0);
        }
        let api = self.session(&coord).await?;
        let cursors: Vec<GroupCursor> = groups
            .iter()
            .map(|g| GroupCursor {
                gid: g.gid.clone(),
                after: (g.fetch_cursor > 0).then_some(g.fetch_cursor),
            })
            .collect();
        let out = match api.msg_fetch_many(cursors).await {
            Ok(out) => {
                self.record_coordinator_result(&coord, Ok(()));
                out
            }
            Err(e) => {
                let msg = e.to_string();
                self.record_coordinator_result(&coord, Err(&msg));
                return Err(RuntimeError::Coordinator(msg));
            }
        };
        let mut per_group: HashMap<String, Vec<GroupMessageRecord>> = HashMap::new();
        for m in out.messages {
            per_group.entry(m.gid.clone()).or_default().push(m);
        }
        let mut total_added = 0;
        for (gid, msgs) in per_group {
            let lock = self.group_lock(&gid).await;
            let _guard = lock.lock().await;
            if let Ok(added) = self.ingest_messages_locked(&gid, &msgs) {
                total_added += added;
            }
        }
        Ok(total_added)
    }

    pub async fn catch_up_all_groups(&self) -> Result<usize, RuntimeError> {
        let groups = self.store_snapshot_groups()?;
        let mut coords: BTreeSet<String> = BTreeSet::new();
        for g in groups {
            if g.status == "active" {
                coords.insert(g.coordinator_pubkey.to_ascii_lowercase());
            }
        }
        let mut total_added = 0;
        for coord in coords {
            if let Ok(added) = self.catch_up_coordinator(&coord).await {
                total_added += added;
            }
        }
        Ok(total_added)
    }

    pub async fn ingest_stream_message(&self, msg: GroupMessageRecord) -> Result<usize, RuntimeError> {
        let gid = msg.gid.clone();
        let lock = self.group_lock(&gid).await;
        let _guard = lock.lock().await;
        self.ingest_messages_locked(&gid, &[msg])
    }

    fn ingest_messages_locked(
        &self,
        gid: &str,
        incoming: &[GroupMessageRecord],
    ) -> Result<usize, RuntimeError> {
        if incoming.is_empty() {
            return Ok(0);
        }
        let mut sorted = incoming.to_vec();
        sorted.sort_by_key(|m| m.cursor);

        let mut record = self
            .store_group(gid)?
            .ok_or_else(|| RuntimeError::Invalid(format!("Group {gid} not found")))?;
        let mut group = CordnGroup::restore_snapshot(&record.state_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let own_pk = self.signer.pubkey_hex();
        let mut new_rows = Vec::new();
        let mut new_unread = 0u32;
        let mut new_mentions = 0u32;

        for msg in sorted {
            if msg.cursor <= record.fetch_cursor {
                continue;
            }
            // Check outbound echo first (MLS cannot self-decrypt own PrivateMessage).
            let echo = {
                let store = self.store.lock().unwrap();
                store.take_outbound_echo(&msg.msg_64)?
            };
            if let Some(echo) = echo {
                let already = {
                    let store = self.store.lock().unwrap();
                    store.has_message_event(gid, &echo.event_id)?
                        || store.has_message_cursor(gid, msg.cursor)?
                };
                if !already && echo.kind != KIND_SYSTEM {
                    new_rows.push(MessageRecord {
                        gid: gid.to_string(),
                        cursor: msg.cursor,
                        event_id: echo.event_id,
                        sender: own_pk.to_string(),
                        kind: echo.kind,
                        created_at: echo.created_at,
                        at_ms: msg.at,
                        direction: "outbound".into(),
                        content: echo.content,
                        tags: echo.tags,
                        media_key: echo.media_key,
                    });
                }
                record.fetch_cursor = msg.cursor;
                record.last_cursor = record.last_cursor.max(msg.cursor);
                continue;
            }

            {
                let store = self.store.lock().unwrap();
                if store.has_message_cursor(gid, msg.cursor)? {
                    record.fetch_cursor = msg.cursor;
                    record.last_cursor = record.last_cursor.max(msg.cursor);
                    continue;
                }
            }

            // Unseal outer layer using current epoch or retained former epoch payload key.
            let mls_bytes = match unseal_with_fallback(&group, &msg.msg_64) {
                Some(bytes) => bytes,
                None => {
                    record.fetch_cursor = msg.cursor;
                    record.last_cursor = record.last_cursor.max(msg.cursor);
                    if record.behind_cursor.is_none() {
                        record.behind_cursor = Some(msg.cursor);
                        record.branch = Some("stale".into());
                    }
                    continue;
                }
            };

            let members_before = group.members();
            match group.process_with_admin_policy(&mls_bytes) {
                ProcessOutcome::Application {
                    sender_identity_hex,
                    authenticated_data,
                    payload,
                    ..
                } => {
                    let Ok(aad_sender) = std::str::from_utf8(&authenticated_data) else {
                        record.fetch_cursor = msg.cursor;
                        continue;
                    };
                    if aad_sender.is_empty() || !aad_sender.eq_ignore_ascii_case(&sender_identity_hex) {
                        record.fetch_cursor = msg.cursor;
                        continue;
                    }
                    let Ok(env) = Envelope::decode(&payload) else {
                        record.fetch_cursor = msg.cursor;
                        continue;
                    };
                    if !env.pubkey.eq_ignore_ascii_case(&sender_identity_hex) {
                        record.fetch_cursor = msg.cursor;
                        continue;
                    }
                    let already = {
                        let store = self.store.lock().unwrap();
                        store.has_message_event(gid, &env.id)?
                    };
                    if !already {
                        let media_key = carries_encrypted_media(&env.tags)
                            .then(|| group.exporter_encrypted_media().ok())
                            .flatten()
                            .map(|k| k.to_vec());
                        let is_own = sender_identity_hex.eq_ignore_ascii_case(&own_pk);
                        let mentioned = !is_own
                            && parse_mentions(&env.tags, &env.content)
                                .iter()
                                .any(|p| p.eq_ignore_ascii_case(&own_pk));
                        let env_kind = i32::from(env.kind);
                        if !is_own && !crate::chat::kinds::is_stream_hidden(env_kind) {
                            new_unread = new_unread.saturating_add(1);
                            if mentioned {
                                new_mentions = new_mentions.saturating_add(1);
                            }
                        }
                        new_rows.push(MessageRecord {
                            gid: gid.to_string(),
                            cursor: msg.cursor,
                            event_id: env.id,
                            sender: sender_identity_hex,
                            kind: env_kind,
                            created_at: env.created_at,
                            at_ms: msg.at,
                            direction: if is_own {
                                "outbound".into()
                            } else {
                                "inbound".into()
                            },
                            content: env.content,
                            tags: env.tags,
                            media_key,
                        });
                    }
                }
                ProcessOutcome::CommitApplied {
                    sender_identity_hex,
                    proposals,
                    removed_self,
                    ..
                } => {
                    if removed_self {
                        record.status = "removed".into();
                    }
                    record.behind_cursor = None;
                    record.branch = None;
                    let summary = summarize_commit(
                        sender_identity_hex.as_deref(),
                        &proposals,
                        &members_before,
                        &group.members(),
                    );
                    if !summary.is_empty() {
                        new_rows.push(MessageRecord {
                            gid: gid.to_string(),
                            cursor: msg.cursor,
                            event_id: format!("sys-commit-{}-{}", msg.cursor, msg.at),
                            sender: sender_identity_hex.unwrap_or_default(),
                            kind: KIND_SYSTEM,
                            created_at: msg.at / 1000,
                            at_ms: msg.at,
                            direction: "inbound".into(),
                            content: summary,
                            tags: Vec::new(),
                            media_key: None,
                        });
                    }
                }
                ProcessOutcome::ProposalStored { .. } => {}
                ProcessOutcome::Rejected { .. } | ProcessOutcome::Failed(_) => {}
            }
            record.fetch_cursor = msg.cursor;
            record.last_cursor = record.last_cursor.max(msg.cursor);
        }

        let snap = group.snapshot().map_err(|e| RuntimeError::Mls(e.to_string()))?;
        record.epoch = group.epoch();
        record.metadata = group.metadata();
        record.state_bytes = snap;
        record.member_count = group.members().len();
        record.other_member = group.other_member(&own_pk);
        record.unread_count = record.unread_count.saturating_add(new_unread);
        record.mention_count = record.mention_count.saturating_add(new_mentions);

        let inserted = {
            let store = self.store.lock().unwrap();
            let count = store.insert_messages(&new_rows)?;
            store.save_group(&record)?;
            count
        };
        if !new_rows.is_empty() {
            let _ = self.events_tx.send(RuntimeEvent::MessagesAdded {
                gid: gid.to_string(),
                messages: new_rows,
            });
        }
        let _ = self.events_tx.send(RuntimeEvent::GroupUpdated {
            gid: gid.to_string(),
        });
        Ok(inserted)
    }

    pub async fn start_stream_loop(
        self: &Arc<Self>,
        coordinator_pubkey: String,
    ) -> Result<tokio::task::JoinHandle<()>, RuntimeError> {
        let rt = self.clone();
        let coord_pk = coordinator_pubkey.trim().to_ascii_lowercase();
        let handle = tokio::spawn(async move {
            let mut rt_events = rt.subscribe();
            let active_gids = |runtime: &AccountRuntime| -> BTreeSet<String> {
                runtime
                    .store_snapshot_groups()
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|g| {
                        g.coordinator_pubkey.eq_ignore_ascii_case(&coord_pk)
                            && g.status == "active"
                    })
                    .map(|g| g.gid)
                    .collect()
            };

            loop {
                let gids = active_gids(&rt);
                if gids.is_empty() {
                    let mut deadline =
                        std::pin::pin!(tokio::time::sleep(std::time::Duration::from_secs(10)));
                    loop {
                        tokio::select! {
                            _ = &mut deadline => break,
                            ev = rt_events.recv() => match ev {
                                Ok(RuntimeEvent::GroupUpdated { .. })
                                | Ok(RuntimeEvent::WelcomesUpdated)
                                | Ok(RuntimeEvent::CoordinatorsChanged)
                                | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => break,
                                Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                                _ => continue,
                            }
                        }
                    }
                    continue;
                }

                let _ = rt.catch_up_coordinator(&coord_pk).await;
                let current_gids = active_gids(&rt);
                if current_gids.is_empty() {
                    continue;
                }
                let cursors: Vec<GroupCursor> = rt
                    .store_snapshot_groups()
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|g| {
                        g.coordinator_pubkey.eq_ignore_ascii_case(&coord_pk)
                            && g.status == "active"
                    })
                    .map(|g| GroupCursor {
                        gid: g.gid,
                        after: (g.fetch_cursor > 0).then_some(g.fetch_cursor),
                    })
                    .collect();

                let Ok(api) = rt.session(&coord_pk).await else {
                    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                    continue;
                };
                match api.msg_sub_many(cursors).await {
                    Ok(mut stream) => {
                        let mut sync_tick =
                            tokio::time::interval(std::time::Duration::from_secs(20));
                        sync_tick.tick().await;
                        loop {
                            tokio::select! {
                                item = stream.items.recv() => {
                                    match item {
                                        Some(StreamItem::Chunk { data, .. }) => {
                                            match serde_json::from_str::<Value>(&data).and_then(|val| {
                                                serde_json::from_value::<GroupMessageRecord>(
                                                    val.get("result").cloned().unwrap_or(val),
                                                )
                                            }) {
                                                Ok(msg) => {
                                                    let _ = rt.ingest_stream_message(msg).await;
                                                }
                                                Err(err) => {
                                                    tracing::warn!(%err, "malformed msg_sub_many chunk");
                                                }
                                            }
                                        }
                                        None
                                        | Some(StreamItem::Closed)
                                        | Some(StreamItem::Result(_))
                                        | Some(StreamItem::Error(_)) => break,
                                    }
                                }
                                ev = rt_events.recv() => {
                                    match ev {
                                        Ok(RuntimeEvent::GroupUpdated { .. })
                                        | Ok(RuntimeEvent::WelcomesUpdated)
                                        | Ok(RuntimeEvent::CoordinatorsChanged)
                                        | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                                            if active_gids(&rt) != current_gids {
                                                stream.abort("groups changed");
                                                break;
                                            }
                                        }
                                        Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                                            stream.abort("runtime closed");
                                            return;
                                        }
                                        _ => {}
                                    }
                                }
                                _ = sync_tick.tick() => {
                                    let _ = rt.catch_up_coordinator(&coord_pk).await;
                                    if active_gids(&rt) != current_gids {
                                        stream.abort("groups changed");
                                        break;
                                    }
                                }
                            }
                        }
                    }
                    Err(err) => {
                        tracing::debug!(%err, coordinator = %coord_pk, "msg_sub_many subscribe failed");
                        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                    }
                }
            }
        });
        Ok(handle)
    }

    // ---- Nostr Profiles, NIP-50 People Search, & Note Previews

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
        let (rows, _) = profiles::fetch_profiles(&self.relays, pubkeys, &relay_urls, chase).await;
        let updated_pks = self.cache_profile_rows(rows)?;
        if !updated_pks.is_empty() {
            let _ = self
                .events_tx
                .send(RuntimeEvent::ProfilesUpdated(updated_pks.clone()));
        }
        Ok(updated_pks)
    }

    fn cache_profile_rows(&self, rows: Vec<ProfileRow>) -> Result<Vec<String>, RuntimeError> {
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

    /// Returns a cached quoted note preview for `ev_ref` or initiates a relay fetch strictly to
    /// `ev_ref.relays` (never querying user/discovery relays for hintless references).
    pub fn note_preview_or_fetch(
        self: &Arc<Self>,
        gid: &str,
        ev_ref: &EventRef,
    ) -> Option<NotePreviewRecord> {
        let id = ev_ref.id_hex.to_ascii_lowercase();
        if let Some(entry) = self.note_cache.lock().unwrap().get(&id).cloned() {
            match entry {
                CachedNote::Hit(rec) => return Some(rec),
                CachedNote::Miss { at_ms }
                    if now_unix_millis().saturating_sub(at_ms) < NOTE_MISS_TTL_MS =>
                {
                    return None;
                }
                CachedNote::Miss { .. } => {}
            }
        }
        let hinted = normalize_relays(&ev_ref.relays);
        if hinted.is_empty() || !matches!(self.transport_override, TransportOverride::RealRelays) {
            return None;
        }
        if !self.note_inflight.lock().unwrap().insert(id.clone()) {
            return None;
        }
        let rt = self.clone();
        let gid = gid.to_string();
        tokio::spawn(async move {
            let fetched = profiles::fetch_note_from_relays(&rt.relays, &id, &hinted).await;
            {
                let mut cache = rt.note_cache.lock().unwrap();
                match &fetched {
                    Some(rec) => {
                        cache.insert(id.clone(), CachedNote::Hit(rec.clone()));
                    }
                    None => {
                        cache.insert(
                            id.clone(),
                            CachedNote::Miss {
                                at_ms: now_unix_millis(),
                            },
                        );
                    }
                }
            }
            rt.note_inflight.lock().unwrap().remove(&id);
            if let Some(rec) = fetched {
                let missing_author = rt
                    .store
                    .lock()
                    .unwrap()
                    .profile(&rec.author_pubkey)
                    .ok()
                    .flatten()
                    .is_none();
                if missing_author {
                    let _ = rt
                        .fetch_profiles_with_hints(&[rec.author_pubkey], &hinted)
                        .await;
                }
                let _ = rt.events_tx.send(RuntimeEvent::TimelineUpdated { gid });
            }
        });
        None
    }
}

fn unseal_with_fallback(group: &CordnGroup, msg_64: &str) -> Option<Vec<u8>> {
    if let Ok(key) = group.exporter_group_payload() {
        match SealedPayload::unseal_or_plain(&key, msg_64) {
            UnsealedPayload::Sealed(bytes) | UnsealedPayload::Plain(bytes) => return Some(bytes),
            UnsealedPayload::Failed(_) => {}
        }
    }
    for (_, former_key) in group.former_group_payload_keys() {
        if let UnsealedPayload::Sealed(bytes) = SealedPayload::unseal_or_plain(&former_key, msg_64) {
            return Some(bytes);
        }
    }
    None
}

fn summarize_commit(
    sender_pk: Option<&str>,
    proposals: &[ProposalSummary],
    members_before: &[(u32, String)],
    members_after: &[(u32, String)],
) -> String {
    let mut parts = Vec::new();
    let before_set: HashSet<&str> = members_before.iter().map(|(_, s)| s.as_str()).collect();
    let after_set: HashSet<&str> = members_after.iter().map(|(_, s)| s.as_str()).collect();
    for (_, id) in members_after {
        if !before_set.contains(id.as_str()) {
            let label = crate::nostr::bech32::encode_npub(id)
                .map(|n| n[..12.min(n.len())].to_string())
                .unwrap_or_else(|| id[..8.min(id.len())].to_string());
            parts.push(format!("{label} joined"));
        }
    }
    for (_, id) in members_before {
        if !after_set.contains(id.as_str()) {
            let label = crate::nostr::bech32::encode_npub(id)
                .map(|n| n[..12.min(n.len())].to_string())
                .unwrap_or_else(|| id[..8.min(id.len())].to_string());
            parts.push(format!("{label} left"));
        }
    }
    if parts.is_empty() {
        for p in proposals {
            if let ProposalSummary::GroupContextExtensions { .. } = p {
                let actor = sender_pk
                    .and_then(|s| s.get(..8))
                    .unwrap_or("Someone");
                parts.push(format!("{actor} updated group settings"));
                break;
            }
        }
    }
    parts.join("; ")
}

fn new_random_gid() -> String {
    let mut bytes = [0u8; 16];
    rand::RngCore::fill_bytes(&mut rand::rng(), &mut bytes);
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let h = hex::encode(bytes);
    format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    )
}
