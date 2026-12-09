//! A store that is slow to write does not stop the network workers.
//!
//! The account's store is one SQLite connection behind a mutex. A write that
//! waits on the disk holds that mutex, and every other task that wants the
//! store waits for it. Were they to wait on the runtime's worker threads, two
//! of them would be enough to leave no worker free, and relay pings, AUTH
//! answers and coordinator replies would stall with them.
//!
//! Here the database's write lock is held from outside for a while, as a
//! disk that is slow to sync would hold it, while one account sends and
//! catches up from several tasks at once on a runtime with as many workers
//! as the app's. A heartbeat on the same runtime has to keep its time, and
//! the other account has to be able to read its group, while they wait.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use hushroom_cordn::contextvm::client::test_support::{FakeCordnServer, InMemoryRelay};
use hushroom_cordn::runtime::{AccountRuntime, TransportOverride};

/// How long the write lock is held from outside.
const HELD_FOR: Duration = Duration::from_millis(1500);
/// How often the heartbeat means to beat.
const BEAT: Duration = Duration::from_millis(10);
/// How many tasks want the store at once: half send, half catch up.
const TASKS: usize = 8;
/// How many of Alice's groups they work in.
const GROUPS: usize = 4;

#[test]
fn a_store_slow_to_write_leaves_the_workers_free() {
    // As many workers as `BackgroundRuntime` has.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let relay = Arc::new(InMemoryRelay::new());
        let coordinator = FakeCordnServer::start(relay.clone());
        let coordinator_pk = coordinator.keys.public_key_hex().to_string();
        let dirs = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
        let account = |dir: &tempfile::TempDir, name: &str| {
            AccountRuntime::create_identity(
                dir.path(),
                Some(name),
                TransportOverride::Fixed(relay.clone()),
            )
            .unwrap()
        };
        let alice = account(&dirs[0], "Alice");
        let bob = account(&dirs[1], "Bob");
        for runtime in [&alice, &bob] {
            runtime
                .add_coordinator(&coordinator_pk, Some("Fake"), vec![], true)
                .unwrap();
            runtime
                .reconcile_key_packages(&coordinator_pk)
                .await
                .unwrap();
        }
        let gid = alice
            .create_group(Some(&coordinator_pk), "Slow disk", "", vec![], None)
            .await
            .unwrap()
            .gid;
        alice
            .invite_members(&gid, &[bob.pubkey_hex()])
            .await
            .unwrap();
        bob.poll_inbox().await.unwrap();
        let welcome = bob.store_pending_welcomes().unwrap().remove(0);
        bob.accept_welcome(&welcome).await.unwrap();
        bob.send_text(&gid, "before the disk slowed", None)
            .await
            .unwrap();
        // Alice is in other groups too. Each group's lock lets one task at
        // a time near its store, so it takes several groups for several to
        // wait on the store at once.
        let mut gids = vec![gid.clone()];
        for n in 1..GROUPS {
            let created = alice
                .create_group(
                    Some(&coordinator_pk),
                    &format!("Group {n}"),
                    "",
                    vec![],
                    None,
                )
                .await
                .unwrap();
            gids.push(created.gid);
        }

        // The heartbeat: how late it is at most, in microseconds.
        let latest = Arc::new(AtomicU64::new(0));
        let beating = Arc::new(AtomicBool::new(true));
        let heartbeat = tokio::spawn({
            let latest = latest.clone();
            let beating = beating.clone();
            async move {
                while beating.load(Ordering::Relaxed) {
                    let asked = Instant::now();
                    tokio::time::sleep(BEAT).await;
                    let late = asked.elapsed().saturating_sub(BEAT);
                    latest.fetch_max(late.as_micros() as u64, Ordering::Relaxed);
                }
            }
        });

        // Another program, or the disk, holds the write lock.
        let database = dirs[0].path().join("hushroom.sqlite3");
        let (taken_tx, taken_rx) = std::sync::mpsc::channel();
        let holder = std::thread::spawn(move || {
            let conn = rusqlite::Connection::open(database).unwrap();
            conn.execute_batch("BEGIN IMMEDIATE").unwrap();
            taken_tx.send(()).unwrap();
            std::thread::sleep(HELD_FOR);
            conn.execute_batch("ROLLBACK").unwrap();
        });
        taken_rx.recv().unwrap();
        // Only what happens while it is held counts.
        tokio::time::sleep(BEAT * 3).await;
        latest.store(0, Ordering::Relaxed);
        let started = Instant::now();

        let mut waiting = Vec::new();
        for n in 0..TASKS {
            let alice = alice.clone();
            let gid = gids[n % GROUPS].clone();
            waiting.push(tokio::spawn(async move {
                if n < TASKS / 2 {
                    alice
                        .send_text(&gid, &format!("sent while the disk was slow {n}"), None)
                        .await
                        .map(|_| ())
                } else {
                    alice.catch_up_group(&gid).await.map(|_| ())
                }
            }));
        }

        // Bob's store is not held: reading his group goes on meanwhile,
        // once Alice's tasks have all come to wait for hers. His wait is
        // counted from when it is asked for, not from when a worker is
        // free to begin it. This thread is no worker, and a timer would
        // wait for one.
        std::thread::sleep(HELD_FOR / 4);
        let asked = Instant::now();
        let bob_took = tokio::spawn({
            let bob = bob.clone();
            let gid = gid.clone();
            async move {
                tokio::time::timeout(HELD_FOR, bob.catch_up_group(&gid))
                    .await
                    .expect("Bob waited on Alice's store")
                    .unwrap();
                asked.elapsed()
            }
        })
        .await
        .unwrap();

        for task in waiting {
            task.await.unwrap().unwrap();
        }
        let all_done = started.elapsed();
        beating.store(false, Ordering::Relaxed);
        heartbeat.await.unwrap();
        holder.join().unwrap();
        let during = latest.load(Ordering::Relaxed);

        let sent: usize = gids
            .iter()
            .map(|gid| {
                alice
                    .store_messages(gid)
                    .unwrap()
                    .into_iter()
                    .filter(|m| m.content.starts_with("sent while the disk was slow"))
                    .count()
            })
            .sum();
        eprintln!(
            "heartbeat late at most {:.1} ms during a {:.0} ms hold; \
             Bob's catch-up took {:.1} ms; Alice's {TASKS} tasks done after {:.0} ms",
            during as f64 / 1000.0,
            HELD_FOR.as_secs_f64() * 1000.0,
            bob_took.as_secs_f64() * 1000.0,
            all_done.as_secs_f64() * 1000.0,
        );
        assert_eq!(sent, TASKS / 2, "every send was kept");
        assert!(
            all_done >= HELD_FOR / 2,
            "Alice's tasks did not wait for the disk, so this says nothing"
        );
        assert!(
            during < 250_000,
            "the heartbeat was {} ms late while the store waited on the disk",
            during / 1000
        );
        assert!(
            bob_took < Duration::from_millis(500),
            "Bob's catch-up took {bob_took:?} while Alice's store waited on the disk"
        );
    });
}
