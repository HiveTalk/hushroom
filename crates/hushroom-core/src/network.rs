//! Which network a room is on, and what that network lets Hushroom do there.
//! Cordn is the only one. A [`crate::chat::ChatRoom`] carries its network
//! and capabilities, which the backend sets.

/// Prefix used by all Cordn room/group identifiers in Hushroom.
pub const CORDN_PREFIX: &str = "staircase:";

/// The network a room, a server or a call is on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Network {
    #[default]
    Cordn,
}

impl Network {
    /// The network a room or server id names.
    pub fn of(_id: &str) -> Self {
        Self::Cordn
    }

    /// What Hushroom can do in this network's rooms.
    pub const fn capabilities(self) -> Capabilities {
        match self {
            Self::Cordn => Capabilities {
                forward: true,
                spoilers: true,
                categories: true,
                dm_calls: true,
                pins: true,
                search: true,
                room_calls: true,
                call_beside_chat: true,
            },
        }
    }
}

/// What a room's network lets Hushroom do there, for the UI to follow rather
/// than asking which network the room is on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Capabilities {
    /// Messages can be forwarded into it, and from it, within its network.
    pub forward: bool,
    /// Its messages hide text between `||` until clicked.
    pub spoilers: bool,
    /// Its server lists channels under categories of its own.
    pub categories: bool,
    /// A DM or group DM has a call of its own.
    pub dm_calls: bool,
    /// A DM, group DM or server text channel lists its pinned messages.
    pub pins: bool,
    /// A DM's, group DM's or server text channel's messages can be searched.
    pub search: bool,
    /// Every room has a call of its own, not only voice channels and DMs.
    pub room_calls: bool,
    /// A voice room always shows its messages along with its call, and so
    /// lists its members as a text channel does.
    pub call_beside_chat: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn room_ids_name_their_network() {
        assert_eq!(Network::of("staircase:room1"), Network::Cordn);
        assert_eq!(Network::of("staircase:coord:abc"), Network::Cordn);
    }

    #[test]
    fn cordn_rooms_all_have_calls_and_show_chat_beside_them() {
        let cordn = Network::Cordn.capabilities();
        assert!(cordn.room_calls && cordn.call_beside_chat);
    }
}
