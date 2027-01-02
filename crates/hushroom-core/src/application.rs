//! Shared client behavior. UI adapters dispatch actions and render the resulting state.
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
};

use crate::{
    chat::{
        self, ChatMember, ChatMessage, ChatRoom, ChatServer, Command, Event, ForwardFailure,
        Picture, Profile, ProfileRole, Reaction, Reacts, Reply, Role, rooms_with_member,
    },
    mention::{self, Candidate, Target},
    network::Network,
    voice::{self, Phase},
};

mod calls;
pub(crate) mod compose;
mod cosmetics;
mod header;
mod join;
mod members;
mod messages;
mod place_search;
mod places;
mod polls;
mod preview;
mod profiles;
mod reactions;
mod rooms;
mod session;

pub use cosmetics::Cosmetics;
pub use join::JoinDialog;
pub use place_search::Place;
pub use places::{ChannelAsk, ChannelDialog, LeaveDialog, ListedCategory};
pub use polls::{
    ANSWER_LIMIT, DraftAnswer, POLL_ANSWERS, POLL_DURATION_LABELS, POLL_HOURS, PollDraft, PollEdit, QUESTION_LIMIT,
};
pub use reactions::{ReactionTip, ReactionsWindow, TIP_PEOPLE};
pub use rooms::{MenuChoice, network_id, network_link};

use calls::call_sounds;
use compose::has_markdown;
use preview::{preview_card, preview_description, preview_members, sample_actions};

/// How many people the composer suggests for an `@` word.
const MENTION_SUGGESTIONS: usize = 8;

const STOPPED: &str = "The connection has stopped. Restart Hushroom to restore your session.";

/// Reactions offered before someone has used any, in order.
pub const DEFAULT_REACTIONS: [&str; 4] = ["👍", "❤️", "😂", "🎉"];

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum Navigation {
    #[default]
    DirectMessages,
    Server(String),
}

/// The dialog that asks before removing someone from a group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersonDialog {
    pub user: String,
    /// Their name, as the group shows it.
    pub name: String,
    pub ask: PersonAsk,
    pub saving: bool,
    pub error: Option<String>,
    /// The group, by its room id.
    pub group: String,
}

/// What a [`PersonDialog`] asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PersonAsk {
    /// Removing them from the group.
    Kick,
}

/// A conversation's pinned messages, while their list is open.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pins {
    pub room: String,
    /// The latest pinned first; `None` while they're on their way.
    pub messages: Option<Result<Vec<ChatMessage>, String>>,
}

/// A search of a conversation, while its results show.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Search {
    /// Where it looks: the conversation's room id.
    pub place: String,
    /// It looks in every conversation, not only in `place`; the backend
    /// reads them and each result names its own room.
    pub everywhere: bool,
    /// How many results the backend was last asked for, when it looks
    /// everywhere: an answer to any other request is an old one.
    pub asked: u32,
    pub query: String,
    /// How many messages it found in all, of which `results` are loaded,
    /// the newest first.
    pub total: u32,
    pub results: Vec<chat::SearchHit>,
    /// Where the next page of results starts among them all.
    pub next: u32,
    /// A page of results is on its way.
    pub loading: bool,
    pub error: Option<String>,
}

impl Search {
    /// Found messages are still to load.
    pub fn more(&self) -> bool {
        self.next < self.total
    }
}

/// Inviting people to a room, while the picker is open.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AddPeople {
    pub room: String,
    pub query: String,
    /// Those chosen, by user id, in the order chosen.
    pub chosen: Vec<String>,
    pub adding: bool,
    pub error: Option<String>,
}

/// Who a people search found, as [`Event::People`] answered it. The one
/// search there is a time: the invite popover and the join dialog never
/// ask at once.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PeopleSearch {
    pub query: String,
    pub found: Vec<chat::Contact>,
}

/// The most conversations a message is forwarded to at once, as Discord's
/// client allows.
pub const FORWARD_LIMIT: usize = 5;

/// A message being forwarded, while its dialog is open.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Forwarding {
    /// The room the message is in, and its item there.
    pub room: String,
    pub item: String,
    /// What the dialog shows of it: its text, or its first file's name.
    pub quote: String,
    /// The conversations chosen, in the order chosen, up to
    /// [`FORWARD_LIMIT`].
    pub chosen: Vec<String>,
    /// The message added to it when it was last sent, which the dialog
    /// shows again after a failure.
    pub note: String,
    /// Why it couldn't be forwarded to those chosen, after a try that
    /// failed there.
    pub error: Option<String>,
    /// What the dialog's search looks for.
    pub query: String,
}

/// The conversations this account used, which the quick switcher lists
/// before a search; see [`AppState::switcher_places`].
#[derive(Default)]
pub struct PlacesUsed {
    /// The conversations opened this session, the latest first, up to
    /// sixteen.
    visited: Vec<String>,
    /// Counts changes to those opened lately.
    changes: u64,
}

/// A forward sent, until each conversation it went to answers.
struct ForwardSent {
    forwarding: Forwarding,
    waiting: Vec<String>,
    /// Where it wasn't forwarded, and why.
    failed: Vec<(String, String)>,
    /// Where the message added to it wasn't sent, and why.
    notes_unsent: Vec<(String, String)>,
}

/// An image attachment shown large, and the message's other images to step to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Viewer {
    pub item: String,
    /// The attachment shown, by its place in the message.
    pub index: usize,
    /// Images at viewing size by attachment: `None` while one downloads,
    /// else the image or why it can't show.
    pub pictures: HashMap<usize, Option<Result<Arc<Picture>, &'static str>>>,
    /// The picture in front decoded again larger, for a zoom past its
    /// viewing size. Only one is held, and it goes when another picture
    /// comes to the front or the viewer closes.
    pub sharp: Option<Sharp>,
}

/// A larger decode of the viewer's picture in front: see [`Viewer::sharp`].
#[derive(Clone, Debug, PartialEq)]
pub struct Sharp {
    /// The attachment, by its place in the message.
    pub index: usize,
    /// The largest long side wanted, in pixels.
    pub side: u32,
    /// The largest long side asked of the backend for it.
    pub asked: u32,
    /// The larger copy held, until one larger still comes.
    pub picture: Option<Arc<Picture>>,
}

/// A person's profile card: beside the member list, or large over the window.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProfileView {
    pub profile: Profile,
    pub large: bool,
    /// The groups this account shares with them, in the room list's order;
    /// `None` until it's known.
    pub groups: Option<Vec<CommonGroup>>,
}

/// A group a profile's person is in with this account.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommonGroup {
    /// As in [`ChatRoom::id`].
    pub room: String,
    pub name: String,
    pub description: String,
    /// The address of its picture, and the emoji or letter that stands for
    /// it without one.
    pub picture: Option<String>,
    pub mark: Option<String>,
    pub voice: bool,
}

/// Somewhere the main area shows, which the title bar's back and forward
/// arrows return to. Settings are not one: they open over the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HistoryPlace {
    /// A conversation, by its room id.
    Room(String),
}

/// What the composer's next send does in a room, besides sending a new message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Compose {
    Reply {
        item: String,
        author: String,
        body: String,
        /// Whether the reply notifies the person it replies to.
        ping: bool,
    },
}

/// A message of this account's being edited in place: its own field, apart
/// from the room's draft and from a reply the composer has open. One
/// message is edited at a time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Editing {
    /// The room the message is in.
    pub room: String,
    pub item: String,
    /// The text as it stands in the field.
    pub text: String,
    /// The text the field started with, to tell an edit that changed nothing.
    pub original: String,
}

#[derive(Default)]
pub struct AppState {
    pub voice: voice::State,
    /// The events of each group that has any, by room id: those not
    /// cancelled when the group's events were last read, past ones too.
    pub calendars: std::collections::BTreeMap<String, Vec<crate::calendar_event::Listed>>,
    /// DMs pinned to the top of the DM list, and groups to the top of
    /// their coordinator's list and category, on this device, by room id,
    /// the first pinned first.
    pub pinned: Vec<String>,
    pub person_dialog: Option<PersonDialog>,
    /// The join dialog, while it's open.
    pub join: Option<JoinDialog>,
    /// The dialog that makes, changes or deletes a channel or category,
    /// while it's open.
    pub channel_dialog: Option<ChannelDialog>,
    /// Asks before leaving a group, while it's open.
    pub leave: Option<LeaveDialog>,
    /// Whether a one-to-one DM shows its other person's profile beside it.
    pub profile_panel: bool,
    /// That profile, for the open DM.
    pub panel_profile: Option<ProfileView>,
    /// Whether a new reply notifies the person it replies to, until it's
    /// switched for that reply.
    pub reply_ping: bool,
    /// Tracking parameters come out of the links in sent messages.
    pub strip_tracking: bool,
    /// What is fetched from other people's servers without being asked for.
    pub media: chat::MediaPrivacy,
    /// Nameplates aren't fetched or shown, in member lists or on the
    /// account's card.
    pub hide_nameplates: bool,
    /// A call from someone's menu starts without asking first.
    pub skip_call_prompt: bool,
    /// Which of the cosmetics people wear show, and are fetched.
    pub cosmetics: Cosmetics,
    pub switch_voice: Option<String>,
    /// A stream to watch once its call connects and they show sharing in
    /// it, as clicking them in the channel list asks: the voice channel and
    /// their user id. Discord drops a watch made before.
    pub pending_watch: Option<(String, String)>,
    /// A video call's room: the camera goes on once its call connects.
    pub pending_camera: Option<String>,
    /// The places visited before this one, newest last, and those stepped
    /// back from, for the title bar's back and forward arrows.
    pub nav_back: Vec<HistoryPlace>,
    pub nav_forward: Vec<HistoryPlace>,
    /// A step through that history is under way: it records no visit.
    pub nav_walking: bool,
    pub account: Option<String>,
    #[cfg(feature = "cordn")]
    /// Shared, not copied: a view that wants all of it clones the `Arc`.
    pub cordn: Option<Arc<chat::CordnSnapshot>>,
    /// The account's secret key while the person has asked to see it, and
    /// at no other time. It is kept out of the snapshot above, which is
    /// replaced and copied on every update.
    #[cfg(feature = "cordn")]
    pub revealed_secret_key: Option<hushroom_cordn::secret::SecretString>,
    /// The URI another device pairs with, kept the same way: here only
    /// while the person has asked to see it.
    #[cfg(feature = "cordn")]
    pub revealed_pairing_uri: Option<hushroom_cordn::secret::SecretString>,
    /// The account's name, avatar address and connection status, where the
    /// network gives them; a Discord-only build shows Discord's.
    pub account_name: Option<String>,
    /// The account's Discord username, shown in place of its status while
    /// the pointer is on the account card.
    pub account_username: Option<String>,
    pub account_avatar: Option<String>,
    /// The decoration around the account's avatar and its nameplate, which
    /// the account card at the bottom of the sidebar shows; Discord's.
    pub account_decoration: Option<Arc<str>>,
    /// The profile effects fetched lately, oldest first, which the profiles
    /// shown name.
    pub profile_effects: Vec<Arc<crate::chat::ProfileEffect>>,
    pub account_nameplate: Option<crate::chat::Nameplate>,
    /// The account's own Discord profile, for its card's banner, theme, name
    /// and badges, once its card asked for it.
    pub account_profile: Option<Arc<Profile>>,
    pub account_status: Option<String>,
    pub preview: bool,
    pub busy: bool,
    pub trusted: bool,
    pub online: bool,
    pub storage: Option<&'static str>,
    pub notice: Option<String>,
    /// Shared with the networks' lists they're shown from.
    pub rooms: Vec<Arc<ChatRoom>>,
    pub servers: Vec<Arc<ChatServer>>,
    /// What the card of a server's emoji shows of it beyond its name and icon,
    /// by server id, once Discord answered for it: how many of its members are
    /// online, and whether Discover lists it.
    pub server_previews: HashMap<String, chat::ServerPreview>,
    /// What Discord last answered for a server tag's card, by the id of the
    /// server it asked about; the card shows it while it's for its server.
    pub tag_server: Option<(String, chat::TagServerAnswer)>,
    /// Who else is typing, by room.
    pub typing: HashMap<String, Vec<String>>,
    /// The `@` or `#` word being typed in the composer, if any: its sigil and
    /// what follows it.
    pub mention_query: Option<(char, String)>,
    /// Server icons and avatars that arrived, by address; those off screen
    /// go once many have.
    pub pictures: HashMap<String, Arc<Picture>>,
    /// Counts pictures arriving and going, so a client can tell when its own
    /// copies of them are out of date.
    pub picture_changes: u64,
    /// Counts changes to Discord servers' categories, and to the roles that
    /// decide who sees them, so a client can tell when
    /// [`Application::categories`] may list others.
    pub category_changes: u64,
    /// Counts changes to [`Self::rooms`] and [`Self::servers`], so a client
    /// can tell when its own copies of them are out of date. Whatever
    /// changes either counts it.
    pub list_changes: u64,
    pub navigation: Navigation,
    pub selected: Option<String>,
    /// The selected voice channel shows its chat in place of its call.
    pub voice_chat: bool,
    pub room_ready: bool,
    pub messages: Arc<Vec<Arc<ChatMessage>>>,
    /// The selected room's joined members, by role and then name; `None` while loading.
    /// Shared, so a channel's kept view holds the same list, and a list that
    /// came anew is one the UI can tell from the one it showed.
    pub members: Option<Result<Arc<Vec<ChatMember>>, &'static str>>,
    /// A page of earlier history is on its way.
    pub loading_history: bool,
    /// The selected room's first message is loaded, so there's no earlier
    /// history to load.
    pub history_start: bool,
    /// Loading earlier history failed. It loads again only when asked
    /// with [`Action::Earlier`], rather than as the timeline scrolls.
    pub history_failed: bool,
    /// The timeline is a window of older messages, such as those around one
    /// jumped to, that doesn't reach the newest: live messages don't go in
    /// it, and the room counts them as unread. Newer pages load as it
    /// scrolls to its end, and [`Action::JumpToPresent`] leaves it.
    pub detached: bool,
    /// A page of newer messages, after the window, is on its way.
    pub loading_later: bool,
    /// Loading newer messages failed. They load again only when asked with
    /// [`Action::Later`], rather than as the timeline scrolls.
    pub later_failed: bool,
    /// The message the timeline should bring into view and highlight, and a
    /// count that changes with each jump, even to the same message.
    pub jump: Option<(String, u64)>,
    /// The selected room's first unread message as it was on opening the
    /// room, which the timeline draws the "New" divider above. It stays put
    /// while the room is open, as newer messages are read as they come.
    pub first_unread: Option<String>,
    /// The selected room's message that its new ones follow, as
    /// [`chat::first_new`] takes it: the last read on opening the room, or
    /// once its timeline came without that one, the newest it had. A reply
    /// to this account's message is highlighted only while it's new.
    pub seen: Option<String>,
    /// Changes each time the timeline should bring [`Self::first_unread`]
    /// to its top: once when it's found, and on [`Action::JumpToUnread`].
    pub unread_jump: u64,
    /// The newest message of the selected room is in view, with the window
    /// in front.
    pub reading: bool,
    /// The newest message was read since the "New" divider was placed, so
    /// the bar that jumps back to it is gone.
    pub caught_up: bool,
    /// The rooms with a message or an edit on its way. Each waits on its
    /// own coordinator, so one that is slow holds up only its own room.
    pub sending: HashSet<String>,
    /// The selected room's message the user is asked to confirm deleting.
    pub confirm_delete: Option<String>,
    /// The message whose poll the user is asked to confirm closing now.
    pub confirm_end_poll: Option<String>,
    /// The poll being made, while its dialog is open.
    pub poll_draft: Option<PollDraft>,
    /// A message being forwarded, while its dialog is open.
    pub forwarding: Option<Forwarding>,
    pub places_used: PlacesUsed,
    /// What the quick switcher searches for, while it's open.
    pub switcher: Option<String>,
    /// The selected conversation's pinned messages, a search of it, and
    /// inviting people to it, each while it's open.
    pub pins: Option<Pins>,
    pub search: Option<Search>,
    /// The reaction the pointer stayed over, by item and key, who the
    /// latest reactions hovered were, and the Reactions window.
    pub hovered_reaction: Option<(String, String)>,
    pub reaction_tips: Vec<ReactionTip>,
    pub reactions: Option<ReactionsWindow>,
    pub add_people: Option<AddPeople>,
    /// The people search in flight or answered; see [`PeopleSearch`].
    pub people_search: Option<PeopleSearch>,
    /// The image viewer, open over the selected room.
    pub viewer: Option<Viewer>,
    /// The video playing in the selected room.
    pub video: Option<chat::Video>,
    /// The voice message playing, or paused, in the selected room.
    pub voice_message: Option<chat::VoicePlayback>,
    /// How fast and loud voice messages play, until Hushroom closes.
    pub voice_tuning: chat::VoiceTuning,
    /// The profile card that's open.
    pub profile: Option<ProfileView>,
    /// Changes when selecting a room, including selecting the same room to retry opening it.
    pub selection_version: u64,
    /// Changes after logout so adapters can clear their inputs and focus sign-in.
    pub reset_version: u64,
    drafts: HashMap<String, String>,
    compose: HashMap<String, Compose>,
    edit: Option<Editing>,
    /// Files waiting in each room's composer for the next message.
    staged: HashMap<String, Vec<chat::Staged>>,
}

impl AppState {
    pub fn selected_room(&self) -> Option<&ChatRoom> {
        self.rooms
            .iter()
            .map(Arc::as_ref)
            .find(|room| Some(&room.id) == self.selected.as_ref())
    }

    pub fn draft(&self) -> &str {
        self.selected
            .as_ref()
            .and_then(|id| self.drafts.get(id))
            .map_or("", String::as_str)
    }

    /// The files waiting in the selected room's composer.
    pub fn staged(&self) -> &[chat::Staged] {
        self.selected
            .as_ref()
            .and_then(|id| self.staged.get(id))
            .map_or(&[], Vec::as_slice)
    }

    /// Whether a dialog, picker or viewer is open over the conversation.
    pub fn overlay_open(&self) -> bool {
        self.person_dialog.is_some()
            || self.join.is_some()
            || self.channel_dialog.is_some()
            || self.leave.is_some()
            || self.profile.is_some()
            || self.switcher.is_some()
            || self.pins.is_some()
            || self.reactions.is_some()
            || self.add_people.is_some()
            || self.viewer.is_some()
            || self.confirm_delete.is_some()
            || self.confirm_end_poll.is_some()
            || self.poll_draft.is_some()
            || self.forwarding.is_some()
            || self.mention_query.is_some()
    }

    /// The message being edited, in the selected room.
    pub fn edit(&self) -> Option<&Editing> {
        self.edit.as_ref()
    }

    pub fn compose(&self) -> Option<&Compose> {
        self.selected.as_ref().and_then(|id| self.compose.get(id))
    }

    /// A message the selected room shows.
    pub fn message(&self, item: &str) -> Option<&ChatMessage> {
        self.messages
            .iter()
            .find(|message| message.item == item)
            .map(Arc::as_ref)
    }

    /// Whether this account's devices can write to the selected room.
    pub fn can_write(&self) -> bool {
        !self.busy
            && self.room_ready
            && self.shows_text()
            && self.selected_room().is_some_and(|room| self.writable(room))
    }

    /// Whether this device can write to a conversation: an encrypted room
    /// that has messages, from a trusted device.
    pub fn writable(&self, room: &ChatRoom) -> bool {
        room.has_text() && (self.preview || (self.trusted && room.encrypted))
    }

    /// What reacting this device may do in a conversation: all of it where
    /// it may write.
    pub fn reactable(&self, room: &ChatRoom) -> Reacts {
        if self.writable(room) {
            Reacts::Any
        } else {
            Reacts::None
        }
    }

    /// Text channels and group DMs list their members; voice channels and
    /// one-to-one DMs don't, except where a voice channel shows its call and its chat together.
    pub fn lists_members(&self) -> bool {
        self.selected_room().is_some_and(|room| {
            (!room.voice || room.capabilities.call_beside_chat)
                && !room.forum
                && !(room.direct && room.members <= 2)
        })
    }

    /// The open one-to-one DM, whose other person has a profile.
    pub fn one_to_one(&self) -> Option<&ChatRoom> {
        self.selected_room()
            .filter(|room| room.direct && room.members <= 2 && room.person.is_some())
    }

    /// A dialog that takes the keyboard is open, over which the quick
    /// switcher doesn't open and a link handed from outside waits.
    pub fn dialog_open(&self) -> bool {
        self.forwarding.is_some()
            || self.person_dialog.is_some()
            || self.join.is_some()
            || self.channel_dialog.is_some()
            || self.leave.is_some()
            || self.poll_draft.is_some()
            || self.confirm_delete.is_some()
            || self.confirm_end_poll.is_some()
            || self.reactions.is_some()
            || self.add_people.is_some()
            || self.switch_voice.is_some()
            || self.viewer.is_some()
    }

    /// The most places the back arrow remembers.
    const HISTORY: usize = 50;

    /// What the main area shows: the conversation selected.
    pub fn place(&self) -> Option<HistoryPlace> {
        self.selected.clone().map(HistoryPlace::Room)
    }

    /// Whether a place can be shown again: its conversation is still there.
    pub fn place_exists(&self, place: &HistoryPlace) -> bool {
        match place {
            HistoryPlace::Room(id) => self.rooms.iter().any(|room| &room.id == id),
        }
    }

    /// Notes that the place on screen, `previous`, gives way to `next`,
    /// which forgets what going back would have gone forward to.
    pub(crate) fn record_visit(&mut self, previous: Option<HistoryPlace>, next: &HistoryPlace) {
        let Some(previous) = previous.filter(|previous| previous != next) else {
            return;
        };
        self.record_leaving(previous);
    }

    /// Notes that the place on screen, `previous`, goes, so going back shows
    /// it again.
    pub(crate) fn record_leaving(&mut self, previous: HistoryPlace) {
        if self.nav_back.last() != Some(&previous) {
            self.nav_back.push(previous);
            if self.nav_back.len() > Self::HISTORY {
                self.nav_back.remove(0);
            }
        }
        self.nav_forward.clear();
    }

    /// Whether the title bar's back arrow has somewhere to go.
    pub fn can_go_back(&self) -> bool {
        self.can_go(&self.nav_back)
    }

    /// Whether the title bar's forward arrow has somewhere to go.
    pub fn can_go_forward(&self) -> bool {
        self.can_go(&self.nav_forward)
    }

    fn can_go(&self, places: &[HistoryPlace]) -> bool {
        let current = self.place();
        places
            .iter()
            .any(|place| Some(place) != current.as_ref() && self.place_exists(place))
    }

    pub fn in_scope(&self, room: &ChatRoom) -> bool {
        match &self.navigation {
            Navigation::DirectMessages => room.direct,
            Navigation::Server(id) => {
                !room.direct
                    && self
                        .servers
                        .iter()
                        .any(|server| &server.id == id && server.channels.contains(&room.id))
            }
        }
    }

    /// Whether a muted channel stays out of the list, in a server set to
    /// hide them: the open one stays, and so does one that mentions this
    /// account, whose count the server shows on the rail.
    fn hidden_muted(&self, room: &ChatRoom) -> bool {
        room.muted && room.mentions == 0 && self.selected.as_ref() != Some(&room.id)
    }

    /// The rooms [`Self::in_scope`], in order, but for the muted channels a
    /// server hides, and the channels it leaves off a list of those this
    /// account follows, with their threads. It finds the server once, so it
    /// suits going through every room, as [`Self::in_scope`] for each
    /// doesn't with many servers. The pinned ones come first, the first
    /// pinned first, the DMs among the DMs and the channels among a
    /// server's, so also within each of its categories.
    pub fn scoped_rooms(&self) -> impl Iterator<Item = &ChatRoom> {
        let server = match &self.navigation {
            Navigation::DirectMessages => None,
            Navigation::Server(id) => self.servers.iter().find(|server| &server.id == id),
        };
        let channels: Option<HashSet<&str>> = match &self.navigation {
            Navigation::DirectMessages => None,
            Navigation::Server(_) => Some(
                server
                    .map(|server| server.channels.iter().map(String::as_str).collect())
                    .unwrap_or_default(),
            ),
        };
        let hide_muted = server.is_some_and(|server| server.hide_muted);
        // A channel left off the list still shows while it, or a thread of
        // it, is open or mentions this account, as in Discord's client.
        let shown: HashSet<&str> = self
            .rooms
            .iter()
            .filter(|room| {
                room.unlisted && (room.mentions > 0 || self.selected.as_ref() == Some(&room.id))
            })
            .map(|room| room.parent.as_deref().unwrap_or(&room.id))
            .collect();
        let mut rooms: Vec<&ChatRoom> = self
            .rooms
            .iter()
            .map(Arc::as_ref)
            .filter(move |room| match &channels {
                None => room.direct,
                Some(channels) => {
                    !room.direct
                        && channels.contains(room.id.as_str())
                        && !(hide_muted && self.hidden_muted(room))
                        && !(room.unlisted
                            && !shown.contains(room.parent.as_deref().unwrap_or(&room.id)))
                }
            })
            .collect();
        if !self.pinned.is_empty() {
            // Stable: the rest keep their order. A thread goes with its
            // channel.
            rooms.sort_by_key(|room| {
                let id = room.parent.as_deref().unwrap_or(&room.id);
                self.pinned
                    .iter()
                    .position(|pinned| pinned == id)
                    .unwrap_or(usize::MAX)
            });
        }
        rooms.into_iter()
    }

    /// Who else is typing in the open conversation, as the composer says it; empty
    /// when nobody is.
    pub fn typing_line(&self) -> String {
        let names = self
            .selected
            .as_ref()
            .and_then(|room| self.typing.get(room))
            .map(Vec::as_slice)
            .unwrap_or_default();
        match names {
            [] => String::new(),
            [one] => format!("{one} is typing..."),
            [one, two] => format!("{one} and {two} are typing..."),
            [one, two, three] => format!("{one}, {two} and {three} are typing..."),
            _ => "Several people are typing...".into(),
        }
    }

    /// Someone in the selected room, as far as Hushroom knows them: listed,
    /// writing lately, or only mentioned.
    pub fn person(&self, user: &str) -> Option<ChatMember> {
        let known = self
            .members
            .iter()
            .flatten()
            .flat_map(|members| members.iter())
            .find(|member| member.id == user);
        if let Some(member) = known {
            return Some(member.clone());
        }
        let sender = |message: &&Arc<ChatMessage>| message.sender == user;
        if let Some(message) = self.messages.iter().rev().find(sender) {
            return Some(ChatMember {
                bot: false,
                id: user.to_owned(),
                name: message.author.clone(),
                username: None,
                role: Role::Member,
                avatar: message.avatar.clone(),
                decoration: None,
                nameplate: None,
                style: None,
                group: None,
                presence: None,
                color: message.color,
                activity: None,
                activities: Default::default(),
                roles: Default::default(),
                timed_out_until: None,
                tag: None,
                group_icon: None,
                role_icon: None,
                boosting_since: None,
            });
        }
        // Someone in a voice channel, as it lists them, the open one's
        // first; their profile fills in the rest.
        if let Some(person) = self
            .selected_room()
            .into_iter()
            .chain(self.rooms.iter().map(Arc::as_ref))
            .flat_map(|room| &room.people)
            .find(|person| person.id == user)
        {
            return Some(ChatMember {
                bot: false,
                id: user.to_owned(),
                name: person.name.clone(),
                username: None,
                role: Role::Member,
                avatar: person.avatar.clone(),
                decoration: None,
                nameplate: None,
                style: None,
                group: None,
                presence: None,
                color: None,
                activity: None,
                activities: Default::default(),
                roles: Default::default(),
                timed_out_until: None,
                tag: None,
                group_icon: None,
                role_icon: None,
                boosting_since: None,
            });
        }
        let target = Target::User(user.to_owned());
        let mentioned = self
            .messages
            .iter()
            .flat_map(|message| &message.mentions)
            .find(|mention| mention.target == target)
            .map(|mention| mention.text.trim_start_matches('@').to_owned());
        // Matrix links name no one; their id does.
        let name = mentioned.or_else(|| user.starts_with('@').then(|| user.to_owned()))?;
        Some(ChatMember {
            bot: false,
            id: user.to_owned(),
            name,
            username: None,
            role: Role::Member,
            avatar: None,
            decoration: None,
            nameplate: None,
            style: None,
            group: None,
            presence: None,
            color: None,
            activity: None,
            activities: Default::default(),
            roles: Default::default(),
            timed_out_until: None,
            tag: None,
            group_icon: None,
            role_icon: None,
            boosting_since: None,
        })
    }

    /// Who a message in the selected room may mention: its members and those
    /// who wrote lately. This account isn't one of them.
    pub fn mention_candidates(&self) -> Vec<Candidate> {
        if self.selected.is_none() {
            return vec![];
        }
        let mut seen: HashSet<String> = self.account.iter().cloned().collect();
        #[cfg(feature = "cordn")]
        if let Some(sc) = &self.cordn {
            seen.insert(sc.pubkey_hex.clone());
            seen.insert(sc.npub.clone());
        }
        let mut candidates = Vec::new();
        let listed = self
            .members
            .iter()
            .flatten()
            .flat_map(|members| members.iter());
        let people = listed.map(|member| {
            (
                member.id.as_str(),
                &member.name,
                member.username.as_ref(),
                &member.avatar,
                member.color,
            )
        });
        let authors = self.messages.iter().map(|message| {
            (
                message.sender.as_str(),
                &message.author,
                None,
                &message.avatar,
                message.color,
            )
        });
        for (id, name, username, avatar, color) in people.chain(authors) {
            if id.is_empty()
                || name.is_empty()
                || self.is_cordn_self(id)
                || !seen.insert(id.to_owned())
            {
                continue;
            }
            #[cfg(feature = "cordn")]
            let mention = crate::cordn_chat::user_mention_uri(id, username.map(String::as_str));
            #[cfg(not(feature = "cordn"))]
            let mention = format!("@{name}");
            candidates.push(Candidate {
                name: name.clone(),
                username: username.cloned(),
                mention,
                avatar: avatar.clone(),
                color,
                group: false,
                channel: false,
                voice: false,
            });
        }
        candidates
    }

    /// What the word being typed may mean: for `@`, people, best first.
    pub fn mention_suggestions(&self) -> Vec<Candidate> {
        let Some((sigil, query)) = &self.mention_query else {
            return vec![];
        };
        let people: Vec<Candidate> = self
            .mention_candidates()
            .into_iter()
            .filter(|candidate| candidate.sigil() == *sigil)
            .collect();
        mention::matching(&people, query, MENTION_SUGGESTIONS)
            .into_iter()
            .cloned()
            .collect()
    }

    /// Text, or files to go with it.
    pub fn can_send(&self) -> bool {
        self.can_write()
            && !self
                .selected
                .as_ref()
                .is_some_and(|room| self.sending.contains(room))
            && (!self.draft().trim().is_empty() || !self.staged().is_empty())
    }

    pub fn can_attach(&self) -> bool {
        self.can_write() && !self.preview && self.staged().len() < chat::MAX_FILES
    }

    /// Why files dropped on the window can't go with the next message, if
    /// they can't.
    pub fn drop_refusal(&self, paths: &[PathBuf]) -> Option<chat::Refusal> {
        let limit = self.selected_room().map_or(0, |room| room.upload_limit);
        chat::Refusal::of(paths, self.staged().len(), limit)
    }

    /// Where files dropped on the window go, as Discord's client names it:
    /// `#general`, `@Sam` for a DM, `"Plans"` for a thread, and a group DM
    /// or voice channel by its name alone.
    pub fn upload_destination(&self) -> String {
        self.selected_room()
            .map(|room| self.destination(room))
            .unwrap_or_default()
    }

    /// A conversation's name as Discord's client names it where a message
    /// goes: `#general`, `@Sam` for a DM, `"Plans"` for a thread, and a
    /// group DM or voice channel by its name alone.
    pub fn destination(&self, room: &ChatRoom) -> String {
        if room.parent.is_some() {
            format!("\"{}\"", room.name)
        } else if room.direct && room.members <= 2 && room.person.is_some() {
            format!("@{}", room.name)
        } else if room.direct || room.voice {
            room.name.clone()
        } else {
            format!("#{}", room.name)
        }
    }

    /// Whether the next message's files can be marked as spoilers.
    pub fn can_mark_spoilers(&self) -> bool {
        self.selected_room()
            .is_some_and(|room| room.capabilities.spoilers)
    }

    /// Whether a message can be forwarded into this conversation from this
    /// device: one that it may write in, other than a forum, whose posts
    /// start with their own title.
    pub fn can_forward_to(&self, room: &ChatRoom) -> bool {
        !self.busy && room.capabilities.forward && !room.forum && self.writable(room)
    }

    /// Whether `user` identifies this signed-in Cordn identity (hex, `npub1...`, or `nostr:...`).
    pub fn is_cordn_self(&self, user: &str) -> bool {
        #[cfg(feature = "cordn")]
        if let Some(sc) = &self.cordn {
            if user.eq_ignore_ascii_case(&sc.pubkey_hex) || user.eq_ignore_ascii_case(&sc.npub) {
                return true;
            }
            if let Some((pk, _)) = crate::cordn_chat::parse_user_target(user) {
                return pk.eq_ignore_ascii_case(&sc.pubkey_hex);
            }
        }
        #[cfg(not(feature = "cordn"))]
        let _ = user;
        false
    }

    /// Where a search from the selected conversation looks: the
    /// conversation itself.
    pub fn search_place(&self) -> Option<String> {
        let room = self.conversation_that(|can| can.search)?;
        Some(room.id.clone())
    }

    /// The search showing beside the selected conversation: one made in it,
    /// or one of every conversation, which stays as its results are opened.
    pub fn search_shown(&self) -> Option<&Search> {
        let place = self.search_place()?;
        self.search
            .as_ref()
            .filter(|search| search.everywhere || search.place == place)
    }

    /// Whether a search can look in every conversation: the backend reads
    /// them, and the sample conversations have none.
    pub fn searches_everywhere(&self) -> bool {
        cfg!(feature = "cordn") && !self.preview
    }

    /// The selected conversation, when it shows messages this account may
    /// read, its network lets it do what `can` asks, and it isn't a message
    /// request.
    pub fn conversation_that(
        &self,
        can: impl Fn(&crate::network::Capabilities) -> bool,
    ) -> Option<&ChatRoom> {
        self.selected_room().filter(|room| {
            self.shows_text() && !room.locked && !room.request && can(&room.capabilities)
        })
    }

    /// The selected room shows messages: it isn't a voice room, or it's a
    /// voice channel showing its chat, which some networks' voice channels always do, below the call stage.
    pub fn shows_text(&self) -> bool {
        self.selected_room().is_some_and(|room| {
            !room.voice || self.voice_chat || room.capabilities.call_beside_chat
        })
    }

    /// Who is in the selected DM besides this account, as far as Hushroom knows:
    /// the other person, or a group's members once they're listed.
    fn dm_people(&self) -> HashSet<&str> {
        let room = self.selected_room();
        room.and_then(|room| room.person.as_deref())
            .into_iter()
            .chain(
                self.members
                    .iter()
                    .flatten()
                    .flat_map(|members| members.iter())
                    .map(|member| member.id.as_str()),
            )
            .collect()
    }

    /// Contacts that can be invited to an open Cordn room, including a typed
    /// `npub1...` / `nprofile1...` / `nostr:...` / hex target at the top when valid.
    pub fn addable_cordn_contacts(&self) -> Vec<chat::Contact> {
        #[cfg(feature = "cordn")]
        {
            let Some(picker) = &self.add_people else {
                return vec![];
            };
            let Some(sc) = &self.cordn else {
                return vec![];
            };
            let present: HashSet<String> = self
                .dm_people()
                .into_iter()
                .map(|s| s.to_ascii_lowercase())
                .collect();
            let raw_q = picker.query.trim();
            let q = raw_q.to_lowercase();
            let mut out = Vec::new();
            let mut seen = HashSet::new();
            if let Some((pk, _)) = crate::cordn_chat::parse_user_target(raw_q) {
                let pk_low = pk.to_ascii_lowercase();
                if !self.is_cordn_self(&pk_low)
                    && !present.contains(&pk_low)
                    && seen.insert(pk_low.clone())
                {
                    if let Some(known) = sc
                        .contacts
                        .iter()
                        .find(|c| c.id.eq_ignore_ascii_case(&pk_low))
                    {
                        out.push(known.clone());
                    } else {
                        out.push(chat::Contact {
                            name: raw_q.to_owned(),
                            detail: pk_low.clone(),
                            id: pk_low,
                            avatar: None,
                            discord: false,
                        });
                    }
                }
            }
            for c in &sc.contacts {
                let pk_low = c.id.to_ascii_lowercase();
                if self.is_cordn_self(&pk_low)
                    || present.contains(&pk_low)
                    || !seen.insert(pk_low)
                {
                    continue;
                }
                if q.is_empty()
                    || c.name.to_lowercase().contains(&q)
                    || c.detail.to_lowercase().contains(&q)
                    || c.id.to_lowercase().contains(&q)
                {
                    out.push(c.clone());
                }
            }
            out
        }
        #[cfg(not(feature = "cordn"))]
        {
            vec![]
        }
    }

    pub fn can_join_voice(&self, id: &str) -> bool {
        !matches!(self.voice.phase, Phase::Joining | Phase::Leaving)
            && self.rooms.iter().any(|room| {
                room.id == id
                    // A voice channel has a call; so does every room where the network gives each one,
                    // and a DM or group DM where it gives those one.
                    && (room.voice
                        || room.capabilities.room_calls
                        || (room.direct && room.capabilities.dm_calls && !room.request))
                    && !room.locked
                    && !room.join_locked
                    && (self.preview
                        || (self.trusted && self.online && room.encrypted && !self.busy))
            })
    }
}

pub enum Action {
    /// The draft is `/` and this after it.
    SlashQuery(String),
    Navigate(Navigation),
    SelectRoom(String),
    /// Mark a listed conversation read, or every conversation of a listed
    /// server, as their menus do.
    MarkRead(String),
    /// Go to wherever a conversation is listed and open it.
    Open(String),
    /// [`Action::Open`], showing the conversation's messages: a voice
    /// channel's chat rather than its call, as a notification from it does.
    OpenChat(String),
    /// Go to the call this account is in, from the voice panel's link to it:
    /// its server and channel, or its DM; nothing while it already shows.
    GoToCall,
    SetDraft(String),
    /// The `@` or `#` word being typed in the composer changed, or there's
    /// none now: its sigil and what follows it.
    MentionQuery(Option<(char, String)>),
    /// Edit this account's newest message that can be edited, as Up in an empty
    /// composer does.
    EditLast,
    Send,
    Reply(String),
    /// Open this message of this account's for editing in place.
    Edit(String),
    /// The text of the open edit's field changed.
    SetEditText(String),
    /// Save the open edit; an empty one asks whether to delete the message.
    SaveEdit,
    /// Close the open edit, dropping what was typed in it.
    CancelEdit,
    CancelCompose,
    React {
        item: String,
        key: String,
    },
    RequestDelete(String),
    /// Vote for these answers of a Discord message's poll, by item, in
    /// place of this account's vote; none takes it back.
    Vote {
        item: String,
        answers: Vec<u64>,
    },
    /// Open the "Create a Poll" dialog for the open Discord conversation.
    OpenPollDraft,
    EditPoll(PollEdit),
    PostPoll,
    ClosePollDraft,
    /// Ask to make sure before closing this account's poll, by item.
    AskEndPoll(String),
    CancelEndPoll,
    /// Close the poll asked about now.
    EndPoll,
    /// Pin a message of the selected room to its pinned messages, or
    /// unpin it if it's there.
    PinMessage(String),
    /// Mark a message's conversation unread from that message on. No
    /// backend carries it out.
    MarkUnread(String),
    /// Open the forward dialog for a message of the selected room.
    StartForward(String),
    /// Choose a conversation to forward that message to, or leave it out.
    ChooseForward(String),
    /// Forward it to those chosen, with this message added.
    Forward(String),
    CloseForward,
    /// Open the quick switcher, or close it if it's open.
    ToggleSwitcher,
    /// Search the places it goes to.
    SearchSwitcher(String),
    /// Go to a conversation or server it found, and close it.
    SwitchTo(String),
    CloseSwitcher,
    ConfirmDelete,
    CancelDelete,
    Retry(String),
    /// Add files to the selected room's next message.
    Stage(Vec<PathBuf>),
    /// Take the file at this index out of the next message.
    Unstage(usize),
    /// Mark the file at this index of the next message as a spoiler, or not.
    ToggleSpoiler(usize),
    /// Toggle whether an image/GIF at this index is sent shrunk inline (`emoji-media` + `:shortcode:`)
    /// or full-size (`imeta`).
    ToggleShrinkInline(usize),
    /// Set the caption of the file at this index of the next message. The
    /// first file sent as a file of its own has the draft for its caption.
    SetStagedCaption(usize, String),
    /// Save the attachment at `index` of an item.
    SaveAttachment {
        item: String,
        index: usize,
        path: PathBuf,
    },
    /// Copy the attachment at `index` of an item to the clipboard.
    CopyAttachment { item: String, index: usize },
    /// Show an item's image attachment large.
    ViewImage {
        item: String,
        index: usize,
    },
    /// The viewer's picture in front is zoomed past its viewing size: decode
    /// it again with its long side at most `side` pixels.
    SharpenImage {
        item: String,
        index: usize,
        side: u32,
    },
    /// Play an item's video attachment where it shows, at most `width` by
    /// `height` pixels.
    PlayVideo {
        item: String,
        index: usize,
        width: u32,
        height: u32,
    },
    /// Control the video playing.
    Video(chat::VideoCommand),
    /// Play an item's voice message, or pause it while it plays.
    ToggleVoiceMessage(String),
    CloseImage,
    /// Close the conversation on screen and show none, as Escape does, until
    /// one is chosen or another server is gone to. Does nothing while a
    /// dialog, picker or viewer is open over the conversation.
    CloseConversation,
    DismissNotice,
    /// Load the page of history before the selected room's oldest loaded
    /// message, as the timeline does when scrolled near its top, unless one
    /// is on its way or the first message is loaded.
    Earlier,
    /// Show the selected room's message with this item; see
    /// [`AppState::jump`]. When the timeline doesn't have it, the messages
    /// around it load in its place; see [`AppState::detached`].
    Jump(String),
    /// Open a room, unless it's open, and show its message with this item,
    /// as [`Action::Jump`] does.
    JumpInRoom {
        room: String,
        item: String,
    },
    /// Show the selected room's first unread message; see
    /// [`AppState::first_unread`].
    JumpToUnread,
    /// Show the selected room's newest messages again in place of a window
    /// of older ones.
    JumpToPresent,
    /// Download pictures that show outside the state, such as the emoji
    /// picker's; see [`Command::Pictures`].
    LoadPictures(Vec<String>),
    /// Fetch custom emoji and GIFs as they first show; see
    /// [`Command::Expressions`].
    LoadExpressions(Vec<String>),
    /// Resume the saved account `pubkey` names.
    Restore(String),
    /// Park the signed-in account without signing it out, then resume the
    /// account `Some(pubkey)` names — or the sign-in screen when `None`.
    SwitchAccount(Option<String>),
    RetrySync,
    Logout,
    Preview,
    RequestJoinVoice(String),
    /// Join a room's call with the camera on, as Discord's video call button does.
    StartVideoCall(String),
    /// Go back to the conversation visited before this one, as Discord's
    /// title bar arrow and Alt+Left do.
    NavigateBack,
    /// Go forward again after going back.
    NavigateForward,
    /// Answer a call ringing this account: join it, leaving any other call,
    /// without opening the conversation; or decline it, which no backend
    /// carries out.
    AcceptCall(String),
    DeclineCall(String),
    /// Open the DM with someone, by their user id, if there is one.
    MessagePerson(String),
    /// Show or hide the other person's profile beside a one-to-one DM.
    ShowProfilePanel(bool),
    /// Pin a DM to the top of the DM list, or unpin it.
    Pin {
        room: String,
        pinned: bool,
    },
    /// Close a DM. No backend carries it out.
    CloseDm(String),
    /// Show the selected conversation's pinned messages, or stop.
    ShowPins(bool),
    /// Search the selected conversation's messages; an empty query ends
    /// the search.
    Search(String),
    /// Load the next page of the search's results.
    MoreResults,
    /// Have searches look in every conversation, or only in the selected
    /// one; a search that is showing is made again.
    SearchEverywhere(bool),
    /// Open the picker that invites people to the selected room, look among
    /// them, choose someone or unchoose them, invite those chosen, or close it.
    OpenAddPeople,
    AddPeopleQuery(String),
    /// What a people search field holds: answers come back as the state
    /// `people_search` carries them.
    SearchPeople(String),
    ChoosePerson(String),
    AddPeople,
    /// Open the join dialog; join by the invite link typed or pasted into
    /// it; or close it.
    OpenJoinServer,
    FindInvite(String),
    CloseJoin,
    /// Open the dialog that makes a channel of this kind, from a server's
    /// menu, by its server id, or one like a channel in its category, from
    /// the channel's menu, by its room id.
    NewChannel {
        place: String,
        kind: chat::ChannelKind,
    },
    /// Open a channel's or category's dialog from its menu, which changes
    /// or deletes it; carry it out with what was written, making one of
    /// `kind` where the dialog chooses; or close it.
    AskChannel(ChannelAsk),
    /// Open the dialog that changes a group's name and description, by its
    /// room id.
    OpenChannelSettings(String),
    SaveChannel {
        kind: chat::ChannelKind,
        settings: chat::ChannelSettings,
    },
    CloseChannelDialog,
    AskLeaveGroup(String),
    Leave,
    CloseLeave,
    /// Carry out what the open [`PersonDialog`] asks. Its text is unused:
    /// removing someone takes no reason.
    AnswerPerson(String),
    /// Open a dialog about a member of a group, by its room id, when this
    /// account may.
    AskMember {
        place: String,
        user: String,
        ask: PersonAsk,
    },
    ConfirmVoiceSwitch,
    CancelVoiceSwitch,
    Voice(voice::Command),
    /// Turn the microphone on as a call connects, as a preference asks; quietly,
    /// since joining already made a sound.
    UnmuteOnJoin,
    /// Deafen as a call connects, as a preference asks; quietly too.
    DeafenOnJoin,
    /// Whether new replies notify the person they reply to.
    ReplyPing(bool),
    /// Switch whether the reply being written in the selected room
    /// notifies its author.
    ToggleReplyPing,
    /// Take tracking parameters out of links in sent messages.
    StripTracking(bool),
    /// What is fetched without being asked for: [`AppState::media`].
    MediaPrivacy(chat::MediaPrivacy),
    /// Fetch the picture of an attachment that waits for its Load button.
    LoadMedia {
        item: String,
        index: usize,
    },
    /// The window gained or lost focus.
    WindowFocused(bool),
    /// Whether the Nostr notes messages link to show as cards, looked up
    /// on relays: [`Command::EmbeddedNotes`].
    EmbeddedNotes(bool),
    /// Whether the room list carries each chat's newest message:
    /// [`Command::LastMessages`].
    LastMessages(bool),
    /// Show the profile of a member of the selected room, as a card beside
    /// the member list or large.
    ShowProfile {
        user: String,
        large: bool,
    },
    CloseProfile,
    #[cfg(feature = "cordn")]
    CordnStart(chat::CordnStart),
    #[cfg(feature = "cordn")]
    Cordn(chat::CordnCommand),
}

/// An adapter executes these effects with the shared backend, then applies its events.
pub enum Effect {
    Start(chat::Start),
    Backend(Command),
    /// Notify the person of a new message, if they aren't looking at Hushroom.
    Notify(chat::Alert),
    /// Play one of Hushroom's sounds, as the person set them.
    Sound(crate::sounds::Sound),
    /// Remind the person of a calendar event about to start, with a
    /// notification and the sound of a message, unless they turned
    /// reminders off.
    Remind(chat::Alert),
    /// List the system's audio devices for the preview, then report them
    /// through [`Application::preview_devices`].
    ListDevices,
    /// Open this web page in the browser.
    OpenPage(String),
    /// Put this picture, a file as it was downloaded, on the clipboard.
    CopyPicture(Vec<u8>),
    /// Film for a preview call with the camera with this id, or the first,
    /// into this feed; or stop filming.
    PreviewCamera(Option<(Option<String>, crate::picture::Feed)>),
}

#[derive(Default)]
pub struct Application {
    pub state: AppState,
    window_unfocused: bool,
    /// The account a parked session resumes once it has signed out, set by
    /// [`Action::SwitchAccount`] and taken by `Event::LoggedOut`.
    switch_to: Option<String>,
    /// The lists as the backend last sent them; `state` shows them.
    listed_rooms: Vec<Arc<ChatRoom>>,
    listed_servers: Vec<Arc<ChatServer>>,
    last_selected: HashMap<Navigation, String>,
    /// The conversation on screen was closed on purpose, so a change to the
    /// lists opens none in its place.
    closed: bool,
    samples: HashMap<String, Vec<Arc<ChatMessage>>>,
    /// How often this device added each reaction.
    reaction_uses: HashMap<String, u32>,
    /// Pictures asked for once; they aren't asked for again.
    requested_pictures: HashSet<String>,
    /// Custom emoji pictures the picker asked for and let go of before they
    /// came: their downloads were called off, and one that comes all the same
    /// isn't kept.
    let_go_emoji: HashSet<String>,
    /// The profile cards' own large pictures in `AppState::pictures`: their
    /// effects', frames' and moving banners'.
    effect_pictures: Vec<String>,
    /// Forwards sent, until each conversation they went to answers.
    forwards: Vec<ForwardSent>,
    /// The timeline whose pictures were asked for, so an unchanged one isn't
    /// gone through again.
    pictured_timeline: Arc<Vec<Arc<ChatMessage>>>,
    visible_messages: Vec<String>,
    /// How many pictures other than custom emoji were kept the last time
    /// those off screen went.
    pictures_kept: usize,
    /// How many of the pictures kept are custom emoji, which stay.
    emoji_pictures: usize,
    /// A conversation to open once it's listed, such as a DM just started.
    pending_open: Option<String>,
    /// [`AppState::list_changes`], the navigation and the selected room
    /// when the pictures of the rooms in scope were last asked for: those
    /// rooms are the same until one of them changes.
    pictured_rooms: Option<(u64, Navigation, Option<String>)>,
    /// A DM is starting, to open once it has.
    starting_dm: bool,
    /// The composer text of the message being sent, which `Event::SendResult` clears
    /// once sent; the backend has it with its mentions in the network's form.
    sent_draft: HashMap<String, String>,
    /// The files sent with it, which leave the composer once sent.
    sent_files: HashMap<String, Vec<PathBuf>>,
    /// The message [`Action::Jump`] or [`Action::JumpToUnread`] brings into
    /// view once the timeline has it.
    seeking: Option<Seeking>,
    /// The messages around one were asked for. Until they come, the
    /// selected room's timelines are of what showed before, and are left.
    focusing: bool,
    /// Searches look in every conversation; see [`Action::SearchEverywhere`].
    search_everywhere: bool,
    /// The opening read boundary, until its row reaches the timeline.
    read_marker: Option<ReadMarker>,
    /// [`AppState::seen`] is still to be checked against the selected room's
    /// timeline, once it comes.
    placing_seen: bool,
    /// The picture being decoded larger for the viewer, if one is: its room,
    /// message, attachment and long side. One at a time, whichever picture
    /// it is of and whether or not the viewer is still open, so zooming in
    /// fast, moving to another picture or opening the viewer again decodes
    /// no two at once.
    sharp_loading: Option<(String, String, usize, u32)>,
}

enum ReadMarker {
    After(String),
    At(String),
}

struct Seeking {
    item: String,
    /// Bring it in view as the first unread message, without highlighting it.
    unread: bool,
}

/// DM pictures downloaded for the list. An account can have hundreds of
/// DMs, and the ones further down keep their initials.
const LISTED_PICTURES: usize = 150;
/// Server icons and avatars kept beyond those on screen. One is 64 KB
/// decoded, and the window keeps a copy of each it shows. The rail, the DMs
/// listed, a member list and a timeline show a few hundred at most.
const KEPT_PICTURES: usize = 400;
/// Timeline rows either side of those on screen whose avatars stay when
/// pictures go.
const PICTURED_AROUND: usize = 30;

/// Where the messages on screen are in `timeline`: from the first to the
/// last of `visible`, the items the timeline said show; none before it said,
/// or once they've gone.
fn visible_range(
    timeline: &[Arc<ChatMessage>],
    visible: &[String],
) -> Option<std::ops::RangeInclusive<usize>> {
    let (first, last) = visible.first().zip(visible.last())?;
    let first = timeline.iter().position(|message| &message.item == first)?;
    let last = timeline.iter().position(|message| &message.item == last)?;
    (first <= last).then_some(first..=last)
}

/// The server icons and avatars on screen: the rail, the first DMs listed,
/// the people in the listed voice channels, the call, `timeline` and the
/// member list, profiles and people to start a DM with, with the server tags
/// and role icons by their names. Without `list_avatars`, it leaves out
/// those the UI's virtualized rows ask for; without `rooms`, the people in
/// the rooms in scope, which take going through every room.
fn pictures_on_screen<'a>(
    state: &'a AppState,
    timeline: &'a [Arc<ChatMessage>],
    list_avatars: bool,
    rooms: bool,
) -> impl Iterator<Item = &'a str> {
    let cosmetics = state.cosmetics;
    state
        .servers
        .iter()
        .filter(move |_| list_avatars)
        .filter_map(|server| server.icon.as_deref())
        .chain(state.account_avatar.as_deref())
        .chain(cosmetics.decoration(state.account_decoration.as_deref()))
        .chain(
            state
                .account_profile
                .iter()
                .filter_map(|profile| profile.banner.as_deref()),
        )
        .chain(
            state
                .account_nameplate
                .as_ref()
                .filter(|_| !state.hide_nameplates)
                .map(|plate| &*plate.picture),
        )
        .chain(
            list_avatars
                .then(|| state.scoped_rooms())
                .into_iter()
                .flatten()
                .flat_map(move |room| {
                    [
                        room.avatar.as_deref(),
                        cosmetics.decoration(room.decoration.as_deref()),
                        tag_badge(cosmetics, &room.tag),
                    ]
                })
                .flatten()
                .take(LISTED_PICTURES),
        )
        .chain(
            state
                .selected_room()
                .and_then(|room| room.avatar.as_deref()),
        )
        // A DM's row shows its nameplate only selected or under the pointer.
        .chain(
            state
                .selected_room()
                .filter(|_| !state.hide_nameplates)
                .and_then(|room| room.nameplate.as_ref())
                .map(|plate| &*plate.picture),
        )
        .chain(
            state
                .profile
                .iter()
                .chain(&state.panel_profile)
                .flat_map(move |view| {
                    let profile = &view.profile;
                    let effect = cosmetics.effect(profile.effect.as_deref()).and_then(|sku| {
                        state
                            .profile_effects
                            .iter()
                            .find(|effect| effect.sku == sku)
                    });
                    [&profile.avatar, &profile.banner]
                        .into_iter()
                        .chain(
                            profile
                                .servers
                                .iter()
                                .flat_map(|server| [&server.icon, &server.banner]),
                        )
                        .chain(profile.friends.iter().map(|friend| &friend.avatar))
                        .chain(view.groups.iter().flatten().map(|group| &group.picture))
                        .filter_map(Option::as_deref)
                        .chain(cosmetics.decoration(profile.decoration.as_deref()))
                        .chain(tag_badge(cosmetics, &profile.tag))
                        .chain(
                            cosmetics
                                .frame(Some(&profile.frame))
                                .into_iter()
                                .flat_map(|frame| frame.iter().map(|layer| layer.src.as_str())),
                        )
                        .chain(profile.bio_emoji.iter().map(|emoji| emoji.picture.as_str()))
                        // Its layers are asked for when it first plays.
                        .chain(effect.into_iter().flat_map(move |effect| {
                            effect.still.as_deref().into_iter().chain(
                                effect
                                    .layers
                                    .iter()
                                    .filter(move |_| list_avatars)
                                    .map(|layer| layer.src.as_str()),
                            )
                        }))
                        .chain(profile.badges.iter().flat_map(|badge| {
                            std::iter::once(badge.icon.as_str())
                                .chain(badge.level.iter().map(|level| level.picture.as_str()))
                        }))
                }),
        )
        .chain(
            rooms
                .then(|| state.scoped_rooms())
                .into_iter()
                .flatten()
                .flat_map(|room| &room.people)
                .filter_map(|person| person.avatar.as_deref()),
        )
        .chain(
            state
                .voice
                .participants
                .iter()
                .filter_map(|person| person.avatar.as_deref()),
        )
        .chain(
            timeline
                .iter()
                .filter(move |_| list_avatars)
                .flat_map(move |message| {
                    let reply = message
                        .reply
                        .as_ref()
                        .and_then(|reply| reply.avatar.as_deref());
                    let used = message
                        .used
                        .as_ref()
                        .and_then(|used| used.avatar.as_deref());
                    message
                        .avatar
                        .as_deref()
                        .into_iter()
                        .chain(cosmetics.decoration(message.decoration.as_deref()))
                        .chain(reply)
                        .chain(used)
                        .chain(tag_badge(cosmetics, &message.tag))
                })
                .chain(
                    timeline.iter().flat_map(|message| {
                        message.emoji.iter().map(|emoji| emoji.picture.as_str())
                    }),
                ),
        )
        .chain(
            state
                .members
                .iter()
                .filter(move |_| list_avatars)
                .flatten()
                .flat_map(|members| members.iter())
                .flat_map(move |member| {
                    [
                        member.avatar.as_deref(),
                        cosmetics.decoration(member.decoration.as_deref()),
                        member
                            .nameplate
                            .as_ref()
                            .filter(|_| !state.hide_nameplates)
                            .map(|plate| &*plate.picture),
                        member.group_icon.as_deref(),
                        member.role_icon.as_deref(),
                        tag_badge(cosmetics, &member.tag),
                    ]
                    .into_iter()
                    .flatten()
                }),
        )
}

/// The address of the picture of a server tag's badge.
fn tag_badge(cosmetics: Cosmetics, tag: &Option<chat::ServerTag>) -> Option<&str> {
    cosmetics.tag(tag.as_ref())?.badge.as_deref()
}

/// Discord's CDN keeps custom emoji under /emojis/.
fn is_custom_emoji(url: &str) -> bool {
    url.contains("/emojis/")
}

impl Application {
    /// Turning avatars off lets go of those already here, so initials show
    /// at once, as on cordn.net; turning them on asks again for those on
    /// screen.
    fn set_media_privacy(&mut self, media: chat::MediaPrivacy) -> Vec<Effect> {
        let before = std::mem::replace(&mut self.state.media, media);
        if before.avatars && !media.avatars {
            let before_count = self.state.pictures.len();
            self.state.pictures.retain(|url, _| is_custom_emoji(url));
            self.requested_pictures.retain(|url| is_custom_emoji(url));
            if self.state.pictures.len() != before_count {
                self.state.picture_changes += 1;
            }
        }
        if !before.avatars && media.avatars {
            self.pictured_rooms = None;
            self.pictured_timeline = Arc::default();
        }
        if before == media || self.state.preview {
            vec![]
        } else {
            vec![Effect::Backend(Command::MediaPrivacy(media))]
        }
    }
}

impl Application {
    pub fn dispatch(&mut self, action: Action) -> Vec<Effect> {
        // A keystroke in the composer shows no picture that wasn't on screen.
        let composing = matches!(
            action,
            Action::SetDraft(_) | Action::SetEditText(_) | Action::MentionQuery(_)
        );
        let mut effects = self.dispatch_action(action);
        self.show_panel_profile();
        if !composing {
            effects.extend(self.request_pictures());
        }
        effects
    }

    pub fn apply(&mut self, event: Event) -> Vec<Effect> {
        let mut effects = self.apply_event(event);
        // A DM just started opens once the lists have it.
        if let Some(room) = self
            .pending_open
            .take_if(|room| self.state.rooms.iter().any(|listed| &listed.id == room))
        {
            effects.extend(self.dispatch(Action::Open(room)));
        }
        self.show_panel_profile();
        effects.extend(self.request_pictures());
        effects
    }

    /// Lets a profile effect's, frame's or moving banner's pictures go with
    /// its card, rather than with the next trim: each is about the size of
    /// the card, as much as a few hundred avatars.
    fn let_go_of_effect_pictures(&mut self) {
        if self.effect_pictures.is_empty() {
            return;
        }
        let state = &self.state;
        let views = || state.profile.iter().chain(&state.panel_profile);
        let mut shown: Vec<&str> = views()
            .filter_map(|view| view.profile.effect.as_deref())
            .filter_map(|sku| {
                state
                    .profile_effects
                    .iter()
                    .find(|effect| effect.sku == sku)
            })
            .flat_map(|effect| effect.pictures())
            .collect();
        shown.extend(
            views().flat_map(|view| view.profile.frame.iter().map(|layer| layer.src.as_str())),
        );
        let banners: Vec<String> = views()
            .filter_map(|view| view.profile.banner.as_deref())
            .filter_map(chat::moving_banner)
            .collect();
        let (kept, gone): (Vec<String>, Vec<String>) = std::mem::take(&mut self.effect_pictures)
            .into_iter()
            .partition(|url| shown.contains(&url.as_str()) || banners.contains(url));
        self.effect_pictures = kept;
        for url in &gone {
            self.state.pictures.remove(url);
            self.requested_pictures.remove(url);
        }
        if !gone.is_empty() {
            self.state.picture_changes += 1;
        }
    }

    /// Asks for the server icons and avatars on screen that weren't asked
    /// for before; see [`pictures_on_screen`]. The timeline, which can hold
    /// thousands of messages, and the rooms in scope, which can be thousands
    /// of channels, are gone through only when they changed: this runs on
    /// every event.
    fn request_pictures(&mut self) -> Option<Effect> {
        self.let_go_of_effect_pictures();
        if !self.state.media.avatars {
            return None;
        }
        let state = &self.state;
        let rooms_changed =
            !self
                .pictured_rooms
                .as_ref()
                .is_some_and(|(changes, navigation, selected)| {
                    *changes == state.list_changes
                        && *navigation == state.navigation
                        && *selected == state.selected
                });
        let timeline = if Arc::ptr_eq(&self.pictured_timeline, &state.messages) {
            &[][..]
        } else {
            visible_range(&state.messages, &self.visible_messages)
                .map_or(&[][..], |range| &state.messages[range])
        };
        let mut wanted = Vec::new();
        // Virtualized UI rows request their own avatars; this covers profiles,
        // calls and the custom emoji in nearby messages.
        for url in pictures_on_screen(state, timeline, false, rooms_changed) {
            if !self.requested_pictures.contains(url) {
                self.requested_pictures.insert(url.to_owned());
                self.let_go_emoji.remove(url);
                wanted.push(url.to_owned());
            }
        }
        self.pictured_timeline = self.state.messages.clone();
        if rooms_changed {
            self.pictured_rooms = Some((
                self.state.list_changes,
                self.state.navigation.clone(),
                self.state.selected.clone(),
            ));
        }
        (!wanted.is_empty()).then_some(Effect::Backend(Command::Pictures(wanted)))
    }

    /// Keeps a picture that arrived, and once more than [`KEPT_PICTURES`]
    /// have, forgets those off screen, which are asked for again when they
    /// show. So that pictures on screen don't make it go through them each
    /// time one arrives, it waits for twice as many as it kept last. Custom
    /// emoji stay: the emoji picker asks for hundreds at once, and they're
    /// small. They don't count towards when the others go, or the emoji of a
    /// few servers would let thousands of avatars pile up.
    fn keep_picture(&mut self, url: String, picture: Arc<Picture>) {
        // A custom emoji the picker let go of before it came shows nowhere.
        if self.let_go_emoji.remove(&url) {
            return;
        }
        let emoji = is_custom_emoji(&url);
        // A card's own large pictures go with it.
        if url.ends_with(chat::EFFECT_PICTURE)
            || chat::is_frame_layer(&url)
            || (url.contains("/banners/") && url.contains(".gif?"))
        {
            self.effect_pictures.push(url.clone());
        }
        if self.state.pictures.insert(url, picture).is_none() && emoji {
            self.emoji_pictures += 1;
        }
        self.state.picture_changes += 1;
        let others = self.state.pictures.len() - self.emoji_pictures;
        if others <= KEPT_PICTURES.max(2 * self.pictures_kept) {
            return;
        }
        // Of a timeline, the rows on screen and those a short scroll away:
        // one that follows a busy channel can hold thousands, each with
        // someone else's avatar.
        let messages = &self.state.messages;
        let timeline =
            visible_range(messages, &self.visible_messages).map_or(&messages[..], |range| {
                let start = range.start().saturating_sub(PICTURED_AROUND);
                &messages[start..(range.end() + 1 + PICTURED_AROUND).min(messages.len())]
            });
        let shown: HashSet<String> = pictures_on_screen(&self.state, timeline, true, true)
            .map(str::to_owned)
            .collect();
        let kept = |url: &String| shown.contains(url) || is_custom_emoji(url);
        self.state.pictures.retain(|url, _| kept(url));
        let pictures = &self.state.pictures;
        self.requested_pictures
            .retain(|url| kept(url) || pictures.contains_key(url));
        self.pictures_kept = self.state.pictures.len() - self.emoji_pictures;
    }

    fn dispatch_action(&mut self, action: Action) -> Vec<Effect> {
        match action {
            // As typing `/` and the query would.
            Action::SlashQuery(query) => self.set_draft(format!("/{query}")),
            // The desktop still offers these, and no backend carries them out.
            Action::DeclineCall(_)
            | Action::CloseDm(_)
            | Action::MarkUnread(_) => vec![],
            Action::MoreResults => self.more_results(),
            Action::SearchEverywhere(everywhere) => self.search_everywhere(everywhere),
            Action::Navigate(navigation) => self.navigate(navigation),
            Action::MessagePerson(user) => self.message_person(user),
            Action::ShowProfilePanel(shown) => {
                self.state.profile_panel = shown;
                vec![]
            }
            Action::Open(id) => self.open(id, false),
            Action::OpenChat(id) => self.open(id, true),
            Action::GoToCall => self.go_to_call(),
            Action::SelectRoom(id) => self.select_room(id),
            Action::MarkRead(id) => self.mark_read(id),
            Action::EditLast => self.edit_last(),
            Action::MentionQuery(query) => self.mention_query(query),
            Action::SetDraft(body) => self.set_draft(body),
            Action::Send => self.send(),
            Action::Reply(item) => self.reply(item),
            Action::Edit(item) => self.begin_edit(item),
            Action::SetEditText(text) => self.set_edit_text(text),
            Action::SaveEdit => self.save_edit(),
            Action::CancelEdit => self.cancel_edit(),
            Action::CancelCompose => {
                if let Some(id) = self.state.selected.clone() {
                    self.finish_compose(&id);
                }
                vec![]
            }
            Action::React { item, key } => self.react(item, key),
            Action::RequestDelete(item) => self.request_delete(item),
            Action::Vote { item, answers } => self.vote(item, answers),
            Action::OpenPollDraft => self.open_poll_draft(),
            Action::EditPoll(edit) => self.edit_poll(edit),
            Action::PostPoll => self.post_poll(),
            Action::ClosePollDraft => {
                self.state.poll_draft = None;
                vec![]
            }
            Action::AskEndPoll(item) => self.ask_end_poll(item),
            Action::CancelEndPoll => {
                self.state.confirm_end_poll = None;
                vec![]
            }
            Action::EndPoll => self.end_poll(),
            Action::PinMessage(item) => self.pin_message(item),
            Action::StartForward(item) => self.start_forward(item),
            Action::ChooseForward(target) => self.choose_forward(target),
            Action::Forward(note) => self.forward(note),
            Action::CloseForward => {
                self.state.forwarding = None;
                vec![]
            }
            Action::ToggleSwitcher => self.toggle_switcher(),
            Action::SearchSwitcher(query) => {
                if let Some(switcher) = &mut self.state.switcher {
                    *switcher = query;
                }
                vec![]
            }
            Action::SwitchTo(id) => self.switch_to(id),
            Action::CloseSwitcher => {
                self.state.switcher = None;
                vec![]
            }
            Action::CancelDelete => {
                self.state.confirm_delete = None;
                vec![]
            }
            Action::ConfirmDelete => self.confirm_delete(),
            Action::Retry(item) => {
                self.queue_action(item, |room, item| Command::Retry { room, item })
            }
            Action::Stage(paths) => {
                self.stage(paths);
                vec![]
            }
            Action::Unstage(index) => self.unstage(index),
            Action::ToggleSpoiler(index) => self.toggle_spoiler(index),
            Action::ToggleShrinkInline(index) => self.toggle_shrink_inline(index),
            Action::SetStagedCaption(index, caption) => self.set_staged_caption(index, caption),
            Action::SaveAttachment { item, index, path } => self.save_attachment(item, index, path),
            Action::CopyAttachment { item, index } => self.copy_attachment(item, index),
            Action::ViewImage { item, index } => self.view_image(item, index),
            Action::SharpenImage { item, index, side } => self.sharpen_image(item, index, side),
            Action::PlayVideo {
                item,
                index,
                width,
                height,
            } => self.play_video(item, index, (width, height)),
            Action::Video(command) => {
                if command == chat::VideoCommand::Stop {
                    self.state.video = None;
                }
                vec![Effect::Backend(Command::Video(command))]
            }
            Action::ToggleVoiceMessage(item) => self.toggle_voice_message(item),
            Action::CloseImage => {
                self.state.viewer = None;
                vec![]
            }
            Action::CloseConversation => self.close_conversation(),
            Action::DismissNotice => {
                self.state.notice = None;
                vec![]
            }
            Action::Jump(item) => self.jump(item, false),
            Action::JumpInRoom { room, item } => self.jump_in_room(room, item),
            Action::JumpToUnread => match self.state.first_unread.clone() {
                Some(item) => self.jump(item, true),
                None => vec![],
            },
            Action::JumpToPresent => self.jump_to_present(),
            Action::LoadPictures(urls) => self.load_pictures(urls),
            Action::LoadExpressions(shortcodes) => {
                if shortcodes.is_empty() || self.state.preview {
                    vec![]
                } else {
                    vec![Effect::Backend(Command::Expressions(shortcodes))]
                }
            }
            Action::Earlier => self.earlier(),
            Action::Restore(pubkey) => {
                if self.state.busy || self.state.account.is_some() || self.state.preview {
                    vec![]
                } else {
                    self.start(chat::Start::Restore { pubkey })
                }
            }
            Action::SwitchAccount(next) => self.park(next),
            Action::RetrySync => {
                if self.state.busy || self.state.preview || self.state.account.is_none() {
                    vec![]
                } else {
                    vec![Effect::Backend(Command::RetrySync)]
                }
            }
            Action::Logout => self.logout(),
            Action::Preview => self.start_preview(),
            Action::RequestJoinVoice(id) => self.request_join_voice(id),
            Action::StartVideoCall(id) => self.request_video_call(id),
            Action::NavigateBack => self.walk_history(true),
            Action::NavigateForward => self.walk_history(false),
            Action::AcceptCall(id) => self.accept_call(id),
            Action::Pin { room, pinned } => self.pin(room, pinned),
            Action::ShowPins(shown) => self.show_pins(shown),
            Action::Search(query) => self.search(query),
            Action::OpenAddPeople => self.open_add_people(),
            Action::AddPeopleQuery(query) => {
                if let Some(picker) = &mut self.state.add_people {
                    picker.query = query;
                }
                vec![]
            }
            Action::SearchPeople(query) => {
                if query.trim().is_empty() {
                    self.state.people_search = None;
                    vec![]
                } else {
                    let changed = self
                        .state
                        .people_search
                        .as_ref()
                        .is_none_or(|ps| ps.query != query);
                    if changed {
                        self.state.people_search = Some(PeopleSearch {
                            query: query.clone(),
                            found: Vec::new(),
                        });
                    }
                    vec![Effect::Backend(chat::Command::FindPeople { query })]
                }
            }
            Action::ChoosePerson(user) => self.choose_person(user),
            Action::AddPeople => self.add_people(),
            Action::OpenJoinServer => self.open_join(),
            Action::FindInvite(typed) => self.find_invite(typed),
            Action::CloseJoin => {
                self.state.join = None;
                vec![]
            }
            Action::NewChannel { place, kind } => self.new_channel(place, kind),
            Action::AskChannel(ask) => self.ask_channel(ask),
            Action::OpenChannelSettings(room) => self.open_channel_settings(room),
            Action::SaveChannel { kind, settings } => self.save_channel(kind, settings),
            Action::CloseChannelDialog => {
                self.state.channel_dialog = None;
                vec![]
            }
            Action::AskLeaveGroup(room) => self.ask_leave_group(room),
            Action::Leave => self.leave(),
            Action::CloseLeave => {
                self.state.leave = None;
                vec![]
            }
            Action::AnswerPerson(_) => self.answer_person(),
            Action::AskMember { place, user, ask } => self.ask_member(place, user, ask),
            Action::ConfirmVoiceSwitch => self.confirm_voice_switch(),
            Action::CancelVoiceSwitch => {
                self.state.switch_voice = None;
                self.state.pending_watch = None;
                self.state.pending_camera = None;
                vec![]
            }
            Action::ReplyPing(ping) => {
                self.state.reply_ping = ping;
                vec![]
            }
            Action::ToggleReplyPing => {
                if let Some(room) = self.state.selected.clone()
                    && let Some(Compose::Reply { ping, .. }) = self.state.compose.get_mut(&room)
                {
                    *ping = !*ping;
                }
                vec![]
            }
            Action::StripTracking(strip) => {
                self.state.strip_tracking = strip;
                vec![]
            }
            Action::MediaPrivacy(media) => self.set_media_privacy(media),
            Action::LoadMedia { item, index } => {
                if self.state.preview {
                    vec![]
                } else {
                    vec![Effect::Backend(Command::LoadMedia { item, index })]
                }
            }
            Action::WindowFocused(focused) => {
                self.window_unfocused = !focused;
                vec![]
            }
            Action::EmbeddedNotes(shown) => {
                if self.state.preview {
                    vec![]
                } else {
                    vec![Effect::Backend(Command::EmbeddedNotes(shown))]
                }
            }
            Action::LastMessages(wanted) => {
                if self.state.preview {
                    vec![]
                } else {
                    vec![Effect::Backend(Command::LastMessages(wanted))]
                }
            }
            Action::ShowProfile { user, large } => self.show_profile(user, large),
            Action::CloseProfile => {
                self.state.profile = None;
                vec![]
            }
            Action::Voice(voice::Command::Join(id)) => self.dispatch(Action::RequestJoinVoice(id)),
            Action::Voice(command) => self.voice_command(command),
            Action::UnmuteOnJoin => self.voice_command_quietly(voice::Command::Mute(false)),
            Action::DeafenOnJoin => self.voice_command_quietly(voice::Command::Deafen(true)),
            #[cfg(feature = "cordn")]
            Action::CordnStart(start) => {
                if self.state.busy || self.state.account.is_some() || self.state.preview {
                    vec![]
                } else {
                    self.start(chat::Start::Cordn(start))
                }
            }
            #[cfg(feature = "cordn")]
            Action::Cordn(cmd) => {
                if self.state.preview || self.state.account.is_none() {
                    vec![]
                } else {
                    match &cmd {
                        chat::CordnCommand::StartDm { .. }
                        | chat::CordnCommand::AcceptWelcome { .. } => {
                            self.starting_dm = true;
                        }
                        chat::CordnCommand::JoinByLink { .. }
                        | chat::CordnCommand::AddCoordinator { .. } => {
                            self.state.join = None;
                        }
                        _ => {}
                    }
                    vec![Effect::Backend(Command::Cordn(cmd))]
                }
            }
        }
    }

    /// A notification titled with who wrote where: the person alone in a DM,
    /// else with the group.
    fn alert(&self, notification: chat::Notification) -> chat::Alert {
        let chat::Notification {
            room,
            author,
            body,
            avatar,
            mention,
        } = notification;
        let place = self.state.rooms.iter().find(|known| known.id == room);
        let title = match place {
            Some(place) if place.direct && place.person.is_some() => author,
            Some(place) => format!("{author} in {}", place.name),
            None => author,
        };
        let picture = avatar.and_then(|avatar| self.state.pictures.get(&avatar).cloned());
        chat::Alert {
            room,
            title,
            body,
            picture,
            call: false,
            mention,
            reminder: false,
        }
    }

    fn apply_event(&mut self, event: Event) -> Vec<Effect> {
        match event {
            Event::Voice(state) => {
                let sounds = call_sounds(&self.state.voice, &state);
                // Someone moved the call to another channel, as a bot does
                // from one that makes rooms: its view goes along.
                if let (Some(from), Some(to)) = (&self.state.voice.room, &state.room)
                    && from != to
                    && self.state.voice.active()
                    && self.state.selected.as_ref() == Some(from)
                {
                    self.pending_open = Some(to.clone());
                }
                // The call a stream waited for failed to join, or was left.
                if let Some((room, _)) = &self.state.pending_watch
                    && self.state.voice.room.as_ref() == Some(room)
                    && state.room.as_ref() != Some(room)
                {
                    self.state.pending_watch = None;
                }
                // The same for a video call's camera.
                if let Some(room) = &self.state.pending_camera
                    && self.state.voice.room.as_ref() == Some(room)
                    && state.room.as_ref() != Some(room)
                {
                    self.state.pending_camera = None;
                }
                self.state.voice = state;
                let mut effects = sounds;
                effects.extend(self.watch_when_connected());
                effects.extend(self.film_when_connected());
                return effects;
            }
            Event::Connected {
                user,
                trusted,
                storage,
            } => {
                self.state.account = Some(user);
                self.state.trusted = trusted;
                self.state.storage = Some(storage);
                self.state.busy = false;
                self.state.notice = None;
            }
            Event::Rooms(index) => {
                // Those that didn't change stay shared with the state's.
                chat::share_list(&mut self.listed_rooms, index.rooms);
                chat::share_list(&mut self.listed_servers, index.servers);
                return self.show_lists();
            }
            Event::ReadProgress { room, unread, mentions } => {
                if let Some(entry) = self.listed_rooms.iter_mut().find(|r| r.id == room) {
                    let entry = Arc::make_mut(entry);
                    entry.unread = unread;
                    entry.mentions = mentions;
                    return self.show_lists();
                }
            }
            Event::Image {
                room,
                item,
                index,
                picture,
            } => {
                if self.state.selected.as_ref() == Some(&room)
                    && let Some(viewer) = &mut self.state.viewer
                    && viewer.item == item
                {
                    viewer.pictures.insert(index, Some(picture));
                }
            }
            Event::SharpImage {
                room,
                item,
                index,
                side,
                picture,
            } => {
                let decoded = (room, item, index, side);
                if self.sharp_loading.as_ref() != Some(&decoded) {
                    return vec![];
                }
                self.sharp_loading = None;
                let (room, item, index, side) = decoded;
                let Some(selected) = self.state.selected.clone() else {
                    return vec![];
                };
                let Some(viewer) = &mut self.state.viewer else {
                    return vec![];
                };
                let shown = selected == room && viewer.item == item;
                let Some(sharp) = &mut viewer.sharp else {
                    return vec![];
                };
                // Of the picture in front, it is kept, even when asked for
                // by a viewer closed since; nothing smaller is asked for.
                if shown && sharp.index == index && picture.is_some() {
                    sharp.picture = picture;
                    sharp.asked = sharp.asked.max(side);
                }
                // Zoomed in further, or another picture zoomed, while it was
                // decoded.
                if sharp.side > sharp.asked {
                    sharp.asked = sharp.side;
                    let (item, index, side) = (viewer.item.clone(), sharp.index, sharp.side);
                    self.sharp_loading = Some((selected.clone(), item.clone(), index, side));
                    return vec![Effect::Backend(Command::SharpImage {
                        room: selected,
                        item,
                        index,
                        side,
                    })];
                }
            }
            // One asked for before avatars were turned off doesn't show.
            Event::Picture { url, picture } => {
                if self.state.media.avatars || is_custom_emoji(&url) {
                    self.keep_picture(url, picture);
                }
            }
            Event::Video(video) => {
                self.state.video = video.filter(|video| self.state.shows_room(&video.room));
            }
            Event::VoiceMessage(playback) => {
                self.state.voice_message = playback;
            }
            // A muted room holds back message notifications: a channel mention
            // still comes through, but a muted DM or thread stays quiet even
            // then.
            Event::Notify(notification)
                if self.state.rooms.iter().any(|room| {
                    room.id == notification.room
                        && room.muted
                        && (!notification.mention || room.direct || room.parent.is_some())
                }) => {}
            Event::Notify(notification) => {
                if !self.window_unfocused && self.state.shows_room(&notification.room) {
                    return vec![];
                }
                let sound = if notification.mention {
                    crate::sounds::Sound::Mention
                } else {
                    crate::sounds::Sound::Message
                };
                return vec![
                    Effect::Notify(self.alert(notification)),
                    Effect::Sound(sound),
                ];
            }
            // A reminder is the person's own, set by their answer to the
            // event: it comes whether or not the group is muted or open on
            // screen. One for a group that is no longer listed is dropped.
            Event::Remind(chat::Reminder { room, body }) => {
                let Some(place) = self.state.rooms.iter().find(|known| known.id == room) else {
                    return vec![];
                };
                let alert = chat::Alert {
                    title: place.name.clone(),
                    room,
                    body,
                    picture: None,
                    call: false,
                    mention: false,
                    reminder: true,
                };
                return vec![Effect::Remind(alert)];
            }
            // A group's events, for the calendar of every group's. A group
            // with none is not kept.
            Event::Calendar { room, events } => {
                if events.is_empty() {
                    self.state.calendars.remove(&room);
                } else {
                    self.state.calendars.insert(room, events);
                }
            }
            Event::FirstUnread { room, item } => {
                if self.state.selected.as_ref() == Some(&room) && !self.state.room_ready {
                    self.read_marker = Some(ReadMarker::At(item));
                }
            }
            Event::Timeline { room, messages } => {
                // A window on its way replaces what showed before.
                if self.state.selected.as_ref() == Some(&room) && !self.focusing {
                    // A backend can drop its oldest messages; what came before
                    // them loads again.
                    if let Some(first) = self.state.messages.first()
                        && !messages.iter().any(|message| message.item == first.item)
                    {
                        self.state.history_start = false;
                    }
                    self.state.room_ready = true;
                    self.state.messages = Arc::new(messages);
                    self.refresh_search();
                    self.place_unread();
                    let effects = self.seek();
                    self.read_latest();
                    return effects;
                }
            }
            Event::RoomError { room, message } => {
                if self.state.selected.as_ref() == Some(&room) {
                    self.state.notice = Some(message);
                }
            }
            Event::Members { room, members } => {
                // A list that came stays when a later check finds none came.
                let listed = members.is_err() && matches!(self.state.members, Some(Ok(_)));
                if self.state.selected.as_ref() == Some(&room) && !listed {
                    self.state.members = Some(members.map(Arc::new));
                }
            }
            Event::People { query, people } => {
                if let Some(search) = &mut self.state.people_search
                    && search.query.trim() == query.trim()
                {
                    search.found = people;
                }
            }
            // The desktop store keeps the directory for its dialog.
            Event::KeyPackageDirectory(_) => {}
            Event::DmStarted(Ok(room)) => {
                if std::mem::take(&mut self.starting_dm) {
                    self.pending_open = Some(room);
                }
            }
            Event::Pins { room, result } => self.pins_came(room, result),
            Event::SearchResults {
                query,
                limit,
                result,
            } => self.search_came(query, limit, result),
            Event::Reactors {
                item,
                key,
                after,
                limit,
                result,
                ..
            } => self.reactors_came(item, key, after, limit, result),
            Event::GroupChanged(result) => self.group_changed(result),
            // The harness has no invite dialog; the desktop store shows the link.
            Event::InviteMade { .. } => {}
            Event::ChannelSaved(result) => self.channel_saved(result),
            Event::Left { place, result } => self.left(place, result),
            // Likewise for the account's profile, which the desktop edits.
            Event::ProfileSaved { .. } => {}
            // The harness has no backup-import surface; the desktop store toasts it.
            Event::BackupImported { .. } => {}
            // Likewise for an export: the desktop store says where it went.
            Event::BackupExported { .. } => {}
            // And for a sync with the other devices: a toast says how it went.
            Event::DevicesSynced { .. } => {}
            // And for what a group's details were asked to do.
            Event::GroupDone(_) | Event::MediaCacheCleared(_) => {}
            Event::PersonSaved(result) => {
                if let Some(dialog) = &mut self.state.person_dialog {
                    match result {
                        Ok(()) => self.state.person_dialog = None,
                        Err(error) => {
                            dialog.saving = false;
                            dialog.error = Some(error);
                        }
                    }
                }
            }
            Event::DmStarted(Err(error)) => {
                if std::mem::take(&mut self.starting_dm) {
                    self.state.notice = Some(error);
                }
            }
            Event::HistoryLoaded {
                room,
                direction,
                history,
            } => {
                if self.state.selected.as_ref() == Some(&room) {
                    return self.history_loaded(direction, history);
                }
            }
            Event::SendResult { room, body, result } => {
                self.state.sending.remove(&room);
                let sent = self.sent_draft.remove(&room).unwrap_or(body);
                let files = self.sent_files.remove(&room).unwrap_or_default();
                match result {
                    Ok(()) => {
                        if self.state.drafts.get(&room) == Some(&sent) {
                            self.state.drafts.remove(&room);
                        }
                        if let Some(staged) = self.state.staged.get_mut(&room) {
                            staged.retain(|file| !files.contains(&file.path));
                        }
                        if matches!(self.state.compose.get(&room), Some(Compose::Reply { .. })) {
                            self.state.compose.remove(&room);
                        }
                        self.state.notice = None;
                    }
                    Err(error) => self.state.notice = Some(error.into()),
                }
            }
            Event::EditResult { room, item, result } => {
                self.state.sending.remove(&room);
                match result {
                    Ok(()) => {
                        if self
                            .state
                            .edit
                            .as_ref()
                            .is_some_and(|edit| edit.room == room && edit.item == item)
                        {
                            self.state.edit = None;
                        }
                        self.state.notice = None;
                    }
                    Err(error) => self.state.notice = Some(error),
                }
            }
            Event::Forwarded { room, result } => self.forwarded(room, result),
            Event::PollPosted { room, result } => self.poll_posted(room, result),
            Event::Saved { room, name, result } => {
                if self.state.selected.as_ref() == Some(&room) {
                    self.state.notice = Some(match result {
                        Ok(()) => format!("Saved {name}."),
                        Err(error) => error.into(),
                    });
                }
            }
            // Asked for just now, from the conversation.
            Event::Copied(picture) => match picture {
                Ok(picture) => return vec![Effect::CopyPicture(picture)],
                Err(error) => self.state.notice = Some(error.into()),
            },
            Event::Sync(online) => self.state.online = online,
            Event::Error(error) => {
                self.state.busy = false;
                self.state.notice = Some(error);
            }
            #[cfg(feature = "cordn")]
            Event::Cordn(snapshot) => {
                let mut effects = Vec::new();
                let display = if !snapshot.own_display_name.is_empty() {
                    Some(snapshot.own_display_name.clone())
                } else if !snapshot.own_name.is_empty() {
                    Some(snapshot.own_name.clone())
                } else {
                    None
                };
                self.state.account_name = display;
                self.state.account_avatar = snapshot.own_picture.clone().filter(|s| !s.is_empty());
                if let Some(url) = self.state.account_avatar.clone()
                    && !self.state.pictures.contains_key(&url)
                {
                    effects.push(Effect::Backend(Command::Cordn(
                        chat::CordnCommand::FetchPictures { urls: vec![url] },
                    )));
                }
                for chat in &snapshot.folders.chats {
                    let rid = crate::cordn_chat::room_id(&chat.gid);
                    if chat.is_pinned() {
                        if !self.state.pinned.contains(&rid) {
                            self.state.pinned.push(rid);
                        }
                    } else if chat.pin_stamp().is_some() {
                        self.state.pinned.retain(|id| *id != rid);
                    }
                }
                self.state.cordn = Some(Arc::new(snapshot));
                self.refresh_profile_card();
                return effects;
            }
            #[cfg(feature = "cordn")]
            Event::CommonGroups { person, rooms } => self.common_groups_found(&person, &rooms),
            #[cfg(feature = "cordn")]
            Event::SecretKey(key) => self.state.revealed_secret_key = key,
            #[cfg(feature = "cordn")]
            Event::PairingUri(uri) => self.state.revealed_pairing_uri = uri,
            #[cfg(feature = "cordn")]
            Event::AuthUrl(url) => return vec![Effect::OpenPage(url)],
            #[cfg(feature = "cordn")]
            Event::ChessNip64Received { .. } => {}
            // The desktop reports whether the coordinator took the request.
            #[cfg(feature = "cordn")]
            Event::JoinLinkResult { .. } => {}
            // A room a join request was waiting on opened by itself: open
            // it once the lists carry it, like a DM that just started.
            #[cfg(feature = "cordn")]
            Event::RequestedRoomJoined(room) => self.pending_open = Some(room),
            Event::LoggedOut => {
                let next = self.switch_to.take();
                self.reset();
                #[cfg(feature = "cordn")]
                {
                    self.state.cordn = None;
                    self.state.revealed_secret_key = None;
                    self.state.revealed_pairing_uri = None;
                }
                if let Some(pubkey) = next {
                    return self.start(chat::Start::Restore { pubkey });
                }
            }
        }
        vec![]
    }

    fn start(&mut self, start: chat::Start) -> Vec<Effect> {
        self.state.busy = true;
        self.state.notice = Some("Connecting to Cordn...".into());
        vec![Effect::Start(start)]
    }

    /// Reports the timeline items currently in or near the UI's viewport, and
    /// whether the viewport is following the newest message.
    pub fn set_visible_messages(
        &mut self,
        items: Vec<String>,
        at_end: bool,
        read_through: Option<String>,
    ) -> Vec<Effect> {
        self.state.reading = at_end && !self.state.detached;
        self.read_latest();
        let items_changed = self.visible_messages != items;
        if items_changed {
            self.visible_messages = items.clone();
            self.pictured_timeline = Arc::new(vec![]);
        }
        let mut effects = Vec::new();
        if !self.state.preview
            && let Some(room) = self.state.selected.clone()
        {
            let load_later = self.state.detached && !self.state.loading_later
                && !self.focusing
                && (at_end || items.last() == self.state.messages.last().map(|m| &m.item));
            effects.push(Effect::Backend(Command::VisibleMessages {
                room: room.clone(),
                items,
                at_end: self.state.reading,
                read_through,
            }));
            if load_later {
                self.state.loading_later = true;
                effects.push(Effect::Backend(Command::Later(room)));
            }
        }
        if items_changed {
            effects.extend(self.request_pictures());
        }
        effects
    }

    /// Emoji in the timeline rows reported by the UI's viewport.
    /// Those reports already include their short scroll margins. Animation
    /// pins must not cover the entire loaded history: picker downloads could
    /// otherwise make off-screen message animations unevictable.
    pub fn visible_message_emoji(&self) -> impl Iterator<Item = &chat::CustomEmoji> {
        fn shown<'a>(messages: &'a [Arc<ChatMessage>], ids: &[String]) -> &'a [Arc<ChatMessage>] {
            visible_range(messages, ids).map_or(&[], |range| &messages[range])
        }
        shown(&self.state.messages, &self.visible_messages)
            .iter()
            .flat_map(|message| &message.emoji)
    }

    /// The `count` reactions this device adds most, then the defaults.
    pub fn frequent_reactions(&self, count: usize) -> Vec<String> {
        let mut used: Vec<_> = self.reaction_uses.iter().collect();
        used.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
        let mut frequent: Vec<String> = Vec::with_capacity(count);
        for key in used
            .into_iter()
            .map(|(key, _)| key.as_str())
            .chain(DEFAULT_REACTIONS)
        {
            if frequent.len() == count {
                break;
            }
            if !frequent.iter().any(|known| known == key) {
                frequent.push(key.to_owned());
            }
        }
        frequent
    }

    /// How often this device added each reaction, for an adapter to keep across runs.
    pub fn reaction_uses(&self) -> &HashMap<String, u32> {
        &self.reaction_uses
    }

    /// Restore counts kept from [`Self::reaction_uses`], keeping any higher count.
    pub fn remember_reaction_uses(&mut self, uses: HashMap<String, u32>) {
        for (key, count) in uses {
            let known = self.reaction_uses.entry(key).or_default();
            *known = (*known).max(count);
        }
    }

    /// Each server's last selected channel, by server ID, for an adapter to keep
    /// across runs.
    pub fn last_channels(&self) -> HashMap<String, String> {
        self.last_selected
            .iter()
            .filter_map(|(navigation, room)| match navigation {
                Navigation::Server(server) => Some((server.clone(), room.clone())),
                Navigation::DirectMessages => None,
            })
            .collect()
    }

    /// Restore channels kept from [`Self::last_channels`]. A channel selected
    /// during this run wins, and a channel no longer joined is skipped on navigation.
    pub fn remember_channels(&mut self, channels: HashMap<String, String>) {
        for (server, room) in channels {
            self.last_selected
                .entry(Navigation::Server(server))
                .or_insert(room);
        }
    }
}

#[cfg(test)]
mod tests;
