use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use super::*;
use crate::{
    backend::Backend,
    chat::{Direction, History, RoomIndex, CordnCommand, CordnStart, Start},
    runtime::BackgroundRuntime,
    cordn_chat,
};
use tokio::sync::mpsc::UnboundedReceiver;
use hushroom_cordn::{
    chat::kinds::{KIND_REACTION, KIND_TEXT},
    contextvm::client::test_support::{FakeCordnServer, InMemoryRelay},
    instance,
    runtime::{AccountRuntime, TransportOverride},
    store::{CordnStore, MessageRecord},
};

#[tokio::test]
async fn a_busy_channel_reopens_at_the_first_unread_row_until_scrolled_to_the_end() {
    let dir = tempfile::tempdir().unwrap();
    let relay = Arc::new(InMemoryRelay::new());
    let server = FakeCordnServer::start(relay.clone());
    let pk = server.keys.public_key_hex();
    let rt = AccountRuntime::create_identity(dir.path(), None, TransportOverride::Fixed(relay)).unwrap();
    rt.add_coordinator(pk, None, vec![], true).unwrap();
    let mut group = rt.create_group(Some(pk), "Busy", "", vec![], None).await.unwrap();
    let room = cordn_chat::room_id(&group.gid);
    // The receipt falls on a folded reaction. This backlog is larger
    // than even the 3,000-record opening cap.
    let rows: Vec<_> = (1..=3352).map(|cursor| MessageRecord {
        gid: group.gid.clone(),
        cursor,
        event_id: cursor.to_string(),
        sender: pk.to_owned(),
        kind: if cursor == 2 { KIND_REACTION } else { KIND_TEXT },
        created_at: cursor,
        at_ms: cursor * 1000,
        direction: "inbound".into(),
        content: "hello".into(),
        tags: vec![],
        media_key: None,
    }).collect();
    group.last_cursor = 3352;
    group.last_read_cursor = 2;
    group.unread_count = 3350;
    let store = CordnStore::open(dir.path()).unwrap();
    store.insert_messages(&rows).unwrap();
    store.save_group(&group).unwrap();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let mut backend = cordn_chat::Cordn::connect(rt.clone(), &tx).await;
    let mut app = Application::default();
    let mut drain = |app: &mut Application| {
        while let Ok(event) = rx.try_recv() {
            app.apply(event);
        }
    };
    drain(&mut app);
    for (first, last_read) in [(3, 2), (501, 500)] {
        app.dispatch(Action::Open(room.clone()));
        backend.command(Command::Open(room.clone()), &tx).await;
        drain(&mut app);
        assert_eq!(app.state.first_unread, Some(format!("s:{first}")));
        assert_eq!(store.group_info(&group.gid).unwrap().unwrap().last_read_cursor, last_read);
        assert!(!app.state.caught_up);
        let at_end = first == 501;
        if !at_end {
            assert!(app.state.detached);
            let last = app.state.messages.last().unwrap().item.clone();
            for effect in app.set_visible_messages(vec![last], true, None) {
                if let Effect::Backend(cmd) = effect {
                    backend.command(cmd, &tx).await;
                }
            }
            drain(&mut app);
            assert!(app.state.message("s:500").is_some());
            assert!(!app.state.caught_up, "a page end isn't the channel end");
        }
        let past = (!at_end).then(|| "s:500".to_owned());
        let visible = if at_end { "s:3352" } else { "s:501" };
        for effect in app.set_visible_messages(vec![visible.to_owned()], at_end, past) {
            if let Effect::Backend(cmd) = effect {
                backend.command(cmd, &tx).await;
            }
        }
        drain(&mut app);
        assert_eq!(app.state.caught_up, at_end);
    }
    assert_eq!(app.state.unread_jump, 2);
    assert_eq!(store.group_info(&group.gid).unwrap().unwrap().unread_count, 0);
}

fn pump_until(
    app: &mut Application,
    backend: &Backend,
    events: &mut UnboundedReceiver<Event>,
    predicate: impl Fn(&Application) -> bool,
    what: &str,
) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !predicate(app) {
        if Instant::now() >= deadline {
            panic!("timed out waiting for: {what}");
        }
        while let Ok(ev) = events.try_recv() {
            let effects = app.apply(ev);
            for effect in effects {
                if let Effect::Backend(cmd) = effect {
                    let _ = backend.send(cmd);
                }
            }
        }
        if !predicate(app) {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

fn dispatch_to_backend(app: &mut Application, backend: &Backend, action: Action) {
    let effects = app.dispatch(action);
    for effect in effects {
        if let Effect::Backend(cmd) = effect {
            let _ = backend.send(cmd);
        }
    }
}

fn start_with_app(
    runtime: Arc<BackgroundRuntime>,
    dir: &std::path::Path,
    start_action: Action,
    relay: Arc<InMemoryRelay>,
) -> (Application, Backend, UnboundedReceiver<Event>) {
    let mut app = Application::default();
    let effects = app.dispatch(start_action);
    let start = effects
        .into_iter()
        .find_map(|e| match e {
            Effect::Start(s) => Some(s),
            _ => None,
        })
        .expect("Action::CordnStart emits Effect::Start");
    let (backend, mut events) = Backend::start_with_cordn_transport(
        runtime,
        dir.to_path_buf(),
        start,
        TransportOverride::Fixed(relay),
    );
    pump_until(
        &mut app,
        &backend,
        &mut events,
        |a| a.state.cordn.is_some() && a.state.account.is_some(),
        "initial staircase connection",
    );
    (app, backend, events)
}

#[test]
fn cordn_application_dispatch_and_events() {
    let mut app = Application::default();
    let effects = app.dispatch(Action::CordnStart(CordnStart::CreateIdentity {
        display_name: "Alice".into(),
    }));
    assert_eq!(
        app.state.notice.as_deref(),
        Some("Connecting to Cordn...")
    );
    assert!(matches!(
        effects.as_slice(),
        [Effect::Start(Start::Cordn(
            CordnStart::CreateIdentity { display_name }
        ))] if display_name == "Alice"
    ));

    let npub = "npub180cvv07tjdrrgpa0j7j7tmnyl2yr6yr7l8j4s3evf6u64th6gkwsyjh6w6";
    let pk_hex = "3bf0c63fcb93463407af97a5e5ee64fa883d107ef9e558472c4eb9aaaefa459d";
    let bob_pk = "e4b2c63fcb93463407af97a5e5ee64fa883d107ef9e558472c4eb9aaaefa459d";
    let bob_npub = hushroom_cordn::nostr::bech32::encode_npub(bob_pk).unwrap();
    app.apply(Event::Connected {
        user: npub.into(),
        trusted: true,
        storage: "encrypted",
    });
    app.apply(Event::Sync(true));
    app.apply(Event::Cordn(chat::CordnSnapshot {
        pubkey_hex: pk_hex.into(),
        npub: npub.into(),
        own_display_name: "Alice".into(),
        default_group_link: instance::active().welcome_group_link.into(),
        ..Default::default()
    }));
    assert_eq!(app.state.account_name.as_deref(), Some("Alice"));
    assert!(!app.state.can_message(npub));
    assert!(!app.state.can_message(pk_hex));
    assert!(app.state.can_message(&bob_npub));
    assert!(app.state.can_message(&format!("NOSTR:{bob_npub}")));
    assert!(app.state.can_message(bob_pk));

    let room_id = cordn_chat::room_id("0011223344556677");
    let coord_pk = "11223344556677889900aabbccddeeff11223344556677889900aabbccddeeff";
    let server_id = cordn_chat::server_id(coord_pk);
    app.apply(Event::Rooms(RoomIndex {
        rooms: vec![ChatRoom {
            id: room_id.clone(),
            network: Network::Cordn,
            capabilities: Network::Cordn.capabilities(),
            name: "Builders".into(),
            direct: false,
            encrypted: true,
            reacts: Reacts::Any,
            ..preview::preview_room(&room_id, "Builders", false, 3)
        }],
        servers: vec![ChatServer {
            id: server_id.clone(),
            name: "Relay Coord".into(),
            channels: vec![room_id.clone()],
            discord: false,
            ..Default::default()
        }],
    }));
    app.dispatch(Action::Navigate(Navigation::Server(server_id)));
    app.dispatch(Action::SelectRoom(room_id.clone()));
    app.apply(Event::HistoryLoaded {
        room: room_id.clone(),
        direction: Direction::Latest,
        history: History::Loaded {
            start: true,
            present: true,
        },
    });
    app.apply(Event::Timeline {
        room: room_id.clone(),
        messages: Vec::new(),
    });
    assert!(app.can_create_polls());

    let pin_effects = app.dispatch(Action::ShowPins(true));
    assert!(matches!(
        pin_effects.as_slice(),
        [Effect::Backend(Command::Cordn(CordnCommand::Pins { room }))] if *room == room_id
    ));

    app.dispatch(Action::OpenJoinServer);
    assert!(app.state.join.is_some());
    let join_effects = app.dispatch(Action::FindInvite(instance::active().welcome_group_link.into()));
    assert!(app.state.join.is_none());
    assert!(matches!(
        join_effects.as_slice(),
        [Effect::Backend(Command::Cordn(CordnCommand::JoinByLink { link }))] if link == instance::active().welcome_group_link
    ));

    app.apply(Event::LoggedOut);
    assert!(app.state.cordn.is_none());
    assert!(app.state.account.is_none());
}

#[test]
fn a_cordn_card_shows_the_nostr_profile_and_asks_for_the_groups_in_common() {
    let own = "3bf0c63fcb93463407af97a5e5ee64fa883d107ef9e558472c4eb9aaaefa459d";
    let bob = "e4b2c63fcb93463407af97a5e5ee64fa883d107ef9e558472c4eb9aaaefa459d";
    let builders = cordn_chat::room_id("aa");
    let dm = cordn_chat::room_id("bb");
    let quiet = cordn_chat::room_id("cc");
    let card = |banner: &str| chat::CordnProfileCard {
        about: "Builds things.".into(),
        nip05: Some("bob@example.com".into()),
        banner: Some(banner.into()),
    };
    let snapshot = |banner: &str| chat::CordnSnapshot {
        pubkey_hex: own.into(),
        contacts: vec![chat::Contact {
            id: bob.into(),
            name: "Bob".into(),
            avatar: None,
            detail: "npub1bob".into(),
            discord: false,
        }],
        profile_cards: [(bob.to_owned(), card(banner))].into(),
        room_descriptions: [(builders.clone(), " Making things. ".to_owned())].into(),
        room_details: [(
            builders.clone(),
            chat::CordnRoomDetails {
                icon: Some("🔨".into()),
                picture: Some("https://example.com/builders.png".into()),
                ..Default::default()
            },
        )]
        .into(),
        ..Default::default()
    };
    let mut app = Application::default();
    app.apply(Event::Connected {
        user: "npub1own".into(),
        trusted: true,
        storage: "encrypted",
    });
    app.apply(Event::Sync(true));
    app.apply(Event::Cordn(snapshot("https://example.com/a.png")));
    app.apply(Event::Rooms(RoomIndex {
        rooms: vec![
            preview::preview_room(&builders, "Builders", false, 3),
            ChatRoom {
                person: Some(bob.into()),
                ..preview::preview_room(&dm, "Bob", true, 2)
            },
            preview::preview_room(&quiet, "Quiet", false, 5),
        ],
        servers: vec![],
    }));

    let effects = app.dispatch(Action::ShowProfile {
        user: bob.into(),
        large: false,
    });
    let looked_up = |effects: &[Effect]| {
        effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::Backend(Command::Cordn(CordnCommand::LookUpPerson { pubkey })) => {
                    Some(pubkey.clone())
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(looked_up(&effects), [bob]);
    // Its banner is fetched like an avatar.
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Backend(Command::Pictures(urls)) if urls.iter().any(|u| u == "https://example.com/a.png")
    )));
    let view = app.state.profile.as_ref().expect("a card");
    assert_eq!(view.profile.name, "Bob");
    assert_eq!(view.profile.bio, "Builds things.");
    assert_eq!(view.profile.nip05.as_deref(), Some("bob@example.com"));
    assert_eq!(view.profile.banner.as_deref(), Some("https://example.com/a.png"));
    assert_eq!(view.groups, None);

    // Someone else's answer is not theirs.
    app.apply(Event::CommonGroups {
        person: own.into(),
        rooms: vec![builders.clone()],
    });
    assert_eq!(app.state.profile.as_ref().unwrap().groups, None);

    // Theirs lists the groups in the room list's order, without the DM and
    // a room that isn't listed.
    let effects = app.apply(Event::CommonGroups {
        person: bob.to_ascii_uppercase(),
        rooms: vec![quiet.clone(), dm.clone(), "cordn:gone".into(), builders.clone()],
    });
    // The groups' pictures are fetched with the card's.
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Backend(Command::Pictures(urls)) if urls.iter().any(|u| u == "https://example.com/builders.png")
    )));
    let groups = app.state.profile.as_ref().unwrap().groups.clone().unwrap();
    assert_eq!(
        groups,
        [
            CommonGroup {
                room: builders.clone(),
                name: "Builders".into(),
                description: "Making things.".into(),
                picture: Some("https://example.com/builders.png".into()),
                mark: Some("🔨".into()),
                voice: false,
            },
            CommonGroup {
                room: quiet.clone(),
                name: "Quiet".into(),
                ..Default::default()
            },
        ]
    );

    // A profile fetched since shows on the open card.
    app.apply(Event::Cordn(snapshot("https://example.com/b.png")));
    let view = app.state.profile.as_ref().unwrap();
    assert_eq!(view.profile.banner.as_deref(), Some("https://example.com/b.png"));
    assert_eq!(view.groups.as_ref().map(Vec::len), Some(2));

    // Your own card doesn't ask which groups you share with yourself.
    let effects = app.dispatch(Action::ShowProfile {
        user: own.into(),
        large: false,
    });
    assert!(looked_up(&effects).is_empty());
}

#[test]
fn an_admin_renames_a_dm_and_its_field_starts_from_its_own_name() {
    let own = "3bf0c63fcb93463407af97a5e5ee64fa883d107ef9e558472c4eb9aaaefa459d";
    // Listed under the other person's name: it has none of its own.
    let unnamed = cordn_chat::room_id("aa");
    // Renamed on cordn.net or here.
    let renamed = cordn_chat::room_id("bb");
    // A DM someone else made, where this account is no admin.
    let theirs = cordn_chat::room_id("cc");
    let group = cordn_chat::room_id("dd");
    let mut app = Application::default();
    app.apply(Event::Connected {
        user: "npub1own".into(),
        trusted: true,
        storage: "encrypted",
    });
    app.apply(Event::Sync(true));
    app.apply(Event::Cordn(chat::CordnSnapshot {
        pubkey_hex: own.into(),
        admin_rooms: [unnamed.clone(), renamed.clone(), group.clone()].into(),
        room_details: [(
            renamed.clone(),
            chat::CordnRoomDetails {
                own_name: Some("Weekend plans".into()),
                ..Default::default()
            },
        )]
        .into(),
        ..Default::default()
    }));
    app.apply(Event::Rooms(RoomIndex {
        rooms: vec![
            preview::preview_room(&unnamed, "Bob", true, 2),
            preview::preview_room(&renamed, "Weekend plans", true, 2),
            preview::preview_room(&theirs, "Carol", true, 2),
            preview::preview_room(&group, "Builders", false, 3),
        ],
        servers: vec![],
    }));

    // Rename is offered on a DM as on a group, to an admin of it only; a DM
    // still has no invite.
    assert!(app.menu_choices(&unnamed).contains(&MenuChoice::EditChannel));
    assert!(app.menu_choices(&renamed).contains(&MenuChoice::EditChannel));
    assert!(!app.menu_choices(&theirs).contains(&MenuChoice::EditChannel));
    assert!(!app.menu_choices(&unnamed).contains(&MenuChoice::Invite));
    assert!(app.menu_choices(&group).contains(&MenuChoice::EditChannel));
    app.dispatch(Action::AskChannel(ChannelAsk::Edit(theirs.clone())));
    assert!(app.state.channel_dialog.is_none());

    // An unnamed DM's field starts empty, not with the other person's name,
    // so saving it unchanged leaves it named after them.
    app.dispatch(Action::AskChannel(ChannelAsk::Edit(unnamed.clone())));
    let dialog = app.state.channel_dialog.as_ref().expect("the rename dialog");
    assert_eq!(dialog.name, "");
    assert_eq!(dialog.settings.as_ref().map(|s| s.name.as_str()), Some(""));
    let cleared = app.dispatch(Action::SaveChannel {
        kind: chat::ChannelKind::Text,
        settings: chat::ChannelSettings::default(),
    });
    assert!(matches!(
        cleared.as_slice(),
        [Effect::Backend(Command::Cordn(CordnCommand::UpdateGroupMetadata { room, name: Some(name), .. }))]
            if *room == unnamed && name.is_empty()
    ));

    // A renamed DM's field starts with its name.
    app.dispatch(Action::OpenChannelSettings(renamed.clone()));
    let dialog = app.state.channel_dialog.as_ref().expect("the rename dialog");
    assert_eq!(dialog.name, "Weekend plans");
    let saved = app.dispatch(Action::SaveChannel {
        kind: chat::ChannelKind::Text,
        settings: chat::ChannelSettings {
            name: "Road trip".into(),
            ..Default::default()
        },
    });
    assert!(matches!(
        saved.as_slice(),
        [Effect::Backend(Command::Cordn(CordnCommand::UpdateGroupMetadata { room, name: Some(name), .. }))]
            if *room == renamed && name == "Road trip"
    ));

    // A group still needs a name.
    app.dispatch(Action::AskChannel(ChannelAsk::Edit(group.clone())));
    assert_eq!(app.state.channel_dialog.as_ref().unwrap().name, "Builders");
    let refused = app.dispatch(Action::SaveChannel {
        kind: chat::ChannelKind::Text,
        settings: chat::ChannelSettings::default(),
    });
    assert!(refused.is_empty());
    assert!(app.state.channel_dialog.as_ref().unwrap().error.is_some());
}

#[test]
fn a_larger_decode_of_a_picture_that_is_gone_is_answered_with_none() {
    // The viewer waits for each answer before it asks again, so one for a
    // message the backend doesn't have must still come.
    let runtime = Arc::new(BackgroundRuntime::new().unwrap());
    let relay = Arc::new(InMemoryRelay::new());
    let dir = tempfile::tempdir().unwrap();
    let (mut app, backend, mut events) = start_with_app(
        runtime,
        dir.path(),
        Action::CordnStart(CordnStart::CreateIdentity {
            display_name: "Alice".into(),
        }),
        relay,
    );
    let _ = backend.send(Command::SharpImage {
        room: "c:gone".into(),
        item: "e:gone".into(),
        index: 0,
        side: 2048,
    });
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        assert!(Instant::now() < deadline, "no answer to a larger decode");
        match events.try_recv() {
            Ok(Event::SharpImage {
                room,
                item,
                index,
                side,
                picture,
            }) => {
                assert_eq!((room.as_str(), item.as_str(), index, side), ("c:gone", "e:gone", 0, 2048));
                assert!(picture.is_none());
                break;
            }
            Ok(event) => {
                app.apply(event);
            }
            Err(_) => std::thread::sleep(Duration::from_millis(10)),
        }
    }
}

#[test]
fn cordn_backend_two_party_e2e_flow_and_backup_restore() {
    let runtime = Arc::new(BackgroundRuntime::new().unwrap());
    let relay = Arc::new(InMemoryRelay::new());
    let server = runtime.block_on(async { FakeCordnServer::start(relay.clone()) });
    let coord_pk = server.keys.public_key_hex().to_string();

    let alice_dir = tempfile::tempdir().unwrap();
    let bob_dir = tempfile::tempdir().unwrap();

    let (mut alice, alice_backend, mut alice_events) = start_with_app(
        runtime.clone(),
        alice_dir.path(),
        Action::CordnStart(CordnStart::CreateIdentity {
            display_name: "Alice".into(),
        }),
        relay.clone(),
    );
    let (mut bob, bob_backend, mut bob_events) = start_with_app(
        runtime.clone(),
        bob_dir.path(),
        Action::CordnStart(CordnStart::CreateIdentity {
            display_name: "Bob".into(),
        }),
        relay.clone(),
    );

    // Add coordinator on both sides and publish KeyPackages.
    for (app, backend, ev, who) in [
        (&mut alice, &alice_backend, &mut alice_events, "alice"),
        (&mut bob, &bob_backend, &mut bob_events, "bob"),
    ] {
        dispatch_to_backend(
            app,
            backend,
            Action::Cordn(CordnCommand::AddCoordinator {
                pubkey: coord_pk.clone(),
                label: "Fake Coordinator".into(),
                relays: vec!["wss://relay.local".into()],
                is_default: true,
            }),
        );
        pump_until(
            app,
            backend,
            ev,
            |a| {
                a.state
                    .cordn
                    .as_ref()
                    .is_some_and(|s| s.coordinators.len() == 1)
            },
            &format!("{who} coordinator added"),
        );
        dispatch_to_backend(app, backend, Action::RetrySync);
    }

    let coord_server = cordn_chat::server_id(&coord_pk);
    assert!(
        alice.state.servers.iter().any(|s| s.id == coord_server && s.channels.is_empty()),
        "empty coordinator appears as a server on the rail"
    );

    // Seed each side's Nostr kind-0 profile in the peer's local SQLite cache.
    {
        use hushroom_cordn::{nostr::profiles::ProfileDetails, store::CordnStore};
        let alice_pk = alice.state.cordn.as_ref().unwrap().pubkey_hex.clone();
        let bob_pk = bob.state.cordn.as_ref().unwrap().pubkey_hex.clone();
        CordnStore::open(&cordn_chat::account_dir(alice_dir.path(), &alice_pk).unwrap())
            .unwrap()
            .upsert_profile(
                &bob_pk,
                &ProfileDetails {
                    display_name: Some("Bob".into()),
                    ..Default::default()
                },
                1,
            )
            .unwrap();
        CordnStore::open(&cordn_chat::account_dir(bob_dir.path(), &bob_pk).unwrap())
            .unwrap()
            .upsert_profile(
                &alice_pk,
                &ProfileDetails {
                    display_name: Some("Alice".into()),
                    ..Default::default()
                },
                1,
            )
            .unwrap();
    }

    // Ensure Bob's key package reached FakeCordnServer before Alice approves later.
    let deadline = Instant::now() + Duration::from_secs(10);
    while runtime.block_on(async { server.key_packages.lock().await.len() }) < 2 {
        assert!(Instant::now() < deadline, "timed out waiting for KeyPackages");
        std::thread::sleep(Duration::from_millis(15));
    }

    // Alice creates group & generates cordn1... link.
    dispatch_to_backend(
        &mut alice,
        &alice_backend,
        Action::Cordn(CordnCommand::CreateGroup {
            name: "Builders".into(),
            description: "MLS test group".into(),
            coordinator: Some(coord_pk.clone()),
            voice: false,
            icon: None,
            picture: None,
            members: Vec::new(),
            admins: Vec::new(),
        }),
    );
    pump_until(
        &mut alice,
        &alice_backend,
        &mut alice_events,
        |a| a.state.rooms.iter().any(|r| r.name == "Builders"),
        "alice group created",
    );
    let alice_room = alice
        .state
        .rooms
        .iter()
        .find(|r| r.name == "Builders")
        .unwrap()
        .id
        .clone();

    dispatch_to_backend(
        &mut alice,
        &alice_backend,
        Action::Cordn(CordnCommand::ShareInviteLink {
            room: alice_room.clone(),
            web_link: false,
        }),
    );
    pump_until(
        &mut alice,
        &alice_backend,
        &mut alice_events,
        |a| {
            a.state
                .cordn
                .as_ref()
                .and_then(|s| s.group_links.get(&alice_room))
                .is_some()
        },
        "alice invite link generated",
    );
    let invite_link = alice
        .state
        .cordn
        .as_ref()
        .unwrap()
        .group_links
        .get(&alice_room)
        .unwrap()
        .clone();
    assert!(invite_link.starts_with("cordn1"));

    // Bob requests join via JoinDialog (`Action::FindInvite`).
    bob.dispatch(Action::OpenJoinServer);
    dispatch_to_backend(&mut bob, &bob_backend, Action::FindInvite(invite_link));

    // Wait for JoinRecord to hit coordinator, then Alice polls inbox & approves.
    let deadline = Instant::now() + Duration::from_secs(10);
    while runtime.block_on(async { server.joins.lock().await.is_empty() }) {
        assert!(Instant::now() < deadline, "timed out waiting for join request at coordinator");
        std::thread::sleep(Duration::from_millis(15));
    }

    dispatch_to_backend(
        &mut alice,
        &alice_backend,
        Action::Cordn(CordnCommand::PollInbox),
    );
    pump_until(
        &mut alice,
        &alice_backend,
        &mut alice_events,
        |a| {
            a.state
                .cordn
                .as_ref()
                .is_some_and(|s| !s.join_requests.is_empty())
        },
        "alice receives bob join request",
    );
    let req = alice.state.cordn.as_ref().unwrap().join_requests[0].clone();
    dispatch_to_backend(
        &mut alice,
        &alice_backend,
        Action::Cordn(CordnCommand::ApproveJoinRequest {
            gid: req.gid,
            requester_pk: req.requester_pk,
        }),
    );

    // Wait for Welcome at coordinator, then Bob polls inbox: the welcome
    // his link request was waiting on opens the room by itself.
    let deadline = Instant::now() + Duration::from_secs(10);
    while runtime.block_on(async { server.welcomes.lock().await.is_empty() }) {
        assert!(Instant::now() < deadline, "timed out waiting for welcome at coordinator");
        std::thread::sleep(Duration::from_millis(15));
    }

    dispatch_to_backend(
        &mut bob,
        &bob_backend,
        Action::Cordn(CordnCommand::PollInbox),
    );
    pump_until(
        &mut bob,
        &bob_backend,
        &mut bob_events,
        // Two members make it a DM; as on cordn.net, it keeps the name
        // the group was given rather than being named after Alice.
        |b| b.state.rooms.iter().any(|r| r.direct && r.name == "Builders"),
        "bob joined the 2-member DM by its name",
    );
    let bob_room = bob
        .state
        .rooms
        .iter()
        .find(|r| r.id == alice_room)
        .unwrap()
        .id
        .clone();
    assert_eq!(alice_room, bob_room);

    // Wait for Alice to see Bob join (now a 2-member DM), then open DM on both.
    dispatch_to_backend(&mut alice, &alice_backend, Action::RetrySync);
    pump_until(
        &mut alice,
        &alice_backend,
        &mut alice_events,
        |a| a.state.rooms.iter().any(|r| r.id == alice_room && r.direct && r.name == "Builders"),
        "alice sees the 2-member DM by its name",
    );

    // Bob's card asks Alice's backend which groups they share: it finds
    // their group from its member list, and the card leaves it out as the
    // DM it is.
    let bob_pk = bob.state.cordn.as_ref().unwrap().pubkey_hex.clone();
    dispatch_to_backend(
        &mut alice,
        &alice_backend,
        Action::ShowProfile {
            user: bob_pk.clone(),
            large: false,
        },
    );
    let deadline = Instant::now() + Duration::from_secs(15);
    let shared = loop {
        assert!(Instant::now() < deadline, "timed out waiting for CommonGroups");
        match alice_events.try_recv() {
            Ok(Event::CommonGroups { person, rooms }) => {
                assert_eq!(person, bob_pk);
                let event = Event::CommonGroups {
                    person,
                    rooms: rooms.clone(),
                };
                alice.apply(event);
                break rooms;
            }
            Ok(event) => {
                for effect in alice.apply(event) {
                    if let Effect::Backend(cmd) = effect {
                        let _ = alice_backend.send(cmd);
                    }
                }
            }
            Err(_) => std::thread::sleep(Duration::from_millis(10)),
        }
    };
    assert_eq!(shared, [alice_room.clone()]);
    let card = alice.state.profile.take().expect("bob's card");
    assert_eq!(card.groups, Some(vec![]));
    alice.dispatch(Action::Navigate(Navigation::DirectMessages));
    dispatch_to_backend(&mut alice, &alice_backend, Action::SelectRoom(alice_room.clone()));
    pump_until(
        &mut alice,
        &alice_backend,
        &mut alice_events,
        |a| a.state.room_ready && a.state.selected.as_deref() == Some(&alice_room),
        "alice room ready",
    );
    bob.dispatch(Action::Navigate(Navigation::DirectMessages));
    dispatch_to_backend(&mut bob, &bob_backend, Action::SelectRoom(bob_room.clone()));
    pump_until(
        &mut bob,
        &bob_backend,
        &mut bob_events,
        |b| b.state.room_ready && b.state.selected.as_deref() == Some(&bob_room),
        "bob room ready",
    );

    // Alice sends a message, edits, reacts, pins, and creates a poll.
    alice.dispatch(Action::SetDraft("Hello Bob".into()));
    dispatch_to_backend(&mut alice, &alice_backend, Action::Send);
    pump_until(
        &mut alice,
        &alice_backend,
        &mut alice_events,
        |a| a.state.messages.iter().any(|m| m.body == "Hello Bob"),
        "alice sees Hello Bob",
    );
    // It shows at once, as sending; the coordinator's answer confirms it, and
    // only then does the model take another send or an edit.
    pump_until(
        &mut alice,
        &alice_backend,
        &mut alice_events,
        |a| {
            a.state.sending.is_empty()
                && a.state.messages.iter().any(|m| {
                    m.body == "Hello Bob" && m.delivery == crate::chat::Delivery::Sent
                })
        },
        "alice's Hello Bob is confirmed",
    );
    let msg_item = alice
        .state
        .messages
        .iter()
        .find(|m| m.body == "Hello Bob")
        .unwrap()
        .item
        .clone();

    alice.dispatch(Action::Edit(msg_item.clone()));
    alice.dispatch(Action::SetEditText("Hello Bob edited".into()));
    dispatch_to_backend(&mut alice, &alice_backend, Action::SaveEdit);
    pump_until(
        &mut alice,
        &alice_backend,
        &mut alice_events,
        |a| a.state.messages.iter().any(|m| m.body == "Hello Bob edited" && m.edited),
        "alice sees edit",
    );

    dispatch_to_backend(
        &mut alice,
        &alice_backend,
        Action::React {
            item: msg_item.clone(),
            key: "🎉".into(),
        },
    );
    dispatch_to_backend(&mut alice, &alice_backend, Action::PinMessage(msg_item.clone()));
    pump_until(
        &mut alice,
        &alice_backend,
        &mut alice_events,
        |a| {
            a.state
                .messages
                .iter()
                .any(|m| m.item == msg_item && m.pinned && m.reactions.iter().any(|r| r.key == "🎉"))
        },
        "alice sees reaction and pin",
    );

    // Poll + vote.
    alice.dispatch(Action::OpenPollDraft);
    alice.dispatch(Action::EditPoll(PollEdit::Question("Lunch?".into())));
    alice.dispatch(Action::EditPoll(PollEdit::Answer {
        index: 0,
        text: "Tacos".into(),
    }));
    alice.dispatch(Action::EditPoll(PollEdit::Answer {
        index: 1,
        text: "Pizza".into(),
    }));
    dispatch_to_backend(&mut alice, &alice_backend, Action::PostPoll);
    pump_until(
        &mut alice,
        &alice_backend,
        &mut alice_events,
        |a| a.state.messages.iter().any(|m| m.poll.is_some()),
        "alice sees poll",
    );

    // Bob syncs and verifies edited message, pin, reaction, and votes on poll!
    dispatch_to_backend(&mut bob, &bob_backend, Action::RetrySync);
    pump_until(
        &mut bob,
        &bob_backend,
        &mut bob_events,
        |b| {
            b.state.messages.iter().any(|m| {
                m.body == "Hello Bob edited"
                    && m.edited
                    && m.pinned
                    && m.reactions.iter().any(|r| r.key == "🎉")
            }) && b.state.messages.iter().any(|m| m.poll.is_some())
        },
        "bob receives edited msg, reaction, pin, and poll",
    );

    let poll_item = bob
        .state
        .messages
        .iter()
        .find(|m| m.poll.is_some())
        .unwrap()
        .item
        .clone();
    dispatch_to_backend(
        &mut bob,
        &bob_backend,
        Action::Vote {
            item: poll_item.clone(),
            answers: vec![0],
        },
    );
    pump_until(
        &mut bob,
        &bob_backend,
        &mut bob_events,
        |b| {
            b.state
                .messages
                .iter()
                .find(|m| m.item == poll_item)
                .and_then(|m| m.poll.as_ref())
                .is_some_and(|p| p.answers[0].mine && p.answers[0].votes == 1)
        },
        "bob vote tallied",
    );

    // Bob checks pins panel.
    dispatch_to_backend(&mut bob, &bob_backend, Action::ShowPins(true));
    pump_until(
        &mut bob,
        &bob_backend,
        &mut bob_events,
        |b| {
            b.state
                .pins
                .as_ref()
                .and_then(|p| p.messages.as_ref())
                .is_some_and(|res| res.as_ref().is_ok_and(|msgs| msgs.len() == 1))
        },
        "bob pins loaded",
    );

    // The secret key comes once, on request, into its own field; the
    // snapshot never holds it, and hiding it clears it.
    assert!(alice.state.revealed_secret_key.is_none());
    dispatch_to_backend(
        &mut alice,
        &alice_backend,
        Action::Cordn(CordnCommand::RevealSecretKey { reveal: true }),
    );
    pump_until(
        &mut alice,
        &alice_backend,
        &mut alice_events,
        |a| a.state.revealed_secret_key.is_some(),
        "alice secret key revealed",
    );
    let revealed = alice.state.revealed_secret_key.clone().unwrap();
    assert!(revealed.expose().starts_with("nsec1"));
    assert!(!format!("{:?}", alice.state.cordn).contains(revealed.expose()));
    assert!(!format!("{revealed:?}").contains("nsec1"));
    dispatch_to_backend(
        &mut alice,
        &alice_backend,
        Action::Cordn(CordnCommand::RevealSecretKey { reveal: false }),
    );
    pump_until(
        &mut alice,
        &alice_backend,
        &mut alice_events,
        |a| a.state.revealed_secret_key.is_none(),
        "alice secret key hidden",
    );

    // Backup export + restore into a fresh directory. The backup goes to the
    // file it was asked for and to no state.
    let backup_dir = tempfile::tempdir().unwrap();
    let backup_path = backup_dir.path().join("exports").join("backup.json");
    dispatch_to_backend(
        &mut alice,
        &alice_backend,
        Action::Cordn(CordnCommand::ExportBackup {
            passphrase: Some("hunter2".into()),
            include_messages: true,
            path: backup_path.clone(),
        }),
    );
    // A file still being written doesn't parse yet.
    let read_backup = || {
        std::fs::read_to_string(&backup_path)
            .ok()
            .filter(|json| serde_json::from_str::<serde_json::Value>(json).is_ok())
    };
    pump_until(
        &mut alice,
        &alice_backend,
        &mut alice_events,
        |_| read_backup().is_some(),
        "alice backup exported",
    );
    let backup_json = read_backup().unwrap();
    let expected_npub = alice.state.cordn.as_ref().unwrap().npub.clone();

    let restored_dir = tempfile::tempdir().unwrap();
    assert!(cordn_chat::saved_accounts(restored_dir.path()).is_empty());
    let (mut restored, restored_backend, mut restored_events) = start_with_app(
        runtime.clone(),
        restored_dir.path(),
        Action::CordnStart(CordnStart::RestoreBackup {
            backup_json,
            passphrase: Some("hunter2".into()),
            secret_override: None,
        }),
        relay,
    );
    assert_eq!(cordn_chat::saved_accounts(restored_dir.path()).len(), 1);
    assert_eq!(
        restored.state.cordn.as_ref().unwrap().npub,
        expected_npub
    );
    pump_until(
        &mut restored,
        &restored_backend,
        &mut restored_events,
        |r| r.state.rooms.iter().any(|rm| rm.id == alice_room && rm.direct),
        "restored app has Bob DM room",
    );
}

#[test]
fn cordn_strict_dm_upgrade_downgrade_folders_mentions_and_group_admin() {
    use std::collections::HashMap;
    use hushroom_cordn::chat::folders::FolderDoc;
    use hushroom_cordn::nostr::nip19::Nprofile;
    use hushroom_cordn::store::ProfileRecord;

    // 1. Unit check: NIP-27 incoming mention rendering with nostr:npub1 and nostr:nprofile1.
    let bob_pk = "3bf0c63fcb93463407af97a5e5ee64fa883d107ef9e558472c4eb9aaaefa459d";
    let bob_npub = hushroom_cordn::nostr::bech32::encode_npub(bob_pk).unwrap();
    let bob_nprofile = Nprofile {
        pubkey_hex: bob_pk.into(),
        relays: vec!["wss://relay.damus.io".into()],
    }
    .encode()
    .unwrap();
    let mut profiles = HashMap::new();
    profiles.insert(
        bob_pk.to_owned(),
        ProfileRecord {
            pubkey: bob_pk.to_owned(),
            details: hushroom_cordn::nostr::profiles::ProfileDetails {
                display_name: Some("Bob".into()),
                ..Default::default()
            },
            updated_at: 1,
        },
    );
    let raw_msg = format!("Hi nostr:{bob_npub} and NOSTR:{bob_nprofile}!");
    let (rendered, mentions) = cordn_chat::render_nostr_mentions(&raw_msg, &profiles);
    assert_eq!(rendered, "Hi @Bob and @Bob!");
    assert_eq!(mentions.len(), 1);
    assert_eq!(mentions[0].text, "@Bob");
    assert_eq!(mentions[0].target, crate::mention::Target::User(bob_pk.into()));
    assert_eq!(mentions[0].at, vec![3, 12]);

    // 2. Unit check: Coordinator channel management, ChannelAsk::Edit casing, Folders -> ListedCategory, Kick -> RemoveMember, LeaveGroup.
    let mut app = Application::default();
    let self_pk = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let self_npub = hushroom_cordn::nostr::bech32::encode_npub(self_pk).unwrap();
    let carol_pk = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    let carol_npub = hushroom_cordn::nostr::bech32::encode_npub(carol_pk).unwrap();
    let coord_pk = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
    let coord_server = cordn_chat::server_id(coord_pk);
    let room_id = cordn_chat::room_id("g-group-1");

    app.apply(Event::Connected {
        user: self_npub.clone(),
        trusted: true,
        storage: "encrypted",
    });
    app.apply(Event::Sync(true));
    let mut admin_rooms = std::collections::HashSet::new();
    admin_rooms.insert(room_id.clone());
    let mut room_descriptions = HashMap::new();
    room_descriptions.insert(room_id.clone(), "Initial Desc".into());
    app.apply(Event::Cordn(chat::CordnSnapshot {
        pubkey_hex: self_pk.into(),
        npub: self_npub,
        admin_rooms,
        room_descriptions,
        contacts: vec![chat::Contact {
            name: "Carol".into(),
            detail: carol_npub.clone(),
            id: carol_pk.into(),
            avatar: None,
            discord: false,
        }],
        ..Default::default()
    }));

    // Create channel on empty coordinator preserves mixed case + dispatches CreateGroup.
    app.apply(Event::Rooms(RoomIndex {
        rooms: vec![],
        servers: vec![ChatServer {
            id: coord_server.clone(),
            name: "Main Coord".into(),
            channels: vec![],
            discord: false,
            ..Default::default()
        }],
    }));
    app.dispatch(Action::NewChannel {
        place: coord_server.clone(),
        kind: chat::ChannelKind::Text,
    });
    let save_create = app.dispatch(Action::SaveChannel {
        kind: chat::ChannelKind::Text,
        settings: chat::ChannelSettings {
            name: "My Mixed Case Group".into(),
            topic: "Group Purpose".into(),
            ..Default::default()
        },
    });
    assert!(matches!(
        save_create.as_slice(),
        [Effect::Backend(Command::Cordn(CordnCommand::CreateGroup {
            name,
            description,
            coordinator: Some(c),
            ..
        }))] if name == "My Mixed Case Group" && description == "Group Purpose" && c == coord_pk
    ));
    app.apply(Event::ChannelSaved(Ok(Some(room_id.clone()))));
    assert!(app.state.channel_dialog.is_none());

    // Now test 3-party upgrade & 2-party DM switch on a real FakeCordnServer.
    let runtime = Arc::new(BackgroundRuntime::new().unwrap());
    let relay = Arc::new(InMemoryRelay::new());
    let server = runtime.block_on(async { FakeCordnServer::start(relay.clone()) });
    let srv_coord = server.keys.public_key_hex().to_string();
    let srv_server_id = cordn_chat::server_id(&srv_coord);

    let alice_dir = tempfile::tempdir().unwrap();
    let bob_dir = tempfile::tempdir().unwrap();
    let carol_dir = tempfile::tempdir().unwrap();

    let (mut alice, alice_backend, mut alice_events) = start_with_app(
        runtime.clone(),
        alice_dir.path(),
        Action::CordnStart(CordnStart::CreateIdentity {
            display_name: "Alice".into(),
        }),
        relay.clone(),
    );
    let (mut bob, bob_backend, mut bob_events) = start_with_app(
        runtime.clone(),
        bob_dir.path(),
        Action::CordnStart(CordnStart::CreateIdentity {
            display_name: "Bob".into(),
        }),
        relay.clone(),
    );
    let (mut carol, carol_backend, mut carol_events) = start_with_app(
        runtime.clone(),
        carol_dir.path(),
        Action::CordnStart(CordnStart::CreateIdentity {
            display_name: "Carol".into(),
        }),
        relay.clone(),
    );

    for (a, b, e) in [
        (&mut alice, &alice_backend, &mut alice_events),
        (&mut bob, &bob_backend, &mut bob_events),
        (&mut carol, &carol_backend, &mut carol_events),
    ] {
        dispatch_to_backend(
            a,
            b,
            Action::Cordn(CordnCommand::AddCoordinator {
                pubkey: srv_coord.clone(),
                label: "Srv Coord".into(),
                relays: vec!["wss://relay.local".into()],
                is_default: true,
            }),
        );
        pump_until(
            a,
            b,
            e,
            |st| st.state.cordn.as_ref().is_some_and(|s| s.coordinators.len() == 1),
            "coordinator registered",
        );
        dispatch_to_backend(a, b, Action::RetrySync);
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    while runtime.block_on(async { server.key_packages.lock().await.len() }) < 3 {
        assert!(Instant::now() < deadline, "timed out waiting for 3 key packages");
        std::thread::sleep(Duration::from_millis(15));
    }

    let alice_pk_hex = alice.state.cordn.as_ref().unwrap().pubkey_hex.clone();
    let bob_pk_hex = bob.state.cordn.as_ref().unwrap().pubkey_hex.clone();
    let bob_npub_live = bob.state.cordn.as_ref().unwrap().npub.clone();
    let carol_pk_hex = carol.state.cordn.as_ref().unwrap().pubkey_hex.clone();
    let carol_npub_live = carol.state.cordn.as_ref().unwrap().npub.clone();
    {
        use hushroom_cordn::{nostr::profiles::ProfileDetails, store::CordnStore};
        for (dir, own_pk, entries) in [
            (
                alice_dir.path(),
                alice_pk_hex.as_str(),
                vec![(bob_pk_hex.as_str(), "Bob"), (carol_pk_hex.as_str(), "Carol")],
            ),
            (
                bob_dir.path(),
                bob_pk_hex.as_str(),
                vec![(alice_pk_hex.as_str(), "Alice"), (carol_pk_hex.as_str(), "Carol")],
            ),
            (
                carol_dir.path(),
                carol_pk_hex.as_str(),
                vec![(alice_pk_hex.as_str(), "Alice"), (bob_pk_hex.as_str(), "Bob")],
            ),
        ] {
            let store = CordnStore::open(&cordn_chat::account_dir(dir, own_pk).unwrap()).unwrap();
            for (pk, name) in entries {
                store
                    .upsert_profile(
                        pk,
                        &ProfileDetails {
                            display_name: Some(name.into()),
                            ..Default::default()
                        },
                        1,
                    )
                    .unwrap();
            }
        }
        // Reload cached profiles into CordnSnapshot.contacts for AddPeople lookup.
        dispatch_to_backend(&mut alice, &alice_backend, Action::RetrySync);
        pump_until(
            &mut alice,
            &alice_backend,
            &mut alice_events,
            |a| a.state.cordn.as_ref().is_some_and(|s| s.contacts.len() >= 2),
            "alice loaded contacts",
        );
    }

    // Alice makes a group with no name, as a DM is made, then invites Bob:
    // a 2-member DM named after the other person on each side.
    dispatch_to_backend(
        &mut alice,
        &alice_backend,
        Action::Cordn(CordnCommand::CreateGroup {
            name: String::new(),
            description: "Named MLS room".into(),
            coordinator: Some(srv_coord.clone()),
            voice: false,
            icon: None,
            picture: None,
            members: Vec::new(),
            admins: Vec::new(),
        }),
    );
    pump_until(
        &mut alice,
        &alice_backend,
        &mut alice_events,
        |a| a.state.rooms.iter().any(|r| r.name == "Unnamed Group"),
        "alice sees the 1-member unnamed group",
    );
    let gid_room = alice
        .state
        .rooms
        .iter()
        .find(|r| r.name == "Unnamed Group")
        .unwrap()
        .id
        .clone();

    dispatch_to_backend(
        &mut alice,
        &alice_backend,
        Action::Cordn(CordnCommand::InviteMembers {
            room: gid_room.clone(),
            targets: vec![bob_npub_live.clone()],
        }),
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    while runtime.block_on(async { server.welcomes.lock().await.is_empty() }) {
        assert!(Instant::now() < deadline, "timed out waiting for Bob welcome at coordinator");
        std::thread::sleep(Duration::from_millis(15));
    }
    dispatch_to_backend(&mut bob, &bob_backend, Action::Cordn(CordnCommand::PollInbox));
    pump_until(
        &mut bob,
        &bob_backend,
        &mut bob_events,
        |b| b.state.cordn.as_ref().is_some_and(|s| !s.welcomes.is_empty()),
        "bob receives invite welcome",
    );
    let bob_kp = bob.state.cordn.as_ref().unwrap().welcomes[0].kp_ref.clone();
    dispatch_to_backend(
        &mut bob,
        &bob_backend,
        Action::Cordn(CordnCommand::AcceptWelcome { kp_ref: bob_kp }),
    );
    pump_until(
        &mut bob,
        &bob_backend,
        &mut bob_events,
        |b| b.state.rooms.iter().any(|r| r.id == gid_room && r.direct && r.name == "Alice"),
        "bob sees the 2-party DM named Alice",
    );

    dispatch_to_backend(&mut alice, &alice_backend, Action::RetrySync);
    pump_until(
        &mut alice,
        &alice_backend,
        &mut alice_events,
        |a| a.state.rooms.iter().any(|r| r.id == gid_room && r.direct && r.name == "Bob"),
        "alice sees strict 2-party DM named Bob",
    );
    assert!(
        !alice
            .state
            .servers
            .iter()
            .find(|s| s.id == srv_server_id)
            .unwrap()
            .channels
            .contains(&gid_room),
        "2-member DM must not appear in coordinator server channels"
    );

    // Open Bob's DM on Alice, verify composer @mention produces nostr:npub1...
    alice.dispatch(Action::Navigate(Navigation::DirectMessages));
    dispatch_to_backend(&mut alice, &alice_backend, Action::SelectRoom(gid_room.clone()));
    pump_until(
        &mut alice,
        &alice_backend,
        &mut alice_events,
        |a| a.state.room_ready && a.state.members.is_some(),
        "alice opened DM and loaded members",
    );
    assert!(!alice.state.lists_members());
    let outgoing = crate::mention::wire("Hello @Bob", &alice.state.mention_candidates());
    assert_eq!(outgoing, format!("Hello nostr:{bob_npub_live}"));

    // Upgrade 2 -> 3 members via AddPeople popover while DM is open!
    alice.dispatch(Action::OpenAddPeople);
    alice.dispatch(Action::AddPeopleQuery(carol_npub_live.clone()));
    let addable = alice.state.addable_cordn_contacts();
    assert!(addable.iter().any(|c| c.id.eq_ignore_ascii_case(&carol_pk_hex)));
    alice.dispatch(Action::ChoosePerson(carol_npub_live));
    dispatch_to_backend(&mut alice, &alice_backend, Action::AddPeople);
    pump_until(
        &mut alice,
        &alice_backend,
        &mut alice_events,
        |a| a.state.add_people.is_none(),
        "add_people closes after InviteMembers",
    );

    let deadline = Instant::now() + Duration::from_secs(10);
    while runtime.block_on(async { server.welcomes.lock().await.len() }) < 2 {
        assert!(Instant::now() < deadline, "timed out waiting for Carol welcome at coordinator");
        std::thread::sleep(Duration::from_millis(15));
    }
    dispatch_to_backend(&mut carol, &carol_backend, Action::Cordn(CordnCommand::PollInbox));
    pump_until(
        &mut carol,
        &carol_backend,
        &mut carol_events,
        |c| c.state.cordn.as_ref().is_some_and(|s| !s.welcomes.is_empty()),
        "carol receives welcome",
    );
    let carol_kp = carol.state.cordn.as_ref().unwrap().welcomes[0].kp_ref.clone();
    dispatch_to_backend(
        &mut carol,
        &carol_backend,
        Action::Cordn(CordnCommand::AcceptWelcome { kp_ref: carol_kp }),
    );
    pump_until(
        &mut alice,
        &alice_backend,
        &mut alice_events,
        |a| {
            a.state
                .rooms
                .iter()
                .any(|r| r.id == gid_room && !r.direct && r.members == 3 && r.name == "Unnamed Group")
        },
        "alice upgrades 2->3 into an unnamed group",
    );
    assert_eq!(alice.state.navigation, Navigation::Server(srv_server_id.clone()));
    assert_eq!(alice.state.selected.as_deref(), Some(gid_room.as_str()));
    assert!(alice.state.lists_members());

    // Test FolderDoc -> ListedCategory mapping on Coordinator server.
    let raw_gid = cordn_chat::parse_room(&gid_room).unwrap();
    let (folder_doc, fid) = FolderDoc::default().create("Work", 1, "alice").unwrap();
    let folder_doc = folder_doc.move_chat(raw_gid, Some(&fid), 2, "alice");
    dispatch_to_backend(
        &mut alice,
        &alice_backend,
        Action::Cordn(CordnCommand::SaveFolders { folders: folder_doc }),
    );
    pump_until(
        &mut alice,
        &alice_backend,
        &mut alice_events,
        |a| a.categories(&srv_server_id).iter().any(|c| c.name == "Work"),
        "FolderDoc maps to coordinator server category",
    );

    // Channel muting persists through FolderDoc and republishes the room as muted.
    {
        let store = hushroom_cordn::store::CordnStore::open(
            &cordn_chat::account_dir(alice_dir.path(), &alice_pk_hex).unwrap(),
        )
        .unwrap();
        let mut group = store
            .groups()
            .unwrap()
            .into_iter()
            .find(|group| group.gid == raw_gid)
            .unwrap();
        group.unread_count = 3;
        group.mention_count = 1;
        store.save_group(&group).unwrap();
    }
    dispatch_to_backend(
        &mut alice,
        &alice_backend,
        Action::Cordn(CordnCommand::MuteChannel {
            room: gid_room.clone(),
            muted: true,
        }),
    );
    pump_until(
        &mut alice,
        &alice_backend,
        &mut alice_events,
        |a| {
            a.state.rooms.iter().any(|r| {
                r.id == gid_room
                    && r.muted
                    && r.unread == 3
                    && r.mentions == 1
                    && r.unread_badge()
                    && r.mention_badge()
            })
        },
        "channel mute republishes the room muted, hiding only ordinary unreads",
    );
    dispatch_to_backend(
        &mut alice,
        &alice_backend,
        Action::Cordn(CordnCommand::MuteChannel {
            room: gid_room.clone(),
            muted: false,
        }),
    );
    pump_until(
        &mut alice,
        &alice_backend,
        &mut alice_events,
        |a| {
            a.state.rooms.iter().any(|r| {
                r.id == gid_room
                    && !r.muted
                    && r.unread == 3
                    && r.mentions == 1
                    && r.unread_badge()
                    && r.mention_badge()
            })
        },
        "channel unmute republishes the room with its unread counts restored",
    );

    // Edit group metadata via OpenChannelSettings -> ChannelDialog (mixed case preserved!).
    alice.dispatch(Action::OpenChannelSettings(gid_room.clone()));
    assert!(matches!(
        alice.state.channel_dialog.as_ref().map(|d| &d.ask),
        Some(ChannelAsk::Edit(r)) if r == &gid_room
    ));
    let edit_fx = alice.dispatch(Action::SaveChannel {
        kind: chat::ChannelKind::Text,
        settings: chat::ChannelSettings {
            name: "Design Ops".into(),
            topic: "Daily standups".into(),
            ..Default::default()
        },
    });
    for fx in edit_fx {
        if let Effect::Backend(cmd) = fx {
            let _ = alice_backend.send(cmd);
        }
    }
    pump_until(
        &mut alice,
        &alice_backend,
        &mut alice_events,
        |a| {
            a.state.channel_dialog.is_none()
                && a.state.rooms.iter().any(|r| r.id == gid_room && r.name == "Design Ops")
        },
        "group metadata updated with preserved case",
    );

    // Remove Carol -> 3->2 downgrade back to Bob DM while staying selected!
    assert!(alice.person_choices(&carol_pk_hex).contains(&MenuChoice::Kick));
    alice.dispatch(Action::AskMember {
        place: gid_room.clone(),
        user: carol_pk_hex,
        ask: PersonAsk::Kick,
    });
    assert!(alice.state.person_dialog.is_some());
    let kick_fx = alice.dispatch(Action::AnswerPerson(String::new()));
    for fx in kick_fx {
        if let Effect::Backend(cmd) = fx {
            let _ = alice_backend.send(cmd);
        }
    }
    pump_until(
        &mut alice,
        &alice_backend,
        &mut alice_events,
        |a| {
            a.state.person_dialog.is_none()
                && a.state
                    .rooms
                    .iter()
                    .any(|r| r.id == gid_room && r.direct && r.members == 2 && r.name == "Design Ops")
        },
        "removing 3rd member downgrades the channel back to a 2-member DM that keeps its name",
    );
    assert_eq!(alice.state.navigation, Navigation::DirectMessages);
    assert_eq!(alice.state.selected.as_deref(), Some(gid_room.as_str()));

    // The rename reached Bob, who sees the DM by its name too.
    dispatch_to_backend(&mut bob, &bob_backend, Action::RetrySync);
    pump_until(
        &mut bob,
        &bob_backend,
        &mut bob_events,
        |b| {
            b.state
                .rooms
                .iter()
                .any(|r| r.id == gid_room && r.direct && r.members == 2 && r.name == "Design Ops")
        },
        "bob sees the renamed DM by its name",
    );

    // Clearing the DM's name names it after Bob again.
    alice.dispatch(Action::OpenChannelSettings(gid_room.clone()));
    assert_eq!(
        alice.state.channel_dialog.as_ref().map(|d| d.name.as_str()),
        Some("Design Ops")
    );
    let clear_fx = alice.dispatch(Action::SaveChannel {
        kind: chat::ChannelKind::Text,
        settings: chat::ChannelSettings {
            topic: "Daily standups".into(),
            ..Default::default()
        },
    });
    for fx in clear_fx {
        if let Effect::Backend(cmd) = fx {
            let _ = alice_backend.send(cmd);
        }
    }
    pump_until(
        &mut alice,
        &alice_backend,
        &mut alice_events,
        |a| {
            a.state.channel_dialog.is_none()
                && a.state.rooms.iter().any(|r| r.id == gid_room && r.direct && r.name == "Bob")
        },
        "a DM whose name is cleared is named after the other person again",
    );

    // Leave group removes it from active rooms.
    alice.dispatch(Action::AskLeaveGroup(gid_room.clone()));
    assert!(alice.state.leave.is_some());
    let leave_fx = alice.dispatch(Action::Leave);
    for fx in leave_fx {
        if let Effect::Backend(cmd) = fx {
            let _ = alice_backend.send(cmd);
        }
    }
    pump_until(
        &mut alice,
        &alice_backend,
        &mut alice_events,
        |a| a.state.leave.is_none() && !a.state.rooms.iter().any(|r| r.id == gid_room),
        "leaving group removes it from active room list",
    );
}

#[test]
fn cordn_categories_preserve_folder_position_order_and_empty_folders() {
    let mut app = Application::default();
    let srv_id = crate::cordn_chat::server_id("coord_pk");
    let g1 = crate::cordn_chat::room_id("g1");
    let mut folders = hushroom_cordn::chat::folders::FolderDoc::default();
    let (folders_a, id_b) = folders.create("Beta Ops", 100, "dev1").unwrap();
    let (folders_b, id_a) = folders_a.create("Alpha Eng", 101, "dev1").unwrap();
    let reordered = folders_b.reorder(&[id_a.clone(), id_b.clone()], 102, "dev1");
    folders = reordered.move_chat("g1", Some(&id_b), 103, "dev1");

    app.state.servers.push(Arc::new(ChatServer {
        id: srv_id.clone(),
        name: "Coord".into(),
        channels: vec![g1.clone()],
        discord: false,
        muted: false,
        unavailable: false,
        icon: None,
        tag: None,
        folder: None,
        hide_muted: false,
        community: false,
        pinned: vec![],
        banner: None,
        verified: false,
        boosts: None,
        events: vec![],
    }));
    app.state.cordn = Some(Arc::new(crate::cordn_chat::CordnSnapshot {
        pubkey_hex: "dev1".into(),
        folders,
        ..Default::default()
    }));

    let cats = app.categories(&srv_id);
    assert_eq!(cats.len(), 2);
    assert_eq!(cats[0].name, "Alpha Eng");
    assert!(cats[0].empty, "Alpha Eng has no channels yet");
    assert_eq!(cats[1].name, "Beta Ops");
    assert!(!cats[1].empty, "Beta Ops contains g1");
    assert!(app.state.is_category(&cats[0].id));

    // Opening and saving NewChannel with Category produces SaveFolders with the new category.
    app.dispatch(Action::NewChannel {
        place: srv_id,
        kind: chat::ChannelKind::Category,
    });
    assert!(app.state.channel_dialog.is_some());
    let fx = app.dispatch(Action::SaveChannel {
        kind: chat::ChannelKind::Category,
        settings: chat::ChannelSettings {
            name: "Design".into(),
            ..Default::default()
        },
    });
    assert!(app.state.channel_dialog.is_none());
    match fx.as_slice() {
        [Effect::Backend(Command::Cordn(CordnCommand::SaveFolders { folders }))] => {
            let names: Vec<_> = folders
                .live_folders()
                .into_iter()
                .map(|f| f.name.value.as_str())
                .collect();
            assert_eq!(names, vec!["Alpha Eng", "Beta Ops", "Design"]);
        }
        other => panic!("expected SaveFolders command, got {} effects", other.len()),
    }
}

#[test]
fn nip46_start_folder_mark_read_and_dismiss_answered_work() {
    let mut app = Application::default();
    let effects = app.dispatch(Action::CordnStart(CordnStart::LoginNip46 {
        input: "alice@nsec.app".into(),
    }));
    assert!(matches!(
        effects.as_slice(),
        [Effect::Start(Start::Cordn(CordnStart::LoginNip46 { input }))]
            if input == "alice@nsec.app"
    ));
    let auth_fx = app.apply(Event::AuthUrl("https://nsec.app/approve".into()));
    assert!(matches!(
        auth_fx.as_slice(),
        [Effect::OpenPage(url)] if url == "https://nsec.app/approve"
    ));

    let srv_id = crate::cordn_chat::server_id("coord-a");
    let g1_hex = "11".repeat(32);
    let g2_hex = "22".repeat(32);
    let r1 = crate::cordn_chat::room_id(&g1_hex);
    let r2 = crate::cordn_chat::room_id(&g2_hex);

    let folder_doc = hushroom_cordn::chat::folders::FolderDoc::default();
    let (folder_doc, fid) = folder_doc.create("Work", 100, "dev1").unwrap();
    let folder_doc = folder_doc.move_chat(&g1_hex, Some(&fid), 101, "dev1");
    let cat_id = crate::cordn_chat::folder_room_id(&fid);

    app.state.account = Some("self".into());
    app.apply(Event::Rooms(RoomIndex {
        rooms: vec![
            ChatRoom {
                unread: 2,
                ..super::super::preview::preview_room(&r1, "work-room", false, 3)
            },
            ChatRoom {
                unread: 5,
                ..super::super::preview::preview_room(&r2, "other-room", false, 3)
            },
        ],
        servers: vec![ChatServer {
            id: srv_id,
            name: "Coord A".into(),
            channels: vec![r1.clone(), r2],
            discord: false,
            muted: false,
            unavailable: false,
            icon: None,
            tag: None,
            folder: None,
            hide_muted: false,
            community: false,
            pinned: vec![],
            banner: None,
            verified: false,
            boosts: None,
            events: vec![],
        }],
    }));
    app.state.cordn = Some(Arc::new(crate::cordn_chat::CordnSnapshot {
        pubkey_hex: "self".into(),
        folders: folder_doc,
        is_remote_signer: true,
        answered_join_requests: 3,
        ..Default::default()
    }));

    assert_eq!(app.unread_in_category(&cat_id), vec![r1.clone()]);
    assert!(app.menu_choices(&cat_id).contains(&MenuChoice::MarkRead));
    let mark_fx = app.dispatch(Action::MarkRead(cat_id));
    assert!(matches!(
        mark_fx.as_slice(),
        [Effect::Backend(Command::MarkRead { room, .. })] if *room == r1
    ));

    let dismiss_fx = app.dispatch(Action::Cordn(
        CordnCommand::DismissAnsweredJoinRequests,
    ));
    assert!(matches!(
        dismiss_fx.as_slice(),
        [Effect::Backend(Command::Cordn(
            CordnCommand::DismissAnsweredJoinRequests
        ))]
    ));
}

#[test]
fn secrets_stay_out_of_the_snapshot_and_go_when_hidden_or_signed_out() {
    use hushroom_cordn::secret::SecretString;

    let mut app = Application::default();
    app.apply(Event::SecretKey(Some(SecretString::new(
        "nsec1zzkeymarker".into(),
    ))));
    app.apply(Event::PairingUri(Some(SecretString::new(
        "nostr+md://zzurimarker".into(),
    ))));
    // A snapshot arriving afterwards replaces neither.
    app.apply(Event::Cordn(chat::CordnSnapshot {
        multi_device_enabled: true,
        ..Default::default()
    }));
    assert_eq!(
        app.state.revealed_secret_key.as_ref().map(|key| key.expose()),
        Some("nsec1zzkeymarker")
    );
    assert_eq!(
        app.state.revealed_pairing_uri.as_ref().map(|uri| uri.expose()),
        Some("nostr+md://zzurimarker")
    );
    let printed = format!(
        "{:?} {:?} {:?}",
        app.state.cordn, app.state.revealed_secret_key, app.state.revealed_pairing_uri
    );
    assert!(!printed.contains("zzkeymarker") && !printed.contains("zzurimarker"));

    app.apply(Event::PairingUri(None));
    assert!(app.state.revealed_pairing_uri.is_none());
    assert!(app.state.revealed_secret_key.is_some());

    app.apply(Event::PairingUri(Some(SecretString::new(
        "nostr+md://zzurimarker".into(),
    ))));
    app.apply(Event::LoggedOut);
    assert!(app.state.revealed_secret_key.is_none());
    assert!(app.state.revealed_pairing_uri.is_none());
}

/// A data folder as 0.0.7 and earlier left it, with an account in it, and
/// that account's public key.
fn data_folder_of_an_earlier_release() -> (tempfile::TempDir, String) {
    use hushroom_cordn::nostr::NostrKeys;
    use hushroom_cordn::store::CordnStore;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let keys = NostrKeys::generate();
    let made = root.join("account");
    let store = CordnStore::open(&made).unwrap();
    store.set_account(&keys, 1_760_000_000).unwrap();
    drop(store);
    std::fs::rename(made.join("hushroom.sqlite3"), made.join("staircase.sqlite3")).unwrap();
    std::fs::rename(&made, root.join("staircase")).unwrap();
    (dir, keys.public_key_hex().to_owned())
}

fn saved_public_key(dir: &std::path::Path) -> String {
    hushroom_cordn::store::saved_pubkey(dir).expect("an account is saved")
}

#[test]
fn an_account_from_an_earlier_release_is_read_where_it_is() {
    let (dir, public_key) = data_folder_of_an_earlier_release();
    let root = dir.path();

    // A start that may not rename, as a second Hushroom on the folder.
    assert_eq!(
        cordn_chat::legacy_pubkey(root).as_deref(),
        Some(public_key.as_str())
    );
    assert_eq!(
        cordn_chat::startup_account(root).as_deref(),
        Some(public_key.as_str())
    );
    let found = cordn_chat::saved_accounts(root);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].pubkey, public_key);
    assert!(!found[0].is_locked());
    assert!(!found[0].last_used);
    assert_eq!(saved_public_key(&root.join("staircase")), public_key);
    assert!(!root.join("account").exists());
    assert!(!root.join("staircase").join("hushroom.sqlite3").exists());
}

#[test]
fn an_account_from_an_earlier_release_is_given_its_names_and_is_the_same_account() {
    let (dir, public_key) = data_folder_of_an_earlier_release();
    let root = dir.path();

    let renamed = cordn_chat::adopt_names(root);
    assert_eq!(renamed, ["the account's folder", "the account's database"]);
    assert!(!root.join("staircase").exists());
    assert!(root.join("account").join("hushroom.sqlite3").is_file());
    // The account then gets a folder of its own under accounts/.
    assert!(cordn_chat::adopt_accounts(root));
    assert!(!root.join("account").exists());
    let account_dir = cordn_chat::account_dir(root, &public_key).unwrap();
    assert!(account_dir.join("hushroom.sqlite3").is_file());
    assert!(account_dir.join("master.key").is_file());
    // With no earlier accounts/ the one account it found becomes the one a
    // bare start resumes.
    assert_eq!(cordn_chat::last_account(root).as_deref(), Some(public_key.as_str()));
    assert_eq!(
        cordn_chat::startup_account(root).as_deref(),
        Some(public_key.as_str())
    );
    let found = cordn_chat::saved_accounts(root);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].pubkey, public_key);
    assert!(found[0].last_used);
    assert_eq!(saved_public_key(&account_dir), public_key);

    // The next start, and a folder that never held an account, move nothing.
    assert!(!cordn_chat::adopt_accounts(root));
    assert!(cordn_chat::adopt_names(root).is_empty());
    let new = tempfile::tempdir().unwrap();
    assert!(!cordn_chat::adopt_accounts(new.path()));
    assert!(cordn_chat::saved_accounts(new.path()).is_empty());
    assert_eq!(cordn_chat::startup_account(new.path()), None);
}

#[test]
fn a_start_cut_short_between_the_two_renames_is_finished_by_the_next() {
    let (dir, public_key) = data_folder_of_an_earlier_release();
    let root = dir.path();
    // The folder was renamed and the database in it was not.
    std::fs::rename(root.join("staircase"), root.join("account")).unwrap();

    assert_eq!(
        cordn_chat::startup_account(root).as_deref(),
        Some(public_key.as_str())
    );
    assert_eq!(cordn_chat::adopt_names(root), ["the account's database"]);
    assert!(root.join("account").join("hushroom.sqlite3").is_file());
    assert_eq!(saved_public_key(&root.join("account")), public_key);
}

#[test]
fn a_folder_an_earlier_build_made_afterwards_does_not_take_the_accounts_place() {
    let (dir, public_key) = data_folder_of_an_earlier_release();
    let root = dir.path();
    cordn_chat::adopt_names(root);
    assert!(cordn_chat::adopt_accounts(root));
    // An earlier build, started after the move, finds no account and makes
    // a folder under the name it knows.
    std::fs::create_dir(root.join("staircase")).unwrap();
    std::fs::write(root.join("staircase").join("staircase.sqlite3"), b"another").unwrap();

    // The next start renames it to account/ by name only; it holds no
    // readable account, so nothing adopts it and the saved one stays.
    assert_eq!(
        cordn_chat::adopt_names(root),
        ["the account's folder", "the account's database"]
    );
    assert!(!cordn_chat::adopt_accounts(root));
    assert_eq!(
        std::fs::read(root.join("account").join("hushroom.sqlite3")).unwrap(),
        b"another"
    );
    let account_dir = cordn_chat::account_dir(root, &public_key).unwrap();
    assert_eq!(saved_public_key(&account_dir), public_key);
    let found = cordn_chat::saved_accounts(root);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].pubkey, public_key);
}

#[test]
fn an_empty_legacy_folder_is_removed_and_a_valid_one_still_moves() {
    let (dir, public_key) = data_folder_of_an_earlier_release();
    let root = dir.path();
    // account/ exists but holds nothing; staircase/ holds the account.
    std::fs::create_dir(root.join("account")).unwrap();

    assert!(cordn_chat::adopt_names(root).is_empty());
    assert!(cordn_chat::adopt_accounts(root));
    assert!(!root.join("account").exists());
    assert!(!root.join("staircase").exists());
    // The database kept its earlier name: nothing renamed it in place.
    assert!(
        hushroom_cordn::store::database_path(&cordn_chat::account_dir(root, &public_key).unwrap())
            .is_file()
    );
}

#[test]
fn a_legacy_folder_is_never_moved_onto_an_existing_account_folder() {
    let (dir, public_key) = data_folder_of_an_earlier_release();
    let root = dir.path();
    // accounts/<pubkey>/ already exists, even empty: the legacy folder
    // keeps its place rather than be laid over it.
    let destination = cordn_chat::account_dir(root, &public_key).unwrap();
    std::fs::create_dir_all(&destination).unwrap();

    cordn_chat::adopt_names(root);
    assert!(!cordn_chat::adopt_accounts(root));
    assert!(root.join("account").join("hushroom.sqlite3").is_file());
    assert!(destination.is_dir());
    assert!(std::fs::read_dir(&destination).unwrap().next().is_none());
    // The empty slot is this identity's canonical route, so the picker
    // does not offer the legacy copy as a second answer for it; the
    // legacy data stays on disk untouched, and a bare start resumes
    // nothing.
    let found = cordn_chat::saved_accounts(root);
    assert!(found.iter().all(|a| a.pubkey != public_key));
    assert_eq!(cordn_chat::startup_account(root), None);
}

#[test]
fn a_saved_account_its_key_does_not_open_can_be_set_aside_and_nothing_is_lost() {
    use hushroom_cordn::nostr::NostrKeys;
    use hushroom_cordn::store::CordnStore;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let keys = NostrKeys::generate();
    let public_key = keys.public_key_hex().to_owned();
    let account_dir = cordn_chat::account_dir(root, &public_key).unwrap();
    let store = CordnStore::open(&account_dir).unwrap();
    store.set_account(&keys, 1_760_000_000).unwrap();
    drop(store);

    // An account that opens is not set aside.
    assert!(cordn_chat::set_aside(root, &public_key).is_err());
    assert_eq!(cordn_chat::saved_accounts(root).len(), 1);
    assert!(!cordn_chat::saved_accounts(root)[0].is_locked());

    // Its key file replaced: the account is there and nothing opens it.
    let real = std::fs::read(account_dir.join("master.key")).unwrap();
    std::fs::write(account_dir.join("master.key"), [0x42u8; 32]).unwrap();
    std::fs::write(root.join("last-account"), format!("{public_key}\n")).unwrap();
    let found = cordn_chat::saved_accounts(root);
    assert_eq!(found.len(), 1);
    assert!(found[0].is_locked());
    assert!(found[0].locked_reason.is_some());
    assert!(found[0].last_used);

    let aside = cordn_chat::set_aside(root, &public_key).unwrap();
    assert_eq!(aside.parent(), Some(root.join("accounts").as_path()));
    assert!(aside.join("hushroom.sqlite3").is_file());
    assert!(aside.join("master.key").is_file());
    // The account's folder is gone, its marker with it; nothing is left
    // that a bare start could pick.
    assert!(!account_dir.exists());
    assert!(!root.join("last-account").exists());
    assert!(cordn_chat::saved_accounts(root).is_empty());
    assert_eq!(cordn_chat::startup_account(root), None);
    // A new account can be made.
    let fresh = NostrKeys::generate();
    let fresh_dir = cordn_chat::account_dir(root, fresh.public_key_hex()).unwrap();
    let store = CordnStore::open(&fresh_dir).unwrap();
    store.set_account(&fresh, 1_760_000_001).unwrap();
    drop(store);
    assert_eq!(cordn_chat::saved_accounts(root).len(), 1);

    // Put back with its key, the one set aside is as it was.
    std::fs::write(aside.join("master.key"), real).unwrap();
    assert!(hushroom_cordn::can_restore(&aside));
}

#[test]
fn key_packages_reach_the_settings_page_and_signing_out_takes_them_back() {
    let runtime = Arc::new(BackgroundRuntime::new().unwrap());
    let relay = Arc::new(InMemoryRelay::new());
    let server = runtime.block_on(async { FakeCordnServer::start(relay.clone()) });
    let coord_pk = server.keys.public_key_hex().to_string();
    let dir = tempfile::tempdir().unwrap();
    let (mut alice, backend, mut events) = start_with_app(
        runtime.clone(),
        dir.path(),
        Action::CordnStart(CordnStart::CreateIdentity {
            display_name: "Alice".into(),
        }),
        relay.clone(),
    );
    let alice_pk = alice.state.cordn.as_ref().unwrap().pubkey_hex.clone();
    let served = || {
        runtime.block_on(async {
            server
                .key_packages
                .lock()
                .await
                .iter()
                .filter(|k| k.pk == alice_pk)
                .count()
        })
    };
    /// The packages the snapshot lists for the only coordinator, once the
    /// coordinator has answered.
    fn listed(app: &Application) -> Option<&[chat::KeyPackageView]> {
        let snapshot = app.state.cordn.as_ref()?;
        let answer = snapshot.coordinators.first()?.key_packages.as_ref()?;
        Some(&answer.packages)
    }

    // Adding a coordinator publishes the last-resort package, and the
    // snapshot says where it is.
    dispatch_to_backend(
        &mut alice,
        &backend,
        Action::Cordn(CordnCommand::AddCoordinator {
            pubkey: coord_pk.clone(),
            label: "Fake Coordinator".into(),
            relays: vec!["wss://relay.local".into()],
            is_default: true,
        }),
    );
    pump_until(
        &mut alice,
        &backend,
        &mut events,
        |a| listed(a).is_some_and(|packages| packages.len() == 1),
        "the last-resort key package is listed",
    );
    let first = &listed(&alice).unwrap()[0];
    assert!(first.last_resort && first.here && first.published);
    let answer = alice.state.cordn.as_ref().unwrap().coordinators[0]
        .key_packages
        .clone()
        .unwrap();
    assert!(!answer.elsewhere && answer.error.is_none());
    assert_eq!(served(), 1);

    // A one-use package is made from the page, then removed from it.
    dispatch_to_backend(
        &mut alice,
        &backend,
        Action::Cordn(CordnCommand::MakeKeyPackage {
            coordinator: coord_pk.clone(),
        }),
    );
    pump_until(
        &mut alice,
        &backend,
        &mut events,
        |a| listed(a).is_some_and(|packages| packages.len() == 2),
        "the one-use key package is listed",
    );
    assert_eq!(served(), 2);
    let once = listed(&alice)
        .unwrap()
        .iter()
        .find(|k| !k.last_resort)
        .unwrap()
        .kp_ref
        .clone();
    dispatch_to_backend(
        &mut alice,
        &backend,
        Action::Cordn(CordnCommand::RemoveKeyPackage {
            coordinator: coord_pk.clone(),
            kp_ref: once,
        }),
    );
    pump_until(
        &mut alice,
        &backend,
        &mut events,
        |a| listed(a).is_some_and(|packages| packages.len() == 1),
        "the one-use key package is gone",
    );
    assert_eq!(served(), 1);

    // Signing out leaves nothing on the coordinator to invite Alice with.
    dispatch_to_backend(&mut alice, &backend, Action::Logout);
    pump_until(
        &mut alice,
        &backend,
        &mut events,
        |a| a.state.account.is_none(),
        "signed out",
    );
    assert_eq!(served(), 0);
}

#[test]
fn a_calendar_event_is_posted_answered_changed_and_cancelled_from_its_card() {
    use crate::calendar_event::{Answer, EventForm};

    let runtime = Arc::new(BackgroundRuntime::new().unwrap());
    let relay = Arc::new(InMemoryRelay::new());
    let server = runtime.block_on(async { FakeCordnServer::start(relay.clone()) });
    let coord_pk = server.keys.public_key_hex().to_string();
    let dir = tempfile::tempdir().unwrap();
    let (mut alice, backend, mut events) = start_with_app(
        runtime.clone(),
        dir.path(),
        Action::CordnStart(CordnStart::CreateIdentity {
            display_name: "Alice".into(),
        }),
        relay.clone(),
    );
    dispatch_to_backend(
        &mut alice,
        &backend,
        Action::Cordn(CordnCommand::AddCoordinator {
            pubkey: coord_pk.clone(),
            label: "Fake Coordinator".into(),
            relays: vec!["wss://relay.local".into()],
            is_default: true,
        }),
    );
    pump_until(
        &mut alice,
        &backend,
        &mut events,
        |a| a.state.cordn.as_ref().is_some_and(|s| s.coordinators.len() == 1),
        "the coordinator is added",
    );
    dispatch_to_backend(
        &mut alice,
        &backend,
        Action::Cordn(CordnCommand::CreateGroup {
            name: "Builders".into(),
            description: String::new(),
            coordinator: Some(coord_pk.clone()),
            voice: false,
            icon: None,
            picture: None,
            members: Vec::new(),
            admins: Vec::new(),
        }),
    );
    pump_until(
        &mut alice,
        &backend,
        &mut events,
        |a| a.state.rooms.iter().any(|r| r.name == "Builders"),
        "the group is created",
    );
    let room = alice
        .state
        .rooms
        .iter()
        .find(|r| r.name == "Builders")
        .unwrap()
        .id
        .clone();
    dispatch_to_backend(&mut alice, &backend, Action::SelectRoom(room.clone()));

    /// The only event in the open conversation, once there is one.
    fn event(app: &Application) -> Option<&crate::calendar_event::CalendarEvent> {
        let mut events = app.state.messages.iter().filter_map(|m| m.event.as_deref());
        let first = events.next()?;
        events.next().is_none().then_some(first)
    }
    /// Whether the group has the event as the conversation shows it. Until
    /// then its row is one being sent, which nothing can be done with: the
    /// card's buttons are off, and an answer would be refused.
    fn sent(app: &Application) -> bool {
        event(app).is_some()
            && app
                .state
                .messages
                .iter()
                .filter(|m| m.event.is_some())
                .all(|m| m.delivery == chat::Delivery::Sent)
    }

    // The form's event is posted, and the conversation shows it as a card
    // on a row that can be answered but not edited or deleted as a message.
    let mut form = EventForm {
        title: "Meetup".into(),
        start_date: "2031-05-06".into(),
        start_time: "18:30".into(),
        end_time: "8 pm".into(),
        location: "The usual place".into(),
        link: "https://example.com/meetup".into(),
        description: "Bring a friend.".into(),
        ..Default::default()
    };
    let draft = chat::event_draft(&form).unwrap();
    dispatch_to_backend(
        &mut alice,
        &backend,
        Action::Cordn(CordnCommand::PostEvent {
            room: room.clone(),
            draft,
        }),
    );
    pump_until(
        &mut alice,
        &backend,
        &mut events,
        sent,
        "the event is in the conversation",
    );
    let posted = event(&alice).unwrap().clone();
    assert!(posted.own && !posted.edited && !posted.cancelled && !posted.all_day);
    assert_eq!(posted.title, "Meetup");
    assert_eq!(posted.location, "The usual place");
    assert_eq!(posted.link.as_deref(), Some("https://example.com/meetup"));
    assert_eq!(posted.end, Some(posted.start + 5_400));
    assert_eq!(posted.mine, None);
    // The form for changing it holds what was typed.
    let again = EventForm::of(&posted);
    assert_eq!(
        (again.start_date.as_str(), again.start_time.as_str(), again.end_time.as_str()),
        ("2031-05-06", "18:30", "20:00")
    );
    let row = alice
        .state
        .messages
        .iter()
        .find(|m| m.event.is_some())
        .unwrap();
    assert_eq!(row.body, "📅 Meetup");
    assert!(row.can_reply && !row.can_edit && !row.can_delete && !row.can_react);

    // An answer, then another in its place.
    for (answer, what) in [
        (Answer::Maybe, "the answer is on the card"),
        (Answer::Going, "the answer is changed"),
    ] {
        dispatch_to_backend(
            &mut alice,
            &backend,
            Action::Cordn(CordnCommand::AnswerEvent {
                room: room.clone(),
                coordinate: posted.coordinate.clone(),
                answer,
            }),
        );
        pump_until(
            &mut alice,
            &backend,
            &mut events,
            |a| event(a).is_some_and(|e| e.mine == Some(answer)),
            what,
        );
    }
    let answered = event(&alice).unwrap();
    assert_eq!(answered.going, vec!["You".to_owned()]);
    assert!(answered.maybe.is_empty() && answered.declined.is_empty());

    // Changing it keeps it one row, at the same address, with its answers.
    form.title = "Meetup, moved".into();
    form.start_time = "19:00".into();
    form.end_time.clear();
    dispatch_to_backend(
        &mut alice,
        &backend,
        Action::Cordn(CordnCommand::ReviseEvent {
            room: room.clone(),
            coordinate: posted.coordinate.clone(),
            draft: chat::event_draft(&form).unwrap(),
        }),
    );
    pump_until(
        &mut alice,
        &backend,
        &mut events,
        |a| sent(a) && event(a).is_some_and(|e| e.edited),
        "the change is on the card",
    );
    let changed = event(&alice).unwrap();
    assert_eq!(changed.coordinate, posted.coordinate);
    assert_eq!(changed.title, "Meetup, moved");
    assert_eq!((changed.start, changed.end), (posted.start + 1_800, None));
    assert_eq!(changed.mine, Some(Answer::Going));

    // Cancelling it leaves the card, marked.
    dispatch_to_backend(
        &mut alice,
        &backend,
        Action::Cordn(CordnCommand::CancelEvent {
            room: room.clone(),
            coordinate: posted.coordinate.clone(),
        }),
    );
    pump_until(
        &mut alice,
        &backend,
        &mut events,
        |a| event(a).is_some_and(|e| e.cancelled),
        "the event is cancelled",
    );
    assert_eq!(event(&alice).unwrap().title, "Meetup, moved");
}

#[test]
fn an_event_about_to_start_reminds_the_one_who_posted_it_once() {
    use hushroom_cordn::chat::calendar::DraftTiming;

    let runtime = Arc::new(BackgroundRuntime::new().unwrap());
    let relay = Arc::new(InMemoryRelay::new());
    let server = runtime.block_on(async { FakeCordnServer::start(relay.clone()) });
    let coord_pk = server.keys.public_key_hex().to_string();
    let dir = tempfile::tempdir().unwrap();
    let (mut alice, backend, mut events) = start_with_app(
        runtime.clone(),
        dir.path(),
        Action::CordnStart(CordnStart::CreateIdentity {
            display_name: "Alice".into(),
        }),
        relay.clone(),
    );
    dispatch_to_backend(
        &mut alice,
        &backend,
        Action::Cordn(CordnCommand::AddCoordinator {
            pubkey: coord_pk.clone(),
            label: "Fake Coordinator".into(),
            relays: vec!["wss://relay.local".into()],
            is_default: true,
        }),
    );
    pump_until(
        &mut alice,
        &backend,
        &mut events,
        |a| a.state.cordn.as_ref().is_some_and(|s| s.coordinators.len() == 1),
        "the coordinator is added",
    );
    dispatch_to_backend(
        &mut alice,
        &backend,
        Action::Cordn(CordnCommand::CreateGroup {
            name: "Builders".into(),
            description: String::new(),
            coordinator: Some(coord_pk.clone()),
            voice: false,
            icon: None,
            picture: None,
            members: Vec::new(),
            admins: Vec::new(),
        }),
    );
    pump_until(
        &mut alice,
        &backend,
        &mut events,
        |a| a.state.rooms.iter().any(|r| r.name == "Builders"),
        "the group is created",
    );
    let room = alice
        .state
        .rooms
        .iter()
        .find(|r| r.name == "Builders")
        .unwrap()
        .id
        .clone();

    /// Applies what the backend says until `done` or for `how_long`,
    /// whichever is first, and gives the reminders seen back.
    fn reminders(
        app: &mut Application,
        backend: &Backend,
        events: &mut UnboundedReceiver<Event>,
        how_long: Duration,
        done: impl Fn(&Application, &[chat::Alert]) -> bool,
    ) -> Vec<chat::Alert> {
        let deadline = Instant::now() + how_long;
        let mut seen = Vec::new();
        while Instant::now() < deadline && !done(app, &seen) {
            while let Ok(event) = events.try_recv() {
                for effect in app.apply(event) {
                    match effect {
                        Effect::Backend(command) => {
                            let _ = backend.send(command);
                        }
                        Effect::Remind(alert) => seen.push(alert),
                        _ => {}
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        seen
    }
    // A loaded machine takes its time: what must happen is waited for, and
    // only what must not happen is given a fixed while.
    const PATIENCE: Duration = Duration::from_secs(60);
    const QUIET: Duration = Duration::from_millis(2_500);
    let post = |app: &mut Application, title: &str, starts_in: i64| {
        let start = (crate::clock::now_ms() / 1000) as i64 + starts_in;
        dispatch_to_backend(
            app,
            &backend,
            Action::Cordn(CordnCommand::PostEvent {
                room: room.clone(),
                draft: chat::EventDraft {
                    title: title.into(),
                    description: String::new(),
                    location: String::new(),
                    link: String::new(),
                    image: String::new(),
                    timing: DraftTiming::Timed {
                        start,
                        end: None,
                        zone: String::new(),
                    },
                },
            }),
        );
    };

    // An event twenty minutes off is not reminded of yet. The group is not
    // open on screen: a reminder does not wait for that.
    post(&mut alice, "Later", 1_200);
    // It is in the list of what is coming up in every group all the same,
    // with the row of the conversation that shows it.
    let coming = |app: &Application| -> Vec<(String, String)> {
        app.state
            .calendars
            .get(&room)
            .into_iter()
            .flatten()
            .map(|listed| (listed.event.title.clone(), listed.item.clone()))
            .collect()
    };
    let mut early = reminders(&mut alice, &backend, &mut events, PATIENCE, |app, _| {
        !coming(app).is_empty()
    });
    early.extend(reminders(
        &mut alice,
        &backend,
        &mut events,
        QUIET,
        |_, _| false,
    ));
    assert!(early.is_empty(), "{early:?}");
    let listed = coming(&alice);
    let [(title, item)] = listed.as_slice() else {
        panic!("expected the one event, got {listed:?}");
    };
    assert_eq!(title, "Later");
    assert!(!item.is_empty());

    // One five minutes off is, as soon as the group has it, and once.
    post(&mut alice, "Standup", 300);
    let first = reminders(&mut alice, &backend, &mut events, PATIENCE, |_, seen| {
        !seen.is_empty()
    });
    let [alert] = first.as_slice() else {
        panic!("expected one reminder, got {first:?}");
    };
    assert_eq!(alert.room, room);
    assert_eq!(alert.title, "Builders");
    assert_eq!(alert.body, "📅 Standup starts in 5 minutes");
    let mut again = reminders(&mut alice, &backend, &mut events, PATIENCE, |app, _| {
        coming(app).len() == 2
    });
    again.extend(reminders(
        &mut alice,
        &backend,
        &mut events,
        QUIET,
        |_, _| false,
    ));
    assert!(again.is_empty(), "{again:?}");
    let mut titles: Vec<String> = coming(&alice).into_iter().map(|(title, _)| title).collect();
    titles.sort();
    assert_eq!(titles, ["Later", "Standup"]);
}

#[test]
fn a_group_is_made_with_its_icon_picture_admins_and_members_at_once() {
    let runtime = Arc::new(BackgroundRuntime::new().unwrap());
    let relay = Arc::new(InMemoryRelay::new());
    let server = runtime.block_on(async { FakeCordnServer::start(relay.clone()) });
    let coord = server.keys.public_key_hex().to_string();
    let alice_dir = tempfile::tempdir().unwrap();
    let bob_dir = tempfile::tempdir().unwrap();
    let (mut alice, alice_backend, mut alice_events) = start_with_app(
        runtime.clone(),
        alice_dir.path(),
        Action::CordnStart(CordnStart::CreateIdentity {
            display_name: "Alice".into(),
        }),
        relay.clone(),
    );
    let (mut bob, bob_backend, mut bob_events) = start_with_app(
        runtime.clone(),
        bob_dir.path(),
        Action::CordnStart(CordnStart::CreateIdentity {
            display_name: "Bob".into(),
        }),
        relay.clone(),
    );
    for (a, b, e) in [
        (&mut alice, &alice_backend, &mut alice_events),
        (&mut bob, &bob_backend, &mut bob_events),
    ] {
        dispatch_to_backend(
            a,
            b,
            Action::Cordn(CordnCommand::AddCoordinator {
                pubkey: coord.clone(),
                label: "Fake Coordinator".into(),
                relays: vec!["wss://relay.local".into()],
                is_default: true,
            }),
        );
        pump_until(
            a,
            b,
            e,
            |st| st.state.cordn.as_ref().is_some_and(|s| s.coordinators.len() == 1),
            "coordinator registered",
        );
        dispatch_to_backend(a, b, Action::RetrySync);
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    while runtime.block_on(async { server.key_packages.lock().await.len() }) < 2 {
        assert!(Instant::now() < deadline, "timed out waiting for 2 key packages");
        std::thread::sleep(Duration::from_millis(15));
    }
    let bob_pk = bob.state.cordn.as_ref().unwrap().pubkey_hex.clone();

    dispatch_to_backend(
        &mut alice,
        &alice_backend,
        Action::Cordn(CordnCommand::CreateGroup {
            name: "Book Club".into(),
            description: "Reading together".into(),
            coordinator: Some(coord.clone()),
            voice: false,
            icon: Some("📚".into()),
            picture: Some("https://example.com/club.png".into()),
            // Someone with no key package on the coordinator can't be
            // added, and the group is made all the same.
            members: vec![bob_pk.clone(), "ab".repeat(32)],
            admins: vec![bob_pk.clone()],
        }),
    );
    pump_until(
        &mut alice,
        &alice_backend,
        &mut alice_events,
        |a| a.state.rooms.iter().any(|r| r.name == "Book Club"),
        "the group is made",
    );
    let room = alice
        .state
        .rooms
        .iter()
        .find(|r| r.name == "Book Club")
        .unwrap()
        .id
        .clone();
    // Bob is invited by a commit of its own, right after.
    let deadline = Instant::now() + Duration::from_secs(10);
    while runtime.block_on(async { server.welcomes.lock().await.is_empty() }) {
        assert!(Instant::now() < deadline, "timed out waiting for Bob's welcome");
        std::thread::sleep(Duration::from_millis(15));
    }
    dispatch_to_backend(&mut alice, &alice_backend, Action::RetrySync);
    pump_until(
        &mut alice,
        &alice_backend,
        &mut alice_events,
        // With two members it shows as a DM with Bob.
        |a| a.state.rooms.iter().any(|r| r.id == room && r.members == 2),
        "the group has Bob in it",
    );
    let details = &alice.state.cordn.as_ref().unwrap().room_details[&room];
    assert_eq!(details.icon.as_deref(), Some("📚"));
    assert_eq!(details.picture.as_deref(), Some("https://example.com/club.png"));
    assert!(details.admins.iter().any(|a| a.eq_ignore_ascii_case(&bob_pk)));
    // The creator stays an admin.
    let alice_pk = alice.state.cordn.as_ref().unwrap().pubkey_hex.clone();
    assert!(details.admins.iter().any(|a| a.eq_ignore_ascii_case(&alice_pk)));

    pump_until(
        &mut alice,
        &alice_backend,
        &mut alice_events,
        |a| {
            a.state
                .notice
                .as_deref()
                .is_some_and(|n| {
                    n.contains("Added 1 directly")
                        && n.contains("share the group link directly")
                })
        },
        "Alice is told to share a link with the unreachable invitee",
    );

    dispatch_to_backend(&mut bob, &bob_backend, Action::Cordn(CordnCommand::PollInbox));
    pump_until(
        &mut bob,
        &bob_backend,
        &mut bob_events,
        |b| b.state.cordn.as_ref().is_some_and(|s| !s.welcomes.is_empty()),
        "Bob is welcomed",
    );
}

#[test]
fn with_auto_load_off_a_linked_picture_waits_for_its_load_button() {
    let runtime = Arc::new(BackgroundRuntime::new().unwrap());
    let relay = Arc::new(InMemoryRelay::new());
    let server = runtime.block_on(async { FakeCordnServer::start(relay.clone()) });
    let coord_pk = server.keys.public_key_hex().to_string();
    let dir = tempfile::tempdir().unwrap();
    let (mut alice, backend, mut events) = start_with_app(
        runtime.clone(),
        dir.path(),
        Action::CordnStart(CordnStart::CreateIdentity {
            display_name: "Alice".into(),
        }),
        relay.clone(),
    );
    dispatch_to_backend(
        &mut alice,
        &backend,
        Action::Cordn(CordnCommand::AddCoordinator {
            pubkey: coord_pk.clone(),
            label: "Fake Coordinator".into(),
            relays: vec!["wss://relay.local".into()],
            is_default: true,
        }),
    );
    pump_until(
        &mut alice,
        &backend,
        &mut events,
        |a| a.state.cordn.as_ref().is_some_and(|s| s.coordinators.len() == 1),
        "the coordinator is added",
    );
    dispatch_to_backend(
        &mut alice,
        &backend,
        Action::Cordn(CordnCommand::CreateGroup {
            name: "Builders".into(),
            description: String::new(),
            coordinator: Some(coord_pk.clone()),
            voice: false,
            icon: None,
            picture: None,
            members: Vec::new(),
            admins: Vec::new(),
        }),
    );
    pump_until(
        &mut alice,
        &backend,
        &mut events,
        |a| a.state.rooms.iter().any(|r| r.name == "Builders"),
        "the group is created",
    );
    let room = alice
        .state
        .rooms
        .iter()
        .find(|r| r.name == "Builders")
        .unwrap()
        .id
        .clone();
    dispatch_to_backend(&mut alice, &backend, Action::SelectRoom(room.clone()));
    pump_until(
        &mut alice,
        &backend,
        &mut events,
        |a| a.state.room_ready && a.state.selected.as_deref() == Some(&room),
        "the group is open",
    );
    dispatch_to_backend(
        &mut alice,
        &backend,
        Action::MediaPrivacy(chat::MediaPrivacy {
            auto_load: false,
            avatars: true,
        }),
    );

    // The test's network fetches nothing: a picture asked for fails at
    // once, and its row says it is unavailable.
    let text = "look https://pics.example.com/cat.png";
    alice.dispatch(Action::SetDraft(text.into()));
    dispatch_to_backend(&mut alice, &backend, Action::Send);
    let row = |a: &Application| a.state.messages.iter().find(|m| m.body == text).cloned();
    pump_until(
        &mut alice,
        &backend,
        &mut events,
        |a| row(a).is_some_and(|m| m.delivery == chat::Delivery::Sent && m.attachments.len() == 1),
        "the message with its linked picture is sent",
    );
    let sent = row(&alice).unwrap();
    assert_eq!(sent.held_media, vec![0], "its picture waits for its button");

    // Nothing asks for it while it waits.
    let deadline = Instant::now() + Duration::from_millis(300);
    while Instant::now() < deadline {
        while let Ok(ev) = events.try_recv() {
            for effect in alice.apply(ev) {
                if let Effect::Backend(cmd) = effect {
                    let _ = backend.send(cmd);
                }
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let waiting = row(&alice).unwrap();
    assert_eq!(waiting.held_media, vec![0]);
    assert!(!waiting.attachments[0].preview_failed, "it wasn't fetched");

    // Pressing Load fetches that one picture, which stays loaded.
    dispatch_to_backend(
        &mut alice,
        &backend,
        Action::LoadMedia {
            item: sent.item.clone(),
            index: 0,
        },
    );
    pump_until(
        &mut alice,
        &backend,
        &mut events,
        |a| row(a).is_some_and(|m| m.held_media.is_empty() && m.attachments[0].preview_failed),
        "the picture is fetched once its button is pressed",
    );
}

#[path = "../../../../hushroom-cordn/tests/support/blossom.rs"]
mod blossom;

/// A reply with custom emoji in its text and two files goes as two
/// messages, as cordn.net sends it: the first file carries the text, its
/// emoji and the reply, the second its own caption and that caption's
/// emoji, each emoji sealed on the message that names it.
#[test]
fn a_draft_with_custom_emoji_and_two_files_goes_as_two_messages() {
    use hushroom_cordn::codec::imeta::{EmojiMedia, Imeta};
    use hushroom_cordn::codec::nip30::BuiltInPack;

    let runtime = Arc::new(BackgroundRuntime::new().unwrap());
    let relay = Arc::new(InMemoryRelay::new());
    let server = runtime.block_on(async { FakeCordnServer::start(relay.clone()) });
    let blossom_url = runtime.block_on(blossom::start());
    let coord_pk = server.keys.public_key_hex().to_string();
    let dir = tempfile::tempdir().unwrap();
    let (mut alice, backend, mut events) = start_with_app(
        runtime.clone(),
        dir.path(),
        Action::CordnStart(CordnStart::CreateIdentity {
            display_name: "Alice".into(),
        }),
        relay.clone(),
    );
    dispatch_to_backend(
        &mut alice,
        &backend,
        Action::Cordn(CordnCommand::SaveRelaySettings {
            discovery_relays: Vec::new(),
            search_relays: Vec::new(),
            blossom_servers: vec![blossom_url.clone()],
        }),
    );
    dispatch_to_backend(
        &mut alice,
        &backend,
        Action::Cordn(CordnCommand::AddCoordinator {
            pubkey: coord_pk.clone(),
            label: "Fake Coordinator".into(),
            relays: vec!["wss://relay.local".into()],
            is_default: true,
        }),
    );
    pump_until(
        &mut alice,
        &backend,
        &mut events,
        |a| a.state.cordn.as_ref().is_some_and(|s| s.coordinators.len() == 1),
        "the coordinator is added",
    );
    dispatch_to_backend(
        &mut alice,
        &backend,
        Action::Cordn(CordnCommand::CreateGroup {
            name: "Photos".into(),
            description: String::new(),
            coordinator: Some(coord_pk.clone()),
            voice: false,
            icon: None,
            picture: None,
            members: Vec::new(),
            admins: Vec::new(),
        }),
    );
    pump_until(
        &mut alice,
        &backend,
        &mut events,
        |a| a.state.rooms.iter().any(|r| r.name == "Photos"),
        "the group is created",
    );
    let room = alice
        .state
        .rooms
        .iter()
        .find(|r| r.name == "Photos")
        .unwrap()
        .id
        .clone();
    dispatch_to_backend(&mut alice, &backend, Action::SelectRoom(room.clone()));
    pump_until(
        &mut alice,
        &backend,
        &mut events,
        |a| a.state.room_ready && a.state.selected.as_deref() == Some(&room),
        "the group is open",
    );

    alice.dispatch(Action::SetDraft("first".into()));
    dispatch_to_backend(&mut alice, &backend, Action::Send);
    let first = |a: &Application| {
        a.state
            .messages
            .iter()
            .find(|m| m.body == "first" && m.delivery == chat::Delivery::Sent)
            .map(|m| m.item.clone())
    };
    pump_until(&mut alice, &backend, &mut events, |a| first(a).is_some(), "the first message is sent");
    let first = first(&alice).unwrap();

    let (one, two) = (BuiltInPack::NAMES[0], BuiltInPack::NAMES[1]);
    let files = tempfile::tempdir().unwrap();
    let png = |name: &str| {
        let path = files.path().join(name);
        image::RgbaImage::from_pixel(4, 4, image::Rgba([200, 30, 30, 255]))
            .save(&path)
            .unwrap();
        path
    };
    let (a, b) = (png("a.png"), png("b.png"));
    let text = format!("hi :{one}:");
    let caption = format!("second :{two}:");
    alice.dispatch(Action::Reply(first.clone()));
    alice.dispatch(Action::SetDraft(text.clone()));
    alice.dispatch(Action::Stage(vec![a, b]));
    alice.dispatch(Action::SetStagedCaption(1, caption.clone()));
    dispatch_to_backend(&mut alice, &backend, Action::Send);

    let with_files = |a: &Application| -> Vec<ChatMessage> {
        a.state
            .messages
            .iter()
            .filter(|m| !m.attachments.is_empty() && m.delivery == chat::Delivery::Sent)
            .map(|m| (**m).clone())
            .collect()
    };
    pump_until(
        &mut alice,
        &backend,
        &mut events,
        |a| with_files(a).len() == 2,
        "both files are sent",
    );
    // Nothing else came of the send: the first message and the two files.
    assert_eq!(alice.state.messages.len(), 3, "no separate text message");
    let sent = with_files(&alice);
    assert_eq!(sent[0].body, text);
    assert_eq!(
        sent[0].reply.as_ref().and_then(|r| r.item.clone()).as_deref(),
        Some(first.as_str()),
        "the reply rides the first file"
    );
    assert!(sent[0].inline_emojis.iter().any(|(sc, _)| sc == one));
    assert_eq!(sent[1].body, caption);
    assert!(sent[1].reply.is_none());
    assert!(sent[1].inline_emojis.iter().any(|(sc, _)| sc == two));

    // On the wire, each message has its own file and its own emoji.
    let gid = cordn_chat::parse_room(&room).unwrap().to_owned();
    let alice_pk = alice.state.cordn.as_ref().unwrap().pubkey_hex.clone();
    let store = hushroom_cordn::store::CordnStore::open(
        &cordn_chat::account_dir(dir.path(), &alice_pk).unwrap(),
    )
    .unwrap();
    let stored = store.messages(&gid).unwrap();
    let tagged = |body: &str| {
        let m = stored.iter().find(|m| m.content == body).unwrap();
        assert!(Imeta::find(&m.tags).is_some(), "{body} carries its file");
        EmojiMedia::find(&m.tags).into_keys().collect::<Vec<_>>()
    };
    assert_eq!(tagged(&text), vec![one.to_owned()]);
    assert_eq!(tagged(&caption), vec![two.to_owned()]);
}

/// `pump_until` for a session that may be replaced: an `Effect::Start`
/// swaps in a new backend on `root`, as the UI does when an account
/// switch asks for the next account's session.
fn pump_until_restarted(
    app: &mut Application,
    session: &mut (Backend, UnboundedReceiver<Event>),
    runtime: &Arc<BackgroundRuntime>,
    root: &std::path::Path,
    relay: &Arc<InMemoryRelay>,
    predicate: impl Fn(&Application) -> bool,
    what: &str,
) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !predicate(app) {
        if Instant::now() >= deadline {
            panic!("timed out waiting for: {what}");
        }
        while let Ok(ev) = session.1.try_recv() {
            for effect in app.apply(ev) {
                match effect {
                    Effect::Backend(cmd) => {
                        let _ = session.0.send(cmd);
                    }
                    Effect::Start(start) => {
                        *session = Backend::start_with_cordn_transport(
                            runtime.clone(),
                            root.to_path_buf(),
                            start,
                            TransportOverride::Fixed(relay.clone()),
                        );
                    }
                    _ => {}
                }
            }
        }
        if !predicate(app) {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// Starts a backend for `start_action` without waiting for it to come up,
/// for starts that are expected to fail.
fn start_fallible(
    runtime: Arc<BackgroundRuntime>,
    root: &std::path::Path,
    start_action: Action,
    relay: Arc<InMemoryRelay>,
) -> (Application, Backend, UnboundedReceiver<Event>) {
    let mut app = Application::default();
    let effects = app.dispatch(start_action);
    let start = effects
        .into_iter()
        .find_map(|e| match e {
            Effect::Start(s) => Some(s),
            _ => None,
        })
        .expect("a start action emits Effect::Start");
    let (backend, events) = Backend::start_with_cordn_transport(
        runtime,
        root.to_path_buf(),
        start,
        TransportOverride::Fixed(relay),
    );
    (app, backend, events)
}

/// An account saved on this device without a running session: its store,
/// key and profile, as a sign-in would leave them.
fn save_account(root: &std::path::Path, keys: &hushroom_cordn::nostr::NostrKeys, name: &str) {
    use hushroom_cordn::nostr::profiles::ProfileDetails;
    let pubkey = keys.public_key_hex().to_owned();
    let dir = cordn_chat::account_dir(root, &pubkey).unwrap();
    let store = CordnStore::open(&dir).unwrap();
    store.set_account(keys, 1_760_000_000).unwrap();
    store
        .upsert_profile(
            &pubkey,
            &ProfileDetails {
                display_name: Some(name.into()),
                ..Default::default()
            },
            1_760_000_000,
        )
        .unwrap();
}

#[test]
fn parking_for_another_account_resumes_it_and_keeps_the_parked_one_whole() {
    use hushroom_cordn::nostr::NostrKeys;

    let runtime = Arc::new(BackgroundRuntime::new().unwrap());
    let relay = Arc::new(InMemoryRelay::new());
    let server = runtime.block_on(async { FakeCordnServer::start(relay.clone()) });
    let coord_pk = server.keys.public_key_hex().to_string();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    // Bob's account is already saved here, empty: no groups, no messages.
    let bob_keys = NostrKeys::generate();
    let bob_pk = bob_keys.public_key_hex().to_owned();
    save_account(root, &bob_keys, "Bob");
    let bob_saved = cordn_chat::saved_accounts(root);
    assert_eq!(bob_saved.len(), 1);
    assert_eq!(bob_saved[0].pubkey, bob_pk);
    assert_eq!(bob_saved[0].name.as_deref(), Some("Bob"));
    assert!(!bob_saved[0].is_locked());

    // Alice signs in, adds the coordinator, makes a group and says something.
    let (mut app, backend, mut events) = start_with_app(
        runtime.clone(),
        root,
        Action::CordnStart(CordnStart::CreateIdentity {
            display_name: "Alice".into(),
        }),
        relay.clone(),
    );
    let alice_pk = app.state.cordn.as_ref().unwrap().pubkey_hex.clone();
    dispatch_to_backend(
        &mut app,
        &backend,
        Action::Cordn(CordnCommand::AddCoordinator {
            pubkey: coord_pk.clone(),
            label: "Fake Coordinator".into(),
            relays: vec!["wss://relay.local".into()],
            is_default: true,
        }),
    );
    pump_until(
        &mut app,
        &backend,
        &mut events,
        |a| a.state.cordn.as_ref().is_some_and(|s| s.coordinators.len() == 1),
        "the coordinator is added",
    );
    dispatch_to_backend(
        &mut app,
        &backend,
        Action::Cordn(CordnCommand::CreateGroup {
            name: "Alice's group".into(),
            description: String::new(),
            coordinator: Some(coord_pk.clone()),
            voice: false,
            icon: None,
            picture: None,
            members: Vec::new(),
            admins: Vec::new(),
        }),
    );
    pump_until(
        &mut app,
        &backend,
        &mut events,
        |a| a.state.rooms.iter().any(|r| r.name == "Alice's group"),
        "the group is created",
    );
    let room = app
        .state
        .rooms
        .iter()
        .find(|r| r.name == "Alice's group")
        .unwrap()
        .id
        .clone();
    dispatch_to_backend(&mut app, &backend, Action::SelectRoom(room.clone()));
    pump_until(
        &mut app,
        &backend,
        &mut events,
        |a| a.state.room_ready && a.state.selected.as_deref() == Some(&room),
        "the group is open",
    );
    app.dispatch(Action::SetDraft("only alice's".into()));
    dispatch_to_backend(&mut app, &backend, Action::Send);
    pump_until(
        &mut app,
        &backend,
        &mut events,
        |a| {
            a.state.sending.is_empty()
                && a
                    .state
                    .messages
                    .iter()
                    .any(|m| m.body == "only alice's" && m.delivery == crate::chat::Delivery::Sent)
        },
        "alice's message is confirmed",
    );
    // A pinned room and a media choice are session state the switch must
    // not carry into Bob's account.
    app.state.pinned.push(room.clone());
    dispatch_to_backend(
        &mut app,
        &backend,
        Action::MediaPrivacy(chat::MediaPrivacy {
            auto_load: false,
            avatars: false,
        }),
    );
    let alice_kps = || {
        runtime.block_on(async {
            server
                .key_packages
                .lock()
                .await
                .iter()
                .filter(|k| k.pk == alice_pk)
                .count()
        })
    };
    let kps_before_park = alice_kps();
    assert!(kps_before_park > 0, "the coordinator holds Alice's packages");

    // Park Alice for Bob: her session ends without signing her out.
    let mut session = (backend, events);
    dispatch_to_backend(
        &mut app,
        &session.0,
        Action::SwitchAccount(Some(bob_pk.clone())),
    );
    pump_until_restarted(
        &mut app,
        &mut session,
        &runtime,
        root,
        &relay,
        |a| {
            a.state.account.is_some()
                && a.state
                    .cordn
                    .as_ref()
                    .is_some_and(|s| s.pubkey_hex == bob_pk)
        },
        "bob's account is resumed",
    );
    // Bob's snapshot is empty: none of Alice's rooms or messages.
    assert!(
        !app.state
            .rooms
            .iter()
            .any(|r| r.name == "Alice's group" || r.id == room),
        "bob sees none of alice's rooms"
    );
    assert!(app.state.messages.is_empty());
    // The pin stayed with Alice's session; the device media choice did not.
    assert!(app.state.pinned.is_empty());
    assert_eq!(
        app.state.media,
        chat::MediaPrivacy {
            auto_load: false,
            avatars: false
        }
    );
    // Parking is not signing out: Alice's key packages were not withdrawn.
    assert_eq!(
        alice_kps(),
        kps_before_park,
        "parking leaves the parked account's key packages published"
    );
    // last-account now names Bob.
    assert_eq!(cordn_chat::last_account(root).as_deref(), Some(bob_pk.as_str()));

    // Park Bob for Alice: her history is all still there.
    dispatch_to_backend(
        &mut app,
        &session.0,
        Action::SwitchAccount(Some(alice_pk.clone())),
    );
    pump_until_restarted(
        &mut app,
        &mut session,
        &runtime,
        root,
        &relay,
        |a| {
            a.state.account.is_some()
                && a.state
                    .cordn
                    .as_ref()
                    .is_some_and(|s| s.pubkey_hex == alice_pk)
        },
        "alice's account is resumed",
    );
    pump_until(
        &mut app,
        &session.0,
        &mut session.1,
        |a| a.state.rooms.iter().any(|r| r.name == "Alice's group"),
        "alice's rooms are listed again",
    );
    // A resumed session opens on direct messages; the group is a channel
    // of its coordinator's server.
    app.dispatch(Action::Navigate(Navigation::Server(cordn_chat::server_id(
        &coord_pk,
    ))));
    dispatch_to_backend(&mut app, &session.0, Action::SelectRoom(room.clone()));
    pump_until(
        &mut app,
        &session.0,
        &mut session.1,
        |a| a.state.room_ready && a.state.selected.as_deref() == Some(&room),
        "alice's group is open again",
    );
    assert!(
        app.state
            .messages
            .iter()
            .any(|m| m.body == "only alice's" && m.delivery == crate::chat::Delivery::Sent),
        "alice's sent message survived the round trip"
    );
}

#[test]
fn signing_out_keeps_the_account_saved_but_a_bare_start_resumes_nothing() {
    let runtime = Arc::new(BackgroundRuntime::new().unwrap());
    let relay = Arc::new(InMemoryRelay::new());
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (mut app, backend, mut events) = start_with_app(
        runtime.clone(),
        root,
        Action::CordnStart(CordnStart::CreateIdentity {
            display_name: "Alice".into(),
        }),
        relay.clone(),
    );
    let alice_pk = app.state.cordn.as_ref().unwrap().pubkey_hex.clone();
    assert_eq!(cordn_chat::last_account(root).as_deref(), Some(alice_pk.as_str()));

    dispatch_to_backend(&mut app, &backend, Action::Logout);
    pump_until(
        &mut app,
        &backend,
        &mut events,
        |a| a.state.account.is_none(),
        "signed out",
    );
    // The account is still saved and still opens — it is only no longer
    // the one a bare start picks.
    assert!(cordn_chat::saved_accounts(root).iter().any(|a| {
        a.pubkey == alice_pk && !a.is_locked()
    }));
    assert!(!root.join("last-account").exists());
    assert_eq!(cordn_chat::last_account(root), None);
    assert_eq!(cordn_chat::startup_account(root), None);

    // Asking for it by name still resumes it.
    let effects = app.dispatch(Action::Restore(alice_pk.clone()));
    let start = effects
        .into_iter()
        .find_map(|e| match e {
            Effect::Start(s) => Some(s),
            _ => None,
        })
        .expect("Action::Restore emits Effect::Start");
    let (backend, events) = Backend::start_with_cordn_transport(
        runtime.clone(),
        root.to_path_buf(),
        start,
        TransportOverride::Fixed(relay.clone()),
    );
    let mut session = (backend, events);
    pump_until_restarted(
        &mut app,
        &mut session,
        &runtime,
        root,
        &relay,
        |a| {
            a.state.account.is_some()
                && a.state
                    .cordn
                    .as_ref()
                    .is_some_and(|s| s.pubkey_hex == alice_pk)
        },
        "alice's saved account is resumed by name",
    );
}

#[test]
fn a_backup_or_secret_that_cannot_be_opened_leaves_no_account_folder() {
    let runtime = Arc::new(BackgroundRuntime::new().unwrap());
    let relay = Arc::new(InMemoryRelay::new());
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    for (start, what) in [
        (
            CordnStart::RestoreBackup {
                backup_json: "not a backup".into(),
                passphrase: None,
                secret_override: None,
            },
            "the bad backup is refused",
        ),
        (
            CordnStart::LoginSecret {
                secret: "not-a-secret-key".into(),
            },
            "the bad secret is refused",
        ),
    ] {
        let (mut app, backend, mut events) =
            start_fallible(runtime.clone(), root, Action::CordnStart(start), relay.clone());
        pump_until(
            &mut app,
            &backend,
            &mut events,
            |a| !a.state.busy && a.state.notice.is_some(),
            what,
        );
        assert!(app.state.account.is_none());
        assert!(app.state.cordn.is_none());
        assert!(cordn_chat::saved_accounts(root).is_empty());
        assert!(
            !root.join("accounts").exists(),
            "a failed sign-in leaves no account folder"
        );
    }
}

#[test]
fn an_account_folder_holding_another_identity_is_locked_not_opened() {
    use hushroom_cordn::nostr::{NostrKeys, profiles::ProfileDetails};

    let runtime = Arc::new(BackgroundRuntime::new().unwrap());
    let relay = Arc::new(InMemoryRelay::new());
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    // A folder named for one account whose store belongs to another: the
    // way a copy or a hand edit leaves it.
    let bob_keys = NostrKeys::generate();
    let bob_pk = bob_keys.public_key_hex().to_owned();
    let folder_pk = NostrKeys::generate().public_key_hex().to_owned();
    let slot = cordn_chat::account_dir(root, &folder_pk).unwrap();
    let store = CordnStore::open(&slot).unwrap();
    store.set_account(&bob_keys, 1_760_000_000).unwrap();
    store
        .upsert_profile(
            &bob_pk,
            &ProfileDetails {
                display_name: Some("Bob".into()),
                ..Default::default()
            },
            1_760_000_000,
        )
        .unwrap();
    drop(store);

    // The picker shows one locked row under the folder's own name, with
    // none of the other account's details.
    let found = cordn_chat::saved_accounts(root);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].pubkey, folder_pk);
    assert!(found[0].is_locked());
    assert_eq!(found[0].name, None);
    assert!(found[0].short_npub.starts_with("npub1"));

    // Resuming by the folder's name is refused before anything opens.
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let error = runtime
        .block_on(cordn_chat::open(
            root,
            &Start::Restore {
                pubkey: folder_pk.clone(),
            },
            TransportOverride::Fixed(relay.clone()),
            &tx,
        ))
        .err()
        .expect("the mismatched folder must not open");
    assert!(
        error.to_string().contains("different identity"),
        "unexpected error: {error}"
    );
    assert!(
        !root.join("last-account").exists(),
        "a refused resume is not noted as the last account"
    );

    // It can still be set aside, and its data comes through untouched.
    let aside = cordn_chat::set_aside(root, &folder_pk).unwrap();
    assert_eq!(
        hushroom_cordn::store::saved_pubkey(&aside).as_deref(),
        Some(bob_pk.as_str()),
        "the set-aside folder still holds the other account's data"
    );
    assert!(cordn_chat::saved_accounts(root).is_empty());
}

#[test]
fn a_requested_room_opens_once_the_room_list_has_it() {
    let mut app = Application::default();
    app.apply(Event::Connected {
        user: "npub180cvv07tjdrrgpa0j7j7tmnyl2yr6yr7l8j4s3evf6u64th6gkwsyjh6w6".into(),
        trusted: true,
        storage: "encrypted",
    });
    app.apply(Event::Sync(true));
    app.apply(Event::Cordn(chat::CordnSnapshot {
        pubkey_hex: "3bf0c63fcb93463407af97a5e5ee64fa883d107ef9e558472c4eb9aaaefa459d".into(),
        npub: "npub180cvv07tjdrrgpa0j7j7tmnyl2yr6yr7l8j4s3evf6u64th6gkwsyjh6w6".into(),
        own_display_name: "Alice".into(),
        default_group_link: instance::active().welcome_group_link.into(),
        ..Default::default()
    }));

    let room_id = cordn_chat::room_id("0011223344556677");
    let coord_pk = "11223344556677889900aabbccddeeff11223344556677889900aabbccddeeff";
    // The welcome's room is announced before the room list carries it:
    // opening waits for the list rather than firing into nothing.
    let early = app.apply(Event::RequestedRoomJoined(room_id.clone()));
    assert!(
        !early
            .iter()
            .any(|effect| matches!(effect, Effect::Backend(Command::Open(_)))),
        "the room cannot open before it is listed"
    );
    assert_ne!(app.state.selected.as_deref(), Some(room_id.as_str()));

    let effects = app.apply(Event::Rooms(RoomIndex {
        rooms: vec![ChatRoom {
            id: room_id.clone(),
            network: Network::Cordn,
            capabilities: Network::Cordn.capabilities(),
            name: "Requested".into(),
            direct: false,
            encrypted: true,
            reacts: Reacts::Any,
            ..preview::preview_room(&room_id, "Requested", false, 0)
        }],
        servers: vec![ChatServer {
            id: cordn_chat::server_id(coord_pk),
            name: "Relay Coord".into(),
            channels: vec![room_id.clone()],
            discord: false,
            ..Default::default()
        }],
    }));
    assert_eq!(app.state.selected.as_deref(), Some(room_id.as_str()));
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::Backend(Command::Open(id)) if *id == room_id
        )),
        "the listed room opens through the usual path"
    );
}

#[tokio::test]
async fn stopping_a_parked_or_logged_out_session_releases_its_runtime_and_sessions() {
    for cmd in [Command::Park, Command::Logout] {
        let dir = tempfile::tempdir().unwrap();
        let relay = Arc::new(InMemoryRelay::new());
        let server = FakeCordnServer::start(relay.clone());
        let coord_pk = server.keys.public_key_hex().to_string();

        let rt = AccountRuntime::create_identity(
            dir.path(),
            Some("Alice"),
            TransportOverride::Fixed(relay),
        )
        .unwrap();
        rt.add_coordinator(&coord_pk, Some("Local"), vec![], true)
            .unwrap();
        rt.reconcile_key_packages(&coord_pk).await.unwrap();
        let _group = rt
            .create_group(Some(&coord_pk), "Room", "", vec![], None)
            .await
            .unwrap();

        let weak = Arc::downgrade(&rt);
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let mut backend = cordn_chat::Cordn::connect(rt, &tx).await;
        // Let background tasks (stream loop, multi-device follow, initial sync) start.
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(weak.strong_count() >= 1);

        assert!(!backend.command(cmd, &tx).await);
        backend.stop().await;

        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while weak.strong_count() > 0 && tokio::time::Instant::now() < deadline {
            tokio::task::yield_now().await;
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(
            weak.strong_count(),
            0,
            "the stopped account runtime and its coordinator sessions must be released"
        );
    }
}

#[test]
fn switching_to_a_locked_account_fails_cleanly_and_allows_resuming_another() {
    use hushroom_cordn::nostr::NostrKeys;

    let runtime = Arc::new(BackgroundRuntime::new().unwrap());
    let relay = Arc::new(InMemoryRelay::new());
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    let locked_keys = NostrKeys::generate();
    let locked_pk = locked_keys.public_key_hex().to_owned();
    save_account(root, &locked_keys, "Locked");
    let locked_dir = cordn_chat::account_dir(root, &locked_pk).unwrap();
    std::fs::write(locked_dir.join("master.key"), [0x99u8; 32]).unwrap();

    let (mut app, backend, events) = start_with_app(
        runtime.clone(),
        root,
        Action::CordnStart(CordnStart::CreateIdentity {
            display_name: "Alice".into(),
        }),
        relay.clone(),
    );
    let alice_pk = app.state.cordn.as_ref().unwrap().pubkey_hex.clone();
    let mut session = (backend, events);

    dispatch_to_backend(
        &mut app,
        &session.0,
        Action::SwitchAccount(Some(locked_pk)),
    );
    pump_until_restarted(
        &mut app,
        &mut session,
        &runtime,
        root,
        &relay,
        |a| a.state.account.is_none() && !a.state.busy && a.state.notice.is_some(),
        "failed switch clears busy and reports the locked reason",
    );
    app.stopped();
    assert!(!app.state.busy);
    assert!(app.state.account.is_none());
    assert_eq!(
        cordn_chat::last_account(root).as_deref(),
        Some(alice_pk.as_str()),
        "failed switch keeps the previous last-account intact"
    );

    // Resuming Alice afterwards still works cleanly.
    let effects = app.dispatch(Action::Restore(alice_pk.clone()));
    let start = effects
        .into_iter()
        .find_map(|e| match e {
            Effect::Start(s) => Some(s),
            _ => None,
        })
        .expect("Action::Restore emits Effect::Start after a failed switch");
    session = Backend::start_with_cordn_transport(
        runtime.clone(),
        root.to_path_buf(),
        start,
        TransportOverride::Fixed(relay.clone()),
    );
    pump_until_restarted(
        &mut app,
        &mut session,
        &runtime,
        root,
        &relay,
        |a| {
            a.state.account.is_some()
                && a.state
                    .cordn
                    .as_ref()
                    .is_some_and(|s| s.pubkey_hex == alice_pk)
        },
        "alice resumes after failed switch",
    );
}

#[test]
fn cordn_pin_chat_emits_command_and_syncs_via_snapshot() {
    let mut app = connected();
    let gid = "11223344556677889900aabbccddeeff11223344556677889900aabbccddeeff";
    let room_id = cordn_chat::room_id(gid);
    app.apply(Event::Rooms(RoomIndex {
        rooms: vec![preview_room(&room_id, "Pinned Chat", false, 1)],
        servers: Vec::new(),
    }));

    // Pinning emits CordnCommand::PinChat
    let effects = app.dispatch(Action::Pin {
        room: room_id.clone(),
        pinned: true,
    });
    assert!(matches!(
        effects.as_slice(),
        [Effect::Backend(Command::Cordn(CordnCommand::PinChat { room, pinned: true }))] if *room == room_id
    ));
    assert!(app.state.pinned.contains(&room_id));

    // Receiving snapshot with a pinned chat keeps it in app.state.pinned
    let mut folders = hushroom_cordn::chat::folders::FolderDoc::default();
    folders = folders.set_pin_chat(gid, true, 100, "d1");
    app.apply(Event::Cordn(chat::CordnSnapshot {
        folders,
        ..Default::default()
    }));
    assert!(app.state.pinned.contains(&room_id));

    // Remote snapshot with unpinned chat removes it from app.state.pinned
    let mut folders2 = hushroom_cordn::chat::folders::FolderDoc::default();
    folders2 = folders2.set_pin_chat(gid, false, 200, "d2");
    app.apply(Event::Cordn(chat::CordnSnapshot {
        folders: folders2,
        ..Default::default()
    }));
    assert!(!app.state.pinned.contains(&room_id));
}

#[test]
fn existing_account_dir_resolves_legacy_and_migrated_locations() {
    let (dir, public_key) = data_folder_of_an_earlier_release();
    let root = dir.path();

    // Before migration, existing_account_dir resolves the legacy folder.
    assert_eq!(
        cordn_chat::existing_account_dir(root, &public_key),
        Some(root.join("staircase"))
    );
    assert_eq!(
        cordn_chat::existing_account_dir(root, &"f".repeat(64)),
        None
    );

    // After migration, existing_account_dir resolves accounts/<pubkey>.
    cordn_chat::adopt_names(root);
    assert!(cordn_chat::adopt_accounts(root));
    assert_eq!(
        cordn_chat::existing_account_dir(root, &public_key),
        cordn_chat::account_dir(root, &public_key)
    );
}
