//! When the member list's Activity panel asks for its feed, and for who of it
//! this channel may show. Discord's client fetches the feed whenever it's due;
//! this asks only while a server's channel shows, and otherwise as it does:
//! not out of focus, disconnected or long idle, nor with the cards hidden and
//! a feed held.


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

    pub(super) fn window_focused(&mut self, focused: bool) -> Vec<Effect> {
        self.window_unfocused = !focused;
        self.feed_asks.focused = focused;
        if focused { self.ask_activity() } else { vec![] }
    }

}

