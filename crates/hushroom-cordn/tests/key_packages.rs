//! The account's key packages on its coordinators: which ones a coordinator
//! is asked for, what happens when another device has published one, and
//! making, replacing and taking them back.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use hushroom_cordn::contextvm::client::test_support::{FakeCordnServer, InMemoryRelay};
use hushroom_cordn::runtime::{AccountRuntime, Reachable, TransportOverride};

struct World {
    relay: Arc<InMemoryRelay>,
    coordinator: Arc<FakeCordnServer>,
    coordinator_pk: String,
    dirs: Vec<tempfile::TempDir>,
}

impl World {
    fn new() -> Self {
        let relay = Arc::new(InMemoryRelay::new());
        let coordinator = FakeCordnServer::start(relay.clone());
        let coordinator_pk = coordinator.keys.public_key_hex().to_string();
        Self {
            relay,
            coordinator,
            coordinator_pk,
            dirs: Vec::new(),
        }
    }

    /// A new account that knows the coordinator and has published nothing.
    fn account(&mut self, name: &str) -> Arc<AccountRuntime> {
        let dir = tempfile::tempdir().unwrap();
        let runtime = AccountRuntime::create_identity(
            dir.path(),
            Some(name),
            TransportOverride::Fixed(self.relay.clone()),
        )
        .unwrap();
        runtime
            .add_coordinator(&self.coordinator_pk, Some("Fake"), vec![], true)
            .unwrap();
        self.dirs.push(dir);
        runtime
    }

    /// The same account on another device: restored from a backup, which
    /// carries no key packages.
    fn second_device(&mut self, of: &AccountRuntime) -> Arc<AccountRuntime> {
        let backup = of
            .export_backup_json(Some("pw"), true, "0.1.0-test")
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let runtime = AccountRuntime::restore_backup(
            dir.path(),
            &backup,
            Some("pw"),
            None,
            TransportOverride::Fixed(self.relay.clone()),
        )
        .unwrap();
        runtime
            .add_coordinator(&self.coordinator_pk, Some("Fake"), vec![], true)
            .unwrap();
        self.dirs.push(dir);
        runtime
    }

    /// The references of the key packages the coordinator lists for an
    /// account, the last-resort ones marked with `*`.
    async fn served(&self, account: &AccountRuntime) -> Vec<String> {
        let mut served: Vec<String> = self
            .coordinator
            .key_packages
            .lock()
            .await
            .iter()
            .filter(|k| k.pk == account.pubkey_hex())
            .map(|k| format!("{}{}", if k.last_resort { "*" } else { "" }, k.kp_ref))
            .collect();
        served.sort();
        served
    }
}

fn here(reach: Reachable) -> String {
    match reach {
        Reachable::Here(rec) => rec.kp_ref.clone(),
        Reachable::Elsewhere(theirs) => panic!("served elsewhere: {}", theirs.kp_ref),
    }
}

#[tokio::test]
async fn a_coordinator_is_asked_for_this_accounts_key_packages_and_no_others() {
    let mut world = World::new();
    let alice = world.account("Alice");
    let bob = world.account("Bob");
    let alices = here(
        alice
            .reconcile_key_packages(&world.coordinator_pk)
            .await
            .unwrap(),
    );
    bob.reconcile_key_packages(&world.coordinator_pk)
        .await
        .unwrap();

    let view = alice.key_packages(&world.coordinator_pk).await.unwrap();
    assert_eq!(view.error, None);
    assert!(!view.elsewhere);
    assert_eq!(view.packages.len(), 1, "{view:?}");
    let package = &view.packages[0];
    assert_eq!(package.kp_ref, alices);
    assert!(package.last_resort && package.here && package.published && !package.used);

    // Every list named the one account that asked.
    let lists = world.coordinator.calls_to("kp_list").await;
    assert!(!lists.is_empty());
    for list in &lists {
        let named = list["search"].as_array().expect("a list without `search`");
        assert_eq!(named.len(), 1, "{list}");
        let named = named[0].as_str().unwrap();
        assert!(named == alice.pubkey_hex() || named == bob.pubkey_hex());
    }

    // A coordinator from before `search` answers with everyone's packages,
    // and the account still sees only its own.
    world.coordinator.page_cap.store(0, Ordering::Relaxed);
    let view = alice.key_packages(&world.coordinator_pk).await.unwrap();
    assert_eq!(view.packages.len(), 1, "{view:?}");
    assert_eq!(view.packages[0].kp_ref, alices);
    assert_eq!(
        here(
            alice
                .reconcile_key_packages(&world.coordinator_pk)
                .await
                .unwrap()
        ),
        alices
    );
}

#[tokio::test]
async fn asked_twice_at_once_a_device_makes_one_last_resort_package() {
    // Signing in looks at every coordinator while adding one looks at it
    // too. Each used to find nothing published and make a package, which
    // left the device holding one the coordinator no longer served.
    for _ in 0..20 {
        let mut world = World::new();
        let alice = world.account("Alice");
        let (one, other) = tokio::join!(
            alice.reconcile_key_packages(&world.coordinator_pk),
            alice.reconcile_key_packages(&world.coordinator_pk),
        );
        let (one, other) = (here(one.unwrap()), here(other.unwrap()));
        assert_eq!(one, other);
        assert_eq!(world.served(&alice).await, [format!("*{one}")]);
        let view = alice.key_packages(&world.coordinator_pk).await.unwrap();
        let held: Vec<&str> = view
            .packages
            .iter()
            .filter(|k| k.last_resort)
            .map(|k| k.kp_ref.as_str())
            .collect();
        assert_eq!(held, [one.as_str()]);
    }
}

#[tokio::test]
async fn a_last_resort_package_from_another_device_is_left_alone_until_this_one_takes_over() {
    let mut world = World::new();
    let alice = world.account("Alice");
    let first = here(
        alice
            .reconcile_key_packages(&world.coordinator_pk)
            .await
            .unwrap(),
    );
    let laptop = world.second_device(&alice);

    // The second device finds the first one's package and publishes nothing.
    let found = laptop
        .reconcile_key_packages(&world.coordinator_pk)
        .await
        .unwrap();
    match found {
        Reachable::Elsewhere(theirs) => assert_eq!(theirs.kp_ref, first),
        Reachable::Here(rec) => panic!("published {} over the first device's", rec.kp_ref),
    }
    assert_eq!(world.served(&alice).await, [format!("*{first}")]);
    let view = laptop.key_packages(&world.coordinator_pk).await.unwrap();
    assert!(view.elsewhere);
    assert_eq!(view.packages.len(), 1);
    assert!(!view.packages[0].here && view.packages[0].published);
    // Told to leave it, the device remembers that for this package.
    assert!(!view.elsewhere_left);
    laptop
        .leave_key_package_elsewhere(&world.coordinator_pk, &first)
        .unwrap();
    let view = laptop.key_packages(&world.coordinator_pk).await.unwrap();
    assert!(view.elsewhere && view.elsewhere_left);
    // Asking again changes nothing.
    assert!(
        !laptop
            .reconcile_key_packages(&world.coordinator_pk)
            .await
            .unwrap()
            .is_here()
    );

    // Told to, it takes over: its own package is the one served.
    let second = laptop
        .take_over_last_resort(&world.coordinator_pk)
        .await
        .unwrap()
        .kp_ref
        .clone();
    assert_ne!(second, first);
    assert_eq!(world.served(&alice).await, [format!("*{second}")]);
    let view = laptop.key_packages(&world.coordinator_pk).await.unwrap();
    assert!(!view.elsewhere);
    assert_eq!(
        here(
            laptop
                .reconcile_key_packages(&world.coordinator_pk)
                .await
                .unwrap()
        ),
        second
    );

    // The first device now sees the same from its side, and does not take
    // the place back by itself.
    assert!(
        !alice
            .reconcile_key_packages(&world.coordinator_pk)
            .await
            .unwrap()
            .is_here()
    );
    assert_eq!(world.served(&alice).await, [format!("*{second}")]);
    let view = alice.key_packages(&world.coordinator_pk).await.unwrap();
    assert!(view.elsewhere && !view.elsewhere_left);
    assert_eq!(
        view.packages.len(),
        2,
        "its own, unpublished, and the other"
    );

    // The first device takes the place back with the package it had, which
    // the second was told to leave; a new one it is asked about again.
    let back = alice
        .take_over_last_resort(&world.coordinator_pk)
        .await
        .unwrap()
        .kp_ref
        .clone();
    assert_eq!(back, first);
    let view = laptop.key_packages(&world.coordinator_pk).await.unwrap();
    assert!(view.elsewhere && view.elsewhere_left);
    alice
        .replace_last_resort(&world.coordinator_pk)
        .await
        .unwrap();
    let view = laptop.key_packages(&world.coordinator_pk).await.unwrap();
    assert!(view.elsewhere && !view.elsewhere_left);
}

#[tokio::test]
async fn a_one_use_package_is_made_then_taken_back() {
    let mut world = World::new();
    let alice = world.account("Alice");
    let last_resort = here(
        alice
            .reconcile_key_packages(&world.coordinator_pk)
            .await
            .unwrap(),
    );
    let once = alice
        .publish_key_package(&world.coordinator_pk, false)
        .await
        .unwrap()
        .kp_ref
        .clone();
    assert_eq!(world.served(&alice).await, {
        let mut both = vec![format!("*{last_resort}"), once.clone()];
        both.sort();
        both
    });
    let view = alice.key_packages(&world.coordinator_pk).await.unwrap();
    assert_eq!(view.packages.len(), 2);
    assert_eq!(
        view.packages[0].kp_ref, last_resort,
        "the last-resort one leads"
    );
    assert!(!view.packages[1].last_resort && view.packages[1].published);

    alice
        .remove_key_package(&world.coordinator_pk, &once)
        .await
        .unwrap();
    assert_eq!(world.served(&alice).await, [format!("*{last_resort}")]);
    let view = alice.key_packages(&world.coordinator_pk).await.unwrap();
    assert_eq!(view.packages.len(), 1);

    // One the coordinator no longer lists is still forgotten here, and one
    // that is nowhere is no error.
    let lost = alice
        .publish_key_package(&world.coordinator_pk, false)
        .await
        .unwrap()
        .kp_ref
        .clone();
    world
        .coordinator
        .key_packages
        .lock()
        .await
        .retain(|k| k.kp_ref != lost);
    let view = alice.key_packages(&world.coordinator_pk).await.unwrap();
    assert!(
        view.packages
            .iter()
            .any(|k| k.kp_ref == lost && !k.published)
    );
    alice
        .remove_key_package(&world.coordinator_pk, &lost)
        .await
        .unwrap();
    alice
        .remove_key_package(&world.coordinator_pk, &lost)
        .await
        .unwrap();
    let view = alice.key_packages(&world.coordinator_pk).await.unwrap();
    assert_eq!(view.packages.len(), 1);
}

#[tokio::test]
async fn a_replaced_last_resort_package_still_opens_the_invitations_made_with_it() {
    let mut world = World::new();
    let alice = world.account("Alice");
    let bob = world.account("Bob");
    let old = here(
        alice
            .reconcile_key_packages(&world.coordinator_pk)
            .await
            .unwrap(),
    );
    bob.reconcile_key_packages(&world.coordinator_pk)
        .await
        .unwrap();

    // Bob invites Alice with the package she is about to replace.
    let group = bob
        .create_group(Some(&world.coordinator_pk), "Room", "", vec![], None)
        .await
        .unwrap();
    bob.invite_members(&group.gid, &[alice.pubkey_hex().to_string()])
        .await
        .unwrap();

    let new = alice
        .replace_last_resort(&world.coordinator_pk)
        .await
        .unwrap()
        .kp_ref
        .clone();
    assert_ne!(new, old);
    assert_eq!(world.served(&alice).await, [format!("*{new}")]);
    let view = alice.key_packages(&world.coordinator_pk).await.unwrap();
    assert_eq!(view.packages.len(), 2);
    assert_eq!(view.packages[0].kp_ref, new);
    assert!(view.packages[0].published && view.packages[0].here);
    assert_eq!(view.packages[1].kp_ref, old);
    assert!(!view.packages[1].published && view.packages[1].here);
    assert!(!view.elsewhere);

    alice.poll_inbox().await.unwrap();
    let welcomes = alice.store_pending_welcomes().unwrap();
    assert_eq!(welcomes.len(), 1);
    alice.accept_welcome(&welcomes[0]).await.unwrap();
    assert!(alice.store_group(&group.gid).unwrap().is_some());

    // The new one is the one the next reconcile settles on.
    assert_eq!(
        here(
            alice
                .reconcile_key_packages(&world.coordinator_pk)
                .await
                .unwrap()
        ),
        new
    );
}

#[tokio::test]
async fn signing_out_takes_this_devices_packages_back_and_no_other_devices() {
    let mut world = World::new();
    let alice = world.account("Alice");
    let bob = world.account("Bob");
    let last_resort = here(
        alice
            .reconcile_key_packages(&world.coordinator_pk)
            .await
            .unwrap(),
    );
    alice
        .publish_key_package(&world.coordinator_pk, false)
        .await
        .unwrap();
    let bobs = here(
        bob.reconcile_key_packages(&world.coordinator_pk)
            .await
            .unwrap(),
    );
    assert_eq!(world.served(&alice).await.len(), 2);

    assert_eq!(alice.withdraw_key_packages().await, 2);
    assert!(world.served(&alice).await.is_empty());
    assert_eq!(world.served(&bob).await, [format!("*{bobs}")]);
    assert_eq!(alice.withdraw_key_packages().await, 0, "nothing is left");

    // Signing in again publishes the same last-resort package.
    assert_eq!(
        here(
            alice
                .reconcile_key_packages(&world.coordinator_pk)
                .await
                .unwrap()
        ),
        last_resort
    );
    assert_eq!(world.served(&alice).await, [format!("*{last_resort}")]);

    // A package another device of the account published stays where it is.
    let laptop = world.second_device(&alice);
    assert_eq!(laptop.withdraw_key_packages().await, 0);
    assert_eq!(world.served(&alice).await, [format!("*{last_resort}")]);
}

#[tokio::test]
async fn used_one_use_packages_are_cleared_and_nothing_else() {
    let mut world = World::new();
    let alice = world.account("Alice");
    let bob = world.account("Bob");
    alice
        .reconcile_key_packages(&world.coordinator_pk)
        .await
        .unwrap();
    bob.reconcile_key_packages(&world.coordinator_pk)
        .await
        .unwrap();
    // Alice has a one-use package, which an invitation takes before the
    // last-resort one, and a second that nobody takes.
    let once = alice
        .publish_key_package(&world.coordinator_pk, false)
        .await
        .unwrap()
        .kp_ref
        .clone();
    let group = bob
        .create_group(Some(&world.coordinator_pk), "Room", "", vec![], None)
        .await
        .unwrap();
    bob.invite_members(&group.gid, &[alice.pubkey_hex().to_string()])
        .await
        .unwrap();
    let spare = alice
        .publish_key_package(&world.coordinator_pk, false)
        .await
        .unwrap()
        .kp_ref
        .clone();
    alice.poll_inbox().await.unwrap();
    let welcomes = alice.store_pending_welcomes().unwrap();
    assert_eq!(welcomes.len(), 1);
    assert_eq!(welcomes[0].kp_ref, once);
    alice.accept_welcome(&welcomes[0]).await.unwrap();

    let view = alice.key_packages(&world.coordinator_pk).await.unwrap();
    assert_eq!(view.packages.len(), 3);
    let used = view.packages.last().unwrap();
    assert!(used.kp_ref == once && used.used && !used.published);

    assert_eq!(
        alice
            .clear_used_key_packages(&world.coordinator_pk)
            .unwrap(),
        1
    );
    let view = alice.key_packages(&world.coordinator_pk).await.unwrap();
    assert_eq!(view.packages.len(), 2);
    assert!(
        view.packages
            .iter()
            .any(|k| k.kp_ref == spare && k.published)
    );
    assert!(view.packages.iter().all(|k| !k.used));
}
