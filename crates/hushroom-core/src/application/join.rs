//! Joining a group by an invite: the dialog, from the "+" at the foot of
//! the server rail, takes a pasted link and joins by it.

use super::*;

/// The join dialog, while it's open.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JoinDialog {
    pub error: Option<String>,
}

impl Application {
    /// Opens the join dialog, empty; nothing without an account.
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
        if self.state.preview || cordn_online {
            self.state.join = Some(JoinDialog::default());
        }
        vec![]
    }

    /// Joins by the invite link someone typed or pasted into the dialog,
    /// or says what it takes.
    pub(super) fn find_invite(&mut self, typed: String) -> Vec<Effect> {
        let Some(join) = self.state.join.as_mut() else {
            return vec![];
        };
        #[cfg(feature = "cordn")]
        if self.state.cordn.is_some() && hushroom_cordn::links::parse(&typed).link.is_some() {
            self.state.join = None;
            return vec![Effect::Backend(Command::Cordn(
                crate::chat::CordnCommand::JoinByLink { link: typed },
            ))];
        }
        let _ = typed;
        join.error =
            Some("Paste a Cordn invite link (cordn1... or https://staircase.chat/...).".into());
        vec![]
    }
}
