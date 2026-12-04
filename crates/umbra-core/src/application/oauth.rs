//! Authorizing a Discord application from a clicked authorization
//! link: adding a bot to a server, installing an app, or letting a site
//! sign this account in. What it asks for shows first, and authorizing
//! waits for the click — even when Discord would skip asking because
//! the account authorized it before.

use super::*;
use crate::chat::OAuthPreview;

/// The authorization dialog, while it's open.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OAuthDialog {
    /// The query of the link that opened it, which authorizing replays.
    pub query: Option<String>,
    /// What the authorization shows, once Discord answered.
    pub preview: Option<OAuthPreview>,
    /// The server picked for a server install, by its Discord id.
    pub guild: Option<String>,
    pub resolving: bool,
    pub authorizing: bool,
    /// Authorized, with nowhere else for Discord to send the person, or
    /// with an address Umbra doesn't open.
    pub done: bool,
    /// Where Discord sends the person next, when that isn't a web page,
    /// such as an app's own `myapp://` address: Umbra shows it to copy
    /// and never opens it, as it opens no such link in a message.
    pub next: Option<String>,
    pub error: Option<String>,
}

impl Application {

}

