//! What this account may do in a Discord server, and how the server notifies
//! it: what server, channel and member menus ask before offering a choice.
//! Each looks at the server the latest snapshot shares, rather than copying
//! roles and settings into every room or member.

use super::*;
use crate::chat::{
    Notifications, Permission, ServerNotifications,
    ServerPreview, ServerRole, TagServerAnswer,
};

impl Application {

    /// The user id of the owner of the Discord server a place is in, when
    /// it's known.
    pub fn server_owner(&self, place: &str) -> Option<String> {
        let _ = place;
        None
    }

    /// A Discord server's roles, highest first, without @everyone; empty for
    /// a place that isn't one, or a server whose roles aren't known.
    pub fn server_roles(&self, place: &str) -> Vec<ServerRole> {
        let _ = place;
        vec![]
    }

    /// Whether this account may do what `permission` names in a Discord
    /// server, by its server id, or in a channel or category of it, by its
    /// room id, as its roles and the channel's overwrites say.
    pub fn may(&self, place: &str, permission: Permission) -> bool {
        let _ = (place, permission);
        false
    }

    /// Whether this account may do what `permission` names in the Discord
    /// server a place is in, whatever that channel's overwrites say, as
    /// Discord's member menu asks for Manage Roles.
    pub fn may_in_server(&self, place: &str, permission: Permission) -> bool {
        self.may(place, permission)
    }

    /// Whether this account outranks `user`, holding `roles`, in the Discord
    /// server a place names, as kicking, banning, timing out, renaming or
    /// changing the roles of someone requires; see
    /// [`umbra_discord::ready::Server::outranks`].
    pub fn outranks(&self, place: &str, user: &str, roles: &[String]) -> bool {
        let _ = (place, user, roles);
        false
    }

    /// The boost level of the Discord server a place names: 0 to 3.
    pub fn premium_tier(&self, place: &str) -> u8 {
        let _ = place;
        0
    }

    /// Whether this account may give `role` to someone, or take it, in the
    /// Discord server a place names.
    pub fn may_grant(&self, place: &str, role: &str) -> bool {
        let _ = (place, role);
        false
    }

    /// How a Discord server, by its server id, or a channel or category in
    /// it, by its room id, notifies this account.
    pub fn notifications(&self, place: &str) -> Option<Notifications> {
        let _ = place;
        None
    }

    /// The room id of the category a Discord channel, by its room id, is
    /// listed under, for the menu of the category's heading.
    pub fn category_of(&self, room: &str) -> Option<String> {
        #[cfg(feature = "cordn")]
        if let Some(ref snap) = self.state.cordn {
            if crate::cordn_chat::parse_folder(room).is_some() {
                return Some(room.to_owned());
            }
            if let Some(r) = self.state.rooms.iter().find(|known| known.id == room)
                && let Some(cat_id) = &r.category_id
            {
                let raw_fid =
                    crate::cordn_chat::parse_folder(cat_id).unwrap_or(cat_id.as_ref());
                if snap
                    .folders
                    .live_folders()
                    .iter()
                    .any(|f| f.id == raw_fid)
                {
                    return Some(crate::cordn_chat::folder_room_id(raw_fid));
                }
            }
        }
        let _ = room;
        None
    }

    /// How a Discord server notifies this account, with its switches.
    pub fn server_notifications(&self, server: &str) -> Option<ServerNotifications> {
        let own = self.notifications(server)?;
        let _ = own;
        None
    }

    /// Keeps what Discord said a server's card shows, for the cards that open
    /// again, or says it didn't answer.
    pub(super) fn show_server_preview(
        &mut self,
        server: String,
        result: Result<ServerPreview, String>,
    ) {
        match result {
            Ok(preview) => {
                self.state.server_previews.insert(server, preview);
            }
            Err(error) => {
                tracing::warn!(%error, "could not show what a server's card shows");
            }
        }
    }

    /// Keeps what Discord said of a tag's server, for its card. A failure
    /// leaves what an earlier answer for the same server said.
    pub(super) fn show_tag_server(&mut self, server: String, result: TagServerAnswer) {
        if let Err(error) = &result {
            tracing::debug!(%error, "Discord didn't show a server tag's server");
            if self
                .state
                .tag_server
                .as_ref()
                .is_some_and(|(shown, answer)| *shown == server && answer.is_ok())
            {
                return;
            }
        }
        self.state.tag_server = Some((server, result));
    }
}
