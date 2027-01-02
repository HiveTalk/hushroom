//! Cordn (MLS over Nostr / ContextVM) backend for Hushroom.
//!
//! Bridges `hushroom_cordn::runtime::AccountRuntime` into `crate::chat`
//! (`Event`, `Command`, `RoomIndex`, `ChatMessage`) using non-secret
//! `staircase:<group_id>` room ids, `staircase:coord:<coordinator_pubkey>` server ids,
//! and `s:<rumor_id>` item ids.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};

use hushroom_cordn::{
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
    contextvm::client::CoordinatorServerInfo,
    instance, links,
    mls::codecs::CordnGroup,
    nostr::{
        NostrKeys,
        bech32::encode_npub,
        nip46::{
            AuthUrlCallback, Nip46Client, Nip46SessionConfig, NostrConnectPending,
            parse_bunker_or_nip05,
        },
        profiles::{self, ProfileDetails},
    },
    runtime::{AccountRuntime, CoordinatorPurge, RuntimeError, RuntimeEvent, TransportOverride},
    secret::SecretString,
    store::{
        Activity, CoordinatorRecord, GroupRecord, JoinRequestRecord, MessageRecord, ProfileRecord,
        WelcomeRecord,
    },
};
use tokio::{
    sync::{
        broadcast::{self, error::RecvError},
        mpsc::{UnboundedReceiver, UnboundedSender},
    },
    task::JoinSet,
};

use crate::{
    chat::{
        Attachment, ChatMember, ChatMessage, ChatRoom, ChatServer, ChessNip64, Command, Contact,
        Delivery, Direction, Event, ForwardFailure, History, MediaPrivacy, NewPoll, Notice, NoticeKind,
        Notification, Picture, Placement, Poll, PollAnswer, Reaction, Reacts, Reply, Role,
        RoomIndex, ServerFolder, Start, Video, VideoCommand, decode_expression_preview,
        decode_preview, decode_view, notification_text, plain_snippet, rooms_with_member,
        sort_members,
    },
    mention::{Mentioned, Target as MentionTarget},
    network::{CORDN_PREFIX, Network},
};

struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// How an attachment's bytes are had.
pub(crate) enum MediaKey {
    /// From a media server, sealed under this key.
    Sealed(Vec<u8>),
    /// From the web in the open: a picture or video that an event the
    /// message refers to shows.
    Linked,
}

impl MediaKey {
    async fn fetch(
        &self,
        runtime: &AccountRuntime,
        media: &MediaReference,
    ) -> Result<Vec<u8>, hushroom_cordn::runtime::RuntimeError> {
        match self {
            Self::Sealed(key) => runtime.download_media(media, key).await,
            Self::Linked => runtime.download_linked_media(media).await,
        }
    }
}

mod account_commands;
mod accounts;
pub use accounts::{
    account_dir, account_key_storage, adopt_accounts, adopt_names, existing_account_dir,
    forget_kept_picture, key_storage, last_account, legacy_pubkey, saved_accounts, set_aside,
    startup_account,
};
pub(crate) use accounts::clear_last_account;
mod calendar;
pub use calendar::{UNREADABLE_EVENT, event_draft, event_draft_changing, event_line};
pub use hushroom_cordn::chat::calendar::EventDraft;
pub use hushroom_cordn::chat::default_greeting;
mod commands;
mod directory;
mod expressions;
use expressions::{ExpressionSource, expression_file};
use timeline::TimelineWindow;
use crate::chat::VoicePlayback;
mod key_package_answers;
mod own_picture;
mod reference_cards;
mod reminders;
mod rooms;
mod search;
mod snapshot;
mod snippets;
mod timeline;
mod video;

use video::next_video;
pub(crate) use video::{CordnVideo, VideoNote};

/// Server ID prefix (`"staircase:coord:<coord_pubkey_hex>"`) so `Network::of` identifies
/// Cordn coordinator servers uniformly with Cordn rooms.
pub const SERVER_PREFIX: &str = "staircase:coord:";
/// Folder ID prefix (`"staircase:folder:<folder_id>"`).
pub const FOLDER_PREFIX: &str = "staircase:folder:";
/// Message item prefix (`"s:<rumor_event_id>"`).
pub const ITEM_PREFIX: &str = "s:";

pub use hushroom_cordn::links::{InviteLinkStyle, restyle_coordinator_link, restyle_group_link};
pub use hushroom_cordn::runtime::{CoordinatorKeyPackages, KeyPackageView};

/// Canonical Nostr `npub1` identity of Hushroom's author, the HiveTalk group.
pub const HUSHROOM_AUTHOR_NPUB: &str =
    "npub1z0lcg9p2v5nzg5fycxq0k56ze6snp42clmrafzqpn5w6u74v5x9q708ldk";

/// The Cordn protocol's upstream repository: its specification and reference client.
pub const CORDN_REPOSITORY_URL: &str = "https://github.com/Cordn-msg/cordn";

/// Queries Nostr discovery/profile relays for the Hushroom author's (`HUSHROOM_AUTHOR_NPUB`)
/// `kind 0` metadata and downloads their avatar picture if available.
pub async fn fetch_hushroom_author_profile()
-> Option<(String, Option<String>, Option<Arc<Picture>>)> {
    let (author_pk, _) = parse_user_target(HUSHROOM_AUTHOR_NPUB)?;
    let pool = hushroom_cordn::nostr::relay::RelayPool::new(None);
    let relays = vec![
        "wss://purplepag.es".to_owned(),
        "wss://relay.damus.io".to_owned(),
        "wss://nos.lol".to_owned(),
        "wss://relay.primal.net".to_owned(),
    ];
    let (rows, _) =
        profiles::fetch_profiles(&pool, std::slice::from_ref(&author_pk), &relays, true).await;
    pool.close_all().await;
    let row = rows.into_iter().next()?;
    let details = row.details();
    let display_name = details
        .display_name
        .filter(|s| !s.trim().is_empty())
        .or_else(|| details.name.filter(|s| !s.trim().is_empty()))?;
    let about = details.about.filter(|s| !s.trim().is_empty());
    let picture = if let Some(url) = details.picture.filter(|s| s.starts_with("http")) {
        if let Ok(client) = hushroom_cordn::blossom::BlossomClient::new()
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
    hushroom_cordn::links::parse(link).link.is_some()
}

const DEFAULT_UPLOAD_LIMIT: u64 = 100 * 1024 * 1024;
const PREVIEW_MAX_BYTES: usize = 32 * 1024 * 1024;

/// How Hushroom signs into or creates a Cordn identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CordnStart {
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

/// Cordn-specific commands dispatched from the application layer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CordnCommand {
    CreateGroup {
        name: String,
        description: String,
        coordinator: Option<String>,
        voice: bool,
        /// The group's icon, an emoji; a voice channel's is its marker.
        icon: Option<String>,
        /// The address of the group's picture.
        picture: Option<String>,
        /// People to add once it is made, in one commit, as hex keys or
        /// npubs: their key packages are taken on its coordinator.
        members: Vec<String>,
        /// Admins besides this account, which always is one.
        admins: Vec<String>,
    },
    StartDm {
        target: String,
        coordinator: Option<String>,
    },
    /// Look at who has a key package on the account's coordinators: one
    /// page from each, asked at once. The answer comes as
    /// [`Event::KeyPackageDirectory`] carrying `request`.
    KeyPackageDirectory {
        request: u64,
    },
    /// Ask the account's coordinators whether these people (hex public
    /// keys) have a key package there, naming them to the coordinators.
    /// Answered as [`Event::KeyPackageDirectory`] for `request`.
    CheckReachable {
        request: u64,
        people: Vec<String>,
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
    /// Stop waiting on a join sent by link: its welcome, should one still
    /// arrive, is left for the Inbox like any other invitation.
    StopWaitingForJoin {
        coordinator: String,
        gid: String,
    },
    ApproveJoinRequest {
        gid: String,
        requester_pk: String,
    },
    DeclineJoinRequest {
        gid: String,
        requester_pk: String,
    },
    SetAutoApprove {
        room: String,
        enabled: bool,
    },
    /// Whether a commit from this device that adds new members sends one
    /// message welcoming them, for one room.
    SetGreet {
        room: String,
        enabled: bool,
    },
    /// The words a room's greeting uses; an empty text keeps the default
    /// naming the group.
    SetGreetText {
        room: String,
        text: String,
    },
    /// Pin or unpin a conversation in FolderDoc for multi-device sync.
    PinChat {
        room: String,
        pinned: bool,
    },
    PollInbox,
    DismissAnsweredJoinRequests,
    Pins {
        room: String,
    },
    /// Read every conversation for the messages that hold every word of
    /// `query`, and answer with the newest `limit` of them. An empty query
    /// only ends a pass that is still reading.
    Search {
        query: String,
        limit: u32,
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
    UpdateCoordinatorLabel {
        pubkey: String,
        label: String,
    },
    UpdateCoordinatorRelays {
        pubkey: String,
        relays: Vec<String>,
        pinned: bool,
    },
    RediscoverCoordinatorRelays {
        pubkey: String,
    },
    /// Try a relay again that [`CordnSnapshot::relay_health`] says couldn't
    /// be reached: Hushroom leaves such a relay alone until asked.
    ReconnectRelay {
        url: String,
    },
    ReconcileCoordinator {
        pubkey: String,
    },
    /// Post a calendar event to a group.
    PostEvent {
        room: String,
        draft: EventDraft,
    },
    /// Post a changed version of an event this account posted.
    ReviseEvent {
        room: String,
        coordinate: String,
        draft: EventDraft,
    },
    /// Answer an event: going, maybe or not.
    AnswerEvent {
        room: String,
        coordinate: String,
        answer: crate::calendar_event::Answer,
    },
    /// Cancel an event this account posted.
    CancelEvent {
        room: String,
        coordinate: String,
    },
    /// Ask every coordinator again which of the account's key packages it
    /// lists; [`CordnCoordinator::key_packages`] follows.
    RefreshKeyPackages,
    /// Publish a key package that one invitation uses up.
    MakeKeyPackage {
        coordinator: String,
    },
    /// Take a key package back from its coordinator and forget it here.
    RemoveKeyPackage {
        coordinator: String,
        kp_ref: String,
    },
    /// Publish a new last-resort key package in place of this device's.
    ReplaceLastResortKeyPackage {
        coordinator: String,
    },
    /// Publish this device's last-resort key package in place of the one
    /// another device published, so that invitations open here.
    UseThisDeviceForInvitations {
        coordinator: String,
    },
    /// Leave another device's last-resort key package where it is, and do
    /// not ask about that one again.
    LeaveKeyPackageElsewhere {
        coordinator: String,
        kp_ref: String,
    },
    /// Forget the one-use key packages that invitations have used up.
    ClearUsedKeyPackages {
        coordinator: String,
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
    /// Fetch the user's NIP-65 relay list (kind: 10002) from Nostr discovery relays and merge into local discovery settings.
    SyncNip65Relays,
    /// Publish the current local discovery relays to Nostr as NIP-65 (kind: 10002).
    PublishNip65Relays,
    /// Removes the media kept on disk; it downloads again when shown.
    ClearMediaCache,
    UpdateGroupMetadata {
        room: String,
        name: Option<String>,
        description: Option<String>,
        /// The group's emoji and the address of its picture. `None` leaves
        /// one as it is, and an empty one takes it away.
        icon: Option<String>,
        picture: Option<String>,
    },
    RemoveMember {
        room: String,
        member: String,
    },
    /// Makes a member an admin of the group, or takes that away.
    SetMemberAdmin {
        room: String,
        member: String,
        admin: bool,
    },
    /// Reads the group's stream to its end now.
    SyncGroup {
        room: String,
    },
    /// Takes the lines saying a message could not be read out of this
    /// device's copy of the conversation.
    ClearSyncNotices {
        room: String,
    },
    LeaveGroup {
        room: String,
    },
    MuteChannel {
        room: String,
        muted: bool,
    },
    MuteChannelUntil {
        room: String,
        until_seconds: i64,
    },
    SaveFolders {
        folders: FolderDoc,
    },
    EnableMultiDevice,
    PairMultiDevice {
        connection_string: String,
    },
    DisableMultiDevice,
    /// Stop syncing and drop the whole pairing this device holds, so a
    /// later link or code starts a fresh setup.
    UnlinkMultiDevice,
    /// Whether the dev-mode panel stays open in Settings.
    SetMdDevMode {
        on: bool,
    },
    /// Run the dev-mode health check: the tip on every relay, every
    /// document address on every server. Answered in the snapshot's
    /// `md_health`.
    CheckMdHealth,
    /// Replace the pairing code with a new one (Cordn multi-device 11),
    /// answered like enabling, with [`Event::PairingUri`].
    RotatePairingCode,
    /// Forget that sync with another device was found stopped.
    DismissSyncStopped,
    /// Note that the stop was shown over the chat, not to be shown there
    /// again (Settings goes on showing it).
    SyncStoppedShown,
    /// Show the URI another device pairs with, or stop showing it. It holds
    /// a private key, so it is answered with [`Event::PairingUri`], once,
    /// and is in no snapshot. Enabling linked devices answers the same way.
    RevealPairingUri {
        reveal: bool,
    },
    SyncFoldersNow,
    SetPetname {
        pubkey: String,
        petname: Option<String>,
    },
    FetchWebProfile {
        pubkey: String,
    },
    SaveProfile {
        display_name: String,
        name: String,
        about: String,
        picture: Option<String>,
        nip05: Option<String>,
        banner: Option<String>,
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
    /// Export the conversation history of a room to a file on disk (Markdown or plain text).
    ExportChannelHistory {
        room: String,
        path: PathBuf,
        as_markdown: bool,
    },
    ImportBackup {
        backup_json: String,
        passphrase: Option<String>,
    },
    FetchPictures {
        urls: Vec<String>,
    },
    /// Find the groups `pubkey` is in with this account, answered with
    /// [`Event::CommonGroups`], and fetch their profile afresh.
    LookUpPerson {
        pubkey: String,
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

/// How a relay is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelayState {
    Connecting,
    Connected,
    /// It dropped, or no relay can be reached, and it is tried again by itself.
    Reconnecting,
    /// It couldn't be reached while other relays could, and is left alone
    /// until [`CordnCommand::ReconnectRelay`].
    Unreachable,
}

/// How a relay is doing, and the last reason it couldn't be reached.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelayHealth {
    pub state: RelayState,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CordnCoordinator {
    pub pubkey: String,
    pub npub: String,
    pub label: String,
    pub relays: Vec<String>,
    pub is_default: bool,
    pub relays_pinned: bool,
    pub last_ok_at: Option<i64>,
    pub last_error: Option<String>,
    pub share_link: Option<String>,
    /// The account's key packages for this coordinator, on this device and
    /// as the coordinator lists them. `None` until it has been asked.
    pub key_packages: Option<CoordinatorKeyPackages>,
    /// What removing it would take from this device, as its confirmation
    /// says.
    pub removal: CoordinatorPurge,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CordnWelcome {
    pub kp_ref: String,
    pub coordinator: String,
    pub group_id: Option<String>,
    pub group_name: String,
    pub inviter_pubkey: String,
    pub inviter_name: String,
    pub at_ms: i64,
    /// How many members the group has, the invited one included. `None`
    /// until the invitation has been read.
    pub member_count: Option<usize>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CordnJoinRequest {
    pub gid: String,
    pub group_name: String,
    pub requester_pk: String,
    pub requester_name: String,
    pub coordinator: String,
    pub kp_ref: Option<String>,
    pub at_ms: i64,
}

/// Non-sensitive Cordn account & inbox state synchronized to `AppState`.
/// It is cloned on every publish and prints with `Debug`, so the secret key
/// a backup's contents and the device pairing URI never go in it: see
/// [`Event::SecretKey`], [`Event::BackupExported`] and [`Event::PairingUri`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CordnSnapshot {
    pub pubkey_hex: String,
    pub npub: String,
    /// `true` when signing is delegated to an external NIP-46 bunker signer.
    pub is_remote_signer: bool,
    pub nip46_relays: Vec<String>,
    pub default_group_link: String,
    pub coordinators: Vec<CordnCoordinator>,
    pub discovery_relays: Vec<String>,
    pub search_relays: Vec<String>,
    /// How each relay used since sign-in is doing, by its address without a
    /// trailing slash. A relay that wasn't needed yet has no entry.
    pub relay_health: HashMap<String, RelayHealth>,
    pub blossom_servers: Vec<String>,
    pub call_servers: Vec<String>,
    pub call_service_active: String,
    pub admin_rooms: HashSet<String>,
    pub room_descriptions: HashMap<String, String>,
    /// What a group's details show, by room id.
    pub room_details: HashMap<String, CordnRoomDetails>,
    pub contacts: Vec<Contact>,
    /// What people's profile cards show besides their name and avatar, by
    /// their hex key in lower case. Only people whose profile has some of it.
    pub profile_cards: HashMap<String, CordnProfileCard>,
    pub welcomes: Vec<CordnWelcome>,
    pub join_requests: Vec<CordnJoinRequest>,
    /// The joins this account sent by link and still waits on.
    pub sent_join_requests: Vec<hushroom_cordn::store::SentJoinRequest>,
    pub answered_join_requests: usize,
    pub group_links: HashMap<String, String>,
    pub folders: FolderDoc,
    /// The private nicknames this account gave people, by hex public key.
    /// They stay on this device and are never published.
    pub petnames: Arc<std::collections::BTreeMap<String, String>>,
    pub multi_device_enabled: bool,
    /// Whether this device holds a pairing at all, on or off: unlinking it
    /// can be offered either way.
    pub multi_device_configured: bool,
    pub multi_device_last_synced: Option<i64>,
    /// Another device of the account moved a group on and its state never
    /// reached this one: sync with it has stopped, as when a new pairing
    /// code was made there (Cordn multi-device 11).
    pub multi_device_stopped: bool,
    /// When that was found, while it has not yet been shown over the chat.
    pub multi_device_stopped_unshown: Option<i64>,
    /// Whether the dev-mode panel stays open in Settings.
    pub multi_device_dev_mode: bool,
    /// What the dev-mode panel shows of this device's sync state, only
    /// while dev mode is on.
    pub multi_device_dev: Option<hushroom_cordn::runtime::MdDevInfo>,
    /// The last health check's result, or the error it ended with.
    pub md_health: Option<Result<hushroom_cordn::runtime::MdHealth, String>>,
    /// Whether a health check is running.
    pub md_health_running: bool,
    pub own_name: String,
    pub own_display_name: String,
    pub own_about: String,
    pub own_picture: Option<String>,
    pub own_nip05: Option<String>,
    pub own_banner: Option<String>,
    pub emoji_packs: Vec<EmojiPack>,
    pub user_gifs: Vec<UserGif>,
    pub custom_emoji_pictures: HashMap<String, Arc<Picture>>,
    pub active_calls: HashMap<String, CallAnnouncement>,
}

/// What a person's Nostr profile (kind 0) says besides their name and
/// picture.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CordnProfileCard {
    pub about: String,
    pub nip05: Option<String>,
    pub banner: Option<String>,
}

impl CordnProfileCard {
    fn of(details: &hushroom_cordn::nostr::profiles::ProfileDetails) -> Option<Self> {
        let given = |v: &Option<String>| {
            v.as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_owned)
        };
        let card = Self {
            about: given(&details.about).unwrap_or_default(),
            nip05: given(&details.nip05),
            banner: given(&details.banner),
        };
        (card != Self::default()).then_some(card)
    }
}

/// What the details of a group show besides its name, description and
/// members: where it lives and how far this device has followed it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CordnRoomDetails {
    pub gid: String,
    pub coordinator: String,
    pub coordinator_label: String,
    /// When this device made or joined the group, in seconds.
    pub created_at: i64,
    pub epoch: u64,
    pub join_epoch: u64,
    /// The last position of the group's stream this device knows of, and
    /// the last it has read.
    pub last_cursor: i64,
    pub fetch_cursor: i64,
    /// `active`, `left` or `removed`.
    pub status: String,
    /// The admins the group names, as hex keys. Empty when it names none,
    /// and every member may then add and remove people.
    pub admins: Vec<String>,
    /// Where in the stream the first message stands that this device could
    /// not read, while it has not followed the group again since.
    pub unread_from: Option<i64>,
    /// How many lines of the conversation say that something could not be
    /// read.
    pub sync_notices: usize,
    /// The group's icon and the address of its picture, as its settings
    /// hold them (Cordn spec/01 sections 5.4 and 5.5).
    pub icon: Option<String>,
    pub picture: Option<String>,
    /// Whether join requests with a valid key package are automatically admitted.
    pub auto_approve: bool,
    /// Whether a commit from this device that adds new members sends one
    /// message welcoming them.
    pub greet: bool,
    /// The greeting's own words; empty means the default naming the group.
    pub greet_text: String,
    /// The name the group's settings give it when it has one of its own
    /// (see [`own_group_name`]): none for a DM nobody has renamed.
    pub own_name: Option<String>,
}

/// Whether an icon is the word that marks a group as a voice channel and
/// not a mark to show.
pub fn is_voice_icon(icon: &str) -> bool {
    icon.eq_ignore_ascii_case("voice") || icon.eq_ignore_ascii_case("call") || icon == "🔊"
}

impl CordnRoomDetails {
    /// Whether the group's icon marks it as a voice channel.
    pub fn is_voice(&self) -> bool {
        self.icon.as_deref().is_some_and(is_voice_icon)
    }

    /// What to draw for the group's icon: one emoji, or one letter of a
    /// word. Nothing for a voice channel, whose icon is its marker.
    pub fn mark(&self) -> Option<String> {
        let icon = self.icon.as_deref()?.trim();
        if icon.is_empty() || is_voice_icon(icon) {
            return None;
        }
        let first = icon.chars().next()?;
        // An emoji may be several characters joined into one picture; a
        // word is cut to its first letter.
        let joined = icon.chars().count() <= 16 && !icon.chars().any(char::is_alphanumeric);
        Some(if joined {
            icon.to_owned()
        } else {
            first.to_uppercase().collect()
        })
    }

    /// The address to fetch the group's picture from, where it is one that
    /// is fetched: a web address. Anything else in the field is not shown.
    pub fn picture_url(&self) -> Option<&str> {
        let url = self.picture.as_deref()?.trim();
        (url.starts_with("https://") || url.starts_with("http://")).then_some(url)
    }
}

pub fn room_id(group_id_hex: &str) -> String {
    format!("{CORDN_PREFIX}{group_id_hex}")
}

pub fn parse_room(room: &str) -> Option<&str> {
    room.strip_prefix(CORDN_PREFIX).filter(|rest| {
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
    server
        .strip_prefix(SERVER_PREFIX)
        .filter(|rest| !rest.is_empty())
}

pub fn folder_room_id(folder_id: &str) -> String {
    format!("{FOLDER_PREFIX}{folder_id}")
}

pub fn parse_folder(room: &str) -> Option<&str> {
    room.strip_prefix(FOLDER_PREFIX)
        .filter(|rest| !rest.is_empty())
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
    item.strip_prefix(ITEM_PREFIX)
        .filter(|rest| !rest.is_empty())
}

/// What to tell the person when [`open`] fails. A locked store explains
/// itself in whole sentences and is shown as it is.
pub(crate) fn open_error_text(error: &RuntimeError) -> String {
    match error {
        RuntimeError::Store(hushroom_cordn::store::StoreError::Locked(why)) => why.clone(),
        other => other.to_string(),
    }
}

/// Open or sign into the Cordn runtime for `start`, in the account folder
/// the start names, and note it as the one a start resumes. A resume that
/// opens a folder holding another identity is refused before it is shown.
pub(crate) async fn open(
    root: &Path,
    start: &Start,
    transport: TransportOverride,
    events: &UnboundedSender<Event>,
) -> Result<Arc<AccountRuntime>, RuntimeError> {
    let runtime = open_start(root, start, transport, events).await?;
    if let Start::Restore { pubkey } = start
        && !runtime.pubkey_hex().eq_ignore_ascii_case(pubkey.trim())
    {
        return Err(RuntimeError::Invalid(
            "The account saved in this folder is not the one that was asked for.".into(),
        ));
    }
    accounts::note_last_account(root, &runtime.pubkey_hex());
    Ok(runtime)
}

async fn open_start(
    root: &Path,
    start: &Start,
    transport: TransportOverride,
    events: &UnboundedSender<Event>,
) -> Result<Arc<AccountRuntime>, RuntimeError> {
    let ev_tx = events.clone();
    let auth_cb: AuthUrlCallback = Arc::new(move |url| {
        let _ = ev_tx.send(Event::AuthUrl(url));
    });
    match start {
        Start::Restore { pubkey } => {
            let dir = accounts::target_dir(root, pubkey, true)?;
            AccountRuntime::open_existing_async(dir, transport, Some(auth_cb)).await
        }
        Start::Cordn(CordnStart::LoginSecret { secret }) => {
            let keys =
                NostrKeys::parse_secret(secret).map_err(|e| RuntimeError::Key(e.to_string()))?;
            let dir = accounts::target_dir(root, keys.public_key_hex(), false)?;
            AccountRuntime::from_keys(dir, keys, transport)
        }
        Start::Cordn(CordnStart::LoginNip46 { input }) => {
            let target = parse_bunker_or_nip05(input)
                .await
                .map_err(|e| RuntimeError::Key(e.to_string()))?;
            let client = Nip46Client::connect_bunker(target, Some(auth_cb))
                .await
                .map_err(|e| RuntimeError::Key(e.to_string()))?;
            let pubkey = client.session_config().user_pubkey;
            let dir = accounts::target_dir(root, &pubkey, false)?;
            AccountRuntime::login_nip46_client(dir, client, transport)
        }
        Start::Cordn(CordnStart::LoginNip46Session { session }) => {
            let client = Nip46Client::from_saved(session.clone(), Some(auth_cb))
                .await
                .map_err(|e| RuntimeError::Key(e.to_string()))?;
            let pubkey = client.session_config().user_pubkey;
            let dir = accounts::target_dir(root, &pubkey, false)?;
            AccountRuntime::login_nip46_client(dir, client, transport)
        }
        Start::Cordn(CordnStart::CreateIdentity { display_name }) => {
            let keys = NostrKeys::generate();
            let dir = accounts::target_dir(root, keys.public_key_hex(), false)?;
            let trimmed = display_name.trim();
            let rt = AccountRuntime::create_with_keys(
                dir,
                keys,
                (!trimmed.is_empty()).then_some(trimmed),
                transport,
            )?;
            if !trimmed.is_empty() {
                let details = ProfileDetails {
                    name: Some(trimmed.to_string()),
                    display_name: Some(trimmed.to_string()),
                    ..Default::default()
                };
                let _ = rt.publish_profile(&details).await;
            }
            Ok(rt)
        }
        Start::Cordn(CordnStart::RestoreBackup {
            backup_json,
            passphrase,
            secret_override,
        }) => {
            let prepared = AccountRuntime::prepare_backup_restore(
                backup_json,
                passphrase.as_deref(),
                secret_override.as_deref(),
            )?;
            let dir = accounts::target_dir(root, prepared.pubkey_hex(), false)?;
            AccountRuntime::restore_backup_prepared(dir, prepared, transport)
        }
    }
}

pub(crate) enum Wake {
    Runtime(Result<RuntimeEvent, RecvError>),
    Done(Done),
    Video(VideoNote),
    VoiceAudio(VideoNote),
}

pub(crate) enum Done {
    /// It is time to look at the calendar events coming up.
    Reminders,
    /// A timed mute may have ended: the rooms show unmuted again.
    MuteEnded,
    /// Groups' events, read again for the reminders: each group with all
    /// of its events, or none for a group this account is no longer in.
    Calendars(Vec<(String, Vec<hushroom_cordn::chat::calendar::EventCard>)>),
    PreviewReady {
        room: String,
        cache_key: String,
        picture: Option<Arc<Picture>>,
    },
    /// An own picture this device keeps no copy of: see [`MediaGate`].
    NotKept {
        room: String,
        cache_key: String,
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
    SharpLoaded {
        room: String,
        item: String,
        index: usize,
        side: u32,
        picture: Option<Arc<Picture>>,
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
    /// A coordinator's self-description as its answers last told it.
    CoordinatorServerInfo {
        pubkey: String,
        info: CoordinatorServerInfo,
    },
    InviteLink {
        room: String,
        link: Result<String, String>,
    },
    BackupExported {
        json: Result<SecretString, String>,
        path: PathBuf,
        encrypted: bool,
    },
    BackupImported {
        result: Result<hushroom_cordn::store::BackupMergeStats, String>,
    },
    PinsLoaded {
        room: String,
        result: Result<Vec<ChatMessage>, String>,
    },
    Searched {
        query: String,
        limit: u32,
        result: Result<(Vec<crate::chat::SearchHit>, u32), String>,
    },
    ExpressionsLoaded {
        packs: Vec<EmojiPack>,
        gifs: Vec<UserGif>,
    },
    StoredExpressionsHarvested(expressions::HarvestedExpressions),
    EmojiLoaded {
        shortcode: String,
        picture: Option<Arc<Picture>>,
    },
    FlushPreviews,
    RefreshSnapshot,
    /// What coordinators answered about the account's key packages.
    /// What coordinators hold of the account's key packages, with the
    /// number of the reading that found it: see `key_package_answers`.
    KeyPackages(u64, Vec<CoordinatorKeyPackages>),
    /// Linked devices were just enabled: the URI to pair the next one with.
    PairingReady(SecretString),
    /// The dev-mode health check's result, or the error it ended with.
    MdHealth(Result<hushroom_cordn::runtime::MdHealth, String>),
    OperationNotice(Option<String>),
}

const KEPT_PREVIEWS: usize = 128;
/// The most memory the kept previews' pictures take together. Sized to hold
/// the viewport plus both scroll-lookahead margins in image-dense rooms so
/// off-screen preloads never evict visible rows.
const KEPT_PREVIEW_BYTES: usize = 48 * 1024 * 1024;
/// Upper bound on a decoded timeline preview's RGBA bytes
/// (`PREVIEW_WIDTH * PREVIEW_HEIGHT * 4`), reserved against the keep budget
/// while a lookahead job has not decoded yet.
const MAX_PREVIEW_ITEM_BYTES: usize =
    (crate::chat::PREVIEW_WIDTH as usize) * (crate::chat::PREVIEW_HEIGHT as usize) * 4;
const MAX_EXPRESSION_ITEM_BYTES: usize = (crate::chat::EXPRESSION_PREVIEW_WIDTH as usize)
    * (crate::chat::EXPRESSION_PREVIEW_HEIGHT as usize)
    * 4;
const PREVIEW_CONCURRENCY: usize = 6;
const PREVIEW_MARGIN: usize = 20;
const INITIAL_PREVIEW_TAIL: usize = 16;
const EMOJI_CONCURRENCY: usize = 3;
const PREVIEW_BATCH_DELAY: std::time::Duration = std::time::Duration::from_millis(24);

#[derive(Clone)]
pub(super) enum PreviewJob {
    Encrypted { mref: MediaReference, key: Vec<u8> },
    Linked { media: MediaReference },
    /// A picture of this account's own, read from the copy this device
    /// keeps in its media cache and never fetched: see [`MediaGate`].
    Kept { mref: MediaReference },
}

/// Which previews are fetched as their row shows: all of them while
/// [`MediaPrivacy::auto_load`] is on, and otherwise only the pictures whose
/// Load button was pressed. Custom emoji have no button, so they wait while
/// it is off, as on cordn.net. Every job is still built, so a press knows
/// what to fetch.
///
/// A picture this account sent shows without a button while it is off, as
/// long as this device keeps its copy: Hushroom puts a file in its media
/// cache as it sends it, and reading that tells no server anything. One a
/// linked device sent, or whose copy was let go, waits like the rest.
pub(super) struct MediaGate {
    pub(super) privacy: MediaPrivacy,
    /// The cache keys of the pictures whose Load button was pressed. They
    /// stay loaded until the app closes.
    revealed: HashSet<String>,
    /// The cache keys of this account's pictures that this device was
    /// found to keep no copy of: they wait for their Load button.
    not_kept: HashSet<String>,
    /// The pictures waiting for their Load button in the rows last built,
    /// by item: each attachment's index and its preview's cache key.
    pub(super) held: HashMap<String, Vec<(usize, String)>>,
}

impl MediaGate {
    pub(super) fn new(privacy: MediaPrivacy) -> Self {
        Self {
            privacy,
            revealed: HashSet::new(),
            not_kept: HashSet::new(),
            held: HashMap::new(),
        }
    }

    /// Whether the preview with this cache key is fetched as it shows.
    pub(super) fn admits(&self, cache_key: &str) -> bool {
        self.privacy.auto_load || self.revealed.contains(cache_key)
    }

    /// Whether this job runs as its row shows: a fetch the gate admits, or
    /// a read of a kept copy that hasn't been found missing.
    pub(super) fn admits_job(&self, cache_key: &str, job: &PreviewJob) -> bool {
        match job {
            PreviewJob::Kept { .. } => !self.not_kept.contains(cache_key),
            _ => self.admits(cache_key),
        }
    }

    /// The job for a sealed picture of a message, and whether it waits for
    /// its Load button. `own` is whether this account sent the message.
    pub(super) fn encrypted_job(
        &self,
        cache_key: &str,
        own: bool,
        mref: MediaReference,
        key: Vec<u8>,
    ) -> (PreviewJob, bool) {
        if self.admits(cache_key) {
            return (PreviewJob::Encrypted { mref, key }, false);
        }
        if own && !mref.plaintext_hash_hex.is_empty() && !self.not_kept.contains(cache_key) {
            return (PreviewJob::Kept { mref }, false);
        }
        (PreviewJob::Encrypted { mref, key }, true)
    }

    /// This device keeps no copy of an own picture: it waits for its Load
    /// button from the next time its row is built.
    pub(super) fn not_kept(&mut self, cache_key: String) {
        self.not_kept.insert(cache_key);
    }

    /// The Load button of an item's attachment was pressed: its picture is
    /// fetched from now on. False when it wasn't waiting.
    pub(super) fn reveal(&mut self, item: &str, index: usize) -> bool {
        let Some(key) = self
            .held
            .get(item)
            .and_then(|held| held.iter().find(|(i, _)| *i == index))
            .map(|(_, key)| key.clone())
        else {
            return false;
        };
        self.revealed.insert(key)
    }
}

/// The previews to fetch for these rows, taken in `order`: those not
/// already here or on their way, and that the gate lets through. Those here
/// are marked as just used, so they stay.
#[cfg(test)]
pub(super) fn previews_to_fetch(
    rows: &[(String, Vec<String>, Vec<(String, PreviewJob)>)],
    order: impl IntoIterator<Item = usize>,
    previews: &mut PreviewCache,
    inflight: &HashSet<String>,
    gate: &MediaGate,
) -> Vec<(String, PreviewJob)> {
    previews_to_fetch_windowed(rows, order, std::iter::empty(), previews, inflight, gate)
}

/// Plans preview fetches across `visible_order` (on-screen + GPUI overdraw)
/// and `margin_order` (scroll lookahead):
/// - Every admitted item in `visible_order` is always queued, protected from
///   eviction while visible, and touched last so its LRU tick outranks all
///   lookahead entries.
/// - Off-screen `margin_order` items are admitted only while the combined
///   count and byte cost fit inside [`PreviewCache`]'s keep watermarks, so
///   lookahead downloads never over-subscribe the cache and thrash.
pub(super) fn previews_to_fetch_windowed(
    rows: &[(String, Vec<String>, Vec<(String, PreviewJob)>)],
    visible_order: impl IntoIterator<Item = usize>,
    margin_order: impl IntoIterator<Item = usize>,
    previews: &mut PreviewCache,
    inflight: &HashSet<String>,
    gate: &MediaGate,
) -> Vec<(String, PreviewJob)> {
    let keep_count = KEPT_PREVIEWS * 3 / 4;
    let keep_bytes = KEPT_PREVIEW_BYTES * 3 / 4;

    let mut wanted = Vec::new();
    let mut seen_wanted = HashSet::new();
    let mut budgeted = HashSet::new();
    let mut protected = HashSet::new();
    let mut visible_touch = Vec::new();
    let mut margin_touch = Vec::new();
    let mut planned_count = 0usize;
    let mut planned_bytes = 0usize;

    for row_ix in visible_order {
        let (_, present_keys, jobs) = &rows[row_ix];
        for key in present_keys {
            protected.insert(key.clone());
            if budgeted.insert(key.clone()) {
                planned_count += 1;
                planned_bytes = planned_bytes.saturating_add(previews.byte_cost(key));
                visible_touch.push(key.clone());
            }
        }
        for (cache_key, job) in jobs {
            if previews.peek(cache_key).is_some() {
                protected.insert(cache_key.clone());
                if budgeted.insert(cache_key.clone()) {
                    planned_count += 1;
                    planned_bytes = planned_bytes.saturating_add(previews.byte_cost(cache_key));
                    visible_touch.push(cache_key.clone());
                }
                continue;
            }
            if gate.admits_job(cache_key, job) {
                protected.insert(cache_key.clone());
                if budgeted.insert(cache_key.clone()) {
                    planned_count += 1;
                    planned_bytes = planned_bytes.saturating_add(previews.byte_cost(cache_key));
                }
                if !inflight.contains(cache_key) && seen_wanted.insert(cache_key.clone()) {
                    wanted.push((cache_key.clone(), job.clone()));
                }
            }
        }
    }

    let mut margin_full = false;
    for row_ix in margin_order {
        if margin_full {
            break;
        }
        let (_, present_keys, jobs) = &rows[row_ix];
        for key in present_keys {
            if budgeted.contains(key) {
                continue;
            }
            let cost = previews.byte_cost(key);
            if planned_count + 1 > keep_count || planned_bytes.saturating_add(cost) > keep_bytes {
                margin_full = true;
                break;
            }
            budgeted.insert(key.clone());
            planned_count += 1;
            planned_bytes = planned_bytes.saturating_add(cost);
            margin_touch.push(key.clone());
        }
        if margin_full {
            break;
        }
        for (cache_key, job) in jobs {
            if previews.peek(cache_key).is_some() {
                if budgeted.contains(cache_key) {
                    continue;
                }
                let cost = previews.byte_cost(cache_key);
                if planned_count + 1 > keep_count
                    || planned_bytes.saturating_add(cost) > keep_bytes
                {
                    margin_full = true;
                    break;
                }
                budgeted.insert(cache_key.clone());
                planned_count += 1;
                planned_bytes = planned_bytes.saturating_add(cost);
                margin_touch.push(cache_key.clone());
                continue;
            }
            if gate.admits_job(cache_key, job) {
                if !budgeted.contains(cache_key) {
                    let cost = previews.byte_cost(cache_key);
                    if planned_count + 1 > keep_count
                        || planned_bytes.saturating_add(cost) > keep_bytes
                    {
                        margin_full = true;
                        break;
                    }
                    budgeted.insert(cache_key.clone());
                    planned_count += 1;
                    planned_bytes = planned_bytes.saturating_add(cost);
                }
                if !inflight.contains(cache_key) && seen_wanted.insert(cache_key.clone()) {
                    wanted.push((cache_key.clone(), job.clone()));
                }
            }
        }
    }

    for key in margin_touch.iter().rev() {
        previews.touch(key);
    }
    for key in visible_touch.iter().rev() {
        previews.touch(key);
    }
    previews.set_protected(protected);

    wanted
}

#[derive(Default)]
pub(super) struct PreviewCache {
    entries: HashMap<String, PreviewCacheEntry>,
    protected: HashSet<String>,
    tick: u64,
    bytes: usize,
}

struct PreviewCacheEntry {
    tick: u64,
    bytes: usize,
    picture: Option<Arc<Picture>>,
}

impl PreviewCache {
    pub(super) fn peek(&self, key: &str) -> Option<&Option<Arc<Picture>>> {
        self.entries.get(key).map(|e| &e.picture)
    }

    pub(super) fn byte_cost(&self, key: &str) -> usize {
        if let Some(entry) = self.entries.get(key) {
            entry.bytes
        } else if key.starts_with("emoji:") {
            MAX_EXPRESSION_ITEM_BYTES
        } else {
            MAX_PREVIEW_ITEM_BYTES
        }
    }

    pub(super) fn set_protected(&mut self, keys: HashSet<String>) {
        self.protected = keys;
    }

    pub(super) fn clear_protected(&mut self) {
        self.protected.clear();
    }

    pub(super) fn touch(&mut self, key: &str) {
        if self.entries.contains_key(key) {
            self.tick += 1;
            if let Some(entry) = self.entries.get_mut(key) {
                entry.tick = self.tick;
            }
        }
    }

    pub(super) fn insert(&mut self, key: String, picture: Option<Arc<Picture>>) {
        self.tick += 1;
        let bytes = picture.as_deref().map_or(0, Picture::heap_bytes);
        if let Some(old) = self.entries.insert(
            key,
            PreviewCacheEntry {
                tick: self.tick,
                bytes,
                picture,
            },
        ) {
            self.bytes = self.bytes.saturating_sub(old.bytes);
        }
        self.bytes = self.bytes.saturating_add(bytes);
        if self.entries.len() <= KEPT_PREVIEWS && self.bytes <= KEPT_PREVIEW_BYTES {
            return;
        }
        // Down to three quarters of both, so the scan runs seldom; visible
        // protected keys and the newest entry stay.
        let keep = KEPT_PREVIEWS * 3 / 4;
        let keep_bytes = KEPT_PREVIEW_BYTES * 3 / 4;
        let mut oldest: Vec<(u64, String)> = self
            .entries
            .iter()
            .map(|(k, e)| (e.tick, k.clone()))
            .collect();
        oldest.sort_unstable_by_key(|(t, _)| *t);
        for (_, k) in oldest {
            if self.entries.len() <= 1 || (self.entries.len() <= keep && self.bytes <= keep_bytes) {
                break;
            }
            if self.protected.contains(&k) {
                continue;
            }
            if let Some(entry) = self.entries.remove(&k) {
                self.bytes = self.bytes.saturating_sub(entry.bytes);
            }
        }
    }
}

/// Active Cordn chat backend inside Hushroom's chat actor.
pub(crate) struct Cordn {
    runtime: Arc<AccountRuntime>,
    runtime_events: broadcast::Receiver<RuntimeEvent>,
    done_tx: UnboundedSender<Done>,
    done_rx: UnboundedReceiver<Done>,
    open_room: Option<String>,
    /// Which of the open room's stored messages its timeline is built from.
    open_window: TimelineWindow,
    group_links: HashMap<String, String>,
    previews: PreviewCache,
    /// Decoded `(width, height)` remembered per preview cache key so an
    /// attachment without `imeta` dimensions keeps a stable box height even
    /// if its pixel buffer is later evicted from [`PreviewCache`].
    preview_dimensions: HashMap<String, (u32, u32)>,
    visible_items: Option<(String, Vec<String>, bool)>,
    open_missing_previews: Vec<(String, Vec<String>, Vec<(String, PreviewJob)>)>,
    open_unread_hint: Option<String>,
    preview_queue: std::collections::VecDeque<(String, String, PreviewJob)>,
    preview_flush_scheduled: bool,
    dirty_preview_rooms: HashSet<String>,
    dirty_preview_snapshot: bool,
    /// The public pictures and videos shown with a message, by the message's
    /// event id: its attachments after its own files, in order, as the
    /// timeline last built them.
    linked_media: HashMap<String, Vec<MediaReference>>,
    /// The Nostr notes messages link to show as cards, looked up on relays.
    /// Off, they stay links and nothing is looked up.
    embedded_notes: bool,
    preview_inflight: HashSet<String>,
    media_gate: MediaGate,
    avatar_inflight: HashSet<String>,
    profile_inflight: HashSet<String>,
    /// What each coordinator's answers said about itself (CEP-35 tags), by
    /// its public key: observed, not polled for, and gone at restart.
    coordinator_info: HashMap<String, CoordinatorServerInfo>,
    watched_coordinators: HashSet<String>,
    /// The account's key packages by coordinator, as last asked, and the
    /// count that puts the askings in order.
    key_packages: key_package_answers::Answers,
    key_package_readings: key_package_answers::Readings,
    /// The dev-mode health check's last result, kept until the next one
    /// finishes or the pairing is unlinked.
    md_health: Option<Result<hushroom_cordn::runtime::MdHealth, String>>,
    md_health_running: bool,
    emoji_packs: Vec<EmojiPack>,
    user_gifs: Vec<UserGif>,
    custom_emoji_pictures: HashMap<String, Arc<Picture>>,
    /// Where each custom emoji and GIF known by shortcode comes from. None
    /// is fetched until it shows ([`Command::Expressions`]), and its file
    /// isn't kept: sending one fetches it again from here.
    expression_sources: HashMap<String, ExpressionSource>,
    /// Shortcodes whose fetch failed, not asked for again.
    expressions_failed: HashSet<String>,
    emoji_inflight: HashSet<String>,
    emoji_semaphore: Arc<tokio::sync::Semaphore>,
    /// Messages sent and not yet answered by their coordinator, by group:
    /// the timeline shows them as sending until the answer comes.
    sending: HashMap<String, Vec<MessageRecord>>,
    tasks: JoinSet<()>,
    /// The video playing in the open room, if any; see [`CordnVideo`].
    video: Option<CordnVideo>,
    /// How loud videos play, and whether muted, kept from one video to the next.
    video_sound: (f32, bool),
    /// The voice note playing in the open room, if any.
    voice_audio: Option<CordnVideo>,
    voice_playback: Option<VoicePlayback>,
    /// The number of the latest search of every conversation. A pass that
    /// finds another number here was overtaken, and stops.
    search_pass: Arc<std::sync::atomic::AtomicU64>,
    /// The number of the latest people search. A relay look that finds
    /// another number here was overtaken while it waited, and stops: one
    /// is started for every keystroke, but the relay is asked only when
    /// the typing rests.
    people_pass: Arc<std::sync::atomic::AtomicU64>,
    /// The calendar events coming up, to remind of before they start.
    reminders: reminders::Reminders,
    /// A look at the reminders is on its way sooner than the next regular
    /// one, since an event or an answer to one arrived.
    reminders_soon: bool,
    /// When the timed mute ending soonest ends, as a wait for it was last
    /// started; the room list is published again then.
    mute_ends_at: Option<i64>,
    /// Whether the room list carries each group's newest message.
    last_messages: bool,
    /// Each group's newest shown message as the chat list reads it, with
    /// the group's last cursor it was read at, so a list published again
    /// reads only the groups that moved.
    last_shown: std::sync::Mutex<HashMap<String, (i64, Option<rooms::LastShown>)>>,
}

/// Whether a message of this kind can change what a group's events are or
/// how this account answered them: an event, an answer, or a deletion,
/// which is how an event is cancelled.
fn reminders_read(kind: i32) -> bool {
    hushroom_cordn::chat::calendar::is_event_kind(kind)
        || kind == kinds::KIND_CALENDAR_RSVP
        || kind == kinds::KIND_DELETION
}

impl Cordn {
    /// Reminds of the events about to start. Groups whose events may have
    /// changed are read again first, away from this thread, since that
    /// reads all of a group's messages; the reminders follow when that is
    /// done.
    fn look_at_reminders(&mut self, events: &UnboundedSender<Event>) {
        self.reminders_soon = false;
        let stale = self.reminders.take_stale();
        if stale.is_empty() {
            self.remind(crate::clock::now_ms() / 1000, events);
            return;
        }
        let rt = self.runtime.clone();
        let done = self.done_tx.clone();
        self.tasks.spawn(async move {
            let read = stale
                .into_iter()
                .map(|gid| {
                    let active = matches!(
                        rt.store_group_info(&gid),
                        Ok(Some(group)) if group.status == "active"
                    );
                    let cards = if active {
                        rt.calendar(&gid).unwrap_or_default()
                    } else {
                        Vec::new()
                    };
                    (gid, cards)
                })
                .collect();
            let _ = done.send(Done::Calendars(read));
        });
    }

    /// Looks at the reminders in a moment and not at the next regular look,
    /// so that an event just posted, changed or answered shows in the list
    /// of every group's events without a wait. Asked again before that
    /// moment, it is still the one look: a group catching up brings many
    /// such messages at once.
    fn look_at_reminders_soon(&mut self) {
        if std::mem::replace(&mut self.reminders_soon, true) {
            return;
        }
        let done = self.done_tx.clone();
        self.tasks.spawn(async move {
            tokio::time::sleep(reminders::SOON).await;
            let _ = done.send(Done::Reminders);
        });
    }

    /// Tells the application the events of a group whose events were read
    /// again: those not cancelled, past ones too, each with the row of the
    /// conversation that shows it.
    fn publish_calendar(
        &self,
        gid: &str,
        cards: &[hushroom_cordn::chat::calendar::EventCard],
        own_pk: &str,
        profiles: &HashMap<String, ProfileRecord>,
        events: &UnboundedSender<Event>,
    ) {
        let listed = cards
            .iter()
            .map(|card| crate::calendar_event::Listed {
                event: Arc::new(calendar::event_view(card, own_pk, profiles)),
                item: item_id(&card.id),
            })
            .filter(|listed| !listed.event.cancelled)
            .collect();
        let _ = events.send(Event::Calendar {
            room: room_id(gid),
            events: listed,
        });
    }

    fn remind(&mut self, now: u64, events: &UnboundedSender<Event>) {
        for (gid, event) in self.reminders.due(now) {
            let _ = events.send(Event::Remind(crate::chat::Reminder {
                room: room_id(&gid),
                body: reminders::line(&event.title, event.start, now),
            }));
        }
    }

    /// Drops messages from those shown as sending: they arrived, or failed.
    fn forget_sending(&mut self, gid: &str, event_ids: &[String]) {
        if let Some(waiting) = self.sending.get_mut(gid) {
            waiting.retain(|message| !event_ids.contains(&message.event_id));
            if waiting.is_empty() {
                self.sending.remove(gid);
            }
        }
    }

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
            storage: "The Nostr key and SQLite state are encrypted on this device.",
        });
        let _ = events.send(Event::Sync(true));

        let mut custom_emoji_pictures = HashMap::new();
        for &sc in &BuiltInPack::NAMES {
            if let Some(bytes) = BuiltInPack::bytes(sc) {
                if let Some(pic) = decode_expression_preview(bytes) {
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
            open_window: TimelineWindow::opening(),
            sending: HashMap::new(),
            group_links: HashMap::new(),
            previews: PreviewCache::default(),
            preview_dimensions: HashMap::new(),
            visible_items: None,
            open_missing_previews: Vec::new(),
            open_unread_hint: None,
            preview_queue: std::collections::VecDeque::new(),
            preview_flush_scheduled: false,
            dirty_preview_rooms: HashSet::new(),
            dirty_preview_snapshot: false,
            linked_media: HashMap::new(),
            embedded_notes: crate::chat::starting_embedded_notes(),
            preview_inflight: HashSet::new(),
            media_gate: MediaGate::new(crate::chat::starting_media_privacy()),
            avatar_inflight: HashSet::new(),
            profile_inflight: HashSet::new(),
            coordinator_info: HashMap::new(),
            watched_coordinators: HashSet::new(),
            key_packages: key_package_answers::Answers::default(),
            key_package_readings: key_package_answers::Readings::default(),
            md_health: None,
            md_health_running: false,
            emoji_packs: vec![BuiltInPack::pack()],
            user_gifs: Vec::new(),
            custom_emoji_pictures,
            expression_sources: HashMap::new(),
            expressions_failed: HashSet::new(),
            emoji_inflight: HashSet::new(),
            emoji_semaphore: Arc::new(tokio::sync::Semaphore::new(EMOJI_CONCURRENCY)),
            tasks: JoinSet::new(),
            video: None,
            video_sound: (1.0, false),
            voice_audio: None,
            voice_playback: None,
            search_pass: Arc::default(),
            people_pass: Arc::default(),
            reminders: reminders::Reminders::default(),
            reminders_soon: false,
            mute_ends_at: None,
            last_messages: crate::chat::starting_last_messages(),
            last_shown: Default::default(),
        };

        this.spawn_stored_expressions_harvest();
        this.fetch_missing_group_profiles();
        this.fetch_missing_coordinator_profiles(true);
        this.fetch_missing_join_request_profiles();
        this.publish_lists(events);
        this.publish_snapshot(events);
        this.watch_mute_ends();
        this.ensure_coordinator_watches();

        // Publish own profile to discovery and coordinator relays if it has a display_name or name.
        let rt_profile = this.runtime.clone();
        this.tasks.spawn(async move {
            let own_pk = rt_profile.pubkey_hex();
            if let Ok(Some(rec)) = rt_profile.store_profile(&own_pk) {
                if rec.details.display_name.is_some() || rec.details.name.is_some() {
                    let _ = rt_profile.publish_profile(&rec.details).await;
                }
            }
        });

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
            let mut guard = AbortOnDrop(rt_md.start_multi_device_follow());
            let _ = (&mut guard.0).await;
        });

        // The settings show how each relay is doing, so a change in that
        // sends the snapshot again; a burst of them, as at sign-in, once.
        let mut relay_changes = this.runtime.relay_status_changes();
        let done_relays = this.done_tx.clone();
        this.tasks.spawn(async move {
            while relay_changes.changed().await.is_ok() {
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                relay_changes.borrow_and_update();
                if done_relays.send(Done::RefreshSnapshot).is_err() {
                    break;
                }
            }
        });

        // Reminders of calendar events: every group's events are read once
        // now, and from then on a group's when they may have changed.
        if let Ok(groups) = this.runtime.store_group_infos() {
            for group in groups {
                this.reminders.touch(&group.gid);
            }
        }
        let done_reminders = this.done_tx.clone();
        this.tasks.spawn(async move {
            let mut interval = tokio::time::interval(reminders::CHECK_EVERY);
            loop {
                interval.tick().await;
                if done_reminders.send(Done::Reminders).is_err() {
                    break;
                }
            }
        });

        // Kick off initial background sync + periodic inbox & group catch-up.
        let rt = this.runtime.clone();
        let done_sync = this.done_tx.clone();
        let readings = this.key_package_readings.clone();
        this.tasks.spawn(async move {
            // The tip first: the key package another device of the account
            // published is taken in before the coordinators are asked, so
            // it is not taken for a stranger's (Cordn multi-device 11.5).
            // Ten seconds at most, as the streams wait for it: the tip is
            // read again on the multi-device sync.
            if rt.md_config().map(|c| c.enabled).unwrap_or(false) {
                let _ = tokio::time::timeout(
                    std::time::Duration::from_secs(10),
                    rt.reconcile_tip(),
                )
                .await;
            }
            let _ = rt.reconcile_all_coordinators().await;
            let reading = readings.begin();
            let _ = done_sync.send(Done::KeyPackages(
                reading,
                rt.key_packages_everywhere().await,
            ));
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
            wake = next_video(&mut self.voice_audio) => Wake::VoiceAudio(wake),
        }
    }

    pub(crate) async fn handle(&mut self, wake: Wake, events: &UnboundedSender<Event>) {
        while self.tasks.try_join_next().is_some() {}
        match wake {
            Wake::Runtime(Ok(ev)) => match ev {
                RuntimeEvent::GroupUpdated { gid } => {
                    // Joined or left: its events start or stop counting.
                    self.reminders.touch(&gid);
                    self.ensure_coordinator_watches();
                    self.fetch_missing_profiles_for_group(&gid);
                    self.publish_lists(events);
                    self.publish_snapshot(events);
                    let rid = room_id(&gid);
                    if self.open_room.as_deref() == Some(rid.as_str()) {
                        self.publish_room(&rid, events);
                    }
                }
                RuntimeEvent::MessagePending { gid, message } => {
                    self.sending.entry(gid.clone()).or_default().push(message);
                    let rid = room_id(&gid);
                    if self.open_room.as_deref() == Some(rid.as_str()) {
                        self.publish_timeline(&rid, events);
                    }
                }
                RuntimeEvent::MessageFailed { gid, event_id } => {
                    self.forget_sending(&gid, std::slice::from_ref(&event_id));
                    let rid = room_id(&gid);
                    if self.open_room.as_deref() == Some(rid.as_str()) {
                        self.publish_timeline(&rid, events);
                    }
                }
                RuntimeEvent::MessagesAdded { gid, messages } => {
                    let arrived: Vec<String> =
                        messages.iter().map(|m| m.event_id.clone()).collect();
                    self.forget_sending(&gid, &arrived);
                    if messages.iter().any(|m| reminders_read(m.kind)) {
                        self.reminders.touch(&gid);
                        self.look_at_reminders_soon();
                    }
                    let rid = room_id(&gid);
                    let is_open = self.open_room.as_deref() == Some(rid.as_str());
                    let following = is_open && self.visible_items.as_ref().is_some_and(|v| v.2);
                    if following {
                        let _ = self.runtime.mark_group_read(&gid);
                    }
                    self.publish_lists(events);
                    self.publish_snapshot(events);
                    let chess_msgs: Vec<_> =
                        messages.iter().filter(|m| m.kind == KIND_CHESS).collect();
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
                    if is_open {
                        self.publish_timeline(&rid, events);
                        if following && self.runtime.md_config().map(|c| c.enabled).unwrap_or(false) {
                            let rt = self.runtime.clone();
                            self.tasks.spawn(async move {
                                let _ = rt.sync_read_marks().await;
                            });
                        }
                    }
                    let own_pk = self.runtime.pubkey_hex();
                    if let Some((last, activity)) = messages.iter().rev().find_map(|m| {
                        m.activity(&own_pk).map(|activity| (m, activity))
                    }) {
                        let profiles = self.profile_map();
                        let author = display_author(&last.sender, &profiles);
                        let avatar = profiles
                            .get(&last.sender)
                            .and_then(|p| p.details.picture.clone())
                            .filter(|s| !s.is_empty());
                        let mention = activity == Activity::Mention;
                        let body = if activity == Activity::Reaction {
                            notification_text(&format!("Reacted {} to your message", last.content))
                        } else if last.kind == KIND_CHESS {
                            parse_chess_nip64(&last.content, &last.tags)
                                .alt
                                .unwrap_or_else(|| "Chess (NIP-64)".to_owned())
                        } else if hushroom_cordn::chat::calendar::is_event_kind(last.kind) {
                            // An event's text is its description; its title
                            // is what says what it is.
                            hushroom_cordn::chat::calendar::parse_event(
                                last.kind,
                                &last.content,
                                &last.tags,
                            )
                            .map_or_else(
                                || calendar::event_line("Calendar event"),
                                |event| calendar::event_line(&event.title),
                            )
                        } else {
                            notification_text(&snippets::readable(&last.content, &profiles))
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
                    self.fetch_missing_coordinator_profiles(false);
                    self.ensure_coordinator_watches();
                    self.publish_lists(events);
                    self.publish_snapshot(events);
                    // Another device may have muted something for a while.
                    self.watch_mute_ends();
                }
                RuntimeEvent::CoordinatorServerInfo { pubkey } => {
                    let rt = self.runtime.clone();
                    let done_tx = self.done_tx.clone();
                    self.tasks.spawn(async move {
                        let info = rt.coordinator_server_info(&pubkey).await;
                        let _ = done_tx.send(Done::CoordinatorServerInfo { pubkey, info });
                    });
                }
                RuntimeEvent::ProfilesUpdated(pks) => {
                    let mut pics = Vec::new();
                    for pk in &pks {
                        if let Ok(Some(rec)) = self.runtime.store_profile(pk) {
                            if let Some(pic) = rec.details.picture.filter(|s| !s.is_empty()) {
                                pics.push(pic);
                            }
                        }
                    }
                    if !pics.is_empty() {
                        self.fetch_pictures(pics);
                    }
                    self.fetch_missing_join_request_profiles();
                    self.publish_lists(events);
                    self.publish_snapshot(events);
                    if let Some(open) = self.open_room.clone() {
                        self.publish_room(&open, events);
                    }
                }
                RuntimeEvent::WelcomesUpdated
                | RuntimeEvent::JoinRequestsUpdated => {
                    self.fetch_missing_join_request_profiles();
                    self.publish_lists(events);
                    self.publish_snapshot(events);
                    if let Some(open) = self.open_room.clone() {
                        self.publish_room(&open, events);
                    }
                }
                RuntimeEvent::SentJoinRequestsUpdated => {
                    self.publish_snapshot(events);
                }
                RuntimeEvent::RequestedRoomJoined { gid } => {
                    self.publish_lists(events);
                    self.publish_snapshot(events);
                    let _ = events.send(Event::RequestedRoomJoined(room_id(&gid)));
                }
                RuntimeEvent::Notice(msg) => {
                    let _ = events.send(Event::Error(msg));
                }
                // Another device's key package came in: a question about
                // one found elsewhere may be answered already.
                RuntimeEvent::KeyPackagesChanged => {
                    let rt = self.runtime.clone();
                    let done_tx = self.done_tx.clone();
                    let readings = self.key_package_readings.clone();
                    self.tasks.spawn(async move {
                        let reading = readings.begin();
                        let _ = done_tx.send(Done::KeyPackages(
                            reading,
                            rt.key_packages_everywhere().await,
                        ));
                    });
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
            Wake::VoiceAudio(note) => {
                if let Some(playback) = &mut self.voice_audio {
                    playback.handle(note);
                    if let Some(vp) = &mut self.voice_playback {
                        vp.loading = playback.video.loading;
                        vp.playing = playback.video.playing;
                        vp.error = playback.video.error.clone();
                    }
                    if playback.video.ended {
                        self.voice_audio = None;
                        if let Some(vp) = &mut self.voice_playback {
                            vp.playing = false;
                        }
                    }
                    let _ = events.send(Event::VoiceMessage(self.voice_playback.clone()));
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
                        self.dirty_preview_snapshot = true;
                    }
                    let mut in_open_window = false;
                    for (_, present, jobs) in &mut self.open_missing_previews {
                        let before = jobs.len();
                        jobs.retain(|(k, _)| k != &cache_key);
                        if jobs.len() < before {
                            present.push(cache_key.clone());
                            in_open_window = true;
                        }
                    }
                    if let Some(ref pic) = picture
                        && pic.width > 0
                        && pic.height > 0
                    {
                        self.preview_dimensions
                            .insert(cache_key.clone(), (pic.width, pic.height));
                    }
                    self.previews.insert(cache_key, picture);
                    self.pump_preview_queue();
                    if self.open_room.as_deref() == Some(room.as_str()) && in_open_window {
                        self.dirty_preview_rooms.insert(room);
                    }
                    if self.dirty_preview_snapshot || !self.dirty_preview_rooms.is_empty() {
                        if self.preview_inflight.is_empty()
                            && self.preview_queue.is_empty()
                            && self.emoji_inflight.is_empty()
                        {
                            self.flush_previews_now(events);
                        } else {
                            self.schedule_preview_flush();
                        }
                    }
                }
                Done::NotKept { room, cache_key } => {
                    self.preview_inflight.remove(&cache_key);
                    self.media_gate.not_kept(cache_key);
                    self.pump_preview_queue();
                    // Built again, its row shows the Load button.
                    if self.open_room.as_deref() == Some(room.as_str()) {
                        self.dirty_preview_rooms.insert(room);
                        self.schedule_preview_flush();
                    }
                }
                Done::PollPosted { room, result } => {
                    let _ = events.send(Event::PollPosted { room, result });
                }
                Done::SharpLoaded {
                    room,
                    item,
                    index,
                    side,
                    picture,
                } => {
                    let _ = events.send(Event::SharpImage {
                        room,
                        item,
                        index,
                        side,
                        picture,
                    });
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
                Done::CoordinatorServerInfo { pubkey, info } => {
                    let pk = pubkey.trim().to_ascii_lowercase();
                    if self.coordinator_info.get(&pk) != Some(&info) {
                        self.coordinator_info.insert(pk, info);
                        self.publish_lists(events);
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
                Done::BackupExported {
                    json,
                    path,
                    encrypted,
                } => {
                    let result = json.and_then(|content| {
                        if let Some(parent) = path.parent() {
                            std::fs::create_dir_all(parent)
                                .map_err(|e| format!("Couldn't create backup folder: {e}"))?;
                        }
                        std::fs::write(&path, content.expose())
                            .map_err(|e| format!("Couldn't write backup file: {e}"))?;
                        Ok(crate::chat::BackupFile { path, encrypted })
                    });
                    let _ = events.send(Event::BackupExported { result });
                }
                Done::BackupImported { result } => {
                    let _ = events.send(Event::BackupImported {
                        result: result.map(|st| (st.coordinators, st.groups, st.messages)),
                    });
                }
                Done::PinsLoaded { room, result } => {
                    let _ = events.send(Event::Pins { room, result });
                }
                Done::Searched {
                    query,
                    limit,
                    result,
                } => {
                    let _ = events.send(Event::SearchResults {
                        query,
                        limit,
                        result,
                    });
                }
                Done::ExpressionsLoaded { packs, gifs } => {
                    self.merge_expressions(packs, gifs);
                    self.publish_snapshot(events);
                }
                Done::StoredExpressionsHarvested(harvested) => {
                    self.apply_harvested_expressions(harvested);
                }
                Done::EmojiLoaded { shortcode, picture } => {
                    self.emoji_inflight.remove(&shortcode);
                    if picture.is_none() {
                        self.expressions_failed.insert(shortcode.clone());
                    }
                    if let Some(pic) = picture {
                        self.custom_emoji_pictures.insert(shortcode, pic);
                        self.dirty_preview_snapshot = true;
                        if let Some(open) = self.open_room.clone() {
                            self.dirty_preview_rooms.insert(open);
                        }
                        if self.emoji_inflight.is_empty()
                            && self.preview_inflight.is_empty()
                            && self.preview_queue.is_empty()
                        {
                            self.flush_previews_now(events);
                        } else {
                            self.schedule_preview_flush();
                        }
                    }
                }
                Done::FlushPreviews => {
                    self.flush_previews_now(events);
                }
                Done::RefreshSnapshot => {
                    self.publish_lists(events);
                    self.publish_snapshot(events);
                }
                Done::Reminders => self.look_at_reminders(events),
                Done::MuteEnded => {
                    self.mute_ends_at = None;
                    self.publish_lists(events);
                    self.publish_snapshot(events);
                    self.watch_mute_ends();
                }
                Done::Calendars(read) => {
                    let now = crate::clock::now_ms() / 1000;
                    let own_pk = self.runtime.pubkey_hex();
                    let profiles = self.profile_map();
                    for (gid, cards) in read {
                        self.reminders.set(&gid, &cards, &own_pk, now);
                        self.publish_calendar(&gid, &cards, &own_pk, &profiles, events);
                    }
                    self.remind(now, events);
                }
                Done::KeyPackages(reading, answers) => {
                    for answer in answers {
                        self.key_packages.keep(reading, answer);
                    }
                    self.publish_snapshot(events);
                }
                Done::PairingReady(uri) => {
                    let _ = events.send(Event::PairingUri(Some(uri)));
                }
                Done::MdHealth(result) => {
                    self.md_health = Some(result);
                    self.md_health_running = false;
                    self.publish_snapshot(events);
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
        // Let the aborted work finish unwinding before the session is
        // reported over, so nothing it held outlives the account.
        while self.tasks.join_next().await.is_some() {}
        self.runtime.shutdown().await;
    }

    pub(super) fn schedule_open_previews(&mut self) {
        let Some(room) = self.open_room.clone() else {
            self.previews.clear_protected();
            self.preview_queue.clear();
            return;
        };
        let n = self.open_missing_previews.len();
        if n == 0 {
            self.previews.clear_protected();
            self.preview_queue.clear();
            return;
        }

        let (vis_start, vis_end, at_end) = if let Some((vis_room, items, at_end)) =
            &self.visible_items
            && vis_room == &room
            && let (Some(first_id), Some(last_id)) = (items.first(), items.last())
        {
            let first_pos = self
                .open_missing_previews
                .iter()
                .position(|(item, _, _)| item == first_id);
            let last_pos = self
                .open_missing_previews
                .iter()
                .position(|(item, _, _)| item == last_id);
            match (first_pos, last_pos) {
                (Some(a), Some(b)) => (a.min(b), a.max(b), *at_end),
                (Some(p), None) | (None, Some(p)) => {
                    (p.saturating_sub(4), (p + 8).min(n - 1), *at_end)
                }
                (None, None) => (n.saturating_sub(INITIAL_PREVIEW_TAIL), n - 1, *at_end),
            }
        } else if let Some(ref unread_item) = self.open_unread_hint
            && let Some(pos) = self
                .open_missing_previews
                .iter()
                .position(|(item, _, _)| item == unread_item)
        {
            (
                pos.saturating_sub(4),
                (pos + INITIAL_PREVIEW_TAIL).min(n - 1),
                false,
            )
        } else {
            (n.saturating_sub(INITIAL_PREVIEW_TAIL), n - 1, true)
        };

        let mut visible_order = Vec::with_capacity(vis_end - vis_start + 1);
        let mut margin_order = Vec::with_capacity(2 * PREVIEW_MARGIN);
        if at_end {
            visible_order.extend((vis_start..=vis_end).rev());
            for d in 1..=PREVIEW_MARGIN {
                if let Some(above) = vis_start.checked_sub(d) {
                    margin_order.push(above);
                }
                let below = vis_end + d;
                if below < n {
                    margin_order.push(below);
                }
            }
        } else {
            visible_order.extend(vis_start..=vis_end);
            for d in 1..=PREVIEW_MARGIN {
                let below = vis_end + d;
                if below < n {
                    margin_order.push(below);
                }
                if let Some(above) = vis_start.checked_sub(d) {
                    margin_order.push(above);
                }
            }
        }

        self.preview_queue.clear();
        let wanted = previews_to_fetch_windowed(
            &self.open_missing_previews,
            visible_order,
            margin_order,
            &mut self.previews,
            &self.preview_inflight,
            &self.media_gate,
        );
        for (cache_key, job) in wanted {
            self.preview_queue.push_back((room.clone(), cache_key, job));
        }
        self.pump_preview_queue();
    }

    pub(super) fn pump_preview_queue(&mut self) {
        while self.preview_inflight.len() < PREVIEW_CONCURRENCY {
            let Some((room, cache_key, job)) = self.preview_queue.pop_front() else {
                break;
            };
            if self.previews.peek(&cache_key).is_some()
                || !self.preview_inflight.insert(cache_key.clone())
            {
                continue;
            }
            let rt = self.runtime.clone();
            let done_tx = self.done_tx.clone();
            self.tasks.spawn(async move {
                let bytes = match job {
                    PreviewJob::Encrypted { mref, key } => rt.download_media(&mref, &key).await,
                    PreviewJob::Linked { media } => rt.download_linked_media(&media).await,
                    PreviewJob::Kept { mref } => match rt.kept_media(&mref).await {
                        Ok(Some(bytes)) => Ok(bytes),
                        _ => {
                            let _ = done_tx.send(Done::NotKept { room, cache_key });
                            return;
                        }
                    },
                };
                // A message's custom emoji shows at expression size.
                let expression = cache_key.starts_with("emoji:");
                let picture = match bytes {
                    Ok(bytes) => tokio::task::spawn_blocking(move || {
                        if expression {
                            decode_expression_preview(&bytes)
                        } else {
                            decode_preview(&bytes)
                        }
                    })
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
    }

    pub(super) fn schedule_preview_flush(&mut self) {
        if self.preview_flush_scheduled {
            return;
        }
        self.preview_flush_scheduled = true;
        let done_tx = self.done_tx.clone();
        self.tasks.spawn(async move {
            tokio::time::sleep(PREVIEW_BATCH_DELAY).await;
            let _ = done_tx.send(Done::FlushPreviews);
        });
    }

    fn flush_previews_now(&mut self, events: &UnboundedSender<Event>) {
        self.preview_flush_scheduled = false;
        if std::mem::take(&mut self.dirty_preview_snapshot) {
            self.publish_snapshot(events);
        }
        let rooms: Vec<String> = self.dirty_preview_rooms.drain().collect();
        for room in rooms {
            if self.open_room.as_deref() == Some(room.as_str()) {
                self.publish_timeline(&room, events);
            }
        }
    }

    fn fetch_missing_profiles_for_group(&mut self, gid: &str) {
        let Ok(Some(group)) = self.runtime.store_group(gid) else {
            return;
        };
        if group.status != "active" {
            return;
        }
        let profiles = self.profile_map();
        let own_pk = self.runtime.pubkey_hex();
        let mut missing = Vec::new();
        for pk in group_member_pubkeys(&group) {
            let low = pk.to_ascii_lowercase();
            if !low.eq_ignore_ascii_case(&own_pk)
                && !profiles.contains_key(&low)
                && !profiles.contains_key(&pk)
                && self.profile_inflight.insert(low.clone())
            {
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
        if let Some((author_pk, _)) = parse_user_target(HUSHROOM_AUTHOR_NPUB) {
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

    fn fetch_missing_join_request_profiles(&mut self) {
        let profiles = self.profile_map();
        let own_pk = self.runtime.pubkey_hex();
        let mut missing = Vec::new();
        if let Ok(reqs) = self.runtime.store_pending_join_requests() {
            for r in reqs {
                let low = r.requester_pk.to_ascii_lowercase();
                if !low.eq_ignore_ascii_case(&own_pk)
                    && !profiles.contains_key(&low)
                    && !profiles.contains_key(&r.requester_pk)
                    && self.profile_inflight.insert(low.clone())
                {
                    missing.push(low);
                }
            }
        }
        if let Ok(welcomes) = self.runtime.store_pending_welcomes() {
            for w in welcomes {
                if let Some(sender_pk) = w.sender_pk {
                    let low = sender_pk.to_ascii_lowercase();
                    if !low.is_empty()
                        && !low.eq_ignore_ascii_case(&own_pk)
                        && !profiles.contains_key(&low)
                        && !profiles.contains_key(&sender_pk)
                        && self.profile_inflight.insert(low.clone())
                    {
                        missing.push(low);
                    }
                }
            }
        }
        if !missing.is_empty() {
            let rt = self.runtime.clone();
            self.tasks.spawn(async move {
                let _ = rt.fetch_profiles(&missing).await;
            });
        }
    }

    /// Fetches profile metadata for coordinators that have no usable picture
    /// cached, so their profile picture can appear as the server icon. At
    /// session start `refresh` queues every coordinator: cordn.net refetches
    /// them each session, which is how a coordinator's changed picture
    /// replaces a stale cached one.
    fn fetch_missing_coordinator_profiles(&mut self, refresh: bool) {
        let profiles = self.profile_map();
        let mut coordinator_keys: Vec<String> = self
            .runtime
            .store_coordinators()
            .unwrap_or_default()
            .into_iter()
            .map(|coordinator| coordinator.pubkey.trim().to_ascii_lowercase())
            .chain(
                self.runtime
                    .store_snapshot_groups()
                    .unwrap_or_default()
                    .into_iter()
                    .map(|group| group.coordinator_pubkey.trim().to_ascii_lowercase()),
            )
            .collect();
        coordinator_keys.sort();
        coordinator_keys.dedup();
        let mut missing = Vec::new();
        for pk in coordinator_keys {
            if pk.len() != 64 {
                continue;
            }
            let has_picture = profiles
                .get(&pk)
                .and_then(|profile| profile.details.picture.as_deref())
                .map(str::trim)
                .is_some_and(|url| url.starts_with("https://") || url.starts_with("http://"));
            if (refresh || !has_picture) && self.profile_inflight.insert(pk.clone()) {
                missing.push(pk);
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
        // Avatars, group pictures and banners: none with them turned off.
        if !self.media_gate.privacy.avatars {
            return;
        }
        let own = self
            .runtime
            .store_profile(&self.runtime.pubkey_hex())
            .ok()
            .flatten()
            .and_then(|p| p.details.picture);
        let dir = self.runtime.data_dir();
        for (url, keep_in) in pictures_to_fetch(true, urls, own.as_deref(), &dir) {
            if !self.avatar_inflight.insert(url.clone()) {
                continue;
            }
            tracing::debug!(%url, "fetching picture");
            let rt = self.runtime.clone();
            let done_tx = self.done_tx.clone();
            self.tasks.spawn(async move {
                let picture = match rt.blossom_client().fetch(&url).await {
                    Ok(bytes) if bytes.len() <= PREVIEW_MAX_BYTES => {
                        let fetched = url.clone();
                        tokio::task::spawn_blocking(move || {
                            picture_fetched(&fetched, &bytes, keep_in.as_deref())
                        })
                        .await
                        .ok()
                        .flatten()
                        .map(Arc::new)
                    }
                    Ok(bytes) => {
                        tracing::debug!(%url, bytes = bytes.len(), "picture too large to preview");
                        None
                    }
                    Err(e) => {
                        tracing::debug!(%url, %e, "picture fetch failed");
                        None
                    }
                };
                if picture.is_none() {
                    tracing::debug!(%url, "no picture to show for this address");
                }
                let _ = done_tx.send(Done::PictureFetched { url, picture });
            });
        }
    }

    fn profile_map(&self) -> HashMap<String, ProfileRecord> {
        let mut profiles = self.runtime.store_profiles().unwrap_or_default();
        if let Ok(petnames) = self.runtime.store_petnames() {
            for (pk, petname) in petnames {
                if !petname.is_empty() {
                    let entry = profiles.entry(pk.clone()).or_insert_with(|| ProfileRecord {
                        pubkey: pk,
                        details: Default::default(),
                        updated_at: 0,
                    });
                    entry.details.display_name = Some(petname);
                }
            }
        }
        profiles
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
}

/// Which of `urls` a fetch of pictures asks for, with avatars on or not:
/// the web addresses, none with avatars off. The account's own picture
/// `own` comes with the account folder `dir` to keep a small copy of it in
/// for the sign-in screen, until one is kept (see `own_picture`).
fn pictures_to_fetch(
    avatars: bool,
    urls: Vec<String>,
    own: Option<&str>,
    dir: &Path,
) -> Vec<(String, Option<PathBuf>)> {
    if !avatars {
        return Vec::new();
    }
    urls.into_iter()
        .filter(|url| url.starts_with("http://") || url.starts_with("https://"))
        .map(|url| {
            let keep_in = own_picture::keep_in(dir, own, &url);
            (url, keep_in)
        })
        .collect()
}

/// The picture fetched from `url`, decoded for showing, with a small copy
/// kept in `keep_in` first when that is given.
fn picture_fetched(url: &str, bytes: &[u8], keep_in: Option<&Path>) -> Option<Picture> {
    if let Some(dir) = keep_in
        && let Err(error) = own_picture::keep(dir, url, bytes)
    {
        tracing::debug!(%error, "the own picture was not kept for sign-in");
    }
    decode_preview(bytes)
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
            && rem
                .get(..6)
                .is_some_and(|p| p.eq_ignore_ascii_case("nostr:"))
        {
            let after = &rem[6..];
            let hrp_len = if after
                .get(..9)
                .is_some_and(|p| p.eq_ignore_ascii_case("nprofile1"))
            {
                Some(9)
            } else if after
                .get(..5)
                .is_some_and(|p| p.eq_ignore_ascii_case("npub1"))
            {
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
        .map(|cg| {
            cg.members()
                .into_iter()
                .map(|(_, pk)| pk)
                .collect::<Vec<_>>()
        })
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

fn coordinator_summary(c: &CoordinatorRecord) -> CordnCoordinator {
    let lbl = c.label.trim();
    CordnCoordinator {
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
        key_packages: None,
        removal: CoordinatorPurge::default(),
    }
}

fn welcome_summary(w: &WelcomeRecord, profiles: &HashMap<String, ProfileRecord>) -> CordnWelcome {
    let inviter_pk = w.sender_pk.clone().unwrap_or_default();
    let name = w.group_name.clone().filter(|s| !s.trim().is_empty());
    CordnWelcome {
        kp_ref: w.kp_ref.clone(),
        coordinator: w.coordinator.clone(),
        group_id: w.gid.clone(),
        // The name the group carries comes first, so a named group of two
        // says its name. Hushroom starts a direct message as a group of two
        // without one.
        group_name: if let Some(name) = name {
            name
        } else if w.member_count == Some(2) {
            "Direct Message".into()
        } else if w.gid.is_some() {
            "Unnamed Group".into()
        } else {
            // Not read: its key package is gone, or it is damaged.
            "Group Invitation".into()
        },
        inviter_name: if inviter_pk.is_empty() {
            "Coordinator Invite".into()
        } else {
            display_author(&inviter_pk, profiles)
        },
        inviter_pubkey: inviter_pk,
        at_ms: w.at_ms,
        member_count: w.member_count,
    }
}

fn join_request_summary(
    r: &JoinRequestRecord,
    group_names: &HashMap<String, String>,
    profiles: &HashMap<String, ProfileRecord>,
) -> CordnJoinRequest {
    CordnJoinRequest {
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

/// What cordn.net writes as the name of a direct chat it opens: this prefix
/// and the other person's key. It names nobody to show.
const DIRECT_CHAT_NAME_PREFIX: &str = ":direct_chat:";

/// The name a group's settings give it, when it is one of its own: not empty
/// and not the marker of a direct chat. A DM with none is named after the
/// other person, as on cordn.net, and once someone renames it, by its name.
pub(crate) fn own_group_name(name: &str) -> Option<String> {
    let name = name.trim();
    (!name.is_empty() && !name.starts_with(DIRECT_CHAT_NAME_PREFIX)).then(|| name.to_owned())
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

/// Why an attachment could not go up, in words that say what happened:
/// when every Blossom server refused it for size, how big it is against
/// the largest limit any of them advertised.
fn attachment_failure_message(filename: &str, bytes: u64, detail: &str) -> String {
    let size = crate::chat::file_size(bytes);
    if detail.contains("will not take a file this big") {
        let hint = "Settings can point Hushroom at a server that takes bigger files.";
        if let Some(limit) = hushroom_cordn::blossom::BlossomClient::advertised_size_limit(detail) {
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
        wire_json: tag_val("hushroom-chess"),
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
        assert!(
            !message.contains("Check Blossom/relay connection"),
            "{message}"
        );
    }

    #[test]
    fn network_failures_keep_the_connection_hint() {
        let message =
            super::attachment_failure_message("clip.mp4", 54_000_000, "Could not reach server");
        assert!(
            message.contains("Check Blossom/relay connection"),
            "{message}"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hushroom_cordn::codec::envelope::Envelope;

    /// Fetching pictures keeps a copy of the account's own one, and of no
    /// other, once, and nothing with avatars off.
    #[test]
    fn a_fetch_keeps_only_the_own_picture_once() {
        let dir = tempfile::tempdir().unwrap();
        let own = "https://example.com/me.png";
        let other = "https://example.com/them.png";
        let urls = || vec![own.to_owned(), other.to_owned(), "emoji:x".to_owned()];
        let png = {
            let mut out = Vec::new();
            image::DynamicImage::new_rgba8(8, 8)
                .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
                .unwrap();
            out
        };
        let fetch = |avatars: bool| {
            for (url, keep_in) in pictures_to_fetch(avatars, urls(), Some(own), dir.path()) {
                assert!(picture_fetched(&url, &png, keep_in.as_deref()).is_some());
            }
        };
        let kept = || std::fs::read_dir(dir.path()).unwrap().count();

        assert!(pictures_to_fetch(false, urls(), Some(own), dir.path()).is_empty());
        fetch(false);
        assert_eq!(kept(), 0, "nothing with avatars off");

        let asked = pictures_to_fetch(true, urls(), Some(own), dir.path());
        assert_eq!(
            asked,
            vec![
                (own.to_owned(), Some(dir.path().to_path_buf())),
                (other.to_owned(), None),
            ]
        );
        fetch(true);
        assert_eq!(kept(), 1, "only the own picture");
        assert!(own_picture::find(dir.path(), own).is_some());
        assert_eq!(own_picture::find(dir.path(), other), None);

        assert!(
            pictures_to_fetch(true, urls(), Some(own), dir.path())
                .iter()
                .all(|(_, keep_in)| keep_in.is_none()),
            "made once"
        );
        assert!(
            pictures_to_fetch(true, urls(), None, dir.path())
                .iter()
                .all(|(_, keep_in)| keep_in.is_none()),
            "none without an own picture"
        );
    }

    #[test]
    fn with_auto_load_off_no_preview_is_queued_until_its_load_button_is_pressed() {
        let media = MediaReference {
            url: "https://pics.example.com/cat.png".into(),
            mime: "image/png".into(),
            filename: "cat.png".into(),
            plaintext_hash_hex: String::new(),
            nonce_hex: String::new(),
            version: String::new(),
            dim: None,
            blurhash: None,
            thumbhash: None,
            alt: None,
            duration_ms: None,
            waveform: None,
        };
        let picture = "linked:https://pics.example.com/cat.png".to_owned();
        let emoji = "emoji:party:https://pics.example.com/party.png".to_owned();
        let rows = vec![(
            "e:1".to_owned(),
            Vec::new(),
            vec![
                (picture.clone(), PreviewJob::Linked { media: media.clone() }),
                (emoji.clone(), PreviewJob::Linked { media }),
            ],
        )];
        let inflight = HashSet::new();
        let mut previews = PreviewCache::default();
        let mut queued = |gate: &MediaGate| -> Vec<String> {
            previews_to_fetch(&rows, [0], &mut previews, &inflight, gate)
                .into_iter()
                .map(|(key, _)| key)
                .collect()
        };

        let mut gate = MediaGate::new(MediaPrivacy {
            auto_load: false,
            avatars: true,
        });
        gate.held.insert("e:1".into(), vec![(0, picture.clone())]);
        assert!(queued(&gate).is_empty(), "nothing is fetched by itself");

        assert!(!gate.reveal("e:1", 1), "only a waiting picture has a button");
        assert!(gate.reveal("e:1", 0));
        assert_eq!(
            queued(&gate),
            vec![picture.clone()],
            "the picture pressed for, and not the message's custom emoji"
        );

        gate.privacy.auto_load = true;
        assert_eq!(queued(&gate), vec![picture, emoji]);
    }

    /// With Auto-load media off, a picture this account sent is read from
    /// the copy this device kept as it sent it, with no button and no
    /// fetch; someone else's waits, and so does an own one found missing.
    #[test]
    fn with_auto_load_off_an_own_picture_is_read_from_the_kept_copy() {
        let sealed = |hash: &str| MediaReference {
            url: format!("https://blossom.example.com/{hash}"),
            mime: "image/png".into(),
            filename: "cat.png".into(),
            plaintext_hash_hex: hash.into(),
            nonce_hex: "00".into(),
            version: "mip04-v2".into(),
            dim: None,
            blurhash: None,
            thumbhash: None,
            alt: None,
            duration_ms: None,
            waveform: None,
        };
        let gate = |auto_load| {
            MediaGate::new(MediaPrivacy {
                auto_load,
                avatars: true,
            })
        };
        let mut off = gate(false);
        let mine = "aa".repeat(32);
        let theirs = "bb".repeat(32);

        let (job, held) = off.encrypted_job(&mine, true, sealed(&mine), vec![1]);
        assert!(matches!(job, PreviewJob::Kept { .. }), "read, not fetched");
        assert!(!held, "no Load button");
        let (job, held) = off.encrypted_job(&theirs, false, sealed(&theirs), vec![1]);
        assert!(matches!(job, PreviewJob::Encrypted { .. }));
        assert!(held, "someone else's picture waits");

        let (mine_job, _) = off.encrypted_job(&mine, true, sealed(&mine), vec![1]);
        let (theirs_job, _) = off.encrypted_job(&theirs, false, sealed(&theirs), vec![1]);
        let rows = vec![(
            "e:1".to_owned(),
            Vec::new(),
            vec![(mine.clone(), mine_job), (theirs.clone(), theirs_job)],
        )];
        let queued = |gate: &MediaGate| -> Vec<String> {
            previews_to_fetch(
                &rows,
                [0],
                &mut PreviewCache::default(),
                &HashSet::new(),
                gate,
            )
            .into_iter()
            .map(|(key, _)| key)
            .collect()
        };
        assert_eq!(queued(&off), vec![mine.clone()]);

        // A linked device sent it, or the copy was let go: it waits too.
        off.not_kept(mine.clone());
        assert!(queued(&off).is_empty());
        let (job, held) = off.encrypted_job(&mine, true, sealed(&mine), vec![1]);
        assert!(matches!(job, PreviewJob::Encrypted { .. }));
        assert!(held);

        // With the switch on, every picture is fetched as before.
        let (job, held) = gate(true).encrypted_job(&mine, true, sealed(&mine), vec![1]);
        assert!(matches!(job, PreviewJob::Encrypted { .. }));
        assert!(!held);
    }

    #[test]
    fn a_poll_that_never_ends_sends_no_end_time() {
        let poll = |hours| NewPoll {
            question: "Lunch?".into(),
            answers: vec![],
            hours,
            multiselect: false,
        };
        assert_eq!(new_poll_to_draft(&poll(0)).ends_at, None);
        let now = (crate::clock::now_ms() / 1000) as i64;
        let ends = new_poll_to_draft(&poll(24)).ends_at.unwrap();
        assert!((ends - now - 86_400).abs() <= 2);
    }

    #[test]
    fn every_built_in_sticker_decodes_as_a_cut_out_picture() {
        for name in BuiltInPack::NAMES {
            let bytes = BuiltInPack::bytes(name).unwrap();
            let picture =
                decode_expression_preview(bytes).unwrap_or_else(|| panic!("{name} decodes"));
            assert!(picture.width.max(picture.height) >= 128, "{name}");
            // The corner is outside the sticker's outline, so it is clear.
            assert_eq!(picture.rgba[3], 0, "{name} has a transparent corner");
        }
    }

    #[test]
    fn a_name_of_its_own_is_one_someone_gave_and_not_a_direct_chat_marker() {
        // A renamed DM, or any group, keeps the name it was given.
        assert_eq!(own_group_name("  Weekend plans ").as_deref(), Some("Weekend plans"));
        assert_eq!(own_group_name("Group 32f32g").as_deref(), Some("Group 32f32g"));
        // Hushroom and cordn.net open a DM without a name, and cordn.net
        // once wrote this marker: neither is the DM's own name.
        assert_eq!(own_group_name(""), None);
        assert_eq!(own_group_name("   "), None);
        let bob = "3bf0c63fcb93463407af97a5e5ee64fa883d107ef9e558472c4eb9aaaefa459d";
        assert_eq!(own_group_name(&format!(":direct_chat:{bob}")), None);
    }

    #[test]
    fn a_groups_mark_is_its_emoji_or_a_letter_and_never_the_voice_marker() {
        let with = |icon: &str, picture: &str| CordnRoomDetails {
            icon: (!icon.is_empty()).then(|| icon.to_owned()),
            picture: (!picture.is_empty()).then(|| picture.to_owned()),
            ..CordnRoomDetails::default()
        };
        assert_eq!(with("🪢", "").mark().as_deref(), Some("🪢"));
        // An emoji made of several characters is one mark.
        assert_eq!(with("👨‍👩‍👧", "").mark().as_deref(), Some("👨‍👩‍👧"));
        assert_eq!(with("garden", "").mark().as_deref(), Some("G"));
        assert_eq!(with("", "").mark(), None);
        for marker in ["voice", "Call", "🔊"] {
            assert!(with(marker, "").is_voice());
            assert_eq!(with(marker, "").mark(), None);
        }
        assert!(!with("🪢", "").is_voice());

        // Only a web address is fetched as a picture.
        assert_eq!(
            with("", "https://pics.example/a.png").picture_url(),
            Some("https://pics.example/a.png")
        );
        for other in [
            "data:image/png;base64,AAAA",
            "file:///a.png",
            "pics.example/a.png",
        ] {
            assert_eq!(with("", other).picture_url(), None, "{other}");
        }
    }

    #[test]
    fn nip64_chess_kind_and_envelope_roundtrip() {
        assert_eq!(KIND_CHESS, 64);
        assert!(kinds::is_primary(KIND_CHESS));
        assert!(!kinds::is_stream_hidden(KIND_CHESS));

        let pgn = "[Event \"Hushroom Chess Activity\"]\n[White \"Alice\"]\n[Black \"Bob\"]\n[Result \"*\"]\n\n1. e4 e5 *\n";
        let tags = vec![
            vec!["alt".to_owned(), "Chess · 1... e5 (*)".to_owned()],
            vec!["d".to_owned(), "chess-room-1".to_owned()],
            vec![
                "hushroom-chess".to_owned(),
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
        assert!(
            parsed
                .wire_json
                .as_deref()
                .is_some_and(|w| w.contains("e7e5"))
        );
    }

    #[test]
    fn an_invitation_says_which_group_it_is_for() {
        let welcome = |gid: Option<&str>, name: Option<&str>, members: Option<usize>| {
            let record = WelcomeRecord {
                coordinator: "cc".repeat(32),
                kp_ref: "kp".into(),
                at_ms: 1,
                after_cursor: None,
                welcome_b64: String::new(),
                status: "pending".into(),
                gid: gid.map(str::to_owned),
                sender_pk: gid.map(|_| "ab".repeat(32)),
                group_name: name.map(str::to_owned),
                member_count: members,
            };
            welcome_summary(&record, &HashMap::new())
        };

        let named = welcome(Some("g1"), Some("Builders"), Some(5));
        assert_eq!(named.group_name, "Builders");
        assert_eq!(named.member_count, Some(5));
        assert_eq!(named.inviter_pubkey, "ab".repeat(32));
        assert_ne!(named.inviter_name, "Coordinator Invite");

        // A named group of two keeps its name; one without is how Hushroom
        // starts a direct message.
        assert_eq!(
            welcome(Some("g1"), Some("Pair"), Some(2)).group_name,
            "Pair"
        );
        assert_eq!(
            welcome(Some("g1"), None, Some(2)).group_name,
            "Direct Message"
        );
        assert_eq!(
            welcome(Some("g1"), Some("  "), Some(4)).group_name,
            "Unnamed Group"
        );

        // One that could not be read says only that it is an invitation.
        let unread = welcome(None, None, None);
        assert_eq!(unread.group_name, "Group Invitation");
        assert_eq!(unread.inviter_name, "Coordinator Invite");
    }

    #[test]
    fn preview_cache_bounds_the_memory_its_pictures_take() {
        let mut cache = PreviewCache::default();
        // Zeroed buffers are only mapped, so these cost the test nothing.
        let big = || {
            Some(Arc::new(Picture {
                width: 2048,
                height: 1024,
                rgba: crate::chat::Pixels::new(2048, 1024, vec![0; 8 * 1024 * 1024]),
                animation: None,
            }))
        };
        for i in 0..32 {
            cache.insert(format!("k{i}"), big());
            assert!(
                cache.bytes <= KEPT_PREVIEW_BYTES,
                "{} bytes kept",
                cache.bytes
            );
        }
        assert!(cache.entries.len() < 32);
        assert!(cache.peek("k31").is_some(), "newest entry stays");
        assert!(cache.peek("k0").is_none(), "oldest entry is evicted");
        let counted: usize = cache.entries.values().map(|entry| entry.bytes).sum();
        assert_eq!(counted, cache.bytes);
    }

    #[test]
    fn preview_cache_bounds_entries_and_keeps_touched_keys() {
        let mut cache = PreviewCache::default();
        for i in 0..=KEPT_PREVIEWS {
            cache.insert(format!("k{i}"), None);
            if i == KEPT_PREVIEWS - 1 {
                cache.touch("k0");
            }
        }
        assert!(cache.entries.len() <= KEPT_PREVIEWS);
        assert!(cache.peek("k0").is_some(), "recently touched entry stays");
        assert!(
            cache.peek("k1").is_none(),
            "oldest untouched entry is evicted"
        );
        assert!(
            cache.peek(&format!("k{KEPT_PREVIEWS}")).is_some(),
            "newest entry stays"
        );
    }

    #[test]
    fn windowed_preview_planning_protects_visible_rows_and_caps_lookahead() {
        let gate = MediaGate::new(MediaPrivacy {
            auto_load: true,
            avatars: true,
        });
        let media = MediaReference {
            url: "https://pics.example.com/m.png".into(),
            mime: "image/png".into(),
            filename: "m.png".into(),
            plaintext_hash_hex: String::new(),
            nonce_hex: String::new(),
            version: String::new(),
            dim: None,
            blurhash: None,
            thumbhash: None,
            alt: None,
            duration_ms: None,
            waveform: None,
        };
        let mut rows = Vec::new();
        for i in 0..80 {
            rows.push((
                format!("e:{i}"),
                Vec::new(),
                vec![(
                    format!("k{i}"),
                    PreviewJob::Linked {
                        media: media.clone(),
                    },
                )],
            ));
        }

        let mut cache = PreviewCache::default();
        let wanted = previews_to_fetch_windowed(
            &rows,
            0..4,
            4..80,
            &mut cache,
            &HashSet::new(),
            &gate,
        );
        let keep_bytes = KEPT_PREVIEW_BYTES * 3 / 4;
        let max_admitted = keep_bytes / MAX_PREVIEW_ITEM_BYTES;
        assert!(
            wanted.len() <= max_admitted,
            "lookahead stops at keep budget ({} <= {})",
            wanted.len(),
            max_admitted
        );
        for vis in 0..4 {
            assert_eq!(wanted[vis].0, format!("k{vis}"), "visible rows come first");
        }

        // Complete the visible rows first (as happens in practice), then flood
        // the cache with large off-screen completions: visible rows stay.
        let pic = || {
            Some(Arc::new(Picture {
                width: 1024,
                height: 1024,
                rgba: crate::chat::Pixels::new(1024, 1024, vec![0; 4 * 1024 * 1024]),
                animation: None,
            }))
        };
        for vis in 0..4 {
            cache.insert(format!("k{vis}"), pic());
        }
        for m in 4..30 {
            cache.insert(format!("k{m}"), pic());
        }
        for vis in 0..4 {
            assert!(
                cache.peek(&format!("k{vis}")).is_some(),
                "visible k{vis} is never evicted by lookahead completions"
            );
        }
    }
}
