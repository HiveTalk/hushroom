//! A Discord gift, such as Nitro, that a clicked gift link opens. The
//! gift is looked up and shown first; redeeming it waits for the click,
//! as joining a server by an invite does, and a gift this account
//! redeemed, or anyone used up, offers nothing to redeem. A gift only
//! Discord can redeem, one that needs a payment source or is from a
//! promotion, offers its link in the browser instead.

use super::*;
use crate::chat::GiftPreview;

/// The gift dialog, while it's open.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GiftDialog {
    /// The code of the gift looked up or shown.
    pub code: String,
    /// What the gift shows, once Discord answered.
    pub preview: Option<GiftPreview>,
    /// The room its link was opened in, which redeeming names.
    pub room: Option<String>,
    pub resolving: bool,
    /// This account redeemed the gift, from this dialog or one closed
    /// while it was redeeming.
    pub redeemed: bool,
    pub error: Option<String>,
}

impl Application {

}
