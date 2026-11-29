//! Pure-Rust multiplatform navigation stack (`push`, `pop`, `forward`, `pop_to_root`, `replace`)
//! supporting animated forward/backward route transitions on mobile and desktop shells.

/// Direction of the most recent [`NavStackState`] transition for entrance/exit motion.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum NavTransition {
    #[default]
    None,
    Push,
    Pop,
    Replace,
}

/// Typed navigation history stack guaranteed never to become empty (`depth() >= 1`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NavStackState<R> {
    entries: Vec<R>,
    forward_stack: Vec<R>,
    last_transition: NavTransition,
}

impl<R: Clone + PartialEq> NavStackState<R> {
    pub fn new(root: R) -> Self {
        Self {
            entries: vec![root],
            forward_stack: Vec::new(),
            last_transition: NavTransition::None,
        }
    }

    pub fn current(&self) -> &R {
        self.entries
            .last()
            .expect("NavStackState invariant: stack is non-empty")
    }

    pub fn root(&self) -> &R {
        &self.entries[0]
    }

    pub fn stack(&self) -> &[R] {
        &self.entries
    }

    pub fn depth(&self) -> usize {
        self.entries.len()
    }

    pub fn can_pop(&self) -> bool {
        self.entries.len() > 1
    }

    pub fn can_forward(&self) -> bool {
        !self.forward_stack.is_empty()
    }

    pub fn last_transition(&self) -> NavTransition {
        self.last_transition
    }

    /// Pushes `route` unless it matches the current top entry; clears forward history.
    pub fn push(&mut self, route: R) -> bool {
        if self.current() == &route {
            return false;
        }
        self.entries.push(route);
        self.forward_stack.clear();
        self.last_transition = NavTransition::Push;
        true
    }

    /// Pops the top route onto the forward stack while preserving the root route.
    pub fn pop(&mut self) -> Option<R> {
        if self.entries.len() <= 1 {
            return None;
        }
        let popped = self.entries.pop();
        if let Some(ref route) = popped {
            self.forward_stack.push(route.clone());
            self.last_transition = NavTransition::Pop;
        }
        popped
    }

    /// Re-applies the most recently popped route from the forward history.
    pub fn forward(&mut self) -> Option<R> {
        let next = self.forward_stack.pop()?;
        self.entries.push(next.clone());
        self.last_transition = NavTransition::Push;
        Some(next)
    }

    /// Pops back to the root entry and returns how many entries were popped.
    pub fn pop_to_root(&mut self) -> usize {
        let count = self.entries.len().saturating_sub(1);
        if count > 0 {
            self.entries.truncate(1);
            self.forward_stack.clear();
            self.last_transition = NavTransition::Pop;
        }
        count
    }

    /// Replaces the top route in place without growing history depth.
    pub fn replace(&mut self, route: R) {
        if let Some(last) = self.entries.last_mut() {
            *last = route;
        }
        self.forward_stack.clear();
        self.last_transition = NavTransition::Replace;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nav_stack_push_pop_forward_and_root_preserve_invariants() {
        let mut nav = NavStackState::new("home");
        assert_eq!(nav.depth(), 1);
        assert!(!nav.can_pop());
        assert_eq!(nav.pop(), None);

        assert!(nav.push("button"));
        assert!(!nav.push("button"));
        assert!(nav.push("dialog"));
        assert_eq!(nav.depth(), 3);
        assert_eq!(nav.current(), &"dialog");
        assert_eq!(nav.last_transition(), NavTransition::Push);

        assert_eq!(nav.pop(), Some("dialog"));
        assert_eq!(nav.current(), &"button");
        assert_eq!(nav.last_transition(), NavTransition::Pop);
        assert!(nav.can_forward());

        assert_eq!(nav.forward(), Some("dialog"));
        assert_eq!(nav.current(), &"dialog");
        assert!(!nav.can_forward());

        nav.replace("sheet");
        assert_eq!(nav.current(), &"sheet");
        assert_eq!(nav.depth(), 3);
        assert_eq!(nav.last_transition(), NavTransition::Replace);

        assert_eq!(nav.pop_to_root(), 2);
        assert_eq!(nav.current(), &"home");
        assert_eq!(nav.depth(), 1);
    }
}
