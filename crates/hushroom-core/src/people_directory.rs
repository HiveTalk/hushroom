//! The people a conversation can start with because they have published a
//! key package on one of the account's coordinators, and finding someone
//! among them.

use crate::chat::Contact;

/// Someone with a key package on one or more of the account's Cordn
/// coordinators.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirectoryPerson {
    /// `id` is their public key as lowercase hex, `detail` their npub,
    /// and the name and picture are their profile's, as far as it is
    /// known.
    pub contact: Contact,
    /// The coordinator to start a conversation with them on.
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
}

/// The people `query` finds, in the order given.
pub fn filter<'a>(
    people: &'a [DirectoryPerson],
    query: &'a str,
) -> impl Iterator<Item = &'a DirectoryPerson> + 'a {
    people.iter().filter(move |p| p.matches(query))
}

/// The people who can be messaged, as one look at the account's
/// coordinators found them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Directory {
    /// The request this answers.
    pub request: u64,
    /// Newest key package first.
    pub people: Vec<DirectoryPerson>,
    /// What the account calls each coordinator that could not be asked.
    pub failed: Vec<String>,
    /// Profiles of people listed are still being looked for, so names and
    /// pictures may follow in a later answer to the same request.
    pub naming: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(name: &str, hex: &str, npub: &str) -> DirectoryPerson {
        DirectoryPerson {
            contact: Contact {
                id: hex.into(),
                name: name.into(),
                avatar: None,
                detail: npub.into(),
                discord: false,
            },
            coordinator: "c1".into(),
            coordinator_label: "One".into(),
            coordinators: vec!["c1".into()],
            packages: 1,
            last_resort_only: true,
        }
    }

    fn found<'a>(people: &'a [DirectoryPerson], query: &'a str) -> Vec<&'a str> {
        filter(people, query)
            .map(|p| p.contact.name.as_str())
            .collect()
    }

    #[test]
    fn finds_by_name_npub_or_key_ignoring_case() {
        let people = [
            person("Alice Liddell", "ab12cd", "npub1alice"),
            person("Bob", "ef34ab", "npub1bobby"),
        ];
        assert_eq!(found(&people, ""), ["Alice Liddell", "Bob"]);
        assert_eq!(found(&people, "  "), ["Alice Liddell", "Bob"]);
        assert_eq!(found(&people, "alice"), ["Alice Liddell"]);
        assert_eq!(found(&people, "LIDDELL al"), ["Alice Liddell"]);
        assert_eq!(found(&people, "npub1bob"), ["Bob"]);
        assert_eq!(found(&people, "nostr:npub1bob"), ["Bob"]);
        assert_eq!(found(&people, "EF34"), ["Bob"]);
        assert_eq!(found(&people, "ab"), ["Alice Liddell", "Bob"]);
        assert!(found(&people, "carol").is_empty());
        assert!(found(&people, "alice bob").is_empty());
    }
}
