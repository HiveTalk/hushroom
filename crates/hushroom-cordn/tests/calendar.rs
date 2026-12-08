//! Calendar events between two members of a group: posting one, answering
//! it, changing it and cancelling it, each read from the other side.

use std::sync::Arc;

use hushroom_cordn::chat::calendar::{DraftTiming, EventCard, EventDraft, Rsvp};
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
