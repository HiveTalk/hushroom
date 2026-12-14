//! Pictures that failed to download, and when each may be asked for again.
//!
//! A picture is asked for once (see `Application::requested_pictures`), so
//! one that failed would otherwise stay as initials until the app restarts.
//! One that failed for a passing reason (the network, a timeout, a busy
//! server) may be asked for again after a while, longer each time, and not
//! after the last; one the server refused, too large or that won't decode is
//! not asked for again this run. Nothing here runs by itself: the store
//! keeps at most one timer, for [`PictureRetries::next`], and a URL let go
//! is asked for again only if it shows.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

/// How long after the first, second and third passing failure a picture
/// may be asked for again; after the fourth it isn't, this run.
pub(super) const BACKOFF: [Duration; 3] = [
    Duration::from_secs(30),
    Duration::from_secs(2 * 60),
    Duration::from_secs(10 * 60),
];

/// Pictures due this soon after the earliest are let go with it, so that
/// those that failed together, as when the network went, wake the store
/// once rather than once each.
pub(super) const TOGETHER: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Retry {
    /// Held back until then.
    At(Instant),
    /// Let go: it may be asked for again when it shows.
    Ready,
    /// Not asked for again this run.
    Never,
}

#[derive(Debug)]
struct Failed {
    /// Passing failures so far.
    times: usize,
    retry: Retry,
}

#[derive(Debug, Default)]
pub(super) struct PictureRetries {
    failed: HashMap<String, Failed>,
    /// The earliest [`Retry::At`], if any.
    next: Option<Instant>,
}

impl PictureRetries {
    /// Notes that `url` failed to come at `now`; `transient` when asking
    /// again later may bring it. A failure while it's already held back
    /// changes nothing, so it has one retry pending at most.
    pub(super) fn failed(&mut self, url: String, transient: bool, now: Instant) {
        let failed = self.failed.entry(url).or_insert(Failed {
            times: 0,
            retry: Retry::Ready,
        });
        if failed.retry != Retry::Ready {
            return;
        }
        failed.retry = if transient {
            failed.times += 1;
            match BACKOFF.get(failed.times - 1) {
                Some(wait) => {
                    let at = now + *wait;
                    self.next = Some(self.next.map_or(at, |next| next.min(at)));
                    Retry::At(at)
                }
                None => Retry::Never,
            }
        } else {
            Retry::Never
        };
    }

    /// It came: it starts afresh should it fail later.
    pub(super) fn came(&mut self, url: &str) {
        if !self.failed.is_empty() {
            self.failed.remove(url);
        }
    }

    /// Whether `url` is not to be asked for now: it's waiting for its retry,
    /// or won't be retried.
    pub(super) fn held_back(&self, url: &str) -> bool {
        !self.failed.is_empty()
            && self
                .failed
                .get(url)
                .is_some_and(|failed| failed.retry != Retry::Ready)
    }

    /// When the next held-back picture may be asked for again.
    pub(super) fn next(&self) -> Option<Instant> {
        self.next
    }

    /// Lets go of the pictures due by `now`, and those due soon after; see
    /// [`TOGETHER`]. Returns their URLs.
    pub(super) fn release(&mut self, now: Instant) -> Vec<String> {
        if self.next.is_none_or(|next| next > now) {
            return Vec::new();
        }
        let by = now + TOGETHER;
        let mut released = Vec::new();
        let mut next = None::<Instant>;
        for (url, failed) in &mut self.failed {
            if let Retry::At(at) = failed.retry {
                if at <= by {
                    failed.retry = Retry::Ready;
                    released.push(url.clone());
                } else {
                    next = Some(next.map_or(at, |next| next.min(at)));
                }
            }
        }
        self.next = next;
        released
    }

    /// Forgets the failures of the URLs `keep` doesn't keep, so they're
    /// asked for afresh, as when avatars are turned back on.
    pub(super) fn retain(&mut self, keep: impl Fn(&str) -> bool) {
        self.failed.retain(|url, _| keep(url));
        self.next = self
            .failed
            .values()
            .filter_map(|failed| match failed.retry {
                Retry::At(at) => Some(at),
                _ => None,
            })
            .min();
    }
}
