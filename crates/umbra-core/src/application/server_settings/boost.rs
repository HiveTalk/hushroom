//! Boost Perks: the banner, the invite background and the boost progress
//! bar, each at the boost level that unlocks it, as Discord's client shows
//! them on that page and saves them with `PATCH /guilds/{id}`.

use std::sync::Arc;

use crate::{
    application::profile_editor::PictureEdit,
    chat::{GuildSettings, Picture, ServerPicture, ServerSettingsChange},
};

/// Boost Perks, with its draft.
#[derive(Clone, Debug)]
pub struct BoostPage {
    /// What Discord has.
    pub original: GuildSettings,
    pub banner: PictureEdit,
    pub splash: PictureEdit,
    pub progress_bar: bool,
}

impl BoostPage {

    /// Whether the server's level unlocks a picture: an invite background
    /// at level 1 (`INVITE_SPLASH`), a banner at 2 (`BANNER`).
    pub fn unlocked(&self, kind: ServerPicture) -> bool {
        let settings = &self.original;
        match kind {
            ServerPicture::Icon | ServerPicture::RoleIcon => true,
            ServerPicture::Emoji | ServerPicture::Sticker => false,
            ServerPicture::Splash => settings.premium_tier >= 1 || settings.has("INVITE_SPLASH"),
            ServerPicture::Banner => settings.premium_tier >= 2 || settings.has("BANNER"),
        }
    }

    /// Whether it may be animated: a banner at level 3
    /// (`ANIMATED_BANNER`); an invite background never.
    pub fn animated(&self, kind: ServerPicture) -> bool {
        let settings = &self.original;
        match kind {
            ServerPicture::Banner => settings.premium_tier >= 3 || settings.has("ANIMATED_BANNER"),
            ServerPicture::Icon
            | ServerPicture::Splash
            | ServerPicture::RoleIcon
            | ServerPicture::Emoji
            | ServerPicture::Sticker => false,
        }
    }

    /// The banner or background as it would be saved: its address, a new
    /// one's preview, or neither.
    pub fn picture(&self, kind: ServerPicture) -> (Option<&str>, Option<&Arc<Picture>>) {
        let (edit, kept) = match kind {
            ServerPicture::Banner => (&self.banner, self.original.banner.as_deref()),
            ServerPicture::Splash => (&self.splash, self.original.splash.as_deref()),
            ServerPicture::Icon
            | ServerPicture::RoleIcon
            | ServerPicture::Emoji
            | ServerPicture::Sticker => return (None, None),
        };
        match edit {
            PictureEdit::Keep => (kept, None),
            PictureEdit::Reset => (None, None),
            PictureEdit::New(picked) => (None, Some(&picked.preview)),
        }
    }

    /// What saving would change; none when nothing does.
    pub fn change(&self) -> Option<ServerSettingsChange> {
        let picture = |edit: &PictureEdit, kept: &Option<String>| match edit {
            PictureEdit::Keep => None,
            PictureEdit::Reset => kept.is_some().then_some(None),
            PictureEdit::New(picked) => Some(Some(picked.clone())),
        };
        let banner = picture(&self.banner, &self.original.banner);
        let splash = picture(&self.splash, &self.original.splash);
        let progress_bar =
            (self.progress_bar != self.original.progress_bar).then_some(self.progress_bar);
        (banner.is_some() || splash.is_some() || progress_bar.is_some()).then_some(
            ServerSettingsChange::Guild {
                system_channel: None,
                system_flags: None,
                default_notifications: None,
                afk_channel: None,
                afk_timeout: None,
                banner,
                splash,
                progress_bar,
                verification_level: None,
                explicit_content_filter: None,
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

}
