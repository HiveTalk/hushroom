//! Calendar events between two members of a group: posting one, answering
//! it, changing it and cancelling it, each read from the other side.

use std::sync::Arc;

use hushroom_cordn::chat::calendar::{self, DraftTiming, EventCard, EventDraft, Rsvp};
use hushroom_cordn::chat::kinds::{KIND_CALENDAR_RSVP, KIND_CALENDAR_TIME, KIND_DELETION};
use hushroom_cordn::contextvm::client::test_support::{FakeCordnServer, InMemoryRelay};
use hushroom_cordn::runtime::{AccountRuntime, TransportOverride};

fn draft(title: &str, start: i64) -> EventDraft {
    EventDraft {
        title: title.into(),
        description: "Bring snacks.".into(),
        location: "Room 3".into(),
        link: String::new(),
        image: String::new(),
        timing: DraftTiming::Timed {
            start,
            end: Some(start + 3600),
            zone: "Europe/Lisbon".into(),
        },
    }
}

#[tokio::test]
async fn an_event_is_posted_answered_changed_and_cancelled_between_two_members() {
    let relay = Arc::new(InMemoryRelay::new());
    let coord = FakeCordnServer::start(relay.clone());
    let coord_pk = coord.keys.public_key_hex().to_string();
    let dirs: Vec<_> = (0..2).map(|_| tempfile::tempdir().unwrap()).collect();
    let make = |i: usize, name: &str| {
        AccountRuntime::create_identity(
            dirs[i].path(),
            Some(name),
            TransportOverride::Fixed(relay.clone()),
        )
        .unwrap()
    };
    let (alice, bob) = (make(0, "Alice"), make(1, "Bob"));
    for rt in [&alice, &bob] {
        rt.add_coordinator(&coord_pk, Some("Local Fake"), vec![], true)
            .unwrap();
        rt.reconcile_key_packages(&coord_pk).await.unwrap();
    }
    let gid = alice
        .create_group(Some(&coord_pk), "Planning", "", vec![], None)
        .await
        .unwrap()
        .gid;
    alice
        .invite_members(&gid, &[bob.pubkey_hex().to_string()])
        .await
        .unwrap();
    bob.poll_inbox().await.unwrap();
    let welcomes = bob.store_pending_welcomes().unwrap();
    bob.accept_welcome(&welcomes[0]).await.unwrap();
    let unread = |rt: &AccountRuntime| rt.store_group(&gid).unwrap().unwrap().unread_count;
    let only = |rt: &AccountRuntime| -> EventCard {
        let mut cards = rt.calendar(&gid).unwrap();
        assert_eq!(cards.len(), 1);
        cards.remove(0)
    };

    // Alice posts an event; it reaches Bob as one unread message.
    let posted = alice
        .post_event(&gid, &draft("Meetup", 1_798_142_400))
        .await
        .unwrap();
    assert_eq!(posted.kind, KIND_CALENDAR_TIME);
    assert_eq!(posted.content, "Bring snacks.");
    bob.catch_up_group(&gid).await.unwrap();
    assert_eq!(unread(&bob), 1);
    let card = only(&bob);
    assert_eq!(card.id, posted.event_id);
    assert_eq!(card.author, alice.pubkey_hex());
    assert_eq!(card.definition.title, "Meetup");
    assert_eq!(card.definition.location, "Room 3");
    assert!(!card.cancelled && !card.revised);
    assert_eq!(card.my_status, None);
    let coordinate = card.coordinate.clone();

    // Bob answers, twice; the second stands, and neither is unread news.
    let answered = bob
        .answer_event(&gid, &coordinate, Rsvp::Tentative)
        .await
        .unwrap();
    assert_eq!(answered.kind, KIND_CALENDAR_RSVP);
    bob.answer_event(&gid, &coordinate, Rsvp::Accepted)
        .await
        .unwrap();
    alice
        .answer_event(&gid, &coordinate, Rsvp::Accepted)
        .await
        .unwrap();
    alice.catch_up_group(&gid).await.unwrap();
    assert_eq!(unread(&alice), 0);
    let card = only(&alice);
    let going: Vec<&str> = card.going.iter().map(|a| a.pubkey.as_str()).collect();
    assert_eq!(going.len(), 2);
    for rt in [&alice, &bob] {
        assert!(going.contains(&rt.pubkey_hex().as_str()));
    }
    assert!(card.maybe.is_empty());
    assert_eq!(card.my_status, Some(Rsvp::Accepted));

    // Only its author changes or cancels it.
    let refused = bob
        .revise_event(&gid, &coordinate, &draft("Bob's meetup", 1_798_142_400))
        .await
        .unwrap_err();
    assert!(
        refused.to_string().contains("Only the person who posted"),
        "{refused}"
    );
    assert!(bob.cancel_event(&gid, &coordinate).await.is_err());
    assert!(
        alice
            .answer_event(&gid, "31923:00:nothing", Rsvp::Declined)
            .await
            .is_err()
    );

    // Alice moves it. The address stays, and the answers with it.
    let revised = alice
        .revise_event(&gid, &coordinate, &draft("Meetup, moved", 1_798_228_800))
        .await
        .unwrap();
    bob.catch_up_group(&gid).await.unwrap();
    let card = only(&bob);
    assert_eq!(card.coordinate, coordinate);
    assert_eq!(card.id, revised.event_id);
    assert_eq!(card.definition.title, "Meetup, moved");
    assert_eq!(card.definition.start, 1_798_228_800);
    assert!(card.revised);
    assert_eq!(card.revision_ids.len(), 2);
    assert_eq!(card.going.len(), 2);
    // It cannot become an all-day event: that would be another address.
    let mut all_day = draft("Meetup", 1);
    all_day.timing = DraftTiming::AllDay {
        first: "2026-12-24".into(),
        last: None,
    };
    let refused = alice
        .revise_event(&gid, &coordinate, &all_day)
        .await
        .unwrap_err();
    assert!(
        refused.to_string().contains("stays all-day or timed"),
        "{refused}"
    );

    // Alice cancels it. Both see it cancelled, nobody can answer it, and
    // the cancellation is not unread news either.
    let before = unread(&bob);
    let cancelled = alice.cancel_event(&gid, &coordinate).await.unwrap();
    assert_eq!(cancelled.kind, KIND_DELETION);
    bob.catch_up_group(&gid).await.unwrap();
    assert_eq!(unread(&bob), before);
    for rt in [&alice, &bob] {
        let card = only(rt);
        assert!(card.cancelled);
        assert_eq!(card.going.len(), 2, "answers outlive a cancellation");
    }
    let refused = bob
        .answer_event(&gid, &coordinate, Rsvp::Declined)
        .await
        .unwrap_err();
    assert!(refused.to_string().contains("cancelled"), "{refused}");

    // Changed again, it is an event again.
    alice
        .revise_event(&gid, &coordinate, &draft("Meetup, back on", 1_798_228_800))
        .await
        .unwrap();
    bob.catch_up_group(&gid).await.unwrap();
    let card = only(&bob);
    assert!(!card.cancelled);
    assert_eq!(card.definition.title, "Meetup, back on");

    // A draft another client would refuse is refused before anything is sent.
    let sent = coord.calls_to("msg_post").await.len();
    let mut bad = draft("Meetup", 1_798_142_400);
    bad.link = "javascript:alert(1)".into();
    assert!(alice.post_event(&gid, &bad).await.is_err());
    assert_eq!(coord.calls_to("msg_post").await.len(), sent);
}

/// Another of the account's devices, or the web client in a browser whose
/// clock is fast, may have written the version that stands. The later of
/// two by their own clocks wins, so a change made here has to be stamped
/// after it, or it would be sent and never shown.
#[tokio::test]
async fn a_change_made_here_replaces_one_stamped_by_a_clock_that_is_ahead() {
    let relay = Arc::new(InMemoryRelay::new());
    let coord = FakeCordnServer::start(relay.clone());
    let coord_pk = coord.keys.public_key_hex().to_string();
    let dir = tempfile::tempdir().unwrap();
    let alice = AccountRuntime::create_identity(
        dir.path(),
        Some("Alice"),
        TransportOverride::Fixed(relay.clone()),
    )
    .unwrap();
    alice
        .add_coordinator(&coord_pk, Some("Local Fake"), vec![], true)
        .unwrap();
    alice.reconcile_key_packages(&coord_pk).await.unwrap();
    let gid = alice
        .create_group(Some(&coord_pk), "Planning", "", vec![], None)
        .await
        .unwrap()
        .gid;
    let only = |rt: &AccountRuntime| -> EventCard {
        let mut cards = rt.calendar(&gid).unwrap();
        assert_eq!(cards.len(), 1);
        cards.remove(0)
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let ahead = now + 7_200;

    // The event and an answer to it, both from a clock two hours fast.
    let (kind, content, tags) =
        calendar::event_message("meetup", &draft("Meetup", 2_000_000_000)).unwrap();
    alice
        .send_envelope_after(&gid, kind, &content, tags, Some(ahead))
        .await
        .unwrap();
    let card = only(&alice);
    assert!(card.created_at > ahead);
    alice
        .send_envelope_after(
            &gid,
            KIND_CALENDAR_RSVP,
            "",
            calendar::rsvp_tags(&card.target(), Rsvp::Declined),
            Some(ahead),
        )
        .await
        .unwrap();
    assert_eq!(only(&alice).my_status, Some(Rsvp::Declined));

    // Changed and answered again by this device's clock: both stand.
    alice
        .revise_event(
            &gid,
            &card.coordinate,
            &draft("Meetup, moved", 2_000_003_600),
        )
        .await
        .unwrap();
    let changed = only(&alice);
    assert_eq!(changed.definition.title, "Meetup, moved");
    assert!(changed.created_at > card.created_at);
    alice
        .answer_event(&gid, &card.coordinate, Rsvp::Accepted)
        .await
        .unwrap();
    assert_eq!(only(&alice).my_status, Some(Rsvp::Accepted));
    // And once more, after the answer that was itself stamped ahead.
    alice
        .answer_event(&gid, &card.coordinate, Rsvp::Tentative)
        .await
        .unwrap();
    assert_eq!(only(&alice).my_status, Some(Rsvp::Tentative));
}
