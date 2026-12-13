//! Answering [`CordnCommand::KeyPackageDirectory`]: who can be messaged,
//! with the names and pictures their profiles give them.

use super::*;
use crate::people_directory::{Directory, DirectoryPerson};
use hushroom_cordn::runtime::KeyPackageDirectory;

/// How many of the people listed have their profiles looked for, newest
/// first: about as many as the dialog shows before a filter narrows it.
const NAMED_AT_MOST: usize = 100;

impl Cordn {
    /// Asks the coordinators, off this task, and answers with
    /// [`Event::KeyPackageDirectory`]; then again once the profiles of the
    /// first people listed that had none here have been looked for.
    pub(super) fn on_key_package_directory(
        &mut self,
        request: u64,
        events: &UnboundedSender<Event>,
    ) {
        let rt = self.runtime.clone();
        let ev = events.clone();
        self.tasks.spawn(async move {
            let found = rt.key_package_directory().await;
            let labels: HashMap<String, String> = rt
                .store_coordinators()
                .unwrap_or_default()
                .into_iter()
                .map(|c| {
                    let label = c.label.trim().to_owned();
                    let label = if label.is_empty() {
                        short_npub(&encode_npub(&c.pubkey).unwrap_or_else(|| c.pubkey.clone()))
                    } else {
                        label
                    };
                    (c.pubkey.to_ascii_lowercase(), label)
                })
                .collect();
            let profiles = rt.store_profiles().unwrap_or_default();
            let unnamed: Vec<String> = found
                .people
                .iter()
                .take(NAMED_AT_MOST)
                .filter(|p| !profiles.contains_key(&p.pubkey))
                .map(|p| p.pubkey.clone())
                .collect();
            let naming = !unnamed.is_empty();
            let _ = ev.send(Event::KeyPackageDirectory(directory_of(
                request, &found, &profiles, &labels, naming,
            )));
            if !naming {
                return;
            }
            let _ = rt.fetch_profiles(&unnamed).await;
            let profiles = rt.store_profiles().unwrap_or_default();
            let _ = ev.send(Event::KeyPackageDirectory(directory_of(
                request, &found, &profiles, &labels, false,
            )));
        });
    }
}

/// The directory as the dialog shows it: each person by their profile.
fn directory_of(
    request: u64,
    found: &KeyPackageDirectory,
    profiles: &HashMap<String, ProfileRecord>,
    labels: &HashMap<String, String>,
    naming: bool,
) -> Directory {
    let label = |pk: &str| {
        labels
            .get(&pk.to_ascii_lowercase())
            .cloned()
            .unwrap_or_else(|| short_npub(&encode_npub(pk).unwrap_or_else(|| pk.to_owned())))
    };
    Directory {
        request,
        people: found
            .people
            .iter()
            .map(|p| DirectoryPerson {
                contact: Contact {
                    id: p.pubkey.clone(),
                    name: display_author(&p.pubkey, profiles),
                    avatar: profiles
                        .get(&p.pubkey)
                        .and_then(|r| r.details.picture.clone())
                        .filter(|s| !s.is_empty()),
                    detail: encode_npub(&p.pubkey).unwrap_or_else(|| p.pubkey.clone()),
                    discord: false,
                },
                coordinator: p.coordinator.clone(),
                coordinator_label: label(&p.coordinator),
                coordinators: p.coordinators.clone(),
                packages: p.packages,
                last_resort_only: p.last_resort_only,
            })
            .collect(),
        failed: found.failed.iter().map(|(pk, _)| label(pk)).collect(),
        naming,
    }
}
