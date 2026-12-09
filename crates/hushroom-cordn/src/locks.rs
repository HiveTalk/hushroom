//! Taking a lock that a panic may have left poisoned.
//!
//! A `std::sync::Mutex` is poisoned when a thread panics while holding it,
//! and `lock().unwrap()` then panics in everyone who takes it afterwards. For
//! the account's store that turns one failed task into an account that can
//! no longer read, send or save until the program is started again, with
//! nothing on screen to say so.
//!
//! What these locks guard does not need that. The store is a SQLite
//! connection: each statement it ran is whole or not made, and the writes
//! that must go together (a group's state with the messages, echoes and
//! commit records of the same step) are made in one transaction by
//! `CordnStore::atomically`, which a panic rolls back as it unwinds. So no
//! panic leaves the store half way through such a step. The rest are caches
//! that are right or absent entry by entry. So [`Locked::locked`]
//! takes the lock either way, clears the mark and says once in the log that
//! it happened.

use std::sync::{Mutex, MutexGuard};

pub(crate) trait Locked<T> {
    /// The lock, whether or not a panic left it poisoned.
    fn locked(&self) -> MutexGuard<'_, T>;
}

impl<T> Locked<T> for Mutex<T> {
    fn locked(&self) -> MutexGuard<'_, T> {
        self.lock().unwrap_or_else(|poisoned| {
            self.clear_poison();
            tracing::error!(
                holds = std::any::type_name::<T>(),
                "a task panicked while holding this lock; going on with what it left"
            );
            poisoned.into_inner()
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::Locked;

    #[test]
    fn a_lock_a_panic_poisoned_is_taken_and_mended() {
        let kept = Arc::new(Mutex::new(vec![1]));
        let held = kept.clone();
        let panicked = std::thread::spawn(move || {
            let mut guard = held.lock().unwrap();
            guard.push(2);
            panic!("while holding the lock");
        })
        .join();
        assert!(panicked.is_err());
        assert!(kept.is_poisoned());

        // What was written before the panic is there, and the lock works.
        kept.locked().push(3);
        assert_eq!(*kept.locked(), vec![1, 2, 3]);
        assert!(
            !kept.is_poisoned(),
            "the mark is cleared, so it is said once"
        );
        assert_eq!(*kept.lock().unwrap(), vec![1, 2, 3]);
    }
}
