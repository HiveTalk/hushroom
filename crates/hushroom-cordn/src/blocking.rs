//! Running work that blocks without holding up the runtime's other tasks.
//!
//! The account's futures run on a multi-threaded Tokio runtime with few
//! workers (`BackgroundRuntime` has two). Its store is one SQLite connection
//! behind a `std::sync::Mutex`: a write can wait on the disk, and every other
//! task that wants the store waits for that write. Waiting there on a worker
//! takes the worker away from everything else, so a few such waits are
//! enough to stall relay pings, AUTH answers and coordinator replies.
//!
//! [`off_workers`] runs such work with [`tokio::task::block_in_place`]: the
//! runtime hands the worker's other tasks to another thread first. Unlike
//! `spawn_blocking`, the future does not yield while the work runs, so the
//! work still happens at the same point of the task: there is no new point
//! at which it can be cancelled, it may borrow from the task, and what
//! follows sees what it did, as before.

use tokio::runtime::{Handle, RuntimeFlavor};

/// Runs `work`, first freeing the runtime worker it is called on, if any.
///
/// Off a multi-threaded runtime's worker (a runtime with one thread, a
/// thread of its own, a `spawn_blocking` thread) it simply runs `work`:
/// there it holds up no one else, and `block_in_place` would panic on a
/// runtime with one thread.
pub(crate) fn off_workers<T>(work: impl FnOnce() -> T) -> T {
    match Handle::try_current() {
        Ok(handle) if handle.runtime_flavor() == RuntimeFlavor::MultiThread => {
            tokio::task::block_in_place(work)
        }
        _ => work(),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex, mpsc};
    use std::time::Duration;

    use super::off_workers;

    #[test]
    fn works_where_there_is_no_runtime() {
        assert_eq!(off_workers(|| 7), 7);
    }

    #[test]
    fn works_on_a_runtime_with_one_thread() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        assert_eq!(runtime.block_on(async { off_workers(|| 7) }), 7);
    }

    #[test]
    fn works_on_a_blocking_thread() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .build()
            .unwrap();
        let done = runtime.block_on(async {
            tokio::task::spawn_blocking(|| off_workers(|| 7))
                .await
                .unwrap()
        });
        assert_eq!(done, 7);
    }

    #[test]
    fn a_task_waiting_on_a_lock_leaves_its_worker_to_the_others() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .build()
            .unwrap();
        let lock = Arc::new(Mutex::new(()));
        let held = lock.lock().unwrap();
        let (waiting_tx, waiting_rx) = mpsc::channel();
        let waiter = runtime.spawn({
            let lock = lock.clone();
            async move {
                waiting_tx.send(()).unwrap();
                off_workers(|| *lock.lock().unwrap())
            }
        });
        waiting_rx.recv().unwrap();
        // The one worker is taken by the task waiting for the lock; another
        // task still runs, on the thread the worker was handed to.
        let (ran_tx, ran_rx) = mpsc::channel();
        runtime.spawn(async move { ran_tx.send(()).unwrap() });
        let ran = ran_rx.recv_timeout(Duration::from_secs(5));
        drop(held);
        runtime.block_on(waiter).unwrap();
        assert!(ran.is_ok(), "the other task waited for the lock as well");
    }
}
