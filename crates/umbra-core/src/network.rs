//! Which network a room is on, and what that network lets Umbra do there.
//! A room's id names its network: Discord's ids are built in
//! [`crate::discord`], and every other id is a Matrix room's. Code that has
//! only an id reads it with [`Network::of`]; a [`crate::chat::ChatRoom`]
//! carries its network and capabilities, which the backend sets.

/// Prefix used by all Staircase room/group identifiers in Umbra.
pub const STAIRCASE_PREFIX: &str = "staircase:";

/// The network a room, a server or a call is on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Network {
    #[cfg_attr(not(feature = "staircase"), default)]
    Matrix,
    Discord,
    #[cfg_attr(feature = "staircase", default)]
    Staircase,
}

impl Network {
    /// The network a room or server id names.
    pub fn of(id: &str) -> Self {
        if id.starts_with(STAIRCASE_PREFIX) {
            Self::Staircase
        } else if id.starts_with(crate::discord::PREFIX) {
            Self::Discord
        } else {
            Self::Matrix
        }
    }

    /// What Umbra can do in this network's rooms.
    pub const fn capabilities(self) -> Capabilities {
        match self {
            Self::Matrix => Capabilities {
                forward: true,
                spoilers: false,
                categories: false,
                dm_calls: false,
                pins: false,
                search: false,
                group_dms: false,
                threads: false,
                room_calls: false,
                call_beside_chat: false,
            },
            Self::Discord => Capabilities {
                forward: true,
                spoilers: true,
                categories: true,
                dm_calls: true,
                pins: true,
                search: true,
                group_dms: true,
                threads: true,
                room_calls: false,
                call_beside_chat: false,
            },
            Self::Staircase => Capabilities {
                forward: true,
                spoilers: true,
                categories: true,
                dm_calls: true,
                pins: true,
                search: true,
                group_dms: true,
                threads: false,
                room_calls: true,
                call_beside_chat: true,
            },
        }
    }
}

/// What a room's network lets Umbra do there, for the UI to follow rather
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
    /// Friends can be added to a DM, which makes a group of it, or to a
    /// group DM.
    pub group_dms: bool,
    /// A server text channel lists its threads, and threads start in it.
    pub threads: bool,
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
        assert_eq!(Network::of("!room:example.org"), Network::Matrix);
        assert_eq!(Network::of("@ann:example.org"), Network::Matrix);
        assert_eq!(
            Network::of(&crate::discord::room_id("10", "11")),
            Network::Discord
        );
        assert_eq!(
            Network::of(&crate::discord::room_id(crate::discord::DM_GUILD, "20")),
            Network::Discord
        );
        assert_eq!(
            Network::of(&crate::discord::server_id("10")),
            Network::Discord
        );
        assert_eq!(Network::of("staircase:room1"), Network::Staircase);
        assert_eq!(Network::of(""), Network::Matrix);
    }

    #[test]
    fn only_cordn_rooms_all_have_calls_and_show_chat_beside_them() {
        let cordn = Network::Staircase.capabilities();
        assert!(cordn.room_calls && cordn.call_beside_chat);
        for network in [Network::Matrix, Network::Discord] {
            let capabilities = network.capabilities();
            assert!(!capabilities.room_calls && !capabilities.call_beside_chat);
        }
    }
}
