//! Persistent window placement, panel widths, voice/keybind/notification/sound
//! settings, and theme preferences stored in `<root>/layout.json`.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::Path,
};

use hushroom_core::cordn_chat::InviteLinkStyle;
use hushroom_core::{
    application::Cosmetics,
    clock,
    sounds::{Sound, SoundSet},
};
use kit::{
    StyleProfile,
    core::{BaseColor, RadiusPreset},
};
use serde::{Deserialize, Serialize};

use super::theme::{self, ClientStyle, CustomTheme};

const LAYOUT_FILE: &str = "layout.json";

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowPlacement {
    pub width: f32,
    pub height: f32,
    pub x: Option<f32>,
    pub y: Option<f32>,
    pub maximized: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputMode {
    #[default]
    VoiceActivity,
    PushToTalk,
}

/// What Enter does in the composer and the message editor, as on
/// cordn.net. Shift+Enter always adds a line; Ctrl+Enter (⌘ on a Mac)
/// always sends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnterKey {
    /// Enter sends where there is a keyboard and adds a line on a touch
    /// screen, where Shift+Enter can't be typed.
    #[default]
    Auto,
    /// Enter always sends.
    Send,
    /// Enter always adds a line.
    Newline,
}

/// Whether this system's only keyboard is likely the one on its screen.
pub const TOUCH_PRIMARY: bool = cfg!(any(target_os = "ios", target_os = "android"));

impl EnterKey {
    pub const ALL: [Self; 3] = [Self::Auto, Self::Send, Self::Newline];

    /// Whether Enter, with these modifiers held, sends here.
    pub fn sends(self, shift: bool, secondary: bool) -> bool {
        enter_key_sends(self, TOUCH_PRIMARY, shift, secondary)
    }
}

/// Whether Enter sends, cordn.net's rule: where a bare Enter sends,
/// Shift+Enter adds a line; where it adds a line, only Ctrl+Enter or ⌘+Enter
/// (`secondary`) sends.
pub fn enter_key_sends(mode: EnterKey, touch_primary: bool, shift: bool, secondary: bool) -> bool {
    let bare_sends = match mode {
        EnterKey::Auto => !touch_primary,
        EnterKey::Send => true,
        EnterKey::Newline => false,
    };
    if bare_sends { !shift } else { secondary }
}

/// How the chats are listed on the left.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SidebarLayout {
    /// A rail of coordinators, each with its channels in categories.
    #[default]
    Coordinators,
    /// One list of every chat: direct messages, then a section for each
    /// folder, then the groups in none. No coordinator rail.
    Sections,
    /// A rail of folders (All, DMs, Groups and each folder) beside the chats
    /// of the one picked. No coordinator rail.
    FolderRail,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageDensity {
    #[default]
    Cozy,
    Compact,
}

/// How much detail desktop notification alerts include.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum NotificationPrivacy {
    /// Full message preview with excerpt and sender.
    #[default]
    FullText,
    /// Author name and "New message" without message text content.
    SenderOnly,
    /// Do not display notification alerts.
    Nothing,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Animate {
    #[default]
    Focused,
    Always,
    Never,
}

/// Complete Anthos Handbook [`BaseColor`] selection (5 Shadcn Classics + 7 Curated Palettes).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnthosBaseChoice {
    #[default]
    Neutral,
    Zinc,
    Slate,
    Stone,
    Gray,
    Catppuccin,
    Solarized,
    TokyoNight,
    Nord,
    Gruvbox,
    RosePine,
    Dracula,
}

impl AnthosBaseChoice {
    pub const ALL: [Self; 12] = [
        Self::Zinc,
        Self::Slate,
        Self::Stone,
        Self::Neutral,
        Self::Gray,
        Self::Catppuccin,
        Self::Solarized,
        Self::TokyoNight,
        Self::Nord,
        Self::Gruvbox,
        Self::RosePine,
        Self::Dracula,
    ];

    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        self.into_base_color().name()
    }

    pub fn is_curated(self) -> bool {
        self.into_base_color().is_curated()
    }

    pub fn into_base_color(self) -> BaseColor {
        match self {
            Self::Neutral => BaseColor::Neutral,
            Self::Zinc => BaseColor::Zinc,
            Self::Slate => BaseColor::Slate,
            Self::Stone => BaseColor::Stone,
            Self::Gray => BaseColor::Gray,
            Self::Catppuccin => BaseColor::Catppuccin,
            Self::Solarized => BaseColor::Solarized,
            Self::TokyoNight => BaseColor::TokyoNight,
            Self::Nord => BaseColor::Nord,
            Self::Gruvbox => BaseColor::Gruvbox,
            Self::RosePine => BaseColor::RosePine,
            Self::Dracula => BaseColor::Dracula,
        }
    }

    #[allow(dead_code)]
    pub fn from_base_color(base: BaseColor) -> Self {
        match base {
            BaseColor::Neutral => Self::Neutral,
            BaseColor::Zinc => Self::Zinc,
            BaseColor::Slate => Self::Slate,
            BaseColor::Stone => Self::Stone,
            BaseColor::Gray => Self::Gray,
            BaseColor::Catppuccin => Self::Catppuccin,
            BaseColor::Solarized => Self::Solarized,
            BaseColor::TokyoNight => Self::TokyoNight,
            BaseColor::Nord => Self::Nord,
            BaseColor::Gruvbox => Self::Gruvbox,
            BaseColor::RosePine => Self::RosePine,
            BaseColor::Dracula => Self::Dracula,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RadiusChoice {
    Sharp,
    Subtle,
    Balanced,
    #[default]
    Default,
    Rounded,
}

impl RadiusChoice {
    pub const ALL: [Self; 5] = [
        Self::Sharp,
        Self::Subtle,
        Self::Balanced,
        Self::Default,
        Self::Rounded,
    ];

    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        self.into_preset().label()
    }

    pub fn short_label(self) -> &'static str {
        self.into_preset().short_label()
    }

    pub fn into_preset(self) -> RadiusPreset {
        match self {
            Self::Sharp => RadiusPreset::Sharp,
            Self::Subtle => RadiusPreset::Subtle,
            Self::Balanced => RadiusPreset::Balanced,
            Self::Default => RadiusPreset::Default,
            Self::Rounded => RadiusPreset::Rounded,
        }
    }

    #[allow(dead_code)]
    pub fn from_preset(preset: RadiusPreset) -> Self {
        match preset {
            RadiusPreset::Sharp => Self::Sharp,
            RadiusPreset::Subtle => Self::Subtle,
            RadiusPreset::Balanced => Self::Balanced,
            RadiusPreset::Default => Self::Default,
            RadiusPreset::Rounded => Self::Rounded,
        }
    }
}

/// Complete Hushroom client configuration persisted in `<root>/layout.json`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    pub sidebar_width: Option<f32>,
    pub aside_width: Option<f32>,
    pub members_width: Option<f32>,
    #[serde(alias = "gif_picker_width")]
    pub picker_width: Option<f32>,
    pub sidebar_collapsed: bool,
    pub sidebar_layout: SidebarLayout,
    pub members_hidden: bool,
    pub profile_panel_hidden: bool,
    pub status_bar_visible: Option<bool>,
    /// Zoom percentage multiplier (e.g. `100.0` = 100%, clamped `75.0..=150.0`).
    pub zoom: Option<f32>,
    pub channels: HashMap<String, String>,
    pub collapsed: HashMap<String, BTreeSet<String>>,
    pub open_folders: BTreeSet<String>,
    pub reactions: HashMap<String, u32>,
    pub show_hidden_channels: bool,
    pub sync_discord_reads: Option<bool>,
    pub show_idle: Option<bool>,
    pub skip_call_prompt: bool,
    pub activity_cards_hidden: bool,
    /// The DMs and groups pinned on this device. With several accounts
    /// saved, [`Self::pinned_by_account`] holds each one's instead, keyed
    /// by npub; this stays only so a folder from before accounts can move
    /// its list to its owner's entry.
    pub pinned: Vec<String>,
    /// Each saved account's pinned DMs and groups, by its npub.
    #[serde(default)]
    pub pinned_by_account: BTreeMap<String, Vec<String>>,
    /// Each saved account's collapsed channel categories, by its npub:
    /// server, then the categories collapsed on it. [`Self::collapsed`]
    /// above is the pre-accounts list kept for the same migration.
    #[serde(default)]
    pub collapsed_by_account: BTreeMap<String, HashMap<String, BTreeSet<String>>>,
    pub twelve_hour_clock: bool,
    pub clock_seconds: bool,
    pub date_format: Option<i32>,
    pub text_size: Option<i32>,
    pub message_density: MessageDensity,
    /// A long message shows cut short, with Show more. On unless turned off.
    pub collapse_long_messages: Option<bool>,
    /// A Nostr note a message links to shows as a card, looked up on
    /// relays. Off, it stays a link and nothing is looked up. On unless
    /// turned off.
    pub embedded_notes: Option<bool>,
    /// What Enter does in the composer and the message editor.
    pub enter_key: EnterKey,
    pub client_style: ClientStyle,
    pub anthos_base: AnthosBaseChoice,
    pub use_anthos_palette: bool,
    pub anthos_dark_mode: Option<bool>,
    pub radius_preset: RadiusChoice,
    #[serde(default)]
    pub style_profile: StyleProfile,
    pub boost_gems: Option<bool>,
    pub strip_tracking: Option<bool>,
    /// Pictures in messages load as they show; off, each waits for its
    /// Load button. On unless turned off.
    pub media_auto_load: Option<bool>,
    /// Profile pictures, group pictures and banners load. On unless turned off.
    pub load_avatars: Option<bool>,
    /// How copied group invite links are presented: cordn.net or
    /// hush.hivetalk.org web link, a custom `cordn-web` prefix, or the
    /// bare `cordn1` code.
    pub invite_link_style: InviteLinkStyle,
    /// Operator-supplied `cordn-web` prefix used when `invite_link_style` is `Custom`.
    pub invite_link_custom: String,
    pub nameplates: Option<bool>,
    pub animate: Animate,
    pub profile_effects: Option<bool>,
    pub decorations: Option<bool>,
    pub moving_cosmetics: Option<bool>,
    pub name_styles: Option<bool>,
    pub server_tags: Option<bool>,
    pub profile_frames: Option<bool>,
    pub unmute_on_join: Option<bool>,
    pub deafen_on_join: bool,
    pub level_voice: Option<bool>,
    pub noise_suppression: hushroom_core::noise::Suppressor,
    pub noise_strength: hushroom_core::noise::Strength,
    pub reduce_room_echo: bool,
    pub windows_microphone_effects: bool,
    pub input_sensitivity: Option<i32>,
    pub input_mode: InputMode,
    pub push_to_talk_key: Option<crate::keybinds::Shortcut>,
    pub push_to_talk_release_delay: Option<u32>,
    pub keybinds: Vec<crate::keybinds::Binding>,
    /// In-app keyboard shortcut overrides, by the action ids in
    /// [`crate::ui::in_app_keys`]: the keystroke the action is bound to, or
    /// "" where the user unbound it. An action missing here keeps its
    /// defaults.
    #[serde(default)]
    pub in_app_keybinds: HashMap<String, String>,
    pub microphone_volume: Option<u8>,
    pub speaker_volume: Option<u8>,
    pub volumes: BTreeMap<String, f32>,
    pub stream_volumes: BTreeMap<String, f32>,
    pub muted_people: BTreeSet<String>,
    pub soundboard_muted_people: BTreeSet<String>,
    pub notifications: Option<bool>,
    pub notification_text: Option<bool>,
    pub notification_privacy: Option<NotificationPrivacy>,
    /// Whether a calendar event about to start is reminded of. On unless
    /// turned off.
    pub event_reminders: Option<bool>,
    pub sound_set: SoundSet,
    pub sound_volume: Option<u8>,
    pub adjust_each_sound: bool,
    pub each_sound: BTreeMap<Sound, u8>,
    pub gpu_rendering: bool,
    pub theme: Option<String>,
    pub custom_themes: Vec<CustomTheme>,
    pub close_to_tray: Option<bool>,
    pub multiple_windows: bool,
    /// Whether to look for a newer release when Hushroom starts, once a
    /// person has said: unset, a release looks and a build from a checkout
    /// does not ([`Layout::checks_for_updates`]). The earlier
    /// `check_for_updates` could not tell "off" from "never asked", so it is
    /// no longer read.
    pub update_check_on_launch: Option<bool>,
    pub update_nightlies: bool,
    pub skipped_update: Option<String>,
    pub announced_update: Option<String>,
    pub system_title_bar: Option<bool>,
    pub window: Option<WindowPlacement>,
    #[serde(default)]
    pub share_resolution: Option<hushroom_core::voice::Resolution>,
    #[serde(default)]
    pub share_fps: Option<u32>,
    #[serde(default)]
    pub share_high_quality: Option<bool>,
    #[serde(default)]
    pub share_max_bitrate_mbps: Option<u32>,
    #[serde(default)]
    pub share_codec: Option<hushroom_core::voice::StreamCodec>,
    #[serde(default)]
    pub share_include_cursor: Option<bool>,
    #[serde(default)]
    pub share_local_mirror: Option<bool>,
    #[serde(default)]
    pub show_non_video_participants: Option<bool>,
    #[serde(default)]
    pub call_chat_width: Option<f32>,
    #[serde(default)]
    pub recent_activities: Option<Vec<String>>,
    #[serde(default)]
    pub chess_board_style: Option<String>,
    #[serde(default)]
    pub chess_piece_style: Option<String>,
    #[serde(default)]
    pub chess_bot_skill: Option<String>,
}

/// Whether an earlier Hushroom used `root`: it holds an account's folder,
/// under its name since 0.0.8 or the one before. Nothing makes that folder
/// before [`Layout::read`] runs; the log file, which is made first, does
/// not count.
fn earlier_install(root: &Path) -> bool {
    root.join("account").exists() || root.join("staircase").is_dir()
}

impl Layout {
    pub fn read(root: &Path) -> Self {
        let saved = std::fs::read(root.join(LAYOUT_FILE)).ok();
        let earlier = earlier_install(root);
        let mut layout = Self::from_saved(saved.as_deref(), earlier);
        if saved.is_none() && !earlier && !root.join("accounts").exists() {
            layout.sidebar_layout = SidebarLayout::FolderRail;
        }
        if saved.is_none() {
            // Keep the defaults chosen on this start even if no settings
            // change and an account is created before the next one.
            layout.write(root);
        }
        layout
    }

    /// The layout saved as `saved`, or this install's first when nothing
    /// is. `earlier_install` says whether `root` was used before.
    ///
    /// An install made since Hushroom became the default starts on
    /// [`theme::DEFAULT`], named, so that it stays on it once saved. One
    /// made before has [`theme::EARLIER_DEFAULT`] unless its owner picked
    /// another, which is what they have been seeing: its layout names no
    /// theme, or it has none, as 0.1.0 wrote it only once a setting changed.
    fn from_saved(saved: Option<&[u8]>, earlier_install: bool) -> Self {
        let mut layout: Self = saved
            .and_then(|bytes| serde_json::from_slice(bytes).ok())
            .unwrap_or_default();
        if layout.theme.is_none() && !layout.use_anthos_palette {
            let start = if saved.is_some() || earlier_install {
                theme::EARLIER_DEFAULT
            } else {
                theme::DEFAULT
            };
            layout.theme = Some(start.id.to_owned());
        }
        if layout.sidebar_width.is_some_and(|w| w < 220.0) {
            layout.sidebar_width = Some(272.0);
        }
        theme::tidy_custom(&mut layout.custom_themes);
        layout
    }

    /// Deletes the custom theme `id`. When it was the one in use, the
    /// default is shown in its place, named: an unset theme reads back as
    /// the earlier default.
    pub fn delete_custom_theme(&mut self, id: &str) {
        self.custom_themes.retain(|c| c.id != id);
        if self.theme.as_deref() == Some(id) {
            self.theme = Some(theme::DEFAULT.id.to_owned());
        }
    }

    pub fn write(&self, root: &Path) {
        if let Err(error) = std::fs::create_dir_all(root) {
            tracing::warn!(%error, "could not create layout directory");
            return;
        }
        match serde_json::to_vec_pretty(self) {
            Ok(json) => {
                let tmp = root.join("layout.json.tmp");
                let dst = root.join(LAYOUT_FILE);
                if let Err(error) =
                    std::fs::write(&tmp, &json).and_then(|()| std::fs::rename(&tmp, &dst))
                {
                    tracing::warn!(%error, "could not save layout preferences");
                }
            }
            Err(error) => tracing::warn!(%error, "could not serialize layout preferences"),
        }
    }

    /// Whether Hushroom looks for a newer release when it starts.
    pub fn checks_for_updates(&self) -> bool {
        self.checks_for_updates_in(crate::build_info::current().channel())
    }

    /// Returns the effective notification privacy mode.
    pub fn effective_notification_privacy(&self) -> NotificationPrivacy {
        if let Some(privacy) = self.notification_privacy {
            return privacy;
        }
        if self.notifications == Some(false) {
            NotificationPrivacy::Nothing
        } else if self.notification_text == Some(false) {
            NotificationPrivacy::SenderOnly
        } else {
            NotificationPrivacy::FullText
        }
    }

    /// A person's choice if they made one. Otherwise a release looks, so
    /// that whoever installed it hears of the next one, and a build from a
    /// checkout does not: it is never offered an update.
    fn checks_for_updates_in(&self, channel: crate::build_info::Channel) -> bool {
        self.update_check_on_launch
            .unwrap_or(channel != crate::build_info::Channel::Development)
    }

    pub fn sidebar_px(&self) -> f32 {
        self.sidebar_width.unwrap_or(272.0).clamp(220.0, 420.0)
    }

    pub fn members_px(&self) -> f32 {
        self.members_width.unwrap_or(272.0).clamp(210.0, 400.0)
    }

    pub fn zoom_pct(&self) -> f32 {
        self.zoom.unwrap_or(100.0).clamp(75.0, 150.0)
    }

    pub fn effective_share_resolution(&self) -> hushroom_core::voice::Resolution {
        self.share_resolution
            .unwrap_or(hushroom_core::voice::Resolution::Source)
    }

    /// What is fetched without being asked for, as the switches in
    /// Settings → Preferences say.
    pub fn media_privacy(&self) -> hushroom_core::chat::MediaPrivacy {
        hushroom_core::chat::MediaPrivacy {
            auto_load: self.media_auto_load.unwrap_or(true),
            avatars: self.load_avatars.unwrap_or(true),
        }
    }

    pub fn effective_share_fps(&self) -> u32 {
        self.share_fps.unwrap_or(60).clamp(15, 60)
    }

    pub fn effective_share_high_quality(&self) -> bool {
        self.share_high_quality.unwrap_or(true)
    }

    pub fn effective_share_bitrate_mbps(&self) -> u32 {
        self.share_max_bitrate_mbps.unwrap_or(15).clamp(2, 25)
    }

    pub fn effective_share_codec(&self) -> hushroom_core::voice::StreamCodec {
        self.share_codec
            .unwrap_or(hushroom_core::voice::StreamCodec::Vp8)
    }

    pub fn effective_share_include_cursor(&self) -> bool {
        self.share_include_cursor.unwrap_or(true)
    }

    pub fn effective_share_local_mirror(&self) -> bool {
        self.share_local_mirror.unwrap_or(true)
    }

    pub fn effective_show_non_video_participants(&self) -> bool {
        self.show_non_video_participants.unwrap_or(true)
    }

    pub fn effective_call_chat_px(&self) -> f32 {
        self.call_chat_width.unwrap_or(360.0).clamp(280.0, 560.0)
    }

    pub fn effective_recent_activities(&self) -> Vec<String> {
        self.recent_activities
            .clone()
            .unwrap_or_else(|| vec!["chess".to_owned()])
    }

    pub fn record_recent_activity(&mut self, id: &str) {
        let mut list = self.effective_recent_activities();
        list.retain(|existing| existing != id);
        list.insert(0, id.to_owned());
        if list.len() > 8 {
            list.truncate(8);
        }
        self.recent_activities = Some(list);
    }

    pub fn show_status_bar(&self) -> bool {
        self.status_bar_visible.unwrap_or(true)
    }

    pub fn anthos_is_dark(&self) -> bool {
        self.anthos_dark_mode.unwrap_or(true)
    }

    pub fn sensitivity(&self) -> i32 {
        self.input_sensitivity
            .unwrap_or(hushroom_core::noise::DEFAULT_SENSITIVITY as i32)
            .clamp(-80, 0)
    }

    pub fn release_delay(&self) -> u32 {
        self.push_to_talk_release_delay
            .unwrap_or(hushroom_core::push_to_talk::DEFAULT_RELEASE_DELAY)
            .min(hushroom_core::push_to_talk::MOST_RELEASE_DELAY)
    }

    pub fn mic_vol(&self) -> u8 {
        self.microphone_volume.unwrap_or(100).min(200)
    }

    pub fn speaker_vol(&self) -> u8 {
        self.speaker_volume.unwrap_or(100).min(200)
    }

    pub fn sound_vol(&self) -> u8 {
        self.sound_volume.unwrap_or(100).min(200)
    }

    #[allow(dead_code)]
    pub fn cosmetics(&self) -> Cosmetics {
        let d = Cosmetics::default();
        Cosmetics {
            effects: self.profile_effects.unwrap_or(d.effects),
            decorations: self.decorations.unwrap_or(d.decorations),
            moving: self.moving_cosmetics.unwrap_or(d.moving),
            name_styles: self.name_styles.unwrap_or(d.name_styles),
            server_tags: self.server_tags.unwrap_or(d.server_tags),
            frames: self.profile_frames.unwrap_or(d.frames),
        }
    }

    pub fn apply_clock(&self) {
        clock::set_date_format(self.date_format.and_then(|idx| {
            clock::DateFormat::ALL
                .get(usize::try_from(idx).ok()?)
                .copied()
        }));
        clock::set_twelve_hour_clock(self.twelve_hour_clock);
    }

    pub fn apply_audio(&self) {
        hushroom_core::volume::set_microphone(hushroom_core::volume::from_slider(f32::from(
            self.mic_vol(),
        )));
        hushroom_core::volume::set_speakers(hushroom_core::volume::from_slider(f32::from(
            self.speaker_vol(),
        )));
        hushroom_core::noise::set_sensitivity(self.sensitivity() as f32);
        hushroom_core::noise::set(self.noise_suppression);
        hushroom_core::noise::set_strength(self.noise_strength);
        hushroom_core::noise::set_dereverb(self.reduce_room_echo);
        hushroom_core::leveling::set_enabled(self.level_voice.unwrap_or(true));
        hushroom_core::set_windows_effects(self.windows_microphone_effects);
        hushroom_core::push_to_talk::set_on(self.input_mode == InputMode::PushToTalk);
        hushroom_core::push_to_talk::set_release_delay(self.release_delay());
    }

    pub fn watched_keybinds(&self) -> Vec<crate::keybinds::Watched> {
        let talking = self.input_mode == InputMode::PushToTalk;
        let talk = self
            .push_to_talk_key
            .iter()
            .filter(|_| talking)
            .map(|keys| crate::keybinds::Watched {
                id: crate::keybinds::TALK_SHORTCUT.to_owned(),
                action: crate::keybinds::Action::PushToTalk,
                keys: keys.clone(),
            });
        let others = self.keybinds.iter().filter_map(|binding| {
            let keys = binding.keys.clone()?;
            match binding.action {
                crate::keybinds::Action::Unassigned => None,
                crate::keybinds::Action::PushToTalk if !talking => None,
                action => Some(crate::keybinds::Watched {
                    id: binding.shortcut_id(),
                    action,
                    keys,
                }),
            }
        });
        talk.chain(others).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build_info::Channel;

    #[test]
    fn a_new_install_starts_on_the_hushroom_theme_and_stays_on_it() {
        let new = Layout::from_saved(None, false);
        assert_eq!(new.theme.as_deref(), Some(theme::DEFAULT.id));
        assert_eq!(theme::DEFAULT.id, "hushroom");
        let (palette, _, name) = theme::resolve_layout_themes(&new);
        assert_eq!(palette, theme::DEFAULT.palette);
        assert_eq!(name, "Hushroom");

        // Saved and read again, it is still Hushroom: the name is written,
        // so the next start doesn't take it for an earlier install.
        let saved = serde_json::to_vec(&new).unwrap();
        let again = Layout::from_saved(Some(&saved), true);
        assert_eq!(again.theme.as_deref(), Some("hushroom"));
    }

    #[test]
    fn a_new_install_starts_with_folder_rail_and_keeps_it() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(
            Layout::read(root.path()).sidebar_layout,
            SidebarLayout::FolderRail
        );
        std::fs::create_dir(root.path().join("accounts")).unwrap();
        assert_eq!(
            Layout::read(root.path()).sidebar_layout,
            SidebarLayout::FolderRail
        );
    }

    #[test]
    fn an_existing_install_keeps_its_sidebar_layout() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("accounts")).unwrap();
        assert_eq!(
            Layout::read(root.path()).sidebar_layout,
            SidebarLayout::Coordinators
        );
        for (saved, expect) in [
            (&b"{}"[..], SidebarLayout::Coordinators),
            (
                &br#"{"sidebar_layout":"sections"}"#[..],
                SidebarLayout::Sections,
            ),
        ] {
            std::fs::write(root.path().join(LAYOUT_FILE), saved).unwrap();
            assert_eq!(Layout::read(root.path()).sidebar_layout, expect);
        }
    }

    #[test]
    fn an_earlier_install_that_never_picked_a_theme_keeps_yap() {
        // What 0.1.1 and earlier save for someone who never picked one.
        for saved in [
            &b"{}"[..],
            br#"{"theme": null, "use_anthos_palette": false}"#,
        ] {
            let layout = Layout::from_saved(Some(saved), true);
            assert_eq!(layout.theme.as_deref(), Some("yap"));
            let (palette, _, _) = theme::resolve_layout_themes(&layout);
            assert_eq!(palette, theme::YAP.palette);
        }
    }

    #[test]
    fn an_earlier_install_without_a_layout_keeps_yap() {
        // 0.1.0 wrote layout.json only once a setting changed: an account
        // that changed none has its folder and no layout.
        let layout = Layout::from_saved(None, true);
        assert_eq!(layout.theme.as_deref(), Some("yap"));

        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("hushroom.log"), b"").unwrap();
        assert!(
            !earlier_install(root.path()),
            "the log is made before the layout is read"
        );
        std::fs::create_dir(root.path().join("account")).unwrap();
        assert!(earlier_install(root.path()));
        let read = Layout::read(root.path());
        assert_eq!(read.theme.as_deref(), Some("yap"));
        // Written at once, so the next start reads the same.
        let saved = std::fs::read(root.path().join(LAYOUT_FILE)).unwrap();
        assert_eq!(
            Layout::from_saved(Some(&saved), true).theme.as_deref(),
            Some("yap")
        );

        let before = tempfile::tempdir().unwrap();
        std::fs::create_dir(before.path().join("staircase")).unwrap();
        assert!(earlier_install(before.path()));
    }

    #[test]
    fn a_new_install_writes_its_theme_before_an_account_is_made() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(Layout::read(root.path()).theme.as_deref(), Some("hushroom"));
        // Signing in makes the account's folder; the next start still has
        // the theme this one chose.
        std::fs::create_dir(root.path().join("account")).unwrap();
        assert_eq!(Layout::read(root.path()).theme.as_deref(), Some("hushroom"));
    }

    #[test]
    fn deleting_the_custom_theme_in_use_shows_the_default_by_name() {
        let custom: CustomTheme = serde_json::from_str(
            r#"{"id": "custom:1", "name": "Mine", "base": "yap", "colours": {}}"#,
        )
        .unwrap();
        let mut layout = Layout {
            theme: Some("custom:1".to_owned()),
            custom_themes: vec![
                custom.clone(),
                CustomTheme {
                    id: "custom:2".to_owned(),
                    ..custom
                },
            ],
            ..Layout::default()
        };
        layout.delete_custom_theme("custom:2");
        assert_eq!(layout.theme.as_deref(), Some("custom:1"));
        assert_eq!(layout.custom_themes.len(), 1);
        layout.delete_custom_theme("custom:1");
        assert!(layout.custom_themes.is_empty());
        assert_eq!(layout.theme.as_deref(), Some("hushroom"));
        // Saved and read again, it stays Hushroom.
        let saved = serde_json::to_vec(&layout).unwrap();
        assert_eq!(
            Layout::from_saved(Some(&saved), true).theme.as_deref(),
            Some("hushroom")
        );
    }

    #[test]
    fn a_chosen_theme_is_kept() {
        for id in ["nord", "yap", "sakura", "hushroom-light", "custom:2"] {
            let saved = format!(r#"{{"theme": "{id}"}}"#);
            let layout = Layout::from_saved(Some(saved.as_bytes()), true);
            assert_eq!(layout.theme.as_deref(), Some(id));
        }
        // A palette from the Anthos list is a choice too, and names no theme.
        let anthos = Layout::from_saved(
            Some(br#"{"theme": null, "use_anthos_palette": true, "anthos_base": "nord"}"#),
            true,
        );
        assert!(anthos.use_anthos_palette);
        assert_eq!(anthos.theme, None);
    }

    #[test]
    fn enter_follows_the_chosen_rule_on_any_device() {
        for touch in [false, true] {
            // Enter always sends: Shift+Enter adds a line, everywhere.
            assert!(enter_key_sends(EnterKey::Send, touch, false, false));
            assert!(!enter_key_sends(EnterKey::Send, touch, true, false));
            assert!(enter_key_sends(EnterKey::Send, touch, false, true));
            // Enter adds a line: only Ctrl or ⌘ with it sends.
            assert!(!enter_key_sends(EnterKey::Newline, touch, false, false));
            assert!(!enter_key_sends(EnterKey::Newline, touch, true, false));
            assert!(enter_key_sends(EnterKey::Newline, touch, false, true));
        }
    }

    #[test]
    fn automatic_enter_sends_with_a_keyboard_and_adds_a_line_on_a_touch_screen() {
        assert!(enter_key_sends(EnterKey::Auto, false, false, false));
        assert!(!enter_key_sends(EnterKey::Auto, false, true, false));
        assert!(!enter_key_sends(EnterKey::Auto, true, false, false));
        assert!(enter_key_sends(EnterKey::Auto, true, false, true));
        // A computer has a keyboard: unset, Enter sends, as before.
        let unset = Layout::default();
        assert_eq!(unset.enter_key, EnterKey::Auto);
        if !TOUCH_PRIMARY {
            assert!(unset.enter_key.sends(false, false));
        }
    }

    #[test]
    fn the_chat_display_switches_are_on_until_turned_off_and_are_kept() {
        let unset: Layout = serde_json::from_str("{}").unwrap();
        // 0.1.0 saved a Show reactions switch, which is gone: a file that
        // has it still reads.
        let old: Layout =
            serde_json::from_str(r#"{"show_reactions": false, "embedded_notes": false}"#).unwrap();
        assert_eq!(old.embedded_notes, Some(false));
        assert_eq!(unset.collapse_long_messages, None);
        assert_eq!(unset.embedded_notes, None);
        let chosen = Layout {
            collapse_long_messages: Some(false),
            enter_key: EnterKey::Newline,
            ..Layout::default()
        };
        let read: Layout = serde_json::from_str(&serde_json::to_string(&chosen).unwrap()).unwrap();
        assert_eq!(read.collapse_long_messages, Some(false));
        assert_eq!(read.enter_key, EnterKey::Newline);
    }

    #[test]
    fn a_release_looks_for_updates_until_a_person_says_otherwise() {
        let unset = Layout::default();
        assert!(unset.checks_for_updates_in(Channel::Stable));
        assert!(unset.checks_for_updates_in(Channel::Nightly));
        assert!(unset.checks_for_updates_in(Channel::Prerelease));
        // A build from a checkout is never offered an update, so it does
        // not ask for the list.
        assert!(!unset.checks_for_updates_in(Channel::Development));

        let off = Layout {
            update_check_on_launch: Some(false),
            ..Layout::default()
        };
        assert!(!off.checks_for_updates_in(Channel::Stable));
        let on = Layout {
            update_check_on_launch: Some(true),
            ..Layout::default()
        };
        assert!(on.checks_for_updates_in(Channel::Development));
    }

    #[test]
    fn a_choice_about_updates_is_kept_and_the_earlier_switch_is_not_read() {
        // What 0.0.7 and earlier saved: off there meant "never asked" for
        // nearly everyone, so it does not count as a choice.
        let earlier: Layout = serde_json::from_str(r#"{"check_for_updates": false}"#).unwrap();
        assert_eq!(earlier.update_check_on_launch, None);
        assert!(earlier.checks_for_updates_in(Channel::Stable));

        let off = Layout {
            update_check_on_launch: Some(false),
            ..Layout::default()
        };
        let saved = serde_json::to_string(&off).unwrap();
        let read: Layout = serde_json::from_str(&saved).unwrap();
        assert_eq!(read.update_check_on_launch, Some(false));
        assert!(!read.checks_for_updates_in(Channel::Stable));
    }
}
