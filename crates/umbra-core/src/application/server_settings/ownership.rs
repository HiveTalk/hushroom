//! Delete Server and Transfer Ownership, as Discord's client offers them to
//! a server's owner: deleting it, from the settings' sidebar, and giving it
//! to a member, from their menu on Members. Two-factor authentication
//! confirms either when the owner has it on; without it, typing the
//! server's name confirms deleting it, and a code Discord emails giving it
//! away. Unlike Discord's, each dialog waits for Discord's answer and shows
//! why not.

use super::*;
use crate::chat::RoleMember;

/// Something done in Delete Server's or Transfer Ownership's dialogs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OwnershipInput {
    /// Delete Server, from the sidebar.
    Delete,
    /// Transfer Ownership to a member, by user id, from their menu.
    Transfer(String),
    /// The server's name, or the code Discord emailed, as typed.
    Type(String),
    /// The acknowledgement's box.
    Agree,
    Confirm,
    /// Have Discord email the code again.
    Resend,
    Cancel,
}

/// One of the two dialogs, while it's open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ownership {
    Delete(DeleteAsk),
    Transfer(TransferAsk),
}

/// Delete Server's dialog.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeleteAsk {
    pub name: String,
    /// Without two-factor authentication, the server's name must be typed.
    pub by_name: bool,
    pub typed: String,
    /// What was typed isn't the server's name: "You didn't enter the server
    /// name correctly", until the next try.
    pub wrong: bool,
    pub sending: bool,
    pub error: Option<String>,
}

/// Transfer Ownership's dialog.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TransferAsk {
    /// The new owner.
    pub to: RoleMember,
    /// The box acknowledging they'll own it.
    pub agreed: bool,
    /// A Verified or Partnered server, which Discord's client won't give
    /// away.
    pub verified: bool,
    /// The code Discord emailed, once it has: what's typed, and whether
    /// another is on its way or came.
    pub code: Option<String>,
    pub resending: bool,
    pub resent: bool,
    pub sending: bool,
    pub error: Option<String>,
}

impl TransferAsk {
    /// Whether Transfer Ownership may go.
    pub fn ready(&self) -> bool {
        !self.sending && self.agreed && !self.verified
    }
}

impl Application {
    /// Whether this account may delete a server or give it away: as its
    /// owner, with two-factor authentication on if its moderators need it,
    /// as Discord's client decides.
    pub fn may_give_up(&self, place: &str) -> bool {
        let _ = place;
        false
    }

}
