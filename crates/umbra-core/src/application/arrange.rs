//! Dragging a Discord server's channels and categories to move them in its
//! channel list, as Discord's client has it: who may drag what, where a
//! drop on a row lands, and the positions Discord is asked for.

use super::*;
use crate::chat::ChannelPlacement;

/// Where a dragged channel or category lands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Landing {
    /// Before or after another of its kind, by room id: a text or a voice
    /// channel, or a category.
    Before(String),
    After(String),
    /// First or last of its kind in a category, by room id, or with none
    /// among the channels outside any.
    First(Option<String>),
    Last(Option<String>),
}

/// Asks whether a channel dragged into a category takes the category's
/// permissions, as Discord's client asks when the channel's matched its
/// old category's, or it had none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MoveSync {
    /// The channel's and the category's names.
    pub channel: String,
    pub category: String,
    /// The move, sent once answered: the server's id, the channel's room
    /// id, and where everything goes.
    pub(super) server: String,
    pub(super) room: String,
    pub(super) placements: Vec<ChannelPlacement>,
}

impl Application {
    /// Whether this account may drag a Discord channel or category, by its
    /// room id, as Discord's client lets it: a category with Manage
    /// Channels in the server, a channel with it in its category, or in
    /// the server for one outside any. Not a thread, nor a channel pinned
    /// to the top, nor anything while the list shows only the channels
    /// followed.
    pub fn draggable(&self, room: &str) -> bool {
        let _ = room;
        false
    }

    /// Which of the channel list's rows, `shown` by room id from the top,
    /// the row `dragged` may drop on.
    pub fn droppable(&self, shown: &[String], dragged: usize) -> Vec<bool> {
        let _ = dragged;
        vec![false; shown.len()]
    }

    /// Where the row `dragged` of the channel list, `shown` by room id from
    /// the top, lands dropped on the row `onto`, as Discord's client works
    /// it out: a channel takes the place of one of its kind, above it when
    /// dragged up and below it when dragged down; on a category it goes
    /// last in the category above when dragged up, first in that one when
    /// dragged down. A category goes above another when dragged up, and
    /// below the last row of another when dragged down. None where it
    /// can't go.
    pub fn landing(&self, shown: &[String], dragged: usize, onto: usize) -> Option<Landing> {
        let _ = (shown, dragged, onto);
        None
    }

    /// Moves a Discord channel or category, by its room id, where `landing`
    /// says, as dropping it there in the channel list does. A channel moving
    /// into a category whose permissions it could take asks first, as
    /// Discord's client does; see [`MoveSync`].
    pub(super) fn move_channel(&mut self, room: String, landing: Landing) -> Vec<Effect> {
        let _ = (room, landing);
        vec![]
    }

    /// Answers [`MoveSync`]: the channel moves, taking its new category's
    /// permissions with `sync`; or with none, it stays where it was.
    pub(super) fn answer_move_sync(&mut self, sync: Option<bool>) -> Vec<Effect> {
        let Some(asked) = self.state.move_sync.take() else {
            return vec![];
        };
        let Some(sync) = sync else {
            return vec![];
        };
        vec![Effect::Backend(Command::Discord(
            DiscordCommand::MoveChannels {
                server: asked.server,
                placements: asked.placements,
                lock: sync.then_some(asked.room),
            },
        ))]
    }

}

