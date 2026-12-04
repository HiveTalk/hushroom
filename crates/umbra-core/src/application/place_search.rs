//! Places to go: where a message may be forwarded, those whose name holds
//! the search, and where the quick switcher goes. With nothing searched
//! for, the quick switcher lists the conversations opened lately, without
//! the one open. A search ranks every place by how well its name matches,
//! and ties by name.

use std::{cell::OnceCell, sync::Arc};

use super::{AppState, PlacesUsed};
use crate::chat::{ChatRoom, ChatServer};

/// The conversations opened lately that are listed, and that are kept.
const VISITED: usize = 8;
const VISITED_KEPT: usize = 16;
/// The most places the quick switcher lists for a search.
const FOUND: usize = 50;
/// Categories whose rooms the quick switcher leaves out: the names message
/// requests were once listed under. A folder of either name hides its rooms
/// here too.
const REQUESTS: &str = "Message requests";
const SPAM: &str = "Spam";

impl PlacesUsed {
    /// Counts a conversation opened lately.
    pub(super) fn visit(&mut self, room: &str) {
        self.visited.retain(|id| id != room);
        self.visited.insert(0, room.to_owned());
        self.visited.truncate(VISITED_KEPT);
        self.changes += 1;
    }

    /// Counts the changes to what ranks places, so a client can tell when
    /// its list of them is out of date.
    pub fn changes(&self) -> u64 {
        self.changes
    }
}

/// How well `name` matches `query`, both in lower case, as Discord's search
/// scores a channel or group: the whole name, its start, within it, each
/// word within it, its letters in order. A channel's dashes match spaces.
fn name_score(name: &str, query: &str) -> u32 {
    let name = name.replace('-', " ");
    if name == query {
        10
    } else if name.starts_with(query) {
        7
    } else if name.contains(query) {
        5
    } else if query
        .split([',', ' '])
        .filter(|word| !word.is_empty())
        .all(|word| name.contains(word))
    {
        3
    } else if in_order(&name, query) {
        1
    } else {
        0
    }
}

/// How well a person's `name` matches `query`, as Discord's search scores
/// people: by its start, or its letters in order.
fn person_score(name: &str, query: &str) -> u32 {
    if name.starts_with(query) {
        10
    } else if in_order(name, query) {
        1
    } else {
        0
    }
}

/// `query`'s letters all come in `name`, in order.
fn in_order(name: &str, query: &str) -> bool {
    let mut letters = name.chars();
    query
        .chars()
        .filter(|letter| !letter.is_whitespace())
        .all(|wanted| letters.any(|letter| letter == wanted))
}

/// A place the quick switcher goes to: a conversation, or a server.
#[derive(Clone, Copy)]
pub enum Place<'a> {
    Room(&'a ChatRoom),
    Server(&'a ChatServer),
}

impl Place<'_> {
    pub fn name(&self) -> &str {
        match self {
            Place::Room(room) => &room.name,
            Place::Server(server) => &server.name,
        }
    }
}

/// What a search looks for, by the character it starts with.
#[derive(Clone, Copy)]
enum Only {
    Everything,
    /// `@`: people.
    People,
    /// `#` in the quick switcher: text channels.
    Text,
    /// `!`: voice channels.
    Voice,
    /// `*`: servers.
    Servers,
}

impl Only {
    /// What `query` looks for, and the rest of it.
    fn of(query: &str) -> (Self, &str) {
        let only = match query.chars().next() {
            Some('@') => Only::People,
            Some('#') => Only::Text,
            Some('!') => Only::Voice,
            Some('*') => Only::Servers,
            _ => return (Only::Everything, query),
        };
        (only, query[1..].trim_start())
    }
}

/// Ranks places by name.
struct Ranking<'a> {
    state: &'a AppState,
    /// The servers' names in lower case, by their place in
    /// [`AppState::servers`], made the first time a search needs them.
    server_names: OnceCell<Vec<String>>,
}

impl<'a> Ranking<'a> {
    fn new(state: &'a AppState) -> Self {
        Self {
            state,
            server_names: OnceCell::new(),
        }
    }

    /// Those listed with nothing searched for: the conversations opened
    /// lately, the latest first.
    fn unsearched<'b>(&self, places: impl Iterator<Item = &'b ChatRoom>) -> Vec<&'b ChatRoom> {
        let places: Vec<&ChatRoom> = places.collect();
        self.state
            .places_used
            .visited
            .iter()
            .filter_map(|id| places.iter().find(|room| room.id == *id).copied())
            .take(VISITED)
            .collect()
    }

    /// How well a conversation matches `query`, in lower case; not at all
    /// if it isn't what the search looks for.
    fn room(&self, room: &ChatRoom, only: Only, query: &str) -> f64 {
        let person = room.person.as_deref().filter(|_| room.direct);
        let wanted = match only {
            Only::Everything => true,
            Only::People => person.is_some(),
            Only::Text => !room.direct && !room.voice,
            Only::Voice => !room.direct && room.voice,
            Only::Servers => false,
        };
        if !wanted {
            return 0.0;
        }
        let name = room.name.to_lowercase();
        match person {
            // People get more for a DM.
            Some(_) => f64::from(person_score(&name, query)) * 1.1,
            None if room.direct => f64::from(name_score(&name, query)),
            None => {
                // A channel's server's name may hold words of it too.
                let in_server = || {
                    let servers = &self.state.servers;
                    let Some(at) = servers
                        .iter()
                        .position(|server| server.channels.contains(&room.id))
                    else {
                        return false;
                    };
                    let names = self.server_names.get_or_init(|| {
                        servers
                            .iter()
                            .map(|server| server.name.to_lowercase())
                            .collect()
                    });
                    let server = &names[at];
                    query
                        .split(' ')
                        .filter(|word| !word.is_empty())
                        .all(|word| name.contains(word) || server.contains(word))
                };
                let score = match name_score(&name, query) {
                    0 if query.contains(' ') && in_server() => 3,
                    score => score,
                };
                f64::from(score)
            }
        }
    }

    /// How well a server matches `query`, in lower case.
    fn server(&self, server: &ChatServer, query: &str) -> f64 {
        f64::from(name_score(&server.name.to_lowercase(), query))
    }
}

/// `name`'s letters in lower case, for ordering without allocating.
fn lower(name: &str) -> impl Iterator<Item = char> + '_ {
    name.chars().flat_map(char::to_lowercase)
}

/// The places that matched, the best first, and those as good by `name`
/// regardless of case.
fn found<T>(scored: impl Iterator<Item = (f64, T)>, name: impl Fn(&T) -> &str) -> Vec<T> {
    let mut found: Vec<(f64, T)> = scored.filter(|(score, _)| *score > 0.0).collect();
    found.sort_by(|a, b| {
        b.0.total_cmp(&a.0)
            .then_with(|| lower(name(&a.1)).cmp(lower(name(&b.1))))
    });
    found.into_iter().map(|(_, place)| place).collect()
}

impl AppState {
    /// Where the message being forwarded may go, in the order its dialog
    /// lists them.
    pub fn forward_places(&self) -> Vec<&ChatRoom> {
        let Some(forwarding) = &self.forwarding else {
            return vec![];
        };
        let query = forwarding.query.trim().to_lowercase();
        self.rooms
            .iter()
            .map(Arc::as_ref)
            .filter(|room| self.can_forward_to(room))
            .filter(|room| room.name.to_lowercase().contains(&query))
            .collect()
    }

    /// Where the quick switcher goes, in the order it lists them: with
    /// nothing searched for, the conversations opened lately but the one
    /// open; otherwise the conversations and servers
    /// that match, the best first, up to [`FOUND`]. Conversations this
    /// account may not read stay out, and so do message requests, as the DM
    /// list leaves them out.
    pub fn switcher_places(&self) -> Vec<Place<'_>> {
        let Some(query) = &self.switcher else {
            return vec![];
        };
        let places = self
            .rooms
            .iter()
            .map(Arc::as_ref)
            .filter(|room| !room.locked && room.category != REQUESTS && room.category != SPAM);
        let ranking = Ranking::new(self);
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            let open = self.selected.as_deref();
            let places = places.filter(|room| Some(room.id.as_str()) != open);
            return ranking
                .unsearched(places)
                .into_iter()
                .map(Place::Room)
                .collect();
        }
        let (only, query) = Only::of(&query);
        let rooms = places.map(|room| (ranking.room(room, only, query), Place::Room(room)));
        let servers = self
            .servers
            .iter()
            .filter(|_| matches!(only, Only::Everything | Only::Servers))
            .map(|server| (ranking.server(server, query), Place::Server(server)));
        let mut found = found(rooms.chain(servers), Place::name);
        found.truncate(FOUND);
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_score_as_discords_search_does() {
        assert_eq!(name_score("general", "general"), 10);
        assert_eq!(name_score("general-chat", "general chat"), 10);
        assert_eq!(name_score("general", "gen"), 7);
        assert_eq!(name_score("off-topic", "topic"), 5);
        assert_eq!(name_score("weekend plans", "plans week"), 3);
        assert_eq!(name_score("general", "gnl"), 1);
        assert_eq!(name_score("general", "xyz"), 0);
        assert_eq!(person_score("bob", "bo"), 10);
        assert_eq!(person_score("bob", "bb"), 1);
        assert_eq!(person_score("bob", "x"), 0);
    }
}
