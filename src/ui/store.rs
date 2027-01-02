//! Central GPUI state store wrapping [`hushroom_core::application::Application`],
//! [`Backend`], `layout.json`, BGRA image cache, live audio/camera devices,
//! keybinds watcher, tray icon, notifications, and Anthos text `InputState` handles.

use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{
    App, AppContext, Bounds, Context, Entity, FollowMode, ListAlignment, ListOffset, ListState,
    RenderImage, SharedString, Size, Task, TitlebarOptions, Window, WindowBounds, WindowHandle,
    WindowOptions, px,
};
use hushroom_core::{
    application::{Action, Application, Effect},
    backend::Backend,
    camera::Camera,
    chat::{self, Event},
    emoticons, mention,
    meter::InputMeter,
    picture::Feed,
    runtime::BackgroundRuntime,
    sounds::{self, Sound},
    voice,
};
use kit::base::{Root, open_root_window};
use kit::scroll::SmoothScrollState;
use kit::text::InputState;
use kit::ui::{toast_error, toast_info, toast_success};
use tokio::sync::mpsc::{self, UnboundedSender};

use super::{
    browser,
    emoji_catalog::{self, EmojiEntry},
    image_view::ImageView,
    images::ImageCache,
    layout_prefs::{AnthosBaseChoice, InputMode, Layout, MessageDensity, RadiusChoice},
    theme::{self, ClientStyle, CustomTheme},
    updates::{UpdateState, UpdateStatus},
};
use crate::{
    copy,
    instance::{Instance, Launch},
    keybinds::{self, Status as KeybindStatus, Watcher},
    notify::{self, Notifier},
    paste::{self, Clipboard},
    platform_hooks,
    tray::{Choice as TrayChoice, Shown as TrayShown, Tray},
    update::{self, Release, install},
};

/// Max backend events applied in one GPUI tick before redrawing.
const EVENT_BATCH: usize = 256;

/// A kept copy of a saved account's picture: when its file was written and
/// the image decoded from it. See `HushroomStore::saved_pictures`.
type SavedPicture = (Option<std::time::SystemTime>, Option<Arc<RenderImage>>);

/// Debug builds trace each backend event the pump applies to
/// `dbg_backend.log` in the data dir, so a stalled event loop can be
/// bisected after the fact.
#[cfg(debug_assertions)]
fn dbg_store(root: &std::path::Path, line: impl AsRef<str>) {
    use std::io::Write;
    let path = root.join("dbg_backend.log");
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(f, "{ms} store {}", line.as_ref());
    }
}

#[allow(unreachable_patterns)] // debug-only name maps may lag new variants
#[cfg(debug_assertions)]
fn event_name(event: &Event) -> &'static str {
    match event {
        Event::Voice(_) => "Voice",
        Event::Video(_) => "Video",
        Event::VoiceMessage(_) => "VoiceMessage",
        Event::Image { .. } => "Image",
        Event::SharpImage { .. } => "SharpImage",
        Event::Notify(_) => "Notify",
        Event::Remind(_) => "Remind",
        Event::Calendar { .. } => "Calendar",
        Event::People { .. } => "People",
        Event::DmStarted(_) => "DmStarted",
        Event::KeyPackageDirectory(_) => "KeyPackageDirectory",
        Event::PersonSaved(_) => "PersonSaved",
        Event::Pins { .. } => "Pins",
        Event::SearchResults { .. } => "SearchResults",
        Event::GroupChanged(_) => "GroupChanged",
        Event::ChannelSaved(_) => "ChannelSaved",
        Event::ProfileSaved { .. } => "ProfileSaved",
        Event::BackupImported { .. } => "BackupImported",
        Event::BackupExported { .. } => "BackupExported",
        Event::DevicesSynced { .. } => "DevicesSynced",
        Event::GroupDone(_) => "GroupDone",
        Event::MediaCacheCleared(_) => "MediaCacheCleared",
        Event::Left { .. } => "Left",
        Event::InviteMade { .. } => "InviteMade",
        Event::Picture { .. } => "Picture",
        Event::Connected { .. } => "Connected",
        Event::Rooms(_) => "Rooms",
        Event::ReadProgress { .. } => "ReadProgress",
        Event::FirstUnread { .. } => "FirstUnread",
        Event::Timeline { .. } => "Timeline",
        Event::RoomError { .. } => "RoomError",
        Event::HistoryLoaded { .. } => "HistoryLoaded",
        Event::Members { .. } => "Members",
        Event::SendResult { .. } => "SendResult",
        Event::EditResult { .. } => "EditResult",
        Event::Reactors { .. } => "Reactors",
        Event::PollPosted { .. } => "PollPosted",
        Event::Forwarded { .. } => "Forwarded",
        Event::Saved { .. } => "Saved",
        Event::Copied(_) => "Copied",
        Event::Sync(_) => "Sync",
        Event::Error(_) => "Error",
        #[cfg(feature = "cordn")]
        Event::Cordn(_) => "Cordn",
        #[cfg(feature = "cordn")]
        Event::CommonGroups { .. } => "CommonGroups",
        #[cfg(feature = "cordn")]
        Event::SecretKey(_) => "SecretKey",
        #[cfg(feature = "cordn")]
        Event::PairingUri(_) => "PairingUri",
        #[cfg(feature = "cordn")]
        Event::AuthUrl(_) => "AuthUrl",
        #[cfg(feature = "cordn")]
        Event::ChessNip64Received { .. } => "ChessNip64Received",
        #[cfg(feature = "cordn")]
        Event::JoinLinkResult { .. } => "JoinLinkResult",
        #[cfg(feature = "cordn")]
        Event::RequestedRoomJoined(_) => "RequestedRoomJoined",
        Event::LoggedOut => "LoggedOut",
        _ => "?",
    }
}

/// Events sent from platform OS threads (notifications, tray, single-instance listener, keybinds)
/// onto GPUI's foreground main task.
#[derive(Clone, Debug)]
pub enum UiWakeEvent {
    OpenRoom(String),
    Launch(Launch),
    Tray(TrayChoice),
    KeybindAction(keybinds::Action),
    KeybindStatus(KeybindStatus),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum InboxTab {
    #[default]
    Unreads,
    Mentions,
    Invites,
}

/// What activating one inbox row does. Render order is the enum's order
/// within a tab; [`inbox_row_model`] is the one place that knows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InboxRow {
    /// An unread or a mention room — both open the conversation and close
    /// the inbox, the rows only label it Open and Jump.
    OpenRoom(String),
    /// The stored-answers notice's own button.
    DismissAnswered,
    AcceptWelcome(String),
    ApproveJoin(String, String),
    StopWaiting(String, String),
}

/// The rows the inbox keyboard walks, in render order, for one tab — pure,
/// so the ordering the render highlights and the ordering Enter activates
/// are the one list, and a test can walk it without a window.
pub fn inbox_row_model(
    tab: InboxTab,
    rooms: &[std::sync::Arc<hushroom_core::chat::ChatRoom>],
    welcomes: &[hushroom_core::chat::CordnWelcome],
    join_requests: &[hushroom_core::chat::CordnJoinRequest],
    sent_join_requests: &[(String, String)],
    answered_join_requests: usize,
) -> Vec<InboxRow> {
    match tab {
        InboxTab::Unreads => rooms
            .iter()
            .filter(|r| r.unread_badge())
            .map(|r| InboxRow::OpenRoom(r.id.clone()))
            .collect(),
        InboxTab::Mentions => rooms
            .iter()
            .filter(|r| r.mention_badge())
            .map(|r| InboxRow::OpenRoom(r.id.clone()))
            .collect(),
        InboxTab::Invites => {
            let mut rows = Vec::new();
            if answered_join_requests >= 2 {
                rows.push(InboxRow::DismissAnswered);
            }
            rows.extend(
                welcomes
                    .iter()
                    .map(|w| InboxRow::AcceptWelcome(w.kp_ref.clone())),
            );
            rows.extend(
                join_requests
                    .iter()
                    .map(|jr| InboxRow::ApproveJoin(jr.gid.clone(), jr.requester_pk.clone())),
            );
            rows.extend(
                sent_join_requests.iter().map(|(coordinator, gid)| {
                    InboxRow::StopWaiting(coordinator.clone(), gid.clone())
                }),
            );
            rows
        }
    }
}

/// Picks the initial Inbox tab when opening: keeps `current` if that tab already
/// has items, otherwise surfaces pending Invites/Join Requests first, then Mentions,
/// then Unreads.
pub fn resolve_preferred_inbox_tab(
    current: InboxTab,
    unreads: usize,
    mentions: usize,
    invites: usize,
) -> InboxTab {
    let current_has_items = match current {
        InboxTab::Unreads => unreads > 0,
        InboxTab::Mentions => mentions > 0,
        InboxTab::Invites => invites > 0,
    };
    if current_has_items {
        current
    } else if invites > 0 {
        InboxTab::Invites
    } else if mentions > 0 {
        InboxTab::Mentions
    } else if unreads > 0 {
        InboxTab::Unreads
    } else {
        current
    }
}

/// What a welcome collides with in the rooms list, if anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WelcomeCollision {
    /// The same group id is already a room — the arrangement this client
    /// cannot carry, one group on more than one coordinator.
    SameGroup,
    /// A different room already carries the welcome's name.
    SameName,
}

/// The collision a welcome would make with the rooms the list already has.
/// Rooms are keyed by a group's id alone, so one group on two coordinators
/// is the same room twice, which this client does not support — a name the
/// list already has is the visible sign of it. The fallback names of unread
/// groups and direct messages match nothing, or every invite would warn.
pub fn welcome_collision(
    group_id: Option<&str>,
    group_name: &str,
    rooms: &[Arc<chat::ChatRoom>],
) -> Option<WelcomeCollision> {
    if let Some(gid) = group_id {
        let gid = gid.to_lowercase();
        let have = rooms
            .iter()
            .filter_map(|r| hushroom_core::cordn_chat::parse_room(&r.id))
            .any(|g| g.to_lowercase() == gid);
        if have {
            return Some(WelcomeCollision::SameGroup);
        }
    }
    let normalized = group_name.trim().to_lowercase();
    let generic = [
        "",
        "encrypted group",
        "direct message",
        "unnamed group",
        "group invitation",
    ]
    .contains(&normalized.as_str());
    if generic {
        return None;
    }
    let has_name = rooms
        .iter()
        .map(|r| r.name.trim().to_lowercase())
        .filter(|n| !["", "direct message", "unnamed group"].contains(&n.as_str()))
        .any(|n| n == normalized);
    has_name.then_some(WelcomeCollision::SameName)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SignInTab {
    #[default]
    NewIdentity,
    SecretKey,
    RestoreBackup,
    RemoteSigner,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum JoinTab {
    #[default]
    JoinLink,
    CreateGroup,
    NewDm,
    AddCoordinator,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoomInviteMode {
    Members,
    Link,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SwitcherFilter {
    #[default]
    All,
    DirectMessages,
    Channels,
    Coordinators,
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum RightInspectorTab {
    #[default]
    Members,
    Info,
    Search,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum SettingsSection {
    #[default]
    Account,
    Coordinators,
    KeyPackages,
    Relays,
    Voice,
    Appearance,
    Messages,
    Notifications,
    Sounds,
    Keybinds,
    Advanced,
    About,
}

impl SettingsSection {
    pub fn all_visible() -> &'static [Self] {
        #[cfg(all(target_os = "android", feature = "voice"))]
        {
            &[
                Self::Account,
                Self::Coordinators,
                Self::KeyPackages,
                Self::Relays,
                Self::Voice,
                Self::Appearance,
                Self::Messages,
                Self::Notifications,
                Self::Sounds,
                Self::Advanced,
                Self::About,
            ]
        }
        #[cfg(all(target_os = "android", not(feature = "voice")))]
        {
            &[
                Self::Account,
                Self::Coordinators,
                Self::KeyPackages,
                Self::Relays,
                Self::Appearance,
                Self::Messages,
                Self::Notifications,
                Self::Sounds,
                Self::Advanced,
                Self::About,
            ]
        }
        #[cfg(not(target_os = "android"))]
        {
            &[
                Self::Account,
                Self::Coordinators,
                Self::KeyPackages,
                Self::Relays,
                Self::Voice,
                Self::Appearance,
                Self::Messages,
                Self::Notifications,
                Self::Sounds,
                Self::Keybinds,
                Self::Advanced,
                Self::About,
            ]
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Account => "My Account",
            Self::Coordinators => "Coordinators",
            Self::KeyPackages => "Key Packages",
            Self::Relays => "Relays & Media",
            Self::Voice => "Voice & Video",
            Self::Appearance => "Appearance",
            Self::Messages => "Messages & Media",
            Self::Notifications => "Notifications",
            Self::Sounds => "Sounds",
            Self::Keybinds => "Keybinds",
            Self::Advanced => "Advanced",
            Self::About => "About",
        }
    }

    pub fn category(self) -> &'static str {
        match self {
            Self::Account | Self::Coordinators | Self::KeyPackages | Self::Relays => "USER & CORDN",
            Self::Voice
            | Self::Appearance
            | Self::Messages
            | Self::Notifications
            | Self::Sounds
            | Self::Keybinds => "APP SETTINGS",
            Self::Advanced | Self::About => "SYSTEM",
        }
    }

    pub fn icon(self) -> kit::icons::Lucide {
        use kit::icons::Lucide;
        match self {
            Self::Account => Lucide::User,
            Self::Coordinators => Lucide::Server,
            Self::KeyPackages => Lucide::Key,
            Self::Relays => Lucide::Globe,
            Self::Voice => Lucide::Mic,
            Self::Appearance => Lucide::Palette,
            Self::Messages => Lucide::MessageSquare,
            Self::Notifications => Lucide::Bell,
            Self::Sounds => Lucide::Volume2,
            Self::Keybinds => Lucide::Keyboard,
            Self::Advanced => Lucide::Cpu,
            Self::About => Lucide::Info,
        }
    }

    pub fn scope_badge(self) -> &'static str {
        match self {
            Self::Account | Self::Coordinators | Self::KeyPackages | Self::Relays => "Cordn · MLS",
            Self::Voice => "Audio & Video",
            Self::Appearance => "Theme Studio",
            Self::Messages | Self::Notifications | Self::Sounds | Self::Keybinds => "Workspace",
            Self::Advanced | Self::About => "System",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EmojiTarget {
    Composer,
    Reaction(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ExpressionTab {
    #[default]
    Emoji,
    Stickers,
    Gifs,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallPopoverAnchor {
    Stage,
    Dock,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceDropdownOption {
    pub id: String,
    pub label: String,
}

/// Builds dropdown options for Voice & Video `Select` pickers:
/// index `0` is always `"Default"`, followed by enumerated hardware devices
/// (plus an explicit `(disconnected)` entry if the saved device ID isn't attached).
pub fn device_rows(devices: &[voice::Device], saved_id: Option<&str>) -> Vec<DeviceDropdownOption> {
    let mut rows = vec![DeviceDropdownOption {
        id: String::new(),
        label: "Default".to_owned(),
    }];
    for dev in devices {
        rows.push(DeviceDropdownOption {
            id: dev.id.clone(),
            label: dev.name.clone(),
        });
    }
    if let Some(saved) = saved_id
        && !saved.is_empty()
        && !devices.iter().any(|d| d.id == saved)
    {
        rows.push(DeviceDropdownOption {
            id: saved.to_owned(),
            label: format!("{saved} (disconnected)"),
        });
    }
    rows
}

#[derive(Clone, Debug, Default)]
pub struct VoiceDeviceCatalog {
    pub loading: bool,
    pub note: Option<String>,
    pub microphones: Vec<voice::Device>,
    pub speakers: Vec<voice::Device>,
    pub cameras: Vec<voice::Device>,
}

/// Tracks which live screen streams (`"screen:<participant_id>"`) the user is
/// explicitly watching in the call stage. Defaults to one stream at a time,
/// allowing progressive multi-stream additions via `Eye+` or sidebar actions.
#[derive(Clone, Debug, Default)]
pub struct StreamWatchTracker {
    pub watched: HashSet<String>,
    pub seen_local_share: bool,
}

impl StreamWatchTracker {
    pub fn reset(&mut self) {
        self.watched.clear();
        self.seen_local_share = false;
    }

    /// Synchronizes active stream keys (`"screen:<pid>"`).
    /// Auto-watches a newly started local screen share only when
    /// `local_mirror_enabled` is true and `watched` is currently empty.
    pub fn sync(
        &mut self,
        active_stream_keys: &HashSet<String>,
        local_stream_key: Option<&str>,
        local_mirror_enabled: bool,
        focused_tile: &mut Option<String>,
    ) {
        self.watched.retain(|k| active_stream_keys.contains(k));
        if let Some(local_key) = local_stream_key {
            if !self.seen_local_share {
                self.seen_local_share = true;
                if local_mirror_enabled && self.watched.is_empty() {
                    self.watched.insert(local_key.to_owned());
                }
            }
        } else {
            self.seen_local_share = false;
        }
        if let Some(fk) = focused_tile.as_deref()
            && fk.starts_with("screen:")
            && !self.watched.contains(fk)
        {
            *focused_tile = if self.watched.len() == 1 {
                self.watched.iter().next().cloned()
            } else {
                None
            };
        }
    }

    /// Switches to watching only `scr_key` (single-stream default).
    pub fn watch_single(
        &mut self,
        scr_key: &str,
        focus_stage: bool,
        focused_tile: &mut Option<String>,
    ) {
        self.watched.clear();
        self.watched.insert(scr_key.to_owned());
        if focus_stage || focused_tile.is_some() {
            *focused_tile = Some(scr_key.to_owned());
        }
    }

    /// Progressively adds `scr_key` alongside existing watched streams (`Eye+`)
    /// and clears single-tile focus so all watched streams tile together.
    pub fn watch_additional(&mut self, scr_key: &str, focused_tile: &mut Option<String>) {
        self.watched.insert(scr_key.to_owned());
        *focused_tile = None;
    }

    /// Stops watching `scr_key` without affecting other watched streams.
    pub fn stop_watching(&mut self, scr_key: &str, focused_tile: &mut Option<String>) {
        self.watched.remove(scr_key);
        if focused_tile.as_deref() == Some(scr_key) {
            *focused_tile = if self.watched.len() == 1 {
                self.watched.iter().next().cloned()
            } else {
                None
            };
        }
    }
}

/// Central reactive GPUI entity driving the entire Hushroom window.
pub struct HushroomStore {
    pub app: Application,
    pub backend: Option<Backend>,
    pub runtime: Arc<BackgroundRuntime>,
    pub root: PathBuf,
    pub layout: Layout,
    pub images: ImageCache,
    #[cfg(feature = "cordn")]
    pub(super) coordinator_icons: super::coordinator_icons::CoordinatorIcons,
    /// The picture in the image viewer: its zoom and where it has been moved.
    pub image_view: ImageView,
    /// The viewer's area in the window as last drawn, which the view is kept
    /// inside.
    pub image_area: Rc<Cell<Option<Bounds<gpui::Pixels>>>>,
    /// The viewer's larger copy last drawn, if any: drawn from outside the
    /// image cache, and taken out of the GPU atlas as soon as the viewer
    /// stops holding it.
    pub image_sharp: std::cell::RefCell<Option<Arc<RenderImage>>>,
    pub emoji_list: Arc<Vec<EmojiEntry>>,
    pub devices: VoiceDeviceCatalog,
    pub exit_reason: Rc<Cell<Option<super::Exit>>>,
    #[allow(dead_code)]
    pub restart_requested: bool,

    // Platform & background bridges
    #[allow(dead_code)]
    pub notifier: Notifier,
    pub tray: Option<Tray>,
    pub _instance: Option<Instance>,
    pub wake_tx: UnboundedSender<UiWakeEvent>,
    pub keybinds_watcher: Option<Watcher>,
    pub keybind_status: KeybindStatus,
    pub recording_ptt: bool,
    pub recording_keybind_id: Option<u32>,
    /// The in-app action settings is recording a keystroke for, by its id in
    /// [`super::in_app_keys`]. While set, the root view's key handler captures
    /// the next keystroke as its binding.
    pub recording_in_app_key: Option<&'static str>,
    pub key_recorder: keybinds::Recorder,
    pub selected_message_ids: std::collections::BTreeSet<String>,

    // Audio / camera testers in Voice & Video & Quick Devices
    pub input_meter: Option<InputMeter>,
    pub testing_mic: bool,
    pub quick_mic_open: bool,
    /// Android only: the quick-devices meter waits for an explicit tap before
    /// it opens the microphone, so browsing the popover never trips the
    /// system mic indicator.
    pub mic_meter_armed: bool,
    pub quick_spk_open: bool,
    pub meter_level: f32,
    pub meter_speaking: bool,
    pub testing_camera: bool,
    #[allow(dead_code)]
    pub camera_frame: Option<Arc<RenderImage>>,
    pub camera_preview_feed: Option<Feed>,
    pub camera_preview_handle: Option<Camera>,
    pub graphics_notice: Option<String>,

    // Interactive Voice & Video Call Stage state
    pub call_connected_at: Option<Instant>,
    pub call_stage_height: f32,
    pub call_stage_collapsed: bool,
    pub call_focused_tile: Option<String>,
    pub call_fullscreen: bool,
    pub share_menu_anchor: Option<CallPopoverAnchor>,
    pub share_sources: Vec<voice::ShareSourceInfo>,
    pub share_selected_idx: usize,
    pub share_resolution: voice::Resolution,
    pub share_fps: u32,
    pub call_link_anchor: Option<CallPopoverAnchor>,
    pub pip_corner_bottom: bool,
    pub pip_corner_left: bool,
    pub volume_popover_target: Option<String>,
    pub call_chat_open: bool,
    pub call_stage_members_expanded: bool,
    pub stream_watch: StreamWatchTracker,
    pub disabled_video_peers: HashSet<String>,
    pub pip_dismissed_key: Option<String>,
    pub popout_window: Option<WindowHandle<Root>>,
    pub popout_opening: bool,
    pub popout_target_tile: Option<String>,
    pub invite_dialog_room: Option<(String, RoomInviteMode)>,
    pub channel_overview_room: Option<String>,
    pub channel_category_selected: Option<String>,
    pub synced_channel_dialog_room: Option<String>,
    last_voice_phase: voice::Phase,
    /// `Some(camera_on)` while platform call audio is active (Android
    /// communication mode + foreground service); `None` otherwise.
    pub(crate) call_audio_mode: Option<bool>,
    /// Whether call audio routes to the loudspeaker (Android only).
    pub speaker_on: bool,

    // Activities Launcher & NIP-64 Chess Activity
    pub activities_modal_open: bool,
    pub activities_target_room: Option<String>,
    pub activities_search_input: Entity<InputState>,
    pub activities_scroll: Entity<SmoothScrollState>,
    pub chess_activity: Entity<anthos_chess::ChessActivityState>,
    pub chess_activity_open: bool,
    pub chess_room_id: Option<String>,
    pub active_chess_game_id: String,
    pub processed_chess_items: HashSet<String>,

    // Update state (Settings -> About)
    pub updates: UpdateState,

    // Transient Cordn & UI flow state
    pub pending_link: Option<String>,
    /// Links and rooms the OS delivered before the signed-in UI could take
    /// them (warm deep links, notification taps); drained by
    /// `drain_pending_external`.
    pub pending_links: std::collections::VecDeque<String>,
    pub pending_room_open: Option<String>,
    pub pending_invite_copy: Option<String>,
    pub sidebar_open: bool,
    /// Which chats the folder rail shows, in that sidebar layout.
    pub chat_filter: crate::ui::views::chat_list::ChatFilter,
    pub mobile_drawer_open: bool,
    pub theme_popover_open: bool,
    pub invite_qr_open: bool,
    pub security_modal_open: bool,
    /// The room whose group details dialog is open, from its name in the
    /// chat header.
    pub room_details_open: Option<String>,
    pub mute_dialog_room: Option<String>,
    /// The sidebar row whose menu is open, and the point it opens at: a
    /// right-click and the row's ⋮ button both open it through this.
    pub room_row_menu: Option<(String, gpui::Point<gpui::Pixels>)>,
    pub switcher_filter: SwitcherFilter,
    pub switcher_selected_idx: usize,
    #[allow(dead_code)]
    pub right_inspector_tab: RightInspectorTab,
    pub settings_open: bool,
    /// The phone-width Settings section drawer, collapsed until asked for.
    pub settings_nav_open: bool,
    pub active_settings: SettingsSection,
    pub inbox_open: bool,
    pub inbox_tab: InboxTab,
    /// The row the keyboard's selection stands on, counting only the rows
    /// the current tab can activate, in the order they render.
    pub inbox_selected_idx: usize,
    /// The Events page, a calendar of every group's events, while it is
    /// open.
    pub events_page: Option<crate::ui::views::events_page::EventsPage>,
    pub pins_open: bool,
    pub add_people_open: bool,
    pub emoji_picker: Option<EmojiTarget>,
    pub expression_tab: ExpressionTab,
    pub gif_shrink_inline: bool,
    pub add_custom_emoji_open: bool,
    pub frequent_custom_emojis: Vec<String>,
    pub create_group_is_voice: bool,
    /// Whether the New Group dialog's advanced coordinator picker is expanded.
    pub create_group_show_advanced: bool,
    /// Coordinator pubkey (hex) chosen in the New Group dialog; `None` = default.
    pub create_group_coordinator: Option<String>,
    /// The people picked to be in the group being made, as lowercase hex,
    /// in the order picked.
    pub create_group_members: Vec<String>,
    /// Those of them picked to be admins besides this account.
    pub create_group_admins: Vec<String>,
    /// Whether the New DM dialog's advanced coordinator picker is expanded.
    pub new_dm_show_advanced: bool,
    /// Coordinator pubkey (hex) chosen in the New DM dialog; `None` = default.
    pub new_dm_coordinator: Option<String>,
    /// Who the New DM dialog offers to message: `None` until the latest
    /// look has been answered. See `views::people_directory`.
    pub people_directory: Option<hushroom_core::people_directory::Directory>,
    /// The GIFs tab's search of gifs.nostr.build. See `crate::gif_search`.
    pub gif_search: crate::gif_search::GifSearch,
    /// The latest look at who can be messaged, counted so that an answer to
    /// an earlier one is dropped; `None` when none is wanted.
    pub people_directory_asked: Option<u64>,
    pub people_directory_count: u64,
    /// Where the directory shows: the New DM dialog or a group's invite
    /// popover.
    pub people_directory_place: crate::ui::views::people_directory::DirectoryPlace,
    /// The list shows only the people the account knows.
    pub people_directory_known_only: bool,
    /// The New DM list shows only the people on this coordinator.
    pub people_directory_coordinator: Option<String>,
    /// The people search answer already folded into the directory, by
    /// query and how many it found: the same answer is not folded twice.
    pub people_search_injected: Option<(String, usize)>,
    pub code_snippet_open: bool,
    pub composer_plus_open: bool,
    pub sign_in_tab: SignInTab,
    pub join_tab: JoinTab,
    pub selected_coordinator_idx: usize,
    pub revealed_spoilers: HashSet<(String, usize)>,
    pub editing_theme_id: Option<String>,
    pub editing_theme_draft: Option<CustomTheme>,
    pub theme_filter_cat: u8,
    pub autocomplete_idx: usize,
    pub confirm_sign_out: bool,
    /// The last-resort key packages on other devices that the person has
    /// answered about since the last snapshot, as `coordinator:reference`,
    /// so that the question goes away at once.
    pub key_package_answers: HashSet<String>,
    /// The calendar event form: its fields, whether it is open, and the
    /// event its author was asked about cancelling.
    pub event_inputs: crate::ui::views::calendar::EventInputs,
    pub event_form: Option<crate::ui::views::calendar::OpenEventForm>,
    pub event_to_cancel: Option<crate::ui::views::calendar::EventToCancel>,
    pub reveal_secret_key: bool,
    pub sign_in_error: Option<String>,
    /// The accounts saved on this device, which the sign-in screen's picker
    /// lists: scanned when it asks and kept until something could have
    /// changed it — see [`Self::saved_accounts`].
    saved_accounts: crate::ui::kept::Kept<Arc<Vec<chat::SavedAccount>>>,
    /// The saved accounts' kept pictures, decoded once per copy, by the
    /// copy's file: see [`Self::saved_account_picture`].
    saved_pictures: std::cell::RefCell<HashMap<PathBuf, SavedPicture>>,
    /// The picker gives way to the identity form: adding or importing
    /// another identity while saved ones exist.
    pub sign_in_adding_account: bool,
    /// The saved identities list's scroll position.
    pub saved_accounts_scroll: Entity<SmoothScrollState>,
    /// The locked account a Set Aside question is open for, by pubkey.
    pub confirm_set_aside: Option<String>,
    /// The identity switch waiting on the call question: `Some(None)` for
    /// the picker, `Some(Some(pk))` for that account.
    pub confirm_switch_account: Option<Option<String>>,
    /// Starter room links whose join request is on its way: the
    /// empty-chats card shows which button did what.
    pub pending_starter_links: HashSet<String>,
    /// The coordinator whose removal is being confirmed, by its pubkey.
    pub confirm_remove_coordinator: Option<String>,
    /// Making a new pairing code was asked for and waits to be confirmed.
    pub confirm_new_pairing_code: bool,
    /// Unlinking this device from sync was asked for and waits to be
    /// confirmed.
    pub confirm_unlink_device: bool,
    /// The sync stop last shown over the chat, by when it was found, so it
    /// is not shown again before the runtime has noted it.
    pub sync_stopped_seen: Option<i64>,
    /// How the account's key is kept, as Settings says it. Read from the data
    /// folder when Settings opens or changes section, never while drawing.
    pub key_storage_line: Option<&'static str>,
    #[allow(dead_code)]
    pub sign_in_busy: bool,
    pub author_display_name: Option<String>,
    pub author_about: Option<String>,
    pub author_avatar: Option<Arc<RenderImage>>,
    pub author_fetching: bool,

    // Scroll & drag tracking (Anthos Handbook persistent SmoothScrollState entities)
    /// Virtualized timeline list state (gpui `list` element): item-anchored
    /// scrolling with bottom alignment — structurally immune to the blanking
    /// and position drift of pixel-estimated spacer windowing.
    pub timeline_list: ListState,
    /// Sync tracker for splicing message-count changes into the list:
    /// `(count, first item id, last item id)` from the previous render.
    pub timeline_list_sync: (usize, Option<String>, Option<String>),
    /// Per-row layout geometry stamps from the previous timeline render, so
    /// overdraw items whose attachment dimensions or embeds resolve in place
    /// are remeasured individually without resetting the scroll anchor.
    pub timeline_row_stamps: Vec<u64>,
    timeline_viewport: std::cell::RefCell<TimelineViewportPass>,
    /// The long messages shown whole after Show more, by item, while the
    /// app runs.
    pub expanded_messages: HashSet<String>,
    pub rail_scroll: Entity<SmoothScrollState>,
    pub sidebar_scroll: Entity<SmoothScrollState>,
    pub right_panel_scroll: Entity<SmoothScrollState>,
    /// The timeline item whose details the right pane shows, if any.
    pub message_details: Option<String>,
    /// When the timeline last scrolled; the floating date pill shows while
    /// this is recent.
    pub timeline_last_scroll: Option<Instant>,
    timeline_scroll_watch: bool,
    pub inbox_scroll: Entity<SmoothScrollState>,
    pub events_page_scroll: Entity<SmoothScrollState>,
    pub settings_nav_scroll: Entity<SmoothScrollState>,
    pub settings_body_scroll: Entity<SmoothScrollState>,
    pub pins_scroll: Entity<SmoothScrollState>,
    pub emoji_scroll: Entity<SmoothScrollState>,
    pub composer_scroll: Entity<SmoothScrollState>,
    pub switcher_scroll: Entity<SmoothScrollState>,
    pub forward_scroll: Entity<SmoothScrollState>,
    pub share_sources_scroll: Entity<SmoothScrollState>,

    #[allow(dead_code)]
    pub active_timeline_len: usize,
    pub synced_room_id: Option<String>,
    pub synced_reset_version: u64,
    pub synced_selection_version: u64,
    /// The count of the last jump the timeline carried out, or
    /// [`NO_JUMP_SEEN`].
    pub synced_jump_seq: u64,
    pub synced_unread_seq: u64,
    pub synced_edit_item: Option<String>,
    /// Whose nickname, and which, the profile window's and the DM panel's
    /// nickname boxes were last filled with: each is filled again when the
    /// person or their saved nickname changes, so a nickname typed for one
    /// person never stays in the box for the next.
    pub synced_petname: Option<(String, String)>,
    pub synced_dm_petname: Option<(String, String)>,
    /// The room whose greeting text [`HushroomStore::greeting_input`] was
    /// last filled with: it is filled again when the room shown changes, so
    /// a text typed for one room never stays in the box for the next, and
    /// what was typed is kept while the room's own text is looked at again.
    pub synced_greet_room: Option<String>,
    pub synced_video_key: Option<(String, String, usize)>,
    pub video_popout_open: bool,

    // Dedicated Anthos text InputState handles (typing updates locally without full root rebuild)
    pub composer_input: Entity<InputState>,
    pub edit_input: Entity<InputState>,
    pub search_input: Entity<InputState>,
    pub sidebar_filter_input: Entity<InputState>,
    pub forward_filter_input: Entity<InputState>,
    pub switcher_input: Entity<InputState>,
    pub settings_search_input: Entity<InputState>,
    pub emoji_search_input: Entity<InputState>,

    // Sign-in inputs
    pub display_name_input: Entity<InputState>,
    pub secret_key_input: Entity<InputState>,
    pub bunker_uri_input: Entity<InputState>,
    pub backup_path_input: Entity<InputState>,
    pub backup_passphrase_input: Entity<InputState>,
    /// The secret key a backup without one, or one locked to it, is
    /// restored with at sign-in.
    pub backup_secret_input: Entity<InputState>,
    pub nip46_connect_uri: Option<String>,
    pub nip46_connect_status: Option<String>,

    // Dialog & popover inputs
    pub join_link_input: Entity<InputState>,
    pub create_group_name_input: Entity<InputState>,
    pub create_group_topic_input: Entity<InputState>,
    pub create_group_icon_input: Entity<InputState>,
    pub create_group_image_input: Entity<InputState>,
    pub create_group_member_search: Entity<InputState>,
    pub new_dm_pubkey_input: Entity<InputState>,
    pub people_directory_list: gpui::UniformListScrollHandle,
    pub add_coord_pubkey_input: Entity<InputState>,
    pub add_coord_label_input: Entity<InputState>,
    pub add_coord_relay_input: Entity<InputState>,
    /// The coordinator whose relay list settings are editing, by its public
    /// key, and the relay being added to it.
    pub editing_coord_relays: Option<String>,
    pub coord_relay_edit_input: Entity<InputState>,
    /// The coordinator label currently being edited, by its public key.
    pub editing_coord_label: Option<String>,
    pub coord_label_edit_input: Entity<InputState>,
    pub invite_member_input: Entity<InputState>,
    pub channel_name_input: Entity<InputState>,
    pub channel_topic_input: Entity<InputState>,
    /// A Cordn group's emoji and the address of its picture, in the same
    /// dialog.
    pub channel_icon_input: Entity<InputState>,
    pub channel_picture_input: Entity<InputState>,
    pub poll_question_input: Entity<InputState>,
    pub poll_option_inputs: Vec<Entity<InputState>>,
    pub forward_note_input: Entity<InputState>,
    pub invite_custom_origin_input: Entity<InputState>,
    pub profile_display_input: Entity<InputState>,
    pub profile_name_input: Entity<InputState>,
    pub profile_about_input: Entity<InputState>,
    pub profile_avatar_input: Entity<InputState>,
    pub profile_nip05_input: Entity<InputState>,
    pub profile_banner_input: Entity<InputState>,
    pub export_passphrase_input: Entity<InputState>,
    pub md_conn_input: Entity<InputState>,
    pub add_relay_input: Entity<InputState>,
    pub add_search_relay_input: Entity<InputState>,
    pub add_blossom_input: Entity<InputState>,
    pub add_hushwire_input: Entity<InputState>,
    pub custom_theme_name_input: Entity<InputState>,
    pub custom_emoji_shortcode_input: Entity<InputState>,
    pub custom_emoji_url_input: Entity<InputState>,
    pub petname_input: Entity<InputState>,
    pub dm_petname_input: Entity<InputState>,
    /// The welcome message a Cordn group greets people this device adds to
    /// it with, edited in the group's details.
    pub greeting_input: Entity<InputState>,

    // Background task handles
    backend_generation: u64,
    _backend_task: Option<Task<()>>,
    _wake_task: Task<()>,
    _external_task: Option<Task<()>>,
    _meter_task: Option<Task<()>>,
    _layout_save_task: Option<Task<()>>,
    _call_clock_task: Option<Task<()>>,
    _video_pump_task: Option<Task<()>>,
    _nip46_qr_task: Option<Task<()>>,
    _update_install_task: Option<Task<()>>,
    _update_poll_task: Option<Task<()>>,
}

fn single_input(placeholder: &str, cx: &mut App) -> Entity<InputState> {
    let ph: SharedString = placeholder.to_owned().into();
    cx.new(move |cx| {
        let mut s = InputState::new(cx);
        s.placeholder = ph;
        s
    })
}

fn multi_input(placeholder: &str, cx: &mut App) -> Entity<InputState> {
    let ph: SharedString = placeholder.to_owned().into();
    cx.new(move |cx| {
        let mut s = InputState::new(cx);
        s.multiline = true;
        s.min_rows = 1;
        s.placeholder = ph;
        s
    })
}

/// What [`HushroomStore::synced_jump_seq`] holds while no jump has been
/// carried out: a count no jump has. The application counts a room's jumps
/// from nothing each time it shows a room, so a count kept from the room
/// before would make the first jump in the next one look already done.
pub const NO_JUMP_SEEN: u64 = u64::MAX;

/// Fresh bottom-aligned timeline list following the tail (sticky-bottom chat
/// semantics): user scroll-up disengages following, scrolling back to the end
/// re-engages it — all handled inside the gpui list element.
fn new_timeline_list() -> ListState {
    let state = ListState::new(0, ListAlignment::Bottom, px(400.0));
    state.set_follow_mode(FollowMode::Tail);
    state
}

fn observed_scroll(sticky: bool, cx: &mut Context<HushroomStore>) -> Entity<SmoothScrollState> {
    let entity = cx.new(|_| {
        if sticky {
            SmoothScrollState::new_sticky()
        } else {
            SmoothScrollState::new()
        }
    });
    cx.observe(&entity, |_, _, cx| cx.notify()).detach();
    entity
}

#[derive(Default)]
struct TimelineViewportPass {
    min_ix: Option<usize>,
    max_ix: Option<usize>,
    defer_scheduled: bool,
    last_sent: Option<(String, String, String, bool, Option<String>)>,
}

impl HushroomStore {
    /// A fresh chess activity for a session: the person's board and piece
    /// styles from `layout`, the wire sender reaching the store through a
    /// weak handle, and the observer that keeps the layout's styles in
    /// step. A new account gets a new entity rather than the old one's
    /// reset, which would announce a fresh invite.
    fn new_chess_activity(
        layout: &Layout,
        cx: &mut Context<Self>,
    ) -> Entity<anthos_chess::ChessActivityState> {
        let activity = cx.new(|cx| {
            let mut st = anthos_chess::ChessActivityState::new(cx);
            if let Some(ref bs) = layout.chess_board_style
                && let Some(found) = anthos_chess::BoardStyle::ALL
                    .iter()
                    .find(|s| s.label().eq_ignore_ascii_case(bs))
            {
                st.board_style = *found;
            }
            if let Some(ref ps) = layout.chess_piece_style
                && let Some(found) = anthos_chess::PieceStyle::ALL
                    .iter()
                    .find(|s| s.label().eq_ignore_ascii_case(ps))
            {
                st.piece_style = *found;
            }
            if let Some(ref sk) = layout.chess_bot_skill
                && let Some(found) = chess_core::BotSkill::ALL
                    .iter()
                    .find(|s| s.label().eq_ignore_ascii_case(sk))
            {
                st.bot_skill = *found;
            }
            st
        });
        let store_weak = cx.weak_entity();
        activity.update(cx, |st, _| {
            st.set_wire_sender(Some(Arc::new(move |outgoing, app| {
                let _ = store_weak.update(app, |s, cx| {
                    s.send_outgoing_chess(outgoing, cx);
                });
            })));
        });
        cx.observe(&activity, |store, chess_ent, cx| {
            let (bs, ps, sk, gid) = {
                let c = chess_ent.read(cx);
                (
                    c.board_style.label().to_owned(),
                    c.piece_style.label().to_owned(),
                    c.bot_skill.label().to_owned(),
                    c.game_id.clone(),
                )
            };
            store.active_chess_game_id = gid;
            let mut changed = false;
            if store.layout.chess_board_style.as_deref() != Some(bs.as_str()) {
                store.layout.chess_board_style = Some(bs);
                changed = true;
            }
            if store.layout.chess_piece_style.as_deref() != Some(ps.as_str()) {
                store.layout.chess_piece_style = Some(ps);
                changed = true;
            }
            if store.layout.chess_bot_skill.as_deref() != Some(sk.as_str()) {
                store.layout.chess_bot_skill = Some(sk);
                changed = true;
            }
            if changed {
                store.schedule_save_layout(cx);
            }
            cx.notify();
        })
        .detach();
        activity
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new(
        runtime: Arc<BackgroundRuntime>,
        root: PathBuf,
        preview: bool,
        layout: Layout,
        instance: Option<Instance>,
        graphics_notice: Option<String>,
        open_link: Option<String>,
        exit_reason: Rc<Cell<Option<super::Exit>>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let (wake_tx, mut wake_rx) = mpsc::unbounded_channel();

        // Start OS notifications wired to wake channel
        let tx_notify = wake_tx.clone();
        let notifier = Notifier::start(
            move |room| {
                let _ = tx_notify.send(UiWakeEvent::OpenRoom(room));
            },
            &root,
        );

        // A macOS notification that is clicked opens its conversation.
        // Registering posts nothing and asks for no permission.
        #[cfg(target_os = "macos")]
        {
            let store = cx.weak_entity();
            cx.on_system_notification_response(move |response, cx| {
                let room = notify::macos::room_of(&response.tag).to_owned();
                let _ = store.update(cx, |store, cx| {
                    store.raise_main_window(cx);
                    store.handle_wake_event(UiWakeEvent::OpenRoom(room), cx);
                    cx.notify();
                });
            });
        }

        // Start system tray wired to wake channel
        let tx_tray = wake_tx.clone();
        let tray = Tray::start(move |choice| {
            let _ = tx_tray.send(UiWakeEvent::Tray(choice));
        });

        let mut instance = instance;
        if let Some(inst) = instance.as_mut() {
            let tx_inst = wake_tx.clone();
            inst.listen(move |launch| {
                let _ = tx_inst.send(UiWakeEvent::Launch(launch));
            });
        }

        layout.apply_clock();
        layout.apply_audio();

        let composer_input = {
            let e = multi_input("Write a message...", cx);
            let store_weak = cx.weak_entity();
            let ci_for_on_change = e.clone();
            e.update(cx, |s, _| {
                s.chromeless = true;
                s.multiline = true;
                s.min_rows = 1;
                s.on_change = Some(Arc::new(move |text, _, cx| {
                    let mut cursor = ci_for_on_change.read(cx).cursor_offset().min(text.len());
                    let mut text = text;
                    // A space typed after an emoticon standing on its own
                    // turns it into its emoji here, as Discord's composer
                    // does: `set_content` fires no change of its own, so the
                    // flow below goes on with what it made.
                    if let Some((converted, new_cursor)) =
                        emoticons::convert_trailing(&text, cursor)
                    {
                        ci_for_on_change.update(cx, |inp, cx| {
                            inp.set_content(converted.clone(), cx);
                            inp.move_to(new_cursor, cx);
                        });
                        cursor = new_cursor;
                        text = converted;
                    }
                    let q =
                        mention::query(&text, cursor).map(|(_, sigil, q)| (sigil, q.to_owned()));
                    let slash_q = text.starts_with('/').then(|| text.clone());
                    let _ = store_weak.update(cx, |st, cx| {
                        st.autocomplete_idx = 0;
                        st.dispatch(Action::SetDraft(text), cx);
                        st.dispatch(Action::MentionQuery(q), cx);
                        if let Some(sq) = slash_q {
                            st.dispatch(Action::SlashQuery(sq), cx);
                        }
                    });
                }));
            });
            e
        };
        let edit_input = {
            let e = multi_input("Edit message...", cx);
            let store_weak = cx.weak_entity();
            e.update(cx, |s, _| {
                s.chromeless = true;
                s.multiline = true;
                s.min_rows = 1;
                s.on_change = Some(Arc::new(move |text, _, cx| {
                    let _ = store_weak.update(cx, |st, cx| {
                        st.dispatch(Action::SetEditText(text), cx);
                    });
                }));
            });
            e
        };
        super::in_app_keys::prime_overrides(cx, layout.in_app_keybinds.clone());
        super::views::composer::ensure_composer_keybindings(cx);
        super::views::dialogs::ensure_switcher_keybindings(cx);
        super::views::inbox::ensure_inbox_keybindings(cx);
        super::views::header::ensure_search_keybindings(cx);
        let search_input = single_input("Search messages...", cx);
        let sidebar_filter_input = single_input("Filter conversations...", cx);
        let forward_filter_input = single_input("Filter target rooms...", cx);
        let switcher_input = single_input("Where would you like to go?", cx);
        let settings_search_input = single_input("Search settings", cx);
        let emoji_search_input = single_input("Search emoji...", cx);
        let activities_search_input = single_input("Search", cx);
        let activities_scroll = observed_scroll(false, cx);

        let chess_activity = Self::new_chess_activity(&layout, cx);

        let display_name_input = single_input("Display Name (e.g. Alice)", cx);
        let secret_key_input = single_input("nsec1... or 64-character hex", cx);
        let bunker_uri_input = single_input("bunker://... or user@domain.com", cx);
        let backup_path_input = single_input("Select backup file (.json)", cx);
        let backup_passphrase_input = single_input("Passphrase (if encrypted)", cx);
        let backup_secret_input = single_input("nsec1...", cx);

        let join_link_input = single_input("cordn1... or a Cordn web link", cx);
        let create_group_name_input = single_input("e.g. Weekend Builders", cx);
        let create_group_topic_input = single_input("Optional topic or description", cx);
        let create_group_icon_input = single_input("🪢", cx);
        let create_group_image_input = single_input("https://example.com/group.png", cx);
        let create_group_member_search = single_input("Search people on this coordinator", cx);
        let new_dm_pubkey_input = single_input("Recipient npub1... or hex pubkey", cx);
        let add_coord_pubkey_input = single_input("Coordinator npub1... or hex pubkey", cx);
        let add_coord_label_input = single_input("Display label (optional)", cx);
        let add_coord_relay_input = single_input("wss://relay.example.com", cx);
        let coord_relay_edit_input = single_input("wss://relay.example.com", cx);
        let coord_label_edit_input = single_input("e.g. Hushwire Pro", cx);
        let add_hushwire_input = single_input("https://hushwire.example.com", cx);
        let invite_member_input = single_input("npub1... or hex pubkey", cx);
        let invite_custom_origin_input = {
            let e = single_input("https://your-client.example/app/", cx);
            let store_weak = cx.weak_entity();
            e.update(cx, |s, _| {
                s.on_change = Some(Arc::new(move |text, _, cx| {
                    let _ = store_weak.update(cx, |st, cx| {
                        st.layout.invite_link_custom = text.trim().to_owned();
                        st.schedule_save_layout(cx);
                    });
                }));
            });
            if !layout.invite_link_custom.is_empty() {
                let initial = layout.invite_link_custom.clone();
                e.update(cx, |s, cx| s.set_content(initial, cx));
            }
            e
        };
        let channel_name_input = single_input("Group name", cx);
        let channel_topic_input = single_input("Optional description", cx);
        let channel_icon_input = single_input("Emoji or letter", cx);
        let channel_picture_input = single_input("https://…", cx);
        let poll_question_input = single_input("Ask a question...", cx);
        let poll_option_inputs = (0..4)
            .map(|i| single_input(&format!("Option {}", i + 1), cx))
            .collect();
        let forward_note_input = single_input("Add an optional message...", cx);
        let profile_display_input = single_input("Display name", cx);
        let profile_name_input = single_input("Handle / username", cx);
        let profile_about_input = multi_input("Tell people about yourself...", cx);
        let profile_avatar_input = single_input("https://... avatar URL", cx);
        let profile_nip05_input = single_input("name@domain.com", cx);
        let profile_banner_input = single_input("https://... banner URL", cx);
        let export_passphrase_input = single_input("Passphrase for backup encryption", cx);
        let md_conn_input = single_input("Pairing code", cx);
        let add_relay_input = single_input("wss://...", cx);
        let add_search_relay_input = single_input("wss://...", cx);
        let add_blossom_input = single_input("https://...", cx);
        let custom_theme_name_input = single_input("Custom theme name", cx);
        let custom_emoji_shortcode_input = single_input("Shortcode (e.g. pepejam)", cx);
        let custom_emoji_url_input = single_input("Image or GIF URL (https://...)", cx);
        let petname_input = single_input("Private nickname...", cx);
        let dm_petname_input = single_input("Private nickname...", cx);
        let greeting_input = multi_input("Welcome to the group...", cx);

        let rail_scroll = observed_scroll(false, cx);
        let sidebar_scroll = observed_scroll(false, cx);
        let right_panel_scroll = observed_scroll(false, cx);
        let inbox_scroll = observed_scroll(false, cx);
        let events_page_scroll = observed_scroll(false, cx);
        let settings_nav_scroll = observed_scroll(false, cx);
        let settings_body_scroll = observed_scroll(false, cx);
        let pins_scroll = observed_scroll(false, cx);
        let emoji_scroll = observed_scroll(false, cx);
        let composer_scroll = observed_scroll(false, cx);
        let switcher_scroll = observed_scroll(false, cx);
        let forward_scroll = observed_scroll(false, cx);
        let share_sources_scroll = observed_scroll(false, cx);
        let saved_accounts_scroll = observed_scroll(false, cx);

        let wake_task = cx.spawn(async move |this, cx| {
            while let Some(ev) = wake_rx.recv().await {
                let ok = this
                    .update(cx, |store, cx| {
                        store.handle_wake_event(ev, cx);
                        cx.notify();
                    })
                    .is_ok();
                if !ok {
                    break;
                }
            }
        });

        // OS intents queued ahead of the UI (notification taps, warm deep
        // links) land in platform_hooks from binder threads; move them into
        // the store on a cadence so they survive sign-in and room sync.
        // Android's JNI and macOS's openURLs are what feed the queues.
        #[cfg(any(target_os = "android", target_os = "macos"))]
        let external_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(400))
                    .await;
                let links = crate::platform_hooks::drain_pending_links();
                let room = crate::platform_hooks::take_room_open();
                if links.is_empty() && room.is_none() {
                    continue;
                }
                let ok = this
                    .update(cx, |store, cx| {
                        store.ingest_external(links, room, cx);
                    })
                    .is_ok();
                if !ok {
                    break;
                }
            }
        }));
        #[cfg(not(any(target_os = "android", target_os = "macos")))]
        let external_task: Option<Task<()>> = None;

        // Whether linked Nostr notes are looked up, before the backend
        // builds its first timeline.
        hushroom_core::chat::set_starting_embedded_notes(layout.embedded_notes.unwrap_or(true));
        hushroom_core::chat::set_starting_last_messages(
            layout.sidebar_layout == crate::ui::layout_prefs::SidebarLayout::FolderRail,
        );
        let mut app = Application::default();
        // The saved choice, which the switch in settings shows: on unless
        // turned off. Without this it held only once the switch was turned.
        app.dispatch(Action::StripTracking(layout.strip_tracking.unwrap_or(true)));
        // And what loads without being asked for, before anything does.
        hushroom_core::chat::set_starting_media_privacy(layout.media_privacy());
        app.dispatch(Action::MediaPrivacy(layout.media_privacy()));
        // The DMs and groups pinned on this device live in layout.json,
        // one entry per account; Connected loads the signed-in one's, so
        // nothing is pinned before then. A build without accounts keeps
        // the device-wide list it always had.
        #[cfg(not(feature = "cordn"))]
        if !preview {
            app.state.pinned = layout.pinned.clone();
        }
        let initial_sidebar_open = !layout.sidebar_collapsed;
        let initial_share_res = layout.effective_share_resolution();
        let initial_share_fps = layout.effective_share_fps();

        let mut store = Self {
            app,
            backend: None,
            runtime: runtime.clone(),
            root: root.clone(),
            layout,
            images: ImageCache::default(),
            #[cfg(feature = "cordn")]
            coordinator_icons: Default::default(),
            image_view: ImageView::default(),
            image_area: Rc::new(Cell::new(None)),
            image_sharp: std::cell::RefCell::new(None),
            emoji_list: Arc::new(emoji_catalog::catalog()),
            devices: VoiceDeviceCatalog::default(),
            exit_reason,
            restart_requested: false,

            notifier,
            tray,
            _instance: instance,
            wake_tx,
            keybinds_watcher: None,
            keybind_status: KeybindStatus::default(),
            recording_ptt: false,
            recording_keybind_id: None,
            recording_in_app_key: None,
            key_recorder: keybinds::Recorder::default(),
            selected_message_ids: std::collections::BTreeSet::new(),

            input_meter: None,
            testing_mic: false,
            quick_mic_open: false,
            mic_meter_armed: false,
            quick_spk_open: false,
            meter_level: 0.0,
            meter_speaking: false,
            testing_camera: false,
            camera_frame: None,
            camera_preview_feed: None,
            camera_preview_handle: None,
            graphics_notice,

            call_connected_at: None,
            call_stage_height: 320.0,
            call_stage_collapsed: false,
            call_focused_tile: None,
            call_fullscreen: false,
            share_menu_anchor: None,
            share_sources: Vec::new(),
            share_selected_idx: 0,
            share_resolution: initial_share_res,
            share_fps: initial_share_fps,
            call_link_anchor: None,
            pip_corner_bottom: false,
            pip_corner_left: false,
            volume_popover_target: None,
            call_chat_open: false,
            call_stage_members_expanded: false,
            stream_watch: StreamWatchTracker::default(),
            disabled_video_peers: HashSet::new(),
            pip_dismissed_key: None,
            popout_window: None,
            popout_opening: false,
            popout_target_tile: None,
            invite_dialog_room: None,
            channel_overview_room: None,
            channel_category_selected: None,
            synced_channel_dialog_room: None,
            last_voice_phase: voice::Phase::Disconnected,
            call_audio_mode: None,
            speaker_on: false,

            activities_modal_open: false,
            activities_target_room: None,
            activities_search_input,
            activities_scroll,
            chess_activity,
            chess_activity_open: false,
            chess_room_id: None,
            active_chess_game_id: "chess-local".to_owned(),
            processed_chess_items: HashSet::new(),

            updates: UpdateState::default(),

            pending_link: if preview { None } else { open_link },
            pending_links: Default::default(),
            pending_room_open: None,
            pending_invite_copy: None,
            sidebar_open: initial_sidebar_open,
            chat_filter: Default::default(),
            mobile_drawer_open: false,
            theme_popover_open: false,
            invite_qr_open: false,
            security_modal_open: false,
            room_details_open: None,
            mute_dialog_room: None,
            room_row_menu: None,
            switcher_filter: SwitcherFilter::All,
            switcher_selected_idx: 0,
            right_inspector_tab: RightInspectorTab::Members,
            settings_open: false,
            settings_nav_open: false,
            active_settings: SettingsSection::Account,
            inbox_open: false,
            events_page: None,
            inbox_tab: InboxTab::Unreads,
            inbox_selected_idx: 0,
            pins_open: false,
            add_people_open: false,
            emoji_picker: None,
            expression_tab: ExpressionTab::Emoji,
            gif_shrink_inline: false,
            add_custom_emoji_open: false,
            frequent_custom_emojis: vec![
                "happy".into(),
                "love".into(),
                "celebrate".into(),
                "laugh".into(),
                "wave".into(),
                "cool".into(),
                "wink".into(),
                "think".into(),
            ],
            create_group_is_voice: false,
            create_group_show_advanced: false,
            create_group_coordinator: None,
            create_group_members: Vec::new(),
            create_group_admins: Vec::new(),
            new_dm_show_advanced: false,
            new_dm_coordinator: None,
            people_directory: None,
            gif_search: Default::default(),
            people_directory_asked: None,
            people_directory_count: 0,
            people_directory_place: Default::default(),
            people_directory_known_only: true,
            people_directory_coordinator: None,
            people_search_injected: None,
            code_snippet_open: false,
            composer_plus_open: false,
            sign_in_tab: SignInTab::NewIdentity,
            join_tab: JoinTab::JoinLink,
            selected_coordinator_idx: 0,
            revealed_spoilers: HashSet::new(),
            editing_theme_id: None,
            editing_theme_draft: None,
            theme_filter_cat: 0,
            autocomplete_idx: 0,
            confirm_sign_out: false,
            key_package_answers: HashSet::new(),
            event_inputs: crate::ui::views::calendar::EventInputs::new(cx),
            event_form: None,
            event_to_cancel: None,
            reveal_secret_key: false,
            sign_in_error: None,
            saved_accounts: Default::default(),
            saved_pictures: Default::default(),
            sign_in_adding_account: false,
            saved_accounts_scroll,
            confirm_set_aside: None,
            confirm_switch_account: None,
            pending_starter_links: HashSet::new(),
            confirm_remove_coordinator: None,
            confirm_new_pairing_code: false,
            confirm_unlink_device: false,
            sync_stopped_seen: None,
            key_storage_line: None,
            sign_in_busy: false,
            author_display_name: None,
            author_about: None,
            author_avatar: None,
            author_fetching: false,

            timeline_list: new_timeline_list(),
            timeline_list_sync: (0, None, None),
            timeline_row_stamps: Vec::new(),
            expanded_messages: HashSet::new(),
            timeline_viewport: std::cell::RefCell::new(TimelineViewportPass::default()),
            rail_scroll,
            sidebar_scroll,
            right_panel_scroll,
            message_details: None,
            timeline_last_scroll: None,
            timeline_scroll_watch: false,
            inbox_scroll,
            events_page_scroll,
            settings_nav_scroll,
            settings_body_scroll,
            pins_scroll,
            emoji_scroll,
            composer_scroll,
            switcher_scroll,
            forward_scroll,
            share_sources_scroll,

            active_timeline_len: 0,
            synced_room_id: None,
            synced_reset_version: 0,
            synced_selection_version: 0,
            synced_jump_seq: NO_JUMP_SEEN,
            synced_unread_seq: 0,
            synced_edit_item: None,
            synced_petname: None,
            synced_dm_petname: None,
            synced_greet_room: None,
            synced_video_key: None,
            video_popout_open: false,

            composer_input,
            edit_input,
            search_input,
            sidebar_filter_input,
            forward_filter_input,
            switcher_input,
            settings_search_input,
            emoji_search_input,

            display_name_input,
            secret_key_input,
            bunker_uri_input,
            backup_path_input,
            backup_passphrase_input,
            backup_secret_input,
            nip46_connect_uri: None,
            nip46_connect_status: None,

            join_link_input,
            create_group_name_input,
            create_group_topic_input,
            create_group_icon_input,
            create_group_image_input,
            create_group_member_search,
            new_dm_pubkey_input,
            people_directory_list: gpui::UniformListScrollHandle::new(),
            add_coord_pubkey_input,
            add_coord_label_input,
            add_coord_relay_input,
            editing_coord_relays: None,
            coord_relay_edit_input,
            editing_coord_label: None,
            coord_label_edit_input,
            invite_member_input,
            invite_custom_origin_input,
            channel_name_input,
            channel_topic_input,
            channel_icon_input,
            channel_picture_input,
            poll_question_input,
            poll_option_inputs,
            forward_note_input,
            profile_display_input,
            profile_name_input,
            profile_about_input,
            profile_avatar_input,
            profile_nip05_input,
            profile_banner_input,
            export_passphrase_input,
            md_conn_input,
            add_relay_input,
            add_search_relay_input,
            add_blossom_input,
            add_hushwire_input,
            custom_theme_name_input,
            custom_emoji_shortcode_input,
            custom_emoji_url_input,
            petname_input,
            dm_petname_input,
            greeting_input,

            backend_generation: 0,
            _backend_task: None,
            _wake_task: wake_task,
            _external_task: external_task,
            _meter_task: None,
            _layout_save_task: None,
            _call_clock_task: None,
            _video_pump_task: None,
            _nip46_qr_task: None,
            _update_install_task: None,
            _update_poll_task: None,
        };

        store.restart_keybinds_watcher();
        // Audio & video hardware devices are enumerated lazily on demand
        // (Voice settings, quick device popover, or active voice calls)
        // to keep startup lean and avoid eager AV subsystem allocation.

        if preview {
            store.dispatch(Action::Preview, cx);
        } else if let Some(pk) = chat::startup_account(&root) {
            store.dispatch(Action::Restore(pk), cx);
        }

        // The samples are shown offline, so `--preview` asks nothing.
        if !preview && store.layout.checks_for_updates() {
            store.check_for_updates(cx);
        }
        store.fetch_author_profile(cx);

        store
    }

    /// How long the floating date pill stays after the timeline stops scrolling.
    pub const SCROLL_DATE_LINGER: Duration = Duration::from_millis(1000);

    /// Notes that the timeline scrolled, and re-renders once it has been
    /// still for [`Self::SCROLL_DATE_LINGER`] so the date pill goes away.
    pub fn note_timeline_scroll(&mut self, cx: &mut Context<Self>) {
        self.timeline_last_scroll = Some(Instant::now());
        if self.timeline_scroll_watch {
            return;
        }
        self.timeline_scroll_watch = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let Ok(done) = this.update(cx, |s, cx| {
                    let idle = s
                        .timeline_last_scroll
                        .is_none_or(|t| t.elapsed() >= Self::SCROLL_DATE_LINGER);
                    if idle {
                        s.timeline_scroll_watch = false;
                        cx.notify();
                    }
                    idle
                }) else {
                    return;
                };
                if done {
                    return;
                }
            }
        })
        .detach();
    }

    /// The accounts saved on this device, for the sign-in screen's picker.
    /// Finding them out opens each account's database, so the list is kept
    /// until something could have changed it: an account connecting or
    /// leaving, a sign-in failing, one set aside, the picker opening, or
    /// the avatar preference changing — see [`Self::forget_saved_accounts`].
    pub fn saved_accounts(&self) -> Arc<Vec<chat::SavedAccount>> {
        self.saved_accounts
            .get_or(|| Arc::new(chat::saved_accounts(&self.root)))
    }

    /// Forgets the scanned list, so the next [`Self::saved_accounts`] reads
    /// the folders again.
    pub fn forget_saved_accounts(&self) {
        self.saved_accounts.forget();
    }

    /// A saved account's picture, from the small copy its folder keeps:
    /// none with Load avatars and banners off, when nothing is read. A copy
    /// is decoded once per file and kept, so a picker of several accounts
    /// does not decode the same pictures every frame.
    pub fn saved_account_picture(&self, account: &chat::SavedAccount) -> Option<Arc<RenderImage>> {
        let file = if self.app.state.media.avatars {
            account.picture_file.clone()
        } else {
            None
        };
        let Some(file) = file else {
            return None;
        };
        let written = std::fs::metadata(&file).and_then(|m| m.modified()).ok();
        {
            let kept = self.saved_pictures.borrow();
            if let Some((at, image)) = kept.get(&file)
                && *at == written
            {
                return image.clone();
            }
        }
        if let Some((_, Some(image))) = self.saved_pictures.borrow_mut().remove(&file) {
            self.images.retire(image);
        }
        let image = super::images::path_to_thumbnail(&file, 96);
        self.saved_pictures
            .borrow_mut()
            .insert(file, (written, image.clone()));
        image
    }

    /// Lets go of the kept pictures of accounts no longer saved, or of all
    /// of them when avatars are off.
    pub fn prune_saved_account_pictures(&self, accounts: &[chat::SavedAccount]) {
        let keep: HashSet<PathBuf> = if self.app.state.media.avatars {
            accounts
                .iter()
                .filter_map(|account| account.picture_file.clone())
                .collect()
        } else {
            HashSet::new()
        };
        let stale: Vec<Option<Arc<RenderImage>>> = self
            .saved_pictures
            .borrow_mut()
            .extract_if(|path, _| !keep.contains(path))
            .map(|(_, picture)| picture.1)
            .collect();
        for image in stale.into_iter().flatten() {
            self.images.retire(image);
        }
    }

    /// The saved accounts the signed-in one can switch to: not locked, not
    /// itself, at most five for a menu.
    #[cfg(feature = "cordn")]
    pub fn switchable_accounts(&self) -> Vec<chat::SavedAccount> {
        let active = self
            .app
            .state
            .account
            .as_deref()
            .and_then(hushroom_core::cordn::normalize_pubkey);
        self.saved_accounts()
            .iter()
            .filter(|account| !account.is_locked())
            .filter(|account| {
                active
                    .as_deref()
                    .is_none_or(|pk| !account.pubkey.eq_ignore_ascii_case(pk))
            })
            .take(5)
            .cloned()
            .collect()
    }

    /// Switches the signed-in identity to `next` — `Some` its pubkey, or
    /// `None` for the sign-in picker — asking first when a call is up.
    /// Ignored while busy, sending, previewing or signed out.
    #[cfg(feature = "cordn")]
    pub fn request_switch_account(&mut self, next: Option<String>, cx: &mut Context<Self>) {
        if self.app.state.busy
            || !self.app.state.sending.is_empty()
            || self.app.state.preview
            || self.app.state.account.is_none()
        {
            return;
        }
        if self.app.state.voice.room.is_some() {
            self.confirm_switch_account = Some(next);
            cx.notify();
            return;
        }
        self.dispatch(Action::SwitchAccount(next), cx);
    }

    /// Empties the sign-in form's credential fields and stops a NIP-46 QR
    /// session: what was typed belongs to the attempt that just started,
    /// and nothing sensitive stays on screen for the next one.
    fn clear_sign_in_credentials(&mut self, cx: &mut Context<Self>) {
        for input in [
            self.secret_key_input.clone(),
            self.bunker_uri_input.clone(),
            self.backup_passphrase_input.clone(),
            self.backup_secret_input.clone(),
            self.md_conn_input.clone(),
        ] {
            input.update(cx, |s, cx| s.set_content("", cx));
        }
        self.reveal_secret_key = false;
        #[cfg(feature = "cordn")]
        self.stop_nostrconnect_qr();
    }

    /// The sign-in picker gives way to the identity form.
    pub fn sign_in_add_account(&mut self, cx: &mut Context<Self>) {
        self.sign_in_adding_account = true;
        self.forget_saved_accounts();
        self.refresh_key_storage_line();
        cx.notify();
    }

    /// Back to the picker of saved identities, its list read afresh.
    pub fn sign_in_saved_accounts(&mut self, cx: &mut Context<Self>) {
        self.sign_in_adding_account = false;
        self.sign_in_tab = SignInTab::NewIdentity;
        self.sign_in_error = None;
        self.clear_sign_in_credentials(cx);
        self.forget_saved_accounts();
        self.refresh_key_storage_line();
        cx.notify();
    }

    /// The npub the per-account layout entries are keyed by — `None` with
    /// nobody signed in, where the device-wide lists still answer.
    fn active_layout_account(&self) -> Option<String> {
        if self.app.state.preview {
            return None;
        }
        self.app
            .state
            .account
            .clone()
            .filter(|account| !account.is_empty())
    }

    /// Whether `npub` is the account the pre-accounts layout lists belong
    /// to: the one whose folder was there before `accounts/` existed.
    #[cfg(feature = "cordn")]
    fn layout_lists_belong_to(&self, npub: &str) -> bool {
        hushroom_core::cordn_chat::legacy_pubkey(&self.root)
            .and_then(|pk| hushroom_core::cordn::encode_npub(&pk))
            .is_some_and(|owner| owner == npub)
    }

    /// Shows the pins `npub`'s account saved. With no entry of its own only
    /// the account that owned the folder before accounts reads the legacy
    /// list; anyone else starts with nothing pinned.
    fn load_account_pins(&mut self, npub: &str) {
        if let Some(pins) = self.layout.pinned_by_account.get(npub) {
            self.app.state.pinned = pins.clone();
            return;
        }
        #[cfg(feature = "cordn")]
        let legacy = self.layout_lists_belong_to(npub);
        #[cfg(not(feature = "cordn"))]
        let legacy = true;
        self.app.state.pinned = if legacy {
            self.layout.pinned.clone()
        } else {
            Vec::new()
        };
    }

    /// Empties the text fields a session filled, so the next account's
    /// forms open blank rather than on the last one's words.
    fn wipe_inputs(inputs: &[Entity<InputState>], cx: &mut Context<Self>) {
        for input in inputs {
            input.update(cx, |s, cx| s.set_content("", cx));
        }
    }

    /// Everything the signed-in account owned on screen, in caches and in
    /// form fields goes when it signs out or is parked for another: the
    /// backend and its event task first — a switch's Start effect that
    /// follows opens the next ones — then its pictures, dialogs, drafts,
    /// lists and settings panes. Device-level choices (theme, privacy,
    /// sound, catalogs) and the sign-in picker's own state stay.
    fn clear_account_ui(&mut self, cx: &mut Context<Self>) {
        self.backend_generation = self.backend_generation.wrapping_add(1);
        self.backend = None;
        self._backend_task = None;

        // Windows, hardware tests and surfaces the session had open.
        self.settings_open = false;
        self.settings_nav_open = false;
        self.active_settings = SettingsSection::Account;
        self.pending_link = None;
        self.pending_links.clear();
        self.pending_room_open = None;
        self.mobile_drawer_open = false;
        self.theme_popover_open = false;
        self.call_chat_open = false;
        self.recording_ptt = false;
        self.recording_keybind_id = None;
        self.testing_mic = false;
        self.quick_mic_open = false;
        self.mic_meter_armed = false;
        self.quick_spk_open = false;
        self.sync_input_meter(cx);
        if self.testing_camera
            || self.camera_preview_handle.is_some()
            || self.camera_preview_feed.is_some()
        {
            self.testing_camera = false;
            self.camera_preview_handle = None;
            self.camera_preview_feed = None;
        }
        self.close_stream_popout(cx);
        self.inbox_tab = InboxTab::default();
        self.frequent_custom_emojis.clear();

        self.images.clear_account();
        #[cfg(feature = "cordn")]
        self.clear_coordinator_icons();
        for (_, (_, image)) in self.saved_pictures.borrow_mut().drain() {
            if let Some(image) = image {
                self.images.retire(image);
            }
        }
        self.forget_saved_accounts();
        self.pending_starter_links.clear();

        self.sign_in_adding_account = false;
        self.sign_in_error = None;
        self.sign_in_tab = SignInTab::NewIdentity;
        self.sign_in_busy = false;
        self.clear_sign_in_credentials(cx);

        // The join form, coordinators, invites and polls of the session.
        self.join_tab = JoinTab::default();
        self.invite_dialog_room = None;
        self.channel_overview_room = None;
        self.channel_category_selected = None;
        self.synced_channel_dialog_room = None;
        self.add_people_open = false;
        self.security_modal_open = false;
        self.invite_qr_open = false;
        self.confirm_remove_coordinator = None;
        self.confirm_new_pairing_code = false;
        self.confirm_unlink_device = false;
        self.confirm_sign_out = false;
        self.confirm_set_aside = None;
        self.confirm_switch_account = None;
        self.editing_coord_relays = None;
        self.editing_coord_label = None;
        self.pending_invite_copy = None;

        // Inbox, pins, details and pages opened over the session.
        self.inbox_open = false;
        self.pins_open = false;
        self.room_details_open = None;
        self.mute_dialog_room = None;
        self.message_details = None;
        self.room_row_menu = None;
        self.events_page = None;
        self.event_form = None;
        self.event_to_cancel = None;
        self.event_inputs = crate::ui::views::calendar::EventInputs::new(cx);
        self.activities_modal_open = false;
        self.activities_target_room = None;

        // The profile editor and the petname/greeting sync markers. The
        // public Hushroom author fields are the install's, not the
        // account's, and stay.
        self.synced_petname = None;
        self.synced_dm_petname = None;
        self.synced_greet_room = None;

        // Groups, DMs and coordinator pickers in progress.
        self.create_group_is_voice = false;
        self.create_group_show_advanced = false;
        self.create_group_coordinator = None;
        self.create_group_members.clear();
        self.create_group_admins.clear();
        self.new_dm_show_advanced = false;
        self.new_dm_coordinator = None;
        self.forget_people_directory();
        self.people_directory_place = Default::default();
        self.people_directory_count = 0;
        self.people_directory_list = gpui::UniformListScrollHandle::new();
        self.selected_coordinator_idx = 0;

        // Conversation-bound view state.
        self.chat_filter = Default::default();
        self.switcher_filter = Default::default();
        self.switcher_selected_idx = 0;
        self.revealed_spoilers.clear();
        self.expanded_messages.clear();
        self.key_package_answers.clear();
        self.sync_stopped_seen = None;
        self.image_view = ImageView::default();
        if let Some(image) = self.image_sharp.replace(None) {
            self.images.retire(image);
        }
        self.image_area.set(None);
        self.gif_search = Default::default();
        self.code_snippet_open = false;
        self.composer_plus_open = false;
        self.emoji_picker = None;
        self.expression_tab = Default::default();
        self.gif_shrink_inline = false;
        self.add_custom_emoji_open = false;
        self.autocomplete_idx = 0;

        // Chess belongs to the account: a fresh activity, not a reset,
        // which would announce a new invite.
        self.chess_activity = Self::new_chess_activity(&self.layout, cx);
        self.chess_activity_open = false;
        self.chess_room_id = None;
        self.active_chess_game_id = "chess-local".to_owned();
        self.processed_chess_items.clear();

        // Scroll offsets of the account's pages.
        for scroll in [
            &self.inbox_scroll,
            &self.pins_scroll,
            &self.events_page_scroll,
            &self.forward_scroll,
            &self.switcher_scroll,
            &self.rail_scroll,
            &self.right_panel_scroll,
            &self.settings_body_scroll,
            &self.saved_accounts_scroll,
            &self.sidebar_scroll,
        ] {
            scroll.update(cx, |s, _| s.set_scroll_y_synced(0.0));
        }

        // Every text field the session could have filled.
        let mut inputs = vec![
            self.edit_input.clone(),
            self.search_input.clone(),
            self.sidebar_filter_input.clone(),
            self.forward_filter_input.clone(),
            self.forward_note_input.clone(),
            self.switcher_input.clone(),
            self.settings_search_input.clone(),
            self.emoji_search_input.clone(),
            self.display_name_input.clone(),
            self.backup_path_input.clone(),
            self.export_passphrase_input.clone(),
            self.join_link_input.clone(),
            self.create_group_name_input.clone(),
            self.create_group_topic_input.clone(),
            self.create_group_icon_input.clone(),
            self.create_group_image_input.clone(),
            self.create_group_member_search.clone(),
            self.new_dm_pubkey_input.clone(),
            self.add_coord_pubkey_input.clone(),
            self.add_coord_label_input.clone(),
            self.add_coord_relay_input.clone(),
            self.coord_relay_edit_input.clone(),
            self.coord_label_edit_input.clone(),
            self.invite_member_input.clone(),
            self.channel_name_input.clone(),
            self.channel_topic_input.clone(),
            self.channel_icon_input.clone(),
            self.channel_picture_input.clone(),
            self.poll_question_input.clone(),
            self.profile_display_input.clone(),
            self.profile_name_input.clone(),
            self.profile_about_input.clone(),
            self.profile_avatar_input.clone(),
            self.profile_nip05_input.clone(),
            self.profile_banner_input.clone(),
            self.add_relay_input.clone(),
            self.add_search_relay_input.clone(),
            self.add_blossom_input.clone(),
            self.add_hushwire_input.clone(),
            self.custom_theme_name_input.clone(),
            self.custom_emoji_shortcode_input.clone(),
            self.custom_emoji_url_input.clone(),
            self.petname_input.clone(),
            self.dm_petname_input.clone(),
            self.greeting_input.clone(),
            self.activities_search_input.clone(),
        ];
        inputs.extend(self.poll_option_inputs.iter().cloned());
        Self::wipe_inputs(&inputs, cx);

        // Toasts the old session queued would otherwise float over the
        // next account's first screen.
        loop {
            let toasts = kit::ui::toast::ToastStore::list(cx);
            if toasts.is_empty() {
                break;
            }
            for toast in toasts {
                kit::ui::toast::ToastStore::dismiss(toast.id, cx);
            }
        }

        cx.notify();
    }

    /// How a join by link went, as the backend reports it: a starter
    /// room's pending request settles, and the outcome is announced —
    /// nothing was announced when the request was sent.
    #[cfg(feature = "cordn")]
    fn join_link_resulted(
        &mut self,
        link: &str,
        result: &Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        // Only the in-flight mark is this session's; whether the request
        // was sent lives in the account's store, so it survives a restart.
        self.pending_starter_links.remove(link);
        match result {
            Ok(()) => {
                toast_success(
                    "Join request sent",
                    Some("The room opens automatically when you're let in"),
                    cx,
                );
            }
            Err(err) => {
                // A member's own room can beat the room list's first
                // sync: the store already knows them, so the request
                // fails "already in this room". Open it once the lists
                // carry it, the way a room a join request waited on does.
                if err == "You are already in this room"
                    && let Some(hushroom_core::cordn::links::CordnLink::Group { reference, .. }) =
                        hushroom_core::cordn::links::parse(link).link
                {
                    let rid = hushroom_core::cordn_chat::room_id(&reference.gid);
                    let effects = self.app.apply(Event::RequestedRoomJoined(rid));
                    self.run_effects(effects, cx);
                } else {
                    toast_error("Couldn't send the join request", Some(err.clone()), cx);
                }
            }
        }
        cx.notify();
    }

    /// Asks to join one of the instance's starter rooms. The button is
    /// disabled while the request is being sent or waiting for a Welcome.
    #[cfg(feature = "cordn")]
    pub fn request_starter_room(&mut self, link: &str, cx: &mut Context<Self>) {
        if self.app.state.account.is_none()
            || self.app.state.busy
            || self.app.state.preview
            || self.backend.is_none()
            || self.pending_starter_links.contains(link)
            || self.starter_link_requested(link)
        {
            return;
        }
        self.pending_starter_links.insert(link.to_owned());
        if !self.open_cordn_link(link, cx) {
            self.pending_starter_links.remove(link);
        }
        cx.notify();
    }

    /// Whether `link` is a starter room's request still on its way, for
    /// the card's "Sending request…" state.
    #[cfg(feature = "cordn")]
    pub fn starter_link_pending(&self, link: &str) -> bool {
        self.pending_starter_links.contains(link)
    }

    /// Whether `link`'s join request was sent and still waits on the
    /// coordinator, for the card's "Waiting to join" state. The answer is
    /// the account's own record, so it holds across restarts.
    #[cfg(feature = "cordn")]
    pub fn starter_link_requested(&self, link: &str) -> bool {
        let Some(hushroom_core::cordn::links::CordnLink::Group { reference, .. }) =
            hushroom_core::cordn::links::parse(link).link
        else {
            return false;
        };
        let Some(snapshot) = self.app.state.cordn.as_ref() else {
            return false;
        };
        snapshot.sent_join_requests.iter().any(|r| {
            r.gid == reference.gid
                && reference
                    .coordinator_pubkey
                    .as_deref()
                    .is_none_or(|pk| r.coordinator.eq_ignore_ascii_case(pk))
        })
    }

    pub fn dispatch(&mut self, action: Action, cx: &mut Context<Self>) {
        // The avatar preference decides which kept account pictures show;
        // everything else about the saved list waits for a real change.
        let avatars_changed = matches!(action, Action::MediaPrivacy(_));
        if avatars_changed {
            self.saved_accounts.forget();
        }
        let action = crate::ui::views::chat_list::select_where_listed(
            self.layout.sidebar_layout,
            &self.app.state,
            action,
        );
        if matches!(&action, Action::ViewImage { .. } | Action::CloseImage) {
            // A picture opened again starts whole, not where it was left.
            self.image_view = ImageView::default();
        }
        if matches!(&action, Action::CloseJoin) {
            // A picked coordinator must never silently leak into later groups/DMs.
            self.create_group_coordinator = None;
            self.create_group_show_advanced = false;
            self.create_group_members.clear();
            self.create_group_admins.clear();
            self.new_dm_coordinator = None;
            self.new_dm_show_advanced = false;
            self.forget_people_directory();
            self.app.state.people_search = None;
        }
        if matches!(
            &action,
            Action::Voice(voice::Command::Watch(_) | voice::Command::GoLive(_)) | Action::GoToCall
        ) {
            self.pip_dismissed_key = None;
        }
        if matches!(
            &action,
            Action::SelectRoom(_) | Action::Open(_) | Action::Navigate(_)
        ) {
            // Going to a conversation leaves the Events page, also when it
            // is the conversation the page was opened over.
            self.events_page = None;
            self.selected_message_ids.clear();
        }
        let is_send = matches!(action, Action::Send);
        let opens_directory = matches!(action, Action::OpenJoinServer)
            .then(|| match self.join_tab {
                JoinTab::NewDm => Some(crate::ui::views::people_directory::DirectoryPlace::NewDm),
                JoinTab::CreateGroup => {
                    Some(crate::ui::views::people_directory::DirectoryPlace::CreateGroup)
                }
                _ => None,
            })
            .flatten();
        let effects = self.app.dispatch(action);
        self.run_effects(effects, cx);
        self.keep_pins(cx);
        if avatars_changed {
            let accounts = self.saved_accounts();
            self.prune_saved_account_pictures(&accounts);
        }
        if let Some(place) = opens_directory {
            self.look_up_people_directory(place, cx);
        }
        let started = self
            .app
            .state
            .selected
            .as_ref()
            .is_some_and(|room| self.app.state.sending.contains(room));
        if is_send && (started || self.app.state.draft().is_empty()) {
            self.composer_input.update(cx, |s, cx| {
                s.set_content("", cx);
                s.visual_row_count = 1;
            });
            self.composer_scroll
                .update(cx, |sc, _| sc.set_scroll_y_synced(0.0));
            self.timeline_list.scroll_to_end();
        }
        self.after_state_change(cx);
        cx.notify();
    }

    /// Flushes the live composer buffer into `AppState::draft` and dispatches `Action::Send`,
    /// clearing the composer input immediately on send.
    pub fn send_current_message(&mut self, cx: &mut Context<Self>) {
        // An emoticon the message ends with never had a space typed after
        // it, so the composer's live conversion passed it by; it converts
        // here instead, that `:D` sends its `😄` either way.
        let mut current = self.composer_input.read(cx).content.to_string();
        if let Some(converted) = emoticons::convert_at_end(&current) {
            self.composer_input.update(cx, |inp, cx| {
                inp.set_content(converted.clone(), cx);
            });
            current = converted;
        }
        if current != self.app.state.draft() {
            let effects = self.app.dispatch(Action::SetDraft(current));
            self.run_effects(effects, cx);
        }
        if self.app.state.can_send() {
            self.dispatch(Action::Send, cx);
        }
    }

    /// Flushes the live inline edit buffer into `AppState::edit` and dispatches `Action::SaveEdit`.
    pub fn save_current_edit(&mut self, cx: &mut Context<Self>) {
        let current = self.edit_input.read(cx).content.to_string();
        if self.app.state.edit().is_some_and(|e| e.text != current) {
            let effects = self.app.dispatch(Action::SetEditText(current));
            self.run_effects(effects, cx);
        }
        self.dispatch(Action::SaveEdit, cx);
    }

    /// Inserts a Markdown or Git template snippet into `composer_input` at the current cursor
    /// and positions the caret `cursor_back` bytes before the end of the inserted snippet.
    pub fn insert_composer_snippet(
        &mut self,
        snippet: &str,
        cursor_back: usize,
        cx: &mut Context<Self>,
    ) {
        let next = self.composer_input.update(cx, |inp, cx| {
            inp.push_history();
            let start = inp.selected_range.start.min(inp.content.len());
            let end = inp.selected_range.end.min(inp.content.len());
            let needs_leading_nl =
                start > 0 && !inp.content[..start].ends_with('\n') && snippet.starts_with("```");
            let mut buf = String::with_capacity(inp.content.len() + snippet.len() + 2);
            buf.push_str(&inp.content[..start]);
            if needs_leading_nl {
                buf.push('\n');
            }
            buf.push_str(snippet);
            let inserted_end = buf.len();
            buf.push_str(&inp.content[end..]);
            let new_cursor = inserted_end.saturating_sub(cursor_back).min(buf.len());
            inp.content = buf.clone().into();
            inp.selected_range = new_cursor..new_cursor;
            inp.selection_reversed = false;
            inp.pause_blinking(cx);
            cx.notify();
            buf
        });
        self.code_snippet_open = false;
        self.composer_plus_open = false;
        self.dispatch(Action::SetDraft(next), cx);
    }

    #[cfg(feature = "cordn")]
    pub fn cordn_cmd(&mut self, cmd: chat::CordnCommand, cx: &mut Context<Self>) {
        self.dispatch(Action::Cordn(cmd), cx);
    }

    #[cfg(feature = "cordn")]
    pub fn stop_nostrconnect_qr(&mut self) {
        self._nip46_qr_task = None;
        self.nip46_connect_uri = None;
        self.nip46_connect_status = None;
    }

    #[cfg(feature = "cordn")]
    pub fn start_nostrconnect_qr(&mut self, cx: &mut Context<Self>) {
        self.stop_nostrconnect_qr();
        let pending = chat::new_nostr_connect();
        self.nip46_connect_uri = Some(pending.uri());
        self.nip46_connect_status =
            Some("Scan QR or copy link in Amber, Primal, or Nsec.app".into());

        let (done_tx, done_rx) = tokio::sync::oneshot::channel();
        let bg = self.runtime.spawn(async move {
            let res = chat::wait_nostr_connect(pending, 180, |url| browser::open(&url)).await;
            let _ = done_tx.send(res);
        });
        self._nip46_qr_task = Some(cx.spawn(async move |this, cx| {
            let _keep_bg = bg;
            if let Ok(res) = done_rx.await {
                let _ = this.update(cx, |st, cx| {
                    st._nip46_qr_task = None;
                    if st.app.state.account.is_some() || st.sign_in_tab != SignInTab::RemoteSigner {
                        return;
                    }
                    match res {
                        Ok(session) => {
                            st.nip46_connect_status =
                                Some("Remote signer connected — opening workspace...".into());
                            st.dispatch(
                                Action::CordnStart(chat::CordnStart::LoginNip46Session { session }),
                                cx,
                            );
                        }
                        Err(err) => {
                            st.nip46_connect_status =
                                Some(format!("QR session ended ({err}) — click Refresh QR"));
                            cx.notify();
                        }
                    }
                });
            }
        }));
        cx.notify();
    }

    pub fn record_custom_emoji_use(&mut self, shortcode: &str) {
        let sc = shortcode.trim().trim_matches(':');
        if sc.is_empty() {
            return;
        }
        self.frequent_custom_emojis
            .retain(|existing| !existing.eq_ignore_ascii_case(sc));
        self.frequent_custom_emojis.insert(0, sc.to_owned());
        if self.frequent_custom_emojis.len() > 24 {
            self.frequent_custom_emojis.truncate(24);
        }
    }

    fn run_effects(&mut self, effects: Vec<Effect>, cx: &mut Context<Self>) {
        for effect in effects {
            match effect {
                Effect::Start(start) => self.start_backend(start, cx),
                Effect::Backend(command) => {
                    // A command the stopped backend cannot take is reported,
                    // so a dropped Park does not leave the switch waiting.
                    let dropped = match self.backend.as_ref() {
                        Some(backend) => match backend.send(command) {
                            Ok(()) => false,
                            Err(returned) => {
                                self.app.backend_failed(&returned);
                                true
                            }
                        },
                        None => {
                            self.app.backend_failed(&command);
                            true
                        }
                    };
                    if dropped {
                        tracing::warn!("backend command dropped because session stopped");
                    }
                }
                Effect::Notify(alert) => {
                    let privacy = self.layout.effective_notification_privacy();
                    if privacy != crate::ui::layout_prefs::NotificationPrivacy::Nothing {
                        let style = notify::Style {
                            text: privacy == crate::ui::layout_prefs::NotificationPrivacy::FullText,
                        };
                        // macOS posts from here, through GPUI; the others
                        // from the notifier's own thread.
                        #[cfg(target_os = "macos")]
                        notify::macos::show(cx, &alert, style);
                        #[cfg(not(target_os = "macos"))]
                        self.notifier.show(alert, style);
                    }
                }
                Effect::Sound(sound) => {
                    if Self::sound_effect_audible(&self.app.state.voice, sound) {
                        self.play_sound(sound);
                    }
                }
                // A reminder of an event: a notification and the sound of a
                // message, as each of those is set, and neither when
                // reminders are turned off.
                Effect::Remind(_) if !self.layout.event_reminders.unwrap_or(true) => {}
                Effect::Remind(alert) => {
                    let privacy = self.layout.effective_notification_privacy();
                    if privacy != crate::ui::layout_prefs::NotificationPrivacy::Nothing {
                        let style = notify::Style {
                            text: privacy == crate::ui::layout_prefs::NotificationPrivacy::FullText,
                        };
                        #[cfg(target_os = "macos")]
                        notify::macos::show(cx, &alert, style);
                        #[cfg(not(target_os = "macos"))]
                        self.notifier.show(alert, style);
                    }
                    let sound = hushroom_core::sounds::Sound::Message;
                    if Self::sound_effect_audible(&self.app.state.voice, sound) {
                        self.play_sound(sound);
                    }
                }
                Effect::ListDevices => self.refresh_devices(cx),
                Effect::OpenPage(url) => browser::open(&url),
                Effect::CopyPicture(bytes) => copy::picture(bytes),
                Effect::PreviewCamera(_) => {}
            }
        }
    }

    fn start_backend(&mut self, start: chat::Start, cx: &mut Context<Self>) {
        self.sign_in_error = None;
        // The attempt holds what it needs; the form keeps nothing sensitive.
        self.clear_sign_in_credentials(cx);
        self.backend_generation = self.backend_generation.wrapping_add(1);
        let generation = self.backend_generation;
        let (backend, mut rx) = Backend::start(self.runtime.clone(), self.root.clone(), start);
        self.backend = Some(backend);
        #[cfg(debug_assertions)]
        let dbg_root = self.root.clone();
        self._backend_task = Some(cx.spawn(async move |this, cx| {
            while let Some(first) = rx.recv().await {
                let mut batch = Vec::with_capacity(16);
                batch.push(first);
                for _ in 1..EVENT_BATCH {
                    match rx.try_recv() {
                        Ok(ev) => batch.push(ev),
                        Err(_) => break,
                    }
                }
                #[cfg(debug_assertions)]
                dbg_store(&dbg_root, format!("rx batch n={}", batch.len()));
                let alive = this
                    .update(cx, |store, cx| {
                        let mut all_effects = Vec::new();
                        for ev in batch {
                            #[cfg(debug_assertions)]
                            dbg_store(&store.root, format!("ev {}", event_name(&ev)));
                            match &ev {
                                Event::Error(msg) => {
                                    if !store.settings_open && store.app.state.account.is_none() {
                                        store.sign_in_error = Some(msg.clone());
                                        // A sign-in that went wrong can have
                                        // changed what the folders hold, so
                                        // the picker reads them again.
                                        store.forget_saved_accounts();
                                    }
                                    let (title, detail) = error_toast(msg);
                                    toast_error(title, detail, cx);
                                }
                                #[cfg(feature = "cordn")]
                                Event::JoinLinkResult { link, result } => {
                                    store.join_link_resulted(link, result, cx);
                                }
                                Event::Connected { user, .. } => {
                                    // Another account is the signed-in one
                                    // now: the saved list's order changed,
                                    // and its pins are the ones to show. The
                                    // key line is refreshed after apply,
                                    // when the account is already set.
                                    store.forget_saved_accounts();
                                    store.load_account_pins(user);
                                    #[cfg(feature = "cordn")]
                                    store.load_coordinator_icons(user, cx);
                                }
                                Event::LoggedOut => {
                                    // Everything the signed-in account owned
                                    // on screen and in caches goes before the
                                    // reset; a switch's Start effect that
                                    // follows opens the next backend.
                                    store.clear_account_ui(cx);
                                }
                                Event::KeyPackageDirectory(found) => {
                                    store.people_directory_came(found.clone(), cx);
                                }
                                Event::GroupDone(said) => {
                                    toast_success(said.clone(), None::<String>, cx);
                                }
                                Event::MediaCacheCleared(0) => {
                                    toast_info("The media cache is already empty", None::<String>, cx);
                                }
                                Event::MediaCacheCleared(freed) => {
                                    toast_success(
                                        format!("Cleared {} of cached media", chat::file_size(*freed)),
                                        Some("Pictures and files download again when shown."),
                                        cx,
                                    );
                                }
                                Event::DevicesSynced { result } => {
                                    match result {
                                        Ok(()) => toast_success(
                                            "Categories and unreads synced",
                                            None::<String>,
                                            cx,
                                        ),
                                        Err(error) => toast_error(
                                            "Couldn't sync categories and unreads",
                                            Some(error.clone()),
                                            cx,
                                        ),
                                    };
                                }
                                Event::BackupImported { result } => match result {
                                    Ok((coordinators, groups, messages)) => {
                                        toast_success(
                                            "Backup imported",
                                            Some(format!(
                                                "{groups} groups, {messages} messages, {coordinators} coordinators merged"
                                            )),
                                            cx,
                                        );
                                    }
                                    Err(msg) => {
                                        toast_error("Backup import failed", Some(msg.clone()), cx);
                                    }
                                },
                                Event::BackupExported { result } => match result {
                                    Ok(file) if file.encrypted => {
                                        toast_success(
                                            "Backup exported",
                                            Some(format!("Saved to {}", file.path.display())),
                                            cx,
                                        );
                                    }
                                    Ok(file) => {
                                        toast_success(
                                            "Backup exported without encryption",
                                            Some(format!(
                                                "Saved to {}. This file holds your secret key as plain text: anyone who gets it has your account.",
                                                file.path.display()
                                            )),
                                            cx,
                                        );
                                    }
                                    Err(msg) => {
                                        toast_error("Backup export failed", Some(msg.clone()), cx);
                                    }
                                },
                                Event::InviteMade { room, result } => {
                                    if store.pending_invite_copy.as_deref() == Some(room.as_str()) {
                                        store.pending_invite_copy = None;
                                        match result {
                                            Ok(url) => {
                                                // Web invite links follow the
                                                // configured host/style; an explicit
                                                // "copy cordn1 code" copy is already
                                                // raw and passes through untouched.
                                                let url = if url.starts_with("http") {
                                                    chat::restyle_group_link(
                                                        &url,
                                                        store.layout.invite_link_style,
                                                        Some(store.layout.invite_link_custom.as_str()),
                                                    )
                                                } else {
                                                    url.clone()
                                                };
                                                cx.write_to_clipboard(
                                                    gpui::ClipboardItem::new_string(url.clone()),
                                                );
                                                let title = if url.starts_with("http") {
                                                    "Copied invite link"
                                                } else {
                                                    "Copied cordn1 invite code"
                                                };
                                                toast_success(title, Some(url.clone()), cx);
                                            }
                                            Err(err) => {
                                                toast_error(
                                                    "Couldn't create invite link",
                                                    Some(err.clone()),
                                                    cx,
                                                );
                                            }
                                        }
                                    }
                                }
                                Event::GroupChanged(res) => match res {
                                    Ok(_) => {
                                        store.add_people_open = false;
                                        store.invite_dialog_room = None;
                                        toast_success(
                                            "Invitation sent",
                                            Some("MLS Welcome posted to coordinator"),
                                            cx,
                                        );
                                    }
                                    Err(err) => {
                                        toast_error(
                                            "Couldn't invite member",
                                            Some(err.clone()),
                                            cx,
                                        );
                                    }
                                },
                                Event::SendResult {
                                    result: Err(msg), ..
                                } => {
                                    toast_error("Message failed to send", Some(msg.clone()), cx);
                                }
                                Event::RoomError { message, .. } => {
                                    toast_error("Chat error", Some(message.clone()), cx);
                                }
                                #[cfg(feature = "cordn")]
                                Event::ChessNip64Received {
                                    room,
                                    item,
                                    author,
                                    own,
                                    chess,
                                } => {
                                    if store.processed_chess_items.insert(item.clone()) && !*own {
                                        let wire = chess.wire_json.as_deref().and_then(|j| {
                                            serde_json::from_str::<chess_core::ChessWireMessage>(j)
                                                .ok()
                                        });
                                        let active_gid = store.active_chess_game_id.clone();
                                        let is_invite = matches!(
                                            wire,
                                            Some(chess_core::ChessWireMessage::Invite { .. })
                                        );
                                        let matches_active_game =
                                            store.chess_room_id.as_deref() == Some(room.as_str())
                                                && wire
                                                    .as_ref()
                                                    .is_some_and(|w| w.game_id() == active_gid);
                                        let in_voice_room =
                                            store.app.state.voice.room.as_deref()
                                                == Some(room.as_str());
                                        if matches_active_game
                                            || (is_invite
                                                && (store.chess_room_id.as_deref()
                                                    == Some(room.as_str())
                                                    || in_voice_room))
                                        {
                                            let own_name = store.own_display_label();
                                            store.chess_room_id = Some(room.clone());
                                            store.chess_activity.update(cx, |st, cx| {
                                                st.apply_nip64_envelope(
                                                    &chess.pgn,
                                                    wire,
                                                    author,
                                                    &own_name,
                                                    cx,
                                                );
                                            });
                                            if is_invite {
                                                toast_info(
                                                    "Chess challenge received",
                                                    Some(format!(
                                                        "{author} started a NIP-64 Chess game"
                                                    )),
                                                    cx,
                                                );
                                            }
                                        }
                                    }
                                }
                                _ => {}
                            }
                            let was_failed_send =
                                matches!(&ev, Event::SendResult { result: Err(_), .. });
                            let account_changed =
                                matches!(&ev, Event::Connected { .. } | Event::LoggedOut);
                            all_effects.extend(store.app.apply(ev));
                            if account_changed {
                                store.refresh_key_storage_line();
                            }
                            if was_failed_send
                                && store.composer_input.read(cx).content.is_empty()
                                && !store.app.state.draft().is_empty()
                            {
                                let restored = store.app.state.draft().to_owned();
                                store
                                    .composer_input
                                    .update(cx, |s, cx| s.set_content(restored, cx));
                            }
                        }
                        store.run_effects(all_effects, cx);
                        store.keep_pins(cx);
                        store.after_state_change(cx);
                        cx.notify();
                    })
                    .is_ok();
                if !alive {
                    return;
                }
            }
            let _ = this.update(cx, |store, cx| {
                if store.backend_generation == generation {
                    store.backend = None;
                    store._backend_task = None;
                    store.app.stopped();
                    store.after_state_change(cx);
                    cx.notify();
                }
            });
        }));
    }

    /// Brings Hushroom and its main window to the front, restoring it if it
    /// was minimized.
    fn raise_main_window(&self, cx: &mut Context<Self>) {
        cx.activate(true);
        let popout = self.popout_window.map(|handle| handle.window_id());
        let main = cx
            .windows()
            .into_iter()
            .find(|window| Some(window.window_id()) != popout);
        if let Some(main) = main {
            cx.defer(move |cx| {
                let _ = main.update(cx, |_, window, _| window.activate_window());
            });
        }
    }

    fn handle_wake_event(&mut self, ev: UiWakeEvent, cx: &mut Context<Self>) {
        match ev {
            UiWakeEvent::OpenRoom(room) => {
                if room == "yapfast:about" {
                    self.settings_open = true;
                    self.active_settings = SettingsSection::About;
                    self.refresh_key_storage_line();
                } else {
                    self.dispatch(Action::OpenChat(room), cx);
                }
            }
            UiWakeEvent::Launch(launch) => {
                // Starting Hushroom again asks for its window, link or not.
                self.raise_main_window(cx);
                if let Some(link) = launch.link {
                    self.handle_external_link(&link, cx);
                }
            }
            UiWakeEvent::Tray(choice) => match choice {
                TrayChoice::Open => self.raise_main_window(cx),
                TrayChoice::Available => {}
                TrayChoice::Disconnect => {
                    self.dispatch(Action::Voice(voice::Command::Leave), cx);
                }
                TrayChoice::Quit => {
                    self.exit_reason.set(Some(super::Exit::Closed));
                    cx.quit();
                }
            },
            UiWakeEvent::KeybindAction(act) => match act {
                keybinds::Action::ToggleMute => self.toggle_mute_control(cx),
                keybinds::Action::ToggleDeafen => self.toggle_deafen_control(cx),
                keybinds::Action::ToggleVoiceMode => {
                    self.layout.input_mode = match self.layout.input_mode {
                        InputMode::VoiceActivity => InputMode::PushToTalk,
                        InputMode::PushToTalk => InputMode::VoiceActivity,
                    };
                    self.layout.apply_audio();
                    self.restart_keybinds_watcher();
                    self.schedule_save_layout(cx);
                }
                _ => {}
            },
            UiWakeEvent::KeybindStatus(status) => {
                self.keybind_status = status;
            }
        }
    }

    /// Fills the nickname boxes with the saved nickname of the person each
    /// one is for, whenever that person or their nickname changes.
    #[cfg(feature = "cordn")]
    fn sync_petname_inputs(&mut self, cx: &mut Context<Self>) {
        let Some(snap) = self.app.state.cordn.clone() else {
            return;
        };
        let petname_of = |person: &str| -> (String, String) {
            let pk = hushroom_core::cordn_chat::parse_user_target(person)
                .map(|(pk, _)| pk)
                .unwrap_or_else(|| person.to_ascii_lowercase());
            let name = snap.petnames.get(&pk).cloned().unwrap_or_default();
            (pk, name)
        };
        let profile = self
            .app
            .state
            .profile
            .as_ref()
            .map(|view| petname_of(&view.profile.id));
        if self.synced_petname != profile {
            if let Some((_, name)) = &profile {
                let name = name.clone();
                self.petname_input
                    .update(cx, |s, cx| s.set_content(name, cx));
            }
            self.synced_petname = profile;
        }
        let dm = self
            .app
            .state
            .one_to_one()
            .and_then(|room| room.person.as_deref())
            .map(petname_of);
        if self.synced_dm_petname != dm {
            if let Some((_, name)) = &dm {
                let name = name.clone();
                self.dm_petname_input
                    .update(cx, |s, cx| s.set_content(name, cx));
            }
            self.synced_dm_petname = dm;
        }
    }

    /// Fill [`HushroomStore::greeting_input`] with the greeting text of the
    /// room the details dialog or panel shows, once for each room it shows.
    /// A change the room's saved greeting sees later keeps what is typed;
    /// saving sends it and the room's details say so.
    #[cfg(feature = "cordn")]
    fn sync_greet_input(&mut self, cx: &mut Context<Self>) {
        let room = self
            .room_details_open
            .clone()
            .or_else(|| self.app.state.selected.clone());
        if self.synced_greet_room == room {
            return;
        }
        self.synced_greet_room = room.clone();
        let text = room
            .and_then(|room| {
                let gid = room.strip_prefix("staircase:").unwrap_or(&room).to_owned();
                self.app
                    .state
                    .cordn
                    .as_ref()
                    .and_then(|sc| {
                        sc.room_details
                            .get(&room)
                            .or_else(|| sc.room_details.get(&gid))
                    })
                    .map(|d| d.greet_text.clone())
            })
            .unwrap_or_default();
        self.greeting_input
            .update(cx, |s, cx| s.set_content(text, cx));
    }

    fn after_state_change(&mut self, cx: &mut Context<Self>) {
        // Sync tray unread badge and call status
        if let Some(ref tray) = self.tray {
            let unread = self
                .app
                .state
                .rooms
                .iter()
                .any(|r| r.mention_badge() || (r.direct && r.unread_badge()));
            let call = self.app.state.voice.room.is_some();
            tray.show(TrayShown { unread, call });
        }

        // With no jump asked for, none has been carried out: see NO_JUMP_SEEN.
        if self.app.state.jump.is_none() {
            self.synced_jump_seq = NO_JUMP_SEEN;
        }

        // Sync composer draft, placeholder & reset sticky timeline scroll on room switch or logout
        let sel = self.app.state.selected.clone();
        // A rename of the open conversation reaches the placeholder too.
        if self.synced_room_id == sel {
            let ph = composer_placeholder(&self.app.state);
            if self.composer_input.read(cx).placeholder != ph {
                self.composer_input.update(cx, |s, cx| {
                    s.placeholder = ph;
                    cx.notify();
                });
            }
        }
        if self.synced_room_id != sel
            || self.synced_reset_version != self.app.state.reset_version
            || self.synced_selection_version != self.app.state.selection_version
        {
            if self.synced_room_id != sel
                && self.layout.sidebar_layout == super::layout_prefs::SidebarLayout::FolderRail
                && let Some(ref room_id) = sel
                && self
                    .app
                    .state
                    .rooms
                    .iter()
                    .find(|r| r.id == *room_id)
                    .is_some_and(|room| !self.chat_filter.admits(room))
            {
                self.chat_filter = crate::ui::views::chat_list::ChatFilter::All;
            }
            self.synced_room_id = sel;
            self.synced_reset_version = self.app.state.reset_version;
            self.synced_selection_version = self.app.state.selection_version;
            let draft = self.app.state.draft().to_owned();
            let ph = composer_placeholder(&self.app.state);
            self.composer_input.update(cx, |s, cx| {
                s.placeholder = ph;
                s.set_content(draft, cx);
            });
            self.timeline_list = new_timeline_list();
            self.timeline_list_sync = (0, None, None);
            self.timeline_row_stamps.clear();
            self.timeline_viewport
                .replace(TimelineViewportPass::default());
            // The room's jumps are counted from nothing again.
            self.synced_jump_seq = NO_JUMP_SEEN;
            self.message_details = None;
            // The results of a search of every conversation stay where they
            // were read to when one of them is opened.
            let keeps_place = self
                .app
                .state
                .search_shown()
                .is_some_and(|search| search.everywhere);
            if !keeps_place {
                self.right_panel_scroll
                    .update(cx, |s, _| s.set_scroll_y_synced(0.0));
            }
        }

        let video_key = self
            .app
            .state
            .video
            .as_ref()
            .map(|v| (v.room.clone(), v.item.clone(), v.index));
        if self.synced_video_key != video_key {
            self.synced_video_key = video_key.clone();
            self.images.release_feed_frame("message-video");
            if video_key.is_none() {
                self.video_popout_open = false;
            }
        }

        self.ensure_call_timers(cx);

        // Sync inline message edit text when entering/leaving edit mode
        let edit_item = self
            .app
            .state
            .edit()
            .map(|e| (e.item.clone(), e.text.clone()));
        match edit_item {
            Some((item, text)) if self.synced_edit_item.as_deref() != Some(&item) => {
                self.synced_edit_item = Some(item);
                self.edit_input.update(cx, |s, cx| s.set_content(text, cx));
            }
            None => {
                self.synced_edit_item = None;
            }
            _ => {}
        }

        #[cfg(feature = "cordn")]
        self.sync_petname_inputs(cx);
        #[cfg(feature = "cordn")]
        self.sync_greet_input(cx);

        // Populate Cordn profile editor inputs once snapshot arrives if empty
        #[cfg(feature = "cordn")]
        if let Some(ref snap) = self.app.state.cordn {
            if self.profile_display_input.read(cx).content.is_empty()
                && !snap.own_display_name.is_empty()
            {
                let v = snap.own_display_name.clone();
                self.profile_display_input
                    .update(cx, |s, cx| s.set_content(v, cx));
            }
            if self.profile_name_input.read(cx).content.is_empty() && !snap.own_name.is_empty() {
                let v = snap.own_name.clone();
                self.profile_name_input
                    .update(cx, |s, cx| s.set_content(v, cx));
            }
            if self.profile_about_input.read(cx).content.is_empty() && !snap.own_about.is_empty() {
                let v = snap.own_about.clone();
                self.profile_about_input
                    .update(cx, |s, cx| s.set_content(v, cx));
            }
            if self.profile_avatar_input.read(cx).content.is_empty()
                && let Some(ref pic) = snap.own_picture
            {
                let v = pic.clone();
                self.profile_avatar_input
                    .update(cx, |s, cx| s.set_content(v, cx));
            }
            if self.profile_nip05_input.read(cx).content.is_empty()
                && let Some(ref nip) = snap.own_nip05
            {
                let v = nip.clone();
                self.profile_nip05_input
                    .update(cx, |s, cx| s.set_content(v, cx));
            }
            if self.profile_banner_input.read(cx).content.is_empty()
                && let Some(ref banner) = snap.own_banner
            {
                let v = banner.clone();
                self.profile_banner_input
                    .update(cx, |s, cx| s.set_content(v, cx));
            }
        }

        // OS intents queued ahead of the UI fire on the state change that
        // makes them possible (sign-in, the room list arriving).
        self.drain_pending_external(cx);

        // Handle pending CLI / protocol link once signed in
        if self.app.state.account.is_some()
            && let Some(link) = self.pending_link.take()
        {
            self.handle_external_link(&link, cx);
        }

        // Sync channel dialog fields when newly opened
        if let Some(ref ch) = self.app.state.channel_dialog {
            let dlg_key = format!("{:?}", ch.ask);
            if self.synced_channel_dialog_room.as_deref() != Some(dlg_key.as_str()) {
                self.synced_channel_dialog_room = Some(dlg_key);
                let name = ch.name.clone();
                let topic = ch
                    .settings
                    .as_ref()
                    .map(|s| s.topic.clone())
                    .unwrap_or_default();
                self.channel_name_input
                    .update(cx, |s, cx| s.set_content(name, cx));
                self.channel_topic_input
                    .update(cx, |s, cx| s.set_content(topic, cx));
                let (icon, picture) = match &ch.ask {
                    hushroom_core::application::ChannelAsk::Edit(room) => self
                        .app
                        .state
                        .cordn
                        .as_ref()
                        .and_then(|sc| sc.room_details.get(room))
                        .map(|d| {
                            (
                                d.icon.clone().unwrap_or_default(),
                                d.picture.clone().unwrap_or_default(),
                            )
                        })
                        .unwrap_or_default(),
                    _ => Default::default(),
                };
                self.channel_icon_input
                    .update(cx, |s, cx| s.set_content(icon, cx));
                self.channel_picture_input
                    .update(cx, |s, cx| s.set_content(picture, cx));
                if let hushroom_core::application::ChannelAsk::Edit(ref room) = ch.ask {
                    self.channel_category_selected = self
                        .app
                        .state
                        .rooms
                        .iter()
                        .find(|r| r.id == *room)
                        .and_then(|r| {
                            r.category_id.as_ref().map(|c| {
                                c.strip_prefix("staircase:folder:").unwrap_or(c).to_owned()
                            })
                        });
                }
            }
        } else {
            self.synced_channel_dialog_room = None;
            if self.channel_overview_room.is_none() {
                self.channel_category_selected = None;
            }
        }

        // Sync incoming NIP-64 / Chess moves from the open room's timeline
        self.sync_room_chess_timeline(cx);

        // Flush any uncached image URLs referenced during last frame
        let pending = self.images.take_pending();
        if !pending.is_empty() {
            let effects = self.app.dispatch(Action::LoadPictures(pending));
            self.run_effects(effects, cx);
        }
        self.flush_pending_expressions(cx);

        // Who a people search found joins the directory the join dialog
        // shows, once for each answer: the rows probe their key packages
        // like anyone the look listed.
        let search_state = self
            .app
            .state
            .people_search
            .as_ref()
            .map(|ps| (ps.query.clone(), ps.found.len()));
        if search_state != self.people_search_injected {
            self.people_search_injected = search_state;
            let found = self
                .app
                .state
                .people_search
                .as_ref()
                .map(|ps| ps.found.clone())
                .unwrap_or_default();
            if !found.is_empty() && self.people_directory.is_some() {
                let own = self
                    .app
                    .state
                    .cordn
                    .as_ref()
                    .map(|c| c.pubkey_hex.to_ascii_lowercase());
                if let Some(dir) = self.people_directory.as_mut() {
                    for contact in found {
                        if Some(contact.id.to_ascii_lowercase()) == own {
                            continue;
                        }
                        // A name that is the key's own short form is no
                        // name: the row says so rather than repeating it.
                        let named = !contact.name.starts_with("npub1");
                        dir.add_unchecked(contact, named, false);
                    }
                }
                self.check_people_directory(cx);
            }
        }
    }

    /// Asks for the custom emoji and GIFs shown without a picture since the
    /// last time.
    pub fn flush_pending_expressions(&mut self, cx: &mut Context<Self>) {
        let pending = self.images.take_pending_expressions();
        if !pending.is_empty() {
            let effects = self.app.dispatch(Action::LoadExpressions(pending));
            self.run_effects(effects, cx);
        }
    }

    pub fn copy_cordn_invite(&mut self, room: String, web_link: bool, cx: &mut Context<Self>) {
        if self.backend.is_none() {
            toast_error(
                "Not connected",
                Some("Sign in to generate an invite link"),
                cx,
            );
            return;
        }
        #[cfg(feature = "cordn")]
        {
            self.pending_invite_copy = Some(room.clone());
            self.cordn_cmd(chat::CordnCommand::ShareInviteLink { room, web_link }, cx);
        }
        #[cfg(not(feature = "cordn"))]
        let _ = (room, web_link);
    }

    pub fn open_cordn_link(&mut self, raw: &str, cx: &mut Context<Self>) -> bool {
        #[cfg(feature = "cordn")]
        {
            use hushroom_core::cordn::links::{self, CordnLink};

            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return false;
            }
            let parsed = links::parse(trimmed);
            match parsed.link {
                Some(CordnLink::Group { reference, .. }) => {
                    let rid = hushroom_core::cordn_chat::room_id(&reference.gid);
                    let known = self.app.state.rooms.iter().any(|r| r.id == rid);
                    tracing::info!(
                        "open_cordn_link group rid={rid} known={known} rooms={}",
                        self.app.state.rooms.len()
                    );
                    if known {
                        self.dispatch(Action::Open(rid), cx);
                        toast_info("Opened group", None::<&str>, cx);
                    } else {
                        // The outcome arrives as Event::JoinLinkResult, so
                        // nothing is announced before the coordinators hear
                        // the request.
                        self.cordn_cmd(
                            chat::CordnCommand::JoinByLink {
                                link: trimmed.to_owned(),
                            },
                            cx,
                        );
                    }
                    true
                }
                Some(CordnLink::Coordinator {
                    pubkey,
                    relays,
                    label,
                    is_default,
                    ..
                }) => {
                    self.cordn_cmd(
                        chat::CordnCommand::AddCoordinator {
                            pubkey: pubkey.clone(),
                            label: label.unwrap_or_default(),
                            relays,
                            is_default,
                        },
                        cx,
                    );
                    toast_success("Added Coordinator", Some(pubkey), cx);
                    true
                }
                Some(CordnLink::Profile {
                    pubkey: Some(pk),
                    relays: _,
                    coordinator,
                    ..
                }) => {
                    let coord_pk = if let Some(coord) = coordinator {
                        let already_known = self.app.state.cordn.as_ref().is_some_and(|s| {
                            s.coordinators
                                .iter()
                                .any(|c| c.pubkey.eq_ignore_ascii_case(&coord.pubkey))
                        });
                        if !already_known {
                            self.cordn_cmd(
                                chat::CordnCommand::AddCoordinator {
                                    pubkey: coord.pubkey.clone(),
                                    label: String::new(),
                                    relays: coord.relays,
                                    is_default: false,
                                },
                                cx,
                            );
                        }
                        Some(coord.pubkey)
                    } else {
                        None
                    };
                    self.cordn_cmd(
                        chat::CordnCommand::StartDm {
                            target: pk,
                            coordinator: coord_pk,
                        },
                        cx,
                    );
                    toast_info("Starting encrypted DM...", None::<&str>, cx);
                    true
                }
                Some(CordnLink::Identity { pubkey, .. }) => {
                    self.cordn_cmd(
                        chat::CordnCommand::StartDm {
                            target: pubkey,
                            coordinator: None,
                        },
                        cx,
                    );
                    toast_info("Starting encrypted DM...", None::<&str>, cx);
                    true
                }
                _ => false,
            }
        }
        #[cfg(not(feature = "cordn"))]
        {
            let _ = (raw, cx);
            false
        }
    }

    pub fn handle_external_link(&mut self, link: &str, cx: &mut Context<Self>) {
        if self.open_cordn_link(link, cx) {
            return;
        }
        // Only a web link belongs in a browser: an app scheme the parser
        // refused (`hushroom://`, `cordn:`) would come straight back through
        // the OS's handler for it.
        let is_web = link
            .get(..8)
            .is_some_and(|scheme| scheme.eq_ignore_ascii_case("https://"))
            || link
                .get(..7)
                .is_some_and(|scheme| scheme.eq_ignore_ascii_case("http://"));
        if is_web {
            browser::open(link);
        }
    }

    /// Moves OS-delivered intents into the store's pending slots, then tries
    /// to act on everything queued.
    #[cfg(any(target_os = "android", target_os = "macos"))]
    fn ingest_external(
        &mut self,
        links: Vec<String>,
        room: Option<String>,
        cx: &mut Context<Self>,
    ) {
        for link in links {
            tracing::info!("ingest_external link: {link}");
            if self.pending_links.len() >= 8 {
                self.pending_links.pop_front();
            }
            self.pending_links.push_back(link);
        }
        if let Some(room) = room {
            self.pending_room_open = Some(room);
        }
        self.drain_pending_external(cx);
    }

    /// Acts on queued links and room open once the account and the room list
    /// can take them: links wait for sign-in, a room open waits until its
    /// room is listed (latest tap wins, bounded to one slot).
    fn drain_pending_external(&mut self, cx: &mut Context<Self>) {
        if self.pending_links.is_empty() && self.pending_room_open.is_none() {
            return;
        }
        if self.app.state.account.is_none() {
            tracing::info!(
                "drain_pending_external: account not ready, {} link(s) waiting",
                self.pending_links.len()
            );
            return;
        }
        while let Some(link) = self.pending_links.pop_front() {
            self.handle_external_link(&link, cx);
        }
        if let Some(room) = self.pending_room_open.as_ref()
            && self.app.state.rooms.iter().any(|listed| listed.id == *room)
            && let Some(room) = self.pending_room_open.take()
        {
            self.dispatch(Action::Open(room), cx);
        }
        cx.notify();
    }

    pub fn refresh_devices(&mut self, cx: &mut Context<Self>) {
        self.devices.loading = true;
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let result = bg
                .spawn(async move { voice::list_devices().map_err(|e| format!("{e:#}")) })
                .await;
            let _ = this.update(cx, |store, cx| {
                store.devices.loading = false;
                match result {
                    Ok(devs) => {
                        let empty_audio = devs.microphones.is_empty() && devs.speakers.is_empty();
                        store.devices.note = empty_audio
                            .then(|| "No audio hardware detected on this machine.".to_owned());
                        store.devices.microphones = devs.microphones.clone();
                        store.devices.speakers = devs.speakers.clone();
                        store.devices.cameras = devs.cameras.clone();
                        store.app.preview_devices(Ok(devs));
                    }
                    Err(err) => {
                        store.devices.note = Some(err.clone());
                        store.app.preview_devices(Err(err));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn toggle_mic_test(&mut self, cx: &mut Context<Self>) {
        if self.testing_mic {
            self.testing_mic = false;
            self.sync_input_meter(cx);
            cx.notify();
            return;
        }
        self.testing_mic = true;
        self.sync_input_meter(cx);
        cx.notify();
    }

    /// Toggles the quick audio devices popover, running live mic level metering while open.
    pub fn set_quick_mic_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.quick_mic_open = open;
        if open {
            self.refresh_devices(cx);
        } else {
            self.mic_meter_armed = false;
        }
        self.sync_input_meter(cx);
        cx.notify();
    }

    /// Arms the quick-devices mic meter after an explicit tap. Only Android
    /// needs it: there the meter does not start on popover open alone.
    pub fn arm_quick_mic_meter(&mut self, cx: &mut Context<Self>) {
        self.mic_meter_armed = true;
        self.sync_input_meter(cx);
        cx.notify();
    }

    fn sync_input_meter(&mut self, cx: &mut Context<Self>) {
        let quick_meter =
            self.quick_mic_open && (!cfg!(target_os = "android") || self.mic_meter_armed);
        let should_run = self.testing_mic || quick_meter;
        if !should_run {
            self.input_meter = None;
            self._meter_task = None;
            self.meter_level = 0.0;
            self.meter_speaking = false;
            return;
        }
        if self.input_meter.is_some() {
            return;
        }
        let mic = self.app.state.voice.microphone.as_deref();
        let meter = InputMeter::start(mic);
        self.input_meter = Some(meter);
        let bg = cx.background_executor().clone();
        self._meter_task = Some(cx.spawn(async move |this, cx| {
            loop {
                bg.timer(Duration::from_millis(45)).await;
                let keep_going = this
                    .update(cx, |store, cx| {
                        if !store.testing_mic && !store.quick_mic_open {
                            return false;
                        }
                        if let Some(ref m) = store.input_meter {
                            let lvl = m.level().clamp(0.0, 1.0);
                            let db = -60.0 + lvl * 60.0;
                            store.meter_level = lvl;
                            store.meter_speaking = db >= store.layout.sensitivity() as f32;
                            cx.notify();
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        }));
    }

    /// Toggles live local camera preview in Settings -> Voice & Video.
    pub fn toggle_camera_test(&mut self, cx: &mut Context<Self>) {
        if self.testing_camera {
            self.testing_camera = false;
            self.camera_preview_handle = None;
            self.camera_preview_feed = None;
            self.images.release_feed_frame("settings-camera-preview");
            self.ensure_call_timers(cx);
            cx.notify();
            return;
        }
        let cam_id = self.app.state.voice.camera.clone();
        let feed = Feed::new();
        let sink = Box::new(feed.mirrored_sink());
        self.testing_camera = true;
        self.camera_preview_feed = Some(feed);
        self.ensure_call_timers(cx);
        let handle = self.runtime.spawn(Camera::start(None, cam_id, sink));
        cx.spawn(async move |this, cx| {
            let res = handle.await;
            let _ = this.update(cx, |store, cx| {
                match res {
                    Ok(Ok(cam)) if store.testing_camera => {
                        store.camera_preview_handle = Some(cam);
                    }
                    Ok(Err(err)) => {
                        store.testing_camera = false;
                        store.camera_preview_feed = None;
                        store.images.release_feed_frame("settings-camera-preview");
                        toast_error("Camera preview unavailable", Some(err.to_string()), cx);
                    }
                    _ => {}
                }
                store.ensure_call_timers(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Builds a [`voice::StreamQuality`] combining the current Share menu resolution/FPS with
    /// advanced stream preferences stored in `Layout`.
    pub fn build_stream_quality(&self, source: Option<voice::ShareSource>) -> voice::StreamQuality {
        voice::StreamQuality {
            resolution: self.share_resolution,
            fps: self.share_fps.clamp(15, 60),
            high_quality: self.layout.effective_share_high_quality(),
            max_bitrate_kbps: self
                .layout
                .effective_share_bitrate_mbps()
                .saturating_mul(1_000),
            codec: self.layout.effective_share_codec(),
            include_cursor: self.layout.effective_share_include_cursor(),
            source,
        }
    }

    /// Enumerates screens & windows on a background thread before opening the Share Menu.
    pub fn refresh_share_sources(&mut self, cx: &mut Context<Self>) {
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let sources = bg.spawn(async move { voice::list_share_sources() }).await;
            let _ = this.update(cx, |store, cx| {
                store.share_sources = sources;
                if store.share_selected_idx >= store.share_sources.len() {
                    store.share_selected_idx = 0;
                }
                store
                    .share_sources_scroll
                    .update(cx, |sc, _| sc.set_scroll_y_synced(0.0));
                cx.notify();
            });
        })
        .detach();
    }

    /// Formats elapsed call duration as `MM:SS` or `H:MM:SS`.
    pub fn call_elapsed_text(&self) -> String {
        match self.call_connected_at {
            Some(at) => format_elapsed_seconds(at.elapsed().as_secs()),
            None => "00:00".to_owned(),
        }
    }

    /// Formats elapsed call duration for `room_id` using Cordn `CallAnnouncement::starts_at`,
    /// room `voice_started`, or local `call_connected_at` fallback.
    pub fn room_call_elapsed_text(&self, room_id: &str) -> Option<String> {
        let now_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        #[cfg(feature = "cordn")]
        if let Some(ann) = self
            .app
            .state
            .cordn
            .as_ref()
            .and_then(|sc| sc.active_calls.get(room_id))
            && ann.starts_at > 0
        {
            return Some(format_elapsed_seconds(
                now_secs.saturating_sub(ann.starts_at as u64),
            ));
        }
        if let Some(started) = self
            .app
            .state
            .rooms
            .iter()
            .find(|r| r.id == room_id)
            .and_then(|r| r.voice_started)
            && started > 0
        {
            return Some(format_elapsed_seconds(now_secs.saturating_sub(started)));
        }
        if self.app.state.voice.active() && self.app.state.voice.room.as_deref() == Some(room_id) {
            return Some(self.call_elapsed_text());
        }
        None
    }

    fn has_any_live_call_timer(&self) -> bool {
        if self.call_connected_at.is_some() {
            return true;
        }
        #[cfg(feature = "cordn")]
        if self
            .app
            .state
            .cordn
            .as_ref()
            .is_some_and(|sc| !sc.active_calls.is_empty())
        {
            return true;
        }
        self.app
            .state
            .rooms
            .iter()
            .any(|r| r.voice_started.is_some())
    }

    pub fn has_open_popout(&self, cx: &App) -> bool {
        self.popout_window
            .as_ref()
            .is_some_and(|h| h.read(cx).is_ok())
    }

    pub fn open_stream_popout(&mut self, target_tile: Option<String>, cx: &mut Context<Self>) {
        self.popout_target_tile = target_tile.clone();
        self.pip_dismissed_key = None;
        if let Some(handle) = self.popout_window {
            let store_weak = cx.weak_entity();
            cx.defer(move |app| {
                if handle
                    .update(app, |_, win, _| win.activate_window())
                    .is_err()
                {
                    let _ = store_weak.update(app, |s, cx| {
                        s.popout_window = None;
                        s.open_stream_popout(target_tile, cx);
                    });
                }
            });
            cx.notify();
            return;
        }
        if self.popout_opening {
            return;
        }
        self.popout_opening = true;
        let call_name = if self.app.state.voice.name.trim().is_empty() {
            "Live Stream".to_owned()
        } else {
            self.app.state.voice.name.clone()
        };
        let store_handle = cx.entity().clone();
        cx.spawn(async move |store_weak, cx| {
            let task = cx.update(|app| {
                let bounds = Bounds::centered(None, Size::new(px(780.0), px(480.0)), app);
                let options = WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(Size::new(px(360.0), px(240.0))),
                    titlebar: Some(TitlebarOptions {
                        title: Some(format!("Hushroom — {call_name} (Pop Out)").into()),
                        appears_transparent: false,
                        traffic_light_position: None,
                    }),
                    ..Default::default()
                };
                open_root_window(options, app, move |window, cx| {
                    super::views::call_stage::StreamPopoutView::new(store_handle, window, cx)
                })
            });
            let result = task.await;
            let _ = store_weak.update(cx, |s, cx| {
                s.popout_opening = false;
                match result {
                    Ok(handle) => {
                        s.popout_window = Some(handle);
                        cx.notify();
                    }
                    Err(error) => {
                        tracing::error!(%error, "could not open popout stream window");
                        toast_error("Couldn't open popout window", Some(error.to_string()), cx);
                    }
                }
            });
        })
        .detach();
    }

    pub fn close_stream_popout(&mut self, cx: &mut Context<Self>) {
        self.popout_opening = false;
        if let Some(handle) = self.popout_window.take() {
            cx.defer(move |app| {
                let _ = handle.update(app, |_, win, _| win.remove_window());
            });
            cx.notify();
        }
    }

    pub fn open_invite_for_room(&mut self, room_id: &str, cx: &mut Context<Self>) {
        self.open_room_invite(room_id, RoomInviteMode::Members, cx);
    }

    pub fn open_invite_link_for_room(&mut self, room_id: &str, cx: &mut Context<Self>) {
        self.open_room_invite(room_id, RoomInviteMode::Link, cx);
    }

    fn open_room_invite(&mut self, room_id: &str, mode: RoomInviteMode, cx: &mut Context<Self>) {
        self.invite_dialog_room = Some((room_id.to_owned(), mode));
        self.add_people_open = false;
        self.pins_open = false;
        if mode == RoomInviteMode::Members {
            self.look_up_people_directory(
                crate::ui::views::people_directory::DirectoryPlace::Invite(room_id.to_owned()),
                cx,
            );
            if self.app.state.selected.is_none() {
                let eff = self.app.dispatch(Action::SelectRoom(room_id.to_owned()));
                self.run_effects(eff, cx);
            }
        } else {
            self.forget_people_directory();
        }
        #[cfg(feature = "cordn")]
        if self.backend.is_some() && room_id.starts_with("staircase:") {
            self.cordn_cmd(
                chat::CordnCommand::ShareInviteLink {
                    room: room_id.to_owned(),
                    web_link: true,
                },
                cx,
            );
        }
        cx.notify();
    }

    /// Puts the folder `moved` where `onto` is in the account's folder list,
    /// as dropping its heading on `onto`'s does.
    #[cfg(feature = "cordn")]
    pub fn move_folder(&mut self, moved: &str, onto: &str, cx: &mut Context<Self>) {
        let Some(snap) = self.app.state.cordn.as_ref() else {
            return;
        };
        let order: Vec<String> = snap
            .folders
            .live_folders()
            .into_iter()
            .map(|f| f.id.clone())
            .collect();
        let Some(order) = crate::ui::views::chat_list::reordered(&order, moved, onto) else {
            return;
        };
        let stamp = (hushroom_core::clock::now_ms() / 1000) as i64;
        let by = snap.pubkey_hex.get(..8).unwrap_or("hushroom");
        let next = snap.folders.reorder(&order, stamp, by);
        self.cordn_cmd(chat::CordnCommand::SaveFolders { folders: next }, cx);
    }

    #[cfg(not(feature = "cordn"))]
    pub fn move_folder(&mut self, _moved: &str, _onto: &str, _cx: &mut Context<Self>) {}

    pub fn open_edit_or_overview_for_room(&mut self, room_id: &str, cx: &mut Context<Self>) {
        self.synced_channel_dialog_room = None;
        self.channel_category_selected = self
            .app
            .state
            .rooms
            .iter()
            .find(|r| r.id == room_id)
            .and_then(|r| {
                r.category_id
                    .as_ref()
                    .map(|c| c.strip_prefix("staircase:folder:").unwrap_or(c).to_owned())
            });
        self.dispatch(
            Action::AskChannel(hushroom_core::application::ChannelAsk::Edit(
                room_id.to_owned(),
            )),
            cx,
        );
        if self.app.state.channel_dialog.is_none() {
            self.channel_overview_room = Some(room_id.to_owned());
            cx.notify();
        }
    }

    /// Watches a single screen stream (`scr_key`), replacing any previously watched stream.
    pub fn watch_single_stream(
        &mut self,
        scr_key: &str,
        participant_id: &str,
        is_local: bool,
        focus_stage: bool,
        cx: &mut Context<Self>,
    ) {
        self.stream_watch
            .watch_single(scr_key, focus_stage, &mut self.call_focused_tile);
        self.pip_dismissed_key = None;
        if !is_local {
            self.dispatch(
                Action::Voice(voice::Command::Watch(participant_id.to_owned())),
                cx,
            );
        } else if self.app.state.voice.watching.is_some() {
            self.dispatch(Action::Voice(voice::Command::StopWatching), cx);
        } else {
            self.after_state_change(cx);
            cx.notify();
        }
    }

    /// Progressively adds `scr_key` to the active watched stream set (`Eye+`)
    /// so multiple watched streams tile together without resetting existing ones.
    pub fn watch_additional_stream(
        &mut self,
        scr_key: &str,
        participant_id: &str,
        is_local: bool,
        cx: &mut Context<Self>,
    ) {
        self.stream_watch
            .watch_additional(scr_key, &mut self.call_focused_tile);
        self.pip_dismissed_key = None;
        if !is_local {
            self.dispatch(
                Action::Voice(voice::Command::Watch(participant_id.to_owned())),
                cx,
            );
        } else {
            self.after_state_change(cx);
            cx.notify();
        }
    }

    /// Stops watching `scr_key` individually while preserving any other watched streams.
    pub fn stop_watching_stream(&mut self, scr_key: &str, cx: &mut Context<Self>) {
        self.stream_watch
            .stop_watching(scr_key, &mut self.call_focused_tile);
        let stopping_backend_watch = self
            .app
            .state
            .voice
            .watching
            .as_ref()
            .is_some_and(|w| format!("screen:{}", w.user) == scr_key);
        if stopping_backend_watch || self.stream_watch.watched.is_empty() {
            let next_remote = self
                .stream_watch
                .watched
                .iter()
                .filter_map(|k| k.strip_prefix("screen:"))
                .find(|pid| {
                    self.app
                        .state
                        .voice
                        .participants
                        .iter()
                        .any(|p| p.id == *pid && !p.local)
                })
                .map(str::to_owned);
            if let Some(next_pid) = next_remote {
                self.dispatch(Action::Voice(voice::Command::Watch(next_pid)), cx);
            } else if self.app.state.voice.watching.is_some() {
                self.dispatch(Action::Voice(voice::Command::StopWatching), cx);
            } else {
                self.after_state_change(cx);
                cx.notify();
            }
        } else {
            self.after_state_change(cx);
            cx.notify();
        }
    }

    /// Watches a stream identified by LiveKit participant ID or Nostr/Discord person ID.
    pub fn watch_stream_by_user_or_person(
        &mut self,
        id_or_person: &str,
        multi: bool,
        cx: &mut Context<Self>,
    ) {
        let target = self
            .app
            .state
            .voice
            .participants
            .iter()
            .find(|p| {
                (p.id == id_or_person || p.person == id_or_person)
                    && (p.streaming
                        || p.stream_video.is_some()
                        || (p.local && self.app.state.voice.local_stream_feed.is_some()))
            })
            .map(|p| (p.id.clone(), p.local));
        if let Some((pid, is_local)) = target {
            let scr_key = format!("screen:{pid}");
            if multi {
                self.watch_additional_stream(&scr_key, &pid, is_local, cx);
            } else {
                self.watch_single_stream(&scr_key, &pid, is_local, true, cx);
            }
        }
    }

    /// Keeps platform call audio (Android: communication mode, audio focus,
    /// foreground service) in step with voice state, and refreshes the
    /// speakerphone flag when a call starts. Runs on every state sync via
    /// [`Self::ensure_call_timers`]; the platform hooks no-op elsewhere.
    fn sync_call_audio(&mut self, cx: &mut Context<Self>) {
        let in_call = self.app.state.voice.active();
        let camera_on = self.app.state.voice.camera_phase == voice::CameraPhase::On;
        let want = in_call.then_some(camera_on);
        if self.call_audio_mode == want {
            return;
        }
        self.call_audio_mode = want;
        platform_hooks::call_audio_set(in_call, camera_on);
        self.speaker_on = in_call && platform_hooks::call_audio_speakerphone_on();
        cx.notify();
    }

    /// Toggles call audio between the earpiece and the loudspeaker. Only
    /// meaningful while a call is active; the platform reports the state
    /// that actually took effect.
    pub fn toggle_speakerphone(&mut self, cx: &mut Context<Self>) {
        if !self.app.state.voice.active() {
            return;
        }
        self.speaker_on = platform_hooks::call_audio_speakerphone(!self.speaker_on);
        cx.notify();
    }

    fn ensure_call_timers(&mut self, cx: &mut Context<Self>) {
        let prev_phase = self.last_voice_phase;
        let phase = self.app.state.voice.phase;
        self.last_voice_phase = phase;
        self.sync_call_audio(cx);

        if phase == voice::Phase::Connected && prev_phase != voice::Phase::Connected {
            if self.devices.microphones.is_empty()
                && self.devices.speakers.is_empty()
                && !self.devices.loading
            {
                self.refresh_devices(cx);
            }
            self.call_connected_at = Some(Instant::now());
            self.call_stage_collapsed = false;
            self.call_stage_members_expanded = false;
            self.pip_dismissed_key = None;
            if self.layout.deafen_on_join && !self.app.state.voice.deafened {
                let eff = self.app.dispatch(Action::DeafenOnJoin);
                self.run_effects(eff, cx);
            } else if !self.layout.unmute_on_join.unwrap_or(true) && !self.app.state.voice.muted {
                let eff = self.app.dispatch(Action::Voice(voice::Command::Mute(true)));
                self.run_effects(eff, cx);
            } else if self.layout.unmute_on_join.unwrap_or(true)
                && !self.layout.deafen_on_join
                && self.app.state.voice.muted
            {
                let eff = self.app.dispatch(Action::UnmuteOnJoin);
                self.run_effects(eff, cx);
            }
        } else if self.app.state.voice.active() {
            if !self.app.state.voice.participants.is_empty() {
                let mut active_stream_keys = HashSet::new();
                let mut local_stream_key = None;
                for part in &self.app.state.voice.participants {
                    let has_screen = part.streaming
                        || part.stream_video.is_some()
                        || (part.local && self.app.state.voice.local_stream_feed.is_some());
                    if has_screen {
                        let key = format!("screen:{}", part.id);
                        if part.local {
                            local_stream_key = Some(key.clone());
                        }
                        active_stream_keys.insert(key);
                    }
                }
                self.stream_watch.sync(
                    &active_stream_keys,
                    local_stream_key.as_deref(),
                    self.layout.effective_share_local_mirror(),
                    &mut self.call_focused_tile,
                );
            }
        } else {
            self.call_connected_at = None;
            self.call_focused_tile = None;
            self.call_fullscreen = false;
            self.share_menu_anchor = None;
            self.call_link_anchor = None;
            self.volume_popover_target = None;
            self.pip_dismissed_key = None;
            self.popout_target_tile = None;
            self.stream_watch.reset();
            self.disabled_video_peers.clear();
            self.close_stream_popout(cx);
            self.images.release_all_feed_frames();
        }

        if self.has_any_live_call_timer() {
            if self._call_clock_task.is_none() {
                let bg = cx.background_executor().clone();
                self._call_clock_task = Some(cx.spawn(async move |this, cx| {
                    loop {
                        bg.timer(Duration::from_secs(1)).await;
                        let keep = this
                            .update(cx, |store, cx| {
                                if store.has_any_live_call_timer() {
                                    cx.notify();
                                    true
                                } else {
                                    store._call_clock_task = None;
                                    false
                                }
                            })
                            .unwrap_or(false);
                        if !keep {
                            break;
                        }
                    }
                }));
            }
        } else {
            self._call_clock_task = None;
        }

        let message_video_open = self
            .app
            .state
            .video
            .as_ref()
            .is_some_and(|v| v.frames.is_some());
        let has_video = message_video_open
            || self.testing_camera
            || self.camera_preview_feed.is_some()
            || self.app.state.voice.camera_phase != voice::CameraPhase::Off
            || self.app.state.voice.local_stream_feed.is_some()
            || self
                .app
                .state
                .voice
                .participants
                .iter()
                .any(|p| p.video.is_some() || p.stream_video.is_some());

        if has_video {
            if self._video_pump_task.is_none() {
                let bg = cx.background_executor().clone();
                self._video_pump_task = Some(cx.spawn(async move |this, cx| {
                    loop {
                        bg.timer(Duration::from_millis(16)).await;
                        let keep = this
                            .update(cx, |store, cx| {
                                let v = &store.app.state.voice;
                                let message_video_open = store
                                    .app
                                    .state
                                    .video
                                    .as_ref()
                                    .is_some_and(|vid| vid.frames.is_some());
                                let still_needs_pump = message_video_open
                                    || store.testing_camera
                                    || store.camera_preview_feed.is_some()
                                    || v.camera_phase != voice::CameraPhase::Off
                                    || v.local_stream_feed.is_some()
                                    || v.participants
                                        .iter()
                                        .any(|p| p.video.is_some() || p.stream_video.is_some());
                                if !still_needs_pump {
                                    store._video_pump_task = None;
                                    return false;
                                }
                                let any_fresh = store
                                    .app
                                    .state
                                    .video
                                    .as_ref()
                                    .and_then(|vid| vid.frames.as_ref())
                                    .is_some_and(|f| f.has_fresh())
                                    || store
                                        .camera_preview_feed
                                        .as_ref()
                                        .is_some_and(|f| f.has_fresh())
                                    || v.local_stream_feed.as_ref().is_some_and(|f| f.has_fresh())
                                    || v.participants.iter().any(|p| {
                                        p.video.as_ref().is_some_and(|f| f.has_fresh())
                                            || p.stream_video
                                                .as_ref()
                                                .is_some_and(|f| f.has_fresh())
                                    });
                                if any_fresh {
                                    cx.notify();
                                }
                                true
                            })
                            .unwrap_or(false);
                        if !keep {
                            break;
                        }
                    }
                }));
            }
        } else {
            self._video_pump_task = None;
        }
    }

    /// Expands or collapses the active chat video pop-out modal and updates the
    /// decoder's target resolution to match.
    pub fn set_video_popout(&mut self, open: bool, cx: &mut Context<Self>) {
        self.video_popout_open = open && self.app.state.video.is_some();
        if self.app.state.video.is_some() {
            let (width, height) = if self.video_popout_open {
                (1920, 1080)
            } else {
                (840, 560)
            };
            self.dispatch(
                Action::Video(hushroom_core::chat::VideoCommand::Size { width, height }),
                cx,
            );
        }
        cx.notify();
    }

    pub fn toggle_mute_control(&mut self, cx: &mut Context<Self>) {
        if self.app.state.voice.active() {
            let muted = !self.app.state.voice.muted;
            self.dispatch(Action::Voice(voice::Command::Mute(muted)), cx);
            return;
        }
        let sound = Self::toggle_join_mute(&mut self.layout);
        self.play_sound(sound);
        self.schedule_save_layout(cx);
        cx.notify();
    }

    pub fn toggle_deafen_control(&mut self, cx: &mut Context<Self>) {
        if self.app.state.voice.active() {
            let deafened = !self.app.state.voice.deafened;
            self.dispatch(Action::Voice(voice::Command::Deafen(deafened)), cx);
            return;
        }
        let sound = Self::toggle_join_deafen(&mut self.layout);
        self.play_sound(sound);
        self.schedule_save_layout(cx);
        cx.notify();
    }

    pub(crate) fn join_voice_state(layout: &Layout) -> (bool, bool) {
        let deafened = layout.deafen_on_join;
        let muted = !layout.unmute_on_join.unwrap_or(true) || deafened;
        (muted, deafened)
    }

    pub(crate) fn toggle_join_mute(layout: &mut Layout) -> Sound {
        if layout.deafen_on_join {
            layout.deafen_on_join = false;
            layout.unmute_on_join = Some(true);
            return Sound::Undeafen;
        }
        let unmuted = !layout.unmute_on_join.unwrap_or(true);
        layout.unmute_on_join = Some(unmuted);
        if unmuted { Sound::Unmute } else { Sound::Mute }
    }

    pub(crate) fn toggle_join_deafen(layout: &mut Layout) -> Sound {
        layout.deafen_on_join = !layout.deafen_on_join;
        if layout.deafen_on_join {
            Sound::Deafen
        } else {
            Sound::Undeafen
        }
    }

    pub(crate) fn sound_effect_audible(voice: &voice::State, sound: Sound) -> bool {
        !voice.active() || !voice.deafened || matches!(sound, Sound::Deafen | Sound::Undeafen)
    }

    pub fn play_sound(&self, sound: Sound) {
        sounds::play(
            self.layout.sound_set,
            sound,
            Self::sound_gain(&self.layout, sound),
            self.app.state.voice.speaker.as_deref(),
        );
    }

    pub(crate) fn sound_gain(layout: &Layout, sound: Sound) -> f32 {
        let per = layout.each_sound.get(&sound).copied().unwrap_or(100);
        let mult = if layout.adjust_each_sound {
            f32::from(per.min(100)) / 100.0
        } else {
            1.0
        };
        sounds::gain(layout.sound_vol()) * mult
    }

    /// The constructor of the gpui action an input-family shortcut
    /// dispatches, for live rebinding.
    fn in_app_action_ctor(
        def: &'static super::in_app_keys::Def,
    ) -> Option<impl Fn() -> Box<dyn gpui::Action>> {
        use super::in_app_keys::Family;
        let covered = match def.family {
            Family::Composer | Family::Switcher | Family::Search | Family::Inbox => true,
            Family::Window => false,
        };
        covered.then(|| {
            move || {
                match def.family {
                    Family::Composer => super::views::composer::composer_action(def.id),
                    Family::Switcher => super::views::dialogs::switcher_action(def.id),
                    Family::Search => super::views::header::search_action(def.id),
                    Family::Inbox => super::views::inbox::inbox_action(def.id),
                    Family::Window => None,
                }
                .expect("the family's actions cover its ids")
            }
        })
    }

    pub fn restart_keybinds_watcher(&mut self) {
        let watched = self.layout.watched_keybinds();
        let tx_toggle = self.wake_tx.clone();
        let tx_status = self.wake_tx.clone();
        self.keybinds_watcher = Some(Watcher::start(
            watched,
            &self.runtime,
            Arc::new(move |action| {
                let _ = tx_toggle.send(UiWakeEvent::KeybindAction(action));
            }),
            move |status| {
                let _ = tx_status.send(UiWakeEvent::KeybindStatus(status));
            },
        ));
    }

    /// Sets or clears the user's binding of an in-app action: `Some(key)`
    /// binds it, `Some("")` unbinds it, and `None` returns it to its
    /// defaults. Input-family actions reach gpui's keymap live; window
    /// actions match the new key the next key down. Nothing here is a
    /// scan-code keybind: those are the global ones above.
    pub fn set_in_app_keybind(
        &mut self,
        id: &'static str,
        new_override: Option<String>,
        cx: &mut Context<Self>,
    ) {
        use super::in_app_keys;
        let Some(def) = in_app_keys::find(id) else {
            return;
        };
        let old_keys = in_app_keys::resolved_keys(&self.layout.in_app_keybinds, id);
        match new_override {
            Some(key) => {
                let defaults: Vec<String> = def.defaults.iter().map(|d| (*d).to_owned()).collect();
                if defaults == vec![key.clone()] && def.defaults.len() == 1 {
                    // Binding the only default is the default: no override kept.
                    self.layout.in_app_keybinds.remove(id);
                } else {
                    self.layout.in_app_keybinds.insert(id.to_owned(), key);
                }
            }
            None => {
                self.layout.in_app_keybinds.remove(id);
            }
        }
        let new_keys = in_app_keys::resolved_keys(&self.layout.in_app_keybinds, id);
        if old_keys != new_keys && !def.contexts.is_empty() {
            if let Some(ctor) = Self::in_app_action_ctor(def) {
                in_app_keys::apply_keymap_rebind(cx, def, ctor, &old_keys, &new_keys);
            }
        }
        self.schedule_save_layout(cx);
        cx.notify();
    }

    /// Saves the pinned DMs and groups when pinning, leaving or a new room
    /// list changed them — into the signed-in account's own entry, so one
    /// account's pins are never another's.
    fn keep_pins(&mut self, cx: &mut Context<Self>) {
        if self.app.state.preview {
            return;
        }
        if let Some(account) = self.active_layout_account() {
            let saved = self.layout.pinned_by_account.get(&account);
            if saved.map(Vec::as_slice) != Some(self.app.state.pinned.as_slice()) {
                self.layout
                    .pinned_by_account
                    .insert(account, self.app.state.pinned.clone());
                self.schedule_save_layout(cx);
            }
            return;
        }
        // With accounts saved, pins belong to them and wait for their
        // owner; only a build without accounts keeps a device-wide list.
        #[cfg(not(feature = "cordn"))]
        {
            if self.layout.pinned != self.app.state.pinned {
                self.layout.pinned = self.app.state.pinned.clone();
                self.schedule_save_layout(cx);
            }
        }
    }

    pub fn schedule_save_layout(&mut self, cx: &mut Context<Self>) {
        let layout = self.layout.clone();
        let root = self.root.clone();
        let bg = cx.background_executor().clone();
        self._layout_save_task = Some(cx.spawn(async move |_, _| {
            bg.timer(Duration::from_millis(350)).await;
            bg.spawn(async move { layout.write(&root) }).await;
        }));
    }

    pub fn apply_theme_globals(&self, window: &mut Window, cx: &mut App) {
        theme::apply_layout_globals(&self.layout, cx);
        window.set_rem_size(px(16.0 * self.layout.zoom_pct() / 100.0));
    }

    pub fn toggle_sidebar(&mut self, window: &Window, cx: &mut Context<Self>) {
        let vp = kit::base::resolve_viewport(window, cx);
        if crate::ui::views::common::is_compact_shell_width(vp.width_px) {
            self.mobile_drawer_open = !self.mobile_drawer_open;
            cx.notify();
            return;
        }
        self.sidebar_open = !self.sidebar_open;
        self.layout.sidebar_collapsed = !self.sidebar_open;
        self.mobile_drawer_open = false;
        self.schedule_save_layout(cx);
        cx.notify();
    }

    pub fn cycle_theme(
        &mut self,
        theme_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.layout.theme = theme_id;
        self.layout.use_anthos_palette = false;
        self.apply_theme_globals(window, cx);
        self.schedule_save_layout(cx);
        cx.notify();
    }

    pub fn select_anthos_palette(
        &mut self,
        choice: AnthosBaseChoice,
        dark: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.layout.anthos_base = choice;
        self.layout.use_anthos_palette = true;
        self.layout.anthos_dark_mode = Some(dark);
        self.apply_theme_globals(window, cx);
        self.schedule_save_layout(cx);
        cx.notify();
    }

    pub fn set_theme_polarity(
        &mut self,
        want_dark: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.layout.use_anthos_palette {
            let base = self.layout.anthos_base;
            self.select_anthos_palette(base, want_dark, window, cx);
            return;
        }
        let (_, cur_pal, _) =
            theme::lookup(self.layout.theme.as_deref(), &self.layout.custom_themes);
        if cur_pal.dark == want_dark {
            return;
        }
        let cur_custom = self
            .layout
            .theme
            .as_deref()
            .and_then(|id| self.layout.custom_themes.iter_mut().find(|c| c.id == id));
        if let Some(custom) = cur_custom
            && let Some(twin) = custom.twin
            && twin.dark == want_dark
        {
            custom.twin = Some(std::mem::replace(&mut custom.palette, twin));
            let id = custom.id.clone();
            self.cycle_theme(Some(id), window, cx);
            return;
        }
        let cur_id = self.layout.theme.as_deref().unwrap_or(theme::DEFAULT.id);
        match theme::other_mode_target(cur_id, want_dark) {
            theme::ModeTarget::Theme(twin) => self.cycle_theme(Some(twin.to_owned()), window, cx),
            theme::ModeTarget::Anthos(choice) => {
                self.select_anthos_palette(choice, want_dark, window, cx)
            }
        }
    }

    pub fn set_status_bar_visible(
        &mut self,
        visible: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.layout.status_bar_visible = Some(visible);
        self.apply_theme_globals(window, cx);
        self.schedule_save_layout(cx);
        cx.notify();
    }

    pub fn zoom_step(&mut self, delta: f32, window: &mut Window, cx: &mut Context<Self>) {
        let next = (self.layout.zoom_pct() + delta).clamp(75.0, 150.0);
        self.layout.zoom = Some(next);
        self.apply_theme_globals(window, cx);
        self.schedule_save_layout(cx);
        cx.notify();
    }

    pub fn zoom_reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.layout.zoom = Some(100.0);
        self.apply_theme_globals(window, cx);
        self.schedule_save_layout(cx);
        cx.notify();
    }

    pub fn paste_smart_from_clipboard(&mut self, cx: &mut Context<Self>) -> bool {
        let root = self.root.clone();
        match paste::read() {
            Clipboard::Files(files) if !files.is_empty() => {
                self.dispatch(Action::Stage(files), cx);
                true
            }
            Clipboard::Picture(bytes, ext) => {
                let dir = root.join("pasted");
                let _ = std::fs::create_dir_all(&dir);
                let name = format!(
                    "paste-{}.{ext}",
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_millis())
                        .unwrap_or_default()
                );
                let path = dir.join(name);
                if std::fs::write(&path, bytes).is_ok() {
                    self.dispatch(Action::Stage(vec![path]), cx);
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    /// Searches gifs.nostr.build for what the GIFs tab's box holds, once
    /// typing has paused, unless that is what was last asked for. The
    /// previews follow, each as it comes.
    pub fn want_gif_search(&mut self, raw: &str, cx: &mut Context<Self>) {
        let query = crate::gif_search::effective_query(raw);
        let Some(request) = self.gif_search.want(query) else {
            return;
        };
        cx.notify();
        self.run_gif_search(request, true, cx);
    }

    /// Asks again for the GIF search that failed.
    pub fn retry_gif_search(&mut self, cx: &mut Context<Self>) {
        if let Some(request) = self.gif_search.retry() {
            cx.notify();
            self.run_gif_search(request, false, cx);
        }
    }

    fn run_gif_search(&mut self, request: u64, debounce: bool, cx: &mut Context<Self>) {
        use crate::gif_search::{self, SearchError};
        let runtime = self.runtime.clone();
        let query = self.gif_search.wanted.clone();
        cx.spawn(async move |this, cx| {
            if debounce {
                cx.background_executor().timer(gif_search::DEBOUNCE).await;
                let current = this
                    .read_with(cx, |s, _| s.gif_search.is_current(request))
                    .unwrap_or(false);
                if !current {
                    return;
                }
            }
            let found = runtime
                .spawn(gif_search::search(query))
                .await
                .unwrap_or_else(|error| Err(SearchError::Unavailable(error.to_string())));
            let Ok(previews) = this.update(cx, |s, cx| {
                cx.notify();
                s.gif_search.answered(request, found)
            }) else {
                return;
            };
            for preview in previews {
                let task = runtime.spawn(gif_search::preview(preview.clone()));
                let this = this.clone();
                cx.spawn(async move |cx| {
                    let picture = task.await.ok().flatten();
                    let _ = this.update(cx, |s, cx| {
                        if s.gif_search.pictured(request, &preview, picture) {
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
        })
        .detach();
    }

    pub fn check_for_updates(&mut self, cx: &mut Context<Self>) {
        if self.updates.checking {
            return;
        }
        self.updates.checking = true;
        cx.notify();
        let handle = self.runtime.spawn(update::check());
        cx.spawn(async move |this, cx| {
            let res = handle
                .await
                .unwrap_or_else(|e| Err(format!("update task failed: {e}")));
            let _ = this.update(cx, |store, cx| {
                store.updates.checking = false;
                store.updates.found = Some(res);
                let (status, maybe_rel) = store.updates.evaluate(
                    store.layout.update_nightlies,
                    store.layout.skipped_update.as_deref(),
                );
                if status == UpdateStatus::Available
                    && let Some(rel) = maybe_rel
                    && store.layout.announced_update.as_deref() != Some(rel.tag.as_str())
                {
                    store.layout.announced_update = Some(rel.tag.clone());
                    store.schedule_save_layout(cx);
                    if !store.settings_open {
                        toast_info(
                            "Update available",
                            Some(format!(
                                "Hushroom {} is ready in Settings -> About",
                                rel.tag
                            )),
                            cx,
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn start_install_update(&mut self, release: Release, cx: &mut Context<Self>) {
        if self.updates.progress.is_some() {
            return;
        }
        let target = match install::target(&release) {
            Ok(target) => target,
            Err(err) => {
                self.updates.install_error = Some(err);
                cx.notify();
                return;
            }
        };
        let progress = Arc::new(install::Progress::default());
        self.updates.progress = Some(progress.clone());
        self.updates.install_error = None;

        self._update_poll_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
                let keep_going = this
                    .update(cx, |st, cx| {
                        if st.updates.progress.is_some() {
                            cx.notify();
                            true
                        } else {
                            false
                        }
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        }));

        let rt_inner = self.runtime.clone();
        let (done_tx, done_rx) = tokio::sync::oneshot::channel();
        let bg = self.runtime.spawn(async move {
            let res = match update::client() {
                Ok(client) => {
                    install::prepare(&rt_inner, &client, &release, &target, progress).await
                }
                Err(err) => Err(err),
            };
            let _ = done_tx.send(res);
        });
        self._update_install_task = Some(cx.spawn(async move |this, cx| {
            let _keep_bg = bg;
            if let Ok(res) = done_rx.await {
                let _ = this.update(cx, |st, cx| {
                    st._update_install_task = None;
                    st._update_poll_task = None;
                    st.updates.progress = None;
                    match res {
                        Ok(prepared) => {
                            st.updates.prepared = Some(prepared.clone());
                            st.close_stream_popout(cx);
                            st.exit_reason.set(Some(super::Exit::Update(prepared)));
                            cx.quit();
                        }
                        Err(err) => {
                            st.updates.install_error = Some(err);
                            cx.notify();
                        }
                    }
                });
            }
        }));
        cx.notify();
    }

    pub fn cancel_install_update(&mut self, cx: &mut Context<Self>) {
        self._update_install_task = None;
        self._update_poll_task = None;
        self.updates.progress = None;
        cx.notify();
    }

    pub fn skip_update_version(&mut self, tag: String, cx: &mut Context<Self>) {
        self.layout.skipped_update = Some(tag);
        self.schedule_save_layout(cx);
        cx.notify();
    }

    /// Sets the saved account that its key does not open aside, after the
    /// person agreed, and asks the keychain again: with that folder gone a
    /// first key may be made where none was to be had for a sealed one.
    #[cfg(feature = "cordn")]
    pub fn set_account_aside(&mut self, cx: &mut Context<Self>) {
        let Some(pubkey) = self.confirm_set_aside.take() else {
            return;
        };
        match hushroom_core::cordn_chat::set_aside(&self.root, &pubkey) {
            Ok(aside) => {
                tracing::warn!(folder = %aside.display(), "the saved account was set aside");
                self.sign_in_error = None;
                self.forget_saved_accounts();
                self.prune_saved_account_pictures(&[]);
                toast_success(
                    "Saved account set aside",
                    Some(format!("It is kept in {}", aside.display())),
                    cx,
                );
                let root = self.root.clone();
                cx.spawn(async move |this, cx| {
                    crate::keychain::unlock(cx, &root).await;
                    // The folder is gone: the picker's list and the key
                    // line are read again once the keychain answered.
                    let _ = this.update(cx, |store, cx| {
                        store.forget_saved_accounts();
                        store.refresh_key_storage_line();
                        cx.notify();
                    });
                })
                .detach();
            }
            Err(error) => {
                toast_error(
                    "Could not set the saved account aside",
                    Some(error.to_string()),
                    cx,
                );
            }
        }
        cx.notify();
    }

    /// Looks at how the data folder keeps the account's key: sealing happens
    /// when the account is opened, so it is looked at again each time
    /// Settings is. Signed in, it is that account's own key that counts.
    fn refresh_key_storage_line(&mut self) {
        #[cfg(feature = "cordn")]
        {
            use hushroom_core::cordn::device_key::KeyStorage;
            let active = self
                .app
                .state
                .account
                .as_deref()
                .and_then(hushroom_core::cordn::normalize_pubkey);
            self.key_storage_line = match active {
                Some(ref pubkey) => {
                    match hushroom_core::cordn_chat::account_key_storage(&self.root, pubkey) {
                        KeyStorage::Keychain => {
                            Some("Account key: sealed with this device's keychain")
                        }
                        KeyStorage::File => {
                            Some("Account key: a file in the data folder, not sealed")
                        }
                        KeyStorage::None => None,
                    }
                }
                None => match hushroom_core::cordn_chat::key_storage(&self.root) {
                    KeyStorage::Keychain => Some("Account key: sealed with this device's keychain"),
                    KeyStorage::File => Some("Account key: a file in the data folder, not sealed"),
                    KeyStorage::None => None,
                },
            };
        }
    }

    pub fn open_settings(&mut self, section: SettingsSection, cx: &mut Context<Self>) {
        if self.active_settings != section {
            self.settings_body_scroll
                .update(cx, |s, _| s.set_scroll_y_synced(0.0));
        }
        self.active_settings = section;
        self.settings_open = true;
        // Settings is a full-screen sheet on phone widths; the compact drawer
        // must not linger as a hidden layer that swallows the first Back press.
        self.mobile_drawer_open = false;
        self.settings_nav_open = false;
        self.refresh_key_storage_line();
        if section == SettingsSection::Voice {
            self.refresh_devices(cx);
        }
        // What a coordinator lists changes without this device's doing, so
        // the page asks afresh each time it is opened.
        #[cfg(feature = "cordn")]
        if section == SettingsSection::KeyPackages && self.app.state.cordn.is_some() {
            self.cordn_cmd(chat::CordnCommand::RefreshKeyPackages, cx);
        }
        if section == SettingsSection::About && self.author_display_name.is_none() {
            self.fetch_author_profile(cx);
        }
        cx.notify();
    }

    pub fn fetch_author_profile(&mut self, cx: &mut Context<Self>) {
        #[cfg(feature = "cordn")]
        {
            if self.author_fetching {
                return;
            }
            self.author_fetching = true;
            let handle = self
                .runtime
                .spawn(hushroom_core::cordn_chat::fetch_hushroom_author_profile());
            cx.spawn(async move |this, cx| {
                let res = handle.await.ok().flatten();
                let _ = this.update(cx, |store, cx| {
                    store.author_fetching = false;
                    if let Some((name, about, pic_opt)) = res {
                        store.author_display_name = Some(name);
                        store.author_about = about;
                        if let Some(pic) = pic_opt {
                            store.author_avatar = super::images::picture_to_render_image(&pic);
                        }
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    pub fn is_channel_collapsed(&self, server: &str, category: &str) -> bool {
        if let Some(account) = self.active_layout_account() {
            if let Some(categories) = self
                .layout
                .collapsed_by_account
                .get(&account)
                .and_then(|servers| servers.get(server))
            {
                return categories.contains(category);
            }
            // Only the account that owned the folder before accounts reads
            // the legacy list, and only while it has no entry of its own.
            #[cfg(feature = "cordn")]
            let legacy = !self.layout.collapsed_by_account.contains_key(&account)
                && self.layout_lists_belong_to(&account);
            #[cfg(not(feature = "cordn"))]
            let legacy = true;
            return legacy
                && self
                    .layout
                    .collapsed
                    .get(server)
                    .is_some_and(|set| set.contains(category));
        }
        self.layout
            .collapsed
            .get(server)
            .is_some_and(|set| set.contains(category))
    }

    pub fn toggle_category_collapsed(
        &mut self,
        server: &str,
        category: &str,
        cx: &mut Context<Self>,
    ) {
        if let Some(account) = self.active_layout_account() {
            // The toggle lands in the account's own table. For the account
            // that owned the folder before accounts, its first entry starts
            // from the legacy view so the rest stay collapsed.
            #[cfg(feature = "cordn")]
            {
                if !self.layout.collapsed_by_account.contains_key(&account)
                    && self.layout_lists_belong_to(&account)
                {
                    let legacy = std::mem::take(&mut self.layout.collapsed);
                    self.layout
                        .collapsed_by_account
                        .insert(account.clone(), legacy);
                }
            }
            let entry = self
                .layout
                .collapsed_by_account
                .entry(account)
                .or_default()
                .entry(server.to_owned())
                .or_default();
            if !entry.remove(category) {
                entry.insert(category.to_owned());
            }
        } else {
            let entry = self.layout.collapsed.entry(server.to_owned()).or_default();
            if !entry.remove(category) {
                entry.insert(category.to_owned());
            }
        }
        self.schedule_save_layout(cx);
        cx.notify();
    }

    pub fn set_client_style(&mut self, style: ClientStyle, cx: &mut Context<Self>) {
        self.layout.client_style = style;
        self.schedule_save_layout(cx);
        cx.notify();
    }

    #[allow(dead_code)]
    pub fn set_anthos_base(
        &mut self,
        choice: AnthosBaseChoice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.layout.anthos_base = choice;
        self.apply_theme_globals(window, cx);
        self.schedule_save_layout(cx);
        cx.notify();
    }

    pub fn set_radius(
        &mut self,
        choice: RadiusChoice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.layout.radius_preset = choice;
        self.apply_theme_globals(window, cx);
        self.schedule_save_layout(cx);
        cx.notify();
    }

    pub fn set_style_profile(
        &mut self,
        profile: kit::StyleProfile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.layout.style_profile = profile;
        self.apply_theme_globals(window, cx);
        self.schedule_save_layout(cx);
        cx.notify();
    }

    pub fn set_density(&mut self, density: MessageDensity, cx: &mut Context<Self>) {
        self.layout.message_density = density;
        self.schedule_save_layout(cx);
        cx.notify();
    }

    pub fn set_sidebar_layout(
        &mut self,
        layout: crate::ui::layout_prefs::SidebarLayout,
        cx: &mut Context<Self>,
    ) {
        self.layout.sidebar_layout = layout;
        // Only the folder rail's list shows each chat's newest message.
        let wanted = layout == crate::ui::layout_prefs::SidebarLayout::FolderRail;
        hushroom_core::chat::set_starting_last_messages(wanted);
        self.dispatch(Action::LastMessages(wanted), cx);
        self.schedule_save_layout(cx);
        cx.notify();
    }

    /// Count of pending Cordn invites, admin join requests and own join
    /// requests waiting on approval, shown in the Inbox badge. The last are
    /// passive — nothing to answer — but the badge is what keeps them
    /// noticed now that the chat list no longer carries them.
    pub fn pending_invite_count(&self) -> usize {
        #[cfg(feature = "cordn")]
        if let Some(ref snap) = self.app.state.cordn {
            return snap.welcomes.len() + snap.join_requests.len() + snap.sent_join_requests.len();
        }
        0
    }

    /// Welcomes alone — invitations waiting on this account, not the
    /// join requests it sent as an admin — for the starter card's
    /// "invitations ready" count.
    pub fn pending_welcome_count(&self) -> usize {
        #[cfg(feature = "cordn")]
        if let Some(ref snap) = self.app.state.cordn {
            return snap.welcomes.len();
        }
        0
    }

    /// Every activatable row in the active inbox tab, in render order.
    pub fn inbox_rows(&self) -> Vec<InboxRow> {
        #[cfg(feature = "cordn")]
        let (welcomes, join_requests, sent_join_requests, answered) = self
            .app
            .state
            .cordn
            .as_ref()
            .map(|sc| {
                (
                    sc.welcomes.as_slice(),
                    sc.join_requests.as_slice(),
                    sc.sent_join_requests
                        .iter()
                        .map(|req| (req.coordinator.clone(), req.gid.clone()))
                        .collect::<Vec<_>>(),
                    sc.answered_join_requests,
                )
            })
            .unwrap_or((&[], &[], Vec::new(), 0));
        #[cfg(not(feature = "cordn"))]
        let (welcomes, join_requests, sent_join_requests, answered): (
            &[chat::CordnWelcome],
            &[chat::CordnJoinRequest],
            Vec<(String, String)>,
            usize,
        ) = (&[], &[], Vec::new(), 0);
        inbox_row_model(
            self.inbox_tab,
            &self.app.state.rooms,
            welcomes,
            join_requests,
            &sent_join_requests,
            answered,
        )
    }

    /// Walks the inbox keyboard selection one row up or down, wrapping at the
    /// ends and clamping stale indices if the row count shrank since the last
    /// move.
    pub fn inbox_move(&mut self, delta: isize, cx: &mut Context<Self>) {
        let count = self.inbox_rows().len();
        if count == 0 {
            self.inbox_selected_idx = 0;
            return;
        }
        let base = self.inbox_selected_idx.min(count - 1);
        self.inbox_selected_idx = (base as isize + delta).rem_euclid(count as isize) as usize;
        let stride: f32 = match self.inbox_tab {
            InboxTab::Unreads | InboxTab::Mentions => 52.0,
            InboxTab::Invites => 110.0,
        };
        let top = self.inbox_selected_idx as f32 * stride;
        let bottom = top + stride;
        let sc = self.inbox_scroll.read(cx);
        let (view_h, cur) = (sc.viewport_height(), sc.scroll_y());
        let target = if top < cur {
            Some(top)
        } else if bottom > cur + view_h && view_h > 0.0 {
            Some(bottom - view_h)
        } else {
            None
        };
        if let Some(y) = target {
            self.inbox_scroll
                .update(cx, |sc, _| sc.set_scroll_y_synced(y));
        }
        cx.notify();
    }

    /// Cycles the inbox tabs left or right, resetting the row selection and
    /// scroll position.
    pub fn inbox_step_tab(&mut self, forward: bool, cx: &mut Context<Self>) {
        let order = [InboxTab::Unreads, InboxTab::Mentions, InboxTab::Invites];
        let at = order.iter().position(|t| *t == self.inbox_tab).unwrap_or(0);
        let next = if forward {
            (at + 1) % order.len()
        } else {
            (at + order.len() - 1) % order.len()
        };
        self.inbox_tab = order[next];
        self.inbox_selected_idx = 0;
        self.inbox_scroll
            .update(cx, |sc, _| sc.set_scroll_y_synced(0.0));
        cx.notify();
    }

    /// Runs the selected inbox row's primary action — never a decline.
    pub fn inbox_activate(&mut self, cx: &mut Context<Self>) {
        let rows = self.inbox_rows();
        if rows.is_empty() {
            self.inbox_selected_idx = 0;
            return;
        }
        let idx = self.inbox_selected_idx.min(rows.len() - 1);
        self.inbox_selected_idx = idx;
        match rows.into_iter().nth(idx) {
            Some(InboxRow::OpenRoom(id)) => {
                self.inbox_open = false;
                self.dispatch(Action::Open(id), cx);
            }
            #[cfg(feature = "cordn")]
            Some(InboxRow::DismissAnswered) => {
                self.cordn_cmd(chat::CordnCommand::DismissAnsweredJoinRequests, cx);
                cx.notify();
            }
            #[cfg(feature = "cordn")]
            Some(InboxRow::AcceptWelcome(kp_ref)) => {
                self.cordn_cmd(chat::CordnCommand::AcceptWelcome { kp_ref }, cx);
                cx.notify();
            }
            #[cfg(feature = "cordn")]
            Some(InboxRow::ApproveJoin(gid, requester_pk)) => {
                self.cordn_cmd(
                    chat::CordnCommand::ApproveJoinRequest { gid, requester_pk },
                    cx,
                );
                cx.notify();
            }
            #[cfg(feature = "cordn")]
            Some(InboxRow::StopWaiting(coordinator, gid)) => {
                self.cordn_cmd(
                    chat::CordnCommand::StopWaitingForJoin { coordinator, gid },
                    cx,
                );
                cx.notify();
            }
            _ => {}
        }
    }

    /// Computes which Inbox tab should be active when opening the popout.
    pub fn preferred_inbox_tab(&self) -> InboxTab {
        let unreads = self
            .app
            .state
            .rooms
            .iter()
            .filter(|r| r.unread_badge())
            .count();
        let mentions = self
            .app
            .state
            .rooms
            .iter()
            .filter(|r| r.mention_badge())
            .count();
        let invites = self.pending_invite_count();
        resolve_preferred_inbox_tab(self.inbox_tab, unreads, mentions, invites)
    }

    /// Jumps to the next conversation that has unread messages or mentions,
    /// cycling through all unread rooms.
    pub fn jump_to_next_unread(&mut self, cx: &mut Context<Self>) {
        let current_room_id = self.app.state.selected_room().map(|r| r.id.clone());
        let unread_rooms: Vec<String> = self
            .app
            .state
            .rooms
            .iter()
            .filter(|r| r.unread_badge())
            .map(|r| r.id.clone())
            .collect();
        if unread_rooms.is_empty() {
            return;
        }
        let next_room_id = if let Some(cur) = current_room_id {
            if let Some(pos) = unread_rooms.iter().position(|id| id == &cur) {
                let next_pos = (pos + 1) % unread_rooms.len();
                unread_rooms[next_pos].clone()
            } else {
                unread_rooms[0].clone()
            }
        } else {
            unread_rooms[0].clone()
        };
        self.dispatch(Action::SelectRoom(next_room_id), cx);
    }

    /// Toggles selection of a message in the current timeline for bulk actions.
    pub fn toggle_select_message(&mut self, id: String, cx: &mut Context<Self>) {
        if self.selected_message_ids.contains(&id) {
            self.selected_message_ids.remove(&id);
        } else {
            self.selected_message_ids.insert(id);
        }
        cx.notify();
    }

    /// Clears any selected messages.
    pub fn clear_selected_messages(&mut self, cx: &mut Context<Self>) {
        if !self.selected_message_ids.is_empty() {
            self.selected_message_ids.clear();
            cx.notify();
        }
    }

    /// Copies all currently selected messages to clipboard and clears selection.
    pub fn copy_selected_messages(&mut self, cx: &mut Context<Self>) {
        if self.selected_message_ids.is_empty() {
            return;
        }
        let mut lines = Vec::new();
        for msg in self.app.state.messages.iter() {
            if self.selected_message_ids.contains(&msg.id) && !msg.body.is_empty() {
                lines.push(format!("{}: {}", msg.author, msg.body));
            }
        }
        let count = lines.len();
        if count > 0 {
            let combined = lines.join("\n\n");
            crate::ui::views::common::copy_with_toast(
                &format!(
                    "{count} selected message{}",
                    if count == 1 { "" } else { "s" }
                ),
                combined,
                cx,
            );
        }
        self.selected_message_ids.clear();
        cx.notify();
    }

    /// Toggles the floating Inbox popout, automatically surfacing pending Invites
    /// or Mentions if the previously selected tab is empty.
    pub fn toggle_inbox(&mut self, cx: &mut Context<Self>) {
        if self.inbox_open {
            self.inbox_open = false;
        } else {
            self.inbox_tab = self.preferred_inbox_tab();
            self.inbox_selected_idx = 0;
            self.inbox_scroll
                .update(cx, |s, _| s.set_scroll_y_synced(0.0));
            self.inbox_open = true;
        }
        cx.notify();
    }

    /// Opens the Inbox on its Invites tab, scrolled to the top — for the
    /// starter card's "invitations ready" button.
    pub fn open_invites_inbox(&mut self, cx: &mut Context<Self>) {
        self.inbox_tab = InboxTab::Invites;
        self.inbox_selected_idx = 0;
        self.inbox_scroll
            .update(cx, |s, _| s.set_scroll_y_synced(0.0));
        self.inbox_open = true;
        cx.notify();
    }

    /// Opens the Security, MLS Ratchet & Group Invite QR modal for the current room
    /// or coordinator, ensuring a fresh Cordn share link is generated if needed.
    pub fn open_security_modal(&mut self, cx: &mut Context<Self>) {
        self.security_modal_open = true;
        #[cfg(feature = "cordn")]
        if let Some(sel) = self.app.state.selected.clone() {
            let has_cached = self
                .app
                .state
                .cordn
                .as_ref()
                .and_then(|s| lookup_room_invite_link(s, &sel))
                .is_some();
            if !has_cached && self.backend.is_some() {
                self.cordn_cmd(
                    chat::CordnCommand::ShareInviteLink {
                        room: sel,
                        web_link: true,
                    },
                    cx,
                );
            }
        }
        cx.notify();
    }

    pub fn own_display_label(&self) -> String {
        self.app
            .state
            .account_name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| "You".to_owned())
    }

    /// Resolves the best avatar URL for `peer_id` across explicit URL, member directory,
    /// own account metadata, recent messages, Cordn contacts, and DM room metadata.
    pub fn resolve_peer_avatar_url(
        state: &hushroom_core::application::AppState,
        peer_id: &str,
        explicit_avatar: Option<&str>,
        direct_room_avatar: Option<&str>,
    ) -> (Option<String>, bool) {
        let non_empty = |opt: Option<&str>| {
            opt.map(str::trim)
                .filter(|u| !u.is_empty())
                .map(str::to_owned)
        };

        let is_own = {
            let acc_match = state
                .account
                .as_deref()
                .is_some_and(|id| id.eq_ignore_ascii_case(peer_id));
            #[cfg(feature = "cordn")]
            let npub_match = state
                .cordn
                .as_ref()
                .is_some_and(|sc| sc.npub.eq_ignore_ascii_case(peer_id));
            #[cfg(not(feature = "cordn"))]
            let npub_match = false;
            acc_match || npub_match
        };

        let mut url = non_empty(explicit_avatar)
            .or_else(|| {
                state
                    .person(peer_id)
                    .and_then(|m| non_empty(m.avatar.as_deref()))
            })
            .or_else(|| {
                state.members.as_ref().and_then(|res| {
                    res.as_ref().ok().and_then(|list| {
                        list.iter()
                            .find(|m| m.id.eq_ignore_ascii_case(peer_id))
                            .and_then(|m| non_empty(m.avatar.as_deref()))
                    })
                })
            });

        if url.is_none() && is_own {
            url = non_empty(state.account_avatar.as_deref());
            #[cfg(feature = "cordn")]
            if url.is_none() {
                url = state
                    .cordn
                    .as_ref()
                    .and_then(|sc| non_empty(sc.own_picture.as_deref()));
            }
        }

        if url.is_none() {
            url = state
                .messages
                .iter()
                .rev()
                .find(|msg| msg.sender.eq_ignore_ascii_case(peer_id))
                .and_then(|msg| non_empty(msg.avatar.as_deref()));
        }

        #[cfg(feature = "cordn")]
        if url.is_none() {
            url = state.cordn.as_ref().and_then(|sc| {
                sc.contacts
                    .iter()
                    .find(|c| c.id.eq_ignore_ascii_case(peer_id))
                    .and_then(|c| non_empty(c.avatar.as_deref()))
            });
        }

        if url.is_none() && !is_own {
            url = non_empty(direct_room_avatar);
        }

        (url, is_own)
    }

    /// Resolves a decoded avatar image for `peer_id` across explicit URL, member directory,
    /// own account metadata, recent messages, Cordn contacts, and DM room metadata.
    pub fn resolve_peer_avatar_image(
        &self,
        peer_id: &str,
        explicit_avatar: Option<&str>,
        direct_room_avatar: Option<&str>,
    ) -> Option<Arc<RenderImage>> {
        let (url, is_own) = Self::resolve_peer_avatar_url(
            &self.app.state,
            peer_id,
            explicit_avatar,
            direct_room_avatar,
        );

        if let Some(resolved) = url
            && let Some(img) = self
                .images
                .get_or_queue(&resolved, &self.app.state.pictures)
        {
            return Some(img);
        }

        if is_own {
            return self.author_avatar.clone();
        }
        None
    }

    pub fn flush_pending_pictures(&mut self, pending: Vec<String>, cx: &mut Context<Self>) {
        if !pending.is_empty() {
            let effects = self.app.dispatch(Action::LoadPictures(pending));
            self.run_effects(effects, cx);
        }
    }

    /// Shows the long message at `ix` whole, or cut short again. Only its
    /// row is measured again, so the rows around it stay where they are.
    pub fn toggle_message_expanded(&mut self, ix: usize, item: &str, cx: &mut Context<Self>) {
        let collapsing = self.expanded_messages.remove(item);
        if !collapsing {
            self.expanded_messages.insert(item.to_owned());
        }
        let list = &self.timeline_list;
        list.remeasure_items(ix..ix + 1);
        // Cut short while its top is scrolled out of sight, it would leave
        // the reader among later messages: its top comes back into view.
        let top = list.logical_scroll_top();
        if collapsing
            && !list.is_following_tail()
            && top.item_ix == ix
            && top.offset_in_item > px(0.0)
        {
            list.scroll_to(ListOffset {
                item_ix: ix,
                offset_in_item: px(0.0),
            });
        }
        cx.notify();
    }

    pub fn record_rendered_timeline_row(&self, ix: usize) -> bool {
        let mut vp = self.timeline_viewport.borrow_mut();
        vp.min_ix = Some(vp.min_ix.map_or(ix, |cur| cur.min(ix)));
        vp.max_ix = Some(vp.max_ix.map_or(ix, |cur| cur.max(ix)));
        if vp.defer_scheduled {
            false
        } else {
            vp.defer_scheduled = true;
            true
        }
    }

    pub fn flush_timeline_layout(&mut self, list: &ListState, cx: &mut Context<Self>) {
        let pending_pics = self.images.take_pending();
        if !pending_pics.is_empty() {
            self.flush_pending_pictures(pending_pics, cx);
        }
        self.flush_pending_expressions(cx);
        let range = {
            let mut vp = self.timeline_viewport.borrow_mut();
            vp.defer_scheduled = false;
            vp.min_ix.take().zip(vp.max_ix.take())
        };
        let Some((min_ix, max_ix)) = range else {
            return;
        };
        let Some(room) = self.app.state.selected.clone() else {
            return;
        };
        let messages = &self.app.state.messages;
        let (Some(first_msg), Some(last_msg)) = (messages.get(min_ix), messages.get(max_ix)) else {
            return;
        };
        let first_item = first_msg.item.clone();
        let last_item = last_msg.item.clone();
        let at_end = list.is_following_tail();
        if at_end && self.app.state.detached {
            // The end of a page isn't the end of the channel. Keep this
            // row anchored when the next page is appended.
            list.pause_following_tail();
        }
        // Rendered rows include 400px of overdraw. Only advance through rows
        // actually scrolled off the top, never ones preloaded below the fold.
        let read_through = if at_end || self.app.state.selected_room().is_none_or(|r| r.unread == 0)
        {
            None
        } else {
            list.logical_scroll_top()
                .item_ix
                .checked_sub(1)
                .and_then(|ix| messages.get(ix))
                .map(|msg| msg.item.clone())
        };
        let key = (
            room,
            first_item.clone(),
            last_item.clone(),
            at_end,
            read_through.clone(),
        );
        {
            let mut vp = self.timeline_viewport.borrow_mut();
            if vp.last_sent.as_ref() == Some(&key) {
                return;
            }
            vp.last_sent = Some(key);
        }
        let items = if first_item == last_item {
            vec![first_item]
        } else {
            vec![first_item, last_item]
        };
        let caught_up = self.app.state.caught_up;
        let effects = self.app.set_visible_messages(items, at_end, read_through);
        if caught_up != self.app.state.caught_up {
            cx.notify();
        }
        self.run_effects(effects, cx);
        // Scrolled up to the oldest loaded: the page before it loads. One
        // that failed loads again only when asked.
        let state = &self.app.state;
        if min_ix == 0
            && !at_end
            && !state.history_start
            && !state.loading_history
            && !state.history_failed
        {
            self.dispatch(Action::Earlier, cx);
        }
    }

    fn send_outgoing_chess(
        &mut self,
        outgoing: anthos_chess::OutgoingChessEvent,
        cx: &mut Context<Self>,
    ) {
        let target_room = self
            .chess_room_id
            .clone()
            .or_else(|| self.app.state.voice.room.clone())
            .or_else(|| self.app.state.selected.clone());
        let Some(room) = target_room else {
            toast_error(
                "No room selected",
                Some("Open a DM or channel to sync Chess moves"),
                cx,
            );
            return;
        };
        let is_sync_pgn = matches!(outgoing.wire, chess_core::ChessWireMessage::SyncPgn { .. });
        let is_invite = matches!(outgoing.wire, chess_core::ChessWireMessage::Invite { .. });

        #[cfg(feature = "cordn")]
        if room.starts_with(hushroom_core::network::CORDN_PREFIX) {
            if self.backend.is_none() {
                return;
            }
            let wire_json = serde_json::to_string(&outgoing.wire).ok();
            let game_id = outgoing.wire.game_id().to_owned();
            self.cordn_cmd(
                chat::CordnCommand::SendChessNip64 {
                    room,
                    pgn: outgoing.pgn,
                    alt: outgoing.alt,
                    game_id,
                    wire_json,
                },
                cx,
            );
            if is_sync_pgn {
                toast_success(
                    "Posted Chess PGN (NIP-64)",
                    Some("Encrypted inside Cordn MLS envelope (kind: 64)"),
                    cx,
                );
            } else if is_invite {
                toast_info(
                    "Started NIP-64 Chess Room",
                    Some("Challenge published to channel"),
                    cx,
                );
            }
            return;
        }

        if let Some(backend) = self.backend.as_ref() {
            let body = outgoing.wire.encode_for_room();
            if backend
                .send(chat::Command::Send {
                    room,
                    body,
                    reply: None,
                    options: chat::SendOptions::default(),
                    files: Vec::new(),
                })
                .is_err()
            {
                toast_error("Chess sync failed", Some("Backend connection closed"), cx);
            } else if is_sync_pgn {
                toast_success("Posted Chess game to room", None::<&str>, cx);
            }
        }
    }

    fn sync_room_chess_timeline(&mut self, cx: &mut Context<Self>) {
        let Some(sel_room) = self.app.state.selected.clone() else {
            return;
        };
        if self.chess_room_id.as_deref() != Some(sel_room.as_str()) {
            return;
        }
        let active_gid = self.active_chess_game_id.clone();
        let own_name = self.own_display_label();
        let mut updates = Vec::new();
        for msg in self.app.state.messages.iter() {
            let newly_seen = self.processed_chess_items.insert(msg.item.clone());
            if !newly_seen || msg.own {
                continue;
            }
            if let Some(ref c) = msg.chess {
                let wire = c
                    .wire_json
                    .as_deref()
                    .and_then(|j| serde_json::from_str::<chess_core::ChessWireMessage>(j).ok());
                if wire.as_ref().is_some_and(|w| w.game_id() == active_gid) {
                    updates.push((c.pgn.clone(), wire, msg.author.clone()));
                }
            } else if let Some(wire) = chess_core::ChessWireMessage::decode_from_room(&msg.body)
                && wire.game_id() == active_gid
            {
                updates.push((String::new(), Some(wire), msg.author.clone()));
            }
        }
        if !updates.is_empty() {
            self.chess_activity.update(cx, |st, cx| {
                for (pgn, wire, author) in updates {
                    st.apply_nip64_envelope(&pgn, wire, &author, &own_name, cx);
                }
            });
        }
    }

    pub fn open_activities_modal(&mut self, room: Option<String>, cx: &mut Context<Self>) {
        self.activities_target_room = room
            .or_else(|| self.app.state.voice.room.clone())
            .or_else(|| self.app.state.selected.clone());
        self.activities_search_input
            .update(cx, |s, cx| s.set_content("", cx));
        self.activities_scroll
            .update(cx, |s, _| s.set_scroll_y_synced(0.0));
        self.activities_modal_open = true;
        cx.notify();
    }

    pub fn launch_chess_activity(&mut self, room: Option<String>, cx: &mut Context<Self>) {
        let target_room = room
            .or_else(|| self.activities_target_room.take())
            .or_else(|| self.app.state.voice.room.clone())
            .or_else(|| self.app.state.selected.clone());
        self.layout.record_recent_activity("chess");
        self.schedule_save_layout(cx);
        self.activities_modal_open = false;
        self.activities_target_room = None;
        let switching_rooms = self.chess_room_id != target_room;
        self.chess_room_id = target_room.clone();
        self.chess_activity_open = true;
        self.call_stage_collapsed = false;

        let own_name = self.own_display_label();
        let active_gid = self.chess_activity.update(cx, |st, cx| {
            if st.game_id == "chess-local" || switching_rooms {
                let ms = hushroom_core::clock::now_ms();
                st.game_id = format!("chess-{ms:x}");
            }
            if st.mode == anthos_chess::GameMode::VsBot {
                let cpu = format!("Anthos CPU ({})", st.bot_skill.label());
                if st.local_color == chess_core::Color::White {
                    st.white_name = own_name.clone();
                    st.black_name = cpu;
                } else {
                    st.white_name = cpu;
                    st.black_name = own_name.clone();
                }
            }
            cx.notify();
            st.game_id.clone()
        });
        self.active_chess_game_id = active_gid;

        if let Some(rid) = target_room
            && self.app.state.selected.as_deref() != Some(rid.as_str())
        {
            self.dispatch(Action::Open(rid), cx);
        } else {
            cx.notify();
        }
    }

    pub fn open_chess_from_nip64(
        &mut self,
        room: String,
        chess: &chat::ChessNip64,
        author: &str,
        own: bool,
        cx: &mut Context<Self>,
    ) {
        self.activities_modal_open = false;
        self.chess_room_id = Some(room.clone());
        self.chess_activity_open = true;
        self.call_stage_collapsed = false;
        let own_name = self.own_display_label();
        let wire = chess
            .wire_json
            .as_deref()
            .and_then(|raw| serde_json::from_str::<chess_core::ChessWireMessage>(raw).ok());
        let active_gid = self.chess_activity.update(cx, |st, cx| {
            if let Some(gid) = chess.game_id.as_deref().filter(|s| !s.trim().is_empty()) {
                st.game_id = gid.to_owned();
            }
            if own && wire.is_some() {
                if !chess.pgn.trim().is_empty() {
                    st.import_pgn(&chess.pgn, cx);
                }
                st.mode = anthos_chess::GameMode::HushroomRoom;
                cx.notify();
            } else {
                st.apply_nip64_envelope(&chess.pgn, wire, author, &own_name, cx);
            }
            st.game_id.clone()
        });
        self.active_chess_game_id = active_gid;
        if self.app.state.selected.as_deref() != Some(room.as_str()) {
            self.dispatch(Action::Open(room), cx);
        } else {
            cx.notify();
        }
    }
}

/// Formats call duration cleanly as `MM:SS` (or `H:MM:SS` over an hour).
pub fn format_elapsed_seconds(secs: u64) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

/// A room's invite link as the invite field and its QR code show it: a web
/// link in the person's chosen style, as the copy button would copy it. With
/// the raw style the instance's own web link stays, so the QR code is still
/// a link a phone camera opens; a bare `cordn1` code is shown as it is.
#[cfg(feature = "cordn")]
pub fn shown_room_invite_link(
    snap: &chat::CordnSnapshot,
    room: &str,
    layout: &crate::ui::layout_prefs::Layout,
) -> Option<String> {
    let link = lookup_room_invite_link(snap, room)?;
    if !link.starts_with("http") || layout.invite_link_style == chat::InviteLinkStyle::Raw {
        return Some(link.to_owned());
    }
    Some(chat::restyle_group_link(
        link,
        layout.invite_link_style,
        Some(layout.invite_link_custom.as_str()),
    ))
}

/// Looks up the generated invite link for a Cordn room ID (`"staircase:<gid>"`)
/// or bare `<gid>` in [`chat::CordnSnapshot::group_links`].
#[cfg(feature = "cordn")]
pub fn lookup_room_invite_link<'a>(snap: &'a chat::CordnSnapshot, room: &str) -> Option<&'a str> {
    snap.group_links
        .get(room)
        .or_else(|| {
            room.strip_prefix("staircase:")
                .and_then(|gid| snap.group_links.get(gid))
        })
        .map(String::as_str)
}

/// The title and detail an error from the core shows as. Most say what
/// couldn't be done and then why ("Couldn't join group: timed out"): the
/// first part is the title. The rest go under a title that claims nothing.
fn error_toast(message: &str) -> (String, Option<String>) {
    match message.split_once(": ") {
        Some((what, why))
            if what.starts_with("Couldn't")
                || what.ends_with(" failed")
                || what.starts_with("Could not") =>
        {
            (what.to_owned(), Some(why.to_owned()))
        }
        _ => ("Something went wrong".to_owned(), Some(message.to_owned())),
    }
}

/// What the composer shows before anything is typed: the open
/// conversation's name.
fn composer_placeholder(state: &hushroom_core::application::AppState) -> SharedString {
    match state.selected_room() {
        Some(room) if room.direct => {
            if cfg!(target_os = "android") {
                format!("Message @{}", room.name).into()
            } else {
                format!(
                    "Message @{} — Enter to send · Shift+Enter for new line",
                    room.name
                )
                .into()
            }
        }
        Some(room) => {
            if cfg!(target_os = "android") {
                format!("Message #{}", room.name).into()
            } else {
                format!(
                    "Message #{} — Enter to send · Shift+Enter for new line",
                    room.name
                )
                .into()
            }
        }
        None => "Write a message...".into(),
    }
}
