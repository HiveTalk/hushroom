//! The menus of servers, their categories and their channels: what they
//! offer beyond a conversation's menu, and the dialogs that make, change
//! and leave them.

use super::*;
use crate::chat::{ChannelKind, ChannelSettings};

/// A category as the channel list heads its channels with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListedCategory {
    /// Its room id, which its menu takes.
    pub id: String,
    pub name: String,
    /// No channel sits in it, so it shows as its heading alone.
    pub empty: bool,
}

/// Asks before leaving a group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeaveDialog {
    /// The server's or group's id and name.
    pub place: String,
    pub name: String,
    pub leaving: bool,
    pub error: Option<String>,
}

/// The longest name and topic a channel's dialog takes.
pub(super) const CHANNEL_NAME_LIMIT: usize = 100;
pub(super) const CHANNEL_TOPIC_LIMIT: usize = 1024;

/// A dialog that makes, changes or deletes a channel or category.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChannelDialog {
    pub ask: ChannelAsk,
    /// The server's id and name.
    pub server: String,
    pub server_name: String,
    /// The name of what it's about: the channel or category, or for one to
    /// make, the category it goes in; empty for none.
    pub name: String,
    /// What it makes, changes or deletes.
    pub kind: ChannelKind,
    /// Its settings as they stand.
    pub settings: Option<ChannelSettings>,
    pub saving: bool,
    pub error: Option<String>,
}

/// What a [`ChannelDialog`] does, with the room id of the channel or
/// category it's about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChannelAsk {
    /// Make one, inside this category, if any.
    Create {
        parent: Option<String>,
    },
    /// Edit an existing Cordn group's name and description.
    Edit(String),
    /// Make a copy of this channel.
    Duplicate(String),
    Delete(String),
}

impl Application {
    /// What the menu of a listed server, category or conversation offers,
    /// in order; nothing for one Hushroom doesn't know.
    pub fn menu_choices(&self, id: &str) -> Vec<MenuChoice> {
        let listed = self.state.menu_choices(id);
        if self.state.preview {
            return listed;
        }
        if self.state.is_category(id) {
            return self.category_choices(id, &listed);
        }
        listed
    }

    /// What a server's header opens: the choices of its menu that its
    /// dropdown lists, in that order, so the two agree.
    pub fn header_choices(&self, server: &str) -> Vec<MenuChoice> {
        #[cfg(feature = "cordn")]
        if crate::cordn_chat::parse_server(server).is_some() {
            let offered = self.menu_choices(server);
            return [
                MenuChoice::CreateChannel,
                MenuChoice::ServerSettings,
                MenuChoice::CopyLink,
            ]
            .into_iter()
            .filter(|choice| offered.contains(choice))
            .collect();
        }
        let _ = server;
        vec![]
    }

    /// Leaves the group the dialog asked about.
    pub(super) fn leave(&mut self) -> Vec<Effect> {
        let Some(dialog) = self.state.leave.as_mut().filter(|dialog| !dialog.leaving) else {
            return vec![];
        };
        dialog.leaving = true;
        dialog.error = None;
        #[cfg(feature = "cordn")]
        {
            let room = dialog.place.clone();
            vec![Effect::Backend(Command::Cordn(
                crate::chat::CordnCommand::LeaveGroup { room },
            ))]
        }
        #[cfg(not(feature = "cordn"))]
        {
            vec![]
        }
    }

    pub(super) fn left(&mut self, place: String, result: Result<(), String>) {
        let Some(dialog) = self
            .state
            .leave
            .as_mut()
            .filter(|dialog| dialog.leaving && dialog.place == place)
        else {
            return;
        };
        match result {
            Ok(()) => {
                self.state.leave = None;
                // Rejoined later, it isn't pinned.
                self.state.pinned.retain(|id| *id != place);
            }
            Err(error) => {
                dialog.leaving = false;
                dialog.error = Some(error);
            }
        }
    }

    /// A category's menu: marking its channels read, then copying its id.
    fn category_choices(&self, id: &str, listed: &[MenuChoice]) -> Vec<MenuChoice> {
        let mut choices = vec![];
        if !self.unread_in_category(id).is_empty() {
            choices.push(MenuChoice::MarkRead);
        }
        choices.extend_from_slice(listed);
        choices.push(MenuChoice::CopyId);
        choices
    }

    /// The room ids of a category's listed channels with messages to read.
    pub fn unread_in_category(&self, id: &str) -> Vec<String> {
        #[cfg(feature = "cordn")]
        if let Some(fid) = crate::cordn_chat::parse_folder(id)
            && let Some(ref snap) = self.state.cordn
        {
            return self
                .state
                .rooms
                .iter()
                .filter(|room| {
                    crate::cordn_chat::parse_room(&room.id)
                        .is_some_and(|gid| snap.folders.folder_of(gid) == Some(fid))
                        && rooms::unread(room)
                })
                .map(|room| room.id.clone())
                .collect();
        }
        let _ = id;
        vec![]
    }

    /// The room id of the category a channel, by its room id, is listed
    /// under, for the menu of the category's heading.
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

    /// A server's categories, in its order.
    pub fn categories(&self, server: &str) -> Vec<ListedCategory> {
        #[cfg(feature = "cordn")]
        if crate::cordn_chat::parse_server(server).is_some() {
            let Some(known) = self.state.servers.iter().find(|known| known.id == server) else {
                return vec![];
            };
            if let Some(ref snap) = self.state.cordn {
                let live = snap.folders.live_folders();
                if !live.is_empty() {
                    let mut listed = Vec::with_capacity(live.len());
                    for folder in live {
                        let has_channel = snap.folders.chats.iter().any(|c| {
                            c.folder_id.value.as_deref() == Some(folder.id.as_str())
                                && known
                                    .channels
                                    .contains(&crate::cordn_chat::room_id(&c.gid))
                        });
                        listed.push(ListedCategory {
                            id: crate::cordn_chat::folder_room_id(&folder.id),
                            name: folder.name.value.clone(),
                            empty: !has_channel,
                        });
                    }
                    return listed;
                }
            }
            let mut seen = HashSet::new();
            let mut listed = Vec::new();
            for room in &self.state.rooms {
                if !known.channels.contains(&room.id) || room.category.is_empty() {
                    continue;
                }
                let id = room
                    .category_id
                    .as_deref()
                    .unwrap_or(&room.category)
                    .to_owned();
                if seen.insert(id.clone()) {
                    listed.push(ListedCategory {
                        id,
                        name: room.category.clone(),
                        empty: false,
                    });
                }
            }
            listed.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
            return listed;
        }
        let _ = server;
        vec![]
    }

    /// Every folder of the account, in its order, as a list of all its
    /// chats heads them; empty when it has none.
    pub fn all_categories(&self) -> Vec<ListedCategory> {
        #[cfg(feature = "cordn")]
        if let Some(ref snap) = self.state.cordn {
            return snap
                .folders
                .live_folders()
                .into_iter()
                .map(|folder| {
                    let id = crate::cordn_chat::folder_room_id(&folder.id);
                    let empty = !self
                        .state
                        .rooms
                        .iter()
                        .any(|room| room.category_id.as_deref() == Some(id.as_str()));
                    ListedCategory {
                        id,
                        name: folder.name.value.clone(),
                        empty,
                    }
                })
                .collect();
        }
        vec![]
    }

    /// Opens the dialog that makes a channel of `kind` from a server's menu,
    /// or from a channel's, one like it in its category.
    pub(super) fn new_channel(&mut self, place: String, kind: ChannelKind) -> Vec<Effect> {
        let choice = if kind == ChannelKind::Category {
            MenuChoice::CreateCategory
        } else {
            MenuChoice::CreateChannel
        };
        if !self.menu_choices(&place).contains(&choice) {
            return vec![];
        }
        let parent = self.category_of(&place);
        let name = parent
            .as_deref()
            .and_then(|category| {
                self.categories(&self.server_of(category)?)
                    .into_iter()
                    .find(|known| known.id == category)
            })
            .map(|category| category.name)
            .unwrap_or_default();
        let kind = match self.state.rooms.iter().find(|room| room.id == place) {
            Some(room) if room.voice => ChannelKind::Voice,
            Some(_) => ChannelKind::Text,
            None => kind,
        };
        self.open_channel_dialog(
            &place,
            ChannelAsk::Create { parent },
            name,
            kind,
            Some(ChannelSettings::default()),
        );
        vec![]
    }

    /// Opens a channel's or category's dialog from its menu: to change it,
    /// or to make sure before deleting it.
    pub(super) fn ask_channel(&mut self, ask: ChannelAsk) -> Vec<Effect> {
        let (room, choice) = match &ask {
            ChannelAsk::Edit(room) => (room.clone(), MenuChoice::EditChannel),
            ChannelAsk::Duplicate(room) => (room.clone(), MenuChoice::DuplicateChannel),
            ChannelAsk::Delete(room) => (room.clone(), MenuChoice::DeleteChannel),
            ChannelAsk::Create { .. } => return vec![],
        };
        let cordn_folder = {
            #[cfg(feature = "cordn")]
            {
                crate::cordn_chat::parse_folder(&room).is_some()
                    && matches!(&ask, ChannelAsk::Edit(_) | ChannelAsk::Delete(_))
            }
            #[cfg(not(feature = "cordn"))]
            {
                false
            }
        };
        if !cordn_folder && !self.menu_choices(&room).contains(&choice) {
            return vec![];
        }
        let kind = self.channel_kind(&room);
        let name = if matches!(ask, ChannelAsk::Edit(_)) {
            self.name_to_edit(&room)
        } else {
            self.channel_title(&room)
        };
        #[cfg(feature = "cordn")]
        let topic = if matches!(ask, ChannelAsk::Edit(_)) {
            self.state
                .cordn
                .as_ref()
                .and_then(|s| s.room_descriptions.get(&room))
                .cloned()
                .unwrap_or_default()
        } else {
            String::new()
        };
        #[cfg(not(feature = "cordn"))]
        let topic = String::new();
        let settings = ChannelSettings {
            name: if matches!(ask, ChannelAsk::Delete(_)) {
                String::new()
            } else {
                name.clone()
            },
            topic,
            ..Default::default()
        };
        self.open_channel_dialog(&room, ask, name, kind, Some(settings));
        vec![]
    }

    /// The server id of the coordinator a place names.
    fn server_of(&self, room: &str) -> Option<String> {
        #[cfg(feature = "cordn")]
        {
            if crate::cordn_chat::parse_server(room).is_some() {
                return Some(room.to_owned());
            }
            if crate::cordn_chat::parse_folder(room).is_some() {
                return self
                    .state
                    .servers
                    .iter()
                    .find(|server| crate::cordn_chat::parse_server(&server.id).is_some())
                    .map(|server| server.id.clone());
            }
            if crate::cordn_chat::parse_room(room).is_some() {
                return self
                    .state
                    .servers
                    .iter()
                    .find(|server| server.channels.contains(&room.to_owned()))
                    .map(|server| server.id.clone());
            }
        }
        let _ = room;
        None
    }

    /// Opens the dialog that changes a group's name and description, from
    /// its menu.
    pub(super) fn open_channel_settings(&mut self, room: String) -> Vec<Effect> {
        if !self.menu_choices(&room).contains(&MenuChoice::EditChannel) {
            return vec![];
        }
        #[cfg(feature = "cordn")]
        if crate::cordn_chat::parse_room(&room).is_some() {
            let name = self.name_to_edit(&room);
            let topic = self
                .state
                .cordn
                .as_ref()
                .and_then(|s| s.room_descriptions.get(&room))
                .cloned()
                .unwrap_or_default();
            let settings = ChannelSettings {
                name: name.clone(),
                topic,
                ..Default::default()
            };
            let ask = ChannelAsk::Edit(room.clone());
            self.open_channel_dialog(&room, ask, name, ChannelKind::Text, Some(settings));
        }
        vec![]
    }

    /// What a room is: a text or voice channel, or a category.
    pub(super) fn channel_kind(&self, room: &str) -> ChannelKind {
        if self.state.is_category(room) {
            return ChannelKind::Category;
        }
        let voice = self
            .state
            .rooms
            .iter()
            .any(|known| known.id == room && known.voice);
        if voice {
            ChannelKind::Voice
        } else {
            ChannelKind::Text
        }
    }

    /// A channel's or category's name, as the sidebar lists it.
    pub fn channel_title(&self, room: &str) -> String {
        if let Some(listed) = self.state.rooms.iter().find(|known| known.id == room) {
            return listed.name.clone();
        }
        #[cfg(feature = "cordn")]
        if let Some(fid) = crate::cordn_chat::parse_folder(room)
            && let Some(ref snap) = self.state.cordn
            && let Some(folder) = snap
                .folders
                .live_folders()
                .into_iter()
                .find(|f| f.id == fid)
        {
            return folder.name.value.clone();
        }
        String::new()
    }

    /// The name a dialog that changes a room starts with. A DM listed under
    /// the other person's name has no name of its own, and its field starts
    /// empty: saving it unchanged must not name the DM after them.
    pub fn name_to_edit(&self, room: &str) -> String {
        #[cfg(feature = "cordn")]
        if self
            .state
            .rooms
            .iter()
            .any(|known| known.id == room && known.direct)
        {
            return self
                .state
                .cordn
                .as_ref()
                .and_then(|s| s.room_details.get(room))
                .and_then(|d| d.own_name.clone())
                .unwrap_or_default();
        }
        self.channel_title(room)
    }

    pub(super) fn open_channel_dialog(
        &mut self,
        place: &str,
        ask: ChannelAsk,
        name: String,
        kind: ChannelKind,
        settings: Option<ChannelSettings>,
    ) {
        let server = self.server_of(place).unwrap_or_else(|| place.to_owned());
        let server_name = self
            .state
            .servers
            .iter()
            .find(|known| known.id == server)
            .map(|known| known.name.clone())
            .unwrap_or_default();
        self.state.channel_dialog = Some(ChannelDialog {
            ask,
            server,
            server_name,
            name,
            kind,
            settings,
            saving: false,
            error: None,
        });
    }

    /// Carries out the channel dialog with what it was given: of `kind`, text
    /// or voice, for a channel it makes.
    pub(super) fn save_channel(
        &mut self,
        kind: ChannelKind,
        settings: ChannelSettings,
    ) -> Vec<Effect> {
        let Some(dialog) = self
            .state
            .channel_dialog
            .as_mut()
            .filter(|dialog| !dialog.saving && dialog.settings.is_some())
        else {
            return vec![];
        };
        let kind = match dialog.ask {
            // Making a channel chooses text or voice; a category stays one,
            // and a channel stays what it was.
            ChannelAsk::Create { .. } if dialog.kind != ChannelKind::Category => {
                if kind == ChannelKind::Category {
                    ChannelKind::Text
                } else {
                    kind
                }
            }
            _ => dialog.kind,
        };
        let mut settings = settings;
        settings.name = settings.name.trim().to_owned();
        let deleting = matches!(dialog.ask, ChannelAsk::Delete(_));
        // A DM without a name of its own is named after the other person:
        // clearing its name gives it that back.
        let direct = matches!(&dialog.ask, ChannelAsk::Edit(room)
            if self.state.rooms.iter().any(|known| known.id == *room && known.direct));
        let problem = if deleting {
            None
        } else if settings.name.is_empty() && !direct {
            Some("Give it a name.".to_owned())
        } else if settings.name.chars().count() > CHANNEL_NAME_LIMIT {
            Some(format!(
                "Names can be up to {CHANNEL_NAME_LIMIT} characters."
            ))
        } else if settings.topic.chars().count() > CHANNEL_TOPIC_LIMIT {
            Some(format!(
                "Topics can be up to {CHANNEL_TOPIC_LIMIT} characters."
            ))
        } else {
            None
        };
        if let Some(problem) = problem {
            dialog.error = Some(problem);
            return vec![];
        }
        dialog.saving = true;
        dialog.error = None;
        dialog.kind = kind;
        #[cfg(feature = "cordn")]
        {
            let is_cat = kind == ChannelKind::Category
                || matches!(
                    &dialog.ask,
                    ChannelAsk::Edit(r) | ChannelAsk::Delete(r)
                        if crate::cordn_chat::parse_folder(r).is_some()
                );
            if is_cat {
                let folders = self
                    .state
                    .cordn
                    .as_ref()
                    .map(|s| s.folders.clone())
                    .unwrap_or_default();
                let by = self
                    .state
                    .cordn
                    .as_ref()
                    .map(|s| {
                        let pk = s.pubkey_hex.as_str();
                        pk.get(..8).unwrap_or(pk).to_owned()
                    })
                    .filter(|b| !b.is_empty())
                    .unwrap_or_else(|| "hushroom".to_owned());
                let now_s = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(1_700_000_000);
                let next_folders = match dialog.ask.clone() {
                    ChannelAsk::Create { .. } => {
                        match folders.create(&settings.name, now_s, &by) {
                            Some((next, _)) => next,
                            None => folders,
                        }
                    }
                    ChannelAsk::Edit(room) => {
                        if let Some(fid) = crate::cordn_chat::parse_folder(&room) {
                            folders.rename(fid, &settings.name, now_s, &by)
                        } else {
                            folders
                        }
                    }
                    ChannelAsk::Delete(room) => {
                        if let Some(fid) = crate::cordn_chat::parse_folder(&room) {
                            folders.delete_folder(fid, now_s, &by)
                        } else {
                            folders
                        }
                    }
                    ChannelAsk::Duplicate(_) => return vec![],
                };
                self.state.channel_dialog = None;
                return vec![Effect::Backend(Command::Cordn(
                    crate::chat::CordnCommand::SaveFolders {
                        folders: next_folders,
                    },
                ))];
            }
            let command = match dialog.ask.clone() {
                ChannelAsk::Create { .. } => crate::chat::CordnCommand::CreateGroup {
                    name: settings.name,
                    description: settings.topic,
                    coordinator: crate::cordn_chat::parse_server(&dialog.server)
                        .map(str::to_owned),
                    voice: kind == chat::ChannelKind::Voice,
                    icon: None,
                    picture: None,
                    members: Vec::new(),
                    admins: Vec::new(),
                },
                ChannelAsk::Edit(room) => crate::chat::CordnCommand::UpdateGroupMetadata {
                    room,
                    name: Some(settings.name),
                    description: Some(settings.topic),
                    icon: None,
                    picture: None,
                },
                ChannelAsk::Duplicate(_) | ChannelAsk::Delete(_) => return vec![],
            };
            vec![Effect::Backend(Command::Cordn(command))]
        }
        #[cfg(not(feature = "cordn"))]
        {
            let _ = settings;
            vec![]
        }
    }

    /// Closes the channel dialog once the backend did what it asked, opening
    /// a text channel it made; or says why not.
    pub(super) fn channel_saved(&mut self, result: Result<Option<String>, String>) {
        if let Some(dialog) = self
            .state
            .channel_dialog
            .as_mut()
            .filter(|dialog| dialog.saving)
        {
            match result {
                Ok(made) => {
                    if dialog.kind == ChannelKind::Text {
                        self.pending_open = made;
                    }
                    self.state.channel_dialog = None;
                }
                Err(error) => {
                    dialog.saving = false;
                    dialog.error = Some(error);
                }
            }
            return;
        }
        #[cfg(feature = "cordn")]
        if self.state.cordn.is_some() {
            match result {
                Ok(Some(made)) => {
                    self.state.join = None;
                    self.pending_open = Some(made);
                }
                Ok(None) => {}
                Err(error) => {
                    if let Some(join) = self.state.join.as_mut() {
                        join.error = Some(error);
                    } else {
                        self.state.notice = Some(error);
                    }
                }
            }
        }
    }
}
