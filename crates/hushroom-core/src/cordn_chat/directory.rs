//! Answering [`CordnCommand::KeyPackageDirectory`] and
//! [`CordnCommand::CheckReachable`]: who can be messaged, with the names
//! and pictures their profiles give them.
//!
//! Profiles looked up for the directory are shown and not kept: people the
//! account has no conversation with stay out of its store.

use super::*;
use crate::people_directory::{Directory, DirectoryPerson, DirectoryUpdate, Reach};
use hushroom_cordn::runtime::{KeyPackageDirectory, ListedPerson};

/// How many profiles one lookup asks the relays for.
const NAMED_AT_ONCE: usize = 200;

impl Cordn {
    /// Asks the coordinators, off this task, and answers with
    /// [`DirectoryUpdate::Listed`]; then with the names of the people
    /// listed who had no profile here, as they are found.
    pub(super) fn on_key_package_directory(
        &mut self,
        request: u64,
        events: &UnboundedSender<Event>,
    ) {
        let rt = self.runtime.clone();
        let ev = events.clone();
        self.tasks.spawn(async move {
            let found = rt.key_package_directory().await;
            let known = rt.known_people().unwrap_or_default();
            let profiles = rt.store_profiles().unwrap_or_default();
            let labels = coordinator_labels(&rt);
            let mut people: Vec<DirectoryPerson> = found
                .people
                .iter()
                .map(|p| listed_person(p, known.contains(&p.pubkey), &profiles, &labels))
                .collect();
            let listed: HashSet<String> = found.people.iter().map(|p| p.pubkey.clone()).collect();
            people.extend(known.iter().filter(|pk| !listed.contains(*pk)).map(|pk| {
                let (contact, named) = contact_of(pk, &profiles);
                DirectoryPerson {
                    contact,
                    named,
                    coordinator: String::new(),
                    coordinator_label: String::new(),
                    coordinators: Vec::new(),
                    packages: 0,
                    last_resort_only: false,
                    at: 0,
                    known: true,
                    pasted: false,
                    reach: Reach::Unchecked,
                }
            }));
            let unnamed: Vec<String> = people
                .iter()
                .filter(|p| !p.named && p.reach == Reach::Listed)
                .map(|p| p.contact.id.clone())
                .collect();
            let coordinators = rt
                .store_coordinators()
                .unwrap_or_default()
                .into_iter()
                .map(|c| c.pubkey.to_ascii_lowercase())
                .filter(|c| found.people.iter().any(|p| p.coordinators.contains(c)))
                .map(|c| {
                    let label = label_of(&c, &labels);
                    (c, label)
                })
                .collect();
            let _ = ev.send(Event::KeyPackageDirectory(DirectoryUpdate::Listed(
                Directory {
                    request,
                    people,
                    failed: failed_labels(&found, &labels),
                    coordinators,
                    naming: !unnamed.is_empty(),
                    asked: HashSet::new(),
                },
            )));
            let parts: Vec<&[String]> = unnamed.chunks(NAMED_AT_ONCE).collect();
            for (i, part) in parts.iter().enumerate() {
                let contacts = named_contacts(&rt.look_up_profiles(part).await);
                let _ = ev.send(Event::KeyPackageDirectory(DirectoryUpdate::Named {
                    request,
                    contacts,
                    naming: Some(i + 1 < parts.len()),
                }));
            }
        });
    }

    /// Asks the coordinators about `people`, off this task, and answers
    /// with [`DirectoryUpdate::Checked`]; then with the names of those
    /// asked about who had no profile here.
    pub(super) fn on_check_reachable(
        &mut self,
        request: u64,
        people: Vec<String>,
        events: &UnboundedSender<Event>,
    ) {
        let rt = self.runtime.clone();
        let ev = events.clone();
        self.tasks.spawn(async move {
            let asked: Vec<String> = people.iter().map(|p| p.to_ascii_lowercase()).collect();
            let found = rt.reachable(&asked).await;
            let known = rt.known_people().unwrap_or_default();
            let profiles = rt.store_profiles().unwrap_or_default();
            let labels = coordinator_labels(&rt);
            let rows: Vec<DirectoryPerson> = found
                .people
                .iter()
                .map(|p| listed_person(p, known.contains(&p.pubkey), &profiles, &labels))
                .collect();
            let _ = ev.send(Event::KeyPackageDirectory(DirectoryUpdate::Checked {
                request,
                failed: failed_labels(&found, &labels),
                asked: asked.clone(),
                found: rows,
            }));
            let unnamed: Vec<String> = asked
                .into_iter()
                .filter(|pk| !profiles.contains_key(pk))
                .collect();
            for part in unnamed.chunks(NAMED_AT_ONCE) {
                let contacts = named_contacts(&rt.look_up_profiles(part).await);
                if !contacts.is_empty() {
                    let _ = ev.send(Event::KeyPackageDirectory(DirectoryUpdate::Named {
                        request,
                        contacts,
                        naming: None,
                    }));
                }
            }
        });
    }
}

/// What the account calls each of its coordinators, by lowercase hex.
fn coordinator_labels(rt: &AccountRuntime) -> HashMap<String, String> {
    rt.store_coordinators()
        .unwrap_or_default()
        .into_iter()
        .filter(|c| !c.label.trim().is_empty())
        .map(|c| (c.pubkey.to_ascii_lowercase(), c.label.trim().to_owned()))
        .collect()
}

fn label_of(pk: &str, labels: &HashMap<String, String>) -> String {
    labels
        .get(&pk.to_ascii_lowercase())
        .cloned()
        .unwrap_or_else(|| short_npub(&encode_npub(pk).unwrap_or_else(|| pk.to_owned())))
}

fn failed_labels(found: &KeyPackageDirectory, labels: &HashMap<String, String>) -> Vec<String> {
    found
        .failed
        .iter()
        .map(|(pk, _)| label_of(pk, labels))
        .collect()
}

/// Someone by the profile kept here, or by a short npub without one; and
/// whether the profile gave the name.
fn contact_of(pk: &str, profiles: &HashMap<String, ProfileRecord>) -> (Contact, bool) {
    let details = profiles.get(pk).map(|r| &r.details);
    let named = details.is_some_and(|d| {
        d.display_name.as_deref().is_some_and(|n| !n.is_empty())
            || d.name.as_deref().is_some_and(|n| !n.is_empty())
    });
    (
        Contact {
            id: pk.to_owned(),
            name: display_author(pk, profiles),
            avatar: details
                .and_then(|d| d.picture.clone())
                .filter(|s| !s.is_empty()),
            detail: encode_npub(pk).unwrap_or_else(|| pk.to_owned()),
            discord: false,
        },
        named,
    )
}

fn listed_person(
    p: &ListedPerson,
    known: bool,
    profiles: &HashMap<String, ProfileRecord>,
    labels: &HashMap<String, String>,
) -> DirectoryPerson {
    let (contact, named) = contact_of(&p.pubkey, profiles);
    DirectoryPerson {
        contact,
        named,
        coordinator: p.coordinator.clone(),
        coordinator_label: label_of(&p.coordinator, labels),
        coordinators: p.coordinators.clone(),
        packages: p.packages,
        last_resort_only: p.last_resort_only,
        at: p.at,
        known,
        pasted: false,
        reach: Reach::Listed,
    }
}

/// The people looked up who have a name, as rows show them.
fn named_contacts(found: &HashMap<String, ProfileDetails>) -> Vec<Contact> {
    found
        .iter()
        .filter_map(|(pk, d)| {
            let name = d
                .display_name
                .clone()
                .filter(|n| !n.trim().is_empty())
                .or_else(|| d.name.clone().filter(|n| !n.trim().is_empty()))?;
            Some(Contact {
                id: pk.clone(),
                name,
                avatar: d.picture.clone().filter(|s| !s.is_empty()),
                detail: encode_npub(pk).unwrap_or_else(|| pk.clone()),
                discord: false,
            })
        })
        .collect()
}
