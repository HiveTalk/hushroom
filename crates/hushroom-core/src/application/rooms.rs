//! Moving between servers, DMs and rooms, and starting DMs.

use super::*;

/// What a conversation's or server's menu offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuChoice {
    MarkRead,
    JoinVoice,
    /// A voice channel's chat, without joining it.
    OpenChat,
    /// The other person's profile, in a one-to-one DM.
    Profile,
    /// Open the DM with someone.
    Message,
    /// Keep a DM at the top of the DM list, or a group at the top of its
    /// coordinator's list and category, on this device; or stop.
    Pin,
    Unpin,
    /// Start a DM's call, or join the one going on.
    Call,
    /// Leave a group, asking first.
    LeaveGroup,
    /// Copy a link to it that its network's apps open.
    CopyLink,
    /// Copy its id as its network knows it.
    CopyId,
    /// Remove a member from the group, for its admin.
    Kick,
    /// Make an invite link to a channel.
    Invite,
    /// Make a channel in a server, or one like a channel in its category;
    /// make a category.
    CreateChannel,
    CreateCategory,
    /// Change a channel or category, copy a channel, or delete one.
    EditChannel,
    DuplicateChannel,
    DeleteChannel,
    /// Open a server's settings.
    ServerSettings,
}

impl AppState {
    /// Whether a room's timeline is on screen: it's the selected one.
    pub fn shows_room(&self, room: &str) -> bool {
        self.selected.as_deref() == Some(room)
    }

    /// Whether this account can write in a room on screen, once its
    /// timeline came.
    pub fn can_write_in(&self, room: &str) -> bool {
        !self.busy
            && self.shows_room(room)
            && self.room_ready
            && self
                .rooms
                .iter()
                .find(|listed| listed.id == room)
                .is_some_and(|listed| self.writable(listed))
    }

    /// What reacting this account may do in a room on screen, once its
    /// timeline came, as [`Self::can_write_in`] asks of writing.
    pub fn reacts_in(&self, room: &str) -> Reacts {
        let ready = self.shows_room(room) && self.room_ready;
        match self.rooms.iter().find(|listed| listed.id == room) {
            Some(listed) if ready && !self.busy => self.reactable(listed),
            _ => Reacts::None,
        }
    }

    /// Whether the composer of a room on screen can send what it holds.
    pub fn can_send_in(&self, room: &str) -> bool {
        let draft = self.drafts.get(room).map_or("", String::as_str);
        let staged = self
            .staged
            .get(room)
            .is_some_and(|staged| !staged.is_empty());
        self.can_write_in(room) && !self.sending.contains(room) && (!draft.trim().is_empty() || staged)
    }

    /// What the menu of a listed server or conversation offers, in order;
    /// nothing for one that isn't listed.
    pub fn menu_choices(&self, id: &str) -> Vec<MenuChoice> {
        if self.servers.iter().any(|server| server.id == id) {
            self.server_choices(id)
        } else if self.is_folder(id) {
            self.folder_choices(id)
        } else if self.is_category(id) {
            // A category's heading has no menu of its own.
            vec![]
        } else {
            self.room_choices(id)
        }
    }

    /// Whether an id names a category of a server's channels. Only a
    /// category's heading asks for a menu by one.
    pub fn is_category(&self, id: &str) -> bool {
        #[cfg(feature = "cordn")]
        {
            crate::cordn_chat::parse_folder(id).is_some()
        }
        #[cfg(not(feature = "cordn"))]
        {
            let _ = id;
            false
        }
    }

    /// What someone's menu offers, by their user id: their profile when
    /// Hushroom knows them and a DM, never for this account; in their DM, what
    /// the DM's menu offers.
    pub fn person_choices(&self, user: &str) -> Vec<MenuChoice> {
        // In their own DM, someone's menu is the DM's, less what's about it
        // as a conversation in the list; its ID is theirs.
        if let Some(dm) = self
            .selected_room()
            .filter(|room| room.direct && room.person.as_deref() == Some(user))
        {
            let mut choices = self.room_choices(&dm.id);
            choices.retain(|choice| !matches!(choice, MenuChoice::MarkRead | MenuChoice::CopyLink));
            return choices;
        }
        let me = self.account.as_deref() == Some(user);
        let mut choices = vec![];
        // A profile comes from the open conversation.
        if self.selected_room().is_some() && self.person(user).is_some() {
            choices.push(MenuChoice::Profile);
        }
        if !me && self.can_message(user) {
            choices.push(MenuChoice::Message);
        }
        if !self.preview {
            choices.push(MenuChoice::CopyId);
        }
        choices
    }

    /// Whether Hushroom can open a DM with someone: one that's listed, or
    /// someone Cordn can address, by their key or as someone in the open
    /// room.
    pub(super) fn can_message(&self, user: &str) -> bool {
        let cordn_ok = {
            #[cfg(feature = "cordn")]
            {
                self.cordn.is_some()
                    && !self.is_cordn_self(user)
                    && (crate::cordn_chat::is_user_target(user)
                        || (self.selected_room().is_some() && self.person(user).is_some()))
            }
            #[cfg(not(feature = "cordn"))]
            {
                let _ = user;
                false
            }
        };
        self.dm_with(user).is_some() || (!self.preview && cordn_ok)
    }

    /// The listed one-to-one DM with someone.
    pub(super) fn dm_with(&self, user: &str) -> Option<&ChatRoom> {
        #[cfg(feature = "cordn")]
        let cordn_pk = crate::cordn_chat::parse_user_target(user).map(|(pk, _)| pk);
        self.rooms.iter().map(Arc::as_ref).find(|room| {
            if !room.direct {
                return false;
            }
            if room.person.as_deref() == Some(user) {
                return true;
            }
            #[cfg(feature = "cordn")]
            if let (Some(person), Some(target_pk)) = (room.person.as_deref(), cordn_pk.as_deref()) {
                return person.eq_ignore_ascii_case(target_pk);
            }
            false
        })
    }

    /// What a listed conversation's menu offers. The preview's rooms have no
    /// network to read them on or link to.
    fn room_choices(&self, id: &str) -> Vec<MenuChoice> {
        let Some(room) = self.rooms.iter().find(|room| room.id == id) else {
            return vec![];
        };
        let mut choices = vec![];
        if !self.preview && unread(room) {
            choices.push(MenuChoice::MarkRead);
        }
        let connected = self.voice.active() && self.voice.room.as_deref() == Some(id);
        if room.voice && !connected && self.can_join_voice(id) {
            choices.push(MenuChoice::JoinVoice);
        }
        if room.voice_chat() {
            choices.push(MenuChoice::OpenChat);
        }
        if room.person.is_some() {
            choices.push(MenuChoice::Profile);
        }
        // Any listed conversation but a thread, groups too, as cordn.net
        // pins any chat to the top of its list.
        if !room.request && room.parent.is_none() && !self.preview {
            choices.push(if self.pinned.contains(&room.id) {
                MenuChoice::Unpin
            } else {
                MenuChoice::Pin
            });
        }
        if room.direct && !connected && self.can_join_voice(id) {
            choices.push(MenuChoice::Call);
        }
        #[cfg(feature = "cordn")]
        if !self.preview {
            if !room.direct {
                choices.push(MenuChoice::Invite);
            }
            // A DM is renamed as a group is, by an admin of it (cordn.net
            // offers the same).
            if self
                .cordn
                .as_ref()
                .is_some_and(|s| s.admin_rooms.contains(&room.id))
            {
                choices.push(MenuChoice::EditChannel);
            }
            choices.push(MenuChoice::LeaveGroup);
        }
        if !self.preview {
            choices.extend([MenuChoice::CopyLink, MenuChoice::CopyId]);
        }
        choices
    }

    /// What a listed server's menu offers.
    fn server_choices(&self, id: &str) -> Vec<MenuChoice> {
        let mut choices = vec![];
        if self.preview {
            return choices;
        }
        if self.unread_channels(id).next().is_some() {
            choices.push(MenuChoice::MarkRead);
        }
        #[cfg(feature = "cordn")]
        if crate::cordn_chat::parse_server(id).is_some() {
            choices.extend([
                MenuChoice::CreateChannel,
                MenuChoice::CreateCategory,
                MenuChoice::ServerSettings,
            ]);
        }
        choices.extend([MenuChoice::CopyLink, MenuChoice::CopyId]);
        choices
    }

    /// Whether an id names a folder of servers on the rail.
    fn is_folder(&self, id: &str) -> bool {
        self.folder_servers(id).next().is_some()
    }

    /// The servers in a rail folder.
    fn folder_servers(&self, id: &str) -> impl Iterator<Item = &ChatServer> {
        self.servers
            .iter()
            .map(Arc::as_ref)
            .filter(move |server| server.folder.as_ref().is_some_and(|folder| folder.id == id))
    }

    /// What a rail folder's menu offers: marking its servers read, as
    /// Discord's does.
    fn folder_choices(&self, id: &str) -> Vec<MenuChoice> {
        if !self.preview && self.unread_in_folder(id).next().is_some() {
            vec![MenuChoice::MarkRead]
        } else {
            vec![]
        }
    }

    /// The channels of a folder's servers with messages to read.
    fn unread_in_folder(&self, id: &str) -> impl Iterator<Item = &ChatRoom> {
        self.folder_servers(id)
            .flat_map(|server| self.unread_channels(&server.id))
    }

    /// The server's channels with messages to read.
    fn unread_channels(&self, id: &str) -> impl Iterator<Item = &ChatRoom> {
        let channels = self
            .servers
            .iter()
            .find(|server| server.id == id)
            .map(|server| server.channels.as_slice())
            .unwrap_or_default();
        self.rooms
            .iter()
            .map(Arc::as_ref)
            .filter(move |room| channels.contains(&room.id) && unread(room))
    }
}

pub(super) fn unread(room: &ChatRoom) -> bool {
    room.unread > 0 || room.mentions > 0
}

/// A link to a room or server that Cordn's apps open; none for an id that
/// names neither.
pub fn network_link(id: &str) -> Option<String> {
    #[cfg(feature = "cordn")]
    {
        if let Some(coord_pk) = crate::cordn_chat::parse_server(id) {
            return Some(crate::cordn_chat::user_mention_uri(coord_pk, None));
        }
        crate::cordn_chat::parse_room(id).map(|_| {
            hushroom_cordn::instance::active()
                .welcome_group_link
                .to_owned()
        })
    }
    #[cfg(not(feature = "cordn"))]
    {
        let _ = id;
        None
    }
}

/// A room's or server's id as Cordn knows it: a group's id, or its
/// coordinator's key.
pub fn network_id(id: &str) -> &str {
    #[cfg(feature = "cordn")]
    if let Some(known) =
        crate::cordn_chat::parse_server(id).or_else(|| crate::cordn_chat::parse_room(id))
    {
        return known;
    }
    id
}

impl Application {
    pub(super) fn navigate(&mut self, navigation: Navigation) -> Vec<Effect> {
        if self.state.navigation == navigation {
            return vec![];
        }
        if let Navigation::Server(id) = &navigation
            && !self.state.servers.iter().any(|server| &server.id == id)
        {
            return vec![];
        }
        self.state.navigation = navigation;
        self.closed = false;
        // A room restored records the screen it replaces in the history, so
        // they go once it has.
        let effects = self.restore_selection();
        effects
    }

    /// Goes to wherever a conversation is listed and shows it; with `chat`,
    /// a voice channel's chat rather than its call.
    pub(super) fn open(&mut self, id: String, chat: bool) -> Vec<Effect> {
        let Some(room) = self.state.rooms.iter().find(|room| room.id == id) else {
            return vec![];
        };
        let navigation = if room.direct {
            Some(Navigation::DirectMessages)
        } else {
            self.state
                .servers
                .iter()
                .find(|server| server.channels.contains(&id))
                .map(|server| Navigation::Server(server.id.clone()))
        };
        // Crossing to another server or the direct messages restores a
        // conversation there first, which is no stop of its own: the history
        // notes the one that gives way to this conversation instead.
        let crossing = !self.state.nav_walking
            && navigation
                .as_ref()
                .is_some_and(|navigation| *navigation != self.state.navigation);
        if crossing {
            let previous = self.state.place();
            self.state
                .record_visit(previous, &HistoryPlace::Room(id.clone()));
            self.state.nav_walking = true;
        }
        let mut effects = navigation
            .map(|navigation| self.dispatch(Action::Navigate(navigation)))
            .unwrap_or_default();
        effects.extend(self.select_showing(id, chat));
        if crossing {
            self.state.nav_walking = false;
        }
        effects
    }

    /// Opens the quick switcher with nothing searched for, unless a dialog
    /// has the keyboard, or closes it.
    pub(super) fn toggle_switcher(&mut self) -> Vec<Effect> {
        if self.state.switcher.take().is_some() || self.state.dialog_open() {
            return vec![];
        }
        self.state.switcher = Some(String::new());
        vec![]
    }

    /// Goes where the quick switcher found: to a server's channel shown
    /// last, or to a conversation.
    pub(super) fn switch_to(&mut self, id: String) -> Vec<Effect> {
        self.state.switcher = None;
        if self.state.servers.iter().any(|server| server.id == id) {
            self.navigate(Navigation::Server(id))
        } else {
            self.open(id, false)
        }
    }

    /// Goes to the call this account is in, as the channel line of Discord's
    /// voice panel does, unless it's what shows already: a voice channel's
    /// chat counts, as it's beside the same call in Discord.
    pub(super) fn go_to_call(&mut self) -> Vec<Effect> {
        let state = &self.state;
        let Some(id) = state.voice.room.clone().filter(|_| state.voice.active()) else {
            return vec![];
        };
        let showing = state
            .selected_room()
            .is_some_and(|room| room.id == id && state.in_scope(room));
        if showing {
            return vec![];
        }
        self.open(id, false)
    }

    /// A click on a conversation in the list. Clicking a voice channel joins
    /// it, or asks before leaving another call, and leaves what's on screen
    /// as it is, as Discord's client does: the call shows in the voice dock
    /// until the channel is clicked again, or the dock's channel name. A
    /// voice channel whose chat mentions you opens on its chat as it joins,
    /// as Discord's does, and one that can't be joined shows. Restoring a
    /// selection, for example on navigation, never joins.
    pub(super) fn select_room(&mut self, id: String) -> Vec<Effect> {
        let voice = &self.state.voice;
        let in_call = voice.active() && voice.room.as_ref() == Some(&id);
        let joins = self
            .state
            .rooms
            .iter()
            .find(|room| room.id == id && room.voice && self.state.in_scope(room))
            .filter(|_| !in_call && self.state.can_join_voice(&id))
            .map(|room| room.mentions > 0 && room.voice_chat());
        let Some(chat) = joins else {
            return self.select(id);
        };
        let mut effects = if chat {
            self.select_showing(id.clone(), true)
        } else {
            vec![]
        };
        effects.extend(self.dispatch(Action::RequestJoinVoice(id)));
        effects
    }

    pub(super) fn message_person(&mut self, user: String) -> Vec<Effect> {
        // Starting one takes a coordinator, which the dialog for it asks.
        match self.state.dm_with(&user) {
            Some(room) => {
                let room = room.id.clone();
                self.dispatch(Action::Open(room))
            }
            None => vec![],
        }
    }

    /// Marks a conversation read, or every conversation of a server, a
    /// folder of servers or a category.
    pub(super) fn mark_read(&mut self, id: String) -> Vec<Effect> {
        if !self.menu_choices(&id).contains(&MenuChoice::MarkRead) {
            return vec![];
        }
        let rooms: Vec<String> = if self.state.servers.iter().any(|server| server.id == id) {
            self.state
                .unread_channels(&id)
                .map(|room| room.id.clone())
                .collect()
        } else if self.state.is_folder(&id) {
            self.state
                .unread_in_folder(&id)
                .map(|room| room.id.clone())
                .collect()
        } else if self.state.is_category(&id) {
            self.unread_in_category(&id)
        } else {
            vec![id]
        };
        rooms
            .into_iter()
            .map(|room| Effect::Backend(Command::MarkRead { room }))
            .collect()
    }

    /// Pins a listed DM or group to the top of its list, or unpins it.
    /// Unpinning needs no menu: a room no longer listed unpins too.
    pub(super) fn pin(&mut self, room: String, pinned: bool) -> Vec<Effect> {
        if !pinned {
            self.state.pinned.retain(|id| *id != room);
        } else if self.state.menu_choices(&room).contains(&MenuChoice::Pin) {
            if !self.state.pinned.contains(&room) {
                self.state.pinned.push(room.clone());
            }
        }
        #[cfg(feature = "cordn")]
        if crate::cordn_chat::parse_room(&room).is_some() {
            return vec![Effect::Backend(crate::chat::Command::Cordn(
                crate::cordn_chat::CordnCommand::PinChat { room, pinned },
            ))];
        }
        vec![]
    }

    /// Asks before leaving a group, from its menu.
    pub(super) fn ask_leave_group(&mut self, room: String) -> Vec<Effect> {
        if !self
            .state
            .menu_choices(&room)
            .contains(&MenuChoice::LeaveGroup)
        {
            return vec![];
        }
        let name = self
            .state
            .rooms
            .iter()
            .find(|known| known.id == room)
            .map(|known| known.name.clone())
            .unwrap_or_default();
        self.state.leave = Some(LeaveDialog {
            place: room,
            name,
            leaving: false,
            error: None,
        });
        vec![]
    }

    pub(super) fn load_pictures(&mut self, urls: Vec<String>) -> Vec<Effect> {
        let avatars = self.state.media.avatars;
        let wanted: Vec<String> = urls
            .into_iter()
            // With avatars off, none is asked for, nor marked as asked.
            .filter(|url| avatars || super::is_custom_emoji(url))
            .filter(|url| self.requested_pictures.insert(url.clone()))
            .collect();
        for url in &wanted {
            self.let_go_emoji.remove(url);
        }
        if wanted.is_empty() || self.state.preview {
            vec![]
        } else {
            vec![Effect::Backend(Command::Pictures(wanted))]
        }
    }

    /// Steps back or forward through the places visited, to the next one
    /// still there.
    pub(super) fn walk_history(&mut self, back: bool) -> Vec<Effect> {
        let state = &mut self.state;
        let current = state.place();
        let target = loop {
            let stack = if back {
                &mut state.nav_back
            } else {
                &mut state.nav_forward
            };
            let Some(place) = stack.pop() else {
                return vec![];
            };
            if Some(&place) != current.as_ref() && state.place_exists(&place) {
                break place;
            }
        };
        if let Some(current) = current {
            let other = if back {
                &mut state.nav_forward
            } else {
                &mut state.nav_back
            };
            other.push(current);
        }
        state.nav_walking = true;
        let effects = self.show_place(target);
        self.state.nav_walking = false;
        effects
    }

    /// Shows a place, going to the server or the direct messages it belongs to.
    fn show_place(&mut self, place: HistoryPlace) -> Vec<Effect> {
        match place {
            HistoryPlace::Room(id) => self.open(id, false),
        }
    }

    pub(super) fn select(&mut self, id: String) -> Vec<Effect> {
        self.select_showing(id, false)
    }

    /// Selects a room; with `chat`, a voice channel shows its chat rather
    /// than its call.
    fn select_showing(&mut self, id: String, chat: bool) -> Vec<Effect> {
        self.show_room(id, chat)
    }

    fn show_room(&mut self, id: String, chat: bool) -> Vec<Effect> {
        let Some(room) = self
            .state
            .rooms
            .iter()
            .find(|room| room.id == id && self.state.in_scope(room))
        else {
            return vec![];
        };
        // A voice channel shows its call, or with `chat` its messages; some networks' show both.
        let chat = (chat || room.capabilities.call_beside_chat) && room.voice_chat();
        let voice_room = room.voice && !chat;
        let locked = room.locked;
        // Where the "New" divider goes, from before showing the room reads it.
        let read_marker = (room.unread > 0 || room.mentions > 0)
            .then(|| room.last_read.clone())
            .flatten();
        // Messages after the last one read are new.
        let seen = room.last_read.clone();
        // Where the history goes back to, before the room replaces a screen.
        if !self.state.nav_walking {
            let previous = self.state.place();
            self.state
                .record_visit(previous, &HistoryPlace::Room(id.clone()));
        }
        self.last_selected
            .insert(self.state.navigation.clone(), id.clone());
        self.closed = false;
        // Showing another room forgets a stream to watch in another call.
        self.state.pending_watch.take_if(|(room, _)| *room != id);
        // The quick switcher lists the conversations opened lately.
        if self.state.selected.as_ref() != Some(&id) {
            self.state.places_used.visit(&id);
        }
        self.state.selected = Some(id.clone());
        self.state.voice_chat = chat;
        self.state.confirm_delete = None;
        self.state.confirm_end_poll = None;
        self.state.poll_draft = None;
        self.state.forwarding = None;
        self.state.viewer = None;
        self.state.video = None;
        self.state.voice_message = None;
        self.state.profile = None;
        self.state.room_ready = self.state.preview || voice_room;
        self.state.loading_history = false;
        // The preview's samples are all there is.
        self.state.history_start = self.state.preview;
        self.state.history_failed = false;
        self.state.detached = false;
        self.state.loading_later = false;
        self.state.later_failed = false;
        self.state.jump = None;
        self.seeking = None;
        self.focusing = false;
        self.state.first_unread = None;
        self.state.caught_up = false;
        self.state.reading = false;
        self.read_marker = read_marker.map(ReadMarker::After);
        self.state.seen = seen;
        self.placing_seen = true;
        self.state.notice = None;
        self.state.messages = Arc::new(vec![]);
        self.visible_messages.clear();
        self.state.members = None;
        self.state.selection_version = self.state.selection_version.wrapping_add(1);
        // Typing is followed only in the open conversation, so what's known of others is stale.
        self.state.typing.clear();
        self.state.mention_query = None;
        self.state.pins = None;
        // A search is of the conversation it was made in.
        if self.state.search.is_some() && self.state.search_shown().is_none() {
            self.state.search = None;
        }
        self.state.add_people = None;
        let mut effects = vec![];
        if self.state.preview {
            if !voice_room {
                self.state.messages = Arc::new(self.samples.get(&id).cloned().unwrap_or_default());
                self.state.members = Some(Ok(Arc::new(preview_members(&id))));
            }
        } else if voice_room {
            effects.push(Effect::Backend(Command::CloseRoom));
        } else if locked {
            // Its messages would be refused, so Hushroom doesn't ask for them.
            self.state.room_ready = true;
            self.state.notice = Some("You can't read this channel.".into());
            effects.push(Effect::Backend(Command::CloseRoom));
        } else {
            effects.push(Effect::Backend(Command::Open(id)));
        }
        effects
    }

    pub(super) fn restore_selection(&mut self) -> Vec<Effect> {
        let remembered = self.last_selected.get(&self.state.navigation);
        let next = self
            .state
            .rooms
            .iter()
            .map(Arc::as_ref)
            .find(|room| Some(&room.id) == remembered && self.state.in_scope(room))
            // A message request opens only when chosen.
            .or_else(|| self.state.scoped_rooms().find(|room| !room.request))
            .map(|room| room.id.clone());
        if let Some(id) = next {
            self.select(id)
        } else {
            self.deselect()
        }
    }

    /// Closes the conversation on screen, leaving none selected.
    pub(super) fn deselect(&mut self) -> Vec<Effect> {
        self.close_room()
    }

    /// Closes the conversation on screen because the person asked to, unless
    /// something is open over it. None opens in its place until one is chosen
    /// or another server is gone to; going back shows it again.
    pub(super) fn close_conversation(&mut self) -> Vec<Effect> {
        let Some(place) = self.state.place().filter(|_| !self.state.overlay_open()) else {
            return vec![];
        };
        self.state.record_leaving(place);
        self.closed = true;
        // An edit in progress was of a message in it.
        self.state.edit = None;
        self.deselect()
    }

    fn close_room(&mut self) -> Vec<Effect> {
        let mut effects = vec![];
        self.state.selected = None;
        self.state.confirm_delete = None;
        self.state.confirm_end_poll = None;
        self.state.poll_draft = None;
        self.state.forwarding = None;
        self.state.viewer = None;
        self.state.video = None;
        self.state.voice_message = None;
        self.state.room_ready = false;
        self.state.loading_history = false;
        self.state.history_start = false;
        self.state.history_failed = false;
        self.state.detached = false;
        self.state.loading_later = false;
        self.state.later_failed = false;
        self.seeking = None;
        self.focusing = false;
        self.state.first_unread = None;
        self.read_marker = None;
        self.state.seen = None;
        self.placing_seen = false;
        self.state.notice = None;
        self.state.messages = Arc::new(vec![]);
        self.visible_messages.clear();
        self.state.members = None;
        self.state.selection_version = self.state.selection_version.wrapping_add(1);
        if !self.state.preview {
            effects.push(Effect::Backend(Command::CloseRoom));
        }
        effects
    }

    /// Shows the lists the backend sent, leaving a server or conversation
    /// that disappeared.
    pub(super) fn show_lists(&mut self) -> Vec<Effect> {
        // The pinned rooms listed until now. One the new list leaves out was
        // left or removed, and loses its pin; one never listed yet, as at
        // start, keeps it, and so does every one when the list comes empty,
        // as it does when the store can't be read.
        let was_listed: Vec<String> = if self.listed_rooms.is_empty() {
            vec![]
        } else {
            self.state
                .pinned
                .iter()
                .filter(|id| self.state.rooms.iter().any(|room| room.id == **id))
                .cloned()
                .collect()
        };
        let rooms = chat::sync_list(&mut self.state.rooms, self.listed_rooms.iter());
        if !was_listed.is_empty() {
            let gone: Vec<&String> = was_listed
                .iter()
                .filter(|id| !self.state.rooms.iter().any(|room| room.id == **id))
                .collect();
            self.state.pinned.retain(|id| !gone.contains(&id));
        }
        let servers = chat::sync_list(&mut self.state.servers, self.listed_servers.iter());
        if rooms || servers {
            self.state.list_changes = self.state.list_changes.wrapping_add(1);
        }
        if let Navigation::Server(id) = &self.state.navigation
            && !self.state.servers.iter().any(|server| &server.id == id)
        {
            self.state.navigation = Navigation::DirectMessages;
        }
        if let Some(open_room) = self
            .state
            .selected
            .as_ref()
            .and_then(|sel| self.state.rooms.iter().find(|r| &r.id == sel))
            && !self.state.in_scope(open_room)
        {
            if open_room.direct {
                self.state.navigation = Navigation::DirectMessages;
                return vec![];
            } else if let Some(server) = self
                .state
                .servers
                .iter()
                .find(|s| s.channels.contains(&open_room.id))
            {
                self.state.navigation = Navigation::Server(server.id.clone());
                return vec![];
            }
        }
        if !self
            .state
            .rooms
            .iter()
            .any(|room| Some(&room.id) == self.state.selected.as_ref() && self.state.in_scope(room))
        {
            // A conversation closed on purpose stays closed.
            if self.closed && self.state.selected.is_none() {
                return vec![];
            }
            return self.restore_selection();
        }
        vec![]
    }
}
