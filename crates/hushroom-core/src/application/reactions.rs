//! Who reacted to a message, as Discord's client shows them: hovering a
//! reaction names the first few in its tooltip, and a message's "View
//! Reactions" opens a window listing everyone, one reaction at a time, a
//! page at a time. The window keeps no one once it closes. The same window
//! lists who voted in a Discord poll, one answer at a time.

use super::*;
use crate::chat::{PollAnswer, Reactor};

/// How many people a reaction's tooltip asks for, and names.
pub const TIP_PEOPLE: u32 = 3;
/// How many people the Reactions window loads at a time.
const REACTOR_PAGE: u32 = 100;

/// Who a reaction's tooltip names.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReactionTip {
    pub item: String,
    pub key: String,
    /// How many had reacted when they were asked for: a new count asks
    /// again.
    count: usize,
    /// Their names, or `None` while they're on their way or didn't come.
    pub names: Option<Vec<String>>,
}

/// A message's Reactions window.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReactionsWindow {
    pub room: String,
    pub item: String,
    /// It lists who voted in the message's poll rather than who reacted.
    pub poll: bool,
    /// The reaction whose people show, or the poll answer's id.
    pub key: String,
    pub people: Vec<Reactor>,
    pub loading: bool,
    /// A page came short: there's no one after it, whatever the count says.
    ended: bool,
    pub error: Option<String>,
    /// This account may remove others' reactions here: a Discord
    /// moderator's.
    pub can_remove: bool,
}

impl ReactionsWindow {
}

impl AppState {
    /// The tooltip of the reaction the pointer is over, once its names came.
    pub fn reaction_tip(&self) -> Option<(&ReactionTip, &Reaction)> {
        let (item, key) = self.hovered_reaction.as_ref()?;
        let reaction = self.reaction(item, key)?;
        let tip = self
            .reaction_tips
            .iter()
            .find(|tip| &tip.item == item && &tip.key == key)?;
        tip.names.as_ref().filter(|names| !names.is_empty())?;
        Some((tip, reaction))
    }

    /// The Reactions window's message's reactions, as its column lists
    /// them: the most first, ties as the message has them.
    pub fn window_reactions(&self) -> Vec<&Reaction> {
        let Some(window) = &self.reactions else {
            return vec![];
        };
        let mut reactions: Vec<&Reaction> = self
            .message(&window.item)
            .map(|message| message.reactions.iter().collect())
            .unwrap_or_default();
        reactions.sort_by_key(|reaction| std::cmp::Reverse(reaction.count));
        reactions
    }

    /// The answers of the poll whose voters the window lists, in its order.
    pub fn window_answers(&self) -> &[PollAnswer] {
        self.reactions
            .as_ref()
            .filter(|window| window.poll)
            .and_then(|window| self.message(&window.item)?.poll.as_ref())
            .map_or(&[], |poll| &poll.answers)
    }

    /// Discord has more of the window's people than it loaded.
    pub fn more_reactors(&self) -> bool {
        self.reactions.as_ref().is_some_and(|window| {
            let count = if window.poll {
                self.window_answers()
                    .iter()
                    .find(|answer| answer.id.to_string() == window.key)
                    .map(|answer| answer.votes)
            } else {
                self.reaction(&window.item, &window.key)
                    .map(|reaction| reaction.count)
            };
            !window.ended && count.is_some_and(|count| count > window.people.len())
        })
    }

    fn reaction(&self, item: &str, key: &str) -> Option<&Reaction> {
        self.message(item)?
            .reactions
            .iter()
            .find(|reaction| reaction.key == key)
    }
}

impl Application {

    /// A page of people came, for a tooltip or the window, or didn't.
    pub(super) fn reactors_came(
        &mut self,
        item: String,
        key: String,
        after: Option<String>,
        limit: u32,
        result: Result<Vec<Reactor>, String>,
    ) {
        if limit == REACTOR_PAGE
            && let Some(window) = &mut self.state.reactions
            && window.item == item
            && window.key == key
            && window.loading
            && window.people.last().map(|person| &person.id) == after.as_ref()
        {
            window.loading = false;
            match &result {
                Ok(people) => window.people.extend(
                    people
                        .iter()
                        .filter(|person| !window.people.iter().any(|known| known.id == person.id))
                        .cloned()
                        .collect::<Vec<_>>(),
                ),
                Err(error) => window.error = Some(error.clone()),
            }
            window.ended = result
                .as_ref()
                .is_ok_and(|people| people.len() < REACTOR_PAGE as usize);
        }
        if limit == TIP_PEOPLE
            && after.is_none()
            && let Some(tip) = self
                .state
                .reaction_tips
                .iter_mut()
                .find(|tip| tip.item == item && tip.key == key)
        {
            tip.names = result.ok().map(|people| {
                people
                    .into_iter()
                    .take(TIP_PEOPLE as usize)
                    .map(|person| person.name)
                    .collect()
            });
        }
    }
}
