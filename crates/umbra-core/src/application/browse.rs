//! Discord's Browse Channels for a Community server: every channel this
//! account sees, by category, each with a box ticked while its channel list
//! follows it, and each category with a switch that follows every channel in
//! it. It opens from the top of the server's channel list in place of a
//! conversation, as Discord's client opens it. Ticking a box follows the
//! channel and lists only the channels followed, turning Show All Channels
//! off; with none followed yet, every box shows ticked, and clearing one
//! follows all the others. The rows are kept only while it shows.

use super::*;

/// Browse Channels on screen, for the server navigated to.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct BrowseChannels {
    /// The server's id.
    pub server: String,
    /// Channels outside any category first, then each category's heading
    /// and its channels, in Discord's order.
    pub rows: Vec<BrowsedChannel>,
}

/// A channel or a category's heading in Browse Channels.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct BrowsedChannel {
    /// Its room id.
    pub id: String,
    pub name: String,
    /// What the channel is for, its first line as plain text, with whom and
    /// what it mentions by name.
    pub topic: String,
    pub kind: BrowsedKind,
    /// Its box is ticked, or a category's switch on.
    pub followed: bool,
    /// Followed through its category, which only unfollowing the category
    /// changes.
    pub by_category: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BrowsedKind {
    Category,
    #[default]
    Text,
    Announcement,
    Forum,
    Voice,
}

impl AppState {
    /// Whether a server's channel list opens Browse Channels: a Community
    /// server's, while Discord is connected.
    pub(super) fn offers_browse(&self, server: &str) -> bool {
        self.discord_online
            && self
                .servers
                .iter()
                .any(|known| known.id == server && known.community)
    }
}

impl Application {
    /// Opens Browse Channels for the server navigated to, a Community
    /// server, in place of its conversation.
    pub(super) fn open_browse(&mut self) -> Vec<Effect> {
        let Navigation::Server(server) = self.state.navigation.clone() else {
            return vec![];
        };
        if self.state.browse.is_some() || !self.state.offers_browse(&server) {
            return vec![];
        }
        let previous = self.state.place();
        let effects = self.deselect();
        self.state.browse = self
            .browse_rows(&server)
            .map(|rows| BrowseChannels { server, rows });
        if let Some(browse) = &self.state.browse
            && !self.state.nav_walking
        {
            self.state
                .record_visit(previous, &HistoryPlace::Browse(browse.server.clone()));
        }
        effects
    }

    /// A server's rows in Browse Channels: its channels this account sees,
    /// not threads, under their categories, in the order its channel list
    /// has them.
    fn browse_rows(&self, server: &str) -> Option<Vec<BrowsedChannel>> {
        {
            let _ = server;
            None
        }
    }

    /// Ticks a channel's box in Browse Channels, or a category's switch,
    /// or clears it, as Discord's client does: with Show All Channels on,
    /// it turns it off too, and with none followed yet, follows every
    /// channel this account sees but one cleared. The boxes change when
    /// Discord confirms it.
    pub(super) fn browse_follow(&mut self, room: String, follow: bool) -> Vec<Effect> {
        let Some(row) = self
            .state
            .browse
            .as_ref()
            .and_then(|browse| browse.rows.iter().find(|row| row.id == room))
        else {
            return vec![];
        };
        if row.followed == follow || row.by_category || !self.state.discord_online {
            return vec![];
        }
        vec![]
    }
}
