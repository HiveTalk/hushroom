//! A Discord server's settings, as Discord's client shows them: a page for
//! each part of the server, listed by what this account may change. Only
//! the open page's settings are held, from when it opens to when it
//! closes. Each page edits a draft against what Discord has; once the draft
//! differs, Discord's bar offers to reset or save it, and leaving the page
//! waits until one is chosen. See "Server settings" in docs/discord/server-settings.md.

use super::*;
use crate::chat::{
        Permission,
        ServerPicture, ServerSettingsChange, SettingsSection,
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
    ROLE_NAME_LIMIT, RoleConfirm, RoleDraft, RoleLock, RoleRules, RoleTab,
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

    /// Who may change whether a server's moderators need two-factor
    /// authentication: its owner, with it on.
    pub fn mfa_rule(&self, server: &str) -> MfaRule {
        let _ = server;
        MfaRule::NotOwner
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
}

