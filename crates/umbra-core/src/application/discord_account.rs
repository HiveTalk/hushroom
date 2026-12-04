//! The linked Discord account: its friends and requests, linking, the custom status, and what its snapshots list.

use super::{members, *};

impl Application {
    pub(super) fn open_dm_screen(&mut self, screen: DmScreen) -> Vec<Effect> {
        if self.state.dm_screen == Some(screen)
            || self.state.navigation != Navigation::DirectMessages
        {
            return vec![];
        }
        let open = self.state.dm_screen.is_some();
        if !self.state.nav_walking {
            let previous = self.state.place();
            self.state.record_visit(previous, &HistoryPlace::Dm(screen));
        }
        self.state.dm_screen = Some(screen);
        if open { vec![] } else { self.deselect() }
    }

    pub(super) fn add_friend(&mut self, username: String) -> Vec<Effect> {
        let username = username.trim().trim_start_matches('@').to_lowercase();
        let Some(dialog) = self
            .state
            .add_friend
            .as_mut()
            .filter(|dialog| !dialog.sending)
        else {
            return vec![];
        };
        if username.is_empty() {
            return vec![];
        }
        dialog.sending = true;
        dialog.outcome = None;
        vec![Effect::Backend(Command::Discord(
            DiscordCommand::AddFriend { username },
        ))]
    }

    pub(super) fn set_custom_status(
        &mut self,
        emoji: Option<String>,
        text: String,
        clear_after: ClearAfter,
    ) -> Vec<Effect> {
        let text = text.trim().to_owned();
        let emoji = emoji.filter(|emoji| !emoji.is_empty());
        if text.is_empty() && emoji.is_none() {
            return self.dispatch(Action::ClearCustomStatus);
        }
        let (emoji, emoji_id) = match emoji {
            Some(name) if name.contains(':') => match self.status_emoji(&name) {
                Ok(found) => (
                    Some(found.text.trim_matches(':').to_owned()),
                    Some(found.id),
                ),
                Err(error) => {
                    if let Some(editor) = &mut self.state.status_editor {
                        editor.error = Some(error.into());
                    }
                    return vec![];
                }
            },
            emoji => (emoji, None),
        };
        let status = chat::CustomStatus {
            text,
            emoji,
            emoji_id,
            expires_at_ms: clear_after.at(chrono::Local::now()),
        };
        self.save_status(Some(status))
    }

    pub(super) fn answer_request(&mut self, accept: bool) -> Vec<Effect> {
        match self.state.selected_room() {
            Some(room) if room.request && self.state.discord_online => {
                vec![Effect::Backend(Command::Discord(
                    DiscordCommand::AnswerRequest {
                        room: room.id.clone(),
                        accept,
                    },
                ))]
            }
            _ => vec![],
        }
    }

    /// Keeps the profile beside a one-to-one DM to the open DM's other
    /// person, fetching the rest of a Discord profile once per person.
    pub(super) fn show_panel_profile(&mut self) -> Vec<Effect> {
        let room = self.state.one_to_one().filter(|_| self.state.profile_panel);
        let Some((room, person)) = room.and_then(|room| Some((room, room.person.clone()?))) else {
            self.state.panel_profile = None;
            return vec![];
        };
        if self
            .state
            .panel_profile
            .as_ref()
            .is_some_and(|view| view.profile.id == person)
        {
            return vec![];
        }
        let fetch = room.network == Network::Discord && !self.state.preview;
        let (room, profile) = (room.id.clone(), dm_profile(room, person.clone()));
        self.state.panel_profile = Some(ProfileView {
            profile,
            large: false,
            loading: fetch,
            kept: false,
            note: None,
            ..Default::default()
        });
        if fetch {
            vec![Effect::Backend(Command::Discord(DiscordCommand::Profile {
                room,
                user: person,
                effect: self.state.cosmetics.effects,
                // The DM's panel draws no frame, so nothing of one is fetched.
                frame: false,
            }))]
        } else {
            vec![]
        }
    }

    /// Reading the newest messages of an unread Discord channel reads it,
    /// as Discord's client does: once they're in view with the window in
    /// front, and the "New" divider is placed, so the view isn't about to
    /// jump to it, and Mark Unread didn't mark it unread since it opened. A
    /// forum reads on showing it. Matrix rooms are read in the backend.
    pub(super) fn mark_discord_read(&self) -> Vec<Effect> {
        match self.state.selected_room() {
            Some(room)
                // A window of older messages doesn't read the newest.
                if self.state.room_ready
                    && !self.state.detached
                    && (room.forum || self.state.reading && self.read_marker.is_none())
                    && room.network == Network::Discord
                    && (room.unread > 0 || room.mentions > 0)
                    && self.held_unread.as_ref() != Some(&room.id) =>
            {
                vec![Effect::Backend(Command::MarkRead {
                    room: room.id.clone(),
                    sync: self.state.sync_discord_reads,
                })]
            }
            _ => vec![],
        }
    }

    pub(super) fn list_discord(&mut self) -> Vec<Effect> {
        #[allow(unused_mut)]
        let mut effects = vec![];
        effects.extend(self.show_lists());
        effects
    }

    /// Sends the custom status to Discord from its dialog.
    pub(super) fn save_status(&mut self, status: Option<chat::CustomStatus>) -> Vec<Effect> {
        let Some(editor) = self
            .state
            .status_editor
            .as_mut()
            .filter(|editor| !editor.saving)
        else {
            return vec![];
        };
        editor.saving = true;
        editor.error = None;
        vec![Effect::Backend(Command::Discord(
            DiscordCommand::SetCustomStatus(status),
        ))]
    }

    /// The custom emoji for a status, by its `:name:` or its `name:id` key,
    /// which only Nitro may use.
    pub(super) fn status_emoji(&self, name: &str) -> Result<chat::CustomEmoji, &'static str> {
        let _ = name;
        Err("Discord isn't linked on this device.")
    }

    pub(super) fn change_relationship(
        &mut self,
        user: String,
        change: chat::RelationshipChange,
        location: &'static str,
    ) -> Vec<Effect> {
        if self.state.discord_user.is_none() || self.state.preview {
            return vec![];
        }
        vec![Effect::Backend(Command::Discord(
            DiscordCommand::Relationship {
                user,
                change,
                location,
            },
        ))]
    }

    /// Opens a dialog about a Discord user, from their DM's menu, their
    /// menu as a server member or their profile's, which `location` names,
    /// fetching the note it shows. A server's own dialogs open through
    /// [`Self::ask_member`].
    pub(super) fn ask_person(
        &mut self,
        user: String,
        ask: PersonAsk,
        location: &'static str,
    ) -> Vec<Effect> {
        if self.state.discord_user.is_none()
            || self.state.preview
            || self.state.relation(&user) == Relation::Me
            || user.starts_with('@')
        {
            return vec![];
        }
        if ask == PersonAsk::Call && self.state.skip_call_prompt {
            return self.call_person(user);
        }
        let friend = self.state.friends.iter().find(|friend| friend.id == user);
        // As their DM names them, or the open channel, or their profile.
        let name = self
            .state
            .dm_with(&user)
            .map(|room| room.name.clone())
            .or_else(|| self.state.person(&user).map(|person| person.name))
            .or_else(|| friend.map(|friend| friend.name.clone()))
            .or_else(|| {
                self.state
                    .profile
                    .as_ref()
                    .filter(|view| view.profile.id == user)
                    .map(|view| view.profile.name.clone())
            });
        let Some(name) = name else {
            return vec![];
        };
        let text = match ask {
            PersonAsk::Note => None,
            PersonAsk::Nickname => match friend {
                Some(friend) => Some(friend.nickname.clone().unwrap_or_default()),
                None => return vec![],
            },
            PersonAsk::Call | PersonAsk::Unfriend | PersonAsk::Block => Some(String::new()),
            PersonAsk::ServerNickname | PersonAsk::Timeout | PersonAsk::Kick | PersonAsk::Ban => {
                return vec![];
            }
        };
        self.state.person_dialog = Some(PersonDialog {
            user: user.clone(),
            name,
            ask,
            location,
            text,
            saving: false,
            error: None,
            server: None,
            choice: 0,
        });
        if ask == PersonAsk::Note {
            vec![Effect::Backend(Command::Discord(DiscordCommand::Note {
                user,
            }))]
        } else {
            vec![]
        }
    }

    /// Carries out what the person dialog asks for: saving the note or
    /// nickname written, unfriending or blocking, or a member's change with
    /// its reason.
    pub(super) fn answer_person(&mut self, text: String) -> Vec<Effect> {
        let Some(dialog) = self
            .state
            .person_dialog
            .as_mut()
            .filter(|dialog| !dialog.saving && dialog.text.is_some())
        else {
            return vec![];
        };
        let user = dialog.user.clone();
        let location = dialog.location;
        let text = text.trim().to_owned();
        let command = match dialog.ask {
            PersonAsk::Call => {
                self.state.person_dialog = None;
                return self.call_person(user);
            }
            PersonAsk::Note => DiscordCommand::SetNote { user, note: text },
            PersonAsk::Nickname => DiscordCommand::SetNickname {
                user,
                nickname: text,
            },
            PersonAsk::Unfriend | PersonAsk::Block => {
                let change = if dialog.ask == PersonAsk::Block {
                    chat::RelationshipChange::Block
                } else {
                    chat::RelationshipChange::Unfriend
                };
                self.state.person_dialog = None;
                // Discord's client names a confirmation by the menu it came from.
                return self.change_relationship(user, change, location);
            }
            PersonAsk::ServerNickname | PersonAsk::Timeout | PersonAsk::Kick | PersonAsk::Ban => {
                let Some(server) = dialog.server.clone() else {
                    return vec![];
                };
                #[cfg(feature = "cordn")]
                if dialog.ask == PersonAsk::Kick && Network::of(&server) == Network::Cordn {
                    dialog.saving = true;
                    dialog.error = None;
                    return vec![Effect::Backend(Command::Cordn(
                        crate::chat::CordnCommand::RemoveMember {
                            room: server,
                            member: user,
                        },
                    ))];
                }
                let change = members::change(dialog.ask, dialog.choice, text);
                DiscordCommand::Member {
                    server,
                    user,
                    change,
                }
            }
        };
        dialog.saving = true;
        dialog.error = None;
        vec![Effect::Backend(Command::Discord(command))]
    }

    /// Forgets the Discord account after it was unlinked.
    pub(super) fn forget_discord(&mut self) -> Vec<Effect> {
        self.state.discord_linked = false;
        self.state.discord_online = false;
        self.state.discord_user = None;
        self.state.discord_friends = Arc::default();
        self.state.discord_blocked.clear();
        self.state.discord_ignored = Arc::default();
        self.forget_activity_feed();
        self.state.person_dialog = None;
        self.state.server_settings = None;
        self.state.channel_settings = None;
        self.state.browse = None;
        self.state.mfa.clear();
        self.state.friends.clear();
        self.state.friend_requests.clear();
        self.state.custom_status = None;
        self.state.discord_show_game = false;
        self.state.discord_playing = None;
        self.state.discord_activities = Default::default();
        self.state.join_sounds.clear();
        self.state.sound_catalog = None;
        self.show_lists()
    }
}
