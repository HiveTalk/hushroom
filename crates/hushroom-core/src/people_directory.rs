//! The people a conversation can start with because they have published a
//! key package on one of the account's coordinators, the people the
//! account knows, and finding someone among them.
//!
//! One look at the coordinators lists the newest key packages on each
//! ([`DirectoryUpdate::Listed`]). The people the account knows who are not
//! among them are not asked about until the person picks them out, by the
//! Known filter or by searching, since asking names them to the
//! coordinators ([`DirectoryUpdate::Checked`]). Names and pictures follow
//! ([`DirectoryUpdate::Named`]).

use std::collections::HashSet;

use crate::chat::Contact;

/// Whether someone has a key package on the account's coordinators.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    /// On the coordinators in [`DirectoryPerson::coordinators`].
    Listed,
    /// Not asked about yet.
    Unchecked,
    /// Asked about, and no coordinator lists one.
    Unlisted,
    /// Asked about, and no coordinator that answered lists one, but one did
    /// not answer.
    Unanswered,
}

/// Someone in the directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirectoryPerson {
    /// `id` is their public key as lowercase hex and `detail` their npub.
    /// `name` is their profile's name, or a short npub without one.
    pub contact: Contact,
    /// Their profile gave the name.
    pub named: bool,
    /// The coordinator to start a conversation with them on, when listed.
    pub coordinator: String,
    /// What the account calls that coordinator.
    pub coordinator_label: String,
    /// Every coordinator that lists a key package of theirs, as lowercase
    /// hex: any of these can bring them into a group on it.
    pub coordinators: Vec<String>,
    /// How many of their key packages are listed.
    pub packages: usize,
    /// Every one of those is last-resort.
    pub last_resort_only: bool,
    /// When their newest listed package was published, in milliseconds.
    pub at: i64,
    /// The account knows them: they have a conversation with it, or a
    /// nickname from it.
    pub known: bool,
    /// Typed in by key: shown while the search is that key.
    pub pasted: bool,
    pub reach: Reach,
}

/// How a row can be used, where the list is for `coordinator` or any.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowState {
    /// A conversation can start, or an invitation be made, on this
    /// coordinator.
    Ready(String),
    /// Being asked about.
    Checking,
    /// Not listed by the coordinators that answered, but one did not.
    Unanswered,
    /// No key package where it is needed.
    Unreachable,
}

impl DirectoryPerson {
    /// Whether `query` finds them: every word of it in their name, npub or
    /// hex public key, ignoring case. An empty query finds everyone.
    pub fn matches(&self, query: &str) -> bool {
        let name = self.contact.name.to_lowercase();
        let npub = self.contact.detail.to_lowercase();
        let hex = self.contact.id.to_lowercase();
        query.split_whitespace().all(|word| {
            let word = word.to_lowercase();
            let word = word.strip_prefix("nostr:").unwrap_or(&word);
            name.contains(word) || npub.contains(word) || hex.contains(word)
        })
    }

    /// Whether a coordinator lists them: `coordinator`, or any.
    pub fn listed_on(&self, coordinator: Option<&str>) -> bool {
        match coordinator {
            Some(c) => self.coordinators.iter().any(|k| k.eq_ignore_ascii_case(c)),
            None => !self.coordinators.is_empty(),
        }
    }

    /// How their row can be used in a list for `coordinator`, or any.
    pub fn state(&self, coordinator: Option<&str>) -> RowState {
        if self.listed_on(coordinator) {
            let on = coordinator.map_or_else(|| self.coordinator.clone(), str::to_ascii_lowercase);
            RowState::Ready(on)
        } else {
            match self.reach {
                Reach::Unchecked => RowState::Checking,
                Reach::Unanswered => RowState::Unanswered,
                Reach::Listed | Reach::Unlisted => RowState::Unreachable,
            }
        }
    }

    /// Whether a search picks them out by more than where they show: their
    /// key typed in, or, for someone known, two or more letters of the name
    /// their profile gives them. Only someone picked out is asked about,
    /// since asking names them to the coordinators: a letter that happens to
    /// be in many keys picks out nobody.
    fn searched_for(&self, query: &str) -> bool {
        let query = query.trim();
        if query.is_empty() {
            return false;
        }
        if self.pasted {
            return true;
        }
        if !self.known || !self.named || query.chars().filter(|c| !c.is_whitespace()).count() < 2 {
            return false;
        }
        let name = self.contact.name.to_lowercase();
        query
            .split_whitespace()
            .all(|word| name.contains(&word.to_lowercase()))
    }
}

/// What a list shows.
#[derive(Clone, Copy, Debug, Default)]
pub struct ViewOptions<'a> {
    /// What is typed in its search box.
    pub query: &'a str,
    /// Only those a coordinator lists: this one. `None` is any.
    pub coordinator: Option<&'a str>,
    /// Only the people the account knows, whether or not a coordinator
    /// lists them.
    pub known_only: bool,
}

/// The people a list shows, those who can be messaged first, newest
/// package first; then the ones being asked about; then the ones who
/// cannot, by name. People in `leave_out` (lowercase hex) are not shown.
///
/// Without the Known filter, only the people a coordinator lists show,
/// and with a search, the known people it picks out by name and anyone
/// typed in by key, so that someone searched for is shown as being asked
/// about or out of reach rather than missing.
pub fn view<'a>(
    people: &'a [DirectoryPerson],
    options: ViewOptions<'_>,
    leave_out: &HashSet<String>,
) -> Vec<&'a DirectoryPerson> {
    let mut shown: Vec<&DirectoryPerson> = people
        .iter()
        .filter(|p| {
            let id = p.contact.id.to_ascii_lowercase();
            !leave_out.contains(&p.contact.id) && !leave_out.contains(&id)
        })
        .filter(|p| p.matches(options.query))
        .filter(|p| {
            if options.known_only {
                // A key pasted in is shown whoever it is.
                p.known || (p.pasted && p.searched_for(options.query))
            } else {
                p.listed_on(options.coordinator) || p.searched_for(options.query)
            }
        })
        .collect();
    let rank = |p: &DirectoryPerson| match p.state(options.coordinator) {
        RowState::Ready(_) => 0,
        RowState::Checking => 1,
        RowState::Unanswered => 2,
        RowState::Unreachable => 3,
    };
    shown.sort_by(|a, b| {
        rank(a).cmp(&rank(b)).then_with(|| {
            if rank(a) == 0 {
                b.at.cmp(&a.at)
            } else {
                a.contact
                    .name
                    .to_lowercase()
                    .cmp(&b.contact.name.to_lowercase())
            }
        })
    });
    // Strictly one row per person by public key, keeping the highest-ranked
    // (and newest for ready rows) entry.
    let mut seen = HashSet::new();
    let mut deduped: Vec<&DirectoryPerson> = Vec::with_capacity(shown.len());
    for p in shown {
        let key = p.contact.id.to_ascii_lowercase();
        if seen.insert(key) {
            deduped.push(p);
        }
    }
    deduped
}

/// The people in what `view` would show who have not been asked about.
pub fn to_check(
    people: &[DirectoryPerson],
    options: ViewOptions<'_>,
    leave_out: &HashSet<String>,
) -> Vec<String> {
    let mut seen = HashSet::new();
    view(people, options, leave_out)
        .into_iter()
        .filter(|p| p.reach == Reach::Unchecked)
        .map(|p| p.contact.id.clone())
        .filter(|id| seen.insert(id.to_ascii_lowercase()))
        .collect()
}

/// The people who can be messaged, as looks at the account's coordinators
/// found them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Directory {
    /// The request this answers.
    pub request: u64,
    pub people: Vec<DirectoryPerson>,
    /// What the account calls each coordinator that could not be asked.
    pub failed: Vec<String>,
    /// Every coordinator that lists anyone, with what the account calls
    /// it, in the order the account keeps them.
    pub coordinators: Vec<(String, String)>,
    /// Profiles of people listed are still being looked for.
    pub naming: bool,
    /// The people being asked about: they are not asked about again.
    pub asked: HashSet<String>,
}

/// What a look at the coordinators found, for [`Directory::apply`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DirectoryUpdate {
    /// The newest key packages on each coordinator, and the people the
    /// account knows. Starts the directory for `request` over.
    Listed(Directory),
    /// The people in `asked`, as the coordinators list them: `found` are
    /// the ones they list. The rest have no key package there, as far as
    /// the coordinators that answered say: `failed` did not.
    Checked {
        request: u64,
        asked: Vec<String>,
        found: Vec<DirectoryPerson>,
        failed: Vec<String>,
    },
    /// Names and pictures for people listed, by `id`.
    Named {
        request: u64,
        contacts: Vec<Contact>,
        /// Whether more of the listing's names are still being looked for;
        /// `None` from a check, which says nothing of those.
        naming: Option<bool>,
    },
}

impl DirectoryUpdate {
    pub fn request(&self) -> u64 {
        match self {
            Self::Listed(d) => d.request,
            Self::Checked { request, .. } | Self::Named { request, .. } => *request,
        }
    }
}

impl Directory {
    /// Takes in a later update to the same request.
    pub fn apply(&mut self, update: DirectoryUpdate) {
        match update {
            DirectoryUpdate::Listed(fresh) => *self = fresh,
            DirectoryUpdate::Checked {
                asked,
                found,
                failed,
                ..
            } => {
                for person in found {
                    match self
                        .people
                        .iter_mut()
                        .find(|p| p.contact.id.eq_ignore_ascii_case(&person.contact.id))
                    {
                        Some(row) => {
                            let known = row.known;
                            let (contact, named) = if row.named {
                                (row.contact.clone(), true)
                            } else {
                                (person.contact.clone(), person.named)
                            };
                            *row = DirectoryPerson {
                                contact,
                                named,
                                known: known || person.known,
                                pasted: row.pasted,
                                ..person
                            };
                        }
                        None => self.people.push(person),
                    }
                }
                // Someone a coordinator that failed might list is not out of
                // reach: they are asked about again on the next look.
                let reach = if failed.is_empty() {
                    Reach::Unlisted
                } else {
                    Reach::Unanswered
                };
                for pk in asked {
                    self.asked.insert(pk.to_ascii_lowercase());
                    if let Some(row) = self.people.iter_mut().find(|p| {
                        p.contact.id.eq_ignore_ascii_case(&pk) && p.reach == Reach::Unchecked
                    }) {
                        row.reach = reach;
                    }
                }
                for label in failed {
                    if !self.failed.contains(&label) {
                        self.failed.push(label);
                    }
                }
            }
            DirectoryUpdate::Named {
                contacts, naming, ..
            } => {
                for contact in contacts {
                    if let Some(row) = self
                        .people
                        .iter_mut()
                        .find(|p| p.contact.id.eq_ignore_ascii_case(&contact.id))
                    {
                        row.contact = contact;
                        row.named = true;
                    }
                }
                if let Some(naming) = naming {
                    self.naming = naming;
                }
            }
        }
    }

    /// Adds someone typed in by key who is not in the directory, to be
    /// asked about. `contact.id` is their lowercase hex key.
    pub fn add_unchecked(&mut self, contact: Contact, named: bool, known: bool) {
        if let Some(row) = self
            .people
            .iter_mut()
            .find(|p| p.contact.id.eq_ignore_ascii_case(&contact.id))
        {
            row.pasted = true;
            // A look that knows them better — a name where the row held
            // the key's short form — fills the row in.
            if named && !row.named {
                row.contact = contact;
                row.named = true;
            }
            return;
        }
        self.people.push(DirectoryPerson {
            contact,
            named,
            coordinator: String::new(),
            coordinator_label: String::new(),
            coordinators: Vec::new(),
            packages: 0,
            last_resort_only: false,
            at: 0,
            known,
            pasted: true,
            reach: Reach::Unchecked,
        });
    }

    /// Notes that `people` are being asked about, leaving out the ones
    /// already asked: what is left is what to ask.
    pub fn begin_check(&mut self, people: Vec<String>) -> Vec<String> {
        people
            .into_iter()
            .filter(|pk| self.asked.insert(pk.to_ascii_lowercase()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(
        name: &str,
        hex: &str,
        coordinators: &[&str],
        at: i64,
        known: bool,
    ) -> DirectoryPerson {
        DirectoryPerson {
            contact: Contact {
                id: hex.into(),
                name: name.into(),
                avatar: None,
                detail: format!("npub1{name}").to_lowercase(),
                discord: false,
            },
            named: true,
            coordinator: coordinators.first().copied().unwrap_or_default().into(),
            coordinator_label: String::new(),
            coordinators: coordinators.iter().map(|c| (*c).into()).collect(),
            packages: coordinators.len(),
            last_resort_only: true,
            at,
            known,
            pasted: false,
            reach: if coordinators.is_empty() {
                Reach::Unchecked
            } else {
                Reach::Listed
            },
        }
    }

    fn names(shown: Vec<&DirectoryPerson>) -> Vec<&str> {
        shown.into_iter().map(|p| p.contact.name.as_str()).collect()
    }

    fn people() -> Vec<DirectoryPerson> {
        vec![
            person("Alice Liddell", "ab12cd", &["c1"], 10, false),
            person("Bob", "ef34ab", &["c2"], 30, true),
            person("Carol", "cc0001", &["c1", "c2"], 20, false),
            // Known, not listed on the first page: not asked about yet.
            person("Dave", "dd0001", &[], 0, true),
        ]
    }

    #[test]
    fn known_contacts_show_a_key_pasted_in_too() {
        let mut all = people();
        all.push(DirectoryPerson {
            pasted: true,
            ..person("Erin", "ee0001", &["c1"], 5, false)
        });
        let none = HashSet::new();
        let known = |query| ViewOptions {
            query,
            known_only: true,
            ..Default::default()
        };
        assert_eq!(names(view(&all, known(""), &none)), ["Bob", "Dave"]);
        assert_eq!(names(view(&all, known("ee0001"), &none)), ["Erin"]);
    }

    #[test]
    fn finds_by_name_npub_or_key_ignoring_case() {
        let p = &people()[0];
        assert!(p.matches(""));
        assert!(p.matches("  "));
        assert!(p.matches("LIDDELL al"));
        assert!(p.matches("npub1alice"));
        assert!(p.matches("nostr:npub1alice"));
        assert!(p.matches("AB12"));
        assert!(!p.matches("alice bob"));
    }

    #[test]
    fn everyone_listed_newest_first_and_known_only_when_searched() {
        let all = people();
        let none = HashSet::new();
        let search = |query| ViewOptions {
            query,
            ..Default::default()
        };
        let shown = view(&all, ViewOptions::default(), &none);
        assert_eq!(names(shown), ["Bob", "Carol", "Alice Liddell"]);
        // Two letters of Dave's name find him, known but not asked about,
        // after those who can be messaged; he is the one to ask about.
        assert_eq!(names(view(&all, search("da"), &none)), ["Dave"]);
        assert_eq!(names(view(&all, search("l da"), &none)), Vec::<&str>::new());
        assert_eq!(to_check(&all, search("DA"), &none), ["dd0001"]);
    }

    #[test]
    fn a_search_names_no_one_it_matches_only_by_key() {
        let all = people();
        let none = HashSet::new();
        let search = |query| ViewOptions {
            query,
            ..Default::default()
        };
        // One letter, in Dave's name and in many keys: nobody is asked about.
        assert_eq!(names(view(&all, search("d"), &none)), ["Alice Liddell"]);
        assert!(to_check(&all, search("d"), &none).is_empty());
        // Part of Dave's key is not his name.
        assert!(to_check(&all, search("dd00"), &none).is_empty());
        // Someone known without a profile name is found only by key.
        let mut unnamed = all.clone();
        unnamed[3].named = false;
        unnamed[3].contact.name = "npub1dave…".into();
        assert!(to_check(&unnamed, search("npub1da"), &none).is_empty());
        // Under the Known filter, everyone known is asked about.
        let known = ViewOptions {
            known_only: true,
            query: "",
            coordinator: None,
        };
        assert_eq!(to_check(&unnamed, known, &none), ["dd0001"]);
        // Someone typed in by key is asked about while the search is them.
        let mut dir = Directory {
            people: all,
            ..Directory::default()
        };
        let typed = Contact {
            id: "ee0001".into(),
            name: "npub1ee…".into(),
            avatar: None,
            detail: "npub1ee".into(),
            discord: false,
        };
        dir.add_unchecked(typed, false, false);
        assert_eq!(to_check(&dir.people, search("npub1ee"), &none), ["ee0001"]);
        assert!(
            view(&dir.people, ViewOptions::default(), &none)
                .iter()
                .all(|p| p.contact.id != "ee0001")
        );
    }

    #[test]
    fn a_coordinator_and_the_known_filter_narrow_it() {
        let all = people();
        let none = HashSet::new();
        let on_c1 = ViewOptions {
            coordinator: Some("C1"),
            ..Default::default()
        };
        assert_eq!(names(view(&all, on_c1, &none)), ["Carol", "Alice Liddell"]);
        assert_eq!(
            view(&all, on_c1, &none)[0].state(Some("C1")),
            RowState::Ready("c1".into())
        );

        let known = ViewOptions {
            known_only: true,
            ..Default::default()
        };
        assert_eq!(names(view(&all, known, &none)), ["Bob", "Dave"]);
        assert_eq!(to_check(&all, known, &none), ["dd0001"]);
        // Known, on a coordinator Bob is not on: he can't be invited there.
        let known_on_c1 = ViewOptions {
            known_only: true,
            coordinator: Some("c1"),
            ..Default::default()
        };
        let shown = view(&all, known_on_c1, &none);
        assert_eq!(names(shown.clone()), ["Dave", "Bob"]);
        assert_eq!(shown[0].state(Some("c1")), RowState::Checking);
        assert_eq!(shown[1].state(Some("c1")), RowState::Unreachable);

        let leave_out: HashSet<String> = ["ef34ab".to_string()].into();
        assert_eq!(names(view(&all, known, &leave_out)), ["Dave"]);
    }

    #[test]
    fn checks_and_names_land_on_the_rows() {
        let mut dir = Directory {
            request: 7,
            people: people(),
            ..Directory::default()
        };
        assert_eq!(
            dir.begin_check(vec!["dd0001".into(), "ee0001".into()]),
            ["dd0001", "ee0001"]
        );
        assert!(dir.begin_check(vec!["dd0001".into()]).is_empty());

        // Someone typed in by key.
        let typed = Contact {
            id: "ee0001".into(),
            name: "npub1ee…".into(),
            avatar: None,
            detail: "npub1ee".into(),
            discord: false,
        };
        dir.add_unchecked(typed, false, false);
        let mut found = person("Dave (listed)", "dd0001", &["c2"], 40, false);
        found.named = false;
        dir.apply(DirectoryUpdate::Checked {
            request: 7,
            asked: vec!["dd0001".into(), "ee0001".into()],
            found: vec![found],
            failed: vec!["Two".into()],
        });
        let dave = dir
            .people
            .iter()
            .find(|p| p.contact.id == "dd0001")
            .unwrap();
        // Still known, still called by the name the profile gave.
        assert!(dave.known && dave.named);
        assert_eq!(dave.contact.name, "Dave");
        assert_eq!(dave.reach, Reach::Listed);
        assert_eq!(dave.coordinators, ["c2"]);
        let typed = dir
            .people
            .iter()
            .find(|p| p.contact.id == "ee0001")
            .unwrap();
        // Coordinator "Two" didn't answer: they may be on it.
        assert_eq!(typed.reach, Reach::Unanswered);
        assert_eq!(typed.state(None), RowState::Unanswered);
        // With every coordinator answering, someone none lists is out of
        // reach.
        let mut answered = Directory::default();
        answered.add_unchecked(typed.contact.clone(), false, false);
        answered.apply(DirectoryUpdate::Checked {
            request: 0,
            asked: vec!["ee0001".into()],
            found: Vec::new(),
            failed: Vec::new(),
        });
        assert_eq!(answered.people[0].state(None), RowState::Unreachable);
        assert_eq!(dir.failed, ["Two"]);

        dir.naming = true;
        let named = Contact {
            id: "ee0001".into(),
            name: "Erin".into(),
            avatar: Some("https://example.com/e.png".into()),
            detail: "npub1ee".into(),
            discord: false,
        };
        dir.apply(DirectoryUpdate::Named {
            request: 7,
            contacts: vec![named],
            naming: Some(false),
        });
        let erin = dir
            .people
            .iter()
            .find(|p| p.contact.id == "ee0001")
            .unwrap();
        assert!(erin.named);
        assert_eq!(erin.contact.name, "Erin");
        assert!(!dir.naming);
    }

    #[test]
    fn deduplicates_multiple_rows_for_same_person() {
        let mut p1 = person("Alice Liddell", "ab12cd", &["c1"], 10, false);
        let mut p2 = person("Alice (other package)", "AB12CD", &["c2"], 20, false);
        p1.at = 10;
        p2.at = 30; // newer package
        let all = vec![p1, p2];
        let shown = view(&all, ViewOptions::default(), &HashSet::new());
        assert_eq!(shown.len(), 1, "strictly 1 row per person");
        assert_eq!(shown[0].at, 30, "keeps newer/higher-ranked package");
    }
}
