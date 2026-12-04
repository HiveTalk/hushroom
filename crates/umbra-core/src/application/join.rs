//! Joining a Discord server by an invite: Join a Server, from the "+" at the
//! foot of the server rail, takes a pasted link or code, and a clicked
//! invite link opens the same dialog with it. Either looks the invite up
//! and shows its server before anyone joins; joining waits for the click.

use super::*;
use crate::chat::InvitePreview;

/// The Join a Server dialog, while it's open.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JoinDialog {
    /// The code of the invite looked up or shown.
    pub code: Option<String>,
    /// What the invite shows, once Discord answered.
    pub preview: Option<InvitePreview>,
    /// This account is in the server already, so the dialog opens it.
    pub member: bool,
    /// A clicked invite link opened the dialog, which then has no field.
    pub from_link: bool,
    pub resolving: bool,
    pub joining: bool,
    /// The page with the captcha Discord asked for before joining.
    pub captcha: Option<String>,
    /// The server, joined, asks new members to fill in its form first,
    /// which Umbra leaves to Discord's web app at this address.
    pub form: Option<String>,
    pub error: Option<String>,
}

impl Application {
    /// Opens Join a Server, empty; nothing without a linked Discord account.
    pub(super) fn open_join(&mut self) -> Vec<Effect> {
        let cordn_online = {
            #[cfg(feature = "cordn")]
            {
                self.state.cordn.is_some()
            }
            #[cfg(not(feature = "cordn"))]
            {
                false
            }
        };
        if self.state.discord_online || self.state.preview || cordn_online {
            self.state.join = Some(JoinDialog::default());
        }
        vec![]
    }

    /// Looks up the invite in what someone typed or pasted into Join a
    /// Server.
    pub(super) fn find_invite(&mut self, typed: String) -> Vec<Effect> {
        let Some(join) = self.state.join.as_mut().filter(|join| !join.joining) else {
            return vec![];
        };
        #[cfg(feature = "cordn")]
        if self.state.cordn.is_some() && umbra_cordn::links::parse(&typed).link.is_some() {
            self.state.join = None;
            return vec![Effect::Backend(Command::Cordn(
                crate::chat::CordnCommand::JoinByLink { link: typed },
            ))];
        }
        let Some(code) = typed_code(&typed) else {
            let example = if cfg!(feature = "cordn") && !self.state.discord_online {
                "Paste a Cordn invite link (cordn1... or https://staircase.chat/...)."
            } else {
                "Paste an invite link, such as https://discord.gg/yapfast."
            };
            join.error = Some(example.into());
            return vec![];
        };
        *join = JoinDialog {
            code: Some(code.clone()),
            resolving: true,
            ..JoinDialog::default()
        };
        self.resolve(code, Some(typed))
    }

    fn resolve(&self, code: String, typed: Option<String>) -> Vec<Effect> {
        if self.state.preview {
            return vec![];
        }
        vec![Effect::Backend(Command::Discord(
            DiscordCommand::ResolveInvite { code, typed },
        ))]
    }

}

/// The invite code in what someone typed, as Discord reads it.
fn typed_code(typed: &str) -> Option<String> {
    {
        let _ = typed;
        None
    }
}
