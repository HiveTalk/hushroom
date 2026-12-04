//! A Discord server member's menu, as Discord's client offers it: what it
//! shows depends on this account's permissions in the server and on its
//! highest role against theirs. Each check reads the server the latest
//! snapshot shares, and the member's roles and timeout from the service's
//! names, only when a menu opens or a choice is made.

use super::*;
use crate::chat::{MemberChange, ServerRole};

/// How long [`MenuChoice::Timeout`] times someone out, in seconds, as
/// Discord's client offers it: 60 seconds, 5 or 10 minutes, an hour, a day
/// or a week. Discord allows up to 28 days.
pub const TIMEOUT_TIMES: [u32; 6] = [60, 5 * 60, 10 * 60, 3600, 24 * 3600, 7 * 24 * 3600];

/// How far back [`MenuChoice::Ban`] deletes the member's messages, in
/// seconds, as Discord's client offers it: none, the last hour, 6, 12 or 24
/// hours, 3 days or 7 days.
pub const BAN_HISTORY: [u32; 7] = [
    0,
    3600,
    6 * 3600,
    12 * 3600,
    24 * 3600,
    3 * 24 * 3600,
    7 * 24 * 3600,
];

/// A role in a member's roles submenu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoleChoice {
    pub role: ServerRole,
    /// The member holds it.
    pub held: bool,
    /// This account may give it or take it away; the rest show greyed.
    pub grantable: bool,
}

/// The change a member's dialog makes, with its choice and what was written.
pub(super) fn change(ask: PersonAsk, choice: usize, text: String) -> MemberChange {
    let pick = |times: &[u32]| times[choice.min(times.len() - 1)];
    match ask {
        PersonAsk::Timeout => MemberChange::Timeout {
            until_ms: Some(crate::clock::now_ms() + u64::from(pick(&TIMEOUT_TIMES)) * 1000),
            reason: text,
        },
        PersonAsk::Kick => MemberChange::Kick { reason: text },
        PersonAsk::Ban => MemberChange::Ban {
            delete_seconds: pick(&BAN_HISTORY),
            reason: text,
        },
        _ => MemberChange::Nickname(text),
    }
}

impl Application {
    /// What someone's menu offers: in a Discord server's channel, their
    /// menu as a member of it; elsewhere [`AppState::person_choices`]. Each
    /// invites them to a server, as Discord's do, and offers the open room's
    /// apps' user commands.
    pub fn person_choices(&self, user: &str) -> Vec<MenuChoice> {
        let mut choices = self.state.person_choices(user);
        self.offer_invite(user, &mut choices);
        if let Some(room) = self.state.selected.as_deref() {
            self.offer_apps(room, user, &mut choices);
        }
        #[cfg(feature = "cordn")]
        if let Some(room) = self.state.selected_room()
            && room.network == Network::Cordn
            && !room.direct
            && !self.state.preview
            && !self.state.is_cordn_self(user)
            && self
                .state
                .cordn
                .as_ref()
                .is_some_and(|s| s.admin_rooms.contains(&room.id))
            && !choices.contains(&MenuChoice::Kick)
        {
            choices.push(MenuChoice::Kick);
        }
        choices
    }

    /// Someone's menu in a voice channel, from a right click on them in its
    /// call or under it in the channel list: their menu as a member of its
    /// server, with what the call offers, as Discord's has it. Nothing in a
    /// DM's or a Matrix room's call, where the right click sets only their
    /// volume.
    pub fn voice_person_choices(&self, room: &str, user: &str) -> Vec<MenuChoice> {
        let _ = (room, user);
        vec![]
    }

    /// Someone in the voice channel `place`, as its list shows them.
    pub fn voice_person(&self, place: &str, user: &str) -> Option<&crate::chat::VoicePerson> {
        self.state
            .rooms
            .iter()
            .find(|room| room.id == place && room.voice)?
            .people
            .iter()
            .find(|person| person.id == user)
    }

    /// The voice channels someone in the voice channel `place` may be moved
    /// to, by room id and name, in the channel list's order, as Discord's
    /// Move to offers them: for this account, those it may join, which it
    /// joins; for someone else, with Move Members here, those it may move
    /// them to, which it or they may join.
    pub fn move_targets(&self, place: &str, user: &str) -> Vec<(String, String)> {
        let _ = (place, user);
        vec![]
    }

    /// What moving someone in the voice channel `place` to the voice
    /// channel `to` does, from their menu's Move to or by dragging them onto
    /// it: this account joins it, and someone else is moved there. Nothing
    /// unless `to` is one of their [`move_targets`](Self::move_targets).
    pub fn move_to(&self, place: &str, user: &str, to: &str) -> Option<Action> {
        if !self
            .move_targets(place, user)
            .iter()
            .any(|(room, _)| room == to)
        {
            return None;
        }
        Some(if self.state.relation(user) == Relation::Me {
            Action::RequestJoinVoice(to.to_owned())
        } else {
            Action::ChangeMember {
                place: place.to_owned(),
                user: user.to_owned(),
                change: MemberChange::Move(Some(to.to_owned())),
            }
        })
    }

    /// Whether a call with someone can start a DM first: Discord's member
    /// menu offers Call for anyone but oneself, an app or someone blocked,
    /// not only friends.
    fn may_start_dm_call(&self, user: &str) -> bool {
        let state = &self.state;
        !user.starts_with('@')
            && !matches!(state.relation(user), Relation::Me | Relation::Bot)
            && !state.is_blocked(user)
            && state.discord_online
            && !state.busy
    }

    /// The server's roles for a member's roles submenu, highest first: each
    /// ticked when they hold it, greyed when this account may not give or
    /// take it. Built when the menu opens.
    pub fn role_choices(&self, place: &str, user: &str) -> Vec<RoleChoice> {
        {
            let _ = (place, user);
            vec![]
        }
    }

    /// Puts `@Name ` in the open channel's draft, after what's there.
    pub(super) fn mention_person(&mut self, user: String) -> Vec<Effect> {
        let state = &self.state;
        let writable = state
            .selected_room()
            .is_some_and(|room| state.writable(room));
        let person = state.person(&user);
        let (true, Some(person), false) = (writable, person, state.relation(&user) == Relation::Me)
        else {
            return vec![];
        };
        let mut draft = state.draft().to_owned();
        if !draft.is_empty() && !draft.ends_with(char::is_whitespace) {
            draft.push(' ');
        }
        draft.push('@');
        draft.push_str(&person.name);
        draft.push(' ');
        self.dispatch(Action::SetDraft(draft))
    }

    /// Opens the DM with someone and starts its call, or starts a DM with
    /// them first, whose call starts once it opens.
    pub(super) fn call_person(&mut self, user: String) -> Vec<Effect> {
        if let Some(dm) = self.state.dm_with(&user) {
            let dm = dm.id.clone();
            if !self.state.can_join_voice(&dm) {
                return vec![];
            }
            let mut effects = self.dispatch(Action::Open(dm.clone()));
            effects.extend(self.dispatch(Action::RequestJoinVoice(dm)));
            return effects;
        }
        if !self.may_start_dm_call(&user) {
            return vec![];
        }
        self.starting_dm = true;
        self.pending_call = true;
        vec![Effect::Backend(Command::StartDm {
            id: user,
            discord: true,
        })]
    }

    /// Opens a member's dialog: their nickname, or for another member, a
    /// timeout, a kick or a ban, each only when this account may.
    pub(super) fn ask_member(
        &mut self,
        place: String,
        user: String,
        ask: PersonAsk,
    ) -> Vec<Effect> {
        #[cfg(feature = "cordn")]
        if !self.state.preview
            && Network::of(&place) == Network::Cordn
            && ask == PersonAsk::Kick
            && !self.state.is_cordn_self(&user)
            && self.state.rooms.iter().any(|r| r.id == place && !r.direct)
            && self
                .state
                .cordn
                .as_ref()
                .is_some_and(|s| s.admin_rooms.contains(&place))
        {
            let name = self
                .state
                .person(&user)
                .map(|person| person.name)
                .unwrap_or_else(|| "this member".into());
            self.state.person_dialog = Some(PersonDialog {
                user,
                name,
                ask,
                location: "ContextMenu",
                text: Some(String::new()),
                saving: false,
                error: None,
                server: Some(place),
                choice: 0,
            });
            return vec![];
        }
        let _ = (place, user, ask);
        vec![]
    }

    /// Gives a member a role or takes it away, ends their timeout, or mutes,
    /// deafens, moves or disconnects them in voice, when this account may;
    /// Discord's GUILD_MEMBER_UPDATE or VOICE_STATE_UPDATE shows it.
    pub(super) fn change_member(
        &mut self,
        place: String,
        user: String,
        change: MemberChange,
    ) -> Vec<Effect> {
        let _ = (place, user, change);
        vec![]
    }
}

