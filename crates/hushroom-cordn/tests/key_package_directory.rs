//! Who can be messaged: the people with key packages on the account's
//! coordinators, each coordinator asked for one page on its own.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use hushroom_cordn::contextvm::client::test_support::{FakeCordnServer, InMemoryRelay};
use hushroom_cordn::nostr::NostrKeys;
use hushroom_cordn::runtime::{AccountRuntime, DIRECTORY_PAGE, TransportOverride};

struct World {
    relay: Arc<InMemoryRelay>,
    dirs: Vec<tempfile::TempDir>,
}

impl World {
    fn new() -> Self {
        Self {
            relay: Arc::new(InMemoryRelay::new()),
            dirs: Vec::new(),
        }
    }

    fn coordinator(&self) -> (Arc<FakeCordnServer>, String) {
        let server = FakeCordnServer::start(self.relay.clone());
        let pk = server.keys.public_key_hex().to_string();
        (server, pk)
    }

    /// A new account that knows the coordinators given.
    fn account(&mut self, name: &str, coordinators: &[&str]) -> Arc<AccountRuntime> {
        let dir = tempfile::tempdir().unwrap();
        let runtime = AccountRuntime::create_identity(
            dir.path(),
            Some(name),
            TransportOverride::Fixed(self.relay.clone()),
        )
        .unwrap();
        for (i, pk) in coordinators.iter().enumerate() {
            runtime
                .add_coordinator(pk, Some(&format!("Coordinator {i}")), vec![], i == 0)
                .unwrap();
        }
        self.dirs.push(dir);
        runtime
    }
}

#[tokio::test]
async fn everyone_on_every_coordinator_once_and_never_the_account() {
    let mut world = World::new();
    let (one, one_pk) = world.coordinator();
    let (two, two_pk) = world.coordinator();
    let alice = world.account("Alice", &[&one_pk, &two_pk]);
    let bob = world.account("Bob", &[&one_pk, &two_pk]);
    let carol = world.account("Carol", &[&two_pk]);

    // Alice and Bob publish their last-resort package on both; Bob also one
    // that an invitation uses up, on the second. Carol is on the second.
    for rt in [&alice, &bob] {
        for pk in [&one_pk, &two_pk] {
            rt.reconcile_key_packages(pk).await.unwrap();
        }
    }
    bob.publish_key_package(&two_pk, false).await.unwrap();
    carol.reconcile_key_packages(&two_pk).await.unwrap();
    one.calls.lock().await.clear();
    two.calls.lock().await.clear();

    let directory = alice.key_package_directory().await;
    assert!(directory.failed.is_empty(), "{:?}", directory.failed);
    let mut people: Vec<&str> = directory.people.iter().map(|p| p.pubkey.as_str()).collect();
    people.sort();
    let mut want = vec![bob.pubkey_hex(), carol.pubkey_hex()];
    want.sort();
    assert_eq!(people, want);

    let bobs = directory
        .people
        .iter()
        .find(|p| p.pubkey == bob.pubkey_hex())
        .unwrap();
    // The package that is not last-resort is on the second coordinator,
    // so a DM with Bob starts there.
    assert_eq!(bobs.coordinator, two_pk);
    assert_eq!(bobs.coordinators.len(), 2);
    // One last-resort package serves both coordinators (Cordn multi-device
    // 11.5), and is counted once.
    assert_eq!(bobs.packages, 2);
    assert!(!bobs.last_resort_only);
    let carols = directory
        .people
        .iter()
        .find(|p| p.pubkey == carol.pubkey_hex())
        .unwrap();
    assert_eq!(carols.coordinators, std::slice::from_ref(&two_pk));
    assert!(carols.last_resort_only);

    // Each coordinator was asked once, for one page, naming no one.
    for server in [&one, &two] {
        let lists = server.calls_to("kp_list").await;
        assert_eq!(lists.len(), 1, "{lists:?}");
        assert_eq!(lists[0]["limit"], DIRECTORY_PAGE);
        assert!(lists[0].get("search").is_none(), "{}", lists[0]);
    }
}

#[tokio::test]
async fn one_page_is_read_and_its_continuation_left() {
    let mut world = World::new();
    let (server, pk) = world.coordinator();
    let alice = world.account("Alice", &[&pk]);
    let mut others = Vec::new();
    for name in ["Bob", "Carol", "Dave", "Erin"] {
        let rt = world.account(name, &[&pk]);
        rt.reconcile_key_packages(&pk).await.unwrap();
        others.push(rt);
    }

    // Two packages a page: the newest two people, and the rest are not
    // asked for.
    server.page_cap.store(2, Ordering::Relaxed);
    server.calls.lock().await.clear();
    let directory = alice.key_package_directory().await;
    assert!(directory.failed.is_empty(), "{:?}", directory.failed);
    assert_eq!(directory.people.len(), 2, "{:?}", directory.people);
    assert_eq!(server.calls_to("kp_list").await.len(), 1);

    // A coordinator from before bounded pages answers with everything:
    // everyone is there, newest first.
    server.page_cap.store(0, Ordering::Relaxed);
    let directory = alice.key_package_directory().await;
    assert_eq!(directory.people.len(), 4, "{:?}", directory.people);
    assert!(
        directory.people.windows(2).all(|w| w[0].at >= w[1].at),
        "{:?}",
        directory.people
    );
}

#[tokio::test]
async fn a_coordinator_that_does_not_answer_holds_up_nobody() {
    let mut world = World::new();
    let (_server, pk) = world.coordinator();
    // Nothing answers for this one.
    let silent = NostrKeys::generate().public_key_hex().to_string();
    let alice = world.account("Alice", &[&silent, &pk]);
    let bob = world.account("Bob", &[&pk]);
    bob.reconcile_key_packages(&pk).await.unwrap();

    let began = Instant::now();
    let directory = alice
        .key_package_directory_within(Duration::from_millis(1500))
        .await;
    assert!(began.elapsed() < Duration::from_secs(10));
    assert_eq!(directory.people.len(), 1, "{:?}", directory.people);
    assert_eq!(directory.people[0].pubkey, bob.pubkey_hex());
    assert_eq!(directory.people[0].coordinator, pk);
    assert_eq!(directory.failed.len(), 1);
    assert_eq!(directory.failed[0].0, silent);
}

#[tokio::test]
async fn a_dm_starts_on_the_coordinator_the_directory_names() {
    let mut world = World::new();
    let (_one, one_pk) = world.coordinator();
    let (_two, two_pk) = world.coordinator();
    // Alice's default is the first coordinator; Bob is only on the second.
    let alice = world.account("Alice", &[&one_pk, &two_pk]);
    let bob = world.account("Bob", &[&two_pk]);
    bob.reconcile_key_packages(&two_pk).await.unwrap();

    let directory = alice.key_package_directory().await;
    let person = &directory.people[0];
    assert_eq!(person.coordinator, two_pk);
    let dm = alice
        .create_dm(&person.pubkey, Some(&person.coordinator))
        .await
        .unwrap();
    assert_eq!(dm.coordinator_pubkey, two_pk);
}

#[tokio::test]
async fn people_asked_about_are_named_and_only_they_come_back() {
    let mut world = World::new();
    let (server, pk) = world.coordinator();
    let alice = world.account("Alice", &[&pk]);
    let bob = world.account("Bob", &[&pk]);
    let carol = world.account("Carol", &[&pk]);
    let dave = world.account("Dave", &[&pk]);
    for rt in [&bob, &dave] {
        rt.reconcile_key_packages(&pk).await.unwrap();
    }
    server.calls.lock().await.clear();

    // Bob has a key package, Carol has none; Dave has one but isn't asked
    // about, and Alice asking about herself is dropped.
    let asked = [
        bob.pubkey_hex().to_uppercase(),
        carol.pubkey_hex().to_string(),
        alice.pubkey_hex().to_string(),
    ];
    let found = alice.reachable(&asked).await;
    assert!(found.failed.is_empty(), "{:?}", found.failed);
    let people: Vec<&str> = found.people.iter().map(|p| p.pubkey.as_str()).collect();
    assert_eq!(people, [bob.pubkey_hex()]);
    let lists = server.calls_to("kp_list").await;
    assert_eq!(lists.len(), 1, "{lists:?}");
    let mut named: Vec<&str> = lists[0]["search"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    named.sort();
    let mut want = vec![bob.pubkey_hex(), carol.pubkey_hex()];
    want.sort();
    assert_eq!(named, want);

    // A coordinator from before `search` sends everyone's; still only the
    // people asked about come back.
    server.page_cap.store(0, Ordering::Relaxed);
    let found = alice.reachable(&asked).await;
    let people: Vec<&str> = found.people.iter().map(|p| p.pubkey.as_str()).collect();
    assert_eq!(people, [bob.pubkey_hex()]);

    // Nobody asked about asks nothing.
    server.calls.lock().await.clear();
    assert!(alice.reachable(&[]).await.people.is_empty());
    assert!(server.calls_to("kp_list").await.is_empty());
}

#[tokio::test]
async fn the_people_known_are_those_written_with_and_given_nicknames() {
    let mut world = World::new();
    let (_server, pk) = world.coordinator();
    let alice = world.account("Alice", &[&pk]);
    let bob = world.account("Bob", &[&pk]);
    let carol = world.account("Carol", &[&pk]);
    let dave = world.account("Dave", &[&pk]);
    for rt in [&bob, &dave] {
        rt.reconcile_key_packages(&pk).await.unwrap();
    }
    assert!(alice.known_people().unwrap().is_empty());

    alice.create_dm(&bob.pubkey_hex(), None).await.unwrap();
    alice.set_petname(&carol.pubkey_hex(), Some("Caz")).unwrap();
    let known = alice.known_people().unwrap();
    let mut known: Vec<&str> = known.iter().map(String::as_str).collect();
    known.sort();
    let mut want = vec![bob.pubkey_hex(), carol.pubkey_hex()];
    want.sort();
    // Dave has a key package but no conversation with Alice.
    assert_eq!(known, want);
}
