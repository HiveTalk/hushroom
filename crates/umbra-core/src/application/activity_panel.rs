//! When the member list's Activity panel asks for its feed, and for who of it
//! this channel may show. Discord's client fetches the feed whenever it's due;
//! this asks only while a server's channel shows, and otherwise as it does:
//! not out of focus, disconnected or long idle, nor with the cards hidden and
//! a feed held.

use std::sync::Arc;

use super::*;

/// Where the feed's asking stands.
pub(super) struct FeedAsks {
    /// The feed may have changed since it was last asked for.
    due: bool,
    fetching: bool,
    /// A feed came, even an empty one.
    held: bool,
    focused: bool,
    /// When the last input was, once there's been none for a while.
    quiet_since: Option<u64>,
    /// The room whose people were asked for from this feed.
    people_asked: Option<String>,
}

impl Default for FeedAsks {
    fn default() -> Self {
        Self {
            due: true,
            fetching: false,
            held: false,
            focused: true,
            quiet_since: None,
            people_asked: None,
        }
    }
}

impl Application {

    pub(super) fn ask_activity(&mut self) -> Vec<Effect> {
        vec![]
    }

    pub(super) fn show_activity_feed(
        &mut self,
        entries: Arc<[crate::chat::FeedEntry]>,
    ) -> Vec<Effect> {
        // One asked for before signing out isn't this account's.
        if !self.feed_asks.fetching {
            return vec![];
        }
        self.feed_asks.fetching = false;
        self.feed_asks.held = true;
        self.feed_asks.people_asked = None;
        self.state.activity_feed = entries;
        self.ask_activity()
    }

    pub(super) fn activity_feed_due(&mut self) -> Vec<Effect> {
        self.feed_asks.due = true;
        self.ask_activity()
    }

    pub(super) fn show_activity_people(
        &mut self,
        room: String,
        people: Arc<[crate::chat::FeedPerson]>,
    ) {
        if self.state.selected.as_deref() == Some(&room) {
            self.state.activity_people = Some((room, people));
        }
    }

    pub(super) fn window_focused(&mut self, focused: bool) -> Vec<Effect> {
        self.window_unfocused = !focused;
        self.feed_asks.focused = focused;
        if focused { self.ask_activity() } else { vec![] }
    }

    /// Input stopped, or came again after stopping.
    pub(super) fn feed_quiet_since(&mut self, since: Option<u64>) -> Vec<Effect> {
        self.feed_asks.quiet_since = since;
        if since.is_none() {
            self.ask_activity()
        } else {
            vec![]
        }
    }

    pub(super) fn set_activity_cards_hidden(&mut self, hidden: bool) -> Vec<Effect> {
        self.state.activity_cards_hidden = hidden;
        if hidden { vec![] } else { self.ask_activity() }
    }

    /// Lets the feed go with the account it was of.
    pub(super) fn forget_activity_feed(&mut self) {
        self.feed_asks = FeedAsks::default();
        self.state.activity_feed = Arc::default();
        self.state.activity_people = None;
    }
}

