use super::{Ledger, LedgerEvent};

/// A read model folded from events (`evento` projection / handler).
pub trait Projection {
    type State: Default + Clone;
    /// Whether this projection cares about `event` (defaults to all events).
    fn accepts(_event: &LedgerEvent) -> bool {
        true
    }
    fn apply(state: &mut Self::State, event: &LedgerEvent);

    fn replay<'a>(events: impl IntoIterator<Item = &'a LedgerEvent>) -> Self::State {
        let mut st = Self::State::default();
        for e in events {
            if Self::accepts(e) {
                Self::apply(&mut st, e);
            }
        }
        st
    }
}

/// Incrementally maintained projection with a `seq` cursor (`evento` subscription).
#[derive(Clone, Debug)]
pub struct ProjectionCursor<P: Projection> {
    pub state: P::State,
    pub last_seq: u64,
}

impl<P: Projection> Default for ProjectionCursor<P> {
    fn default() -> Self {
        Self {
            state: P::State::default(),
            last_seq: 0,
        }
    }
}

impl<P: Projection> ProjectionCursor<P> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Applies every event committed since the last catch-up; returns how many were applied.
    pub fn catch_up(&mut self, ledger: &Ledger) -> usize {
        let mut applied = 0;
        for e in ledger.since(self.last_seq) {
            if P::accepts(e) {
                P::apply(&mut self.state, e);
                applied += 1;
            }
            self.last_seq = e.seq;
        }
        applied
    }
}
