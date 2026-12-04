//! Staircase (Cordn MLS over Nostr / ContextVM) backend for Umbra.
//!
//! Bridges `umbra_staircase::runtime::AccountRuntime` into `crate::chat`
//! (`Event`, `Command`, `RoomIndex`, `ChatMessage`) using non-secret
//! `staircase:<group_id>` room ids, `staircase:coord:<coordinator_pubkey>` server ids,
//! and `s:<rumor_id>` item ids.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};

use tokio::{
    sync::{
        broadcast::{self, error::RecvError},
        mpsc::{UnboundedReceiver, UnboundedSender},
    },
    task::JoinSet,
};
use umbra_staircase::{
    calls::{CallAnnouncement, CallStatus},
    chat::{
        annotations::{AnnotationIndex, ChatMessageLike},
        folders::{FolderDoc, MUTE_FOREVER, MUTE_NONE},
        kinds::{self, KIND_CALL, KIND_CHESS, KIND_POLL},
        mentions as nostr_mentions,
        polls::{self, PollDraft, PollType},
        references::{self, MessageTarget},
    },
    codec::{
        imeta::{EmojiMedia, Imeta, MediaReference},
        nip30::{BuiltInPack, EmojiPack, Nip30, PackEmoji, UserGif, sanitize_shortcode},
    },
    instance,
    links,
    mls::codecs::CordnGroup,
    nostr::{
        bech32::encode_npub,
        nip46::{AuthUrlCallback, Nip46Client, Nip46SessionConfig, NostrConnectPending},
        profiles::{self, ProfileDetails},
    },
    runtime::{AccountRuntime, RuntimeError, RuntimeEvent, TransportOverride},
    secret::SecretString,
    store::{
        CoordinatorRecord, GroupRecord, JoinRequestRecord, MessageRecord, ProfileRecord,
        WelcomeRecord,
    },
};

use crate::{
    chat::{
        Attachment, ChatMember, ChatMessage, ChatRoom, ChatServer, ChessNip64, Command, Contact,
        Delivery, Direction, Embed, Event, ForwardFailure, History, NewPoll, Notice, NoticeKind,
        Notification, Picture, Placement, Poll, PollAnswer, Reaction, Reacts, Reply, Role,
        RoomIndex, ServerFolder, Start, Video, VideoCommand, decode_preview, decode_view,
        notification_text, plain_snippet, sort_members,
    },
    mention::{Mentioned, Target as MentionTarget},
    network::{Network, STAIRCASE_PREFIX},
};

/// Server ID prefix (`"staircase:coord:<coord_pubkey_hex>"`) so `Network::of` identifies
/// Staircase coordinator servers uniformly with Staircase rooms.
pub const SERVER_PREFIX: &str = "staircase:coord:";
/// Folder ID prefix (`"staircase:folder:<folder_id>"`).
pub const FOLDER_PREFIX: &str = "staircase:folder:";
/// Message item prefix (`"s:<rumor_event_id>"`).
pub const ITEM_PREFIX: &str = "s:";

pub use umbra_staircase::links::{InviteLinkStyle, restyle_group_link};

/// Canonical Nostr `npub1` identity of Umbra's author.
pub const UMBRA_AUTHOR_NPUB: &str =
    "npub12zqf55l7l9vsg5f6ssx5pq4f9dzu6hcmnepkm8ftj25fecy379jqkq99h8";

/// Upstream Staircase repository URL on GitWorkshop (NIP-34).
pub const STAIRCASE_GITWORKSHOP_URL: &str =
    "https://gitworkshop.dev/npub1sht0nuy83g6gu0dae0nkmh5n2r68kyvvat6r3hrdc0y2c5y8latsk2jm0v/cordn.feeds.relay.tools/staircase";

/// Queries Nostr discovery/profile relays for the Umbra author's (`UMBRA_AUTHOR_NPUB`)
/// `kind 0` metadata and downloads their avatar picture if available.
pub async fn fetch_umbra_author_profile() -> Option<(String, Option<String>, Option<Arc<Picture>>)> {
    let (author_pk, _) = parse_user_target(UMBRA_AUTHOR_NPUB)?;
    let pool = umbra_staircase::nostr::relay::RelayPool::new(None);
    let relays = vec![
        "wss://purplepag.es".to_owned(),
        "wss://relay.damus.io".to_owned(),
        "wss://nos.lol".to_owned(),
        "wss://relay.primal.net".to_owned(),
    ];
    let (rows, _) = profiles::fetch_profiles(&pool, std::slice::from_ref(&author_pk), &relays, true).await;
    let row = rows.into_iter().next()?;
    let details = row.details();
    let display_name = details
        .display_name
        .filter(|s| !s.trim().is_empty())
        .or_else(|| details.name.filter(|s| !s.trim().is_empty()))?;
    let about = details.about.filter(|s| !s.trim().is_empty());
    let picture = if let Some(url) = details.picture.filter(|s| s.starts_with("http")) {
        if let Ok(client) = umbra_staircase::blossom::BlossomClient::new()
            && let Ok(bytes) = client.fetch(&url).await
            && bytes.len() <= PREVIEW_MAX_BYTES
        {
            tokio::task::spawn_blocking(move || decode_preview(&bytes))
                .await
                .ok()
                .flatten()
                .map(Arc::new)
        } else {
            None
        }
    } else {
        None
    };
    Some((display_name, about, picture))
}

pub fn is_invite_link(link: &str) -> bool {
    umbra_staircase::links::parse(link).link.is_some()
}

const DEFAULT_UPLOAD_LIMIT: u64 = 100 * 1024 * 1024;
const PREVIEW_MAX_BYTES: usize = 32 * 1024 * 1024;

/// How Umbra signs into or creates a Staircase identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StaircaseStart {
    /// Sign in with an existing `nsec1...` or 64-character hex secret key.
    LoginSecret { secret: String },
    /// Sign in via a NIP-46 bunker URI (`bunker://...`) or NIP-05 identifier (`user@domain`).
    LoginNip46 { input: String },
    /// Complete sign-in from an already handshaken `nostrconnect://` session config.
    LoginNip46Session { session: Nip46SessionConfig },
    /// Generate a new Nostr identity and set an optional initial display name.
    CreateIdentity { display_name: String },
    /// Restore a Cordn backup JSON (`plain` or `passphrase`-encrypted).
    RestoreBackup {
        backup_json: String,
        passphrase: Option<String>,
        secret_override: Option<String>,
    },
}

/// Create a pending `nostrconnect://` QR handshake session.
pub fn new_nostr_connect() -> NostrConnectPending {
    NostrConnectPending::new(None)
}

/// Await a pending `nostrconnect://` mobile signer scan and return the persistable NIP-46 session.
pub async fn wait_nostr_connect(
    pending: NostrConnectPending,
    timeout_secs: u64,
    on_auth_url: impl Fn(String) + Send + Sync + 'static,
) -> Result<Nip46SessionConfig, String> {
    let cb: AuthUrlCallback = Arc::new(on_auth_url);
    pending
        .wait_connected(timeout_secs, Some(cb))
        .await
        .map(|client| client.session_config())
        .map_err(|e| e.to_string())
}

/// Staircase-specific commands dispatched from the application layer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StaircaseCommand {
    CreateGroup {
        name: String,
        description: String,
        coordinator: Option<String>,
        voice: bool,
    },
    StartDm {
        target: String,
        coordinator: Option<String>,
    },
    InviteMembers {
        room: String,
        targets: Vec<String>,
    },
    ShareInviteLink {
        room: String,
        web_link: bool,
    },
    JoinByLink {
        link: String,
    },
    AcceptWelcome {
        kp_ref: String,
    },
    DeclineWelcome {
        kp_ref: String,
    },
    ApproveJoinRequest {
        gid: String,
        requester_pk: String,
    },
    DeclineJoinRequest {
        gid: String,
        requester_pk: String,
    },
    PollInbox,
    DismissAnsweredJoinRequests,
    Pins {
        room: String,
    },
    AddCoordinator {
        pubkey: String,
        label: String,
        relays: Vec<String>,
        is_default: bool,
    },
    RemoveCoordinator {
        pubkey: String,
    },
    SetDefaultCoordinator {
        pubkey: String,
    },
    UpdateCoordinatorRelays {
        pubkey: String,
        relays: Vec<String>,
        pinned: bool,
    },
    RediscoverCoordinatorRelays {
        pubkey: String,
    },
    ReconcileCoordinator {
        pubkey: String,
    },
    SaveRelaySettings {
        discovery_relays: Vec<String>,
        search_relays: Vec<String>,
        blossom_servers: Vec<String>,
    },
    SaveCallServers {
        servers: Vec<String>,
        active: String,
    },
    ResetRelaySettings,
    UpdateGroupMetadata {
        room: String,
        name: Option<String>,
        description: Option<String>,
    },
    RemoveMember {
        room: String,
        member: String,
    },
    LeaveGroup {
        room: String,
    },
    MuteChannel {
        room: String,
        muted: bool,
    },
    SaveFolders {
        folders: FolderDoc,
    },
    EnableMultiDevice,
    PairMultiDevice {
        connection_string: String,
    },
    DisableMultiDevice,
    /// Show the URI another device pairs with, or stop showing it. It holds
    /// a private key, so it is answered with [`Event::PairingUri`], once,
    /// and is in no snapshot. Enabling linked devices answers the same way.
    RevealPairingUri {
        reveal: bool,
    },
    SyncFoldersNow,
    SaveProfile {
        display_name: String,
        name: String,
        about: String,
        picture: Option<String>,
        nip05: Option<String>,
    },
    /// Show the account's secret key, or stop showing it. Answered with
    /// [`Event::SecretKey`], once; the key is in no snapshot.
    RevealSecretKey {
        reveal: bool,
    },
    /// Write a backup to `path`. Answered with [`Event::BackupExported`];
    /// the backup's contents go to the file and nowhere else.
    ExportBackup {
        passphrase: Option<String>,
        include_messages: bool,
        path: PathBuf,
    },
    ImportBackup {
        backup_json: String,
        passphrase: Option<String>,
    },
    FetchPictures {
        urls: Vec<String>,
    },
    AddCustomEmoji {
        shortcode: String,
        url: String,
    },
    AddUserGif {
        shortcode: String,
        title: String,
        url: String,
    },
    SendInlineGif {
        room: String,
        shortcode: String,
        url: String,
        shrink_inline: bool,
    },
    /// Publish a NIP-64 (`kind: 64`) Chess PGN event into an encrypted Cordn MLS room.
    SendChessNip64 {
        room: String,
        pgn: String,
        alt: String,
        game_id: String,
        wire_json: Option<String>,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StaircaseCoordinator {
    pub pubkey: String,
    pub npub: String,
    pub label: String,
    pub relays: Vec<String>,
    pub is_default: bool,
    pub relays_pinned: bool,
    pub last_ok_at: Option<i64>,
    pub last_error: Option<String>,
    pub share_link: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StaircaseWelcome {
    pub kp_ref: String,
    pub coordinator: String,
    pub group_id: Option<String>,
    pub group_name: String,
    pub inviter_pubkey: String,
    pub inviter_name: String,
    pub at_ms: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StaircaseJoinRequest {
    pub gid: String,
    pub group_name: String,
    pub requester_pk: String,
    pub requester_name: String,
    pub coordinator: String,
    pub kp_ref: Option<String>,
    pub at_ms: i64,
}

/// Non-sensitive Staircase account & inbox state synchronized to `AppState`.
/// It is cloned on every publish and prints with `Debug`, so the secret key
/// a backup's contents and the device pairing URI never go in it: see
/// [`Event::SecretKey`], [`Event::BackupExported`] and [`Event::PairingUri`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StaircaseSnapshot {
    pub pubkey_hex: String,
    pub npub: String,
    /// `true` when signing is delegated to an external NIP-46 bunker signer.
    pub is_remote_signer: bool,
    pub nip46_relays: Vec<String>,
    pub default_group_link: String,
    pub coordinators: Vec<StaircaseCoordinator>,
    pub discovery_relays: Vec<String>,
    pub search_relays: Vec<String>,
    pub blossom_servers: Vec<String>,
    pub call_servers: Vec<String>,
    pub call_service_active: String,
    pub admin_rooms: HashSet<String>,
    pub room_descriptions: HashMap<String, String>,
    pub contacts: Vec<Contact>,
    pub welcomes: Vec<StaircaseWelcome>,
    pub join_requests: Vec<StaircaseJoinRequest>,
    pub answered_join_requests: usize,
    pub group_links: HashMap<String, String>,
    pub folders: FolderDoc,
    pub multi_device_enabled: bool,
    pub multi_device_last_synced: Option<i64>,
    pub own_name: String,
    pub own_display_name: String,
    pub own_about: String,
    pub own_picture: Option<String>,
    pub own_nip05: Option<String>,
    pub emoji_packs: Vec<EmojiPack>,
    pub user_gifs: Vec<UserGif>,
    pub custom_emoji_pictures: HashMap<String, Arc<Picture>>,
    pub active_calls: HashMap<String, CallAnnouncement>,
}

pub fn room_id(group_id_hex: &str) -> String {
    format!("{STAIRCASE_PREFIX}{group_id_hex}")
}

pub fn parse_room(room: &str) -> Option<&str> {
    room.strip_prefix(STAIRCASE_PREFIX).filter(|rest| {
        !rest.is_empty()
            && !rest.starts_with("coord:")
            && !rest.starts_with("server:")
            && !rest.starts_with("folder:")
    })
}

pub fn server_id(coord_pubkey_hex: &str) -> String {
    format!("{SERVER_PREFIX}{coord_pubkey_hex}")
}

pub fn parse_server(server: &str) -> Option<&str> {
    server.strip_prefix(SERVER_PREFIX).filter(|rest| !rest.is_empty())
}

pub fn folder_room_id(folder_id: &str) -> String {
    format!("{FOLDER_PREFIX}{folder_id}")
}

pub fn parse_folder(room: &str) -> Option<&str> {
    room.strip_prefix(FOLDER_PREFIX).filter(|rest| !rest.is_empty())
}

pub fn parse_user_target(input: &str) -> Option<(String, Vec<String>)> {
    links::parse_user_target(input)
}

pub fn is_user_target(input: &str) -> bool {
    parse_user_target(input).is_some()
}

pub fn user_mention_uri(id: &str, username: Option<&str>) -> String {
    if let Some(u) = username
        && let Some((pk, _)) = links::parse_user_target(u)
        && let Some(npub) = encode_npub(&pk)
    {
        return format!("nostr:{npub}");
    }
    if let Some((pk, _)) = links::parse_user_target(id)
        && let Some(npub) = encode_npub(&pk)
    {
        return format!("nostr:{npub}");
    }
    encode_npub(id)
        .map(|npub| format!("nostr:{npub}"))
        .unwrap_or_else(|| id.to_owned())
}

pub fn item_id(event_id: &str) -> String {
    format!("{ITEM_PREFIX}{event_id}")
}

pub fn parse_item(item: &str) -> Option<&str> {
    item.strip_prefix(ITEM_PREFIX).filter(|rest| !rest.is_empty())
}

pub fn data_dir(root: &Path) -> PathBuf {
    root.join("staircase")
}

/// Returns whether a Staircase identity exists on disk under `root`.
pub fn can_restore(root: &Path) -> bool {
    umbra_staircase::can_restore(&data_dir(root))
}

/// Open or sign into the Staircase runtime for `start`.
pub(crate) async fn open(
    root: &Path,
    start: &Start,
    transport: TransportOverride,
    events: &UnboundedSender<Event>,
) -> Result<Arc<AccountRuntime>, RuntimeError> {
    let dir = data_dir(root);
    let ev_tx = events.clone();
    let auth_cb: AuthUrlCallback = Arc::new(move |url| {
        let _ = ev_tx.send(Event::AuthUrl(url));
    });
    match start {
        Start::Restore => AccountRuntime::open_existing_async(dir, transport, Some(auth_cb)).await,
        Start::Staircase(StaircaseStart::LoginSecret { secret }) => {
            AccountRuntime::login_secret(dir, secret, transport)
        }
        Start::Staircase(StaircaseStart::LoginNip46 { input }) => {
            AccountRuntime::login_nip46_bunker(dir, input, transport, Some(auth_cb)).await
        }
        Start::Staircase(StaircaseStart::LoginNip46Session { session }) => {
            let client = Nip46Client::from_saved(session.clone(), Some(auth_cb))
                .await
                .map_err(|e| RuntimeError::Key(e.to_string()))?;
            AccountRuntime::login_nip46_client(dir, client, transport)
        }
        Start::Staircase(StaircaseStart::CreateIdentity { display_name }) => {
            let trimmed = display_name.trim();
            AccountRuntime::create_identity(dir, (!trimmed.is_empty()).then_some(trimmed), transport)
        }
        Start::Staircase(StaircaseStart::RestoreBackup {
            backup_json,
            passphrase,
            secret_override,
        }) => AccountRuntime::restore_backup(
            dir,
            backup_json,
            passphrase.as_deref(),
            secret_override.as_deref(),
            transport,
        ),
        Start::Login { .. } => Err(RuntimeError::Invalid(
            "Sign in with a Staircase secret key, create a new identity, or restore a backup."
                .into(),
        )),
    }
}

pub(crate) enum Wake {
    Runtime(Result<RuntimeEvent, RecvError>),
    Done(Done),
    Video(VideoNote),
}

pub(crate) enum Done {
    PreviewReady {
        room: String,
        cache_key: String,
        picture: Option<Arc<Picture>>,
    },
    PollPosted {
        room: String,
        result: Result<(), String>,
    },
    ImageLoaded {
        room: String,
        item: String,
        index: usize,
        picture: Result<Arc<Picture>, &'static str>,
    },
    Saved {
        room: String,
        name: String,
        result: Result<(), &'static str>,
    },
    Copied(Result<Vec<u8>, &'static str>),
    PictureFetched {
        url: String,
        picture: Option<Arc<Picture>>,
    },
    InviteLink {
        room: String,
        link: Result<String, String>,
    },
    BackupExported {
        json: Result<SecretString, String>,
        path: PathBuf,
    },
    BackupImported {
        result: Result<umbra_staircase::store::BackupMergeStats, String>,
    },
    PinsLoaded {
        room: String,
        result: Result<Vec<ChatMessage>, String>,
    },
    ExpressionsLoaded {
        packs: Vec<EmojiPack>,
        gifs: Vec<UserGif>,
    },
    EmojiLoaded {
        shortcode: String,
        mime: String,
        bytes: Vec<u8>,
        picture: Option<Arc<Picture>>,
    },
    RefreshSnapshot,
    /// Linked devices were just enabled: the URI to pair the next one with.
    PairingReady(SecretString),
    OperationNotice(Option<String>),
}

/// Active Staircase chat backend inside Umbra's chat actor.
pub(crate) struct Staircase {
    runtime: Arc<AccountRuntime>,
    runtime_events: broadcast::Receiver<RuntimeEvent>,
    done_tx: UnboundedSender<Done>,
    done_rx: UnboundedReceiver<Done>,
    open_room: Option<String>,
    group_links: HashMap<String, String>,
    previews: HashMap<String, Option<Arc<Picture>>>,
    preview_inflight: HashSet<String>,
    avatar_inflight: HashSet<String>,
    profile_inflight: HashSet<String>,
    watched_coordinators: HashSet<String>,
    emoji_packs: Vec<EmojiPack>,
    user_gifs: Vec<UserGif>,
    custom_emoji_pictures: HashMap<String, Arc<Picture>>,
    custom_emoji_bytes: Arc<std::sync::Mutex<HashMap<String, (String, Vec<u8>)>>>,
    emoji_inflight: HashSet<String>,
    tasks: JoinSet<()>,
    /// The video playing in the open room, if any; see [`StaircaseVideo`].
    video: Option<StaircaseVideo>,
    /// How loud videos play, and whether muted, kept from one video to the next.
    video_sound: (f32, bool),
}

impl Staircase {
    fn ensure_coordinator_watches(&mut self) {
        let Ok(coords) = self.runtime.store_coordinators() else {
            return;
        };
        for coord in coords {
            let pk = coord.pubkey.trim().to_ascii_lowercase();
            if !self.watched_coordinators.insert(pk.clone()) {
                continue;
            }
            let rt = self.runtime.clone();
            self.tasks.spawn(async move {
                if let Ok(handle) = rt.start_stream_loop(pk).await {
                    struct AbortOnDrop(tokio::task::JoinHandle<()>);
                    impl Drop for AbortOnDrop {
                        fn drop(&mut self) {
                            self.0.abort();
                        }
                    }
                    let mut guard = AbortOnDrop(handle);
                    let _ = (&mut guard.0).await;
                }
            });
        }
    }

    pub(crate) async fn connect(
        runtime: Arc<AccountRuntime>,
        events: &UnboundedSender<Event>,
    ) -> Self {
        let runtime_events = runtime.subscribe();
        let (done_tx, done_rx) = tokio::sync::mpsc::unbounded_channel();
        let _ = events.send(Event::Connected {
            user: runtime.npub(),
            trusted: true,
            storage: "Staircase key and SQLite state are encrypted on this device.",
        });
        let _ = events.send(Event::Sync(true));

        let mut custom_emoji_pictures = HashMap::new();
        let mut initial_bytes = HashMap::new();
        for &sc in &BuiltInPack::NAMES {
            if let Some(bytes) = BuiltInPack::bytes(sc) {
                initial_bytes.insert(sc.to_owned(), ("image/webp".to_owned(), bytes.to_vec()));
                if let Some(pic) = decode_preview(bytes) {
                    custom_emoji_pictures.insert(sc.to_owned(), Arc::new(pic));
                }
            }
        }

        let mut this = Self {
            runtime,
            runtime_events,
            done_tx,
            done_rx,
            open_room: None,
            group_links: HashMap::new(),
            previews: HashMap::new(),
            preview_inflight: HashSet::new(),
            avatar_inflight: HashSet::new(),
            profile_inflight: HashSet::new(),
            watched_coordinators: HashSet::new(),
            emoji_packs: vec![BuiltInPack::pack()],
            user_gifs: Vec::new(),
            custom_emoji_pictures,
            custom_emoji_bytes: Arc::new(std::sync::Mutex::new(initial_bytes)),
            emoji_inflight: HashSet::new(),
            tasks: JoinSet::new(),
            video: None,
            video_sound: (1.0, false),
        };

        this.harvest_stored_expressions();
        this.fetch_missing_group_profiles();
        this.publish_lists(events);
        this.publish_snapshot(events);
        this.ensure_coordinator_watches();

        // Preload the user's NIP-30 custom emoji packs and NIP-94 GIFs from Nostr relays.
        let rt_expr = this.runtime.clone();
        let done_expr = this.done_tx.clone();
        this.tasks.spawn(async move {
            let (packs, gifs) = rt_expr.fetch_user_expressions().await;
            let _ = done_expr.send(Done::ExpressionsLoaded { packs, gifs });
        });

        // Start live Multi-Device folder + read-marker follow loop.
        let rt_md = this.runtime.clone();
        this.tasks.spawn(async move {
            let handle = rt_md.start_multi_device_follow();
            let _ = handle.await;
        });

        // Kick off initial background sync + periodic inbox & group catch-up.
        let rt = this.runtime.clone();
        let done_sync = this.done_tx.clone();
        this.tasks.spawn(async move {
            let _ = rt.reconcile_all_coordinators().await;
            let _ = rt.poll_inbox().await;
            let _ = rt.catch_up_all_groups().await;
            if rt.md_config().map(|c| c.enabled).unwrap_or(false) {
                let _ = rt.sync_multi_device_all().await;
                let _ = done_sync.send(Done::RefreshSnapshot);
            }
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(15));
            interval.tick().await;
            let mut tick_count: u64 = 0;
            loop {
                interval.tick().await;
                let _ = rt.poll_inbox().await;
                let _ = rt.catch_up_all_groups().await;
                tick_count = tick_count.wrapping_add(1);
                if tick_count.is_multiple_of(3)
                    && rt.md_config().map(|c| c.enabled).unwrap_or(false)
                {
                    let _ = rt.sync_multi_device_all().await;
                    let _ = done_sync.send(Done::RefreshSnapshot);
                }
            }
        });

        this
    }

    pub(crate) async fn wait(&mut self) -> Wake {
        tokio::select! {
            ev = self.runtime_events.recv() => Wake::Runtime(ev),
            done = self.done_rx.recv() => {
                match done {
                    Some(done) => Wake::Done(done),
                    None => std::future::pending().await,
                }
            }
            wake = next_video(&mut self.video) => Wake::Video(wake),
        }
    }

    pub(crate) async fn handle(&mut self, wake: Wake, events: &UnboundedSender<Event>) {
        while self.tasks.try_join_next().is_some() {}
        match wake {
            Wake::Runtime(Ok(ev)) => match ev {
                RuntimeEvent::GroupUpdated { gid } => {
                    self.ensure_coordinator_watches();
                    self.fetch_missing_group_profiles();
                    self.publish_lists(events);
                    self.publish_snapshot(events);
                    let rid = room_id(&gid);
                    if self.open_room.as_deref() == Some(rid.as_str()) {
                        self.publish_room(&rid, events);
                    }
                }
                RuntimeEvent::MessagesAdded { gid, messages } => {
                    self.publish_lists(events);
                    let rid = room_id(&gid);
                    let chess_msgs: Vec<_> = messages
                        .iter()
                        .filter(|m| m.kind == KIND_CHESS)
                        .collect();
                    if !chess_msgs.is_empty() {
                        let profiles = self.profile_map();
                        let own_pk = self.runtime.pubkey_hex();
                        for m in chess_msgs {
                            let _ = events.send(Event::ChessNip64Received {
                                room: rid.clone(),
                                item: item_id(&m.event_id),
                                author: display_author(&m.sender, &profiles),
                                own: m.sender.eq_ignore_ascii_case(&own_pk),
                                chess: parse_chess_nip64(&m.content, &m.tags),
                            });
                        }
                    }
                    if self.open_room.as_deref() == Some(rid.as_str()) {
                        let _ = self.runtime.mark_group_read(&gid);
                        self.publish_lists(events);
                        self.publish_room(&rid, events);
                        if self.runtime.md_config().map(|c| c.enabled).unwrap_or(false) {
                            let rt = self.runtime.clone();
                            self.tasks.spawn(async move {
                                let _ = rt.sync_read_marks().await;
                            });
                        }
                    }
                    if let Some(last) = messages.iter().rfind(|m| {
                        m.direction != "out"
                            && m.sender != self.runtime.pubkey_hex()
                            && kinds::is_primary(m.kind)
                    }) {
                        let profiles = self.profile_map();
                        let own_pk = self.runtime.pubkey_hex();
                        let author = display_author(&last.sender, &profiles);
                        let avatar = profiles
                            .get(&last.sender)
                            .and_then(|p| p.details.picture.clone())
                            .filter(|s| !s.is_empty());
                        let mention = references::parse_mentions(&last.tags, &last.content)
                            .iter()
                            .chain(nostr_mentions::pubkeys_in(&last.content).iter())
                            .any(|pk| pk.eq_ignore_ascii_case(&own_pk));
                        let body = if last.kind == KIND_CHESS {
                            parse_chess_nip64(&last.content, &last.tags)
                                .alt
                                .unwrap_or_else(|| "Chess (NIP-64)".to_owned())
                        } else {
                            notification_text(&last.content)
                        };
                        let _ = events.send(Event::Notify(Notification {
                            room: rid,
                            author,
                            body,
                            avatar,
                            mention,
                        }));
                    }
                }
                RuntimeEvent::TimelineUpdated { gid } => {
                    let rid = room_id(&gid);
                    if self.open_room.as_deref() == Some(rid.as_str()) {
                        self.publish_timeline(&rid, events);
                    }
                }
                RuntimeEvent::CoordinatorsChanged | RuntimeEvent::SettingsChanged => {
                    self.ensure_coordinator_watches();
                    self.publish_lists(events);
                    self.publish_snapshot(events);
                }
                RuntimeEvent::WelcomesUpdated
                | RuntimeEvent::JoinRequestsUpdated
                | RuntimeEvent::ProfilesUpdated(_) => {
                    self.publish_lists(events);
                    self.publish_snapshot(events);
                    if let Some(open) = self.open_room.clone() {
                        self.publish_room(&open, events);
                    }
                }
                RuntimeEvent::Notice(msg) => {
                    let _ = events.send(Event::Error(msg));
                }
            },
            Wake::Runtime(Err(RecvError::Lagged(_))) => {
                self.publish_lists(events);
                self.publish_snapshot(events);
                if let Some(open) = self.open_room.clone() {
                    self.publish_room(&open, events);
                }
            }
            Wake::Runtime(Err(RecvError::Closed)) => {
                self.runtime_events = self.runtime.subscribe();
            }
            Wake::Video(note) => {
                if let Some(playback) = &mut self.video {
                    playback.handle(note);
                    let _ = events.send(Event::Video(Some(playback.video.clone())));
                }
            }
            Wake::Done(done) => match done {
                Done::PreviewReady {
                    room,
                    cache_key,
                    picture,
                } => {
                    self.preview_inflight.remove(&cache_key);
                    if let Some(rest) = cache_key.strip_prefix("emoji:")
                        && let Some((sc, _)) = rest.split_once(':')
                        && let Some(ref pic) = picture
                    {
                        self.custom_emoji_pictures
                            .insert(sc.to_owned(), pic.clone());
                        self.register_custom_emoji_shortcode(sc, "");
                        self.publish_snapshot(events);
                    }
                    self.previews.insert(cache_key, picture);
                    if self.open_room.as_deref() == Some(room.as_str()) {
                        self.publish_timeline(&room, events);
                    }
                }
                Done::PollPosted { room, result } => {
                    let _ = events.send(Event::PollPosted { room, result });
                }
                Done::ImageLoaded {
                    room,
                    item,
                    index,
                    picture,
                } => {
                    let _ = events.send(Event::Image {
                        room,
                        item,
                        index,
                        picture,
                    });
                }
                Done::Saved { room, name, result } => {
                    let _ = events.send(Event::Saved { room, name, result });
                }
                Done::Copied(bytes) => {
                    let _ = events.send(Event::Copied(bytes));
                }
                Done::PictureFetched { url, picture } => {
                    self.avatar_inflight.remove(&url);
                    if let Some(picture) = picture {
                        let _ = events.send(Event::Picture { url, picture });
                    }
                }
                Done::InviteLink { room, link } => match link {
                    Ok(url) => {
                        self.group_links.insert(room.clone(), url.clone());
                        self.publish_snapshot(events);
                        let _ = events.send(Event::InviteMade {
                            room,
                            result: Ok(url),
                        });
                    }
                    Err(err) => {
                        let _ = events.send(Event::InviteMade {
                            room: room.clone(),
                            result: Err(err.clone()),
                        });
                        let _ = events.send(Event::RoomError { room, message: err });
                    }
                },
                Done::BackupExported { json, path } => match json {
                    Ok(content) => {
                        if let Some(parent) = path.parent()
                            && let Err(e) = std::fs::create_dir_all(parent)
                        {
                            let _ = events.send(Event::Error(format!(
                                "Couldn't create backup folder: {e}"
                            )));
                            return;
                        }
                        if let Err(e) = std::fs::write(&path, content.expose()) {
                            let _ = events.send(Event::Error(format!(
                                "Couldn't write backup file: {e}"
                            )));
                            return;
                        }
                        let _ = events.send(Event::BackupExported { path });
                    }
                    Err(err) => {
                        let _ = events.send(Event::Error(err));
                    }
                },
                Done::BackupImported { result } => {
                    let _ = events.send(Event::BackupImported {
                        result: result.map(|st| (st.coordinators, st.groups, st.messages)),
                    });
                }
                Done::PinsLoaded { room, result } => {
                    let _ = events.send(Event::Pins { room, result });
                }
                Done::ExpressionsLoaded { packs, gifs } => {
                    self.merge_expressions(packs, gifs);
                    self.publish_snapshot(events);
                }
                Done::EmojiLoaded {
                    shortcode,
                    mime,
                    bytes,
                    picture,
                } => {
                    self.emoji_inflight.remove(&shortcode);
                    if !bytes.is_empty()
                        && let Ok(mut guard) = self.custom_emoji_bytes.lock()
                    {
                        guard.insert(shortcode.clone(), (mime, bytes));
                    }
                    if let Some(pic) = picture {
                        self.custom_emoji_pictures.insert(shortcode, pic);
                        self.publish_snapshot(events);
                        if let Some(open) = self.open_room.clone() {
                            self.publish_timeline(&open, events);
                        }
                    }
                }
                Done::RefreshSnapshot => {
                    self.publish_lists(events);
                    self.publish_snapshot(events);
                }
                Done::PairingReady(uri) => {
                    let _ = events.send(Event::PairingUri(Some(uri)));
                }
                Done::OperationNotice(Some(msg)) => {
                    let _ = events.send(Event::Error(msg));
                }
                Done::OperationNotice(None) => {}
            },
        }
    }

    pub(crate) async fn stop(mut self) {
        self.tasks.abort_all();
    }

    /// Execute a routed command. Returns `false` when logged out.
    pub(crate) async fn command(
        &mut self,
        command: Command,
        events: &UnboundedSender<Event>,
    ) -> bool {
        match command {
            Command::Open(room) => {
                if self.open_room.as_deref() != Some(room.as_str()) && self.video.take().is_some() {
                    let _ = events.send(Event::Video(None));
                }
                if let Some(gid) = parse_room(&room).map(str::to_owned) {
                    self.open_room = Some(room.clone());
                    let _ = self.runtime.mark_group_read(&gid);
                    self.publish_lists(events);
                    self.publish_room(&room, events);
                    if self.runtime.md_config().map(|c| c.enabled).unwrap_or(false) {
                        let rt = self.runtime.clone();
                        self.tasks.spawn(async move {
                            let _ = rt.sync_read_marks().await;
                        });
                    }
                    let _ = events.send(Event::HistoryLoaded {
                        room: room.clone(),
                        direction: Direction::Latest,
                        history: History::Loaded {
                            start: true,
                            present: true,
                        },
                    });
                    if let Ok(Some(group)) = self.runtime.store_group(&gid) {
                        let pks = group_member_pubkeys(&group);
                        let rt = self.runtime.clone();
                        let gid_sync = gid.clone();
                        self.tasks.spawn(async move {
                            let _ = rt.catch_up_group(&gid_sync).await;
                            if !pks.is_empty() {
                                let _ = rt.fetch_profiles(&pks).await;
                            }
                        });
                    }
                } else {
                    self.open_room = None;
                }
            }
            Command::CloseRoom => {
                if self.video.take().is_some() {
                    let _ = events.send(Event::Video(None));
                }
                self.open_room = None;
            }
            Command::MarkRead { room, .. } => {
                if let Some(gid) = parse_room(&room) {
                    let _ = self.runtime.mark_group_read(gid);
                    self.publish_lists(events);
                    if self.runtime.md_config().map(|c| c.enabled).unwrap_or(false) {
                        let rt = self.runtime.clone();
                        self.tasks.spawn(async move {
                            let _ = rt.sync_read_marks().await;
                        });
                    }
                }
            }
            Command::Earlier(room) => {
                if parse_room(&room).is_some() {
                    let _ = events.send(Event::HistoryLoaded {
                        room,
                        direction: Direction::Earlier,
                        history: History::Loaded {
                            start: true,
                            present: true,
                        },
                    });
                }
            }
            Command::Later(room) => {
                if parse_room(&room).is_some() {
                    let _ = events.send(Event::HistoryLoaded {
                        room,
                        direction: Direction::Later,
                        history: History::Loaded {
                            start: true,
                            present: true,
                        },
                    });
                }
            }
            Command::Around { room, .. } => {
                if parse_room(&room).is_some() {
                    self.publish_timeline(&room, events);
                    let _ = events.send(Event::HistoryLoaded {
                        room,
                        direction: Direction::Around,
                        history: History::Loaded {
                            start: true,
                            present: true,
                        },
                    });
                }
            }
            Command::Present(room) => {
                if parse_room(&room).is_some() {
                    self.publish_timeline(&room, events);
                }
            }
            Command::VisibleMessages { .. }
            | Command::Typing { .. }
            | Command::SaveDraft { .. } => {}
            Command::FindPeople { query } => {
                let people = search_people_in(&self.runtime, &query);
                let _ = events.send(Event::People {
                    query: query.clone(),
                    discord: false,
                    people,
                });
                let q_trimmed = query.trim().to_owned();
                if !q_trimmed.is_empty() {
                    let rt = self.runtime.clone();
                    let ev = events.clone();
                    let hint_target = links::parse_user_target(&q_trimmed);
                    self.tasks.spawn(async move {
                        if let Some((pk, relays)) = hint_target
                            && !relays.is_empty()
                        {
                            let _ = rt.fetch_profiles_with_hints(&[pk], &relays).await;
                        }
                        if rt.search_people(&q_trimmed).await.is_ok() {
                            let updated = search_people_in(&rt, &query);
                            let _ = ev.send(Event::People {
                                query,
                                discord: false,
                                people: updated,
                            });
                        }
                    });
                }
            }
            Command::StartDm { id, .. } => {
                let rt = self.runtime.clone();
                let ev = events.clone();
                self.tasks.spawn(async move {
                    let res = rt
                        .create_dm(&id, None)
                        .await
                        .map(|g| room_id(&g.gid))
                        .map_err(|e| format!("Couldn't start DM: {e}"));
                    let _ = ev.send(Event::DmStarted(res));
                });
            }
            Command::Send {
                room,
                body,
                reply,
                files,
                ..
            } => {
                let Some(gid) = parse_room(&room).map(str::to_owned) else {
                    let _ = events.send(Event::SendResult {
                        room,
                        body,
                        result: Err("That isn't a Staircase room.".to_string()),
                    });
                    return true;
                };
                let reply_target = reply
                    .as_deref()
                    .and_then(parse_item)
                    .and_then(|eid| self.find_message_target(&gid, eid));
                let rt = self.runtime.clone();
                let ev = events.clone();
                let done_tx = self.done_tx.clone();
                let emoji_bytes_cache = self.custom_emoji_bytes.clone();
                let mut known_emoji_urls: HashMap<String, String> = HashMap::new();
                for pack in &self.emoji_packs {
                    for e in &pack.emoji {
                        if e.url.starts_with("http://") || e.url.starts_with("https://") {
                            known_emoji_urls
                                .entry(e.name.clone())
                                .or_insert_with(|| e.url.clone());
                        }
                    }
                }
                for g in &self.user_gifs {
                    if g.url.starts_with("http://") || g.url.starts_with("https://") {
                        known_emoji_urls
                            .entry(g.shortcode.clone())
                            .or_insert_with(|| g.url.clone());
                    }
                }
                self.tasks.spawn(async move {
                    let mut send_err: Option<String> = None;
                    let mut final_body = body.clone();
                    let mut extra_tags: Vec<Vec<String>> = Vec::new();
                    let mut attached_shortcodes: HashSet<String> = HashSet::new();

                    let (inline_files, full_files): (Vec<_>, Vec<_>) =
                        files.into_iter().partition(|f| f.shrink_inline);

                    // 1. Upload any staged files toggled with "Shrink Inline" as `emoji-media` + `:shortcode:`.
                    for file in &inline_files {
                        match std::fs::read(&file.path) {
                            Ok(bytes) => {
                                let filename = file
                                    .path
                                    .file_name()
                                    .map(|n| n.to_string_lossy().into_owned())
                                    .unwrap_or_else(|| "emoji.gif".into());
                                let mime = mime_for_path(&file.path);
                                let shortcode = sanitize_shortcode(&filename);
                                match rt
                                    .prepare_emoji_media_tag(
                                        &gid, &shortcode, &filename, mime, &bytes,
                                    )
                                    .await
                                {
                                    Ok(tag) => {
                                        extra_tags.push(tag);
                                        attached_shortcodes.insert(shortcode.clone());
                                        let token = format!(":{shortcode}:");
                                        if !final_body.contains(&token) {
                                            if !final_body.is_empty() && !final_body.ends_with(' ')
                                            {
                                                final_body.push(' ');
                                            }
                                            final_body.push_str(&token);
                                        }
                                        let pic = decode_preview(&bytes).map(Arc::new);
                                        let _ = done_tx.send(Done::EmojiLoaded {
                                            shortcode,
                                            mime: mime.to_owned(),
                                            bytes,
                                            picture: pic,
                                        });
                                    }
                                    Err(err) => {
                                        tracing::warn!(%err, "failed to upload shrunk inline media");
                                        send_err = Some(
                                            "Couldn't upload inline emoji/GIF. Check Blossom connection.".to_string(),
                                        );
                                        break;
                                    }
                                }
                            }
                            Err(err) => {
                                tracing::warn!(%err, "failed to read outgoing inline file");
                                send_err = Some("Couldn't read the selected file.".to_string());
                                break;
                            }
                        }
                    }

                    // 2. Scan `final_body` for `:shortcode:` tokens and attach their `emoji-media` / `emoji` tags.
                    if send_err.is_none() {
                        for sc in Nip30::extract_shortcodes(&final_body) {
                            if !attached_shortcodes.insert(sc.clone()) {
                                continue;
                            }
                            let cached = emoji_bytes_cache
                                .lock()
                                .ok()
                                .and_then(|g| g.get(&sc).cloned())
                                .or_else(|| {
                                    BuiltInPack::bytes(&sc)
                                        .map(|b| ("image/webp".to_owned(), b.to_vec()))
                                });
                            let resolved = match cached {
                                Some(pair) => Some(pair),
                                None => {
                                    if let Some(url) = known_emoji_urls.get(&sc)
                                        && let Ok(bytes) = rt.blossom_client().fetch(url).await
                                        && bytes.len() <= PREVIEW_MAX_BYTES
                                    {
                                        let mime = if url.to_ascii_lowercase().contains(".gif") {
                                            "image/gif".to_owned()
                                        } else if url.to_ascii_lowercase().contains(".webp") {
                                            "image/webp".to_owned()
                                        } else {
                                            "image/png".to_owned()
                                        };
                                        let pic = decode_preview(&bytes).map(Arc::new);
                                        let _ = done_tx.send(Done::EmojiLoaded {
                                            shortcode: sc.clone(),
                                            mime: mime.clone(),
                                            bytes: bytes.clone(),
                                            picture: pic,
                                        });
                                        Some((mime, bytes))
                                    } else {
                                        None
                                    }
                                }
                            };
                            if let Some((mime, bytes)) = resolved {
                                let ext = match mime.as_str() {
                                    "image/gif" => "gif",
                                    "image/webp" => "webp",
                                    "image/jpeg" => "jpg",
                                    _ => "png",
                                };
                                let filename = format!("{sc}.{ext}");
                                if let Ok(tag) = rt
                                    .prepare_emoji_media_tag(&gid, &sc, &filename, &mime, &bytes)
                                    .await
                                {
                                    extra_tags.push(tag);
                                }
                            }
                            if let Some(url) = known_emoji_urls.get(&sc) {
                                extra_tags.push(Nip30::build_tag(&sc, url));
                            }
                        }
                    }

                    // 3. Upload any full-size attachments (`imeta`).
                    if send_err.is_none() {
                        for (idx, file) in full_files.iter().enumerate() {
                            match std::fs::read(&file.path) {
                                Ok(bytes) => {
                                    let filename = file
                                        .path
                                        .file_name()
                                        .map(|n| n.to_string_lossy().into_owned())
                                        .unwrap_or_else(|| "file".into());
                                    let mime = mime_for_path(&file.path);
                                    let dim = if mime.starts_with("image/") {
                                        image::image_dimensions(&file.path)
                                            .ok()
                                            .map(|(w, h)| format!("{w}x{h}"))
                                    } else {
                                        None
                                    };
                                    let caption = if idx + 1 == full_files.len()
                                        && extra_tags.is_empty()
                                    {
                                        final_body.clone()
                                    } else {
                                        String::new()
                                    };
                                    let rto = if idx == 0 {
                                        reply_target.as_ref()
                                    } else {
                                        None
                                    };
                                    if let Err(err) = rt
                                        .send_media(
                                            &gid,
                                            &filename,
                                            mime,
                                            &bytes,
                                            &caption,
                                            dim.as_deref(),
                                            rto,
                                        )
                                        .await
                                    {
                                        tracing::warn!(%err, "failed to upload Staircase media");
                                        send_err = Some(match &err {
                                            RuntimeError::Blossom(detail) => {
                                                attachment_failure_message(
                                                    &filename,
                                                    bytes.len() as u64,
                                                    detail,
                                                )
                                            }
                                            _ => "Couldn't send attachment. Check Blossom/relay connection."
                                                .to_string(),
                                        });
                                        break;
                                    }
                                }
                                Err(err) => {
                                    tracing::warn!(%err, "failed to read outgoing Staircase file");
                                    send_err = Some("Couldn't read the selected file.".to_string());
                                    break;
                                }
                            }
                        }
                    }

                    // 4. Send text envelope if no full-size attachments carried it (or if extra emoji tags exist).
                    if send_err.is_none()
                        && (full_files.is_empty() || !extra_tags.is_empty())
                        && (!final_body.trim().is_empty() || !extra_tags.is_empty())
                        && let Err(err) = rt
                            .send_text_with_extra_tags(
                                &gid,
                                &final_body,
                                reply_target.as_ref(),
                                extra_tags,
                            )
                            .await
                    {
                        tracing::warn!(%err, "failed to send Staircase message");
                        send_err = Some("Couldn't send message. Check your connection and retry.".to_string());
                    }
                    let _ = ev.send(Event::SendResult {
                        room,
                        body,
                        result: match send_err {
                            None => Ok(()),
                            Some(msg) => Err(msg),
                        },
                    });
                });
            }
            Command::Edit { room, item, body } => {
                let (Some(gid), Some(target)) = (
                    parse_room(&room),
                    parse_item(&item).and_then(|eid| self.find_message_target(parse_room(&room)?, eid)),
                ) else {
                    let _ = events.send(Event::EditResult {
                        room,
                        item,
                        result: Err("Message can't be edited.".into()),
                    });
                    return true;
                };
                let gid = gid.to_owned();
                let rt = self.runtime.clone();
                let ev = events.clone();
                self.tasks.spawn(async move {
                    let result = rt
                        .send_edit(&gid, &target, &body)
                        .await
                        .map(|_| ())
                        .map_err(|e| format!("Couldn't edit message: {e}"));
                    let _ = ev.send(Event::EditResult { room, item, result });
                });
            }
            Command::Delete { room, item } => {
                let (Some(gid), Some(target)) = (
                    parse_room(&room),
                    parse_item(&item).and_then(|eid| self.find_message_target(parse_room(&room)?, eid)),
                ) else {
                    return true;
                };
                let gid = gid.to_owned();
                let rt = self.runtime.clone();
                let ev = events.clone();
                self.tasks.spawn(async move {
                    if let Err(e) = rt.send_delete(&gid, &target).await {
                        let _ = ev.send(Event::RoomError {
                            room,
                            message: format!("Couldn't delete message: {e}"),
                        });
                    }
                });
            }
            Command::React { room, item, key } => {
                let (Some(gid), Some(target)) = (
                    parse_room(&room),
                    parse_item(&item).and_then(|eid| self.find_message_target(parse_room(&room)?, eid)),
                ) else {
                    return true;
                };
                let gid = gid.to_owned();
                let rt = self.runtime.clone();
                let ev = events.clone();
                let emoji_bytes_cache = self.custom_emoji_bytes.clone();
                self.tasks.spawn(async move {
                    let mut extra_tags = Vec::new();
                    let trimmed = key.trim();
                    if let Some(sc) = trimmed.strip_prefix(':').and_then(|s| s.strip_suffix(':'))
                        && !sc.is_empty()
                    {
                        let cached = emoji_bytes_cache
                            .lock()
                            .ok()
                            .and_then(|g| g.get(sc).cloned())
                            .or_else(|| {
                                BuiltInPack::bytes(sc)
                                    .map(|b| ("image/webp".to_owned(), b.to_vec()))
                            });
                        if let Some((mime, bytes)) = cached {
                            let ext = if mime == "image/gif" {
                                "gif"
                            } else if mime == "image/webp" {
                                "webp"
                            } else {
                                "png"
                            };
                            if let Ok(tag) = rt
                                .prepare_emoji_media_tag(
                                    &gid,
                                    sc,
                                    &format!("{sc}.{ext}"),
                                    &mime,
                                    &bytes,
                                )
                                .await
                            {
                                extra_tags.push(tag);
                            }
                        }
                    }
                    if let Err(e) = rt
                        .send_react_with_extra_tags(&gid, &target, &key, extra_tags)
                        .await
                    {
                        let _ = ev.send(Event::RoomError {
                            room,
                            message: format!("Couldn't react: {e}"),
                        });
                    }
                });
            }
            Command::Reactors {
                room,
                item,
                key,
                after,
                limit,
            } => {
                let reactors = self.list_reactors(&room, &item, &key);
                let _ = events.send(Event::Reactors {
                    room,
                    item,
                    key,
                    after,
                    limit,
                    result: Ok(reactors),
                });
            }
            Command::Pin { room, item, pinned } => {
                let (Some(gid), Some(target)) = (
                    parse_room(&room),
                    parse_item(&item).and_then(|eid| self.find_message_target(parse_room(&room)?, eid)),
                ) else {
                    return true;
                };
                let gid = gid.to_owned();
                let rt = self.runtime.clone();
                let ev = events.clone();
                self.tasks.spawn(async move {
                    if let Err(e) = rt.send_pin(&gid, &target, pinned).await {
                        let _ = ev.send(Event::RoomError {
                            room,
                            message: format!("Couldn't update pin: {e}"),
                        });
                    }
                });
            }
            Command::SendPoll { room, poll } => {
                let Some(gid) = parse_room(&room).map(str::to_owned) else {
                    return true;
                };
                let draft = new_poll_to_draft(&poll);
                let rt = self.runtime.clone();
                let done_tx = self.done_tx.clone();
                self.tasks.spawn(async move {
                    let result = rt
                        .send_poll(&gid, &draft)
                        .await
                        .map(|_| ())
                        .map_err(|e| format!("Couldn't create poll: {e}"));
                    let _ = done_tx.send(Done::PollPosted { room, result });
                });
            }
            Command::Vote {
                room,
                item,
                answers,
            } => {
                let (Some(gid), Some(eid)) = (parse_room(&room), parse_item(&item)) else {
                    return true;
                };
                let Ok(stored) = self.runtime.store_messages(gid) else {
                    return true;
                };
                let Some(msg) = stored.iter().find(|m| m.event_id == eid) else {
                    return true;
                };
                let Some(def) = polls::parse_definition(msg.kind, &msg.content, &msg.tags) else {
                    return true;
                };
                let target = message_target(msg);
                let option_ids: Vec<String> = answers
                    .into_iter()
                    .filter_map(|idx| def.options.get(idx as usize).map(|opt| opt.id.clone()))
                    .collect();
                let gid = gid.to_owned();
                let rt = self.runtime.clone();
                let ev = events.clone();
                self.tasks.spawn(async move {
                    if let Err(e) = rt.send_vote(&gid, &target, &option_ids, Some(&def)).await {
                        let _ = ev.send(Event::RoomError {
                            room,
                            message: format!("Couldn't submit vote: {e}"),
                        });
                    }
                });
            }
            Command::Voters {
                room,
                item,
                answer,
                after,
                limit,
            } => {
                let voters = self.list_poll_voters(&room, &item, answer);
                let _ = events.send(Event::Reactors {
                    room,
                    item,
                    key: answer.to_string(),
                    after,
                    limit,
                    result: Ok(voters),
                });
            }
            Command::Forward {
                room,
                item,
                target,
                note,
                ..
            } => {
                let (Some(src_gid), Some(src_eid), Some(dst_gid)) =
                    (parse_room(&room), parse_item(&item), parse_room(&target))
                else {
                    let _ = events.send(Event::Forwarded {
                        room: target,
                        result: Err(ForwardFailure::Forward(
                            "Forwarding only supports Staircase groups.".into(),
                        )),
                    });
                    return true;
                };
                let body = self
                    .runtime
                    .store_messages(src_gid)
                    .ok()
                    .and_then(|msgs| msgs.into_iter().find(|m| m.event_id == src_eid))
                    .map(|m| m.content)
                    .unwrap_or_default();
                let dst_gid = dst_gid.to_owned();
                let rt = self.runtime.clone();
                let ev = events.clone();
                self.tasks.spawn(async move {
                    let res = match rt.send_text(&dst_gid, &body, None).await {
                        Ok(_) => match note {
                            Some(n) if !n.trim().is_empty() => rt
                                .send_text(&dst_gid, &n, None)
                                .await
                                .map(|_| ())
                                .map_err(|e| ForwardFailure::Note(e.to_string())),
                            _ => Ok(()),
                        },
                        Err(e) => Err(ForwardFailure::Forward(e.to_string())),
                    };
                    let _ = ev.send(Event::Forwarded {
                        room: target,
                        result: res,
                    });
                });
            }
            Command::SaveAttachment {
                room,
                item,
                index,
                path,
            } => {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let Some((_, mref, Some(media_key))) = self.attachment_ref(&room, &item, index)
                else {
                    let _ = events.send(Event::Saved {
                        room,
                        name,
                        result: Err("That attachment is no longer available."),
                    });
                    return true;
                };
                let rt = self.runtime.clone();
                let done_tx = self.done_tx.clone();
                self.tasks.spawn(async move {
                    let result = match rt.download_media(&mref, &media_key).await {
                        Ok(bytes) => std::fs::write(&path, &bytes)
                            .map_err(|_| "Could not write the file to disk."),
                        Err(_) => Err("Could not download and decrypt this attachment."),
                    };
                    let _ = done_tx.send(Done::Saved { room, name, result });
                });
            }
            Command::CopyAttachment { room, item, index } => {
                let Some((_, mref, Some(media_key))) = self.attachment_ref(&room, &item, index)
                else {
                    let _ = events.send(Event::Copied(Err(
                        "That attachment is no longer available.",
                    )));
                    return true;
                };
                let rt = self.runtime.clone();
                let done_tx = self.done_tx.clone();
                self.tasks.spawn(async move {
                    let bytes = match rt.download_media(&mref, &media_key).await {
                        Ok(bytes) => Ok(bytes),
                        Err(_) => Err("Could not download and decrypt this image."),
                    };
                    let _ = done_tx.send(Done::Copied(bytes));
                });
            }
            Command::ViewImage { room, item, index } => {
                let Some((_, mref, Some(media_key))) = self.attachment_ref(&room, &item, index)
                else {
                    let _ = events.send(Event::Image {
                        room,
                        item,
                        index,
                        picture: Err("This image is no longer available."),
                    });
                    return true;
                };
                let rt = self.runtime.clone();
                let done_tx = self.done_tx.clone();
                self.tasks.spawn(async move {
                    let picture = match rt.download_media(&mref, &media_key).await {
                        Ok(bytes) => tokio::task::spawn_blocking(move || decode_view(&bytes))
                            .await
                            .ok()
                            .flatten()
                            .map(Arc::new)
                            .ok_or("Umbra can't show this image. Save it to open it elsewhere."),
                        Err(_) => Err("Umbra couldn't download and decrypt this image."),
                    };
                    let _ = done_tx.send(Done::ImageLoaded {
                        room,
                        item,
                        index,
                        picture,
                    });
                });
            }
            Command::PlayVideo {
                room,
                item,
                index,
                width,
                height,
                speakers,
            } => {
                self.play_video(room, item, index, (width, height), speakers, events);
            }
            Command::Video(VideoCommand::Stop) => {
                if self.video.take().is_some() {
                    let _ = events.send(Event::Video(None));
                }
            }
            Command::Video(command) => {
                if let Some(playback) = &mut self.video {
                    playback.command(command);
                    self.video_sound = (playback.video.volume, playback.video.muted);
                    let _ = events.send(Event::Video(Some(playback.video.clone())));
                }
            }
            Command::RetrySync => {
                let rt = self.runtime.clone();
                let done_tx = self.done_tx.clone();
                self.tasks.spawn(async move {
                    let results = rt.reconcile_all_coordinators().await;
                    if let Some((coord, Err(e))) = results.into_iter().find(|(_, r)| r.is_err()) {
                        let _ = done_tx.send(Done::OperationNotice(Some(format!(
                            "KeyPackage reconcile failed ({coord}): {e}"
                        ))));
                    }
                    let _ = rt.poll_inbox().await;
                    let _ = rt.catch_up_all_groups().await;
                    if rt.md_config().map(|c| c.enabled).unwrap_or(false)
                        && rt.sync_folders().await.unwrap_or(false)
                    {
                        let _ = done_tx.send(Done::RefreshSnapshot);
                    }
                });
            }
            Command::Logout => {
                self.tasks.abort_all();
                return false;
            }
            Command::Staircase(sc) => {
                self.handle_staircase_command(sc, events).await;
            }
            Command::Discord(crate::chat::DiscordCommand::Pictures(urls)) => {
                self.fetch_pictures(urls);
            }
            Command::Discord(crate::chat::DiscordCommand::Pins { room }) => {
                let pins = self.pinned_messages(&room);
                let _ = events.send(Event::Pins {
                    room,
                    result: Ok(pins),
                });
            }
            _ => {}
        }
        true
    }

    fn persist_folders(&mut self, folders: FolderDoc, events: &UnboundedSender<Event>) {
        if let Err(e) = self.runtime.save_folders(&folders) {
            let _ = events.send(Event::Error(format!("Couldn't save folders: {e}")));
            return;
        }
        self.publish_lists(events);
        self.publish_snapshot(events);
        if self.runtime.md_config().map(|c| c.enabled).unwrap_or(false) {
            let rt = self.runtime.clone();
            let done_tx = self.done_tx.clone();
            self.tasks.spawn(async move {
                if rt.sync_folders().await.unwrap_or(false) {
                    let _ = done_tx.send(Done::RefreshSnapshot);
                }
            });
        }
    }

    async fn handle_staircase_command(
        &mut self,
        sc: StaircaseCommand,
        events: &UnboundedSender<Event>,
    ) {
        let rt = self.runtime.clone();
        let done_tx = self.done_tx.clone();
        match sc {
            StaircaseCommand::CreateGroup {
                name,
                description,
                coordinator,
                voice,
            } => {
                let ev = events.clone();
                let icon = voice.then(|| "voice".to_owned());
                self.tasks.spawn(async move {
                    match rt
                        .create_group_with_icon(
                            coordinator.as_deref(),
                            &name,
                            &description,
                            vec![],
                            None,
                            icon,
                        )
                        .await
                    {
                        Ok(g) => {
                            let _ = ev.send(Event::ChannelSaved(Ok(Some(room_id(&g.gid)))));
                        }
                        Err(e) => {
                            let _ = ev.send(Event::ChannelSaved(Err(format!(
                                "Couldn't create group: {e}"
                            ))));
                        }
                    }
                });
            }
            StaircaseCommand::StartDm {
                target,
                coordinator,
            } => {
                let ev = events.clone();
                self.tasks.spawn(async move {
                    let res = rt
                        .create_dm(&target, coordinator.as_deref())
                        .await
                        .map(|g| room_id(&g.gid))
                        .map_err(|e| format!("Couldn't start DM: {e}"));
                    let _ = ev.send(Event::DmStarted(res));
                });
            }
            StaircaseCommand::InviteMembers { room, targets } => {
                let Some(gid) = parse_room(&room).map(str::to_owned) else {
                    return;
                };
                let ev = events.clone();
                self.tasks.spawn(async move {
                    match rt.invite_members(&gid, &targets).await {
                        Ok(_) => {
                            let _ = ev.send(Event::GroupChanged(Ok(room)));
                        }
                        Err(e) => {
                            let _ = ev.send(Event::GroupChanged(Err(format!(
                                "Couldn't invite member(s): {e}"
                            ))));
                        }
                    }
                });
            }
            StaircaseCommand::ShareInviteLink { room, web_link } => {
                let Some(gid) = parse_room(&room).map(str::to_owned) else {
                    return;
                };
                let link = self
                    .runtime
                    .share_group_link(&gid, web_link)
                    .map_err(|e| format!("Couldn't create invite link: {e}"));
                let _ = done_tx.send(Done::InviteLink { room, link });
            }
            StaircaseCommand::JoinByLink { link } => {
                self.tasks.spawn(async move {
                    match rt.request_join_link(&link).await {
                        Ok(_) => {
                            let _ = rt.poll_inbox().await;
                        }
                        Err(e) => {
                            let _ = done_tx.send(Done::OperationNotice(Some(format!(
                                "Couldn't join group: {e}"
                            ))));
                        }
                    }
                });
            }
            StaircaseCommand::AcceptWelcome { kp_ref } => {
                let Ok(welcomes) = self.runtime.store_pending_welcomes() else {
                    return;
                };
                let Some(w) = welcomes.into_iter().find(|w| w.kp_ref == kp_ref) else {
                    return;
                };
                let ev = events.clone();
                self.tasks.spawn(async move {
                    match rt.accept_welcome(&w).await {
                        Ok(g) => {
                            let _ = ev.send(Event::DmStarted(Ok(room_id(&g.gid))));
                        }
                        Err(e) => {
                            let _ = done_tx.send(Done::OperationNotice(Some(format!(
                                "Couldn't accept invite: {e}"
                            ))));
                        }
                    }
                });
            }
            StaircaseCommand::DeclineWelcome { kp_ref } => {
                let Ok(welcomes) = self.runtime.store_pending_welcomes() else {
                    return;
                };
                let Some(w) = welcomes.into_iter().find(|w| w.kp_ref == kp_ref) else {
                    return;
                };
                if let Err(e) = self.runtime.decline_welcome(&w) {
                    let _ = events.send(Event::Error(format!("Couldn't decline invite: {e}")));
                } else {
                    self.publish_snapshot(events);
                }
            }
            StaircaseCommand::ApproveJoinRequest { gid, requester_pk } => {
                let Ok(reqs) = self.runtime.store_pending_join_requests() else {
                    return;
                };
                let Some(req) = reqs
                    .into_iter()
                    .find(|r| r.gid == gid && r.requester_pk == requester_pk)
                else {
                    return;
                };
                self.tasks.spawn(async move {
                    if let Err(e) = rt.approve_join_request(&req).await {
                        let _ = done_tx.send(Done::OperationNotice(Some(format!(
                            "Couldn't approve join request: {e}"
                        ))));
                    }
                });
            }
            StaircaseCommand::DeclineJoinRequest { gid, requester_pk } => {
                let Ok(reqs) = self.runtime.store_pending_join_requests() else {
                    return;
                };
                let Some(req) = reqs
                    .into_iter()
                    .find(|r| r.gid == gid && r.requester_pk == requester_pk)
                else {
                    return;
                };
                if let Err(e) = self.runtime.decline_join_request(&req) {
                    let _ = events.send(Event::Error(format!(
                        "Couldn't decline join request: {e}"
                    )));
                } else {
                    self.publish_snapshot(events);
                }
            }
            StaircaseCommand::PollInbox => {
                self.tasks.spawn(async move {
                    if let Err(e) = rt.poll_inbox().await {
                        let _ = done_tx.send(Done::OperationNotice(Some(format!(
                            "Inbox refresh failed: {e}"
                        ))));
                    }
                    let _ = rt.catch_up_all_groups().await;
                });
            }
            StaircaseCommand::DismissAnsweredJoinRequests => {
                if let Err(e) = self.runtime.dismiss_answered_join_requests() {
                    let _ = events.send(Event::Error(format!(
                        "Couldn't dismiss answered join requests: {e}"
                    )));
                } else {
                    self.publish_snapshot(events);
                }
            }
            StaircaseCommand::Pins { room } => {
                let pins = self.pinned_messages(&room);
                let _ = done_tx.send(Done::PinsLoaded {
                    room,
                    result: Ok(pins),
                });
            }
            StaircaseCommand::AddCoordinator {
                pubkey,
                label,
                relays,
                is_default,
            } => {
                let lbl = label.trim().to_owned();
                self.tasks.spawn(async move {
                    let lbl_opt = (!lbl.is_empty()).then_some(lbl.as_str());
                    let pinned = !relays.is_empty();
                    match rt
                        .add_coordinator_with_discovery(
                            &pubkey,
                            lbl_opt,
                            relays,
                            pinned,
                            is_default,
                        )
                        .await
                    {
                        Ok(rec) => {
                            let _ = rt.reconcile_key_packages(&rec.pubkey).await;
                            let rt_loop = rt.clone();
                            let pk_loop = rec.pubkey.clone();
                            tokio::spawn(async move {
                                let _ = rt_loop.start_stream_loop(pk_loop).await;
                            });
                            let _ = done_tx.send(Done::RefreshSnapshot);
                        }
                        Err(e) => {
                            let _ = done_tx.send(Done::OperationNotice(Some(format!(
                                "Couldn't add coordinator: {e}"
                            ))));
                        }
                    }
                });
            }
            StaircaseCommand::RemoveCoordinator { pubkey } => {
                if let Err(e) = self.runtime.remove_coordinator(&pubkey).await {
                    let _ = events.send(Event::Error(format!("Couldn't remove coordinator: {e}")));
                } else {
                    self.publish_lists(events);
                    self.publish_snapshot(events);
                }
            }
            StaircaseCommand::SetDefaultCoordinator { pubkey } => {
                self.tasks.spawn(async move {
                    if let Err(e) = rt.set_default_coordinator(&pubkey).await {
                        let _ = done_tx.send(Done::OperationNotice(Some(format!(
                            "Couldn't set default coordinator: {e}"
                        ))));
                    } else {
                        let _ = done_tx.send(Done::RefreshSnapshot);
                    }
                });
            }
            StaircaseCommand::UpdateCoordinatorRelays {
                pubkey,
                relays,
                pinned,
            } => {
                self.tasks.spawn(async move {
                    if let Err(e) = rt.update_coordinator_relays(&pubkey, relays, pinned).await {
                        let _ = done_tx.send(Done::OperationNotice(Some(format!(
                            "Couldn't update coordinator relays: {e}"
                        ))));
                    } else {
                        let _ = done_tx.send(Done::RefreshSnapshot);
                    }
                });
            }
            StaircaseCommand::RediscoverCoordinatorRelays { pubkey } => {
                self.tasks.spawn(async move {
                    if let Err(e) = rt.rediscover_coordinator_relays(&pubkey).await {
                        let _ = done_tx.send(Done::OperationNotice(Some(format!(
                            "Couldn't discover coordinator relays: {e}"
                        ))));
                    } else {
                        let _ = done_tx.send(Done::RefreshSnapshot);
                    }
                });
            }
            StaircaseCommand::ReconcileCoordinator { pubkey } => {
                self.tasks.spawn(async move {
                    if let Err(e) = rt.reconcile_key_packages(&pubkey).await {
                        let _ = done_tx.send(Done::OperationNotice(Some(format!(
                            "Couldn't reconcile KeyPackages: {e}"
                        ))));
                    } else {
                        let _ = done_tx.send(Done::RefreshSnapshot);
                    }
                });
            }
            StaircaseCommand::SaveRelaySettings {
                discovery_relays,
                search_relays,
                blossom_servers,
            } => {
                if let Err(e) = self.runtime.set_relay_settings(
                    &discovery_relays,
                    &search_relays,
                    &blossom_servers,
                ) {
                    let _ = events.send(Event::Error(format!(
                        "Couldn't save relay & media settings: {e}"
                    )));
                } else {
                    self.publish_snapshot(events);
                }
            }
            StaircaseCommand::SaveCallServers { servers, active } => {
                let res = self.runtime.set_call_settings(&servers, &active);
                if let Err(e) = res {
                    let _ = events.send(Event::Error(format!("Couldn't save call servers: {e}")));
                }
                self.publish_snapshot(events);
            }
            StaircaseCommand::ResetRelaySettings => {
                if let Err(e) = self.runtime.reset_relay_settings() {
                    let _ = events.send(Event::Error(format!(
                        "Couldn't reset relay & media settings: {e}"
                    )));
                } else {
                    self.publish_snapshot(events);
                }
            }
            StaircaseCommand::UpdateGroupMetadata {
                room,
                name,
                description,
            } => {
                let Some(gid) = parse_room(&room).map(str::to_owned) else {
                    return;
                };
                let ev = events.clone();
                self.tasks.spawn(async move {
                    match rt
                        .update_group_metadata(&gid, name.as_deref(), description.as_deref())
                        .await
                    {
                        Ok(_) => {
                            let _ = ev.send(Event::ChannelSaved(Ok(None)));
                        }
                        Err(e) => {
                            let _ = ev.send(Event::ChannelSaved(Err(format!(
                                "Couldn't update group: {e}"
                            ))));
                        }
                    }
                });
            }
            StaircaseCommand::RemoveMember { room, member } => {
                let Some(gid) = parse_room(&room).map(str::to_owned) else {
                    return;
                };
                let ev = events.clone();
                self.tasks.spawn(async move {
                    let res = rt
                        .remove_member(&gid, &member)
                        .await
                        .map(|_| ())
                        .map_err(|e| format!("Couldn't remove member: {e}"));
                    let _ = ev.send(Event::PersonSaved(res));
                });
            }
            StaircaseCommand::LeaveGroup { room } => {
                let Some(gid) = parse_room(&room).map(str::to_owned) else {
                    return;
                };
                let ev = events.clone();
                self.tasks.spawn(async move {
                    let res = rt
                        .leave_group(&gid)
                        .await
                        .map_err(|e| format!("Couldn't leave group: {e}"));
                    let _ = ev.send(Event::Left {
                        place: room,
                        result: res,
                    });
                });
            }
            StaircaseCommand::MuteChannel { room, muted } => {
                let Some(gid) = parse_room(&room).map(str::to_owned) else {
                    return;
                };
                match self.runtime.store_folders() {
                    Ok(folders) => {
                        let stamp = (crate::clock::now_ms() / 1000) as i64;
                        let pubkey = self.runtime.pubkey_hex();
                        let by = pubkey.get(..8).unwrap_or(&pubkey);
                        let until = if muted { MUTE_FOREVER } else { MUTE_NONE };
                        self.persist_folders(folders.mute_chat(&gid, until, stamp, by), events);
                    }
                    Err(e) => {
                        let _ = events.send(Event::Error(format!(
                            "Couldn't load folder settings: {e}"
                        )));
                    }
                }
            }
            StaircaseCommand::SaveFolders { folders } => {
                self.persist_folders(folders, events);
            }
            StaircaseCommand::EnableMultiDevice => {
                self.tasks.spawn(async move {
                    match rt.enable_multi_device().await {
                        Ok(uri) => {
                            let _ = done_tx.send(Done::PairingReady(SecretString::new(uri)));
                            let _ = rt.sync_multi_device_all().await;
                            let _ = done_tx.send(Done::RefreshSnapshot);
                        }
                        Err(e) => {
                            let _ = done_tx.send(Done::OperationNotice(Some(format!(
                                "Couldn't enable linked device sync: {e}"
                            ))));
                        }
                    }
                });
            }
            StaircaseCommand::PairMultiDevice { connection_string } => {
                self.tasks.spawn(async move {
                    match rt.pair_multi_device(&connection_string).await {
                        Ok(()) => {
                            let _ = rt.sync_multi_device_all().await;
                            let _ = done_tx.send(Done::RefreshSnapshot);
                        }
                        Err(e) => {
                            let _ = done_tx.send(Done::OperationNotice(Some(format!(
                                "Couldn't pair linked device sync: {e}"
                            ))));
                        }
                    }
                });
            }
            StaircaseCommand::DisableMultiDevice => {
                if let Err(e) = self.runtime.disable_multi_device() {
                    let _ = events.send(Event::Error(format!(
                        "Couldn't disable linked device sync: {e}"
                    )));
                } else {
                    let _ = events.send(Event::PairingUri(None));
                    self.publish_snapshot(events);
                }
            }
            StaircaseCommand::RevealPairingUri { reveal } => {
                let uri = if reveal {
                    self.runtime
                        .md_config()
                        .ok()
                        .filter(|cfg| cfg.enabled)
                        .and_then(|cfg| cfg.connection_string)
                        .map(SecretString::new)
                } else {
                    None
                };
                let _ = events.send(Event::PairingUri(uri));
            }
            StaircaseCommand::SyncFoldersNow => {
                self.tasks.spawn(async move {
                    let _ = rt.sync_multi_device_all().await;
                    let _ = done_tx.send(Done::RefreshSnapshot);
                });
            }
            StaircaseCommand::SaveProfile {
                display_name,
                name,
                about,
                picture,
                nip05,
            } => {
                let details = ProfileDetails {
                    display_name: Some(display_name).filter(|s| !s.is_empty()),
                    name: Some(name).filter(|s| !s.is_empty()),
                    about: Some(about).filter(|s| !s.is_empty()),
                    picture: picture.filter(|s| !s.is_empty()),
                    nip05: nip05.filter(|s| !s.is_empty()),
                    ..Default::default()
                };
                let ev = events.clone();
                self.tasks.spawn(async move {
                    let res = rt
                        .publish_profile(&details)
                        .await
                        .map_err(|e| format!("Couldn't save profile: {e}"));
                    let _ = ev.send(Event::ProfileSaved {
                        server: None,
                        result: res,
                    });
                });
            }
            StaircaseCommand::RevealSecretKey { reveal } => {
                let key = if reveal { self.runtime.nsec() } else { None };
                let _ = events.send(Event::SecretKey(key));
            }
            StaircaseCommand::ExportBackup {
                passphrase,
                include_messages,
                path,
            } => {
                let pass = passphrase.filter(|p| !p.trim().is_empty());
                let res = self
                    .runtime
                    .export_backup_json(
                        pass.as_deref(),
                        include_messages,
                        env!("CARGO_PKG_VERSION"),
                    )
                    .map(SecretString::new)
                    .map_err(|e| format!("Couldn't export backup: {e}"));
                let _ = self.done_tx.send(Done::BackupExported { json: res, path });
            }
            StaircaseCommand::ImportBackup {
                backup_json,
                passphrase,
            } => {
                let pass = passphrase.filter(|p| !p.trim().is_empty());
                let result = self
                    .runtime
                    .merge_backup_json(&backup_json, pass.as_deref())
                    .map_err(|e| format!("Couldn't import backup: {e}"));
                if result.is_ok() {
                    self.publish_snapshot(events);
                }
                let _ = self.done_tx.send(Done::BackupImported { result });
            }
            StaircaseCommand::FetchPictures { urls } => {
                self.fetch_pictures(urls);
            }
            StaircaseCommand::AddCustomEmoji { shortcode, url } => {
                let sc = sanitize_shortcode(&shortcode);
                let trimmed_url = url.trim().to_owned();
                if !trimmed_url.is_empty() {
                    self.register_custom_emoji_shortcode(&sc, &trimmed_url);
                    self.queue_emoji_url_fetch(&sc, &trimmed_url);
                    self.publish_snapshot(events);
                }
            }
            StaircaseCommand::AddUserGif {
                shortcode,
                title,
                url,
            } => {
                let sc = sanitize_shortcode(&shortcode);
                let trimmed_url = url.trim().to_owned();
                if !trimmed_url.is_empty() {
                    if !self.user_gifs.iter().any(|g| g.url == trimmed_url) {
                        self.user_gifs.insert(
                            0,
                            UserGif {
                                shortcode: sc.clone(),
                                title: if title.trim().is_empty() {
                                    sc.clone()
                                } else {
                                    title.trim().to_owned()
                                },
                                url: trimmed_url.clone(),
                            },
                        );
                    }
                    self.register_custom_emoji_shortcode(&sc, &trimmed_url);
                    self.queue_emoji_url_fetch(&sc, &trimmed_url);
                    self.publish_snapshot(events);
                }
            }
            StaircaseCommand::SendInlineGif {
                room,
                shortcode,
                url,
                shrink_inline,
            } => {
                let Some(gid) = parse_room(&room).map(str::to_owned) else {
                    return;
                };
                let sc = sanitize_shortcode(&shortcode);
                let emoji_bytes_cache = self.custom_emoji_bytes.clone();
                let ev = events.clone();
                self.tasks.spawn(async move {
                    let cached = emoji_bytes_cache
                        .lock()
                        .ok()
                        .and_then(|g| g.get(&sc).cloned());
                    let resolved = match cached {
                        Some(pair) => Some(pair),
                        None => {
                            if (url.starts_with("http://") || url.starts_with("https://"))
                                && let Ok(bytes) = rt.blossom_client().fetch(&url).await
                            {
                                Some(("image/gif".to_owned(), bytes))
                            } else if let Ok(bytes) = std::fs::read(&url) {
                                Some(("image/gif".to_owned(), bytes))
                            } else {
                                None
                            }
                        }
                    };
                    let Some((mime, bytes)) = resolved else {
                        let _ = ev.send(Event::RoomError {
                            room,
                            message: "Couldn't load GIF media.".into(),
                        });
                        return;
                    };
                    let filename = format!("{sc}.gif");
                    let res = if shrink_inline {
                        match rt
                            .prepare_emoji_media_tag(&gid, &sc, &filename, &mime, &bytes)
                            .await
                        {
                            Ok(tag) => {
                                let mut extra = vec![tag];
                                if url.starts_with("http://") || url.starts_with("https://") {
                                    extra.push(Nip30::build_tag(&sc, &url));
                                }
                                rt.send_text_with_extra_tags(
                                    &gid,
                                    &format!(":{sc}:"),
                                    None,
                                    extra,
                                )
                                .await
                                .map(|_| ())
                            }
                            Err(e) => Err(e),
                        }
                    } else {
                        rt.send_media(&gid, &filename, &mime, &bytes, "", None, None)
                            .await
                            .map(|_| ())
                    };
                    if let Err(e) = res {
                        let _ = ev.send(Event::RoomError {
                            room,
                            message: format!("Couldn't send GIF: {e}"),
                        });
                    }
                });
            }
            StaircaseCommand::SendChessNip64 {
                room,
                pgn,
                alt,
                game_id,
                wire_json,
            } => {
                let Some(gid) = parse_room(&room).map(str::to_owned) else {
                    return;
                };
                let mut tags = Vec::with_capacity(3);
                if !alt.trim().is_empty() {
                    tags.push(vec!["alt".to_owned(), alt]);
                }
                if !game_id.trim().is_empty() {
                    tags.push(vec!["d".to_owned(), game_id]);
                }
                if let Some(wj) = wire_json.filter(|s| !s.is_empty()) {
                    tags.push(vec!["umbra-chess".to_owned(), wj]);
                }
                let ev = events.clone();
                self.tasks.spawn(async move {
                    if let Err(e) = rt.send_envelope(&gid, KIND_CHESS, &pgn, tags).await {
                        let _ = ev.send(Event::RoomError {
                            room,
                            message: format!("Couldn't send NIP-64 chess move: {e}"),
                        });
                    }
                });
            }
        }
    }

    fn fetch_missing_group_profiles(&mut self) {
        let profiles = self.profile_map();
        let own_pk = self.runtime.pubkey_hex();
        let groups = self.runtime.store_snapshot_groups().unwrap_or_default();
        let mut missing = Vec::new();
        for g in groups {
            for pk in group_member_pubkeys(&g) {
                let low = pk.to_ascii_lowercase();
                if !low.eq_ignore_ascii_case(&own_pk)
                    && !profiles.contains_key(&low)
                    && !profiles.contains_key(&pk)
                    && self.profile_inflight.insert(low.clone())
                {
                    missing.push(low);
                }
            }
        }
        if let Some((author_pk, _)) = parse_user_target(UMBRA_AUTHOR_NPUB) {
            let low = author_pk.to_ascii_lowercase();
            if let Some(rec) = profiles.get(&low).or_else(|| profiles.get(&author_pk)) {
                if let Some(ref pic) = rec.details.picture
                    && !pic.is_empty()
                {
                    self.fetch_pictures(vec![pic.clone()]);
                }
            } else if self.profile_inflight.insert(low.clone()) {
                missing.push(low);
            }
        }
        if !missing.is_empty() {
            let rt = self.runtime.clone();
            self.tasks.spawn(async move {
                let _ = rt.fetch_profiles(&missing).await;
            });
        }
    }

    fn fetch_pictures(&mut self, urls: Vec<String>) {
        for url in urls {
            if !url.starts_with("http://") && !url.starts_with("https://") {
                continue;
            }
            if !self.avatar_inflight.insert(url.clone()) {
                continue;
            }
            let rt = self.runtime.clone();
            let done_tx = self.done_tx.clone();
            self.tasks.spawn(async move {
                let picture = match rt.blossom_client().fetch(&url).await {
                    Ok(bytes) if bytes.len() <= PREVIEW_MAX_BYTES => {
                        tokio::task::spawn_blocking(move || decode_preview(&bytes))
                            .await
                            .ok()
                            .flatten()
                            .map(Arc::new)
                    }
                    _ => None,
                };
                let _ = done_tx.send(Done::PictureFetched { url, picture });
            });
        }
    }

    fn profile_map(&self) -> HashMap<String, ProfileRecord> {
        self.runtime.store_profiles().unwrap_or_default()
    }

    fn find_message_target(&self, gid: &str, eid: &str) -> Option<MessageTarget> {
        let msgs = self.runtime.store_messages(gid).ok()?;
        let msg = msgs.into_iter().find(|m| m.event_id == eid)?;
        Some(message_target(&msg))
    }

    fn default_blossom_base(&self) -> Option<String> {
        self.runtime
            .store_blossom_servers()
            .ok()
            .and_then(|v| v.into_iter().next())
            .or_else(|| {
                instance::active()
                    .blossom_servers
                    .first()
                    .map(|s| (*s).to_owned())
            })
    }

    fn snapshot(&self) -> StaircaseSnapshot {
        let profiles = self.profile_map();
        let pk = self.runtime.pubkey_hex();
        let own_profile = profiles.get(&pk);
        let groups = self.runtime.store_snapshot_groups().unwrap_or_default();
        let group_names: HashMap<String, String> = groups
            .iter()
            .map(|g| {
                let name = g
                    .metadata
                    .as_ref()
                    .map(|m| m.name.clone())
                    .unwrap_or_default();
                (g.gid.clone(), name)
            })
            .collect();
        let admin_rooms: HashSet<String> = groups
            .iter()
            .filter(|g| g.metadata.as_ref().is_none_or(|m| m.is_admin(&pk)))
            .map(|g| room_id(&g.gid))
            .collect();
        let room_descriptions: HashMap<String, String> = groups
            .iter()
            .map(|g| {
                let desc = g
                    .metadata
                    .as_ref()
                    .and_then(|m| m.description.clone())
                    .unwrap_or_default();
                (room_id(&g.gid), desc)
            })
            .collect();

        let mut contacts: Vec<Contact> = profiles
            .values()
            .filter(|p| !p.pubkey.eq_ignore_ascii_case(&pk))
            .map(|p| {
                let npub = encode_npub(&p.pubkey).unwrap_or_else(|| p.pubkey.clone());
                let name = display_author(&p.pubkey, &profiles);
                Contact {
                    name,
                    detail: npub,
                    id: p.pubkey.clone(),
                    avatar: p.details.picture.clone().filter(|s| !s.is_empty()),
                    discord: false,
                }
            })
            .collect();
        contacts.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.detail.cmp(&b.detail))
        });

        let coordinators = self
            .runtime
            .store_coordinators()
            .unwrap_or_default()
            .into_iter()
            .map(|c| coordinator_summary(&c))
            .collect();

        let welcomes = self
            .runtime
            .store_pending_welcomes()
            .unwrap_or_default()
            .into_iter()
            .map(|w| welcome_summary(&w, &profiles))
            .collect();

        let join_requests = self
            .runtime
            .store_pending_join_requests()
            .unwrap_or_default()
            .into_iter()
            .map(|r| join_request_summary(&r, &group_names, &profiles))
            .collect();

        let mut active_calls: HashMap<String, CallAnnouncement> = HashMap::new();
        for g in &groups {
            if let Ok(msgs) = self.runtime.store_messages(&g.gid) {
                for m in msgs.iter().rev() {
                    if m.kind == KIND_CALL
                        && let Some(ann) = CallAnnouncement::decode(m.kind, &m.tags)
                    {
                        if ann.status == CallStatus::Live {
                            active_calls.insert(room_id(&g.gid), ann);
                        }
                        break;
                    }
                }
            }
        }

        let md_cfg = self.runtime.md_config().unwrap_or_default();

        StaircaseSnapshot {
            pubkey_hex: pk,
            npub: self.runtime.npub(),
            is_remote_signer: self.runtime.is_remote_signer(),
            nip46_relays: self.runtime.nip46_relays(),
            default_group_link: instance::active().welcome_group_link.to_string(),
            coordinators,
            discovery_relays: self.runtime.store_discovery_relays().unwrap_or_default(),
            search_relays: self.runtime.store_search_relays().unwrap_or_default(),
            blossom_servers: self.runtime.store_blossom_servers().unwrap_or_default(),
            call_servers: self.runtime.store_call_servers().unwrap_or_default(),
            call_service_active: self
                .runtime
                .store_call_service_active()
                .unwrap_or_else(|_| instance::active().call_service.to_owned()),
            admin_rooms,
            room_descriptions,
            contacts,
            welcomes,
            join_requests,
            answered_join_requests: self
                .runtime
                .answered_join_requests_count()
                .unwrap_or(0),
            group_links: self.group_links.clone(),
            folders: self.runtime.store_folders().unwrap_or_default(),
            multi_device_enabled: md_cfg.enabled,
            multi_device_last_synced: md_cfg.last_synced_at,
            own_name: own_profile
                .and_then(|p| p.details.name.clone())
                .unwrap_or_default(),
            own_display_name: own_profile
                .and_then(|p| p.details.display_name.clone())
                .unwrap_or_default(),
            own_about: own_profile
                .and_then(|p| p.details.about.clone())
                .unwrap_or_default(),
            own_picture: own_profile.and_then(|p| p.details.picture.clone()),
            own_nip05: own_profile.and_then(|p| p.details.nip05.clone()),
            emoji_packs: self.emoji_packs.clone(),
            user_gifs: self.user_gifs.clone(),
            custom_emoji_pictures: self.custom_emoji_pictures.clone(),
            active_calls,
        }
    }

    fn publish_snapshot(&self, events: &UnboundedSender<Event>) {
        let _ = events.send(Event::Staircase(self.snapshot()));
    }

    fn room_index(&self) -> RoomIndex {
        let groups = self.runtime.store_snapshot_groups().unwrap_or_default();
        let profiles = self.profile_map();
        let folders = self.runtime.store_folders().unwrap_or_default();
        let now_secs = (crate::clock::now_ms() / 1000) as i64;
        let live_folders: HashMap<&str, ServerFolder> = folders
            .live_folders()
            .into_iter()
            .map(|folder| {
                let sf = ServerFolder {
                    id: format!("{FOLDER_PREFIX}{}", folder.id),
                    name: Some(folder.name.value.clone()).filter(|n| !n.is_empty()),
                    color: None,
                };
                (folder.id.as_str(), sf)
            })
            .collect();

        let mut folder_by_group: HashMap<String, ServerFolder> = HashMap::new();
        let mut muted_groups: HashSet<String> = HashSet::new();
        for entry in &folders.chats {
            if let Some(fid) = entry.folder_id.value.as_deref()
                && let Some(sf) = live_folders.get(fid)
            {
                folder_by_group.insert(entry.gid.clone(), sf.clone());
            }
            if folders.mute_of(&entry.gid, now_secs) > MUTE_NONE {
                muted_groups.insert(entry.gid.clone());
            }
        }

        let mut rooms = Vec::new();
        let mut coord_channels: HashMap<String, Vec<(String, String, String)>> = HashMap::new();

        for g in groups {
            let rid = room_id(&g.gid);
            let meta_name = g
                .metadata
                .as_ref()
                .map(|m| m.name.trim().to_owned())
                .filter(|n| !n.is_empty());
            // Strict 2-member DM rule: any active group with exclusively 2 members
            // is a DM named after the peer's username/display name, even if the MLS
            // group metadata carries an autogenerated name like "Group 32f32g".
            let direct = g.member_count == 2 && g.other_member.is_some();
            let other_pk = if direct {
                g.other_member.clone()
            } else {
                None
            };
            let peer_profile = other_pk.as_deref().and_then(|pk| profiles.get(pk));
            let name = if direct {
                other_pk
                    .as_deref()
                    .map(|pk| display_author(pk, &profiles))
                    .unwrap_or_else(|| "Direct Message".to_owned())
            } else {
                meta_name.unwrap_or_else(|| "Unnamed Group".to_owned())
            };
            let avatar = peer_profile
                .and_then(|p| p.details.picture.clone())
                .filter(|s| !s.is_empty());
            let (category, category_id) = if direct {
                (String::new(), None)
            } else if let Some(sf) = folder_by_group.get(&g.gid) {
                (
                    sf.name.clone().unwrap_or_default(),
                    Some(Arc::from(sf.id.as_str())),
                )
            } else {
                (String::new(), None)
            };

            let is_voice_channel = !direct
                && g.metadata
                    .as_ref()
                    .and_then(|m| m.icon.as_deref())
                    .is_some_and(|ic| {
                        ic.eq_ignore_ascii_case("voice")
                            || ic.eq_ignore_ascii_case("call")
                            || ic == "🔊"
                    });
            let mut voice_started: Option<u64> = None;
            if let Ok(msgs) = self.runtime.store_messages(&g.gid) {
                for m in msgs.iter().rev() {
                    if m.kind == KIND_CALL
                        && let Some(ann) = CallAnnouncement::decode(m.kind, &m.tags)
                    {
                        if ann.status == CallStatus::Live {
                            voice_started = Some(m.created_at.max(0) as u64);
                        }
                        break;
                    }
                }
            }

            let muted = muted_groups.contains(&g.gid);
            rooms.push(ChatRoom {
                id: rid.clone(),
                network: Network::Staircase,
                capabilities: Network::Staircase.capabilities(),
                name: name.clone(),
                direct,
                voice: is_voice_channel,
                encrypted: true,
                members: g.member_count as u64,
                unread: u64::from(g.unread_count),
                mentions: u64::from(g.mention_count),
                muted,
                last_read: None,
                locked: false,
                join_locked: false,
                read_only: false,
                reacts: Reacts::Any,
                slowed: false,
                timed_out_until: None,
                category: category.clone(),
                category_id,
                request: false,
                person: other_pk,
                people: vec![],
                ringing: vec![],
                incoming: false,
                avatar,
                decoration: None,
                nameplate: None,
                style: None,
                upload_limit: DEFAULT_UPLOAD_LIMIT,
                presence: None,
                activity: None,
                activities: Default::default(),
                parent: None,
                forum: false,
                mark: Default::default(),
                unlisted: false,
                tag: None,
                official: false,
                empty: false,
                preview: None,
                voice_started,
            });

            if !direct {
                let coord_pk = g.coordinator_pubkey.trim().to_ascii_lowercase();
                if !coord_pk.is_empty() {
                    coord_channels
                        .entry(coord_pk)
                        .or_default()
                        .push((category, name, rid));
                }
            }
        }

        let mut servers = Vec::new();
        let mut seen_coords = HashSet::new();
        for c in self.runtime.store_coordinators().unwrap_or_default() {
            let coord_pk = c.pubkey.trim().to_ascii_lowercase();
            seen_coords.insert(coord_pk.clone());
            let mut chans = coord_channels.remove(&coord_pk).unwrap_or_default();
            chans.sort_by(|a, b| {
                a.0.is_empty()
                    .cmp(&b.0.is_empty())
                    .then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase()))
                    .then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase()))
                    .then_with(|| a.2.cmp(&b.2))
            });
            let npub = encode_npub(&coord_pk).unwrap_or_else(|| coord_pk.clone());
            let name = if !c.label.trim().is_empty() {
                c.label.trim().to_owned()
            } else {
                short_npub(&npub)
            };
            servers.push(ChatServer {
                id: server_id(&coord_pk),
                name,
                channels: chans.into_iter().map(|(_, _, id)| id).collect(),
                discord: false,
                muted: false,
                unavailable: false,
                icon: None,
                tag: None,
                folder: None,
                hide_muted: false,
                community: false,
                pinned: vec![],
                banner: None,
                verified: false,
                boosts: None,
                events: vec![],
            });
        }

        let mut leftover: Vec<_> = coord_channels.into_iter().collect();
        leftover.sort_by(|a, b| a.0.cmp(&b.0));
        for (coord_pk, mut chans) in leftover {
            if seen_coords.contains(&coord_pk) {
                continue;
            }
            chans.sort_by(|a, b| {
                a.0.is_empty()
                    .cmp(&b.0.is_empty())
                    .then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase()))
                    .then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase()))
                    .then_with(|| a.2.cmp(&b.2))
            });
            let npub = encode_npub(&coord_pk).unwrap_or_else(|| coord_pk.clone());
            servers.push(ChatServer {
                id: server_id(&coord_pk),
                name: short_npub(&npub),
                channels: chans.into_iter().map(|(_, _, id)| id).collect(),
                discord: false,
                muted: false,
                unavailable: false,
                icon: None,
                tag: None,
                folder: None,
                hide_muted: false,
                community: false,
                pinned: vec![],
                banner: None,
                verified: false,
                boosts: None,
                events: vec![],
            });
        }

        rooms.sort_by(|a, b| {
            b.direct
                .cmp(&a.direct)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        RoomIndex { rooms, servers }
    }

    fn publish_lists(&self, events: &UnboundedSender<Event>) {
        let _ = events.send(Event::Rooms(self.room_index()));
    }

    fn publish_room(&mut self, room: &str, events: &UnboundedSender<Event>) {
        self.publish_members(room, events);
        self.publish_timeline(room, events);
    }

    fn publish_members(&self, room: &str, events: &UnboundedSender<Event>) {
        let Some(gid) = parse_room(room) else {
            return;
        };
        let Ok(Some(group)) = self.runtime.store_group(gid) else {
            return;
        };
        let profiles = self.profile_map();
        let member_pks = group_member_pubkeys(&group);
        let mut members: Vec<ChatMember> = member_pks
            .into_iter()
            .map(|pk| {
                let npub = encode_npub(&pk).unwrap_or_else(|| pk.clone());
                let name = display_author(&pk, &profiles);
                let prof = profiles.get(&pk);
                let avatar = prof
                    .and_then(|p| p.details.picture.clone())
                    .filter(|s| !s.is_empty());
                let username = match prof {
                    Some(p) => {
                        let handle = p.details.name.as_deref().filter(|s| !s.is_empty());
                        let nip05 = p.details.nip05.as_deref().filter(|s| !s.is_empty());
                        match (handle, nip05) {
                            (Some(h), Some(n)) => Some(format!("{h} · {n} · {npub}")),
                            (Some(h), None) => Some(format!("{h} · {npub}")),
                            (None, Some(n)) => Some(format!("{n} · {npub}")),
                            (None, None) => Some(npub),
                        }
                    }
                    None => Some(npub),
                };
                let is_admin = group
                    .metadata
                    .as_ref()
                    .is_some_and(|m| m.is_admin(&pk));
                ChatMember {
                    bot: false,
                    id: pk,
                    name,
                    username,
                    role: if is_admin { Role::Admin } else { Role::Member },
                    avatar,
                    decoration: None,
                    nameplate: None,
                    style: None,
                    group: None,
                    group_icon: None,
                    role_icon: None,
                    presence: None,
                    color: None,
                    activity: None,
                    activities: Default::default(),
                    roles: Arc::default(),
                    timed_out_until: None,
                    tag: None,
                    boosting_since: None,
                }
            })
            .collect();
        sort_members(&mut members);
        let _ = events.send(Event::Members {
            room: room.to_owned(),
            members: Ok(members),
        });
    }

    fn publish_timeline(&mut self, room: &str, events: &UnboundedSender<Event>) {
        let messages = self.build_timeline(room).into_iter().map(Arc::new).collect();
        let _ = events.send(Event::Timeline {
            room: room.to_owned(),
            messages,
        });
    }

    fn build_timeline(&mut self, room: &str) -> Vec<ChatMessage> {
        let Some(gid) = parse_room(room).map(str::to_owned) else {
            return vec![];
        };
        let Ok(Some(group)) = self.runtime.store_group(&gid) else {
            return vec![];
        };
        let stored = self.runtime.store_messages(&gid).unwrap_or_default();
        let profiles = self.profile_map();
        let own_pk = self.runtime.pubkey_hex();
        let is_admin = group
            .metadata
            .as_ref()
            .is_none_or(|m| m.is_admin(&own_pk));

        let msg_refs: Vec<MsgRef<'_>> = stored.iter().map(MsgRef).collect();
        let annotations = AnnotationIndex::build(&msg_refs);
        let now_secs = (crate::clock::now_ms() / 1000) as i64;
        let tallies = polls::build_tallies(&msg_refs, &own_pk, now_secs);
        let msg_by_id: HashMap<&str, &MessageRecord> =
            stored.iter().map(|m| (m.event_id.as_str(), m)).collect();
        let group_media_key = CordnGroup::restore_snapshot(&group.state_bytes)
            .ok()
            .and_then(|cg| cg.exporter_encrypted_media().ok())
            .map(|k| k.to_vec());
        let default_blossom = self.default_blossom_base();

        let mut timeline = Vec::new();
        let mut pending_previews: Vec<(String, MediaReference, Vec<u8>)> = Vec::new();

        for m in &stored {
            if m.kind == KIND_CALL {
                if let Some(ann) = CallAnnouncement::decode(m.kind, &m.tags) {
                    let own = m.sender.eq_ignore_ascii_case(&own_pk);
                    let author = display_author(&m.sender, &profiles);
                    let avatar = profiles
                        .get(&m.sender)
                        .and_then(|p| p.details.picture.clone())
                        .filter(|s| !s.is_empty());
                    let timestamp = m.created_at.max(0) as u64;
                    let text = match ann.status {
                        CallStatus::Live => "started a live voice & video call.".to_owned(),
                        CallStatus::Ended => "ended the voice & video call.".to_owned(),
                    };
                    timeline.push(ChatMessage {
                        id: item_id(&m.event_id),
                        item: item_id(&m.event_id),
                        sender: m.sender.clone(),
                        author,
                        avatar,
                        body: text.clone(),
                        time: crate::clock::time(timestamp),
                        timestamp,
                        own,
                        delivery: Delivery::Sent,
                        notice: Some(Notice {
                            kind: NoticeKind::Call,
                            text,
                        }),
                        ..Default::default()
                    });
                }
                continue;
            }
            let is_chat_kind = m.kind == kinds::KIND_TEXT
                || m.kind == kinds::KIND_THREAD_REPLY
                || m.kind == KIND_POLL
                || m.kind == KIND_CHESS;
            if !is_chat_kind {
                continue;
            }
            if annotations.is_deleted(&m.event_id) {
                continue;
            }

            let own = m.sender.eq_ignore_ascii_case(&own_pk);
            let author = display_author(&m.sender, &profiles);
            let avatar = profiles
                .get(&m.sender)
                .and_then(|p| p.details.picture.clone())
                .filter(|s| !s.is_empty());

            let is_edited = annotations.is_edited(&m.event_id);
            let body_raw = annotations
                .effective_content(&m.event_id, &m.content)
                .to_owned();

            let thread_ref = references::parse_thread(&m.tags);
            let reply = thread_ref.as_ref().and_then(|thr| {
                let target_id = thr.parent_id.as_str();
                let orig = msg_by_id.get(target_id)?;
                if annotations.is_deleted(target_id) {
                    return None;
                }
                let orig_author = if orig.sender.eq_ignore_ascii_case(&own_pk) {
                    "You".to_owned()
                } else {
                    display_author(&orig.sender, &profiles)
                };
                let orig_avatar = profiles
                    .get(&orig.sender)
                    .and_then(|p| p.details.picture.clone())
                    .filter(|s| !s.is_empty());
                let orig_body = annotations.effective_content(target_id, &orig.content);
                Some(Reply {
                    author: orig_author,
                    avatar: orig_avatar,
                    body: plain_snippet(orig_body),
                    item: Some(item_id(target_id)),
                    color: None,
                })
            });
            let replies_to_me = thread_ref
                .as_ref()
                .and_then(|thr| msg_by_id.get(thr.parent_id.as_str()))
                .is_some_and(|orig| orig.sender.eq_ignore_ascii_case(&own_pk));

            let parsed_mentions = references::parse_mentions(&m.tags, &m.content);
            let mentions_me = parsed_mentions
                .iter()
                .any(|p| p.eq_ignore_ascii_case(&own_pk));

            let reactions: Vec<Reaction> = annotations
                .reactions
                .get(&m.event_id)
                .into_iter()
                .flatten()
                .filter(|entry| !entry.authors.is_empty())
                .map(|entry| Reaction {
                    mine: entry.authors.iter().any(|s| s.eq_ignore_ascii_case(&own_pk)),
                    count: entry.authors.len(),
                    key: entry.emoji.clone(),
                })
                .collect();

            let pinned = annotations.is_pinned(&m.event_id);

            let poll = if m.kind == KIND_POLL {
                tallies.get(&m.event_id).map(|tally| {
                    let finalized = !tally.open;
                    Poll {
                        question: tally.definition.question.clone(),
                        answers: tally
                            .options
                            .iter()
                            .enumerate()
                            .map(|(idx, opt)| PollAnswer {
                                id: idx as u64,
                                text: opt.label.clone(),
                                emoji: None,
                                votes: opt.count,
                                mine: tally.selection.contains(&opt.id),
                            })
                            .collect(),
                        expiry: tally.definition.ends_at.and_then(|e| u64::try_from(e).ok()),
                        finalized,
                        multiselect: matches!(tally.definition.poll_type, PollType::MultipleChoice),
                        can_end: false,
                    }
                })
            } else {
                None
            };

            let imetas: Vec<MediaReference> = m.tags.iter().filter_map(|t| Imeta::parse(t)).collect();
            let mk = m.media_key.clone().or_else(|| group_media_key.clone());
            let mut attachments = Vec::with_capacity(imetas.len());
            for im in imetas {
                let is_img = im.is_image();
                let name = if !im.filename.is_empty() {
                    im.filename.clone()
                } else {
                    im.url
                        .rsplit('/')
                        .next()
                        .filter(|s| !s.is_empty())
                        .unwrap_or("attachment")
                        .to_owned()
                };
                let dimensions = im.dimensions();
                let cache_key = if !im.plaintext_hash_hex.is_empty() {
                    im.plaintext_hash_hex.clone()
                } else {
                    im.url.clone()
                };
                let preview = if is_img {
                    match self.previews.get(&cache_key) {
                        Some(pic) => pic.clone(),
                        None => {
                            if !self.preview_inflight.contains(&cache_key)
                                && let Some(ref key) = mk
                            {
                                let mut full_ref = im.clone();
                                if !full_ref.url.starts_with("http://")
                                    && !full_ref.url.starts_with("https://")
                                    && let Some(base) = default_blossom.as_deref()
                                {
                                    full_ref.url = format!("{base}/{}", full_ref.plaintext_hash_hex);
                                }
                                pending_previews.push((cache_key.clone(), full_ref, key.clone()));
                            }
                            None
                        }
                    }
                } else {
                    None
                };
                attachments.push(Attachment {
                    name,
                    size: None,
                    image: is_img,
                    dimensions,
                    preview,
                    preview_failed: false,
                    placement: Placement::Message,
                    spoiler: false,
                    video: im.is_video(),
                    gif: None,
                    url: Some(im.url.into()),
                    description: im.alt,
                });
            }

            let mut inline_emojis: HashMap<String, Arc<Picture>> = HashMap::new();
            // 1. Encrypted `emoji-media` tags on this message (custom emojis, stickers, shrunk inline GIFs).
            for (sc_name, em) in EmojiMedia::find(&m.tags) {
                let hash_or_url = if !em.media.plaintext_hash_hex.is_empty() {
                    em.media.plaintext_hash_hex.clone()
                } else {
                    em.media.url.clone()
                };
                let cache_key = format!("emoji:{}:{}", sc_name, hash_or_url);
                if let Some(pic) = self.custom_emoji_pictures.get(&sc_name) {
                    inline_emojis.insert(sc_name.clone(), pic.clone());
                } else if let Some(Some(pic)) = self.previews.get(&cache_key) {
                    inline_emojis.insert(sc_name.clone(), pic.clone());
                    self.custom_emoji_pictures
                        .insert(sc_name.clone(), pic.clone());
                } else if !self.preview_inflight.contains(&cache_key)
                    && let Some(ref key) = mk
                {
                    let mut full_ref = em.media.clone();
                    if !full_ref.url.starts_with("http://")
                        && !full_ref.url.starts_with("https://")
                        && let Some(base) = default_blossom.as_deref()
                    {
                        full_ref.url = format!("{base}/{}", full_ref.plaintext_hash_hex);
                    }
                    pending_previews.push((cache_key, full_ref, key.clone()));
                }
            }
            // 2. NIP-30 `["emoji", shortcode, url]` tags on this message.
            for pe in Nip30::emoji_in(&m.tags) {
                if let Some(pic) = self.custom_emoji_pictures.get(&pe.name) {
                    inline_emojis.insert(pe.name, pic.clone());
                } else {
                    self.register_custom_emoji_shortcode(&pe.name, &pe.url);
                    self.queue_emoji_url_fetch(&pe.name, &pe.url);
                }
            }
            // 3. Any `:shortcode:` in message text that matches a built-in sticker or cached custom emoji.
            for sc in Nip30::extract_shortcodes(&body_raw) {
                if !inline_emojis.contains_key(&sc)
                    && let Some(pic) = self.custom_emoji_pictures.get(&sc)
                {
                    inline_emojis.insert(sc, pic.clone());
                }
            }
            // 4. Custom emoji / shrunk GIF reactions on this message.
            if let Some(react_entries) = annotations.reactions.get(&m.event_id) {
                for entry in react_entries {
                    let sc = entry
                        .emoji
                        .trim()
                        .trim_start_matches(':')
                        .trim_end_matches(':');
                    if !sc.is_empty()
                        && let Some(pic) = self.custom_emoji_pictures.get(sc)
                    {
                        inline_emojis.insert(sc.to_owned(), pic.clone());
                    }
                    if let Some(ref em) = entry.custom {
                        let hash_or_url = if !em.media.plaintext_hash_hex.is_empty() {
                            em.media.plaintext_hash_hex.clone()
                        } else {
                            em.media.url.clone()
                        };
                        let cache_key = format!("emoji:{}:{}", em.name, hash_or_url);
                        if let Some(pic) = self.custom_emoji_pictures.get(&em.name) {
                            inline_emojis.insert(em.name.clone(), pic.clone());
                        } else if let Some(Some(pic)) = self.previews.get(&cache_key) {
                            inline_emojis.insert(em.name.clone(), pic.clone());
                            self.custom_emoji_pictures
                                .insert(em.name.clone(), pic.clone());
                        } else if !self.preview_inflight.contains(&cache_key)
                            && let Some(ref key) = entry.key.as_ref().or(mk.as_ref())
                        {
                            let mut full_ref = em.media.clone();
                            if !full_ref.url.starts_with("http://")
                                && !full_ref.url.starts_with("https://")
                                && let Some(base) = default_blossom.as_deref()
                            {
                                full_ref.url = format!("{base}/{}", full_ref.plaintext_hash_hex);
                            }
                            pending_previews.push((cache_key, full_ref, (*key).clone()));
                        }
                    }
                }
            }

            let chess = (m.kind == KIND_CHESS).then(|| parse_chess_nip64(&body_raw, &m.tags));
            let has_poll = poll.is_some();
            let has_chess = chess.is_some();
            let timestamp = m.created_at.max(0) as u64;
            let (body, body_mentions) = if has_poll || has_chess {
                (String::new(), Vec::new())
            } else {
                render_nostr_mentions(&body_raw, &profiles)
            };
            let mentions_me = mentions_me
                || nostr_mentions::pubkeys_in(&body_raw)
                    .iter()
                    .any(|p| p.eq_ignore_ascii_case(&own_pk))
                || body_mentions.iter().any(|mm| {
                    matches!(&mm.target, MentionTarget::User(pk) if pk.eq_ignore_ascii_case(&own_pk))
                });
            let mut embeds = Vec::new();
            if !has_poll && !has_chess {
                for ev_ref in profiles::extract_nevent_tokens(&body_raw) {
                    if let Some(note) = self.runtime.note_preview_or_fetch(&gid, &ev_ref) {
                        embeds.push(Embed {
                            provider: "Nostr Note".into(),
                            author: display_author(&note.author_pubkey, &profiles),
                            description: note.content,
                            footer: crate::clock::time(note.created_at.max(0) as u64),
                            ..Default::default()
                        });
                    }
                }
            }
            let formatted = crate::application::compose::has_markdown(&body)
                || !inline_emojis.is_empty();

            let raw_event = serde_json::to_string_pretty(&serde_json::json!({
                "cursor": m.cursor,
                "createdAt": m.at_ms,
                "eventCreatedAt": m.created_at,
                "direction": m.direction,
                "sender": m.sender,
                "id": m.event_id,
                "kind": m.kind,
                "tags": m.tags,
                "content": m.content,
            }))
            .ok()
            .map(Arc::from);

            timeline.push(ChatMessage {
                id: item_id(&m.event_id),
                item: item_id(&m.event_id),
                sender: m.sender.clone(),
                author,
                avatar,
                body,
                formatted,
                time: crate::clock::time(timestamp),
                timestamp,
                own,
                delivery: Delivery::Sent,
                edited: is_edited,
                reply,
                reactions,
                attachments,
                embeds,
                mentions: body_mentions,
                inline_emojis,
                pinned,
                poll,
                chess,
                mentions_me,
                replies_to_me,
                can_reply: true,
                can_edit: own && !has_poll && !has_chess,
                can_delete: own || is_admin,
                can_react: true,
                can_forward: true,
                can_pin: true,
                raw_event,
                ..Default::default()
            });
        }

        for (cache_key, mref, mk) in pending_previews {
            if !self.preview_inflight.insert(cache_key.clone()) {
                continue;
            }
            let rt = self.runtime.clone();
            let done_tx = self.done_tx.clone();
            let room = room.to_owned();
            self.tasks.spawn(async move {
                let picture = match rt.download_media(&mref, &mk).await {
                    Ok(bytes) => tokio::task::spawn_blocking(move || decode_preview(&bytes))
                        .await
                        .ok()
                        .flatten()
                        .map(Arc::new),
                    Err(_) => None,
                };
                let _ = done_tx.send(Done::PreviewReady {
                    room,
                    cache_key,
                    picture,
                });
            });
        }

        timeline
    }

    fn pinned_messages(&mut self, room: &str) -> Vec<ChatMessage> {
        let mut all = self.build_timeline(room);
        all.retain(|m| m.pinned);
        all.reverse();
        all
    }

    /// Plays an attachment's video in place of its poster, in place of any
    /// other. Staircase media is encrypted as one blob, so the whole video
    /// downloads and decrypts before its first frame, then plays from the
    /// plaintext cache; the fetch answers the worker's range reads from it.
    fn play_video(
        &mut self,
        room: String,
        item: String,
        index: usize,
        frame: (u32, u32),
        speakers: Option<String>,
        events: &UnboundedSender<Event>,
    ) {
        self.video = None;
        let mut video = Video {
            room: room.clone(),
            item: item.clone(),
            index,
            frames: None,
            duration_ms: None,
            size: None,
            loading: true,
            playing: true,
            ended: false,
            sound: false,
            muted: self.video_sound.1,
            volume: self.video_sound.0,
            error: None,
        };
        let found = self.attachment_ref(&room, &item, index);
        let Some((_, mref, Some(media_key))) = found.filter(|(_, mref, key)| {
            key.is_some() && (mref.is_video() || mref.mime.is_empty())
        }) else {
            video.loading = false;
            video.error = Some("This video is no longer available.".into());
            let _ = events.send(Event::Video(Some(video)));
            return;
        };
        // Allocate up to 1080p so popping the video out to a larger viewer can
        // step up decode resolution via `VideoCommand::Size` without reopening.
        let frames = match crate::frames::Frames::create(1920, 1080) {
            Ok(frames) => Arc::new(frames),
            Err(error) => {
                tracing::warn!(error = format!("{error:#}"), "could not map video frames");
                video.loading = false;
                video.error = Some("Umbra couldn't play this video.".into());
                let _ = events.send(Event::Video(Some(video)));
                return;
            }
        };
        video.frames = Some(frames.clone());
        let playback = StaircaseVideo::start(
            video,
            frames,
            frame.0.max(2),
            frame.1.max(2),
            self.runtime.clone(),
            mref,
            media_key,
            speakers,
        );
        let _ = events.send(Event::Video(Some(playback.video.clone())));
        self.video = Some(playback);
    }

    fn attachment_ref(
        &self,
        room: &str,
        item: &str,
        index: usize,
    ) -> Option<(String, MediaReference, Option<Vec<u8>>)> {
        let gid = parse_room(room)?.to_owned();
        let eid = parse_item(item)?;
        let stored = self.runtime.store_messages(&gid).ok()?;
        let msg = stored.into_iter().find(|m| m.event_id == eid)?;
        let imetas: Vec<MediaReference> = msg.tags.iter().filter_map(|t| Imeta::parse(t)).collect();
        let mut im = imetas.get(index)?.clone();
        if !im.url.starts_with("http://")
            && !im.url.starts_with("https://")
            && let Some(base) = self.default_blossom_base()
        {
            im.url = format!("{base}/{}", im.plaintext_hash_hex);
        }
        let mk = msg.media_key.or_else(|| {
            let group = self.runtime.store_group(&gid).ok()??;
            CordnGroup::restore_snapshot(&group.state_bytes)
                .ok()
                .and_then(|cg| cg.exporter_encrypted_media().ok())
                .map(|k| k.to_vec())
        });
        Some((gid, im, mk))
    }

    fn list_reactors(&self, room: &str, item: &str, key: &str) -> Vec<crate::chat::Reactor> {
        let (Some(gid), Some(eid)) = (parse_room(room), parse_item(item)) else {
            return vec![];
        };
        let stored = self.runtime.store_messages(gid).unwrap_or_default();
        let msg_refs: Vec<MsgRef<'_>> = stored.iter().map(MsgRef).collect();
        let annotations = AnnotationIndex::build(&msg_refs);
        let profiles = self.profile_map();
        let own_pk = self.runtime.pubkey_hex();
        let Some(entry) = annotations
            .reactions
            .get(eid)
            .and_then(|entries| entries.iter().find(|e| e.emoji == key))
        else {
            return vec![];
        };
        entry
            .authors
            .iter()
            .map(|pk| {
                let npub = encode_npub(pk).unwrap_or_else(|| pk.clone());
                crate::chat::Reactor {
                    id: pk.clone(),
                    name: display_author(pk, &profiles),
                    username: npub,
                    avatar: profiles
                        .get(pk)
                        .and_then(|p| p.details.picture.clone())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_default(),
                    me: pk.eq_ignore_ascii_case(&own_pk),
                }
            })
            .collect()
    }

    fn list_poll_voters(&self, room: &str, item: &str, answer_idx: u64) -> Vec<crate::chat::Reactor> {
        let (Some(gid), Some(eid)) = (parse_room(room), parse_item(item)) else {
            return vec![];
        };
        let stored = self.runtime.store_messages(gid).unwrap_or_default();
        let msg_refs: Vec<MsgRef<'_>> = stored.iter().map(MsgRef).collect();
        let own_pk = self.runtime.pubkey_hex();
        let now_secs = (crate::clock::now_ms() / 1000) as i64;
        let tallies = polls::build_tallies(&msg_refs, &own_pk, now_secs);
        let Some(tally) = tallies.get(eid) else {
            return vec![];
        };
        let Some(option) = tally.definition.options.get(answer_idx as usize) else {
            return vec![];
        };
        let profiles = self.profile_map();
        tally
            .votes
            .iter()
            .filter(|v| v.option_ids.contains(&option.id))
            .map(|v| {
                let npub = encode_npub(&v.voter).unwrap_or_else(|| v.voter.clone());
                crate::chat::Reactor {
                    id: v.voter.clone(),
                    name: display_author(&v.voter, &profiles),
                    username: npub,
                    avatar: profiles
                        .get(&v.voter)
                        .and_then(|p| p.details.picture.clone())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_default(),
                    me: v.voter.eq_ignore_ascii_case(&own_pk),
                }
            })
            .collect()
    }

    fn register_custom_emoji_shortcode(&mut self, shortcode: &str, url: &str) {
        let sc = sanitize_shortcode(shortcode);
        if sc.is_empty() || BuiltInPack::is_builtin(&sc) {
            return;
        }
        let pack_idx = self
            .emoji_packs
            .iter()
            .position(|p| p.coordinate == "user:custom")
            .unwrap_or_else(|| {
                self.emoji_packs.push(EmojiPack {
                    coordinate: "user:custom".to_owned(),
                    title: "Custom Emojis".to_owned(),
                    emoji: Vec::new(),
                });
                self.emoji_packs.len() - 1
            });
        let pack = &mut self.emoji_packs[pack_idx];
        if let Some(existing) = pack.emoji.iter_mut().find(|e| e.name == sc) {
            if existing.url.is_empty() && !url.is_empty() {
                existing.url = url.to_owned();
            }
        } else {
            pack.emoji.push(PackEmoji {
                name: sc,
                url: url.to_owned(),
            });
        }
    }

    fn queue_emoji_url_fetch(&mut self, shortcode: &str, url: &str) {
        let sc = sanitize_shortcode(shortcode);
        if sc.is_empty()
            || (!url.starts_with("http://") && !url.starts_with("https://"))
            || self.custom_emoji_pictures.contains_key(&sc)
            || !self.emoji_inflight.insert(sc.clone())
        {
            return;
        }
        let rt = self.runtime.clone();
        let done_tx = self.done_tx.clone();
        let url_owned = url.to_owned();
        self.tasks.spawn(async move {
            let (mime, bytes, picture) = match rt.blossom_client().fetch(&url_owned).await {
                Ok(b) if b.len() <= PREVIEW_MAX_BYTES => {
                    let low = url_owned.to_ascii_lowercase();
                    let mime = if low.contains(".gif") {
                        "image/gif".to_owned()
                    } else if low.contains(".webp") {
                        "image/webp".to_owned()
                    } else if low.contains(".jpg") || low.contains(".jpeg") {
                        "image/jpeg".to_owned()
                    } else {
                        "image/png".to_owned()
                    };
                    let b_clone = b.clone();
                    let pic = tokio::task::spawn_blocking(move || decode_preview(&b_clone))
                        .await
                        .ok()
                        .flatten()
                        .map(Arc::new);
                    (mime, b, pic)
                }
                _ => (String::new(), Vec::new(), None),
            };
            let _ = done_tx.send(Done::EmojiLoaded {
                shortcode: sc,
                mime,
                bytes,
                picture,
            });
        });
    }

    fn merge_expressions(&mut self, packs: Vec<EmojiPack>, gifs: Vec<UserGif>) {
        let mut to_fetch: Vec<(String, String)> = Vec::new();
        for pack in packs {
            for em in &pack.emoji {
                if !em.url.is_empty() {
                    to_fetch.push((em.name.clone(), em.url.clone()));
                }
            }
            if let Some(existing) = self
                .emoji_packs
                .iter_mut()
                .find(|p| p.coordinate == pack.coordinate)
            {
                for em in pack.emoji {
                    if !existing.emoji.iter().any(|e| e.name == em.name) {
                        existing.emoji.push(em);
                    }
                }
            } else {
                self.emoji_packs.push(pack);
            }
        }
        for gif in gifs {
            if !gif.url.is_empty() {
                to_fetch.push((gif.shortcode.clone(), gif.url.clone()));
            }
            if !self
                .user_gifs
                .iter()
                .any(|g| g.url == gif.url || g.shortcode == gif.shortcode)
            {
                self.user_gifs.push(gif);
            }
        }
        for (sc, url) in to_fetch {
            self.queue_emoji_url_fetch(&sc, &url);
        }
    }

    fn harvest_stored_expressions(&mut self) {
        let groups = self.runtime.store_snapshot_groups().unwrap_or_default();
        let default_blossom = self.default_blossom_base();
        let mut encrypted_to_fetch: Vec<(String, MediaReference, Vec<u8>)> = Vec::new();
        let mut url_to_fetch: Vec<(String, String)> = Vec::new();

        for g in groups {
            let group_mk = CordnGroup::restore_snapshot(&g.state_bytes)
                .ok()
                .and_then(|cg| cg.exporter_encrypted_media().ok())
                .map(|k| k.to_vec());
            let msgs = self.runtime.store_messages(&g.gid).unwrap_or_default();
            for m in msgs {
                let mk = m.media_key.clone().or_else(|| group_mk.clone());
                for (sc_name, em) in EmojiMedia::find(&m.tags) {
                    let sc = sanitize_shortcode(&sc_name);
                    self.register_custom_emoji_shortcode(&sc, "");
                    let is_gif = em.media.mime.eq_ignore_ascii_case("image/gif")
                        || em.media.filename.to_ascii_lowercase().ends_with(".gif");
                    if is_gif && !self.user_gifs.iter().any(|ug| ug.shortcode == sc) {
                        self.user_gifs.push(UserGif {
                            shortcode: sc.clone(),
                            title: sc.clone(),
                            url: em.media.url.clone(),
                        });
                    }
                    if !self.custom_emoji_pictures.contains_key(&sc)
                        && let Some(ref key) = mk
                    {
                        let mut full_ref = em.media.clone();
                        if !full_ref.url.starts_with("http://")
                            && !full_ref.url.starts_with("https://")
                            && let Some(base) = default_blossom.as_deref()
                        {
                            full_ref.url = format!("{base}/{}", full_ref.plaintext_hash_hex);
                        }
                        encrypted_to_fetch.push((sc, full_ref, key.clone()));
                    }
                }
                for pe in Nip30::emoji_in(&m.tags) {
                    self.register_custom_emoji_shortcode(&pe.name, &pe.url);
                    if pe.url.to_ascii_lowercase().contains(".gif")
                        && !self
                            .user_gifs
                            .iter()
                            .any(|ug| ug.shortcode == pe.name || ug.url == pe.url)
                    {
                        self.user_gifs.push(UserGif {
                            shortcode: pe.name.clone(),
                            title: pe.name.clone(),
                            url: pe.url.clone(),
                        });
                    }
                    url_to_fetch.push((pe.name, pe.url));
                }
                for im in m.tags.iter().filter_map(|t| Imeta::parse(t)) {
                    let is_gif = im.mime.eq_ignore_ascii_case("image/gif")
                        || im.filename.to_ascii_lowercase().ends_with(".gif");
                    if is_gif
                        && let Some(ref key) = mk
                    {
                        let sc = sanitize_shortcode(if !im.filename.is_empty() {
                            &im.filename
                        } else {
                            &im.plaintext_hash_hex
                        });
                        if !self.user_gifs.iter().any(|ug| ug.shortcode == sc) {
                            let mut full_ref = im.clone();
                            if !full_ref.url.starts_with("http://")
                                && !full_ref.url.starts_with("https://")
                                && let Some(base) = default_blossom.as_deref()
                            {
                                full_ref.url = format!("{base}/{}", full_ref.plaintext_hash_hex);
                            }
                            self.user_gifs.push(UserGif {
                                shortcode: sc.clone(),
                                title: if !im.filename.is_empty() {
                                    im.filename.clone()
                                } else {
                                    sc.clone()
                                },
                                url: full_ref.url.clone(),
                            });
                            encrypted_to_fetch.push((sc, full_ref, key.clone()));
                        }
                    }
                }
            }
        }

        for (sc, url) in url_to_fetch {
            self.queue_emoji_url_fetch(&sc, &url);
        }
        for (sc, mref, mk) in encrypted_to_fetch {
            if self.custom_emoji_pictures.contains_key(&sc) || !self.emoji_inflight.insert(sc.clone())
            {
                continue;
            }
            let rt = self.runtime.clone();
            let done_tx = self.done_tx.clone();
            self.tasks.spawn(async move {
                let mime = if mref.mime.is_empty() {
                    "image/gif".to_owned()
                } else {
                    mref.mime.clone()
                };
                let (bytes, picture) = match rt.download_media(&mref, &mk).await {
                    Ok(b) if b.len() <= PREVIEW_MAX_BYTES => {
                        let b_clone = b.clone();
                        let pic = tokio::task::spawn_blocking(move || decode_preview(&b_clone))
                            .await
                            .ok()
                            .flatten()
                            .map(Arc::new);
                        (b, pic)
                    }
                    _ => (Vec::new(), None),
                };
                let _ = done_tx.send(Done::EmojiLoaded {
                    shortcode: sc,
                    mime,
                    bytes,
                    picture,
                });
            });
        }
    }
}

fn search_people_in(runtime: &AccountRuntime, query: &str) -> Vec<Contact> {
    let q = query.trim();
    let q_lower = q.to_lowercase();
    let own_pk = runtime.pubkey_hex();
    let profiles = runtime.store_profiles().unwrap_or_default();
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    // Direct `npub1...`, `nprofile1...`, `nostr:...`, or 64-hex lookup at the top.
    if let Some((pk, _relays)) = links::parse_user_target(q)
        && !pk.eq_ignore_ascii_case(&own_pk)
    {
        let npub = encode_npub(&pk).unwrap_or_else(|| pk.clone());
        let found = profiles.get(&pk);
        let name = found
            .and_then(|p| {
                p.details
                    .display_name
                    .clone()
                    .or_else(|| p.details.name.clone())
            })
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| short_npub(&npub));
        seen.insert(pk.clone());
        out.push(Contact {
            name,
            detail: npub,
            id: pk,
            avatar: found
                .and_then(|p| p.details.picture.clone())
                .filter(|s| !s.is_empty()),
            discord: false,
        });
    }

    for p in profiles.into_values() {
        if p.pubkey.eq_ignore_ascii_case(&own_pk) || !seen.insert(p.pubkey.clone()) {
            continue;
        }
        let npub = encode_npub(&p.pubkey).unwrap_or_else(|| p.pubkey.clone());
        let name = p
            .details
            .display_name
            .clone()
            .or_else(|| p.details.name.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| short_npub(&npub));
        let matches = q_lower.is_empty()
            || name.to_lowercase().contains(&q_lower)
            || npub.to_lowercase().contains(&q_lower)
            || p.pubkey.to_lowercase().contains(&q_lower)
            || p.details
                .nip05
                .as_deref()
                .is_some_and(|n| n.to_lowercase().contains(&q_lower));
        if matches {
            out.push(Contact {
                name,
                detail: npub,
                id: p.pubkey,
                avatar: p.details.picture.filter(|s| !s.is_empty()),
                discord: false,
            });
        }
    }
    out
}

const BECH32_DATA_CHARS: &str = "023456789acdefghjklmnpqrstuvwxyz";

/// Replaces `nostr:npub1...` / `nostr:nprofile1...` references in an incoming message with
/// `@DisplayName` and returns matching [`Mentioned`] ranges for clickable profile links.
pub(crate) fn render_nostr_mentions(
    raw: &str,
    profiles: &HashMap<String, ProfileRecord>,
) -> (String, Vec<Mentioned>) {
    let mut out = String::with_capacity(raw.len());
    let mut by_pk: HashMap<String, usize> = HashMap::new();
    let mut mentions: Vec<Mentioned> = Vec::new();
    let mut i = 0;
    while i < raw.len() {
        let rem = &raw[i..];
        let boundary_ok = i == 0
            || !raw[..i]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric());
        if boundary_ok
            && rem.get(..6).is_some_and(|p| p.eq_ignore_ascii_case("nostr:"))
        {
            let after = &rem[6..];
            let hrp_len = if after.get(..9).is_some_and(|p| p.eq_ignore_ascii_case("nprofile1")) {
                Some(9)
            } else if after.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("npub1")) {
                Some(5)
            } else {
                None
            };
            if let Some(hrp_len) = hrp_len {
                let data_len: usize = after[hrp_len..]
                    .chars()
                    .take_while(|c| BECH32_DATA_CHARS.contains(c.to_ascii_lowercase()))
                    .map(char::len_utf8)
                    .sum();
                if data_len > 0 {
                    let token = &rem[..6 + hrp_len + data_len];
                    if let Some((pk, _relays)) = links::parse_user_target(token) {
                        let disp = display_author(&pk, profiles);
                        let text = format!("@{disp}");
                        let offset = out.len();
                        out.push_str(&text);
                        if let Some(&idx) = by_pk.get(&pk) {
                            mentions[idx].at.push(offset);
                        } else {
                            let idx = mentions.len();
                            by_pk.insert(pk.clone(), idx);
                            mentions.push(Mentioned {
                                text,
                                target: MentionTarget::User(pk),
                                color: None,
                                at: vec![offset],
                            });
                        }
                        i += token.len();
                        continue;
                    }
                }
            }
        }
        let ch = rem.chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    (out, mentions)
}

fn group_member_pubkeys(g: &GroupRecord) -> Vec<String> {
    let mut pks = CordnGroup::restore_snapshot(&g.state_bytes)
        .ok()
        .map(|cg| cg.members().into_iter().map(|(_, pk)| pk).collect::<Vec<_>>())
        .unwrap_or_default();
    if let Some(other) = g.other_member.as_ref()
        && !pks.iter().any(|pk| pk.eq_ignore_ascii_case(other))
    {
        pks.push(other.clone());
    }
    pks
}

fn message_target(msg: &MessageRecord) -> MessageTarget {
    MessageTarget {
        id: msg.event_id.clone(),
        pubkey: msg.sender.clone(),
        kind: msg.kind,
        tags: msg.tags.clone(),
    }
}

fn coordinator_summary(c: &CoordinatorRecord) -> StaircaseCoordinator {
    let lbl = c.label.trim();
    StaircaseCoordinator {
        pubkey: c.pubkey.clone(),
        npub: encode_npub(&c.pubkey).unwrap_or_else(|| c.pubkey.clone()),
        label: c.label.clone(),
        relays: c.relays.clone(),
        is_default: c.is_default,
        relays_pinned: c.relays_pinned,
        last_ok_at: c.last_ok_at,
        last_error: c.last_error.clone(),
        share_link: links::coordinator_invite(
            &c.pubkey,
            &c.relays,
            (!lbl.is_empty()).then_some(lbl),
        ),
    }
}

fn welcome_summary(
    w: &WelcomeRecord,
    profiles: &HashMap<String, ProfileRecord>,
) -> StaircaseWelcome {
    let inviter_pk = w.sender_pk.clone().unwrap_or_default();
    StaircaseWelcome {
        kp_ref: w.kp_ref.clone(),
        coordinator: w.coordinator.clone(),
        group_id: w.gid.clone(),
        group_name: w
            .group_name
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Group Invitation".into()),
        inviter_name: if inviter_pk.is_empty() {
            "Coordinator Invite".into()
        } else {
            display_author(&inviter_pk, profiles)
        },
        inviter_pubkey: inviter_pk,
        at_ms: w.at_ms,
    }
}

fn join_request_summary(
    r: &JoinRequestRecord,
    group_names: &HashMap<String, String>,
    profiles: &HashMap<String, ProfileRecord>,
) -> StaircaseJoinRequest {
    StaircaseJoinRequest {
        gid: r.gid.clone(),
        group_name: group_names
            .get(&r.gid)
            .cloned()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| r.gid.clone()),
        requester_pk: r.requester_pk.clone(),
        requester_name: display_author(&r.requester_pk, profiles),
        coordinator: r.coordinator.clone(),
        kp_ref: r.kp_ref.clone(),
        at_ms: r.at_ms,
    }
}

fn display_author(pubkey: &str, profiles: &HashMap<String, ProfileRecord>) -> String {
    if let Some(p) = profiles.get(pubkey) {
        if let Some(dn) = p.details.display_name.as_deref().filter(|s| !s.is_empty()) {
            return dn.to_owned();
        }
        if let Some(n) = p.details.name.as_deref().filter(|s| !s.is_empty()) {
            return n.to_owned();
        }
    }
    let npub = encode_npub(pubkey).unwrap_or_else(|| pubkey.to_owned());
    short_npub(&npub)
}

fn short_npub(npub: &str) -> String {
    if npub.len() <= 16 {
        npub.to_owned()
    } else {
        format!("{}…{}", &npub[..10], &npub[npub.len() - 6..])
    }
}

fn new_poll_to_draft(poll: &NewPoll) -> PollDraft {
    let now_secs = (crate::clock::now_ms() / 1000) as i64;
    let ends_at = if poll.hours > 0 {
        Some(now_secs + i64::from(poll.hours) * 3600)
    } else {
        None
    };
    PollDraft {
        question: poll.question.clone(),
        option_labels: poll
            .answers
            .iter()
            .map(|a| match &a.emoji {
                Some(emoji) if !emoji.is_empty() => format!("{emoji} {}", a.text),
                _ => a.text.clone(),
            })
            .collect(),
        poll_type: if poll.multiselect {
            PollType::MultipleChoice
        } else {
            PollType::SingleChoice
        },
        ends_at,
    }
}

/// What a playing video tells the actor: the player's reports, and the end
/// of its thread or a download failure.
pub(crate) enum VideoNote {
    Report(crate::video_player::Report),
    Ended(Option<String>),
}

/// A video playing in process on [`crate::video_player`]'s threads. Staircase
/// media decrypts as one blob, so the file is complete before decoding starts
/// and the player's download tracking is satisfied once, at the start. Where
/// Discord isolates decoding in a worker process, a chat video's decode here
/// is bounded by the player's small picture and sound queues.
pub(crate) struct StaircaseVideo {
    pub video: Video,
    controls: std::sync::mpsc::Sender<crate::video_player::Control>,
    notes: Option<tokio::sync::mpsc::UnboundedReceiver<VideoNote>>,
    stop: Arc<std::sync::atomic::AtomicBool>,
    task: tokio::task::JoinHandle<()>,
}

impl StaircaseVideo {
    fn start(
        video: Video,
        frames: Arc<crate::frames::Frames>,
        width: u32,
        height: u32,
        runtime: Arc<AccountRuntime>,
        mref: MediaReference,
        media_key: Vec<u8>,
        speakers: Option<String>,
    ) -> Self {
        let (controls, control_rx) = std::sync::mpsc::channel();
        let (notes_tx, notes) = tokio::sync::mpsc::unbounded_channel();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let volume = video_gain(&video);
        let worker_stop = stop.clone();
        let worker_controls = controls.clone();
        let task = tokio::spawn(async move {
            let bytes = match runtime.download_media(&mref, &media_key).await {
                Ok(bytes) => bytes,
                Err(error) => {
                    let _ = notes_tx.send(VideoNote::Ended(Some(format!(
                        "Umbra couldn't download and decrypt this video: {error}"
                    ))));
                    return;
                }
            };
            if worker_stop.load(std::sync::atomic::Ordering::Relaxed) {
                return;
            }
            let size = bytes.len() as u64;
            // Decoding blocks its thread for the video's length.
            let _ = tokio::task::spawn_blocking(move || {
                if worker_stop.load(std::sync::atomic::Ordering::Relaxed) {
                    return;
                }
                let suffix = if mref.filename.to_ascii_lowercase().ends_with(".mov") {
                    ".mov"
                } else {
                    ".mp4"
                };
                let mut file = match tempfile::Builder::new()
                    .prefix("staircase-video-")
                    .suffix(suffix)
                    .tempfile()
                {
                    Ok(file) => file,
                    Err(error) => {
                        let _ = notes_tx.send(VideoNote::Ended(Some(format!(
                            "Umbra couldn't keep the video: {error}"
                        ))));
                        return;
                    }
                };
                use std::io::Write as _;
                if let Err(error) = file.write_all(&bytes).and_then(|()| file.flush()) {
                    let _ = notes_tx.send(VideoNote::Ended(Some(format!(
                        "Umbra couldn't keep the video: {error}"
                    ))));
                    return;
                }
                drop(bytes);
                let Some(frames_path) = frames.path() else {
                    let _ = notes_tx.send(VideoNote::Ended(Some(
                        "Umbra couldn't play this video.".into(),
                    )));
                    return;
                };
                let writer = match crate::frames::Writer::open(&frames_path) {
                    Ok(writer) => writer,
                    Err(error) => {
                        let _ = notes_tx.send(VideoNote::Ended(Some(format!(
                            "Umbra couldn't play this video: {error:#}"
                        ))));
                        return;
                    }
                };
                frames.unlink();
                // The file is complete, so the player's reads never wait.
                let _ = worker_controls
                    .send(crate::video_player::Control::Downloaded { size: Some(size) });
                let report_notes = notes_tx.clone();
                let play_result = crate::video_player::play(
                    crate::video_player::Playing {
                        path: file.path().to_path_buf(),
                        size: Some(size),
                        width,
                        height,
                        sound: true,
                        speakers,
                        volume,
                    },
                    writer,
                    control_rx,
                    &worker_stop,
                    &mut |report| {
                        let _ = report_notes.send(VideoNote::Report(report));
                    },
                );
                let error = play_result.err().map(|error| format!("{error:#}"));
                let _ = notes_tx.send(VideoNote::Ended(error));
            })
            .await;
        });
        Self {
            video,
            controls,
            notes: Some(notes),
            stop,
            task,
        }
    }

    /// What the video next tells, or never once it has ended.
    async fn next(&mut self) -> VideoNote {
        let Some(notes) = &mut self.notes else {
            return std::future::pending().await;
        };
        notes.recv().await.unwrap_or(VideoNote::Ended(None))
    }

    /// Applies what the player reports to the video the UI shows.
    fn handle(&mut self, note: VideoNote) {
        match note {
            VideoNote::Report(crate::video_player::Report::Opened {
                duration_ms,
                width,
                height,
                sound,
            }) => {
                self.video.loading = false;
                self.video.duration_ms = duration_ms;
                self.video.size = Some((width, height));
                self.video.sound = sound;
            }
            VideoNote::Report(crate::video_player::Report::Finished) => {
                self.video.playing = false;
                self.video.ended = true;
            }
            VideoNote::Report(crate::video_player::Report::Needs { .. }) => {}
            VideoNote::Ended(error) => {
                self.notes = None;
                self.video.playing = false;
                self.video.loading = false;
                self.video.frames = None;
                self.video.error = error;
            }
        }
    }

    /// Applies one of the person's controls.
    fn command(&mut self, command: VideoCommand) {
        let control = match command {
            VideoCommand::Play => {
                self.video.playing = true;
                self.video.ended = false;
                crate::video_player::Control::Play
            }
            VideoCommand::Pause => {
                self.video.playing = false;
                crate::video_player::Control::Pause
            }
            VideoCommand::Seek(time_ms) => {
                self.video.ended = false;
                crate::video_player::Control::Seek(time_ms)
            }
            // Pictures larger than the frames file holds wouldn't show.
            VideoCommand::Size { width, height } => crate::video_player::Control::Size {
                width: width.min(1920),
                height: height.min(1080),
            },
            VideoCommand::Mute(muted) => {
                self.video.muted = muted;
                crate::video_player::Control::Volume(video_gain(&self.video))
            }
            VideoCommand::Volume(volume) => {
                let volume = volume.clamp(0.0, 1.0);
                self.video.muted = volume == 0.0;
                if volume > 0.0 {
                    self.video.volume = volume;
                }
                crate::video_player::Control::Volume(video_gain(&self.video))
            }
            VideoCommand::Stop => return,
        };
        let _ = self.controls.send(control);
    }
}

impl Drop for StaircaseVideo {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        self.task.abort();
    }
}

/// What the video's sound is multiplied by; loudness is heard roughly as the
/// square of the slider's travel.
fn video_gain(video: &Video) -> f32 {
    if video.muted {
        0.0
    } else {
        video.volume * video.volume
    }
}

/// What the playing video next tells, or never without one.
async fn next_video(video: &mut Option<StaircaseVideo>) -> VideoNote {
    match video {
        Some(playback) => playback.next().await,
        None => std::future::pending().await,
    }
}

/// Why an attachment could not go up, in words that say what happened:
/// when every Blossom server refused it for size, how big it is against
/// the largest limit any of them advertised.
fn attachment_failure_message(filename: &str, bytes: u64, detail: &str) -> String {
    let size = crate::chat::file_size(bytes);
    if detail.contains("will not take a file this big") {
        let hint = "Settings can point Umbra at a server that takes bigger files.";
        if let Some(limit) = umbra_staircase::blossom::BlossomClient::advertised_size_limit(detail)
        {
            return format!(
                "{filename} is {size}, over the {} the media servers here take. {hint}",
                crate::chat::file_size(limit)
            );
        }
        return format!("{filename} is {size}, too big for the media servers here. {hint}");
    }
    "Couldn't send attachment. Check Blossom/relay connection.".to_string()
}

fn mime_for_path(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    match ext.as_deref() {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("svg") => "image/svg+xml",
        Some("mp4") => "video/mp4",
        Some("mov") => "video/quicktime",
        Some("webm") => "video/webm",
        Some("mp3") => "audio/mpeg",
        Some("ogg" | "opus") => "audio/ogg",
        Some("wav") => "audio/wav",
        Some("pdf") => "application/pdf",
        Some("txt") => "text/plain",
        Some("json") => "application/json",
        _ => "application/octet-stream",
    }
}

struct MsgRef<'a>(&'a MessageRecord);

impl<'a> ChatMessageLike for MsgRef<'a> {
    fn id(&self) -> &str {
        &self.0.event_id
    }
    fn sender(&self) -> &str {
        &self.0.sender
    }
    fn kind(&self) -> i32 {
        self.0.kind
    }
    fn content(&self) -> &str {
        &self.0.content
    }
    fn tags(&self) -> &[Vec<String>] {
        &self.0.tags
    }
    fn created_at(&self) -> i64 {
        self.0.created_at
    }
    fn at_ms(&self) -> i64 {
        self.0.at_ms
    }
    fn cursor(&self) -> i64 {
        self.0.cursor
    }
    fn media_key(&self) -> Option<&[u8]> {
        self.0.media_key.as_deref()
    }
}

/// Parses a NIP-64 (`kind: 64`) Chess PGN event and its optional Cordn metadata tags.
pub fn parse_chess_nip64(content: &str, tags: &[Vec<String>]) -> ChessNip64 {
    let tag_val = |key: &str| -> Option<String> {
        tags.iter()
            .find(|t| t.first().map(String::as_str) == Some(key))
            .and_then(|t| t.get(1))
            .cloned()
            .filter(|s| !s.is_empty())
    };
    ChessNip64 {
        pgn: content.to_owned(),
        alt: tag_val("alt"),
        game_id: tag_val("d"),
        wire_json: tag_val("umbra-chess"),
    }
}

#[cfg(test)]
mod attachment_failure_tests {
    #[test]
    fn oversized_uploads_say_the_size_against_the_limit() {
        let detail = "cordn.feeds.relay.tools will not take a file this big: blob would exceed the 8388608-byte limit";
        let message = super::attachment_failure_message("clip.mp4", 54_000_000, detail);
        assert!(message.contains("clip.mp4"), "{message}");
        assert!(message.contains("51.5 MB"), "{message}");
        assert!(message.contains("8 MB"), "{message}");
        assert!(!message.contains("Check Blossom/relay connection"), "{message}");
    }

    #[test]
    fn network_failures_keep_the_connection_hint() {
        let message = super::attachment_failure_message("clip.mp4", 54_000_000, "Could not reach server");
        assert!(message.contains("Check Blossom/relay connection"), "{message}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use umbra_staircase::codec::envelope::Envelope;

    #[test]
    fn nip64_chess_kind_and_envelope_roundtrip() {
        assert_eq!(KIND_CHESS, 64);
        assert!(kinds::is_primary(KIND_CHESS));
        assert!(!kinds::is_stream_hidden(KIND_CHESS));

        let pgn = "[Event \"Umbra Chess Activity\"]\n[White \"Alice\"]\n[Black \"Bob\"]\n[Result \"*\"]\n\n1. e4 e5 *\n";
        let tags = vec![
            vec!["alt".to_owned(), "Chess · 1... e5 (*)".to_owned()],
            vec!["d".to_owned(), "chess-room-1".to_owned()],
            vec![
                "umbra-chess".to_owned(),
                "{\"MovePlayed\":{\"game_id\":\"chess-room-1\",\"ply\":2,\"uci\":\"e7e5\",\"white_ms\":180000,\"black_ms\":179500}}".to_owned(),
            ],
        ];
        let env = Envelope::build(
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            KIND_CHESS as u16,
            tags,
            pgn,
            1_760_000_000,
        );
        let bytes = env.encode();
        let decoded = Envelope::decode(&bytes).expect("NIP-64 envelope should decode cleanly");
        assert_eq!(decoded.kind, 64);
        let parsed = parse_chess_nip64(&decoded.content, &decoded.tags);
        assert_eq!(parsed.pgn, pgn);
        assert_eq!(parsed.alt.as_deref(), Some("Chess · 1... e5 (*)"));
        assert_eq!(parsed.game_id.as_deref(), Some("chess-room-1"));
        assert!(parsed.wire_json.as_deref().is_some_and(|w| w.contains("e7e5")));
    }

    #[tokio::test]
    async fn staircase_video_stops_polling_after_end_and_keeps_error() {
        let (controls, _control_rx) = std::sync::mpsc::channel();
        let (notes_tx, notes) = tokio::sync::mpsc::unbounded_channel();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let task = tokio::spawn(async {});
        let mut playback = StaircaseVideo {
            video: Video {
                room: "staircase:room".into(),
                item: "msg:1".into(),
                index: 0,
                frames: None,
                duration_ms: None,
                size: None,
                loading: true,
                playing: true,
                ended: false,
                sound: false,
                muted: false,
                volume: 1.0,
                error: None,
            },
            controls,
            notes: Some(notes),
            stop,
            task,
        };

        notes_tx
            .send(VideoNote::Ended(Some("unsupported codec".into())))
            .unwrap();
        drop(notes_tx);

        let note = playback.next().await;
        playback.handle(note);
        assert_eq!(playback.video.error.as_deref(), Some("unsupported codec"));
        assert!(!playback.video.playing);
        assert!(!playback.video.loading);

        // Once ended and the sender dropped, next() must pend rather than spin
        // and overwrite the error.
        let again = tokio::time::timeout(
            std::time::Duration::from_millis(20),
            playback.next(),
        )
        .await;
        assert!(again.is_err(), "ended video must not wake in a tight loop");
        assert_eq!(playback.video.error.as_deref(), Some("unsupported codec"));
    }
}
