//! Cooperative timed background sweeps & archive undo-grace lifecycle (`anthos-contracts::sweep`).
//!
//! Absorbs `get-bb/bb`'s resilient background housekeeping design into pure-std Rust so `anthos-memory`
//! dream compaction, thread/session purges, and `griffin-mercury` WAL compaction never stall
//! GPUI's 120–240 FPS render loop or permanently delete recently archived items before undo grace expires:
//! - [`LifecycleOwner`]: tracks `owner_thread_id`, `archived_at_ms`, and `ARCHIVE_UNDO_GRACE_MS`.
//! - [`SweepFailureBackoff`]: per-item exponential backoff (`sweep_item_failures`) preventing hot retry loops.
//! - [`CooperativeSweeper`]: executes queued work in bounded `8ms` slices (`DEFAULT_SWEEP_SLICE_BUDGET_MS`).

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// Default grace period (10 seconds) after archiving before permanent purge is permitted.
pub const DEFAULT_ARCHIVE_UNDO_GRACE_MS: u64 = 10_000;
/// Default cooperative slice budget (8 ms) before yielding back to the UI/event loop.
pub const DEFAULT_SWEEP_SLICE_BUDGET_MS: u64 = 8;
/// Default detach timeout (60 seconds) for stalled background sweep workers.
pub const DEFAULT_DETACH_TIMEOUT_MS: u64 = 60_000;

/// Ownership & archive-undo lifecycle state for a thread, session, or worktree item.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LifecycleOwner {
    pub owner_thread_id: String,
    pub archived_at_ms: Option<u64>,
    pub undo_grace_ms: u64,
}

impl LifecycleOwner {
    pub fn active(owner_thread_id: impl Into<String>) -> Self {
        Self {
            owner_thread_id: owner_thread_id.into(),
            archived_at_ms: None,
            undo_grace_ms: DEFAULT_ARCHIVE_UNDO_GRACE_MS,
        }
    }

    pub fn with_undo_grace_ms(mut self, grace_ms: u64) -> Self {
        self.undo_grace_ms = grace_ms;
        self
    }

    /// Marks this item archived at `now_ms`, starting the undo-grace window.
    pub fn archive(&mut self, now_ms: u64) {
        self.archived_at_ms = Some(now_ms);
    }

    /// Cancels a pending archive while still inside the undo grace window.
    pub fn restore(&mut self) {
        self.archived_at_ms = None;
    }

    /// Returns `true` only if the item is archived and its undo-grace period has elapsed.
    pub fn can_purge_at(&self, now_ms: u64) -> bool {
        self.archived_at_ms
            .is_some_and(|archived| now_ms.saturating_sub(archived) >= self.undo_grace_ms)
    }
}

/// Per-item exponential failure backoff tracker (`sweep_item_failures` equivalent).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SweepFailureRecord {
    pub attempts: u32,
    pub next_retry_at_ms: u64,
    pub last_error: String,
}

#[derive(Clone, Debug)]
pub struct SweepFailureBackoff {
    pub base_delay_ms: u64,
    pub max_delay_ms: u64,
    failures: HashMap<String, SweepFailureRecord>,
}

impl Default for SweepFailureBackoff {
    fn default() -> Self {
        Self::new(1_000, 300_000)
    }
}

impl SweepFailureBackoff {
    pub fn new(base_delay_ms: u64, max_delay_ms: u64) -> Self {
        Self {
            base_delay_ms: base_delay_ms.max(1),
            max_delay_ms: max_delay_ms.max(base_delay_ms.max(1)),
            failures: HashMap::new(),
        }
    }

    pub fn is_backed_off(&self, item_id: &str, now_ms: u64) -> bool {
        self.failures
            .get(item_id)
            .is_some_and(|rec| now_ms < rec.next_retry_at_ms)
    }

    pub fn record_failure(
        &mut self,
        item_id: impl Into<String>,
        now_ms: u64,
        error: impl Into<String>,
    ) -> &SweepFailureRecord {
        let key = item_id.into();
        let entry = self.failures.entry(key).or_default();
        entry.attempts = entry.attempts.saturating_add(1);
        let shift = entry.attempts.saturating_sub(1).min(20);
        let delay = self
            .base_delay_ms
            .saturating_mul(1u64 << shift)
            .min(self.max_delay_ms);
        entry.next_retry_at_ms = now_ms.saturating_add(delay);
        entry.last_error = error.into();
        entry
    }

    pub fn clear(&mut self, item_id: &str) {
        self.failures.remove(item_id);
    }

    pub fn record(&self, item_id: &str) -> Option<&SweepFailureRecord> {
        self.failures.get(item_id)
    }
}

/// Queued item scheduled for cooperative background sweeping.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SweepItem<T> {
    pub id: String,
    pub lifecycle: Option<LifecycleOwner>,
    pub payload: T,
}

/// Telemetry returned by [`CooperativeSweeper::run_slice`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SweepSliceReport {
    pub inspected: usize,
    pub succeeded: usize,
    pub deferred_grace: usize,
    pub deferred_backoff: usize,
    pub failed: usize,
    pub yielded_on_budget: bool,
    pub remaining_queue: usize,
    pub elapsed_ms: u64,
}

/// Time-sliced cooperative background sweeper with undo-grace & exponential backoff support.
#[derive(Clone, Debug)]
pub struct CooperativeSweeper<T> {
    queue: VecDeque<SweepItem<T>>,
    backoff: SweepFailureBackoff,
    pub slice_budget: Duration,
}

impl<T> Default for CooperativeSweeper<T> {
    fn default() -> Self {
        Self::new(Duration::from_millis(DEFAULT_SWEEP_SLICE_BUDGET_MS))
    }
}

impl<T> CooperativeSweeper<T> {
    pub fn new(slice_budget: Duration) -> Self {
        Self {
            queue: VecDeque::new(),
            backoff: SweepFailureBackoff::default(),
            slice_budget,
        }
    }

    pub fn enqueue(&mut self, item: SweepItem<T>) {
        if !self.queue.iter().any(|existing| existing.id == item.id) {
            self.queue.push_back(item);
        }
    }

    pub fn cancel(&mut self, item_id: &str) -> bool {
        let before = self.queue.len();
        self.queue.retain(|item| item.id != item_id);
        self.backoff.clear(item_id);
        self.queue.len() < before
    }

    pub fn len(&self) -> usize {
        self.queue.len()
    }

    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    pub fn backoff(&self) -> &SweepFailureBackoff {
        &self.backoff
    }

    /// Runs at most one cooperative pass bounded by `self.slice_budget` so callers yield back to
    /// interactive UI frames instead of blocking on large maintenance backlogs.
    pub fn run_slice<F>(&mut self, now_ms: u64, mut handler: F) -> SweepSliceReport
    where
        F: FnMut(&SweepItem<T>) -> Result<(), String>,
    {
        let started = Instant::now();
        let initial_len = self.queue.len();
        let mut report = SweepSliceReport::default();

        for _ in 0..initial_len {
            if report.inspected > 0 && started.elapsed() >= self.slice_budget {
                report.yielded_on_budget = true;
                break;
            }
            let Some(item) = self.queue.pop_front() else {
                break;
            };
            report.inspected += 1;

            if let Some(lc) = &item.lifecycle
                && !lc.can_purge_at(now_ms)
            {
                report.deferred_grace += 1;
                self.queue.push_back(item);
                continue;
            }
            if self.backoff.is_backed_off(&item.id, now_ms) {
                report.deferred_backoff += 1;
                self.queue.push_back(item);
                continue;
            }

            match handler(&item) {
                Ok(()) => {
                    self.backoff.clear(&item.id);
                    report.succeeded += 1;
                }
                Err(err) => {
                    self.backoff.record_failure(item.id.clone(), now_ms, err);
                    report.failed += 1;
                    self.queue.push_back(item);
                }
            }
        }

        report.remaining_queue = self.queue.len();
        report.elapsed_ms = started.elapsed().as_millis() as u64;
        report
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sweeper_enforces_undo_grace_and_exponential_backoff() {
        let mut sweeper = CooperativeSweeper::new(Duration::from_millis(50));
        let mut owner = LifecycleOwner::active("thread-1").with_undo_grace_ms(10_000);
        owner.archive(1_000);

        sweeper.enqueue(SweepItem {
            id: "purge:thread-1".into(),
            lifecycle: Some(owner),
            payload: "thread-1",
        });
        sweeper.enqueue(SweepItem {
            id: "compact:wal".into(),
            lifecycle: None,
            payload: "wal",
        });

        // At t=5_000: thread-1 is inside undo grace; wal fails once -> backed off for 1_000ms.
        let r1 = sweeper.run_slice(5_000, |item| {
            if item.payload == "wal" {
                Err("locked".into())
            } else {
                Ok(())
            }
        });
        assert_eq!(r1.deferred_grace, 1);
        assert_eq!(r1.failed, 1);
        assert_eq!(r1.succeeded, 0);
        assert_eq!(r1.remaining_queue, 2);

        // At t=5_500: wal is backed off until 6_000; thread-1 still inside grace until 11_000.
        let r2 = sweeper.run_slice(5_500, |_| Ok(()));
        assert_eq!(r2.deferred_grace, 1);
        assert_eq!(r2.deferred_backoff, 1);
        assert_eq!(r2.succeeded, 0);

        // At t=12_000: both are eligible and succeed.
        let r3 = sweeper.run_slice(12_000, |_| Ok(()));
        assert_eq!(r3.succeeded, 2);
        assert_eq!(r3.remaining_queue, 0);
    }

    #[test]
    fn sweeper_yields_when_slice_budget_exhausted() {
        let mut sweeper = CooperativeSweeper::new(Duration::from_millis(0));
        sweeper.enqueue(SweepItem {
            id: "a".into(),
            lifecycle: None,
            payload: 1u32,
        });
        sweeper.enqueue(SweepItem {
            id: "b".into(),
            lifecycle: None,
            payload: 2u32,
        });

        let r = sweeper.run_slice(100, |_| Ok(()));
        assert_eq!(r.succeeded, 1);
        assert!(r.yielded_on_budget);
        assert_eq!(r.remaining_queue, 1);
    }
}
