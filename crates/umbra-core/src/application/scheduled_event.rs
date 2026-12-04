//! A Discord server's scheduled event that a clicked event link opens.
//! The event is looked up and shown first; marking this account
//! interested, or no longer interested, waits for the click, as joining
//! a server by an invite does.

use super::*;
use crate::chat::EventPreview;

/// The scheduled event dialog, while it's open.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EventDialog {
    /// The event looked up or shown, by its id.
    pub event: Option<String>,
    /// What the event shows, once Discord answered.
    pub preview: Option<EventPreview>,
    pub resolving: bool,
    /// Changing whether this account is interested.
    pub marking: bool,
    pub error: Option<String>,
}

impl Application {

}
