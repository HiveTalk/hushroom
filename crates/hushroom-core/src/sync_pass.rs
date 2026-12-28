//! One bounded sync pass without a window: restores the startup account,
//! streams backend events through [`Application`], and reports the
//! notifications a foreground client would have shown. Android's periodic
//! worker and (later) its push service run this so a message that arrives
//! while the app is gone still reaches the person.

use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use tokio::{sync::Notify, time::Instant};

use crate::{
    application::{Action, Application, Effect},
    backend::Backend,
    chat,
    runtime::BackgroundRuntime,
};

/// How long a pass may run and how it decides it is done.
#[derive(Clone, Copy)]
pub struct SyncPassOptions {
    /// The longest the pass runs, connecting or not.
    pub max_duration: Duration,
    /// How long to wait for the backend to report itself connected before
    /// giving up on this pass.
    pub connect_timeout: Duration,
    /// How long without an event, once connected, ends the pass. Catch-up
    /// keeps events coming, so this only fires once the backlog is done.
    pub quiet_period: Duration,
}

impl Default for SyncPassOptions {
    fn default() -> Self {
        Self {
            max_duration: Duration::from_secs(120),
            connect_timeout: Duration::from_secs(30),
            quiet_period: Duration::from_secs(10),
        }
    }
}

/// What one pass did, for logs and tests.
#[derive(Default)]
pub struct SyncPassReport {
    /// Notifications the pass produced, already formatted by the caller's
    /// `notify`.
    pub alerts: usize,
    /// Backend events applied.
    pub events: usize,
    /// The backend reported `Event::Connected`.
    pub connected: bool,
    /// Why the pass ended, for diagnostics.
    pub ended: &'static str,
}

/// Runs one sync pass and calls `notify` for each notification the app
/// would have posted. `notify` runs on the runtime's worker thread, so it
/// must be quick and must not block; posting a system notification is.
///
/// Returns `None` when there is no account to restore: a signed-out
/// device has nothing to sync.
pub async fn run(
    runtime: Arc<BackgroundRuntime>,
    root: PathBuf,
    notify: impl FnMut(chat::Alert) + Send,
    options: SyncPassOptions,
) -> Option<SyncPassReport> {
    let cancel_flag = AtomicBool::new(false);
    let cancel_wake = Notify::new();
    run_until(runtime, root, notify, options, &cancel_flag, &cancel_wake).await
}

/// As [`run`], ending immediately as `"cancelled"` when `cancel_flag` is set
/// and `cancel_wake` notifies (for example when the foreground UI starts and
/// needs exclusive ownership of the account's SQLite store and MLS ratchets).
pub async fn run_until(
    runtime: Arc<BackgroundRuntime>,
    root: PathBuf,
    notify: impl FnMut(chat::Alert) + Send,
    options: SyncPassOptions,
    cancel_flag: &AtomicBool,
    cancel_wake: &Notify,
) -> Option<SyncPassReport> {
    if cancel_flag.load(Ordering::Acquire) {
        return Some(SyncPassReport {
            ended: "cancelled",
            ..SyncPassReport::default()
        });
    }
    let pubkey = chat::startup_account(&root)?;
    let mut app = Application::default();
    // A pass has no window: unfocused, so no notification is suppressed as
    // "already looking at it".
    app.dispatch(Action::WindowFocused(false));
    let started =
        app.dispatch(Action::Restore(pubkey))
            .into_iter()
            .find_map(|effect| match effect {
                Effect::Start(start) => Some(start),
                _ => None,
            })?;
    let (backend, mut events) = Backend::start(runtime.clone(), root, started);

    let mut report = SyncPassReport::default();
    let mut notify = notify;
    let deadline = Instant::now() + options.max_duration;
    let connect_deadline = Instant::now() + options.connect_timeout;
    let mut last_event = Instant::now();
    let ended = loop {
        let cancelled = cancel_wake.notified();
        if cancel_flag.load(Ordering::Acquire) {
            break "cancelled";
        }
        let now = Instant::now();
        if now >= deadline {
            break "max_duration";
        }
        if !report.connected && now >= connect_deadline {
            break "connect_timeout";
        }
        if report.connected && now.duration_since(last_event) >= options.quiet_period {
            break "quiet";
        }
        // The wait itself is bounded by whichever deadline comes first.
        let next = if report.connected {
            std::cmp::min(deadline, last_event + options.quiet_period)
        } else {
            std::cmp::min(deadline, connect_deadline)
        };
        let wait = next.saturating_duration_since(now);
        tokio::select! {
            biased;
            _ = cancelled => {
                if cancel_flag.load(Ordering::Acquire) {
                    break "cancelled";
                }
            }
            got = tokio::time::timeout(wait, events.recv()) => match got {
                Ok(Some(event)) => {
                    report.events += 1;
                    last_event = Instant::now();
                    if matches!(event, chat::Event::Connected { .. }) {
                        report.connected = true;
                    }
                    for effect in app.apply(event) {
                        match effect {
                            Effect::Backend(command) => {
                                if let Err(command) = backend.send(command) {
                                    app.backend_failed(&command);
                                }
                            }
                            Effect::Notify(alert) => {
                                report.alerts += 1;
                                notify(alert);
                            }
                            Effect::Remind(alert) => {
                                report.alerts += 1;
                                notify(alert);
                            }
                            // No window means no sound, page, clipboard or camera;
                            // a repeated Start would mean the account switched,
                            // which a pass never asks for.
                            _ => {}
                        }
                    }
                }
                Ok(None) => break "channel_closed",
                Err(_) => {
                    break if report.connected {
                        "quiet"
                    } else {
                        "connect_timeout"
                    };
                }
            }
        }
    };
    report.ended = ended;
    // Park cleanly so Cordn flushes WAL and releases SQLite/MLS state before
    // returning control to a foreground session waiting on the sync gate.
    if backend.send(chat::Command::Park).is_ok() {
        let _ = tokio::time::timeout(Duration::from_secs(5), async {
            while let Some(ev) = events.recv().await {
                if matches!(ev, chat::Event::LoggedOut) {
                    break;
                }
            }
        })
        .await;
    }
    drop(backend);
    Some(report)
}
