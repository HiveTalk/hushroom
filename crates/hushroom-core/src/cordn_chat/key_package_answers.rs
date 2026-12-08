//! What each coordinator was last found to hold of the account's key
//! packages, kept in the order the readings began and not the order they
//! ended in.
//!
//! A reading looks at what this device holds and then asks the
//! coordinator, off the actor, and two can be under way at once: the one
//! sign-in makes and the one that follows a package being made, say. The
//! one that began first can end last. Kept as they came, its answer then
//! replaced the newer one, and the settings page showed a package made a
//! moment before as missing until something read the list again.

use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use hushroom_cordn::runtime::CoordinatorKeyPackages;

/// Numbers the readings as they begin. Cloned into the tasks that read.
#[derive(Clone, Default)]
pub struct Readings(Arc<AtomicU64>);

impl Readings {
    /// The number of a reading that begins now: taken before it looks at
    /// anything, so that a later number never stands for an earlier look.
    pub fn begin(&self) -> u64 {
        self.0.fetch_add(1, Ordering::Relaxed) + 1
    }
}

/// The answers held, each with the number of the reading it came from.
#[derive(Default)]
pub struct Answers {
    held: HashMap<String, (u64, CoordinatorKeyPackages)>,
}

impl Answers {
    /// Keeps the answer of the reading numbered `reading`, unless one from
    /// a reading that began after it is already held for that coordinator.
    /// Says whether it was kept.
    pub fn keep(&mut self, reading: u64, answer: CoordinatorKeyPackages) -> bool {
        match self.held.get(&answer.coordinator) {
            Some((held, _)) if *held > reading => false,
            _ => {
                self.held
                    .insert(answer.coordinator.clone(), (reading, answer));
                true
            }
        }
    }

    pub fn get(&self, coordinator: &str) -> Option<&CoordinatorKeyPackages> {
        self.held.get(coordinator).map(|(_, answer)| answer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hushroom_cordn::runtime::KeyPackageView;

    fn answer(coordinator: &str, packages: usize) -> CoordinatorKeyPackages {
        CoordinatorKeyPackages {
            coordinator: coordinator.to_owned(),
            packages: (0..packages)
                .map(|ix| KeyPackageView {
                    kp_ref: format!("package-{ix}"),
                    last_resort: ix == 0,
                    here: true,
                    published: true,
                    used: false,
                    at: 0,
                })
                .collect(),
            ..Default::default()
        }
    }

    fn held(answers: &Answers, coordinator: &str) -> Option<usize> {
        answers.get(coordinator).map(|answer| answer.packages.len())
    }

    #[test]
    fn a_reading_that_began_earlier_does_not_replace_one_that_began_after_it() {
        let readings = Readings::default();
        let mut answers = Answers::default();
        // Sign-in begins to read; a package is made, and the reading that
        // follows it begins after and ends first.
        let at_sign_in = readings.begin();
        let after_making = readings.begin();
        assert!(after_making > at_sign_in);
        assert!(answers.keep(after_making, answer("a", 2)));
        assert!(!answers.keep(at_sign_in, answer("a", 1)));
        assert_eq!(held(&answers, "a"), Some(2));

        // In the order they began, each replaces the one before.
        let later = readings.begin();
        assert!(answers.keep(later, answer("a", 1)));
        assert_eq!(held(&answers, "a"), Some(1));
    }

    #[test]
    fn coordinators_are_kept_apart_and_one_reading_may_answer_for_several() {
        let readings = Readings::default();
        let mut answers = Answers::default();
        let everywhere = readings.begin();
        let one = readings.begin();
        assert!(answers.keep(one, answer("a", 3)));
        // The earlier reading of every coordinator is still the newest
        // there is for the other one.
        assert!(!answers.keep(everywhere, answer("a", 1)));
        assert!(answers.keep(everywhere, answer("b", 1)));
        assert_eq!(
            (held(&answers, "a"), held(&answers, "b")),
            (Some(3), Some(1))
        );
        assert_eq!(held(&answers, "c"), None);
        // An answer from the same reading again is kept: it is no older.
        assert!(answers.keep(one, answer("a", 4)));
        assert_eq!(held(&answers, "a"), Some(4));
    }
}
