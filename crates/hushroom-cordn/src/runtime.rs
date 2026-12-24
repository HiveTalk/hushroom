//! Native Rust Staircase/Cordn account runtime:
//! KeyPackage reconciliation, MLS group creation/DMs, inbox/join-requests,
//! outbound sealing + self-echo correlation, inbound ingestion, Blossom encrypted media,
//! profile sync, backups, and live ContextVM streaming.

use crate::blossom::BlossomClient;
use crate::chat::folders::{FOLDER_EVENT_KIND, FolderDoc};
use crate::chat::kinds::KIND_SYSTEM;
use crate::chat::mentions;
use crate::chat::polls::{self, PollDefinition, PollDraft};
use crate::chat::read_marks::{self, READ_EVENT_KIND, READ_SALT, READ_SALT_BEFORE};
use crate::chat::references::{
    MessageTarget, PinOp, delete_tags, edit_tags, mention_tags, pin_tags, reaction_tags,
    text_outbound,
};
use crate::codec::Envelope;
use crate::codec::backup::{BackupCodec, BackupDocument, BackupEnvelope, BackupLock};
use crate::codec::imeta::{Imeta, MediaReference, carries_encrypted_media};
use crate::codec::media::{
    MEDIA_VERSION, decrypt_ref as decrypt_media_ref, encrypt as encrypt_media,
};
use crate::codec::sealed::SealedPayload;
use crate::contextvm::client::{
    ContextVmClient, ContextVmConfig, ContextVmTransport, CoordinatorServerInfo, RelayTransport,
};
use crate::contextvm::contracts::{
    ConsumedJoinRequest, ConsumedWelcome, GroupCursor, GroupMessageRecord, KeyPackageMeta,
};
use crate::contextvm::coordinator::{CordnCoordinatorApi, payload_fits, verify_taken_key_package};
use crate::group_ref::GroupRef;
use crate::instance;
use crate::links::{self, CordnLink};
use crate::locks::Locked;
use crate::md::{
    DekSeal, FOLDER_SALT, FOLDER_SALT_BEFORE, Naddr, TIP_OUTER_KIND, Tip, TipDocKeys,
    decode_connection_string, encode_connection_string,
};
use crate::mls::codecs::{
    CordnGroup, GroupMetadata, ProcessOutcome, WelcomePreview, generate_cordn_key_package,
    inspect_key_package,
};
use crate::mls::messages::ProposalSummary;
use crate::nostr::NostrKeys;
use crate::nostr::bech32::normalize_pubkey;
use crate::nostr::event::Filter;
use crate::nostr::nip46::{
    AuthUrlCallback, Nip46Client, Nip46SessionConfig, parse_bunker_or_nip05,
};
use crate::nostr::profiles::{self, ProfileDetails, ProfileRow};
use crate::nostr::references::{self, Referenced, Target};
use crate::nostr::relay::{
    RelayPool, SubscriptionItem, normalize_relays, now_unix_millis, now_unix_secs,
};
use crate::nostr::signer::AccountSigner;
use crate::secret::SecretString;
use crate::store::{
    AckRecord, CoordinatorRecord, CordnStore, GroupInfo, GroupRecord, JoinRequestRecord,
    KeyPackageInfo, KeyPackageRecord, KindMessage, MessageRecord, OutboundEchoRecord,
    ProfileRecord, StoredAccountAuth, StoredHold, StoredMdConfig, WelcomeRecord,
};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::json;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex as StdMutex};
use thiserror::Error;
use tokio::sync::{Mutex as AsyncMutex, broadcast};

mod backup;
mod calendar;
mod catch_up;
mod coordinators;
mod groups;
pub use groups::InviteMembersOutcome;
mod inbox;
mod key_packages;
pub use key_packages::{CoordinatorKeyPackages, KeyPackageView, Reachable};
mod directory;
pub use directory::{
    DIRECTORY_PAGE, DIRECTORY_WAIT, KeyPackageDirectory, ListedPerson, merge_directory,
};
mod forks;
mod md_cleanup;
mod md_documents;
mod md_key_package;
mod md_rotation;
mod repair;
pub use forks::{FORK_ADOPTED_NOTICE, FORK_KEPT_NOTICE, FORK_NOTICE_EVENT_PREFIX};
pub use repair::{REPAIR_AFTER, Repair};
mod messaging;
pub use md_cleanup::{CLEANUP_GRACE_MS, DocumentCleanup, KEEP_EPOCHS};
pub use md_documents::{TipPublish, TipReconcile};
pub use md_rotation::SYNC_STOPPED_SHOW_AFTER_MS;
pub use messaging::{Caption, EmojiFile};
pub use messaging::{SAVE_FROM_CACHE_MOST, SaveMediaError};
pub use multi_device::{MdBlobProbe, MdDevInfo, MdHealth, MdRelayProbe, MdTip};
mod multi_device;
pub use catch_up::{SIBLING_SEND_NOTICE, UNREADABLE_EVENT_PREFIX, UNREADABLE_NOTICE};
mod commits;
pub use commits::{
    BEHIND_CHANGE_ERROR, CHANGE_NOTICE_EVENT_PREFIX, LOST_CHANGE_NOTICE, LOST_TO_SIBLING_NOTICE,
    UNDONE_CHANGE_NOTICE,
};
mod people;
pub use crate::store::CoordinatorPurge;
pub use coordinators::PurgedCoordinator;
pub use people::{Nip65Publish, Nip65Sync};

/// The longest private nickname kept, in characters.
pub const MAX_PETNAME_CHARS: usize = 64;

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
    GroupUpdated {
        gid: String,
    },
    MessagesAdded {
        gid: String,
        messages: Vec<MessageRecord>,
    },
    /// A message of this account's is on its way to the coordinator, which
    /// hasn't answered yet. `MessagesAdded` follows with the same event id
    /// when it has, or `MessageFailed` when it couldn't be posted.
    MessagePending {
        gid: String,
        message: MessageRecord,
    },
    MessageFailed {
        gid: String,
        event_id: String,
    },
    TimelineUpdated {
        gid: String,
    },
    WelcomesUpdated,
    /// The key packages this device holds, or where they are published,
    /// changed without anyone here asking: another device's came in.
    KeyPackagesChanged,
    JoinRequestsUpdated,
    /// The joins this account sent by link and still waits on changed.
    SentJoinRequestsUpdated,
    /// A welcome a sent join request was waiting on arrived and its room
    /// opened by itself.
    RequestedRoomJoined {
        gid: String,
    },
    CoordinatorsChanged,
    /// A coordinator's answers carried new CEP-35 metadata tags;
    /// `coordinator_server_info` reads what it said.
    CoordinatorServerInfo {
        pubkey: String,
    },
    SettingsChanged,
    ProfilesUpdated(Vec<String>),
    Notice(String),
}

#[derive(Clone)]
pub enum TransportOverride {
    RealRelays,
    Fixed(Arc<dyn ContextVmTransport>),
}

/// An event a message refers to, as the last look for it left it.
#[derive(Clone)]
enum Looked {
    Found(Referenced),
    NotFound { at_ms: i64 },
}

/// How long an event that was not found is left before it is looked for
/// again. Every look tells relays what this address is reading.
const NOT_FOUND_FOR_MS: i64 = 5 * 60_000;
/// How many referred-to events are kept, found or not.
const REFERENCES_KEPT: usize = 512;
/// How many are looked for at once: a room full of references must not open
/// a subscription for each on every relay together.
const LOOKS_AT_ONCE: usize = 4;

/// A backup opened and verified in memory, ready to be written into a
/// store once its folder is open. Nothing on disk is touched until
/// [`AccountRuntime::restore_backup_prepared`].
pub struct PreparedBackupRestore {
    doc: BackupDocument,
    keys: NostrKeys,
}

impl PreparedBackupRestore {
    /// The identity the backup belongs to.
    pub fn pubkey_hex(&self) -> &str {
        self.keys.public_key_hex()
    }
}

pub struct AccountRuntime {
    store: Arc<StdMutex<CordnStore>>,
    signer: AccountSigner,
    ephemeral: Arc<NostrKeys>,
    relays: Arc<RelayPool>,
    blossom: BlossomClient,
    linked_media: crate::linked_media::LinkedMediaClient,
    transport_override: TransportOverride,
    sessions: AsyncMutex<HashMap<String, CordnCoordinatorApi>>,
    group_locks: AsyncMutex<HashMap<String, Arc<AsyncMutex<()>>>>,
    /// One lock for each coordinator, held while its last-resort key
    /// package is looked for and published: two looks at once would each
    /// find none and each make one.
    key_package_locks: AsyncMutex<HashMap<String, Arc<AsyncMutex<()>>>>,
    /// Connections with no signer, for looking up what messages refer to:
    /// a relay reached through `relays` that asks who is there is told.
    lookups: Arc<RelayPool>,
    referenced: Arc<StdMutex<HashMap<String, Looked>>>,
    looking: Arc<StdMutex<HashSet<String>>>,
    looks: Arc<tokio::sync::Semaphore>,
    events_tx: broadcast::Sender<RuntimeEvent>,
    /// Woken when this device has something for its other devices: a
    /// commit of its own landed, or a group was made, joined or left.
    md_wake: Arc<tokio::sync::Notify>,
    /// Woken when a group's reading stopped at a message this device could
    /// not open: the tip is read at once (multi-device 10.6).
    md_rescue: Arc<tokio::sync::Notify>,
    /// Woken when a group's messages from another device of the account
    /// keep failing to open (multi-device 10.1); the groups to look at.
    md_repair: Arc<tokio::sync::Notify>,
    md_repair_due: Arc<StdMutex<BTreeSet<String>>>,
    /// When the tip was last read and taken in, so that the coordinators'
    /// streams opening at once share one read.
    md_reconciled: Arc<StdMutex<Option<tokio::time::Instant>>>,
}

impl AccountRuntime {
    pub fn open_existing(
        dir: impl AsRef<Path>,
        transport: TransportOverride,
    ) -> Result<Arc<Self>, RuntimeError> {
        let store = CordnStore::open(dir)?;
        let keys = store
            .load_account()?
            .ok_or_else(|| RuntimeError::Invalid("No active account found".into()))?;
        Self::from_store_and_keys(store, keys, transport)
    }

    pub async fn open_existing_async(
        dir: impl AsRef<Path>,
        transport: TransportOverride,
        auth_url_cb: Option<AuthUrlCallback>,
    ) -> Result<Arc<Self>, RuntimeError> {
        let store = CordnStore::open(dir)?;
        let auth = store
            .load_account_auth()?
            .ok_or_else(|| RuntimeError::Invalid("No active account found".into()))?;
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

    /// Opens `dir` as `keys`'s account: the store's account row is
    /// written for it when the store has none, and a store that already
    /// belongs to another identity — or may hold its chats — is refused
    /// before anything is written.
    pub fn from_keys(
        dir: impl AsRef<Path>,
        keys: NostrKeys,
        transport: TransportOverride,
    ) -> Result<Arc<Self>, RuntimeError> {
        let store = CordnStore::open(dir)?;
        store.check_session_owner(keys.public_key_hex())?;
        store.set_account(&keys, now_unix_secs())?;
        Self::from_store_and_keys(store, keys, transport)
    }

    /// Opens `dir` as a new account for `keys`, keeping `display_name`
    /// as its profile name when one is given.
    pub fn create_with_keys(
        dir: impl AsRef<Path>,
        keys: NostrKeys,
        display_name: Option<&str>,
        transport: TransportOverride,
    ) -> Result<Arc<Self>, RuntimeError> {
        let store = CordnStore::open(dir)?;
        store.check_session_owner(keys.public_key_hex())?;
        store.set_account(&keys, now_unix_secs())?;
        if let Some(name) = display_name.map(str::trim).filter(|s| !s.is_empty()) {
            store.upsert_profile(
                keys.public_key_hex(),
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

    pub fn login_secret(
        dir: impl AsRef<Path>,
        secret: &str,
        transport: TransportOverride,
    ) -> Result<Arc<Self>, RuntimeError> {
        let keys = NostrKeys::parse_secret(secret).map_err(|e| RuntimeError::Key(e.to_string()))?;
        Self::from_keys(dir, keys, transport)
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
        let store = CordnStore::open(dir)?;
        let cfg: Nip46SessionConfig = client.session_config();
        store.check_session_owner(&cfg.user_pubkey)?;
        store.set_nip46_account(&cfg, now_unix_secs())?;
        Self::from_store_and_signer(store, AccountSigner::from(client), transport)
    }

    pub fn create_identity(
        dir: impl AsRef<Path>,
        display_name: Option<&str>,
        transport: TransportOverride,
    ) -> Result<Arc<Self>, RuntimeError> {
        Self::create_with_keys(dir, NostrKeys::generate(), display_name, transport)
    }

    /// Opens a backup in memory and checks it belongs to one identity
    /// before any folder is touched: the passphrase or secret key opens
    /// it, the document decodes, and its owner, accounts and group states
    /// are verified against the signing keys it will restore as.
    pub fn prepare_backup_restore(
        backup_json: &str,
        passphrase: Option<&str>,
        secret_override: Option<&str>,
    ) -> Result<PreparedBackupRestore, RuntimeError> {
        let override_keys = secret_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| NostrKeys::parse_secret(s).map_err(|e| RuntimeError::Key(e.to_string())))
            .transpose()?;

        let plain_json = match BackupEnvelope::lock_kind(backup_json) {
            BackupLock::None => backup_json.to_string(),
            BackupLock::Passphrase => {
                let pass = passphrase.filter(|p| !p.is_empty()).ok_or_else(|| {
                    RuntimeError::Backup("This backup requires a passphrase".into())
                })?;
                BackupEnvelope::open_with_passphrase(backup_json, pass)
                    .map_err(|e| RuntimeError::Backup(e.to_string()))?
            }
            BackupLock::Nip44 { .. } => {
                let k = override_keys.as_ref().ok_or_else(|| {
                    RuntimeError::Backup(
                        "This backup is locked to your Nostr key; enter your nsec to open it"
                            .into(),
                    )
                })?;
                BackupEnvelope::open_with_signer(backup_json, k)
                    .map_err(|e| RuntimeError::Backup(e.to_string()))?
            }
        };

        let doc =
            BackupCodec::decode(&plain_json).map_err(|e| RuntimeError::Backup(e.to_string()))?;
        // A secret key given with the backup signs the account in as that
        // key, so it has to be the backup's own: another account's would
        // get this one's groups and messages.
        if let Some(given) = override_keys.as_ref() {
            let owner = doc.manifest.owner_pubkey.to_ascii_lowercase();
            if !owner.is_empty() && owner != given.public_key_hex().to_ascii_lowercase() {
                let prefix: String = owner.chars().take(8).collect();
                return Err(RuntimeError::Backup(format!(
                    "That secret key is for another identity than this backup's ({prefix}…)"
                )));
            }
        }
        let keys = CordnStore::backup_keys(&doc, override_keys.as_ref())?;
        CordnStore::validate_backup_owner(&doc, keys.public_key_hex())?;
        Ok(PreparedBackupRestore { doc, keys })
    }

    /// Writes a prepared backup into `dir` and opens it as its account.
    /// The backup was verified in memory by
    /// [`Self::prepare_backup_restore`]; an existing store is checked
    /// before the import touches it.
    pub fn restore_backup_prepared(
        dir: impl AsRef<Path>,
        prepared: PreparedBackupRestore,
        transport: TransportOverride,
    ) -> Result<Arc<Self>, RuntimeError> {
        let store = CordnStore::open(dir)?;
        store.check_session_owner(prepared.pubkey_hex())?;
        // Sync bookkeeping an unbound config left is kept aside before
        // the import writes the backup's own, so nothing inherited
        // stays active beside it.
        store.archive_unbound_sync_data()?;
        let keys = store.import_backup(&prepared.doc, Some(&prepared.keys), now_unix_millis())?;
        Self::from_store_and_keys(store, keys, transport)
    }

    pub fn restore_backup(
        dir: impl AsRef<Path>,
        backup_json: &str,
        passphrase: Option<&str>,
        secret_override: Option<&str>,
        transport: TransportOverride,
    ) -> Result<Arc<Self>, RuntimeError> {
        let prepared = Self::prepare_backup_restore(backup_json, passphrase, secret_override)?;
        Self::restore_backup_prepared(dir, prepared, transport)
    }

    fn from_store_and_keys(
        store: CordnStore,
        keys: NostrKeys,
        transport_override: TransportOverride,
    ) -> Result<Arc<Self>, RuntimeError> {
        Self::from_store_and_signer(
            store,
            AccountSigner::from(Arc::new(keys)),
            transport_override,
        )
    }

    fn from_store_and_signer(
        store: CordnStore,
        signer: AccountSigner,
        transport_override: TransportOverride,
    ) -> Result<Arc<Self>, RuntimeError> {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        // The store must provably hold only this identity's chats before
        // a session — and its writes — are set up on it.
        store.check_session_owner(signer.pubkey_hex())?;
        store.archive_unbound_sync_data()?;
        if matches!(transport_override, TransportOverride::RealRelays) {
            store.ensure_default_coordinators(now_unix_millis())?;
        }
        let ephemeral = Arc::new(NostrKeys::generate());
        let relays = Arc::new(RelayPool::with_signer(Some(signer.clone())));
        let blossom = BlossomClient::new().map_err(|e| RuntimeError::Blossom(e.to_string()))?;
        let linked_media =
            crate::linked_media::LinkedMediaClient::new().map_err(RuntimeError::Blossom)?;
        let (events_tx, _) = broadcast::channel(256);
        Ok(Arc::new(Self {
            store: Arc::new(StdMutex::new(store)),
            signer,
            ephemeral,
            relays,
            blossom,
            linked_media,
            transport_override,
            sessions: AsyncMutex::new(HashMap::new()),
            group_locks: AsyncMutex::new(HashMap::new()),
            key_package_locks: AsyncMutex::new(HashMap::new()),
            lookups: Arc::new(RelayPool::with_signer(None)),
            referenced: Arc::new(StdMutex::new(HashMap::new())),
            looking: Arc::new(StdMutex::new(HashSet::new())),
            looks: Arc::new(tokio::sync::Semaphore::new(LOOKS_AT_ONCE)),
            events_tx,
            md_wake: Arc::new(tokio::sync::Notify::new()),
            md_rescue: Arc::new(tokio::sync::Notify::new()),
            md_repair: Arc::new(tokio::sync::Notify::new()),
            md_repair_due: Arc::new(StdMutex::new(BTreeSet::new())),
            md_reconciled: Arc::new(StdMutex::new(None)),
        }))
    }

    pub fn subscribe(&self) -> broadcast::Receiver<RuntimeEvent> {
        self.events_tx.subscribe()
    }

    /// How each relay this account has used is doing, by its address.
    pub fn relay_statuses(&self) -> HashMap<String, crate::nostr::relay::RelayStatus> {
        self.relays.statuses()
    }

    /// Changes whenever [`Self::relay_statuses`] would say something else.
    pub fn relay_status_changes(&self) -> tokio::sync::watch::Receiver<u64> {
        self.relays.status_changes()
    }

    /// Tries a relay that couldn't be reached again.
    pub async fn reconnect_relay(&self, url: &str) {
        self.relays.reconnect(url).await;
    }

    /// Closes every coordinator session and relay connection this runtime
    /// opened, so a parked or signed-out identity keeps nothing running.
    pub async fn shutdown(&self) {
        let sessions: Vec<CordnCoordinatorApi> = {
            let mut guard = self.sessions.lock().await;
            guard.drain().map(|(_, api)| api).collect()
        };
        for api in sessions {
            api.shutdown().await;
        }
        self.relays.close_all().await;
        self.lookups.close_all().await;
        self.signer.shutdown().await;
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
        let store = self.store.locked();
        Ok(store
            .groups()?
            .into_iter()
            .filter(|g| g.status == "active")
            .collect())
    }

    pub fn store_group_infos(&self) -> Result<Vec<GroupInfo>, RuntimeError> {
        let store = self.store.locked();
        Ok(store
            .group_infos()?
            .into_iter()
            .filter(|g| g.status == "active")
            .collect())
    }

    pub fn store_group_info(&self, gid: &str) -> Result<Option<GroupInfo>, RuntimeError> {
        let store = self.store.locked();
        Ok(store.group_info(gid)?)
    }

    pub fn store_message_prefix_counts(
        &self,
        prefix: &str,
    ) -> Result<HashMap<String, usize>, RuntimeError> {
        let store = self.store.locked();
        Ok(store.message_prefix_counts(prefix)?)
    }

    pub fn store_messages_of_kind(
        &self,
        kind: i32,
    ) -> Result<HashMap<String, Vec<KindMessage>>, RuntimeError> {
        let store = self.store.locked();
        Ok(store.messages_of_kind(kind)?)
    }

    pub fn store_discovery_relays(&self) -> Result<Vec<String>, RuntimeError> {
        let store = self.store.locked();
        Ok(store.discovery_relays()?)
    }

    pub fn store_search_relays(&self) -> Result<Vec<String>, RuntimeError> {
        let store = self.store.locked();
        Ok(store.search_relays()?)
    }

    pub fn store_blossom_servers(&self) -> Result<Vec<String>, RuntimeError> {
        let store = self.store.locked();
        Ok(store.blossom_servers()?)
    }

    pub fn store_call_servers(&self) -> Result<Vec<String>, RuntimeError> {
        let store = self.store.locked();
        Ok(store.call_servers()?)
    }

    pub fn store_call_service_active(&self) -> Result<String, RuntimeError> {
        let store = self.store.locked();
        Ok(store.call_service_active()?)
    }

    pub fn set_call_settings(&self, servers: &[String], active: &str) -> Result<(), RuntimeError> {
        {
            let store = self.store.locked();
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
            let store = self.store.locked();
            store.set_discovery_relays(discovery_relays)?;
            store.set_search_relays(search_relays)?;
            store.set_blossom_servers(blossom_servers)?;
        }
        let _ = self.events_tx.send(RuntimeEvent::SettingsChanged);
        Ok(())
    }

    pub fn reset_relay_settings(&self) -> Result<(), RuntimeError> {
        {
            let store = self.store.locked();
            store.set_discovery_relays(&[])?;
            store.set_search_relays(&[])?;
            store.set_blossom_servers(&[])?;
        }
        let _ = self.events_tx.send(RuntimeEvent::SettingsChanged);
        Ok(())
    }

    pub fn store_group(&self, gid: &str) -> Result<Option<GroupRecord>, RuntimeError> {
        let store = self.store.locked();
        Ok(store.load_group(gid)?)
    }

    pub fn store_messages(&self, gid: &str) -> Result<Vec<MessageRecord>, RuntimeError> {
        let store = self.store.locked();
        Ok(store.messages(gid)?)
    }

    /// A group's newest `limit` messages, oldest first.
    pub fn store_latest_messages(
        &self,
        gid: &str,
        limit: usize,
    ) -> Result<Vec<MessageRecord>, RuntimeError> {
        let store = self.store.locked();
        Ok(store.latest_messages(gid, limit)?)
    }

    /// A bounded window in a backlog too large to open through the present.
    pub fn store_message_page(
        &self,
        gid: &str,
        offset: usize,
        limit: usize,
    ) -> Result<Vec<MessageRecord>, RuntimeError> {
        Ok(self.store.locked().message_page(gid, offset, limit)?)
    }

    /// A group's newest message of one of `kinds`: [`CordnStore::latest_of_kinds`].
    pub fn store_latest_of_kinds(
        &self,
        gid: &str,
        kinds: &[i32],
    ) -> Result<Option<MessageRecord>, RuntimeError> {
        let store = self.store.locked();
        Ok(store.latest_of_kinds(gid, kinds)?)
    }

    /// One message of a group, by its event id.
    pub fn store_message(
        &self,
        gid: &str,
        event_id: &str,
    ) -> Result<Option<MessageRecord>, RuntimeError> {
        let store = self.store.locked();
        Ok(store.message(gid, event_id)?)
    }

    /// The messages of a group with these event ids.
    pub fn store_messages_by_id(
        &self,
        gid: &str,
        event_ids: &[&str],
    ) -> Result<Vec<MessageRecord>, RuntimeError> {
        let store = self.store.locked();
        Ok(store.messages_by_id(gid, event_ids)?)
    }

    /// A message and every one after it in its group, oldest first.
    pub fn store_messages_from(
        &self,
        gid: &str,
        event_id: &str,
    ) -> Result<Vec<MessageRecord>, RuntimeError> {
        let store = self.store.locked();
        Ok(store.messages_from(gid, event_id)?)
    }

    /// How many of a group's messages are `event_id` or newer.
    pub fn store_messages_since_count(
        &self,
        gid: &str,
        event_id: &str,
    ) -> Result<Option<usize>, RuntimeError> {
        let store = self.store.locked();
        Ok(store.messages_since_count(gid, event_id)?)
    }

    /// Every message's tags and media key in a group, without their text.
    pub fn store_message_tags(
        &self,
        gid: &str,
    ) -> Result<Vec<crate::store::MessageTags>, RuntimeError> {
        let store = self.store.locked();
        Ok(store.message_tags(gid)?)
    }

    /// How many of a group's messages came after `cursor`.
    pub fn store_messages_after_cursor_count(
        &self,
        gid: &str,
        cursor: i64,
    ) -> Result<usize, RuntimeError> {
        let store = self.store.locked();
        Ok(store.messages_after_cursor_count(gid, cursor)?)
    }

    /// Removes every cached media file; returns how many bytes that freed.
    /// They download again when shown.
    pub fn clear_media_cache(&self) -> u64 {
        let cache = self.store.locked().media_cache();
        cache.clear()
    }

    /// How many messages a group keeps.
    pub fn store_message_count(&self, gid: &str) -> Result<usize, RuntimeError> {
        let store = self.store.locked();
        Ok(store.message_count(gid)?)
    }

    pub fn store_coordinators(&self) -> Result<Vec<CoordinatorRecord>, RuntimeError> {
        let store = self.store.locked();
        Ok(store.coordinators()?)
    }

    pub fn store_profiles(&self) -> Result<HashMap<String, ProfileRecord>, RuntimeError> {
        let store = self.store.locked();
        Ok(store.profiles()?)
    }

    /// The profile this device keeps for `pubkey`, if any.
    pub fn store_profile(&self, pubkey: &str) -> Result<Option<ProfileRecord>, RuntimeError> {
        let store = self.store.locked();
        Ok(store.profile(pubkey)?)
    }

    /// The account's folder: its database, key file and media.
    pub fn data_dir(&self) -> std::path::PathBuf {
        self.store.locked().root_dir().to_path_buf()
    }

    pub fn store_pending_welcomes(&self) -> Result<Vec<WelcomeRecord>, RuntimeError> {
        let store = self.store.locked();
        Ok(store.pending_welcomes()?)
    }

    /// The key packages this device holds, without their private halves.
    pub fn store_key_package_infos(
        &self,
    ) -> Result<Vec<crate::store::KeyPackageInfo>, RuntimeError> {
        let store = self.store.locked();
        Ok(store.key_package_infos()?)
    }

    /// The coordinators this device notes as serving a last-resort key
    /// package.
    pub fn store_key_package_claims(&self, kp_ref: &str) -> Result<Vec<String>, RuntimeError> {
        let store = self.store.locked();
        Ok(store.key_package_claims(kp_ref)?)
    }

    pub fn store_pending_join_requests(&self) -> Result<Vec<JoinRequestRecord>, RuntimeError> {
        let store = self.store.locked();
        Ok(store.pending_join_requests()?)
    }

    pub fn store_petnames(&self) -> Result<HashMap<String, String>, RuntimeError> {
        let store = self.store.locked();
        Ok(store.load_petnames()?)
    }

    /// Gives `pubkey` (hex or npub) a private nickname, or with none or a
    /// blank one, takes it away. Nicknames stay in this device's store.
    pub fn set_petname(&self, pubkey: &str, petname: Option<&str>) -> Result<(), RuntimeError> {
        let pubkey = normalize_pubkey(pubkey)
            .ok_or_else(|| RuntimeError::Invalid(format!("{pubkey} isn't a public key")))?;
        let store = self.store.locked();
        let mut petnames = store.load_petnames()?;
        match petname.map(str::trim).filter(|s| !s.is_empty()) {
            Some(name) => {
                let name: String = name.chars().take(MAX_PETNAME_CHARS).collect();
                petnames.insert(pubkey, name);
            }
            None => {
                petnames.remove(&pubkey);
            }
        }
        store.save_petnames(&petnames)?;
        Ok(())
    }

    async fn group_lock(&self, gid: &str) -> Arc<AsyncMutex<()>> {
        let mut locks = self.group_locks.lock().await;
        locks
            .entry(gid.to_string())
            .or_insert_with(|| Arc::new(AsyncMutex::new(())))
            .clone()
    }

    /// The lock for a coordinator's last-resort key package. `pk` is the
    /// coordinator's key in lower case.
    async fn key_package_lock(&self, pk: &str) -> Arc<AsyncMutex<()>> {
        let mut locks = self.key_package_locks.lock().await;
        locks
            .entry(pk.to_string())
            .or_insert_with(|| Arc::new(AsyncMutex::new(())))
            .clone()
    }

    // ---- KeyPackages
}

/// Opens the outer seal with the group's key, or with one it keeps from an
/// epoch before. A payload that none of them opens is not read, an
/// MLSMessage sent with no seal included.
fn unseal_with_fallback(group: &CordnGroup, msg_64: &str) -> Option<Vec<u8>> {
    if let Ok(key) = group.exporter_group_payload()
        && let Ok(bytes) = SealedPayload::unseal(&key, msg_64)
    {
        return Some(bytes);
    }
    group
        .former_group_payload_keys()
        .into_iter()
        .find_map(|(_, former_key)| SealedPayload::unseal(&former_key, msg_64).ok())
}

/// A member as the timeline names them where no profile is at hand: the
/// start of their npub.
fn short_label(pubkey_hex: &str) -> String {
    crate::nostr::bech32::encode_npub(pubkey_hex)
        .map(|n| n[..12.min(n.len())].to_string())
        .unwrap_or_else(|| pubkey_hex[..8.min(pubkey_hex.len())].to_string())
}

/// The admins a group names after `target` is made one (`admin`) or stops
/// being one, or why the change is not made. All keys are lowercase hex.
///
/// A list that is empty lets every member act as an admin, so the first
/// name on it takes that from everyone else: `own`, who makes the change,
/// is then named as well. The last name is not taken off, which would give
/// it back to everyone.
fn admins_after_change(
    admins: &[String],
    members: &[String],
    own: &str,
    target: &str,
    admin: bool,
) -> Result<Vec<String>, &'static str> {
    let mut list: Vec<String> = Vec::new();
    for a in admins {
        let a = a.to_ascii_lowercase();
        if !list.contains(&a) {
            list.push(a);
        }
    }
    let named = list.iter().any(|a| a == target);
    if admin {
        if !members.iter().any(|m| m == target) {
            return Err("That user is not a member of this group");
        }
        if named {
            return Err("That member is already an admin");
        }
        if list.is_empty() && target != own {
            list.push(own.to_string());
        }
        list.push(target.to_string());
    } else {
        if list.is_empty() {
            return Err(
                "This group names no admins, so every member is one. Make someone an admin first.",
            );
        }
        if !named {
            return Err("That member is not an admin");
        }
        if list.len() == 1 {
            return Err(
                "This is the group's only admin. Make another member an admin first: a group with none lets every member add and remove people.",
            );
        }
        list.retain(|a| a != target);
    }
    Ok(list)
}

fn summarize_commit(
    sender_pk: Option<&str>,
    proposals: &[ProposalSummary],
    members_before: &[(u32, String)],
    members_after: &[(u32, String)],
    admins_before: &[String],
    admins_after: &[String],
) -> String {
    let mut parts = Vec::new();
    let before_set: HashSet<&str> = members_before.iter().map(|(_, s)| s.as_str()).collect();
    let after_set: HashSet<&str> = members_after.iter().map(|(_, s)| s.as_str()).collect();
    for (_, id) in members_after {
        if !before_set.contains(id.as_str()) {
            parts.push(format!("{} joined", short_label(id)));
        }
    }
    for (_, id) in members_before {
        if !after_set.contains(id.as_str()) {
            parts.push(format!("{} left", short_label(id)));
        }
    }
    // Who the group names as admins, where that changed. A list that was
    // empty or has become so changes what every member may do, and is said
    // as that rather than name by name.
    let was = |id: &String| admins_before.iter().any(|a| a.eq_ignore_ascii_case(id));
    let is = |id: &String| admins_after.iter().any(|a| a.eq_ignore_ascii_case(id));
    if admins_before.is_empty() != admins_after.is_empty() {
        if admins_after.is_empty() {
            parts.push("Every member is an admin now".to_string());
        } else {
            let names: Vec<String> = admins_after.iter().map(|a| short_label(a)).collect();
            parts.push(format!(
                "Only {} can add and remove members now",
                names.join(", ")
            ));
        }
    } else {
        for id in admins_after.iter().filter(|id| !was(id)) {
            parts.push(format!("{} is now an admin", short_label(id)));
        }
        for id in admins_before.iter().filter(|id| !is(id)) {
            parts.push(format!("{} is no longer an admin", short_label(id)));
        }
    }
    if parts.is_empty() {
        for p in proposals {
            if let ProposalSummary::GroupContextExtensions { .. } = p {
                let actor = sender_pk.and_then(|s| s.get(..8)).unwrap_or("Someone");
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

/// What an edit of a group's settings changes. A field left `None` stays as
/// it is; an empty icon or picture takes that one away.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GroupEdit {
    pub name: Option<String>,
    pub description: Option<String>,
    /// A letter or an emoji (Cordn spec/01 section 5.4).
    pub icon: Option<String>,
    /// The address of the group's picture (spec/01 section 5.5).
    pub image_url: Option<String>,
}

/// The longest icon taken: an emoji may be several characters joined, and
/// the spec asks for a short one.
const ICON_MOST_CHARS: usize = 16;

/// An icon as it is stored: trimmed, short, and nothing a line cannot show.
fn checked_icon(icon: &str) -> Result<Option<String>, &'static str> {
    let icon = icon.trim();
    if icon.is_empty() {
        return Ok(None);
    }
    if icon.chars().count() > ICON_MOST_CHARS || icon.chars().any(char::is_control) {
        return Err("A group's icon is one emoji or letter");
    }
    Ok(Some(icon.to_string()))
}

/// A picture's address as it is stored. Only what other clients can fetch
/// is taken: a web address, with nothing in it that is not part of one.
fn checked_picture(url: &str) -> Result<Option<String>, &'static str> {
    let url = url.trim();
    if url.is_empty() {
        return Ok(None);
    }
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"));
    let whole = rest.is_some_and(|rest| !rest.is_empty())
        && !url.chars().any(|c| c.is_whitespace() || c.is_control());
    if !whole || url.len() > 2048 {
        return Err("A group's picture has to be a web address that starts with https://");
    }
    Ok(Some(url.to_string()))
}

#[cfg(test)]
mod group_edit_tests {
    use super::*;

    #[test]
    fn an_icon_is_short_and_a_picture_is_a_web_address() {
        assert_eq!(checked_icon("  "), Ok(None));
        assert_eq!(checked_icon(" 🪢 "), Ok(Some("🪢".into())));
        assert_eq!(checked_icon("👨‍👩‍👧‍👦"), Ok(Some("👨‍👩‍👧‍👦".into())));
        assert!(checked_icon("a much longer text than an icon").is_err());
        assert!(checked_icon("a\nb").is_err());

        assert_eq!(checked_picture(""), Ok(None));
        assert_eq!(
            checked_picture(" https://example.org/a.png "),
            Ok(Some("https://example.org/a.png".into()))
        );
        assert!(checked_picture("http://example.org/a.png").is_ok());
        for refused in [
            "https://",
            "example.org/a.png",
            "data:image/png;base64,AAAA",
            "file:///etc/passwd",
            "https://example.org/a b.png",
            "javascript:alert(1)",
        ] {
            assert!(checked_picture(refused).is_err(), "{refused}");
        }
    }
}

#[cfg(test)]
mod admin_change_tests {
    use super::*;

    fn keys(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn a_member_is_added_to_the_admins_named_and_taken_off_again() {
        let members = keys(&["a", "b", "c"]);
        let admins = keys(&["a"]);
        let two = admins_after_change(&admins, &members, "a", "b", true).unwrap();
        assert_eq!(two, keys(&["a", "b"]));
        assert_eq!(
            admins_after_change(&two, &members, "b", "a", false).unwrap(),
            keys(&["b"])
        );
        // An admin can step down while another remains.
        assert_eq!(
            admins_after_change(&two, &members, "a", "a", false).unwrap(),
            keys(&["b"])
        );
    }

    #[test]
    fn the_first_admin_named_in_an_open_group_brings_the_one_naming_them() {
        let members = keys(&["a", "b", "c"]);
        assert_eq!(
            admins_after_change(&[], &members, "a", "b", true).unwrap(),
            keys(&["a", "b"])
        );
        assert_eq!(
            admins_after_change(&[], &members, "a", "a", true).unwrap(),
            keys(&["a"])
        );
    }

    #[test]
    fn the_last_admin_stays_and_only_members_are_named() {
        let members = keys(&["a", "b"]);
        let only = keys(&["a"]);
        assert!(admins_after_change(&only, &members, "a", "a", false).is_err());
        assert!(admins_after_change(&[], &members, "a", "b", false).is_err());
        assert!(admins_after_change(&only, &members, "a", "b", false).is_err());
        assert!(admins_after_change(&only, &members, "a", "a", true).is_err());
        assert!(admins_after_change(&only, &members, "a", "z", true).is_err());
    }

    #[test]
    fn keys_written_in_capitals_or_twice_are_one_admin() {
        let members = keys(&["ab", "cd"]);
        let admins = keys(&["AB", "ab"]);
        assert_eq!(
            admins_after_change(&admins, &members, "ab", "cd", true).unwrap(),
            keys(&["ab", "cd"])
        );
    }

    #[test]
    fn the_timeline_says_who_became_an_admin_and_who_no_longer_is() {
        let a = "a".repeat(64);
        let b = "b".repeat(64);
        let members = vec![(0, a.clone()), (1, b.clone())];
        let change = [ProposalSummary::GroupContextExtensions { new_metadata: None }];
        let said = summarize_commit(
            Some(&a),
            &change,
            &members,
            &members,
            std::slice::from_ref(&a),
            &[a.clone(), b.clone()],
        );
        assert_eq!(said, format!("{} is now an admin", short_label(&b)));
        let said = summarize_commit(
            Some(&a),
            &change,
            &members,
            &members,
            &[a.clone(), b.clone()],
            std::slice::from_ref(&a),
        );
        assert_eq!(said, format!("{} is no longer an admin", short_label(&b)));
        // Naming the first admins changes what everyone may do.
        let said = summarize_commit(
            Some(&a),
            &change,
            &members,
            &members,
            &[],
            std::slice::from_ref(&a),
        );
        assert!(
            said.starts_with("Only ") && said.contains(&short_label(&a)),
            "{said}"
        );
        // A change of the name alone is still said as one.
        let said = summarize_commit(
            Some(&a),
            &change,
            &members,
            &members,
            std::slice::from_ref(&a),
            std::slice::from_ref(&a),
        );
        assert!(said.ends_with("updated group settings"), "{said}");
    }
}
