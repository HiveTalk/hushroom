//! An answer that is costly to ask for, kept until something happens that
//! could have changed it.
//!
//! A view is drawn many times a second while the pointer moves over it, and
//! may only read the store it draws from. What it needs from the disk is
//! asked once and kept here; the code that changes what the answer depends
//! on says so with `forget`.

use std::cell::RefCell;

/// Cloned for each reader, so an answer that is more than a few bytes is
/// best kept behind an `Arc`.
pub struct Kept<T: Clone>(RefCell<Option<T>>);

impl<T: Clone> Default for Kept<T> {
    fn default() -> Self {
        Self(RefCell::new(None))
    }
}

impl<T: Clone> Kept<T> {
    /// The answer kept, or the one `ask` gives, which is then kept.
    pub fn get_or(&self, ask: impl FnOnce() -> T) -> T {
        if let Some(kept) = self.0.borrow().as_ref() {
            return kept.clone();
        }
        let answer = ask();
        *self.0.borrow_mut() = Some(answer.clone());
        answer
    }

    /// The answer may have changed: the next `get_or` asks again.
    pub fn forget(&self) {
        self.0.borrow_mut().take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn an_answer_is_asked_for_once_until_it_is_forgotten() {
        let kept = Kept::<bool>::default();
        let asked = Cell::new(0);
        let ask = |answer: bool| {
            asked.set(asked.get() + 1);
            answer
        };

        assert!(kept.get_or(|| ask(true)));
        // The disk may say otherwise by now; nothing said it could have.
        assert!(kept.get_or(|| ask(false)));
        assert_eq!(asked.get(), 1);

        kept.forget();
        assert!(!kept.get_or(|| ask(false)));
        assert!(!kept.get_or(|| ask(true)));
        assert_eq!(asked.get(), 2);
    }
}
