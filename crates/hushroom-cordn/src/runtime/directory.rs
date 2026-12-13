//! Who can be messaged: the people with a key package on one of the
//! account's coordinators.
//!
//! Every coordinator is asked on its own for one page of the newest key
//! packages it lists. One that fails or is slow adds nobody and holds up
//! none of the others, and the people are what the answers have between
//! them.

use super::*;
use std::time::Duration;

/// How many key packages each coordinator is asked for. This is a look at
/// who is there, not a roster of everyone: a person who is not among them
/// can still be messaged by their npub.
pub const DIRECTORY_PAGE: usize = 100;

/// How long a coordinator has to answer before it is left out.
pub const DIRECTORY_WAIT: Duration = Duration::from_secs(15);

/// Someone with a key package on one or more of the account's
/// coordinators.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListedPerson {
    /// Their public key, as lowercase hex.
    pub pubkey: String,
    /// The coordinator to start a conversation with them on: where they
    /// have a package that is not last-resort if they have one, which
    /// spares the one that is, and else where their newest package is.
    pub coordinator: String,
    /// Every coordinator that lists a package of theirs, newest first.
    pub coordinators: Vec<String>,
    /// How many packages of theirs are listed, the same package listed by
    /// two coordinators counted once.
    pub packages: usize,
    /// Every package of theirs that is listed is last-resort.
    pub last_resort_only: bool,
    /// When their newest package was published, in milliseconds.
    pub at: i64,
}

/// What the account's coordinators list, merged by person.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeyPackageDirectory {
    /// Newest first: the person who published most recently leads.
    pub people: Vec<ListedPerson>,
    /// The coordinators that could not be asked, with why.
    pub failed: Vec<(String, String)>,
}

/// Merges what each coordinator listed into one row a person, leaving out
/// `own_pubkey`. Pure, so the order is the same for the same answers:
/// newest package first, then by public key.
pub fn merge_directory(
    own_pubkey: &str,
    listed: Vec<(String, Vec<KeyPackageMeta>)>,
) -> Vec<ListedPerson> {
    let own = own_pubkey.to_ascii_lowercase();
    let mut all: Vec<(String, KeyPackageMeta)> = listed
        .into_iter()
        .flat_map(|(coordinator, packages)| {
            let coordinator = coordinator.to_ascii_lowercase();
            packages.into_iter().map(move |k| (coordinator.clone(), k))
        })
        .filter(|(_, k)| !k.pk.eq_ignore_ascii_case(&own))
        .collect();
    all.sort_by(|(ca, a), (cb, b)| {
        b.at.cmp(&a.at)
            .then_with(|| a.pk.to_ascii_lowercase().cmp(&b.pk.to_ascii_lowercase()))
            .then_with(|| ca.cmp(cb))
    });

    struct Row {
        person: ListedPerson,
        /// Whether the representative package is last-resort.
        representative_last_resort: bool,
        refs: HashSet<String>,
    }
    let mut rows: Vec<Row> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for (coordinator, k) in all {
        let pubkey = k.pk.to_ascii_lowercase();
        let ix = *index.entry(pubkey.clone()).or_insert_with(|| {
            rows.push(Row {
                person: ListedPerson {
                    pubkey,
                    coordinator: coordinator.clone(),
                    coordinators: Vec::new(),
                    packages: 0,
                    last_resort_only: true,
                    at: k.at,
                },
                representative_last_resort: k.last_resort,
                refs: HashSet::new(),
            });
            rows.len() - 1
        });
        let row = &mut rows[ix];
        // Packages come newest first, so the first one that is not
        // last-resort is the newest such and takes over from a last-resort
        // one; nothing later takes over from it.
        if row.representative_last_resort && !k.last_resort {
            row.person.coordinator = coordinator.clone();
            row.representative_last_resort = false;
        }
        if !row.person.coordinators.contains(&coordinator) {
            row.person.coordinators.push(coordinator);
        }
        if row.refs.insert(k.kp_ref) {
            row.person.packages += 1;
        }
        row.person.last_resort_only &= k.last_resort;
    }
    rows.into_iter().map(|r| r.person).collect()
}

impl AccountRuntime {
    /// [`Self::key_package_directory_within`], giving each coordinator
    /// [`DIRECTORY_WAIT`].
    pub async fn key_package_directory(&self) -> KeyPackageDirectory {
        self.key_package_directory_within(DIRECTORY_WAIT).await
    }

    /// The people with a key package on the account's coordinators, the
    /// account itself left out. Every coordinator is asked at once for one
    /// page, and one that has not answered within `wait` is left out.
    pub async fn key_package_directory_within(&self, wait: Duration) -> KeyPackageDirectory {
        let coords = self.store_coordinators().unwrap_or_default();
        let answers = futures_util::future::join_all(coords.into_iter().map(|c| async move {
            let read = async {
                let api = self.session(&c.pubkey).await?;
                api.kp_list_page(DIRECTORY_PAGE)
                    .await
                    .map_err(|e| RuntimeError::Coordinator(e.to_string()))
            };
            let answer = match tokio::time::timeout(wait, read).await {
                Ok(answer) => answer.map_err(|e| e.to_string()),
                Err(_) => Err("it didn't answer in time".to_string()),
            };
            (c.pubkey, answer)
        }))
        .await;
        let mut listed = Vec::new();
        let mut failed = Vec::new();
        for (coordinator, answer) in answers {
            match answer {
                Ok(packages) => listed.push((coordinator, packages)),
                Err(why) => failed.push((coordinator, why)),
            }
        }
        KeyPackageDirectory {
            people: merge_directory(self.signer.pubkey_hex(), listed),
            failed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kp(pk: &str, kp_ref: &str, last_resort: bool, at: i64) -> KeyPackageMeta {
        KeyPackageMeta {
            pk: pk.into(),
            kp_ref: kp_ref.into(),
            last_resort,
            at,
        }
    }

    #[test]
    fn one_row_a_person_newest_first_and_never_the_account() {
        let people = merge_directory(
            "AA",
            vec![
                (
                    "c1".into(),
                    vec![
                        kp("aa", "own", true, 50),
                        kp("bb", "b1", true, 10),
                        kp("cc", "c1", false, 30),
                    ],
                ),
                (
                    "C2".into(),
                    vec![kp("BB", "b2", false, 20), kp("dd", "d1", true, 40)],
                ),
            ],
        );
        let order: Vec<&str> = people.iter().map(|p| p.pubkey.as_str()).collect();
        assert_eq!(order, ["dd", "cc", "bb"]);
        let bb = &people[2];
        assert_eq!(bb.at, 20);
        assert_eq!(bb.packages, 2);
        assert_eq!(bb.coordinators, ["c2", "c1"]);
        assert!(!bb.last_resort_only);
        let dd = &people[0];
        assert!(dd.last_resort_only);
        assert_eq!(dd.coordinator, "c2");
    }

    #[test]
    fn a_package_that_is_not_last_resort_picks_the_coordinator() {
        // The newest package is the last-resort one on c1, but c2 has one
        // that is not: a DM starts there, and spares the last-resort one.
        let people = merge_directory(
            "own",
            vec![
                ("c1".into(), vec![kp("bb", "lr", true, 90)]),
                ("c2".into(), vec![kp("bb", "n1", false, 10)]),
                ("c3".into(), vec![kp("bb", "n0", false, 5)]),
            ],
        );
        assert_eq!(people.len(), 1);
        assert_eq!(people[0].coordinator, "c2");
        assert_eq!(people[0].coordinators, ["c1", "c2", "c3"]);
        assert_eq!(people[0].at, 90);
    }

    #[test]
    fn the_same_package_on_two_coordinators_counts_once() {
        let people = merge_directory(
            "own",
            vec![
                ("c1".into(), vec![kp("bb", "same", true, 7)]),
                ("c2".into(), vec![kp("bb", "same", true, 7)]),
            ],
        );
        assert_eq!(people.len(), 1);
        assert_eq!(people[0].packages, 1);
        assert_eq!(people[0].coordinators, ["c1", "c2"]);
        assert_eq!(people[0].coordinator, "c1");
    }

    #[test]
    fn nothing_listed_is_nobody() {
        assert!(merge_directory("own", Vec::new()).is_empty());
        assert!(merge_directory("own", vec![("c1".into(), Vec::new())]).is_empty());
        assert!(
            merge_directory("own", vec![("c1".into(), vec![kp("OWN", "x", true, 1)])]).is_empty()
        );
    }
}
