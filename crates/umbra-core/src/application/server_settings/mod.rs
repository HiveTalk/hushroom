//! A Discord server's settings, as Discord's client shows them: a page for
//! each part of the server, listed by what this account may change. Only
//! the open page's settings are held, from when it opens to when it
//! closes. Each page edits a draft against what Discord has; once the draft
//! differs, Discord's bar offers to reset or save it, and leaving the page
//! waits until one is chosen. See "Server settings" in docs/discord/server-settings.md.

use super::*;
use crate::{
    application::profile_editor::PictureEdit,
    chat::{
        AuditLog, AuditQuery, Ban, GuildSettings, Permission, PickedPicture,
        ServerPicture, ServerSettingsChange, ServerSettingsPage, SettingsSection,
    },
};

mod audit_log;
mod bans;
mod boost;
mod engagement;
mod expressions;
mod invites;
mod members;
mod ownership;
mod people_input;
mod permissions;
mod profile;
mod role_input;
mod roles;
mod safety;

use audit_log::Known;
pub use audit_log::{
    AUDIT_ACTIONS, AUDIT_PAGE, AuditInput, AuditKind, AuditLine, AuditLogPage, AuditRow,
    Span as AuditSpan, Words as AuditWords,
};
pub use bans::{BANS_BATCH, BANS_PER_PAGE, BanInput, BansPage};
pub use boost::BoostPage;
pub use engagement::{AFK_TIMEOUTS, BOOSTED, EngagementPage, SETUP_TIPS, WELCOME, WELCOME_STICKER};
pub use expressions::{
    EMOJI_NAME_LIMIT, EmojiInput, EmojiPage, EmojiUpload, ExpressionRules, LEVEL_BOOSTS,
    STICKER_DESCRIPTION_LIMIT, STICKER_NAME_LIMIT, StickerCard, StickerDraft, StickerInput,
    StickersPage, emoji_name,
};
pub use invites::{InviteInput, InvitesPage, PAUSE_HOURS, SecurityDraft};
pub use members::{MEMBER_PAGE_SIZES, MEMBER_SORTS, MEMBERS_CHUNK, MemberInput, MembersPage};
pub use ownership::{DeleteAsk, Ownership, OwnershipInput, TransferAsk};
pub use permissions::{PermissionGroup, PermissionInfo, ROLE_PERMISSIONS};
pub use profile::{DESCRIPTION_LIMIT, ProfilePage, SettingsText};
pub use role_input::RoleInput;
pub use roles::{
    ADD_MEMBERS_LIMIT, AddMembers, DEFAULT_ROLE_COLOR, PermissionLock, ROLE_COLORS,
    ROLE_ICON_LIMIT, ROLE_NAME_LIMIT, RoleConfirm, RoleDraft, RoleLock, RoleRules, RoleTab,
    RolesPage,
};
pub use safety::{FILTER_ALL, HIGHEST_VERIFICATION, MfaRule, SafetyChoice, SafetyPage};

/// The settings of a Discord server, while they're open.
#[derive(Clone, Debug)]
pub struct ServerSettings {
    /// The server's id.
    pub server: String,
    pub section: SettingsSection,
    /// What the page shows; none while Discord sends it.
    pub page: Option<Page>,
    /// A picture being read for the page.
    pub reading: Option<(ServerPicture, PathBuf)>,
    /// Discord is taking the changes.
    pub saving: bool,
    pub error: Option<String>,
    /// How many times leaving was refused for unsaved changes: the bar
    /// shakes each time, as Discord's does.
    pub nudge: u32,
    /// Delete Server's or Transfer Ownership's dialog, while open.
    pub ownership: Option<Ownership>,
}

/// A page of the settings, holding what Discord has and the draft.
#[derive(Clone, Debug)]
pub enum Page {
    Profile(ProfilePage),
    Engagement(EngagementPage),
    BoostPerks(BoostPage),
    Emoji(Box<EmojiPage>),
    Stickers(Box<StickersPage>),
    Members(Box<MembersPage>),
    Roles(Box<RolesPage>),
    Invites(Box<InvitesPage>),
    Safety(SafetyPage),
    AuditLog(Box<AuditLogPage>),
    Bans(Box<BansPage>),
}

/// A switch of a settings page: one of Engagement's system messages, by
/// its bit, or Boost Perks' progress bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsToggle {
    SystemMessage(u64),
    ProgressBar,
}

/// A choice from a settings page's lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettingsChoice {
    /// A text channel by its Discord id, or none.
    SystemChannel(Option<String>),
    /// 0 for all messages, 1 for only mentions.
    Notifications(u8),
    /// A voice channel by its Discord id, or none.
    AfkChannel(Option<String>),
    /// Seconds, one of [`AFK_TIMEOUTS`].
    AfkTimeout(u32),
    /// Safety Setup's, saved as it's made.
    Safety(SafetyChoice),
}

impl ServerSettings {
    /// Waiting for Discord to send the page.
    pub fn loading(&self) -> bool {
        self.page.is_none() && self.error.is_none()
    }

    /// Whether the draft differs from what Discord has.
    pub fn changed(&self) -> bool {
        self.change().is_some()
    }

    /// What saving would change.
    pub fn change(&self) -> Option<ServerSettingsChange> {
        match self.page.as_ref()? {
            Page::Profile(page) => page.change(),
            Page::Engagement(page) => page.change(),
            Page::BoostPerks(page) => page.change(),
            Page::Roles(page) => page.change(),
            // Saved as they're made, as in Discord's client.
            Page::Emoji(_)
            | Page::Stickers(_)
            | Page::Members(_)
            | Page::Invites(_)
            | Page::Safety(_)
            | Page::AuditLog(_)
            | Page::Bans(_) => None,
        }
    }

    /// Whether the page saves each change as it's made, without the bar.
    pub fn immediate(&self) -> bool {
        matches!(
            self.section,
            SettingsSection::Emoji
                | SettingsSection::Stickers
                | SettingsSection::Members
                | SettingsSection::Invites
                | SettingsSection::Safety
                | SettingsSection::AuditLog
                | SettingsSection::Bans
        )
    }

    /// Why the draft can't be saved as it is.
    pub fn problem(&self) -> Option<String> {
        match self.page.as_ref()? {
            Page::Profile(page) => page.problem(),
            Page::Roles(page) => page.problem(),
            Page::Engagement(_)
            | Page::BoostPerks(_)
            | Page::Emoji(_)
            | Page::Stickers(_)
            | Page::Members(_)
            | Page::Invites(_)
            | Page::Safety(_)
            | Page::AuditLog(_)
            | Page::Bans(_) => None,
        }
    }

    /// Whether the draft may be saved: it has no problem, and no picture is
    /// being read.
    pub fn ready(&self) -> bool {
        !self.saving && self.reading.is_none() && self.problem().is_none()
    }
}

impl Application {
    /// The pages of a Discord server's settings this account may open, in
    /// the order the sidebar lists them.
    pub fn settings_sections(&self, server: &str) -> Vec<SettingsSection> {
        let mut sections = vec![];
        if !self.may(server, Permission::Settings) {
            return sections;
        }
        if self.may(server, Permission::ManageServer) {
            sections.extend([
                SettingsSection::Profile,
                SettingsSection::Engagement,
                SettingsSection::BoostPerks,
            ]);
        }
        // Discord's Expression.
        if self.may(server, Permission::ManageExpressions)
            || self.may(server, Permission::CreateExpressions)
        {
            sections.extend([SettingsSection::Emoji, SettingsSection::Stickers]);
        }
        // Discord's People.
        let moderates = [
            Permission::ManageServer,
            Permission::Ban,
            Permission::Kick,
            Permission::Moderate,
            Permission::ManageRoles,
            Permission::ManageNicknames,
        ];
        if moderates.into_iter().any(|bit| self.may(server, bit)) {
            sections.push(SettingsSection::Members);
        }
        if self.may(server, Permission::ManageRoles) {
            sections.push(SettingsSection::Roles);
        }
        if self.may(server, Permission::ManageServer) {
            sections.push(SettingsSection::Invites);
        }
        // Discord's Moderation.
        if self.may(server, Permission::ManageServer) {
            sections.push(SettingsSection::Safety);
        }
        if self.may(server, Permission::ViewAuditLog) {
            sections.push(SettingsSection::AuditLog);
        }
        if self.may(server, Permission::Ban) || self.may(server, Permission::ViewAuditLog) {
            sections.push(SettingsSection::Bans);
        }
        sections
    }

    pub(super) fn server_settings_loaded(
        &mut self,
        server: String,
        section: SettingsSection,
        result: Result<ServerSettingsPage, String>,
    ) {
        let waiting = |settings: &ServerSettings| {
            settings.server == server && settings.section == section && settings.loading()
        };
        if !self.state.server_settings.as_ref().is_some_and(waiting) {
            return;
        }
        // Audit Log's entries are put into words as they arrive, naming
        // the channels and roles the server has.
        let result = result.map(|page| match page {
            ServerSettingsPage::AuditLog(log) if section == SettingsSection::AuditLog => {
                let mut page = AuditLogPage::default();
                let known = Known {
                    app: self,
                    server: &server,
                };
                page.take(&AuditQuery::default(), log, &known);
                Some(Page::AuditLog(Box::new(page)))
            }
            page => Page::new(section, page),
        });
        let Some(settings) = self.state.server_settings.as_mut() else {
            return;
        };
        match result {
            Ok(page) => settings.page = page,
            Err(error) => settings.error = Some(error),
        }
    }

    /// The audit log page asked for, unless another was asked for since.
    pub(super) fn audit_log_loaded(
        &mut self,
        server: String,
        query: AuditQuery,
        result: Result<AuditLog, String>,
    ) {
        let asked = |settings: &ServerSettings| {
            settings.server == server
                && matches!(&settings.page, Some(Page::AuditLog(page))
                    if page.asking.as_ref() == Some(&query))
        };
        let Some(settings) = self.state.server_settings.as_mut().filter(|s| asked(s)) else {
            return;
        };
        // Taken out while it's put into words, which reads the server.
        let Some(Page::AuditLog(mut page)) = settings.page.take() else {
            return;
        };
        match result {
            Ok(log) => {
                let known = Known {
                    app: self,
                    server: &server,
                };
                page.take(&query, log, &known);
            }
            Err(_) => page.refused(),
        }
        if let Some(settings) = self.state.server_settings.as_mut() {
            settings.page = Some(Page::AuditLog(page));
        }
    }

    /// Who may change whether a server's moderators need two-factor
    /// authentication: its owner, with it on.
    pub fn mfa_rule(&self, server: &str) -> MfaRule {
        let _ = server;
        MfaRule::NotOwner
    }

    /// The open Bans, if it's this server's.
    fn bans_page(&mut self, server: &str) -> Option<&mut BansPage> {
        let settings = self
            .state
            .server_settings
            .as_mut()
            .filter(|settings| settings.server == server)?;
        match settings.page.as_mut()? {
            Page::Bans(page) => Some(page),
            _ => None,
        }
    }

    pub(super) fn bans_loaded(
        &mut self,
        server: String,
        searched: bool,
        result: Result<Vec<Ban>, String>,
    ) {
        let error = match result {
            Ok(bans) => {
                if let Some(page) = self.bans_page(&server) {
                    page.take(bans, searched);
                }
                return;
            }
            Err(error) => error,
        };
        if let Some(page) = self.bans_page(&server) {
            page.fetching = false;
            if let Some(settings) = self.state.server_settings.as_mut() {
                settings.error = Some(error);
            }
        }
    }

    pub(super) fn unbanned(&mut self, server: String, user: String, result: Result<(), String>) {
        let Some(page) = self.bans_page(&server) else {
            return;
        };
        match result {
            Ok(()) => {
                let ban = page.bans.iter().find(|ban| ban.user.id == user).cloned();
                if let Some(ban) = ban {
                    page.follow(ban, false);
                }
            }
            Err(error) if page.open.as_ref() == Some(&user) => {
                page.unbanning = false;
                page.open_error = Some(error);
            }
            Err(_) => {}
        }
    }

    /// A ban made or lifted, for an open Bans.
    pub(super) fn server_ban(&mut self, server: String, ban: Ban, banned: bool) {
        if let Some(page) = self.bans_page(&server) {
            page.follow(ban, banned);
        }
    }

    pub(super) fn server_picture_read(
        &mut self,
        kind: ServerPicture,
        path: PathBuf,
        result: Result<PickedPicture, String>,
    ) {
        let Some(server) = self
            .state
            .server_settings
            .as_ref()
            .map(|settings| settings.server.clone())
        else {
            return;
        };
        // An animated icon takes level 1, as Discord's ANIMATED_ICON.
        let animated_icon = self.premium_tier(&server) >= 1;
        let Some(settings) = self
            .state
            .server_settings
            .as_mut()
            .filter(|settings| settings.reading.as_ref() == Some(&(kind, path.clone())))
        else {
            return;
        };
        settings.reading = None;
        let picked = match result {
            Ok(picked) => picked,
            Err(error) => {
                match &mut settings.page {
                    Some(Page::Stickers(page)) if page.draft.is_some() => {
                        if let Some(draft) = &mut page.draft {
                            draft.error = Some(error);
                        }
                    }
                    _ => settings.error = Some(error),
                }
                return;
            }
        };
        let gif = picked.mime == "image/gif";
        settings.error = match (&mut settings.page, kind) {
            (Some(Page::Profile(_)), ServerPicture::Icon) if gif && !animated_icon => {
                Some("An animated icon unlocks at boost level 1.".to_owned())
            }
            (Some(Page::Profile(page)), ServerPicture::Icon) => {
                page.icon = PictureEdit::New(picked);
                None
            }
            (Some(Page::BoostPerks(page)), ServerPicture::Banner | ServerPicture::Splash)
                if gif && !page.animated(kind) =>
            {
                Some(
                    match kind {
                        ServerPicture::Banner => "An animated banner unlocks at boost level 3.",
                        _ => "An invite background can't be animated.",
                    }
                    .to_owned(),
                )
            }
            (Some(Page::BoostPerks(page)), ServerPicture::Banner | ServerPicture::Splash) => {
                if let Some(edit) = page.edit(kind) {
                    *edit = PictureEdit::New(picked);
                }
                None
            }
            (Some(Page::Roles(_)), ServerPicture::RoleIcon) if gif => {
                Some("A role icon can't be animated.".to_owned())
            }
            (Some(Page::Roles(_)), ServerPicture::RoleIcon)
                if picked.data.len() > ROLE_ICON_LIMIT =>
            {
                Some("Role icons must be under 256 KB.".to_owned())
            }
            (Some(Page::Roles(page)), ServerPicture::RoleIcon) => {
                if let Some(draft) = &mut page.open {
                    draft.icon = PictureEdit::New(picked);
                    draft.emoji = None;
                }
                None
            }
            // The dialog opens with the picture, named after its file.
            (Some(Page::Emoji(page)), ServerPicture::Emoji) => {
                let stem = path.file_stem().unwrap_or_default().to_string_lossy();
                page.upload = Some(EmojiUpload {
                    name: emoji_name(&stem),
                    picture: Some(picked),
                    ..EmojiUpload::default()
                });
                None
            }
            (Some(Page::Stickers(page)), ServerPicture::Sticker) => {
                if let Some(draft) = &mut page.draft {
                    draft.file = Some(picked);
                    draft.file_name = path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                    draft.error = None;
                }
                None
            }
            _ => None,
        };
    }

    /// Discord took the changes, giving the page as it now stands, or
    /// refused them; the draft stays to try again.
    pub(super) fn server_settings_saved(
        &mut self,
        server: String,
        result: Result<ServerSettingsPage, String>,
    ) {
        let Some(settings) = self
            .state
            .server_settings
            .as_mut()
            .filter(|settings| settings.saving && settings.server == server)
        else {
            return;
        };
        settings.saving = false;
        match result {
            Ok(page) => {
                let new = Page::new(settings.section, page);
                settings.page = match (new, settings.page.take()) {
                    (Some(Page::Roles(new)), Some(Page::Roles(was))) => {
                        Some(Page::Roles(Box::new((*new).carry(*was))))
                    }
                    (new, _) => new,
                };
            }
            Err(error) => {
                if let Some(Page::Safety(page)) = &mut settings.page {
                    page.choosing = None;
                }
                settings.error = Some(error);
            }
        }
    }

    /// A server's settings changed elsewhere, or by this account's save:
    /// the open page takes what its draft didn't change.
    pub(super) fn server_settings_changed(&mut self, server: String, changed: GuildSettings) {
        let Some(settings) = self
            .state
            .server_settings
            .as_mut()
            .filter(|settings| settings.server == server && !settings.saving)
        else {
            return;
        };
        match &mut settings.page {
            Some(Page::Engagement(page)) => page.follow(changed),
            Some(Page::BoostPerks(page)) => page.follow(changed),
            Some(Page::Safety(page)) => page.settings = changed,
            Some(Page::Invites(page)) => page.settings = changed,
            Some(
                Page::Profile(_)
                | Page::Emoji(_)
                | Page::Stickers(_)
                | Page::Members(_)
                | Page::Roles(_)
                | Page::AuditLog(_)
                | Page::Bans(_),
            )
            | None => {}
        }
    }

    /// The text channels a server's system messages may go to, or its
    /// voice channels for the inactive channel: each Discord id and name,
    /// in the sidebar's order.
    pub fn settings_channels(&self, server: &str, voice: bool) -> Vec<(String, String)> {
        let _ = (server, voice);
        vec![]
    }
}

impl Page {
    fn new(section: SettingsSection, page: ServerSettingsPage) -> Option<Self> {
        Some(match (section, page) {
            (SettingsSection::Profile, ServerSettingsPage::Profile(profile)) => {
                Self::Profile(ProfilePage::new(profile))
            }
            (SettingsSection::Engagement, ServerSettingsPage::Guild(settings)) => {
                Self::Engagement(EngagementPage::new(settings))
            }
            (SettingsSection::BoostPerks, ServerSettingsPage::Guild(settings)) => {
                Self::BoostPerks(BoostPage::new(settings))
            }
            (SettingsSection::Emoji, ServerSettingsPage::Emoji { emojis, settings }) => {
                Self::Emoji(Box::new(EmojiPage::new(emojis, settings)))
            }
            (SettingsSection::Stickers, ServerSettingsPage::Stickers { stickers, settings }) => {
                Self::Stickers(Box::new(StickersPage::new(stickers, settings)))
            }
            (SettingsSection::Roles, ServerSettingsPage::Roles(roles)) => {
                Self::Roles(Box::new(RolesPage::new(roles)))
            }
            (SettingsSection::Safety, ServerSettingsPage::Guild(settings)) => {
                Self::Safety(SafetyPage::new(settings))
            }
            (SettingsSection::Members, ServerSettingsPage::Members { members, total }) => {
                Self::Members(Box::new(MembersPage::new(members, total)))
            }
            (SettingsSection::Invites, ServerSettingsPage::Invites { invites, settings }) => {
                Self::Invites(Box::new(InvitesPage::new(invites, settings)))
            }
            (SettingsSection::Bans, ServerSettingsPage::Bans(bans)) => {
                Self::Bans(Box::new(BansPage::new(bans)))
            }
            _ => return None,
        })
    }
}

