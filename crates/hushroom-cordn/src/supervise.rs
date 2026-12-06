//! Keeping a task running that the account cannot do without.
//!
//! A task that reads what a coordinator sends runs for as long as the
//! account is signed in, and most of what it handles was written by someone
//! else. A panic there ends the task and nothing else: sending still works
//! and nothing new arrives, with no sign of it on screen. So such a task is
//! started again when it panicked, after a pause that grows while it keeps
//! failing, and each time is said in the log.

use std::{
    future::Future,
    time::{Duration, Instant},
};

use tokio::task::JoinHandle;

/// The pause before a first new start.
const FIRST_PAUSE: Duration = Duration::from_secs(2);
/// The longest pause, and how long a run has to last for the next pause to
/// be the first one again.
const LONGEST_PAUSE: Duration = Duration::from_secs(300);

/// Runs the task `start` makes and makes it anew whenever it panicked. It
/// ends when the task returns, and stopping the handle stops the task.
pub(crate) fn kept_running<F, Fut>(what: &'static str, start: F) -> JoinHandle<()>
where
    F: Fn() -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    kept_running_pausing(what, FIRST_PAUSE, start)
}

fn kept_running_pausing<F, Fut>(what: &'static str, first: Duration, start: F) -> JoinHandle<()>
where
    F: Fn() -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    tokio::spawn(async move {
        let mut pause = first;
        loop {
            let began = Instant::now();
            let mut run = Run(tokio::spawn(start()));
            match (&mut run.0).await {
                Err(stopped) if stopped.is_panic() => {}
                // It returned, or was stopped on purpose.
                _ => return,
            }
            if began.elapsed() >= LONGEST_PAUSE {
                pause = first;
            }
            tracing::error!(
                task = what,
                pause_ms = pause.as_millis() as u64,
                "a task that has to keep running panicked; starting it again after a pause"
            );
            tokio::time::sleep(pause).await;
            pause = (pause * 2).min(LONGEST_PAUSE);
        }
    })
}

/// One run of the task, stopped when the one keeping it is.
struct Run(JoinHandle<()>);

impl Drop for Run {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    };

    use super::*;

    #[tokio::test]
    async fn a_task_that_panics_is_started_again_until_it_returns() {
        let starts = Arc::new(AtomicUsize::new(0));
        let counted = starts.clone();
        let kept = kept_running_pausing("test", Duration::from_millis(1), move || {
            let run = counted.fetch_add(1, Ordering::SeqCst);
            async move {
                if run < 2 {
                    panic!("run {run} fails, as the test means it to");
                }
            }
        });
        tokio::time::timeout(Duration::from_secs(10), kept)
            .await
            .expect("it ends once a run returns")
            .expect("the one keeping it did not panic");
        assert_eq!(starts.load(Ordering::SeqCst), 3);
    }

    #[tokio::test]
    async fn stopping_the_keeper_stops_the_task() {
        struct Says(Arc<AtomicBool>);
        impl Drop for Says {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
            }
        }
        let stopped = Arc::new(AtomicBool::new(false));
        let (started, running) = tokio::sync::oneshot::channel::<()>();
        let started = Arc::new(std::sync::Mutex::new(Some(started)));
        let says = stopped.clone();
        let kept = kept_running_pausing("test", Duration::from_millis(1), move || {
            let says = Says(says.clone());
            let started = started.lock().unwrap().take();
            async move {
                let _says = says;
                if let Some(started) = started {
                    let _ = started.send(());
                }
                std::future::pending::<()>().await;
            }
        });
        running.await.expect("the task started");
        kept.abort();
        assert!(kept.await.unwrap_err().is_cancelled());
        for _ in 0..1000 {
            if stopped.load(Ordering::SeqCst) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        panic!("the task was left running");
    }
}
