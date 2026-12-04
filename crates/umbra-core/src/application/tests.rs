use super::{preview::preview_room, *};

use crate::{chat::RoomIndex, sounds::Sound};

/// The sounds among effects, in order.
/// Copies of the rooms or servers a list shares, as a network sends them.
fn owned<T: Clone>(list: &[Arc<T>]) -> Vec<T> {
    list.iter().map(|item| (**item).clone()).collect()
}

fn sounds(effects: &[Effect]) -> Vec<Sound> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Sound(sound) => Some(*sound),
            _ => None,
        })
        .collect()
}

fn connected() -> Application {
    let mut app = Application::default();
    app.apply(Event::Connected {
        user: "@alice:test".into(),
        trusted: true,
        storage: "test",
    });
    app.apply(Event::Sync(true));
    app.apply(Event::Rooms(RoomIndex {
        rooms: vec![
            preview_room("dm", "DM", true, 2),
            preview_room("general", "general", false, 3),
            preview_room("games", "games", false, 3),
            ChatRoom {
                voice: true,
                ..preview_room("lounge", "Lounge", false, 3)
            },
            ChatRoom {
                voice: true,
                ..preview_room("party-voice", "Party", false, 3)
            },
        ],
        servers: vec![ChatServer {
            id: "friends".into(),
            name: "Friends".into(),
            channels: vec![
                "general".into(),
                "games".into(),
                "lounge".into(),
                "party-voice".into(),
            ],
            discord: false,
            muted: false,
            unavailable: false,
            icon: None,
            folder: None,
            hide_muted: false,
            community: false,
            pinned: Vec::new(),
            ..Default::default()
        }],
    }));
    app.apply(Event::Timeline {
        room: "dm".into(),
        messages: timeline(vec![]),
    });
    app
}

#[test]
fn the_requests_screen_stands_in_for_a_conversation() {
    let mut app = connected();
    assert_eq!(app.state.selected.as_deref(), Some("dm"));
    assert!(matches!(
        app.dispatch(Action::OpenDmScreen(DmScreen::Requests))
            .as_slice(),
        [Effect::Backend(Command::CloseRoom)]
    ));
    assert_eq!(app.state.dm_screen, Some(DmScreen::Requests));
    assert_eq!(app.state.selected, None);
    // The lists changing doesn't pick a conversation over it.
    let rooms = owned(&app.state.rooms);
    let servers = owned(&app.state.servers);
    app.apply(Event::Rooms(RoomIndex { rooms, servers }));
    assert_eq!(app.state.dm_screen, Some(DmScreen::Requests));
    assert_eq!(app.state.selected, None);
    // The friends list takes its place, with no conversation to close.
    assert!(
        app.dispatch(Action::OpenDmScreen(DmScreen::Friends))
            .is_empty()
    );
    assert_eq!(app.state.dm_screen, Some(DmScreen::Friends));
    // Choosing a conversation, or a server, closes it.
    app.dispatch(Action::SelectRoom("dm".into()));
    assert_eq!(app.state.dm_screen, None);
    app.dispatch(Action::OpenDmScreen(DmScreen::Requests));
    app.dispatch(Action::Navigate(Navigation::Server("friends".into())));
    assert_eq!(app.state.dm_screen, None);
    assert!(
        app.dispatch(Action::OpenDmScreen(DmScreen::Requests))
            .is_empty(),
        "only among DMs"
    );
}

#[test]
fn locked_channels_show_without_asking_for_their_messages() {
    let mut app = Application::default();
    app.apply(Event::Connected {
        user: "@alice:test".into(),
        trusted: true,
        storage: "test",
    });
    app.apply(Event::Rooms(RoomIndex {
        rooms: vec![
            preview_room("general", "general", false, 3),
            ChatRoom {
                locked: true,
                ..preview_room("secret", "secret", false, 3)
            },
        ],
        servers: vec![ChatServer {
            id: "friends".into(),
            name: "Friends".into(),
            channels: vec!["general".into(), "secret".into()],
            discord: false,
            muted: false,
            unavailable: false,
            icon: None,
            folder: None,
            hide_muted: false,
            community: false,
            pinned: Vec::new(),
            ..Default::default()
        }],
    }));
    app.dispatch(Action::Navigate(Navigation::Server("friends".into())));
    assert!(matches!(
        app.dispatch(Action::SelectRoom("secret".into())).as_slice(),
        [Effect::Backend(Command::CloseRoom)]
    ));
    assert!(app.state.room_ready);
    assert!(app.state.notice.is_some());
}

fn send_command(effects: Vec<Effect>) -> Command {
    match effects.into_iter().next().expect("send effect") {
        Effect::Backend(command @ Command::Send { .. }) => command,
        _ => panic!("expected send command"),
    }
}

#[test]
fn typing_shows_for_the_open_conversation() {
    let mut app = connected();
    let typing = |app: &mut Application, room: &str, names: &[&str]| {
        app.apply(Event::Typing {
            room: room.into(),
            names: names.iter().map(|name| (*name).to_owned()).collect(),
        });
        app.state.typing_line()
    };
    assert_eq!(typing(&mut app, "dm", &["Sam"]), "Sam is typing...");
    assert_eq!(
        typing(&mut app, "dm", &["Sam", "Riley"]),
        "Sam and Riley are typing..."
    );
    assert_eq!(
        typing(&mut app, "dm", &["A", "B", "C", "D"]),
        "Several people are typing..."
    );
    // Typing elsewhere doesn't show here.
    assert_eq!(
        typing(&mut app, "games", &["Sam"]),
        "Several people are typing..."
    );
    assert_eq!(typing(&mut app, "dm", &[]), "");
    // Clearing the draft says this account stopped.
    app.dispatch(Action::SetDraft("Hi".into()));
    assert!(matches!(
        app.dispatch(Action::SetDraft(String::new())).as_slice(),
        [Effect::Backend(Command::Typing { typing: false, .. }), ..]
    ));
}

#[test]
fn notifications_name_the_place_and_open_it() {
    let mut app = connected();
    let notify = |app: &mut Application, room: &str| {
        let effects = app.apply(Event::Notify(chat::Notification {
            room: room.into(),
            author: "Sam".into(),
            body: "Thinking co-op".into(),
            avatar: None,
            mention: false,
        }));
        match effects.as_slice() {
            [Effect::Notify(alert), Effect::Sound(Sound::Message)] => {
                (alert.room.clone(), alert.title.clone())
            }
            _ => panic!("expected one notification and its message sound"),
        }
    };
    assert_eq!(
        notify(&mut app, "games"),
        ("games".into(), "Sam in games".into())
    );
    assert_eq!(
        notify(&mut app, "unknown"),
        ("unknown".into(), "Sam".into())
    );
    // Opening a channel from DMs goes to its server first.
    assert_eq!(app.state.selected.as_deref(), Some("dm"));
    app.dispatch(Action::Open("games".into()));
    assert_eq!(app.state.navigation, Navigation::Server("friends".into()));
    assert_eq!(app.state.selected.as_deref(), Some("games"));
    app.dispatch(Action::Open("dm".into()));
    assert_eq!(app.state.navigation, Navigation::DirectMessages);
    assert_eq!(app.state.selected.as_deref(), Some("dm"));
}

#[test]
fn navigation_restores_each_scope_selection_and_draft() {
    let mut app = connected();
    app.dispatch(Action::SetDraft("DM draft".into()));
    app.dispatch(Action::Navigate(Navigation::Server("friends".into())));
    app.dispatch(Action::SelectRoom("games".into()));
    app.dispatch(Action::SetDraft("Games draft".into()));
    app.dispatch(Action::Navigate(Navigation::DirectMessages));
    assert_eq!(app.state.selected.as_deref(), Some("dm"));
    assert_eq!(app.state.draft(), "DM draft");
    app.dispatch(Action::Navigate(Navigation::Server("friends".into())));
    assert_eq!(app.state.selected.as_deref(), Some("games"));
    assert_eq!(app.state.draft(), "Games draft");
    assert!(app.dispatch(Action::SelectRoom("dm".into())).is_empty());
    assert_eq!(app.state.selected.as_deref(), Some("games"));
}

#[test]
fn the_voice_panels_channel_line_opens_the_call_unless_it_shows() {
    let mut app = connected();
    assert!(app.dispatch(Action::GoToCall).is_empty(), "no call");
    app.state.voice.room = Some("lounge".into());
    app.state.voice.phase = voice::Phase::Connected;
    // From a DM: to the channel's server, and the channel's call.
    app.dispatch(Action::GoToCall);
    assert_eq!(app.state.navigation, Navigation::Server("friends".into()));
    assert_eq!(app.state.selected.as_deref(), Some("lounge"));
    assert!(!app.state.voice_chat);
    assert!(app.dispatch(Action::GoToCall).is_empty(), "already there");
    // A preview voice room has no chat; a Discord voice channel's has.
    let lounge = app.state.rooms.iter_mut().find(|room| room.id == "lounge");
    Arc::make_mut(lounge.unwrap()).network = Network::Discord;
    app.dispatch(Action::ShowVoiceChat(true));
    assert!(
        app.dispatch(Action::GoToCall).is_empty(),
        "its chat is beside the same call"
    );
    assert!(app.state.voice_chat);
    // From another channel of the server.
    app.dispatch(Action::SelectRoom("games".into()));
    app.dispatch(Action::GoToCall);
    assert_eq!(app.state.selected.as_deref(), Some("lounge"));
    // A DM's call goes to the DM, from the server or the friends list.
    app.state.voice.room = Some("dm".into());
    app.dispatch(Action::GoToCall);
    assert_eq!(app.state.navigation, Navigation::DirectMessages);
    assert_eq!(app.state.selected.as_deref(), Some("dm"));
    app.dispatch(Action::OpenDmScreen(DmScreen::Friends));
    app.dispatch(Action::GoToCall);
    assert_eq!(app.state.dm_screen, None);
    assert_eq!(app.state.selected.as_deref(), Some("dm"));
}

#[test]
fn servers_open_their_last_channel_across_runs_or_the_top_one() {
    let mut app = connected();
    app.dispatch(Action::Navigate(Navigation::Server("friends".into())));
    assert_eq!(
        app.state.selected.as_deref(),
        Some("general"),
        "top channel"
    );
    app.dispatch(Action::SelectRoom("games".into()));
    let kept = app.last_channels();
    assert_eq!(kept.get("friends").map(String::as_str), Some("games"));

    let mut next = connected();
    next.remember_channels(kept);
    next.dispatch(Action::Navigate(Navigation::Server("friends".into())));
    assert_eq!(next.state.selected.as_deref(), Some("games"));

    let mut stale = connected();
    stale.remember_channels(HashMap::from([("friends".into(), "gone".into())]));
    stale.dispatch(Action::Navigate(Navigation::Server("friends".into())));
    assert_eq!(stale.state.selected.as_deref(), Some("general"));
}

#[test]
fn members_belong_to_the_selected_text_room() {
    let mut app = connected();
    assert!(!app.state.lists_members(), "one-to-one DMs list no members");
    app.dispatch(Action::Navigate(Navigation::Server("friends".into())));
    assert!(app.state.lists_members() && app.state.members.is_none());
    let member = ChatMember {
        bot: false,
        id: "@bob:test".into(),
        name: "Bob".into(),
        username: None,
        role: Role::Member,
        avatar: None,
        decoration: None,
        nameplate: None,
        style: None,
        group: None,
        presence: None,
        color: None,
        activity: None,
        activities: Default::default(),
        roles: Default::default(),
        timed_out_until: None,
        tag: None,
        group_icon: None,
        role_icon: None,
        boosting_since: None,
    };
    app.apply(Event::Members {
        room: "games".into(),
        members: Ok(vec![member.clone()]),
    });
    assert!(
        app.state.members.is_none(),
        "another room's members are stale"
    );
    app.apply(Event::Members {
        room: "general".into(),
        members: Ok(vec![member]),
    });
    assert!(matches!(&app.state.members, Some(Ok(members)) if members.len() == 1));
    let late = "Discord didn't send this channel's member list.";
    app.apply(Event::Members {
        room: "general".into(),
        members: Err(late),
    });
    assert!(
        matches!(&app.state.members, Some(Ok(members)) if members.len() == 1),
        "the list that came stays"
    );
    app.dispatch(Action::SelectRoom("games".into()));
    assert!(app.state.members.is_none());
    app.apply(Event::Members {
        room: "games".into(),
        members: Err(late),
    });
    assert_eq!(app.state.members, Some(Err(late)), "loading ends");
    app.dispatch(Action::Open("lounge".into()));
    assert!(!app.state.lists_members());

    let mut preview = Application::default();
    preview.dispatch(Action::Preview);
    let Some(Ok(members)) = &preview.state.members else {
        panic!("the preview lists sample members");
    };
    assert_eq!(members[0].role, Role::Admin);
    assert_eq!(
        members.len() as u64,
        preview.state.selected_room().unwrap().members
    );
}

#[test]
fn frequent_reactions_follow_use_and_fill_with_defaults() {
    let mut app = Application::default();
    app.dispatch(Action::Preview);
    assert_eq!(app.frequent_reactions(3), ["👍", "❤️", "😂"]);
    let item = app.state.messages[0].item.clone();
    for key in ["🔥", "🔥", "👀"] {
        app.dispatch(Action::React {
            item: item.clone(),
            key: key.into(),
        });
        // Removing a reaction is not a use.
        if key == "🔥" {
            app.dispatch(Action::React {
                item: item.clone(),
                key: key.into(),
            });
        }
    }
    assert_eq!(app.frequent_reactions(4), ["🔥", "👀", "👍", "❤️"]);
    app.dispatch(Action::Logout);
    assert_eq!(
        app.frequent_reactions(1),
        ["🔥"],
        "counts outlive the session"
    );
    let mut next = Application::default();
    next.remember_reaction_uses(app.reaction_uses().clone());
    assert_eq!(next.frequent_reactions(2), ["🔥", "👀"]);
}

#[test]
fn forwarding_sends_a_message_to_the_conversations_chosen() {
    let mut app = Application::default();
    app.dispatch(Action::Preview);
    let item = app.state.messages[1].item.clone();
    let body = app.state.messages[1].body.clone();
    app.dispatch(Action::StartForward(item.clone()));
    // Choosing again leaves it out; a voice channel can't be chosen.
    app.dispatch(Action::ChooseForward("games".into()));
    app.dispatch(Action::ChooseForward("general".into()));
    app.dispatch(Action::ChooseForward("general".into()));
    app.dispatch(Action::ChooseForward("lounge".into()));
    assert_eq!(app.state.forwarding.as_ref().unwrap().chosen, ["games"]);
    // With one chosen, the dialog closes and the conversation opens, with
    // the forward and the message added after it.
    app.dispatch(Action::Forward("  for you ".into()));
    assert!(app.state.forwarding.is_none());
    assert_eq!(app.state.selected.as_deref(), Some("games"));
    let [.., forward, note] = app.state.messages.as_slice() else {
        panic!("no forward");
    };
    assert!(forward.forwarded && forward.body == body);
    assert_eq!(note.body, "for you");
    assert_eq!(app.state.notice.as_deref(), Some("Message forwarded."));

    let mut app = connected();
    let mut sent = message("e:$bob", false);
    sent.can_forward = true;
    sent.body = "Hello there".into();
    app.apply(Event::Timeline {
        room: "dm".into(),
        messages: timeline(vec![sent]),
    });
    app.dispatch(Action::StartForward("e:$bob".into()));
    assert_eq!(app.state.forwarding.as_ref().unwrap().quote, "Hello there");
    // Up to five, within the message's network, and nothing goes until Send.
    let general = (*app.state.rooms[1]).clone();
    for id in ["c1", "c2", "c3", "c4", "c5"] {
        app.state.rooms.push(Arc::new(ChatRoom {
            id: id.into(),
            ..general.clone()
        }));
    }
    app.state.rooms.push(Arc::new(ChatRoom {
        id: crate::discord::room_id("10", "11"),
        network: Network::Discord,
        ..general.clone()
    }));
    assert!(
        !app.state
            .can_forward_to("dm", app.state.rooms.last().unwrap())
    );
    for id in ["general", "c1", "c2", "c3", "c4", "c5"] {
        assert!(app.dispatch(Action::ChooseForward(id.into())).is_empty());
    }
    assert_eq!(
        app.state.forwarding.as_ref().unwrap().chosen,
        ["general", "c1", "c2", "c3", "c4"]
    );
    for id in ["c2", "c3", "c4"] {
        app.dispatch(Action::ChooseForward(id.into()));
    }
    let effects = app.dispatch(Action::Forward("look".into()));
    let targets: Vec<_> = effects
        .iter()
        .map(|effect| match effect {
            Effect::Backend(Command::Forward {
                room,
                item,
                target,
                note,
                silent: false,
            }) if room == "dm" && item == "e:$bob" && note.as_deref() == Some("look") => {
                target.as_str()
            }
            _ => panic!("not a forward"),
        })
        .collect();
    assert_eq!(targets, ["general", "c1"]);
    assert_eq!(app.state.selected.as_deref(), Some("dm"), "two stay closed");
    // Once both answer, the dialog opens again for where it failed, with
    // the message added and why.
    app.apply(Event::Forwarded {
        room: "general".into(),
        result: Err(ForwardFailure::Forward("refused".into())),
    });
    assert!(app.state.forwarding.is_none());
    app.apply(Event::Forwarded {
        room: "c1".into(),
        result: Ok(()),
    });
    let forwarding = app.state.forwarding.as_ref().unwrap();
    assert_eq!(forwarding.chosen, ["general"]);
    assert_eq!(forwarding.note, "look");
    assert_eq!(
        forwarding.error.as_deref(),
        Some("The message couldn't be forwarded to #general: refused")
    );
    // The message added falling short says so, and doesn't forward again.
    let effects = app.dispatch(Action::Forward(String::new()));
    assert!(matches!(
        effects.as_slice(),
        [Effect::Backend(Command::Forward { note: None, .. }), ..]
    ));
    assert_eq!(app.state.selected.as_deref(), Some("general"));
    app.apply(Event::Forwarded {
        room: "general".into(),
        result: Err(ForwardFailure::Note("too fast".into())),
    });
    assert!(app.state.forwarding.is_none());
    assert_eq!(
        app.state.notice.as_deref(),
        Some("Forwarded, but the message you added didn't go to #general: too fast")
    );
    app.dispatch(Action::Navigate(Navigation::Server("friends".into())));
    assert!(app.state.forwarding.is_none());
}

#[test]
fn discord_forwards_skip_the_note_in_slowmode_and_take_silent() {
    let mut app = connected();
    let channel = |id: &str, slowed| ChatRoom {
        id: crate::discord::room_id("10", id),
        network: Network::Discord,
        capabilities: Network::Discord.capabilities(),
        slowed,
        ..preview_room("x", id, false, 3)
    };
    app.state.rooms = [
        channel("11", false),
        channel("12", true),
        channel("13", false),
    ]
    .map(Arc::new)
    .into();
    app.state.discord_online = true;
    app.state.selected = Some(app.state.rooms[0].id.clone());
    let mut sent = message("d:5", false);
    sent.can_forward = true;
    app.state.messages = Arc::new(timeline(vec![sent]));
    // A Discord message forwards without Matrix's verified device.
    app.state.trusted = false;
    app.dispatch(Action::StartForward("d:5".into()));
    app.dispatch(Action::ChooseForward(app.state.rooms[1].id.clone()));
    app.dispatch(Action::ChooseForward(app.state.rooms[2].id.clone()));
    let notes: Vec<_> = app
        .dispatch(Action::Forward("@silent see this".into()))
        .into_iter()
        .map(|effect| match effect {
            Effect::Backend(Command::Forward {
                note, silent: true, ..
            }) => note,
            _ => panic!("not a forward"),
        })
        .collect();
    assert_eq!(notes, [None, Some("see this".into())]);
}

#[test]
fn discord_forwards_list_places_as_discords_dialog_does() {
    let mut app = connected();
    let place = |guild: &str, id: &str, name: &str| ChatRoom {
        id: crate::discord::room_id(guild, id),
        name: name.into(),
        network: Network::Discord,
        capabilities: Network::Discord.capabilities(),
        direct: guild == "@me",
        ..preview_room("x", id, false, 3)
    };
    app.state.rooms = [
        ChatRoom {
            person: Some("1".into()),
            ..place("@me", "20", "Bob")
        },
        place("@me", "21", "weekend plans"),
        place("10", "11", "general"),
        place("10", "12", "games"),
        place("10", "13", "game-night"),
        place("10", "14", "chat"),
    ]
    .map(Arc::new)
    .into();
    let id = |channel| crate::discord::room_id("10", channel);
    let (games, chat) = (id("12"), id("14"));
    app.state.discord_online = true;
    app.state.places_used.visit(&games, crate::clock::now_ms());
    app.state.places_used.visit(&chat, crate::clock::now_ms());
    app.state.selected = Some(chat);
    let mut sent = message("d:5", false);
    sent.can_forward = true;
    app.state.messages = Arc::new(timeline(vec![sent]));
    let effects = app.dispatch(Action::StartForward("d:5".into()));
    assert!(matches!(
        effects[..],
        [Effect::Backend(Command::Discord(
            DiscordCommand::PlacesUsed
        ))]
    ));
    let now = crate::clock::now_ms();
    let used = |total, days: &[u64]| crate::chat::PlaceUses {
        total,
        recent: days.iter().map(|days| now - days * 86_400_000).collect(),
    };
    app.apply(Event::PlacesUsed(Ok(vec![
        ("11".into(), used(50, &[0, 0, 0, 0, 0])),
        ("20".into(), used(1, &[0])),
        ("13".into(), used(2, &[30])),
    ])));
    let listed = |app: &Application| -> Vec<String> {
        app.state
            .forward_places()
            .iter()
            .map(|room| room.name.clone())
            .collect()
    };
    // Those opened lately, then those used most; not the message's own.
    assert_eq!(listed(&app), ["games", "general", "Bob", "game-night"]);
    app.dispatch(Action::SearchForward("night".into()));
    assert_eq!(listed(&app), ["game-night"]);
    // Choosing clears the search, and lists those chosen first.
    app.dispatch(Action::ChooseForward(id("13")));
    assert_eq!(app.state.forwarding.as_ref().unwrap().query, "");
    assert_eq!(listed(&app), ["game-night", "games", "general", "Bob"]);
    // A search ranks by the name, then by how much a place is used, which
    // opening it here counts too.
    app.dispatch(Action::SearchForward("g".into()));
    assert_eq!(listed(&app), ["general", "games", "game-night"]);
    app.dispatch(Action::SearchForward("@b".into()));
    assert_eq!(listed(&app), ["Bob"]);
    app.dispatch(Action::SearchForward("#e".into()));
    assert_eq!(listed(&app), ["general", "games", "game-night"]);
    app.dispatch(Action::SearchForward("e".into()));
    assert_eq!(
        listed(&app),
        ["general", "games", "game-night", "weekend plans"]
    );
}

#[test]
fn the_quick_switcher_finds_places_as_discords_does() {
    // Matrix rooms, with a Space as the server.
    let mut app = connected();
    app.state.rooms.extend(
        [
            ChatRoom {
                locked: true,
                ..preview_room("staff", "staff", false, 3)
            },
            ChatRoom {
                category: crate::discord::REQUESTS.into(),
                request: true,
                ..preview_room("request", "Ronja", true, 2)
            },
        ]
        .map(Arc::new),
    );
    app.dispatch(Action::Open("dm".into()));
    app.dispatch(Action::Open("games".into()));
    app.dispatch(Action::Open("general".into()));
    let listed = |app: &Application| -> Vec<String> {
        app.state
            .switcher_places()
            .iter()
            .map(|place| place.name().to_owned())
            .collect()
    };
    assert!(listed(&app).is_empty(), "closed");
    app.dispatch(Action::ToggleSwitcher);
    // Those opened lately, but not the one open.
    assert_eq!(listed(&app), ["games", "DM"]);
    // A search finds servers too, those as good by name, but not what this
    // account can't read, nor message requests.
    app.dispatch(Action::SearchSwitcher("s".into()));
    assert_eq!(listed(&app), ["Friends", "games"]);
    app.dispatch(Action::SearchSwitcher("g".into()));
    assert_eq!(listed(&app), ["games", "general", "Lounge"]);
    app.dispatch(Action::SearchSwitcher("ronja".into()));
    assert!(listed(&app).is_empty());
    app.dispatch(Action::SearchSwitcher("#g".into()));
    assert_eq!(listed(&app), ["games", "general"]);
    app.dispatch(Action::SearchSwitcher("!".into()));
    assert_eq!(listed(&app), ["Lounge", "Party"]);
    app.dispatch(Action::SearchSwitcher("*f".into()));
    assert_eq!(listed(&app), ["Friends"]);
    // Going to a place closes it; a server shows its channel shown last.
    app.dispatch(Action::SwitchTo("dm".into()));
    assert!(app.state.switcher.is_none());
    assert_eq!(app.state.navigation, Navigation::DirectMessages);
    assert_eq!(app.state.selected.as_deref(), Some("dm"));
    app.dispatch(Action::ToggleSwitcher);
    app.dispatch(Action::SwitchTo("friends".into()));
    assert_eq!(app.state.navigation, Navigation::Server("friends".into()));
    assert_eq!(app.state.selected.as_deref(), Some("general"));
    app.dispatch(Action::ToggleSwitcher);
    app.dispatch(Action::ToggleSwitcher);
    assert!(app.state.switcher.is_none());
    // A dialog keeps the keyboard.
    app.dispatch(Action::OpenNewDm);
    assert!(app.state.new_dm.is_some());
    app.dispatch(Action::ToggleSwitcher);
    assert!(app.state.switcher.is_none());
}

#[test]
fn discord_forwards_list_eight_places_opened_lately_that_can_take_them() {
    let mut app = connected();
    let channel = |id: u32| ChatRoom {
        id: crate::discord::room_id("10", &id.to_string()),
        name: format!("c{id}"),
        network: Network::Discord,
        capabilities: Network::Discord.capabilities(),
        ..preview_room("x", "x", false, 3)
    };
    app.state.rooms = (11..=20).map(channel).map(Arc::new).collect();
    app.state.discord_online = true;
    // Matrix rooms opened in between take room among those kept, but not
    // among those listed.
    for id in 11..=20 {
        let room = crate::discord::room_id("10", &id.to_string());
        app.state.places_used.visit(&room, crate::clock::now_ms());
        app.state
            .places_used
            .visit(&format!("!m{id}:test"), crate::clock::now_ms());
    }
    app.state.selected = Some(crate::discord::room_id("10", "20"));
    let mut sent = message("d:5", false);
    sent.can_forward = true;
    app.state.messages = Arc::new(timeline(vec![sent]));
    app.dispatch(Action::StartForward("d:5".into()));
    let listed: Vec<String> = app
        .state
        .forward_places()
        .iter()
        .map(|room| room.name.clone())
        .collect();
    // Those opened lately but the message's own, then the others used.
    assert_eq!(
        listed,
        [
            "c19", "c18", "c17", "c16", "c15", "c14", "c13", "c11", "c12"
        ]
    );
}

#[test]
fn room_membership_loss_moves_selection_and_server_loss_returns_to_dms() {
    let mut app = connected();
    app.dispatch(Action::Navigate(Navigation::Server("friends".into())));
    app.dispatch(Action::SelectRoom("games".into()));
    app.dispatch(Action::SetDraft("Keep me".into()));
    let rooms = app
        .state
        .rooms
        .iter()
        .filter(|room| room.id != "games")
        .map(|room| (**room).clone())
        .collect();
    let servers = owned(&app.state.servers);
    app.apply(Event::Rooms(RoomIndex { rooms, servers }));
    assert_eq!(app.state.selected.as_deref(), Some("general"));
    let rooms = owned(&app.state.rooms);
    app.apply(Event::Rooms(RoomIndex {
        rooms,
        servers: vec![],
    }));
    assert_eq!(app.state.navigation, Navigation::DirectMessages);
    assert_eq!(app.state.selected.as_deref(), Some("dm"));
}

/// Rows as a backend sends them.
fn timeline(messages: Vec<ChatMessage>) -> Vec<Arc<ChatMessage>> {
    messages.into_iter().map(Arc::new).collect()
}

fn message(item: &str, own: bool) -> ChatMessage {
    ChatMessage {
        id: item.into(),
        item: item.into(),
        author: if own { "Alice" } else { "Bob" }.into(),
        body: format!("Body of {item}"),
        own,
        can_reply: true,
        can_edit: own,
        can_delete: own,
        can_react: true,
        ..Default::default()
    }
}

#[test]
fn failed_sends_keep_the_draft_and_newer_drafts_survive_confirmation() {
    let mut app = connected();
    assert!(matches!(
        app.dispatch(Action::SetDraft("First".into())).as_slice(),
        [
            Effect::Backend(Command::Typing { room: typing, typing: true }),
            Effect::Backend(Command::SaveDraft { room, body }),
        ] if typing == "dm" && room == "dm" && body == "First"
    ));
    assert!(app.dispatch(Action::SetDraft("First".into())).is_empty());
    assert!(matches!(
        send_command(app.dispatch(Action::Send)),
        Command::Send { reply: None, .. }
    ));
    assert!(app.dispatch(Action::Send).is_empty(), "one send at a time");
    app.apply(Event::SendResult {
        room: "dm".into(),
        body: "First".into(),
        result: Err("offline".to_string()),
    });
    assert_eq!(app.state.draft(), "First");
    assert_eq!(app.state.notice.as_deref(), Some("offline"));
    send_command(app.dispatch(Action::Send));
    app.dispatch(Action::SetDraft("Next message".into()));
    app.apply(Event::SendResult {
        room: "dm".into(),
        body: "First".into(),
        result: Ok(()),
    });
    assert_eq!(app.state.draft(), "Next message");
    assert!(app.state.sending.is_none());
    app.dispatch(Action::Navigate(Navigation::Server("friends".into())));
    app.dispatch(Action::SetDraft("Other room draft".into()));
    app.apply(Event::SendResult {
        room: "dm".into(),
        body: "Next message".into(),
        result: Ok(()),
    });
    assert_eq!(app.state.draft(), "Other room draft");
}

#[test]
fn up_in_an_empty_composer_edits_the_newest_own_message() {
    let mut app = connected();
    app.apply(Event::Timeline {
        room: "dm".into(),
        messages: timeline(vec![
            message("e:$old", true),
            message("e:$mine", true),
            message("e:$bob", false),
        ]),
    });
    app.dispatch(Action::EditLast);
    let editing = app.state.edit().expect("editing");
    assert_eq!(editing.item, "e:$mine");
    assert_eq!(editing.text, "Body of e:$mine");
    assert_eq!(app.state.draft(), "", "the composer is left alone");
}

#[test]
fn blocked_messages_can_leave_the_timeline_and_come_back() {
    let mut app = connected();
    let blocked = ChatMessage {
        blocked: true,
        ..message("e:$troll", false)
    };
    app.apply(Event::Timeline {
        room: "dm".into(),
        messages: timeline(vec![message("e:$bob", false), blocked]),
    });
    let items = |app: &Application| -> Vec<String> {
        app.state
            .messages
            .iter()
            .map(|message| message.item.clone())
            .collect()
    };
    assert_eq!(items(&app), ["e:$bob", "e:$troll"], "collapsed, not hidden");
    app.dispatch(Action::HideBlocked(true));
    assert_eq!(items(&app), ["e:$bob"]);
    app.dispatch(Action::HideBlocked(false));
    assert_eq!(items(&app), ["e:$bob", "e:$troll"]);
}

#[test]
fn a_reply_mentions_its_author_unless_switched_off() {
    let mut app = connected();
    app.apply(Event::Timeline {
        room: "dm".into(),
        messages: timeline(vec![message("e:$bob", false)]),
    });
    app.dispatch(Action::ReplyPing(true));
    app.dispatch(Action::Reply("e:$bob".into()));
    assert!(matches!(
        app.state.compose(),
        Some(Compose::Reply { ping: true, .. })
    ));
    app.dispatch(Action::ToggleReplyPing { aside: false });
    app.dispatch(Action::SetDraft("@silent hi".into()));
    let Command::Send { body, options, .. } = send_command(app.dispatch(Action::Send)) else {
        unreachable!()
    };
    assert_eq!(body, "@silent hi", "Matrix has no silent messages");
    assert_eq!(
        options,
        crate::chat::SendOptions {
            quiet_reply: true,
            silent: false
        }
    );
}

#[test]
fn replies_and_saved_drafts_share_one_composer() {
    let mut app = connected();
    app.apply(Event::Timeline {
        room: "dm".into(),
        messages: timeline(vec![message("e:$bob", false), message("e:$mine", true)]),
    });
    app.apply(Event::Draft {
        room: "dm".into(),
        body: "Saved earlier".into(),
    });
    assert_eq!(app.state.draft(), "Saved earlier");
    app.dispatch(Action::SetDraft("Typed now".into()));
    app.apply(Event::Draft {
        room: "dm".into(),
        body: "Stale".into(),
    });
    assert_eq!(app.state.draft(), "Typed now");

    assert!(app.dispatch(Action::Edit("e:$bob".into())).is_empty());
    assert!(app.state.edit().is_none(), "only own messages are editable");
    app.dispatch(Action::Reply("e:$bob".into()));
    assert!(matches!(app.state.compose(), Some(Compose::Reply { author, .. }) if author == "Bob"));
    assert!(matches!(
        send_command(app.dispatch(Action::Send)),
        Command::Send { reply: Some(item), body, .. } if item == "e:$bob" && body == "Typed now"
    ));
    app.apply(Event::SendResult {
        room: "dm".into(),
        body: "Typed now".into(),
        result: Ok(()),
    });
    assert!(app.state.compose().is_none() && app.state.draft().is_empty());
}

/// A room with a message of Bob's and one of this account's. An open edit is
/// its own field, as in Discord's inline editor, so the composer keeps its
/// draft and its reply.
fn editing_app() -> Application {
    let mut app = connected();
    app.apply(Event::Timeline {
        room: "dm".into(),
        messages: timeline(vec![message("e:$bob", false), message("e:$mine", true)]),
    });
    app
}

fn edit_command(effects: Vec<Effect>) -> (String, String) {
    match effects.as_slice() {
        [Effect::Backend(Command::Edit { item, body, .. })] => (item.clone(), body.clone()),
        other => panic!("expected one edit command, got {} effects", other.len()),
    }
}

#[test]
fn an_edit_is_its_own_field_and_leaves_the_composer_alone() {
    let mut app = editing_app();
    app.dispatch(Action::SetDraft("Unsent".into()));
    app.dispatch(Action::Edit("e:$mine".into()));
    let editing = app.state.edit().expect("editing");
    assert_eq!(
        (editing.item.as_str(), editing.text.as_str()),
        ("e:$mine", "Body of e:$mine")
    );
    assert_eq!(app.state.draft(), "Unsent", "the composer keeps its draft");
    // Typing in either field goes to that field alone.
    assert!(
        app.dispatch(Action::SetEditText("Corrected".into()))
            .is_empty(),
        "an edit's text is not saved as a draft"
    );
    assert!(
        !app.dispatch(Action::SetDraft("Unsent too".into()))
            .is_empty()
    );
    assert_eq!(app.state.edit().unwrap().text, "Corrected");
    assert_eq!(app.state.draft(), "Unsent too");
    // Saving sends the edit's text and keeps it open until Discord has it.
    assert_eq!(
        edit_command(app.dispatch(Action::SaveEdit)),
        ("e:$mine".into(), "Corrected".into())
    );
    app.apply(Event::EditResult {
        room: "dm".into(),
        item: "e:$mine".into(),
        result: Err("refused".into()),
    });
    assert_eq!(app.state.edit().expect("still open").text, "Corrected");
    assert_eq!(app.state.draft(), "Unsent too");
    app.dispatch(Action::SaveEdit);
    app.apply(Event::EditResult {
        room: "dm".into(),
        item: "e:$mine".into(),
        result: Ok(()),
    });
    assert!(app.state.edit().is_none());
    assert_eq!(app.state.draft(), "Unsent too", "the draft is still there");
}

#[test]
fn cancelling_an_edit_drops_its_text_and_keeps_the_draft() {
    let mut app = editing_app();
    app.dispatch(Action::SetDraft("Unsent".into()));
    app.dispatch(Action::Edit("e:$mine".into()));
    app.dispatch(Action::SetEditText("Never saved".into()));
    assert!(app.dispatch(Action::CancelEdit).is_empty());
    assert!(app.state.edit().is_none());
    assert_eq!(app.state.draft(), "Unsent");
    // Editing again starts from the message, not from what was dropped.
    app.dispatch(Action::Edit("e:$mine".into()));
    assert_eq!(app.state.edit().unwrap().text, "Body of e:$mine");
}

#[test]
fn a_reply_and_an_edit_are_open_together() {
    let mut app = editing_app();
    app.dispatch(Action::Reply("e:$bob".into()));
    app.dispatch(Action::Edit("e:$mine".into()));
    assert!(matches!(app.state.compose(), Some(Compose::Reply { .. })));
    assert!(app.state.edit().is_some());
    app.dispatch(Action::CancelCompose);
    assert!(app.state.compose().is_none(), "cancelling the reply");
    assert!(app.state.edit().is_some(), "leaves the edit open");
    app.dispatch(Action::Reply("e:$bob".into()));
    app.dispatch(Action::SetDraft("Hi".into()));
    assert!(matches!(
        send_command(app.dispatch(Action::Send)),
        Command::Send { reply: Some(item), body, .. } if item == "e:$bob" && body == "Hi"
    ));
    assert!(app.state.edit().is_some(), "sending doesn't touch the edit");
}

#[test]
fn only_one_message_is_edited_at_a_time_in_a_room() {
    let mut app = editing_app();
    app.apply(Event::Timeline {
        room: "dm".into(),
        messages: timeline(vec![message("e:$one", true), message("e:$two", true)]),
    });
    app.dispatch(Action::Edit("e:$one".into()));
    app.dispatch(Action::SetEditText("half".into()));
    app.dispatch(Action::Edit("e:$two".into()));
    let editing = app.state.edit().unwrap();
    assert_eq!(
        (editing.item.as_str(), editing.text.as_str()),
        ("e:$two", "Body of e:$two")
    );
}

#[test]
fn saving_an_edit_that_changed_nothing_just_closes_it() {
    let mut app = editing_app();
    app.dispatch(Action::Edit("e:$mine".into()));
    assert!(app.dispatch(Action::SaveEdit).is_empty(), "nothing is sent");
    assert!(app.state.edit().is_none());
}

#[test]
fn saving_an_empty_edit_asks_whether_to_delete_the_message() {
    let mut app = editing_app();
    app.dispatch(Action::Edit("e:$mine".into()));
    app.dispatch(Action::SetEditText("  \n".into()));
    assert!(app.dispatch(Action::SaveEdit).is_empty(), "nothing is sent");
    assert_eq!(app.state.confirm_delete.as_deref(), Some("e:$mine"));
    assert!(
        app.state.edit().is_some(),
        "the edit stays open behind the question"
    );
    // Keeping the message goes back to editing it.
    app.dispatch(Action::CancelDelete);
    assert!(app.state.confirm_delete.is_none());
    assert_eq!(app.state.edit().unwrap().item, "e:$mine");
    // Deleting it ends the edit with the message.
    app.dispatch(Action::SaveEdit);
    let effects = app.dispatch(Action::ConfirmDelete);
    assert!(matches!(
        effects.as_slice(),
        [Effect::Backend(Command::Delete { item, .. })] if item == "e:$mine"
    ));
    assert!(app.state.edit().is_none());
}

#[test]
fn an_empty_edit_of_a_message_with_files_is_saved_not_deleted() {
    let mut app = editing_app();
    let mut with_file = message("e:$file", true);
    with_file.attachments.push(chat::Attachment {
        name: "a.png".into(),
        description: None,
        size: None,
        image: true,
        dimensions: None,
        preview: None,
        preview_failed: false,
        placement: chat::Placement::Message,
        gif: None,
        spoiler: false,
        video: false,
        url: None,
    });
    app.apply(Event::Timeline {
        room: "dm".into(),
        messages: timeline(vec![with_file]),
    });
    app.dispatch(Action::Edit("e:$file".into()));
    app.dispatch(Action::SetEditText(String::new()));
    assert_eq!(
        edit_command(app.dispatch(Action::SaveEdit)),
        ("e:$file".into(), String::new())
    );
    assert!(app.state.confirm_delete.is_none());
}

#[test]
fn an_edit_ends_with_its_message_or_its_room() {
    let mut app = editing_app();
    app.dispatch(Action::Edit("e:$mine".into()));
    app.dispatch(Action::DeleteNow("e:$mine".into()));
    assert!(
        app.state.edit().is_none(),
        "a deleted message can't be edited"
    );
}

#[test]
fn pinning_a_message_takes_leave_and_unpins_a_pinned_one() {
    let mut app = connected();
    let mut pinned = message("e:$pinned", false);
    pinned.can_pin = true;
    pinned.pinned = true;
    let mut pinnable = message("e:$pinnable", false);
    pinnable.can_pin = true;
    app.apply(Event::Timeline {
        room: "dm".into(),
        messages: timeline(vec![message("e:$bob", false), pinnable, pinned]),
    });
    assert!(app.dispatch(Action::PinMessage("e:$bob".into())).is_empty());
    assert!(matches!(
        app.dispatch(Action::PinMessage("e:$pinnable".into())).as_slice(),
        [Effect::Backend(Command::Pin { room, item, pinned: true })]
            if room == "dm" && item == "e:$pinnable"
    ));
    assert!(matches!(
        app.dispatch(Action::PinMessage("e:$pinned".into()))
            .as_slice(),
        [Effect::Backend(Command::Pin { pinned: false, .. })]
    ));
}

#[test]
fn only_an_answer_only_this_account_sees_is_dismissed() {
    let mut app = connected();
    let mut ephemeral = message("d:5", false);
    ephemeral.flags = 1 << 6;
    app.apply(Event::Timeline {
        room: "dm".into(),
        messages: timeline(vec![message("d:4", false), ephemeral]),
    });
    assert!(
        app.dispatch(Action::DismissEphemeral("d:4".into()))
            .is_empty()
    );
    assert!(matches!(
        app.dispatch(Action::DismissEphemeral("d:5".into())).as_slice(),
        [Effect::Backend(Command::Discord(DiscordCommand::DismissEphemeral { room, item }))]
            if room == "dm" && item == "d:5"
    ));
}

#[test]
fn deletion_needs_confirmation_and_queue_actions_need_a_pending_message() {
    let mut app = connected();
    let mut pending = message("t:txn", true);
    pending.delivery = chat::Delivery::Failed;
    app.apply(Event::Timeline {
        room: "dm".into(),
        messages: timeline(vec![
            message("e:$bob", false),
            message("e:$mine", true),
            message("e:$other", true),
            pending,
        ]),
    });
    app.dispatch(Action::RequestDelete("e:$bob".into()));
    assert!(app.state.confirm_delete.is_none());
    app.dispatch(Action::RequestDelete("e:$mine".into()));
    app.dispatch(Action::CancelDelete);
    assert!(app.dispatch(Action::ConfirmDelete).is_empty());
    app.dispatch(Action::RequestDelete("e:$mine".into()));
    assert!(matches!(
        app.dispatch(Action::ConfirmDelete).as_slice(),
        [Effect::Backend(Command::Delete { item, .. })] if item == "e:$mine"
    ));
    // Shift's quick Delete doesn't ask, and leaves another message's
    // question alone.
    app.dispatch(Action::RequestDelete("e:$mine".into()));
    assert!(app.dispatch(Action::DeleteNow("e:$bob".into())).is_empty());
    assert_eq!(app.state.confirm_delete.as_deref(), Some("e:$mine"));
    assert!(matches!(
        app.dispatch(Action::DeleteNow("e:$other".into())).as_slice(),
        [Effect::Backend(Command::Delete { item, .. })] if item == "e:$other"
    ));
    assert_eq!(app.state.confirm_delete.as_deref(), Some("e:$mine"));
    // A quick Delete of the message being asked about ends the question.
    assert!(matches!(
        app.dispatch(Action::DeleteNow("e:$mine".into())).as_slice(),
        [Effect::Backend(Command::Delete { item, .. })] if item == "e:$mine"
    ));
    assert!(app.state.confirm_delete.is_none());
    assert!(app.dispatch(Action::Retry("e:$mine".into())).is_empty());
    assert!(matches!(
        app.dispatch(Action::Retry("t:txn".into())).as_slice(),
        [Effect::Backend(Command::Retry { .. })]
    ));
    assert!(matches!(
        app.dispatch(Action::CancelSend("t:txn".into())).as_slice(),
        [Effect::Backend(Command::Cancel { .. })]
    ));
    assert!(matches!(
        app.dispatch(Action::React { item: "e:$bob".into(), key: "👍".into() }).as_slice(),
        [Effect::Backend(Command::React { key, .. })] if key == "👍"
    ));
    app.state.trusted = false;
    assert!(
        app.dispatch(Action::React {
            item: "e:$bob".into(),
            key: "👍".into()
        })
        .is_empty()
    );
    assert!(!app.state.can_attach());
}

#[test]
fn files_wait_in_the_composer_until_sent() {
    let folder = tempfile::tempdir().unwrap();
    let file = |name: &str, size: u64| {
        let path = folder.path().join(name);
        std::fs::File::create(&path).unwrap().set_len(size).unwrap();
        path
    };
    let (picture, notes) = (file("cat.png", 3), file("notes.txt", 2048));
    let big = file("big.mov", 51 * 1024 * 1024);
    let mut app = connected();
    assert!(!app.state.can_send(), "nothing to send yet");
    app.dispatch(Action::Stage(vec![picture.clone(), big, notes.clone()]));
    let staged: Vec<_> = app
        .state
        .staged()
        .iter()
        .map(|file| (file.name.as_str(), file.image))
        .collect();
    assert_eq!(staged, [("cat.png", true), ("notes.txt", false)]);
    assert_eq!(
        app.state.notice.as_deref(),
        Some("big.mov is 51 MB; files here can be up to 50 MB.")
    );
    app.dispatch(Action::Unstage(1));
    app.dispatch(Action::Stage(vec![notes.clone()]));
    assert!(app.state.can_send(), "files alone make a message");
    let Command::Send { body, files, .. } = send_command(app.dispatch(Action::Send)) else {
        unreachable!()
    };
    assert_eq!(
        (body.as_str(), files.clone()),
        ("", vec![picture.clone().into(), notes.clone().into()])
    );
    app.apply(Event::SendResult {
        room: "dm".into(),
        body,
        result: Ok(()),
    });
    assert!(
        app.state.staged().is_empty(),
        "sent files leave the composer"
    );
    // Only a network with spoilers marks files as them.
    app.dispatch(Action::Stage(vec![picture.clone(), notes.clone()]));
    app.dispatch(Action::ToggleSpoiler(0));
    assert!(
        !app.state.staged()[0].spoiler,
        "Matrix has no spoiler files"
    );
    let room = app
        .state
        .rooms
        .iter_mut()
        .map(Arc::make_mut)
        .find(|room| room.id == "dm")
        .unwrap();
    room.capabilities = Network::Discord.capabilities();
    app.dispatch(Action::ToggleSpoiler(1));
    app.dispatch(Action::ToggleSpoiler(1));
    app.dispatch(Action::ToggleSpoiler(0));
    let Command::Send { files, .. } = send_command(app.dispatch(Action::Send)) else {
        unreachable!()
    };
    let spoilers: Vec<_> = files.iter().map(|file| file.spoiler).collect();
    assert_eq!(spoilers, [true, false]);
    app.apply(Event::SendResult {
        room: "dm".into(),
        body: String::new(),
        result: Ok(()),
    });
    app.dispatch(Action::Stage(vec![picture.clone(); chat::MAX_FILES + 1]));
    assert_eq!(app.state.staged().len(), chat::MAX_FILES);
    assert_eq!(
        app.state.notice.as_deref(),
        Some("A message carries up to 10 files.")
    );
    assert!(!app.state.can_attach());
    app.state.notice = None;
    app.dispatch(Action::Stage(vec![picture]));
    assert_eq!(
        app.state.notice.as_deref(),
        Some("A message carries up to 10 files."),
        "a paste into a full message says why it's refused"
    );
}

#[test]
fn a_drop_is_refused_whole_as_discords_client_refuses_it() {
    let folder = tempfile::tempdir().unwrap();
    let file = |name: &str, size: u64| {
        let path = folder.path().join(name);
        std::fs::File::create(&path).unwrap().set_len(size).unwrap();
        path
    };
    let (picture, big) = (file("cat.png", 3), file("big.mov", 51 * 1024 * 1024));
    let mut app = connected();
    assert_eq!(app.state.drop_refusal(std::slice::from_ref(&picture)), None);
    let refusal = app.state.drop_refusal(&[picture.clone(), big]).unwrap();
    assert_eq!(
        (refusal.title(), refusal.help()),
        (
            "Your files are too powerful",
            "Max file size is 50.00 MB please.".into()
        )
    );
    let refusal = app
        .state
        .drop_refusal(&[picture.clone(), folder.path().into()])
        .unwrap();
    assert_eq!(refusal, chat::Refusal::Invalid, "a folder isn't a file");
    assert_eq!(app.state.drop_refusal(&[]), Some(chat::Refusal::Invalid));
    // The files already waiting count.
    app.dispatch(Action::Stage(vec![picture.clone(); 4]));
    assert_eq!(app.state.drop_refusal(&vec![picture.clone(); 6]), None);
    let refusal = app.state.drop_refusal(&vec![picture; 7]).unwrap();
    assert_eq!(
        (refusal.title(), refusal.help()),
        (
            "Too many uploads!",
            "You can only upload 10 files at a time!".into()
        )
    );
}

#[test]
fn uploads_name_their_destination_as_discord_does() {
    let mut app = connected();
    fn room(app: &mut Application) -> &mut ChatRoom {
        let id = app.state.selected.clone().unwrap();
        app.state
            .rooms
            .iter_mut()
            .map(Arc::make_mut)
            .find(|room| room.id == id)
            .unwrap()
    }
    room(&mut app).name = "Sam".into();
    room(&mut app).direct = true;
    room(&mut app).members = 2;
    room(&mut app).person = Some("sam".into());
    assert_eq!(app.state.upload_destination(), "@Sam");
    room(&mut app).members = 3;
    assert_eq!(app.state.upload_destination(), "Sam", "a group DM");
    room(&mut app).direct = false;
    assert_eq!(app.state.upload_destination(), "#Sam");
    room(&mut app).parent = Some("general".into());
    assert_eq!(app.state.upload_destination(), "\"Sam\"", "a thread");
}

#[test]
fn stopped_transport_unblocks_retry_and_failed_logout_keeps_session() {
    let mut app = connected();
    app.dispatch(Action::SetDraft("Retry me".into()));
    let first = send_command(app.dispatch(Action::Send));
    app.backend_failed(&first);
    assert!(app.state.sending.is_none());
    assert_eq!(app.state.draft(), "Retry me");
    let retry = send_command(app.dispatch(Action::Send));
    app.backend_failed(&retry);
    assert!(matches!(
        app.dispatch(Action::Logout).as_slice(),
        [Effect::Backend(Command::Logout)]
    ));
    app.backend_failed(&Command::Logout);
    assert!(!app.state.busy);
    assert_eq!(app.state.account.as_deref(), Some("@alice:test"));
    app.dispatch(Action::Logout);
    app.apply(Event::Error(
        "Sign-out failed. Your session is kept.".into(),
    ));
    assert_eq!(app.state.account.as_deref(), Some("@alice:test"));
    app.dispatch(Action::Logout);
    app.apply(Event::LoggedOut);
    assert!(app.state.account.is_none());
    assert!(app.state.rooms.is_empty());
    assert!(app.state.draft().is_empty());
    assert_eq!(app.state.reset_version, 1);
}

#[test]
fn jumping_shows_a_loaded_message_or_a_window_of_the_messages_around_it() {
    let mut app = connected();
    let message = |item: &str| ChatMessage {
        id: item.into(),
        item: item.into(),
        body: item.into(),
        ..Default::default()
    };
    let show = |app: &mut Application, items: &[&str]| {
        app.apply(Event::Timeline {
            room: "dm".into(),
            messages: timeline(items.iter().map(|item| message(item)).collect()),
        })
    };
    show(&mut app, &["e:20", "e:30"]);
    assert!(app.dispatch(Action::Jump("e:30".into())).is_empty());
    assert_eq!(app.state.jump, Some(("e:30".into(), 0)));

    // One the timeline doesn't have loads the messages around it, which
    // show in its place, rather than every page between.
    let effects = app.dispatch(Action::Jump("e:10".into()));
    assert!(matches!(
        &effects[..],
        [Effect::Backend(Command::Around { room, item })] if room == "dm" && item == "e:10"
    ));
    assert!(
        app.dispatch(Action::Earlier).is_empty(),
        "the window has its own start"
    );
    let before = app.state.messages.clone();
    show(&mut app, &["e:20", "e:30", "e:40"]);
    assert!(
        Arc::ptr_eq(&before, &app.state.messages),
        "the window replaces what showed before"
    );
    app.apply(window("dm", chat::Direction::Around, false));
    assert!(app.state.detached);
    assert_eq!(app.state.jump, Some(("e:30".into(), 0)), "not yet");
    show(&mut app, &["e:9", "e:10", "e:11"]);
    assert_eq!(app.state.jump, Some(("e:10".into(), 1)));
    assert!(app.state.notice.is_none());

    // Scrolling down its end loads newer pages, one at a time, until they
    // reach the newest message.
    let later = |app: &mut Application| {
        matches!(
            app.dispatch(Action::Later).as_slice(),
            [Effect::Backend(Command::Later(room))] if room == "dm"
        )
    };
    assert!(later(&mut app));
    assert!(!later(&mut app), "one page at a time");
    app.apply(Event::HistoryLoaded {
        room: "dm".into(),
        direction: chat::Direction::Later,
        history: chat::History::Failed,
    });
    assert!(app.state.later_failed);
    assert!(later(&mut app), "asking again retries");
    app.apply(window("dm", chat::Direction::Later, false));
    assert!(app.state.detached && !app.state.loading_later);
    assert!(later(&mut app));
    app.apply(window("dm", chat::Direction::Later, true));
    assert!(!app.state.detached, "the window reached the present");
    assert!(!later(&mut app), "nothing is after the newest message");

    // Jump to present shows the newest messages again.
    app.dispatch(Action::Jump("e:1".into()));
    app.apply(window("dm", chat::Direction::Around, false));
    show(&mut app, &["e:1", "e:2"]);
    assert!(matches!(
        app.dispatch(Action::JumpToPresent).as_slice(),
        [Effect::Backend(Command::Present(room))] if room == "dm"
    ));
    assert!(!app.state.detached);
    assert!(app.dispatch(Action::JumpToPresent).is_empty());

    // So does sending a message.
    app.dispatch(Action::Jump("e:3".into()));
    app.apply(window("dm", chat::Direction::Around, false));
    show(&mut app, &["e:3"]);
    app.dispatch(Action::SetDraft("Back to now".into()));
    let effects = app.dispatch(Action::Send);
    assert!(matches!(
        &effects[..],
        [
            Effect::Backend(Command::Present(room)),
            Effect::Backend(Command::Send { .. })
        ] if room == "dm"
    ));
    assert!(!app.state.detached);

    // A message that isn't there once its window came was deleted.
    app.dispatch(Action::Jump("e:5".into()));
    app.apply(window("dm", chat::Direction::Around, false));
    show(&mut app, &["e:4", "e:6"]);
    assert!(
        app.state
            .notice
            .as_deref()
            .is_some_and(|notice| notice.contains("couldn't find"))
    );
    // A window that failed to load leaves what showed.
    let jumped = app.state.jump.clone();
    app.dispatch(Action::Jump("e:7".into()));
    app.apply(Event::HistoryLoaded {
        room: "dm".into(),
        direction: chat::Direction::Around,
        history: chat::History::Failed,
    });
    show(&mut app, &["e:4", "e:6"]);
    assert_eq!(app.state.jump, jumped);
    assert_eq!(app.state.messages.len(), 2);

    // Leaving the room lets the window go.
    assert!(app.state.detached);
    app.dispatch(Action::Navigate(Navigation::Server("friends".into())));
    assert!(!app.state.detached);
}

#[test]
fn jumping_into_another_room_opens_it_on_the_message() {
    let mut app = connected();
    let effects = app.dispatch(Action::JumpInRoom {
        room: "games".into(),
        item: "e:1".into(),
    });
    assert_eq!(app.state.selected.as_deref(), Some("games"));
    assert_eq!(
        app.state.navigation,
        Navigation::Server("friends".into()),
        "its server shows"
    );
    let around = effects.iter().position(|effect| {
        matches!(effect, Effect::Backend(Command::Around { room, item }) if room == "games" && item == "e:1")
    });
    let open = effects.iter().rposition(
        |effect| matches!(effect, Effect::Backend(Command::Open(room)) if room == "games"),
    );
    assert!(open < around && around.is_some(), "opened, then focused");
    // What the room shows at first isn't the window, which it waits for.
    app.apply(Event::Timeline {
        room: "games".into(),
        messages: timeline(vec![message("e:50", false)]),
    });
    assert!(!app.state.room_ready);
    app.apply(window("games", chat::Direction::Around, false));
    app.apply(Event::Timeline {
        room: "games".into(),
        messages: timeline(vec![message("e:1", false), message("e:2", false)]),
    });
    assert!(app.state.room_ready && app.state.detached);
    assert_eq!(app.state.jump, Some(("e:1".into(), 0)));
    // In the open room it's an ordinary jump.
    let effects = app.dispatch(Action::JumpInRoom {
        room: "games".into(),
        item: "e:2".into(),
    });
    assert!(effects.is_empty());
    assert_eq!(app.state.jump, Some(("e:2".into(), 1)));
}

#[test]
fn stale_timeline_and_history_events_do_not_replace_the_selected_room() {
    let mut app = connected();
    app.dispatch(Action::Earlier);
    assert!(app.state.loading_history);
    app.apply(more("other"));
    assert!(app.state.loading_history);
    let messages = app.state.messages.clone();
    app.apply(Event::Timeline {
        room: "other".into(),
        messages: timeline(vec![ChatMessage {
            id: "other-0".into(),
            author: "Other".into(),
            body: "Stale".into(),
            time: "now".into(),
            ..Default::default()
        }]),
    });
    assert!(Arc::ptr_eq(&messages, &app.state.messages));
    app.dispatch(Action::Navigate(Navigation::Server("friends".into())));
    assert!(!app.state.room_ready);
    app.apply(Event::Timeline {
        room: "dm".into(),
        messages: timeline(vec![]),
    });
    assert!(!app.state.room_ready);
    app.apply(more("dm"));
    assert!(!app.state.loading_history);
}

/// A page of earlier history arrived, with more before it.
fn more(room: &str) -> Event {
    Event::HistoryLoaded {
        room: room.into(),
        direction: chat::Direction::Earlier,
        history: chat::History::Loaded {
            start: false,
            present: true,
        },
    }
}

/// Messages in `direction` arrived; with `present` they reach the newest.
fn window(room: &str, direction: chat::Direction, present: bool) -> Event {
    Event::HistoryLoaded {
        room: room.into(),
        direction,
        history: chat::History::Loaded {
            start: false,
            present,
        },
    }
}

/// The first page of history arrived.
fn start(room: &str) -> Event {
    Event::HistoryLoaded {
        room: room.into(),
        direction: chat::Direction::Earlier,
        history: chat::History::Loaded {
            start: true,
            present: true,
        },
    }
}

#[test]
fn history_loads_a_page_at_a_time_until_the_first_message() {
    let mut app = connected();
    let earlier = |app: &mut Application| {
        matches!(
            app.dispatch(Action::Earlier).as_slice(),
            [Effect::Backend(Command::Earlier(room))] if room == "dm"
        )
    };
    assert!(earlier(&mut app));
    assert!(!earlier(&mut app), "one page at a time");
    app.apply(more("dm"));
    assert!(earlier(&mut app));
    // A page that fails stops loading until asked again.
    app.apply(Event::HistoryLoaded {
        room: "dm".into(),
        direction: chat::Direction::Earlier,
        history: chat::History::Failed,
    });
    assert!(app.state.history_failed);
    assert!(earlier(&mut app), "asking again retries");
    assert!(!app.state.history_failed);
    app.apply(start("dm"));
    assert!(app.state.history_start);
    assert!(!earlier(&mut app), "nothing is before the first message");
    // Another room starts over.
    app.dispatch(Action::Navigate(Navigation::Server("friends".into())));
    assert!(!app.state.history_start);
    app.dispatch(Action::SelectRoom("dm".into()));
    app.dispatch(Action::Navigate(Navigation::DirectMessages));
    app.apply(Event::Timeline {
        room: "dm".into(),
        messages: timeline(vec![]),
    });
    assert!(!app.state.history_start);
    assert!(earlier(&mut app));
}

#[test]
fn a_timeline_that_drops_its_oldest_messages_has_history_to_load_again() {
    let mut app = connected();
    let message = |item: &str| ChatMessage {
        id: item.into(),
        item: item.into(),
        ..Default::default()
    };
    app.apply(Event::Timeline {
        room: "dm".into(),
        messages: timeline(vec![message("d:1"), message("d:2")]),
    });
    app.dispatch(Action::Earlier);
    app.apply(start("dm"));
    // A new message keeps the first one loaded.
    app.apply(Event::Timeline {
        room: "dm".into(),
        messages: timeline(vec![message("d:1"), message("d:2"), message("d:3")]),
    });
    assert!(app.state.history_start);
    app.apply(Event::Timeline {
        room: "dm".into(),
        messages: timeline(vec![message("d:9")]),
    });
    assert!(!app.state.history_start);
}

#[test]
fn security_gates_are_shared_by_every_ui_adapter() {
    let mut app = connected();
    app.dispatch(Action::SetDraft("Hello".into()));
    app.state.trusted = false;
    assert!(app.dispatch(Action::Send).is_empty());
    assert!(
        app.dispatch(Action::RequestJoinVoice("lounge".into()))
            .is_empty()
    );
    app.state.trusted = true;
    app.state
        .rooms
        .iter_mut()
        .map(Arc::make_mut)
        .find(|room| room.id == "dm")
        .unwrap()
        .encrypted = false;
    assert!(app.dispatch(Action::Send).is_empty());
    app.state
        .rooms
        .iter_mut()
        .map(Arc::make_mut)
        .find(|room| room.id == "lounge")
        .unwrap()
        .encrypted = false;
    assert!(
        app.dispatch(Action::RequestJoinVoice("lounge".into()))
            .is_empty()
    );
    app.dispatch(Action::Navigate(Navigation::Server("friends".into())));
    app.dispatch(Action::SelectRoom("party-voice".into()));
    app.dispatch(Action::SetDraft("Never send text to voice".into()));
    assert!(app.dispatch(Action::Send).is_empty());
    assert!(matches!(
        app.dispatch(Action::RequestJoinVoice("party-voice".into()))
            .as_slice(),
        [Effect::Backend(Command::Voice(voice::Command::Join(_)))]
    ));
}

/// The streams effects watch, by user id.
fn watches(effects: &[Effect]) -> Vec<&str> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Backend(Command::Voice(voice::Command::Watch(user))) => Some(user.as_str()),
            _ => None,
        })
        .collect()
}

fn in_call(id: &str, local: bool, streaming: bool) -> voice::Participant {
    voice::Participant {
        id: id.into(),
        user: id.into(),
        person: id.into(),
        local,
        muted: false,
        deafened: false,
        server_muted: false,
        server_deafened: false,
        speaking: false,
        connected: true,
        problem: None,
        streaming,
        video: None,
        stream_video: None,
        avatar: None,
    }
}

fn call(phase: Phase, room: &str, participants: Vec<voice::Participant>) -> Event {
    Event::Voice(voice::State {
        phase,
        room: Some(room.into()),
        participants,
        ..Default::default()
    })
}

/// `connected()`, with Bob sharing his screen in the Lounge.
fn bob_live_in_lounge() -> Application {
    let mut app = connected();
    let lounge = app
        .state
        .rooms
        .iter_mut()
        .map(Arc::make_mut)
        .find(|room| room.id == "lounge")
        .unwrap();
    lounge.people = vec![chat::VoicePerson {
        id: "@bob:test".into(),
        name: "Bob".into(),
        streaming: true,
        ..Default::default()
    }];
    app
}

fn show_bob(app: &mut Application) -> Vec<Effect> {
    app.dispatch(Action::ShowVoicePerson {
        room: "lounge".into(),
        user: "@bob:test".into(),
    })
}

#[test]
fn someone_in_a_voice_channel_has_a_card_without_being_listed() {
    let mut app = bob_live_in_lounge();
    app.dispatch(Action::SelectRoom("lounge".into()));
    app.dispatch(Action::ShowProfile {
        user: "@bob:test".into(),
        large: false,
    });
    let view = app.state.profile.as_ref().expect("a card");
    assert_eq!(view.profile.name, "Bob");
}

#[test]
fn clicking_someone_sharing_from_outside_a_call_asks_then_watches_once_connected() {
    let mut app = bob_live_in_lounge();
    assert!(watches(&show_bob(&mut app)).is_empty());
    assert_eq!(app.state.selected.as_deref(), Some("lounge"));
    assert_eq!(app.state.switch_voice.as_deref(), Some("lounge"));
    assert!(app.state.pending_watch.is_some());
    // Cancelling keeps the channel shown and forgets the stream.
    app.dispatch(Action::CancelVoiceSwitch);
    assert!(app.state.pending_watch.is_none() && app.state.switch_voice.is_none());
    assert_eq!(app.state.selected.as_deref(), Some("lounge"));

    show_bob(&mut app);
    // Not in a call, joining leaves none.
    assert!(matches!(
        app.dispatch(Action::ConfirmVoiceSwitch).as_slice(),
        [Effect::Backend(Command::Voice(voice::Command::Join(room)))] if room == "lounge"
    ));
    let me = || in_call("@alice:test", true, false);
    assert!(watches(&app.apply(call(Phase::Joining, "lounge", vec![me()]))).is_empty());
    // Discord drops a watch before the call connects, and Bob may show
    // sharing only after.
    assert!(watches(&app.apply(call(Phase::Connected, "lounge", vec![me()]))).is_empty());
    let bob = in_call("@bob:test", false, true);
    assert_eq!(
        watches(&app.apply(call(Phase::Connected, "lounge", vec![me(), bob.clone()]))),
        ["@bob:test"]
    );
    assert!(app.state.pending_watch.is_none());
    // Watched once.
    assert!(watches(&app.apply(call(Phase::Connected, "lounge", vec![me(), bob]))).is_empty());
}

#[test]
fn clicking_someone_sharing_from_another_call_switches_and_forgets_a_failed_join() {
    let mut app = bob_live_in_lounge();
    let me = || in_call("@alice:test", true, false);
    app.apply(call(Phase::Connected, "party-voice", vec![me()]));
    show_bob(&mut app);
    assert_eq!(app.state.switch_voice.as_deref(), Some("lounge"));
    assert!(matches!(
        app.dispatch(Action::ConfirmVoiceSwitch).as_slice(),
        [
            Effect::Backend(Command::Voice(voice::Command::Leave)),
            Effect::Backend(Command::Voice(voice::Command::Join(room))),
        ] if room == "lounge"
    ));
    // Leaving the other call keeps the stream to watch.
    app.apply(Event::Voice(voice::State::default()));
    app.apply(call(Phase::Joining, "lounge", vec![]));
    assert!(app.state.pending_watch.is_some());
    // Joining failed.
    app.apply(Event::Voice(voice::State {
        error: Some("Discord voice took too long to connect. Try again.".into()),
        ..Default::default()
    }));
    assert!(app.state.pending_watch.is_none());
    let bob = in_call("@bob:test", false, true);
    assert!(watches(&app.apply(call(Phase::Connected, "lounge", vec![me(), bob]))).is_empty());
}

#[test]
fn clicking_someone_in_the_call_shows_it_and_watches_at_once() {
    let mut app = bob_live_in_lounge();
    let me = |streaming| in_call("@alice:test", true, streaming);
    let bob = in_call("@bob:test", false, true);
    app.apply(call(Phase::Connected, "lounge", vec![me(true), bob]));
    assert_eq!(watches(&show_bob(&mut app)), ["@bob:test"]);
    assert_eq!(app.state.selected.as_deref(), Some("lounge"));
    assert!(app.state.switch_voice.is_none() && app.state.pending_watch.is_none());
    // Not one's own stream.
    app.dispatch(Action::Open("general".into()));
    let effects = app.dispatch(Action::ShowVoicePerson {
        room: "lounge".into(),
        user: "@alice:test".into(),
    });
    assert!(watches(&effects).is_empty() && app.state.pending_watch.is_none());
    assert_eq!(app.state.selected.as_deref(), Some("lounge"));

    // Until Bob shows sharing in the call, it waits; another room or
    // leaving forgets it.
    app.apply(call(Phase::Connected, "lounge", vec![me(false)]));
    assert!(watches(&show_bob(&mut app)).is_empty());
    assert!(app.state.pending_watch.is_some());
    app.dispatch(Action::Open("general".into()));
    assert!(app.state.pending_watch.is_none());
    show_bob(&mut app);
    app.dispatch(Action::Voice(voice::Command::Leave));
    assert!(app.state.pending_watch.is_none());
}

#[test]
fn clicking_someone_with_only_a_camera_shows_the_channel_without_joining() {
    let mut app = connected();
    let lounge = app
        .state
        .rooms
        .iter_mut()
        .map(Arc::make_mut)
        .find(|room| room.id == "lounge")
        .unwrap();
    lounge.people = vec![chat::VoicePerson {
        id: "@bob:test".into(),
        name: "Bob".into(),
        video: true,
        ..Default::default()
    }];
    let effects = show_bob(&mut app);
    assert_eq!(app.state.selected.as_deref(), Some("lounge"));
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::Backend(Command::Voice(_))))
    );
    assert!(app.state.switch_voice.is_none() && app.state.pending_watch.is_none());
    assert!(!app.state.voice.active());
}

#[test]
fn clicking_a_voice_channel_joins_it_where_you_are_and_asks_before_leaving_another() {
    let mut app = Application::default();
    app.dispatch(Action::Preview);
    assert_eq!(app.state.selected.as_deref(), Some("general"));
    // Joining keeps the channel on screen, as Discord's client does: the
    // call shows in the voice dock.
    app.dispatch(Action::SelectRoom("lounge".into()));
    assert_eq!(app.state.voice.room.as_deref(), Some("lounge"));
    assert_eq!(app.state.selected.as_deref(), Some("general"));
    // Clicking the channel you are in shows its call.
    app.dispatch(Action::SelectRoom("lounge".into()));
    assert_eq!(app.state.selected.as_deref(), Some("lounge"));
    assert!(app.state.switch_voice.is_none());
    // Another server's channel asks first, and still doesn't show.
    app.dispatch(Action::Navigate(Navigation::Server("coop".into())));
    app.dispatch(Action::SelectRoom("looking-for-group".into()));
    app.dispatch(Action::SelectRoom("party-voice".into()));
    assert_eq!(app.state.voice.room.as_deref(), Some("lounge"));
    assert_eq!(app.state.switch_voice.as_deref(), Some("party-voice"));
    app.dispatch(Action::CancelVoiceSwitch);
    assert_eq!(app.state.voice.room.as_deref(), Some("lounge"));
    app.dispatch(Action::SelectRoom("party-voice".into()));
    app.dispatch(Action::ConfirmVoiceSwitch);
    assert_eq!(app.state.voice.room.as_deref(), Some("party-voice"));
    assert_eq!(app.state.selected.as_deref(), Some("looking-for-group"));
    // The voice dock's channel line goes to the call.
    app.dispatch(Action::Navigate(Navigation::Server("friends".into())));
    app.dispatch(Action::Open("party-voice".into()));
    assert_eq!(app.state.selected.as_deref(), Some("party-voice"));
    assert!(!app.state.voice_chat);
    // Coming back to a server restores its voice channel without joining it.
    app.dispatch(Action::Navigate(Navigation::Server("friends".into())));
    app.dispatch(Action::Voice(voice::Command::Leave));
    app.dispatch(Action::Navigate(Navigation::Server("coop".into())));
    assert_eq!(app.state.selected.as_deref(), Some("party-voice"));
    assert!(!app.state.voice.active() && app.state.switch_voice.is_none());
    app.dispatch(Action::SelectRoom("party-voice".into()));
    assert_eq!(app.state.voice.room.as_deref(), Some("party-voice"));
}

#[test]
fn a_voice_channel_whose_chat_mentions_you_opens_its_chat_as_it_joins() {
    let mut app = connected();
    let id = "discord:10:11";
    let mut room = preview_room(id, "Lounge", false, 3);
    room.voice = true;
    room.mentions = 1;
    app.state.discord_online = true;
    app.state.rooms.push(Arc::new(room));
    Arc::make_mut(&mut app.state.servers[0])
        .channels
        .push(id.into());
    assert!(
        app.state
            .rooms
            .iter()
            .any(|room| room.id == id && room.voice_chat())
    );
    let server = app.state.servers[0].id.clone();
    app.dispatch(Action::Navigate(Navigation::Server(server)));

    let effects = app.dispatch(Action::SelectRoom(id.into()));
    assert_eq!(app.state.selected.as_deref(), Some(id));
    assert!(app.state.voice_chat);
    assert!(effects.iter().any(|effect| matches!(
        effect, Effect::Backend(Command::Voice(voice::Command::Join(room))) if room == id
    )));
}

#[test]
fn a_discord_voice_channels_chat_opens_without_joining_it() {
    let mut app = connected();
    let id = "discord:10:11";
    let mut room = preview_room(id, "Lounge", false, 3);
    room.voice = true;
    room.join_locked = true;
    app.state.discord_online = true;
    app.state.rooms.push(Arc::new(room));
    Arc::make_mut(&mut app.state.servers[0])
        .channels
        .push(id.into());
    let opens = |effects: &[Effect]| {
        effects.iter().any(|effect| {
            matches!(
                effect, Effect::Backend(Command::Open(room)) if room == id
            )
        })
    };

    // Going to it shows its call, and loads no messages.
    let effects = app.dispatch(Action::Open(id.into()));
    assert!(!opens(&effects));
    assert!(!app.state.shows_text() && !app.state.can_write());
    assert!(app.dispatch(Action::Earlier).is_empty());
    assert!(app.state.menu_choices(id).contains(&MenuChoice::OpenChat));

    // Its chat opens without joining, which its roles don't allow.
    let effects = app.dispatch(Action::OpenChat(id.into()));
    assert!(opens(&effects));
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::Backend(Command::Voice(_))))
    );
    assert!(app.state.voice_chat && !app.state.can_join_voice(id));
    app.apply(Event::Timeline {
        room: id.into(),
        messages: timeline(vec![]),
    });
    assert!(app.state.can_write());
    app.dispatch(Action::SetDraft("Hello from voice chat".into()));
    assert!(matches!(
        send_command(app.dispatch(Action::Send)),
        Command::Send { room, body, .. } if room == id && body == "Hello from voice chat"
    ));
    assert!(app.dispatch(Action::Earlier).iter().any(|effect| matches!(
        effect, Effect::Backend(Command::Earlier(room)) if room == id
    )));

    // The header switches back to its call and to its chat again.
    let effects = app.dispatch(Action::ShowVoiceChat(false));
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::Backend(Command::CloseRoom)))
    );
    assert!(!app.state.voice_chat && !app.state.can_write());
    assert!(opens(&app.dispatch(Action::ShowVoiceChat(true))));
    assert!(
        app.state.voice_chat && app.state.room_ready,
        "its messages stay"
    );

    app.state
        .rooms
        .iter_mut()
        .map(Arc::make_mut)
        .find(|room| room.id == id)
        .unwrap()
        .read_only = true;
    assert!(!app.state.can_write());
}

#[test]
fn a_folder_marks_its_servers_read() {
    let mut app = connected();
    let folder = chat::ServerFolder {
        id: "discord-folder:7".into(),
        name: None,
        color: None,
    };
    let mut rooms = owned(&app.state.rooms);
    rooms.push(preview_room("standup", "standup", false, 3));
    let mut servers = owned(&app.state.servers);
    servers[0].folder = Some(folder.clone());
    servers.push(ChatServer {
        id: "work".into(),
        name: "Work".into(),
        channels: vec!["standup".into()],
        folder: Some(folder),
        ..servers[0].clone()
    });
    app.apply(Event::Rooms(RoomIndex {
        rooms: rooms.clone(),
        servers: servers.clone(),
    }));
    assert!(
        app.state.menu_choices("discord-folder:7").is_empty(),
        "nothing unread"
    );

    for (id, unread) in [("general", 4), ("standup", 1)] {
        rooms.iter_mut().find(|room| room.id == id).unwrap().unread = unread;
    }
    app.apply(Event::Rooms(RoomIndex { rooms, servers }));
    assert_eq!(
        app.state.menu_choices("discord-folder:7"),
        [MenuChoice::MarkRead]
    );
    let marked: Vec<String> = app
        .dispatch(Action::MarkRead("discord-folder:7".into()))
        .into_iter()
        .filter_map(|effect| match effect {
            Effect::Backend(Command::MarkRead { room, .. }) => Some(room),
            _ => None,
        })
        .collect();
    assert_eq!(marked, ["general", "standup"]);
}

#[test]
fn menus_offer_what_fits_their_conversation_or_server() {
    use MenuChoice::*;
    let mut app = connected();
    let mut rooms = owned(&app.state.rooms);
    rooms
        .iter_mut()
        .find(|room| room.id == "general")
        .unwrap()
        .unread = 4;
    rooms
        .iter_mut()
        .find(|room| room.id == "games")
        .unwrap()
        .mentions = 1;
    let servers = owned(&app.state.servers);
    app.apply(Event::Rooms(RoomIndex { rooms, servers }));
    assert_eq!(
        app.state.menu_choices("dm"),
        [Profile, Pin, CopyLink, CopyId]
    );
    assert_eq!(
        app.state.menu_choices("general"),
        [MarkRead, CopyLink, CopyId]
    );
    assert_eq!(
        app.state.menu_choices("lounge"),
        [JoinVoice, CopyLink, CopyId]
    );
    assert_eq!(
        app.state.menu_choices("friends"),
        [MarkRead, CopyLink, CopyId]
    );
    assert!(app.state.menu_choices("gone").is_empty());

    let marked = |effects: Vec<Effect>| -> Vec<String> {
        effects
            .into_iter()
            .filter_map(|effect| match effect {
                Effect::Backend(Command::MarkRead { room, .. }) => Some(room),
                _ => None,
            })
            .collect()
    };
    assert_eq!(
        marked(app.dispatch(Action::MarkRead("general".into()))),
        ["general"]
    );
    assert!(
        marked(app.dispatch(Action::MarkRead("lounge".into()))).is_empty(),
        "nothing unread"
    );
    // A server marks each of its unread channels read.
    assert_eq!(
        marked(app.dispatch(Action::MarkRead("friends".into()))),
        ["general", "games"]
    );

    // The preview's rooms are on no network, and its calls join at once.
    let mut app = Application::default();
    app.dispatch(Action::Preview);
    assert_eq!(app.state.menu_choices("lounge"), [JoinVoice]);
    assert!(app.state.menu_choices("friends").is_empty());
    app.dispatch(Action::RequestJoinVoice("lounge".into()));
    assert!(app.state.menu_choices("lounge").is_empty(), "already in it");

}

#[test]
fn matrix_peoples_menus_offer_a_dm_but_not_to_this_account() {
    use MenuChoice::*;
    let mut app = connected();
    // In an open room, a Matrix ID is enough for a profile card.
    assert_eq!(app.state.person_choices("@alice:test"), [Profile, CopyId]);
    // In their own DM, someone's menu is the DM's.
    assert_eq!(
        app.state.person_choices("@dm:preview.local"),
        [Profile, Pin, CopyId]
    );
    assert_eq!(
        app.state.person_choices("@bob:test"),
        [Profile, Message, CopyId]
    );
    // An existing DM opens; a new one starts.
    app.dispatch(Action::SelectRoom("general".into()));
    app.dispatch(Action::MessagePerson("@dm:preview.local".into()));
    assert_eq!(app.state.selected.as_deref(), Some("dm"));
    assert!(matches!(
        app.dispatch(Action::MessagePerson("@bob:test".into())).as_slice(),
        [Effect::Backend(Command::StartDm { id, discord: false })] if id == "@bob:test"
    ));
}

#[test]
fn rooms_and_servers_link_and_name_themselves_as_their_networks_do() {
    assert_eq!(
        network_link("discord:10:21"),
        "https://discord.com/channels/10/21"
    );
    assert_eq!(
        network_link("discord:@me:30"),
        "https://discord.com/channels/@me/30"
    );
    assert_eq!(
        network_link("discord:10"),
        "https://discord.com/channels/10"
    );
    assert_eq!(
        network_link("!abc:example.org"),
        "https://matrix.to/#/!abc:example.org?via=example.org"
    );
    assert_eq!(network_link("!abc"), "https://matrix.to/#/!abc");
    assert_eq!(network_id("discord:10:21"), "21");
    assert_eq!(network_id("discord:10"), "10");
    assert_eq!(network_id("!abc:example.org"), "!abc:example.org");
}

#[test]
fn the_preview_lists_and_chooses_real_devices_across_calls() {
    let mut app = Application::default();
    app.dispatch(Action::Preview);
    let effects = app.dispatch(Action::Voice(voice::Command::Devices));
    assert!(matches!(effects.as_slice(), [Effect::ListDevices]));
    let device = |id: &str| voice::Device {
        id: id.into(),
        name: id.into(),
    };
    app.preview_devices(Ok(voice::Devices {
        microphones: vec![device("mic-a"), device("mic-b")],
        speakers: vec![device("out")],
        cameras: vec![device("camera-a"), device("camera-b")],
    }));
    assert!(
        app.dispatch(Action::Voice(voice::Command::Microphone("mic-b".into())))
            .is_empty()
    );
    app.dispatch(Action::Voice(voice::Command::Camera("camera-b".into())));
    app.dispatch(Action::RequestJoinVoice("lounge".into()));
    app.dispatch(Action::Voice(voice::Command::Leave));
    assert_eq!(app.state.voice.microphones.len(), 2);
    assert_eq!(app.state.voice.microphone.as_deref(), Some("mic-b"));
    assert_eq!(app.state.voice.cameras.len(), 2);
    assert_eq!(app.state.voice.camera.as_deref(), Some("camera-b"));
    app.preview_devices(Err("No sound server.".into()));
    assert_eq!(app.state.voice.error.as_deref(), Some("No sound server."));
    // A signed-in session lists devices in its voice worker instead.
    app.dispatch(Action::Logout);
    app.preview_devices(Ok(voice::Devices::default()));
    assert!(app.state.voice.error.is_none());
}

#[test]
fn preview_and_voice_switching_need_no_backend_and_voice_survives_navigation() {
    let mut app = Application::default();
    assert!(app.dispatch(Action::Preview).is_empty());
    assert_eq!(app.state.messages.len(), 5);
    app.dispatch(Action::SetDraft("Local message".into()));
    assert!(app.dispatch(Action::Send).is_empty());
    assert_eq!(app.state.messages.len(), 6);
    assert_eq!(app.state.messages.last().unwrap().body, "Local message");
    assert!(app.state.draft().is_empty());
    // The preview's calls sound as real ones do.
    assert_eq!(
        sounds(&app.dispatch(Action::RequestJoinVoice("lounge".into()))),
        [Sound::Join]
    );
    assert_eq!(app.state.voice.phase, Phase::Connected);
    assert!(app.state.voice.muted);
    assert!(
        app.dispatch(Action::Navigate(Navigation::DirectMessages))
            .is_empty()
    );
    assert_eq!(app.state.voice.room.as_deref(), Some("lounge"));
    assert!(
        app.dispatch(Action::RequestJoinVoice("party-voice".into()))
            .is_empty()
    );
    assert_eq!(app.state.switch_voice.as_deref(), Some("party-voice"));
    app.dispatch(Action::CancelVoiceSwitch);
    assert_eq!(app.state.voice.room.as_deref(), Some("lounge"));
    app.dispatch(Action::RequestJoinVoice("party-voice".into()));
    assert_eq!(
        sounds(&app.dispatch(Action::ConfirmVoiceSwitch)),
        [Sound::Leave, Sound::Join]
    );
    assert_eq!(app.state.voice.room.as_deref(), Some("party-voice"));
    assert_eq!(
        sounds(&app.dispatch(Action::Voice(voice::Command::Deafen(true)))),
        [Sound::Deafen]
    );
    assert_eq!(
        sounds(&app.dispatch(Action::Voice(voice::Command::Deafen(false)))),
        [Sound::Undeafen]
    );
    assert!(app.state.voice.muted);
    // Unmuting while deafened undeafens too.
    app.dispatch(Action::Voice(voice::Command::Deafen(true)));
    assert_eq!(
        sounds(&app.dispatch(Action::Voice(voice::Command::Mute(false)))),
        [Sound::Undeafen]
    );
    assert!(!app.state.voice.muted && !app.state.voice.deafened);
    assert_eq!(
        sounds(&app.dispatch(Action::Voice(voice::Command::Mute(true)))),
        [Sound::Mute]
    );
    // The preference that unmutes on joining does so without a sound.
    assert!(app.dispatch(Action::UnmuteOnJoin).is_empty());
    assert!(!app.state.voice.muted);
    // And the one that deafens, which mutes as well.
    assert!(app.dispatch(Action::DeafenOnJoin).is_empty());
    assert!(app.state.voice.muted && app.state.voice.deafened);
    assert!(app.dispatch(Action::Logout).is_empty());
    assert!(!app.state.preview);
    assert!(!app.state.voice.active());
}

#[test]
fn streams_sound_as_others_start_and_stop_watching() {
    let mut app = connected();
    let person = |id: &str, local: bool| voice::Participant {
        id: id.into(),
        user: id.into(),
        person: id.into(),
        local,
        muted: false,
        deafened: false,
        server_muted: false,
        server_deafened: false,
        speaking: false,
        connected: true,
        problem: None,
        streaming: false,
        video: None,
        stream_video: None,
        avatar: None,
    };
    let frames = std::sync::Arc::new(crate::frames::Frames::create(2, 2).unwrap());
    let call = |sharing: Option<&[&str]>, watching: Option<&[&str]>| voice::State {
        phase: Phase::Connected,
        room: Some("lounge".into()),
        name: "Lounge".into(),
        participants: vec![
            person("me", true),
            person("sam", false),
            person("kim", false),
        ],
        sharing: sharing.map(|viewers| voice::Sharing {
            phase: voice::SharePhase::Live,
            frames: frames.clone(),
            viewers: viewers.iter().map(|&viewer| viewer.into()).collect(),
        }),
        watching: watching.map(|viewers| {
            Box::new(voice::Watching {
                user: "sam".into(),
                name: "sam".into(),
                opening: false,
                frames: None,
                viewers: viewers.iter().map(|&viewer| viewer.into()).collect(),
            })
        }),
        ..Default::default()
    };
    let mut heard = |state: voice::State| sounds(&app.apply(Event::Voice(state)));
    assert_eq!(heard(call(None, None)), [Sound::Join]);
    // Going live, with no one watching yet, and someone starting.
    assert_eq!(heard(call(Some(&[]), None)), []);
    assert_eq!(heard(call(Some(&["sam"]), None)), [Sound::ViewerJoin]);
    assert_eq!(heard(call(Some(&["sam"]), None)), []);
    assert_eq!(heard(call(Some(&[]), None)), [Sound::ViewerLeave]);
    // Watching Sam's stream: this account among its viewers makes no sound,
    // and nor do those already watching; others coming and going do.
    assert_eq!(heard(call(Some(&[]), Some(&["me", "kim"]))), []);
    assert_eq!(
        heard(call(Some(&["kim"]), Some(&["me", "kim"]))),
        [Sound::ViewerJoin]
    );
    assert_eq!(
        heard(call(Some(&["kim"]), Some(&["me"]))),
        [Sound::ViewerLeave]
    );
    // A stream ending makes no viewer sound.
    assert_eq!(heard(call(None, Some(&["me"]))), []);
}

#[test]
fn others_going_live_and_ending_sounds_but_not_as_anyone_comes_or_goes_streaming() {
    let mut app = connected();
    let person = |id: &str, local: bool, streaming: bool| voice::Participant {
        id: id.into(),
        user: id.into(),
        person: id.into(),
        local,
        muted: false,
        deafened: false,
        server_muted: false,
        server_deafened: false,
        speaking: false,
        connected: true,
        problem: None,
        streaming,
        video: None,
        stream_video: None,
        avatar: None,
    };
    let call = |me: bool, people: &[(&str, bool)]| voice::State {
        phase: Phase::Connected,
        room: Some("lounge".into()),
        name: "Lounge".into(),
        participants: std::iter::once(person("me", true, me))
            .chain(
                people
                    .iter()
                    .map(|&(id, streaming)| person(id, false, streaming)),
            )
            .collect(),
        ..Default::default()
    };
    let mut heard = |state: voice::State| sounds(&app.apply(Event::Voice(state)));
    // Sam streams already as this account joins, and Kim as they arrive.
    assert_eq!(heard(call(false, &[("sam", true)])), [Sound::Join]);
    assert_eq!(
        heard(call(false, &[("sam", true), ("kim", true)])),
        [Sound::Join]
    );
    assert_eq!(
        heard(call(false, &[("sam", true), ("kim", false)])),
        [Sound::StreamStop]
    );
    assert_eq!(
        heard(call(false, &[("sam", true), ("kim", true)])),
        [Sound::StreamStart]
    );
    assert_eq!(heard(call(false, &[("sam", true), ("kim", true)])), []);
    assert_eq!(
        heard(call(false, &[("sam", false), ("kim", true)])),
        [Sound::StreamStop]
    );
    // Kim leaving mid-stream makes only the sound of leaving.
    assert_eq!(heard(call(false, &[("sam", false)])), [Sound::Leave]);
    // This account going live and ending makes none.
    assert_eq!(heard(call(true, &[("sam", false)])), []);
    assert_eq!(heard(call(false, &[("sam", false)])), []);
}

#[test]
fn calls_sound_as_people_come_and_go_but_not_while_reconnecting_or_ringing() {
    let mut app = connected();
    let person = |id: &str, local: bool, connected: bool| voice::Participant {
        id: id.into(),
        user: id.into(),
        person: id.into(),
        local,
        muted: false,
        deafened: false,
        server_muted: false,
        server_deafened: false,
        speaking: false,
        connected,
        problem: None,
        streaming: false,
        video: None,
        stream_video: None,
        avatar: None,
    };
    let call = |phase: Phase, people: &[(&str, bool)]| voice::State {
        phase,
        room: Some("lounge".into()),
        name: "Lounge".into(),
        muted: false,
        participants: std::iter::once(person("me", true, true))
            .chain(
                people
                    .iter()
                    .map(|&(id, connected)| person(id, false, connected)),
            )
            .collect(),
        ..Default::default()
    };
    let mut heard = |state: voice::State| sounds(&app.apply(Event::Voice(state)));
    assert_eq!(heard(call(Phase::Joining, &[])), []);
    // Those already there when this account arrives make no sound of their own.
    assert_eq!(
        heard(call(Phase::Connected, &[("sam", true)])),
        [Sound::Join]
    );
    // Someone a DM call is ringing isn't there until they answer.
    assert_eq!(
        heard(call(Phase::Connected, &[("sam", true), ("kim", false)])),
        []
    );
    assert_eq!(
        heard(call(Phase::Connected, &[("sam", true), ("kim", true)])),
        [Sound::Join]
    );
    // Two going at once make one sound.
    assert_eq!(heard(call(Phase::Connected, &[])), [Sound::Leave]);
    assert_eq!(heard(call(Phase::Reconnecting, &[])), []);
    assert_eq!(heard(call(Phase::Connected, &[("sam", true)])), []);
    assert_eq!(heard(call(Phase::Leaving, &[])), [Sound::Leave]);
    assert_eq!(heard(voice::State::default()), []);

    // Muting sounds as it's asked for, rather than once the call confirms it.
    app.apply(Event::Voice(call(Phase::Connected, &[])));
    let effects = app.dispatch(Action::Voice(voice::Command::Mute(true)));
    assert!(matches!(
        effects.as_slice(),
        [
            Effect::Backend(Command::Voice(voice::Command::Mute(true))),
            Effect::Sound(Sound::Mute)
        ]
    ));
    assert!(matches!(
        app.dispatch(Action::UnmuteOnJoin).as_slice(),
        [Effect::Backend(Command::Voice(voice::Command::Mute(false)))]
    ));
    assert!(matches!(
        app.dispatch(Action::DeafenOnJoin).as_slice(),
        [Effect::Backend(Command::Voice(voice::Command::Deafen(
            true
        )))]
    ));
}

#[test]
fn notifications_say_whether_they_mention_this_account() {
    let mut app = connected();
    let effects = app.apply(Event::Notify(chat::Notification {
        room: "games".into(),
        author: "Sam".into(),
        body: "@alice co-op?".into(),
        avatar: None,
        mention: true,
    }));
    assert!(matches!(
        effects.as_slice(),
        [Effect::Notify(alert), Effect::Sound(Sound::Mention)]
            if alert.mention && !alert.call
    ));
}

#[test]
fn message_notifications_sound_unless_their_conversation_is_in_front() {
    let mut app = connected();
    let notify = |app: &mut Application, room: &str, mention: bool| {
        app.apply(Event::Notify(chat::Notification {
            room: room.into(),
            author: "Sam".into(),
            body: "Thinking co-op".into(),
            avatar: None,
            mention,
        }))
    };

    assert!(
        notify(&mut app, "dm", false).is_empty(),
        "the selected conversation is in front while the window is focused"
    );
    assert!(matches!(
        notify(&mut app, "games", false).as_slice(),
        [Effect::Notify(_), Effect::Sound(Sound::Message)]
    ));
    assert!(matches!(
        notify(&mut app, "games", true).as_slice(),
        [Effect::Notify(_), Effect::Sound(Sound::Mention)]
    ));

    app.dispatch(Action::WindowFocused(false));
    assert!(matches!(
        notify(&mut app, "dm", false).as_slice(),
        [Effect::Notify(_), Effect::Sound(Sound::Message)]
    ));
    app.dispatch(Action::WindowFocused(true));
    assert!(
        notify(&mut app, "dm", true).is_empty(),
        "focusing the window puts its selected conversation in front again"
    );
}

#[test]
fn muted_room_badges_leave_only_channel_mentions() {
    let mut channel = preview_room("channel", "channel", false, 3);
    channel.unread = 3;
    channel.muted = true;
    assert!(!channel.unread_badge());
    assert!(!channel.mention_badge());

    channel.mentions = 1;
    assert!(channel.unread_badge());
    assert!(channel.mention_badge());

    channel.muted = false;
    assert!(channel.unread_badge());
    assert!(channel.mention_badge());

    let mut dm = preview_room("dm", "dm", true, 2);
    dm.unread = 3;
    dm.mentions = 1;
    dm.muted = true;
    assert!(!dm.unread_badge());
    assert!(!dm.mention_badge());
}

#[test]
fn muted_conversations_hold_back_notifications_except_channel_mentions() {
    fn mute(app: &mut Application, room_id: &str) {
        let at = app
            .state
            .rooms
            .iter()
            .position(|room| room.id == room_id)
            .unwrap();
        let mut room = (*app.state.rooms[at]).clone();
        room.muted = true;
        app.state.rooms[at] = Arc::new(room);
    }

    let mut app = connected();
    app.dispatch(Action::WindowFocused(false));
    let notify = |app: &mut Application, room: &str, mention: bool| {
        app.apply(Event::Notify(chat::Notification {
            room: room.into(),
            author: "Sam".into(),
            body: "Thinking co-op".into(),
            avatar: None,
            mention,
        }))
    };

    assert!(matches!(
        notify(&mut app, "dm", false).as_slice(),
        [Effect::Notify(_), Effect::Sound(Sound::Message)]
    ));
    mute(&mut app, "dm");
    assert!(notify(&mut app, "dm", false).is_empty());
    assert!(
        notify(&mut app, "dm", true).is_empty(),
        "a muted direct conversation is quiet even for mentions"
    );

    mute(&mut app, "games");
    assert!(notify(&mut app, "games", false).is_empty());
    assert!(matches!(
        notify(&mut app, "games", true).as_slice(),
        [Effect::Notify(_), Effect::Sound(Sound::Mention)]
    ));
    let at = app
        .state
        .rooms
        .iter()
        .position(|room| room.id == "games")
        .unwrap();
    let mut thread = (*app.state.rooms[at]).clone();
    thread.parent = Some("general".into());
    app.state.rooms[at] = Arc::new(thread);
    assert!(
        notify(&mut app, "games", true).is_empty(),
        "a muted thread is quiet even for mentions"
    );
    assert!(matches!(
        notify(&mut app, "general", false).as_slice(),
        [Effect::Notify(_), Effect::Sound(Sound::Message)]
    ));
}

#[test]
fn a_call_moved_to_another_channel_takes_its_view_along() {
    let mut app = connected();
    let call = |room: &str| {
        Event::Voice(voice::State {
            phase: Phase::Connected,
            room: Some(room.into()),
            ..Default::default()
        })
    };
    app.dispatch(Action::Open("lounge".into()));
    app.apply(call("lounge"));
    app.apply(call("party-voice"));
    assert_eq!(app.state.selected.as_deref(), Some("party-voice"));
    // Viewing another room, the view stays.
    app.dispatch(Action::Open("games".into()));
    app.apply(call("lounge"));
    assert_eq!(app.state.selected.as_deref(), Some("games"));
}

#[test]
fn native_voice_switch_is_explicit_and_rechecks_trust_before_leaving() {
    let mut app = connected();
    app.apply(Event::Voice(voice::State {
        phase: Phase::Connected,
        room: Some("lounge".into()),
        name: "Lounge".into(),
        ..Default::default()
    }));
    app.dispatch(Action::Navigate(Navigation::Server("friends".into())));
    assert_eq!(app.state.voice.room.as_deref(), Some("lounge"));
    assert!(
        app.dispatch(Action::RequestJoinVoice("party-voice".into()))
            .is_empty()
    );
    assert_eq!(app.state.voice.room.as_deref(), Some("lounge"));
    app.apply(Event::Trust {
        trusted: false,
        error: None,
    });
    assert!(app.dispatch(Action::ConfirmVoiceSwitch).is_empty());
    assert!(app.state.switch_voice.is_none());
    app.apply(Event::Trust {
        trusted: true,
        error: None,
    });
    app.dispatch(Action::RequestJoinVoice("party-voice".into()));
    assert!(matches!(
        app.dispatch(Action::ConfirmVoiceSwitch).as_slice(),
        [
            Effect::Backend(Command::Voice(voice::Command::Leave)),
            Effect::Backend(Command::Voice(voice::Command::Join(id)))
        ] if id == "party-voice"
    ));
}

#[test]
fn login_recovery_and_error_state_do_not_depend_on_widgets() {
    let mut app = Application::default();
    assert!(
        app.dispatch(Action::Login {
            homeserver: "".into(),
            username: "alice".into(),
            password: "secret".into()
        })
        .is_empty()
    );
    assert!(!app.state.busy);
    let effects = app.dispatch(Action::Login {
        homeserver: " https://example.org ".into(),
        username: " @alice:example.org ".into(),
        password: " secret ".into(),
    });
    assert!(
        matches!(effects.as_slice(), [Effect::Start(chat::Start::Login { homeserver, username, password })] if homeserver == "https://example.org" && username == "@alice:example.org" && password == " secret ")
    );
    assert!(app.state.busy);
    assert!(app.dispatch(Action::Restore).is_empty());
    app.apply(Event::Error("Wrong credentials".into()));
    app.stopped();
    assert_eq!(app.state.notice.as_deref(), Some("Wrong credentials"));
    assert!(!app.state.busy);
    app = connected();
    assert!(
        matches!(app.dispatch(Action::Recover(" key ".into())).as_slice(), [Effect::Backend(Command::Recover(key))] if key == "key")
    );
    assert!(app.state.busy);
    app.backend_failed(&Command::Recover("key".into()));
    assert!(!app.state.busy);
    app.apply(Event::Voice(voice::State {
        phase: Phase::Connected,
        room: Some("lounge".into()),
        ..Default::default()
    }));
    assert!(app.dispatch(Action::Recover("key".into())).is_empty());
    assert!(!app.state.busy);
}

#[test]
fn videos_play_in_the_open_room_until_it_closes() {
    let mut app = connected();
    let file = |name: &str, video: bool| chat::Attachment {
        name: name.into(),
        size: None,
        image: false,
        dimensions: None,
        preview: None,
        preview_failed: false,
        placement: chat::Placement::Message,
        gif: None,
        spoiler: false,
        video,
        url: None,
        description: None,
    };
    app.apply(Event::Timeline {
        room: "dm".into(),
        messages: timeline(vec![ChatMessage {
            id: "m".into(),
            item: "e:m".into(),
            attachments: vec![file("notes.txt", false), file("clip.mp4", true)],
            ..Default::default()
        }]),
    });
    let play = |index| Action::PlayVideo {
        item: "e:m".into(),
        index,
        width: 720,
        height: 404,
    };
    assert!(app.dispatch(play(0)).is_empty(), "a file isn't a video");
    assert!(matches!(
        app.dispatch(play(1)).as_slice(),
        [Effect::Backend(Command::PlayVideo { room, index: 1, width: 720, .. })] if room == "dm"
    ));
    let video = |room: &str| chat::Video {
        room: room.into(),
        item: "e:m".into(),
        index: 1,
        frames: None,
        duration_ms: Some(6000),
        size: Some((480, 270)),
        loading: false,
        playing: true,
        ended: false,
        sound: true,
        muted: false,
        volume: 1.0,
        error: None,
    };
    app.apply(Event::Video(Some(video("elsewhere"))));
    assert!(
        app.state.video.is_none(),
        "another room's video doesn't show"
    );
    app.apply(Event::Video(Some(video("dm"))));
    assert!(app.state.video.as_ref().is_some_and(|video| video.playing));
    assert!(matches!(
        app.dispatch(Action::Video(chat::VideoCommand::Pause))
            .as_slice(),
        [Effect::Backend(Command::Video(chat::VideoCommand::Pause))]
    ));
    app.state.aside = Some(aside::Aside {
        room: "thread".into(),
        ..Default::default()
    });
    app.apply(Event::Video(Some(video("thread"))));
    assert!(
        app.state
            .video
            .as_ref()
            .is_some_and(|video| video.room == "thread"),
        "the thread beside's video shows"
    );
    app.dispatch(Action::Navigate(Navigation::Server("friends".into())));
    assert!(app.state.video.is_none(), "leaving the room stops it");
}

#[test]
fn a_voice_message_plays_and_pauses_one_at_a_time() {
    let mut app = connected();
    let recorded = |id: &str, voice: bool| {
        Arc::new(ChatMessage {
            id: id.into(),
            item: format!("d:{id}"),
            voice: voice.then(|| chat::VoiceMessage {
                duration_ms: 5000,
                waveform: [0, 128, 255].into(),
            }),
            ..Default::default()
        })
    };
    app.apply(Event::Timeline {
        room: "dm".into(),
        messages: vec![
            recorded("1", true),
            recorded("2", true),
            recorded("3", false),
        ],
    });
    let toggle =
        |app: &mut Application, item: &str| app.dispatch(Action::ToggleVoiceMessage(item.into()));
    assert!(toggle(&mut app, "d:3").is_empty(), "not a voice message");
    assert!(matches!(
        toggle(&mut app, "d:1").as_slice(),
        [Effect::Backend(Command::PlayVoiceMessage { room, item, .. })] if room == "dm" && item == "d:1"
    ));
    let playing = app.state.voice_message.clone().unwrap();
    assert!(playing.playing && playing.loading);
    app.apply(Event::VoiceMessage(Some(chat::VoicePlayback {
        loading: false,
        position_ms: 1200,
        ..playing
    })));
    assert!(matches!(
        toggle(&mut app, "d:1").as_slice(),
        [Effect::Backend(Command::PauseVoiceMessage)]
    ));
    let paused = app.state.voice_message.clone().unwrap();
    assert!(!paused.playing);
    assert_eq!(paused.position_ms, 1200, "it pauses where it was");
    // Played again, it goes on from there; another starts from the start.
    toggle(&mut app, "d:1");
    let resumed = app.state.voice_message.clone().unwrap();
    assert!(resumed.playing && !resumed.loading);
    assert_eq!(resumed.position_ms, 1200);
    assert!(matches!(
        toggle(&mut app, "d:2").as_slice(),
        [Effect::Backend(Command::PlayVoiceMessage { item, .. })] if item == "d:2"
    ));
    let other = app.state.voice_message.clone().unwrap();
    assert_eq!((other.item.as_str(), other.position_ms), ("d:2", 0));
    // Its waveform moves it, playing as it was; another's waits there
    // paused in its place.
    let moved = |app: &mut Application, item: &str, fraction| {
        app.dispatch(Action::MoveVoiceMessage(item.into(), fraction))
    };
    assert!(matches!(
        moved(&mut app, "d:2", 0.5).as_slice(),
        [Effect::Backend(Command::MoveVoiceMessage { item, at_ms: 2500, .. })] if item == "d:2"
    ));
    let playback = app.state.voice_message.clone().unwrap();
    assert!(playback.playing && playback.position_ms == 2500);
    assert!(matches!(
        moved(&mut app, "d:1", 2.0).as_slice(),
        [Effect::Backend(Command::MoveVoiceMessage { item, at_ms: 5000, .. })] if item == "d:1"
    ));
    let playback = app.state.voice_message.clone().unwrap();
    assert_eq!(playback.item, "d:1");
    assert!(!playback.playing && playback.position_ms == 5000);
    assert!(
        moved(&mut app, "d:3", 0.5).is_empty(),
        "not a voice message"
    );
    app.state.voice_message = Some(other.clone());
    // Its speed and volume change as it plays, and last for the next.
    app.dispatch(Action::CycleVoiceMessageSpeed);
    assert!(matches!(
        app.dispatch(Action::VoiceMessageVolume(0.5)).as_slice(),
        [Effect::Backend(Command::TuneVoiceMessage(tuning))]
            if *tuning == chat::VoiceTuning { speed: 1.5, volume: 0.5, muted: false }
    ));
    // Muting keeps its volume to unmute to; the slider at 0 mutes it too.
    app.dispatch(Action::MuteVoiceMessages(true));
    assert!(app.state.voice_tuning.muted);
    app.dispatch(Action::VoiceMessageVolume(0.25));
    assert!(!app.state.voice_tuning.muted, "turning it up unmutes it");
    app.dispatch(Action::VoiceMessageVolume(0.0));
    assert_eq!(
        (app.state.voice_tuning.muted, app.state.voice_tuning.volume),
        (true, 0.25)
    );
    app.dispatch(Action::MuteVoiceMessages(false));
    app.dispatch(Action::CycleVoiceMessageSpeed);
    assert_eq!(app.state.voice_tuning.speed, 2.0);
    app.dispatch(Action::CycleVoiceMessageSpeed);
    assert_eq!(app.state.voice_tuning.speed, 1.0);
    app.apply(Event::VoiceMessage(Some(chat::VoicePlayback {
        room: "elsewhere".into(),
        ..other
    })));
    assert!(
        app.state.voice_message.is_none(),
        "another room's voice message doesn't show"
    );
}

#[test]
fn the_viewer_steps_through_a_messages_images() {
    let mut app = connected();
    let file = |name: &str, image: bool| chat::Attachment {
        name: name.into(),
        size: None,
        image,
        dimensions: None,
        preview: None,
        preview_failed: false,
        placement: chat::Placement::Message,
        gif: None,
        spoiler: false,
        video: false,
        url: None,
        description: None,
    };
    app.apply(Event::Timeline {
        room: "dm".into(),
        messages: timeline(vec![ChatMessage {
            id: "m".into(),
            item: "e:m".into(),
            attachments: vec![
                file("a.png", true),
                file("notes.txt", false),
                file("b.png", true),
            ],
            ..Default::default()
        }]),
    });
    let viewed = |effects: Vec<Effect>| -> Vec<usize> {
        effects
            .into_iter()
            .filter_map(|effect| match effect {
                Effect::Backend(Command::ViewImage { index, .. }) => Some(index),
                _ => None,
            })
            .collect()
    };
    let view = |index| Action::ViewImage {
        item: "e:m".into(),
        index,
    };
    assert!(
        viewed(app.dispatch(view(1))).is_empty(),
        "a file isn't an image"
    );
    assert!(app.state.viewer.is_none());
    assert_eq!(viewed(app.dispatch(view(0))), [0]);
    assert_eq!(
        viewed(app.dispatch(Action::StepImage(1))),
        [2],
        "the file is skipped"
    );
    assert!(
        viewed(app.dispatch(Action::StepImage(1))).is_empty(),
        "back to the first, which is already loading"
    );
    assert_eq!(
        app.state.viewer.as_ref().map(|viewer| viewer.index),
        Some(0)
    );
    app.dispatch(Action::StepImage(-1));
    assert_eq!(
        app.state.viewer.as_ref().map(|viewer| viewer.index),
        Some(2),
        "and around backwards"
    );
    app.apply(Event::Image {
        room: "dm".into(),
        item: "e:m".into(),
        index: 2,
        picture: Err("gone"),
    });
    assert_eq!(
        app.state.viewer.as_ref().unwrap().pictures[&2],
        Some(Err("gone"))
    );
    app.dispatch(Action::Navigate(Navigation::Server("friends".into())));
    assert!(app.state.viewer.is_none(), "another room closes it");
}

#[test]
fn a_picture_with_an_address_is_copied_to_the_clipboard() {
    let mut app = connected();
    let file = |url: Option<&str>| chat::Attachment {
        name: "cat.png".into(),
        size: None,
        image: true,
        dimensions: None,
        preview: None,
        preview_failed: false,
        placement: chat::Placement::Message,
        gif: None,
        spoiler: false,
        video: false,
        url: url.map(Into::into),
        description: None,
    };
    app.apply(Event::Timeline {
        room: "dm".into(),
        messages: timeline(vec![ChatMessage {
            id: "m".into(),
            item: "e:m".into(),
            attachments: vec![file(None), file(Some("https://cdn.example/cat.png"))],
            ..Default::default()
        }]),
    });
    let copy = |index| Action::CopyAttachment {
        item: "e:m".into(),
        index,
    };
    assert!(
        app.dispatch(copy(0)).is_empty(),
        "a picture without an address can't be downloaded to copy"
    );
    assert!(matches!(
        app.dispatch(copy(1)).as_slice(),
        [Effect::Backend(Command::CopyAttachment { room, index: 1, .. })] if room == "dm"
    ));
    assert!(matches!(
        app.apply(Event::Copied(Ok(b"png".to_vec()))).as_slice(),
        [Effect::CopyPicture(picture)] if picture == b"png"
    ));
    app.apply(Event::Copied(Err(
        "Umbra couldn't copy this picture. Save it instead.",
    )));
    assert_eq!(
        app.state.notice.as_deref(),
        Some("Umbra couldn't copy this picture. Save it instead.")
    );
}

fn member(id: &str, name: &str) -> ChatMember {
    ChatMember {
        bot: false,
        id: id.into(),
        name: name.into(),
        username: None,
        role: Role::Member,
        avatar: None,
        decoration: None,
        nameplate: None,
        style: None,
        group: None,
        presence: None,
        color: None,
        activity: None,
        activities: Default::default(),
        roles: Default::default(),
        timed_out_until: None,
        tag: None,
        group_icon: None,
        role_icon: None,
        boosting_since: None,
    }
}

#[test]
fn new_dms_find_people_on_both_networks_and_open_once_listed() {
    let mut app = connected();
    assert!(matches!(
        app.dispatch(Action::OpenNewDm).as_slice(),
        [Effect::Backend(Command::FindPeople { query })] if query.is_empty()
    ));
    app.dispatch(Action::NewDmQuery("sa".into()));
    let contact = |id: &str, name: &str, discord: bool| Contact {
        id: id.into(),
        name: name.into(),
        avatar: None,
        detail: String::new(),
        discord,
    };
    app.apply(Event::People {
        query: "sa".into(),
        discord: false,
        people: vec![contact("@sam:test", "Sam", false)],
    });
    app.apply(Event::People {
        query: "sa".into(),
        discord: true,
        people: vec![contact("5", "Sasha", true)],
    });
    // An answer to an older query is dropped.
    app.apply(Event::People {
        query: "s".into(),
        discord: true,
        people: vec![contact("6", "Sid", true)],
    });
    let new_dm = app.state.new_dm.clone().unwrap();
    let names: Vec<_> = new_dm.people().map(|person| person.name.as_str()).collect();
    assert_eq!(names, ["Sasha", "Sam"]);
    assert!(matches!(
        app.dispatch(Action::StartDm(new_dm.matrix[0].clone())).as_slice(),
        [Effect::Backend(Command::StartDm { id, discord: false })] if id == "@sam:test"
    ));
    assert!(
        app.dispatch(Action::StartDm(new_dm.matrix[0].clone()))
            .is_empty(),
        "one at a time"
    );
    app.apply(Event::DmStarted(Err("offline".into())));
    let new_dm = app.state.new_dm.as_ref().unwrap();
    assert!(!new_dm.starting && new_dm.error.as_deref() == Some("offline"));
    app.dispatch(Action::StartDm(contact("@sam:test", "Sam", false)));
    // The room isn't listed yet; it opens when it is.
    app.apply(Event::DmStarted(Ok("!sam".into())));
    assert!(app.state.new_dm.is_none());
    assert_eq!(app.state.selected.as_deref(), Some("dm"));
    let mut rooms = owned(&app.state.rooms);
    rooms.push(preview_room("!sam", "Sam", true, 2));
    let effects = app.apply(Event::Rooms(RoomIndex {
        rooms,
        servers: owned(&app.state.servers),
    }));
    assert_eq!(app.state.selected.as_deref(), Some("!sam"));
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::Backend(Command::Open(id)) if id == "!sam"))
    );
}

#[test]
fn clicked_mentions_show_people_and_roles() {
    use crate::mention::{Mentioned, Target};
    let mut app = connected();
    app.apply(Event::Timeline {
        room: "dm".into(),
        messages: timeline(vec![ChatMessage {
            body: "@Riley ask @Mods".into(),
            mentions: vec![
                Mentioned {
                    text: "@Riley".into(),
                    target: Target::User("@riley:test".into()),
                    color: None,
                    at: vec![0],
                },
                Mentioned {
                    text: "@Mods".into(),
                    target: Target::Role("30".into()),
                    color: Some(0x3498db),
                    at: vec![11],
                },
            ],
            ..message("e:$bob", false)
        }]),
    });
    // Riley isn't listed, but the mention names them.
    app.dispatch(Action::ShowProfile {
        user: "@riley:test".into(),
        large: false,
    });
    let view = app.state.profile.as_ref().expect("a card");
    assert_eq!(view.profile.name, "Riley");
    assert_eq!(view.profile.handle, "@riley:test");
    app.dispatch(Action::CloseProfile);

    // A role shows by the name the message gives it; Matrix asks no backend.
    assert!(app.dispatch(Action::ShowRole("30".into())).is_empty());
    let role = app.state.role.clone().expect("a role card");
    assert_eq!((role.name.as_str(), role.members), ("Mods", None));
    app.apply(Event::RoleMembers {
        room: "dm".into(),
        role: "30".into(),
        name: "Mods".into(),
        color: Some(0x3498db),
        members: vec![member("@sam:test", "Sam")],
    });
    assert_eq!(
        app.state
            .role
            .as_ref()
            .unwrap()
            .members
            .as_ref()
            .unwrap()
            .len(),
        1
    );
    // Someone on the role's list opens over it.
    app.dispatch(Action::ShowProfile {
        user: "@sam:test".into(),
        large: false,
    });
    assert_eq!(app.state.profile.as_ref().unwrap().profile.name, "Sam");
    assert!(app.state.role.is_some());
    app.dispatch(Action::CloseRole);
    assert!(app.state.role.is_none());
}

#[test]
fn matrix_mentions_link_to_the_person() {
    let mut app = connected();
    app.apply(Event::Members {
        room: "dm".into(),
        members: Ok(vec![member("@sam:test", "Sam")]),
    });
    // Matrix lists every member, so nothing is searched for.
    assert!(
        app.dispatch(Action::MentionQuery(Some(('@', "s".into()))))
            .is_empty()
    );
    let names: Vec<_> = app
        .state
        .mention_suggestions()
        .into_iter()
        .map(|candidate| candidate.name)
        .collect();
    assert_eq!(names, ["Sam"]);
    app.dispatch(Action::SetDraft("@Sam are you in?".into()));
    let Command::Send { body, .. } = send_command(app.dispatch(Action::Send)) else {
        unreachable!()
    };
    assert_eq!(body, "[Sam](https://matrix.to/#/@sam:test) are you in?");
    assert_eq!(app.state.mention_query, None);
    app.apply(Event::SendResult {
        room: "dm".into(),
        body,
        result: Ok(()),
    });
    assert_eq!(app.state.draft(), "", "the sent draft is cleared");
}

#[test]
fn matrix_profiles_show_what_the_member_list_knows() {
    let mut app = connected();
    app.dispatch(Action::Navigate(Navigation::Server("friends".into())));
    app.dispatch(Action::SelectRoom("general".into()));
    app.apply(Event::Members {
        room: "general".into(),
        members: Ok(vec![ChatMember {
            bot: false,
            id: "@bob:test".into(),
            name: "Bob".into(),
            username: None,
            role: Role::Moderator,
            avatar: Some("bob.png".into()),
            decoration: None,
            nameplate: None,
            style: None,
            group: None,
            presence: None,
            color: None,
            activity: None,
            activities: Default::default(),
            roles: Default::default(),
            timed_out_until: None,
            tag: None,
            group_icon: None,
            role_icon: None,
            boosting_since: None,
        }]),
    });
    let effects = app.dispatch(Action::ShowProfile {
        user: "@bob:test".into(),
        large: false,
    });
    assert!(
        !effects.iter().any(|effect| matches!(
            effect,
            Effect::Backend(Command::Discord(DiscordCommand::Profile { .. }))
        )),
        "Matrix has nothing more to fetch"
    );
    let view = app.state.profile.as_ref().unwrap();
    assert!(!view.large && !view.loading);
    assert_eq!(view.profile.handle, "@bob:test");
    assert_eq!(view.profile.roles[0].name, "Moderator");
    app.dispatch(Action::EnlargeProfile);
    assert!(app.state.profile.as_ref().unwrap().large);
    app.dispatch(Action::SelectRoom("games".into()));
    assert!(app.state.profile.is_none(), "another room closes it");

    app.dispatch(Action::Navigate(Navigation::DirectMessages));
    app.dispatch(Action::ShowDmProfile("dm".into()));
    let view = app.state.profile.as_ref().unwrap();
    assert!(view.large, "a DM's profile opens full size");
    assert_eq!(view.profile.name, "DM");
    app.dispatch(Action::CloseProfile);
    assert!(app.state.profile.is_none());
    app.dispatch(Action::ShowDmProfile("general".into()));
    assert!(app.state.profile.is_none(), "a room has no one person");
}

#[test]
fn clears_a_status_today_at_midnight() {
    use chrono::{Datelike, Local, TimeZone, Timelike};
    let evening = Local.with_ymd_and_hms(2026, 10, 7, 21, 30, 0).unwrap();
    let at = ClearAfter::Today.at(evening).unwrap();
    let midnight = Local.timestamp_millis_opt(at as i64).unwrap();
    assert_eq!(
        (midnight.day(), midnight.hour(), midnight.minute()),
        (8, 0, 0)
    );
    assert_eq!(ClearAfter::Never.at(evening), None);
}

#[test]
fn custom_emoji_are_requested_only_for_nearby_messages_and_stale_views_are_ignored() {
    let asked = |effects: Vec<Effect>| -> Vec<String> {
        effects
            .into_iter()
            .flat_map(|effect| match effect {
                Effect::Backend(Command::Discord(DiscordCommand::Pictures(urls))) => urls,
                _ => vec![],
            })
            .collect()
    };
    let mut app = connected();
    let messages: Vec<_> = (0..100)
        .map(|index| ChatMessage {
            emoji: vec![chat::CustomEmoji {
                picture: format!("emoji/{index}"),
                text: ":test:".into(),
                id: index.to_string(),
                animated: false,
                usable: true,
            }],
            ..message(&format!("e:${index}"), false)
        })
        .collect();
    assert!(
        asked(app.apply(Event::Timeline {
            room: "dm".into(),
            messages: timeline(messages)
        }))
        .is_empty()
    );
    let view = |room: &str, from, until| Action::VisibleMessages {
        room: room.into(),
        items: (from..until).map(|index| format!("e:${index}")).collect(),
        at_end: false,
    };
    assert_eq!(asked(app.dispatch(view("dm", 90, 100))).len(), 10);
    assert!(asked(app.dispatch(view("dm", 90, 100))).is_empty());
    assert!(app.dispatch(view("old-room", 0, 10)).is_empty());
    assert_eq!(asked(app.dispatch(view("dm", 0, 10))).len(), 10);
    assert!(asked(app.dispatch(Action::SetDraft("Hi".into()))).is_empty());
}

#[test]
fn closed_channels_keep_metadata_without_pinning_previews() {
    let picture = Arc::new(Picture::default());
    let with_picture = |index: usize| ChatMessage {
        attachments: vec![crate::chat::Attachment {
            name: "a.png".into(),
            size: None,
            image: true,
            dimensions: None,
            preview: Some(picture.clone()),
            preview_failed: false,
            placement: crate::chat::Placement::Message,
            gif: None,
            spoiler: false,
            video: false,
            url: None,
            description: None,
        }],
        ..message(&format!("e:${index}"), false)
    };
    let rows: Vec<_> = (0..discord::KEPT_MESSAGES + 50)
        .map(|id| Arc::new(with_picture(id)))
        .collect();
    let kept = shelved(&rows);
    assert_eq!(kept.len(), discord::KEPT_MESSAGES);
    assert_eq!(kept[0].id, "e:$50", "the oldest went");
    let previews: Vec<bool> = kept
        .iter()
        .map(|message| message.attachments[0].preview.is_some())
        .collect();
    assert!(
        previews.iter().all(|shown| !shown),
        "remembered UI metadata does not pin decoded previews"
    );
    let plain = [Arc::new(message("e:$plain", false))];
    assert!(
        Arc::ptr_eq(&shelved(&plain)[0], &plain[0]),
        "rows without previews aren't copied"
    );
}

#[test]
fn pictures_off_screen_go_once_many_have_arrived() {
    let mut app = connected();
    app.apply(Event::Timeline {
        room: "dm".into(),
        messages: timeline(vec![ChatMessage {
            avatar: Some("ann.png".into()),
            ..message("e:$ann", false)
        }]),
    });
    let arrive = |app: &mut Application, url: String| {
        app.apply(Event::Picture {
            url,
            picture: Arc::new(Picture::default()),
        });
    };
    arrive(&mut app, "ann.png".into());
    // The emoji picker asks for a server's custom emoji all at once.
    let emoji = "https://cdn.discordapp.com/emojis/5.png?size=64";
    app.requested_pictures.insert(emoji.into());
    arrive(&mut app, emoji.into());
    // The last of these is one more than are kept, the emoji aside.
    for index in 0..KEPT_PICTURES {
        app.requested_pictures.insert(format!("{index}.png"));
        arrive(&mut app, format!("{index}.png"));
    }
    assert_eq!(
        app.state.pictures.len(),
        2,
        "all but the one on screen and the custom emoji went"
    );
    assert!(app.state.pictures.contains_key("ann.png"));
    assert!(app.state.pictures.contains_key(emoji));
    assert!(app.requested_pictures.contains(emoji));
    assert!(
        !app.requested_pictures.contains("1.png"),
        "asked for again when shown"
    );
    assert_eq!(app.state.picture_changes, KEPT_PICTURES as u64 + 2);
}

#[test]
fn decorations_and_nameplates_stay_while_their_people_show() {
    let mut app = connected();
    app.apply(Event::Timeline {
        room: "dm".into(),
        messages: timeline(vec![ChatMessage {
            avatar: Some("ann.png".into()),
            decoration: Some("ring.png".into()),
            ..message("e:$ann", false)
        }]),
    });
    app.state.members = Some(Ok(Arc::new(vec![ChatMember {
        bot: false,
        decoration: Some("bobs-ring.png".into()),
        nameplate: Some(crate::chat::Nameplate {
            picture: "plate.png".into(),
            colors: Some([0x730bc8, 0x972fed]),
        }),
        ..member("@bob", "Bob")
    }])));
    for url in ["ring.png", "bobs-ring.png", "plate.png"]
        .into_iter()
        .map(String::from)
        .chain((0..=KEPT_PICTURES).map(|index| format!("{index}.png")))
    {
        app.requested_pictures.insert(url.clone());
        app.apply(Event::Picture {
            url,
            picture: Arc::new(Picture::default()),
        });
    }
    for shown in ["ring.png", "bobs-ring.png", "plate.png"] {
        assert!(app.state.pictures.contains_key(shown), "{shown} stays");
    }
    assert!(!app.state.pictures.contains_key("0.png"));
}

#[test]
fn hidden_nameplates_are_not_kept_with_the_pictures_on_screen() {
    let mut app = connected();
    app.state.members = Some(Ok(Arc::new(vec![ChatMember {
        decoration: Some("bobs-ring.png".into()),
        nameplate: Some(crate::chat::Nameplate {
            picture: "plate.png".into(),
            colors: None,
        }),
        ..member("@bob", "Bob")
    }])));
    app.dispatch(Action::HideNameplates(true));
    for url in ["bobs-ring.png", "plate.png"]
        .into_iter()
        .map(String::from)
        .chain((0..=KEPT_PICTURES).map(|index| format!("{index}.png")))
    {
        app.requested_pictures.insert(url.clone());
        app.apply(Event::Picture {
            url,
            picture: Arc::new(Picture::default()),
        });
    }
    assert!(app.state.pictures.contains_key("bobs-ring.png"));
    assert!(!app.state.pictures.contains_key("plate.png"));
}

#[test]
fn profile_effects_are_kept_a_few_at_a_time_and_their_pictures_go_with_the_card() {
    use crate::chat::{EffectLayer, ProfileEffect};
    let effect = |sku: &str| {
        Arc::new(ProfileEffect {
            sku: sku.into(),
            still: Some(format!("{sku}-still.png#effect")),
            layers: vec![EffectLayer {
                src: format!("{sku}-layer.png#effect"),
                x: 0,
                y: 0,
                start: 0,
                duration: 1000,
                looped: false,
                loop_delay: 0,
            }],
        })
    };
    let mut app = connected();
    // Effects play only once the profile switch lets them.
    app.dispatch(Action::SetCosmetics(Cosmetics {
        effects: true,
        ..Cosmetics::default()
    }));
    for sku in 0..10 {
        app.apply(Event::ProfileEffect(effect(&sku.to_string())));
    }
    let kept: Vec<_> = app
        .state
        .profile_effects
        .iter()
        .map(|e| e.sku.as_str())
        .collect();
    assert_eq!(
        kept,
        ["2", "3", "4", "5", "6", "7", "8", "9"],
        "the last eight"
    );
    // The same one again replaces it rather than adding another.
    app.apply(Event::ProfileEffect(effect("5")));
    assert_eq!(app.state.profile_effects.len(), 8);
    assert_eq!(app.state.profile_effects.last().unwrap().sku, "5");
    // Open on a profile naming effect 9, only its still picture is asked for.
    app.state.profile = Some(ProfileView {
        profile: Profile {
            id: "1".into(),
            effect: Some("9".into()),
            theme: None,
            ..Default::default()
        },
        large: false,
        loading: false,
        kept: false,
        note: None,
        ..Default::default()
    });
    app.dispatch(Action::CloseAside);
    assert!(app.requested_pictures.contains("9-still.png#effect"));
    assert!(!app.requested_pictures.contains("9-layer.png#effect"));
    // Its pictures stay as others arrive, even past the trim.
    for url in ["9-still.png#effect", "9-layer.png#effect"]
        .into_iter()
        .map(String::from)
        .chain((0..=KEPT_PICTURES).map(|index| format!("{index}.png")))
    {
        app.requested_pictures.insert(url.clone());
        app.apply(Event::Picture {
            url,
            picture: Arc::new(Picture::default()),
        });
    }
    for shown in ["9-still.png#effect", "9-layer.png#effect"] {
        assert!(app.state.pictures.contains_key(shown), "{shown} stays");
    }
    assert!(!app.state.pictures.contains_key("0.png"));
    // The card closing takes them, though the trim is far off, and opening it
    // again asks for them again.
    let changes = app.state.picture_changes;
    app.dispatch(Action::CloseProfile);
    for gone in ["9-still.png#effect", "9-layer.png#effect"] {
        assert!(!app.state.pictures.contains_key(gone), "{gone} goes");
        assert!(!app.requested_pictures.contains(gone), "{gone} goes");
    }
    assert!(
        app.state.picture_changes > changes,
        "the window lets go too"
    );
    assert!(app.effect_pictures.is_empty());
}

#[test]
fn a_cards_frame_and_moving_banner_go_with_it() {
    let mut app = connected();
    let layer = "https://cdn.discordapp.com/media/v1/collectibles-shop/9/a/static";
    let banner = "https://cdn.discordapp.com/banners/1/a_77.png?size=600";
    let moving = "https://cdn.discordapp.com/banners/1/a_77.gif?size=600";
    app.state.profile = Some(ProfileView {
        profile: Profile {
            id: "1".into(),
            banner: Some(banner.into()),
            frame: Arc::from([crate::chat::ProfileFrameLayer {
                src: layer.into(),
                kind: "staple".into(),
                anchor: "top".into(),
                front: true,
            }]),
            theme: None,
            ..Default::default()
        },
        ..Default::default()
    });
    for url in [layer, moving].into_iter().map(String::from) {
        app.requested_pictures.insert(url.clone());
        app.apply(Event::Picture {
            url,
            picture: Arc::new(Picture::default()),
        });
    }
    // They stay while the card shows, and go as it closes, though the trim
    // is far off: each is about the card's size.
    app.dispatch(Action::CloseAside);
    for shown in [layer, moving] {
        assert!(app.state.pictures.contains_key(shown), "{shown} stays");
    }
    app.dispatch(Action::CloseProfile);
    for gone in [layer, moving] {
        assert!(!app.state.pictures.contains_key(gone), "{gone} goes");
        assert!(!app.requested_pictures.contains(gone), "{gone} goes");
    }
}

#[test]
fn the_selected_dms_nameplate_stays_and_the_others_go() {
    let mut app = connected();
    let selected = app.state.selected.clone().unwrap();
    let plate = |picture: &str| {
        Some(Arc::new(chat::Nameplate {
            picture: picture.into(),
            colors: None,
        }))
    };
    let dm = |id: &str, picture: &str| {
        let room = app.state.rooms[0].clone();
        Arc::new(ChatRoom {
            id: id.into(),
            nameplate: plate(picture),
            ..(*room).clone()
        })
    };
    let rooms = vec![dm(&selected, "shown.png"), dm("other", "other.png")];
    app.state.rooms = rooms;
    for url in ["shown.png", "other.png"]
        .into_iter()
        .map(String::from)
        .chain((0..KEPT_PICTURES).map(|index| format!("{index}.png")))
    {
        app.requested_pictures.insert(url.clone());
        app.apply(Event::Picture {
            url,
            picture: Arc::new(Picture::default()),
        });
    }
    assert!(app.state.pictures.contains_key("shown.png"));
    assert!(!app.state.pictures.contains_key("other.png"));
}

#[test]
fn server_tag_badges_on_screen_stay_with_the_avatars() {
    let mut app = connected();
    let badge = "https://cdn.discordapp.com/clan-badges/10/abc.png?size=32";
    app.apply(Event::Timeline {
        room: "dm".into(),
        messages: timeline(vec![ChatMessage {
            tag: Some(chat::ServerTag {
                text: "CODE".into(),
                badge: Some(badge.into()),
                guild: std::num::NonZeroU64::new(10),
            }),
            ..message("e:$ann", false)
        }]),
    });
    for url in std::iter::once(badge.to_owned()).chain((0..KEPT_PICTURES).map(|i| i.to_string())) {
        app.requested_pictures.insert(url.clone());
        app.apply(Event::Picture {
            url,
            picture: Arc::new(Picture::default()),
        });
    }
    assert!(app.state.pictures.contains_key(badge));
    assert_eq!(app.state.pictures.len(), 1, "the rest went");
}

#[test]
fn avatars_stay_only_near_the_rows_on_screen() {
    let mut app = connected();
    // A busy channel followed for a while: each message someone else's.
    let messages: Vec<_> = (0..300)
        .map(|index| ChatMessage {
            avatar: Some(format!("{index}.png")),
            ..message(&format!("e:${index}"), false)
        })
        .collect();
    app.apply(Event::Timeline {
        room: "dm".into(),
        messages: timeline(messages),
    });
    app.dispatch(Action::VisibleMessages {
        room: "dm".into(),
        items: (280..290).map(|index| format!("e:${index}")).collect(),
        at_end: false,
    });
    for index in 0..=KEPT_PICTURES {
        app.requested_pictures.insert(format!("{index}.png"));
        app.apply(Event::Picture {
            url: format!("{index}.png"),
            picture: Arc::new(Picture::default()),
        });
    }
    let kept = |index: usize| app.state.pictures.contains_key(&format!("{index}.png"));
    assert!(kept(280) && kept(289), "those on screen stay");
    assert!(kept(250) && kept(299), "as do those a short scroll away");
    assert!(!kept(249) && !kept(0), "the rest of the timeline's go");
    assert_eq!(app.state.pictures.len(), 50);
}

#[test]
fn custom_emoji_kept_do_not_let_other_pictures_pile_up() {
    let mut app = connected();
    let mut arrive = |url: String| {
        app.requested_pictures.insert(url.clone());
        app.apply(Event::Picture {
            url,
            picture: Arc::new(Picture::default()),
        });
    };
    // A few servers' emoji, as the picker asks for them.
    for index in 0..2 * KEPT_PICTURES {
        arrive(format!("https://cdn.discordapp.com/emojis/{index}.png"));
    }
    for index in 0..=KEPT_PICTURES {
        arrive(format!("{index}.png"));
    }
    assert_eq!(
        app.state.pictures.len(),
        2 * KEPT_PICTURES,
        "only the emoji stay"
    );
}

#[test]
fn a_closed_picker_lets_go_of_every_emoji_but_those_on_screen() {
    let mut app = connected();
    let shown = "https://cdn.discordapp.com/emojis/1.png".to_owned();
    let mut message = ChatMessage {
        item: "m1".into(),
        ..Default::default()
    };
    message.emoji.push(yapfast_core_emoji(&shown));
    app.state.messages = Arc::new(vec![Arc::new(message)]);
    let arrive = |app: &mut Application, url: String| {
        app.requested_pictures.insert(url.clone());
        app.apply(Event::Picture {
            url,
            picture: Arc::new(Picture::default()),
        });
    };
    arrive(&mut app, shown.clone());
    // A handful, far fewer than a large account has.
    for index in 2..12 {
        arrive(
            &mut app,
            format!("https://cdn.discordapp.com/emojis/{index}.png"),
        );
    }
    arrive(&mut app, "avatar.png".into());
    app.dispatch(Action::UnloadEmojiPictures);
    let mut kept: Vec<&str> = app.state.pictures.keys().map(String::as_str).collect();
    kept.sort_unstable();
    assert_eq!(kept, ["avatar.png", shown.as_str()]);
    // The next look asks for those it let go of again.
    assert!(
        !app.requested_pictures
            .contains("https://cdn.discordapp.com/emojis/2.png")
    );
    assert!(app.requested_pictures.contains(&shown));
}

#[test]
fn emoji_the_picker_let_go_of_are_called_off_and_not_kept_if_they_come() {
    let mut app = connected();
    let near = "https://cdn.discordapp.com/emojis/1.png".to_owned();
    let far = "https://cdn.discordapp.com/emojis/2.png".to_owned();
    let asked = app.dispatch(Action::LoadPicturesFirst(vec![near.clone(), far.clone()]));
    assert_eq!(asked.len(), 1);
    // The picker scrolled on: the far one, not come yet, is called off.
    let effects = app.dispatch(Action::KeepEmojiPictures(vec![near.clone()]));
    assert!(matches!(
        effects.as_slice(),
        [Effect::Backend(Command::Discord(DiscordCommand::CancelPictures(urls)))]
            if *urls == [far.clone()]
    ));
    // It comes all the same, and isn't kept; the near one is.
    for url in [&far, &near] {
        app.apply(Event::Picture {
            url: url.clone(),
            picture: Arc::new(Picture::default()),
        });
    }
    assert!(!app.state.pictures.contains_key(&far));
    assert!(app.state.pictures.contains_key(&near));
    // Asked for again, it is kept when it comes.
    app.dispatch(Action::LoadPicturesFirst(vec![far.clone()]));
    app.apply(Event::Picture {
        url: far.clone(),
        picture: Arc::new(Picture::default()),
    });
    assert!(app.state.pictures.contains_key(&far));
}

#[test]
fn animation_pins_cover_viewport_emoji_not_every_loaded_message() {
    let mut app = connected();
    app.state.messages = Arc::new(
        (0..100)
            .map(|index| {
                Arc::new(ChatMessage {
                    item: format!("m{index}"),
                    emoji: vec![yapfast_core_emoji(&format!("emoji-{index}.gif"))],
                    ..Default::default()
                })
            })
            .collect(),
    );
    assert_eq!(
        app.visible_message_emoji().count(),
        0,
        "no viewport has been reported yet"
    );
    app.visible_messages = vec!["m40".into(), "m42".into()];
    let pictures: Vec<&str> = app
        .visible_message_emoji()
        .map(|emoji| emoji.picture.as_str())
        .collect();
    assert_eq!(pictures, ["emoji-40.gif", "emoji-41.gif", "emoji-42.gif"]);
    app.visible_messages = vec!["m90".into()];
    assert_eq!(app.visible_message_emoji().count(), 1);
    app.visible_messages.clear();
    assert_eq!(app.visible_message_emoji().count(), 0);
}

fn yapfast_core_emoji(picture: &str) -> crate::chat::CustomEmoji {
    crate::chat::CustomEmoji {
        text: ":one:".into(),
        id: "1".into(),
        animated: false,
        usable: true,
        picture: picture.into(),
    }
}

#[test]
fn a_matrix_room_divider_follows_its_read_receipt_once_loaded() {
    let mut app = connected();
    app.apply(Event::Rooms(RoomIndex {
        rooms: vec![
            preview_room("dm", "DM", true, 2),
            ChatRoom {
                unread: 2,
                last_read: Some("e:2".into()),
                ..preview_room("general", "general", false, 3)
            },
        ],
        servers: vec![ChatServer {
            id: "friends".into(),
            name: "Friends".into(),
            channels: vec!["general".into()],
            discord: false,
            muted: false,
            unavailable: false,
            icon: None,
            folder: None,
            hide_muted: false,
            community: false,
            pinned: Vec::new(),
            ..Default::default()
        }],
    }));
    app.dispatch(Action::Navigate(Navigation::Server("friends".into())));
    app.dispatch(Action::SelectRoom("general".into()));
    let messages = |items: &[&str]| items.iter().map(|item| message(item, false)).collect();
    // The receipt's message isn't loaded: Matrix can't tell where it is,
    // so no history loads for it.
    let effects = app.apply(Event::Timeline {
        room: "general".into(),
        messages: timeline(messages(&["e:3", "e:4"])),
    });
    assert!(effects.is_empty());
    assert_eq!(app.state.first_unread, None);
    app.apply(Event::Timeline {
        room: "general".into(),
        messages: timeline(messages(&["e:1", "e:2", "e:3", "e:4"])),
    });
    assert_eq!(app.state.first_unread.as_deref(), Some("e:3"));
    assert_eq!(app.state.unread_jump, 1);
}

/// Which of the selected room's or `aside`'s messages the timeline
/// highlights, by item.
fn highlighted(app: &Application, aside: bool) -> Vec<String> {
    let (messages, seen) = match (&app.state.aside, aside) {
        (Some(aside), true) => (&aside.messages, aside.seen.as_deref()),
        _ => (&app.state.messages, app.state.seen.as_deref()),
    };
    let first_new = chat::first_new(messages, seen);
    messages
        .iter()
        .enumerate()
        .filter(|(index, message)| message.highlighted(*index >= first_new))
        .map(|(_, message)| message.item.clone())
        .collect()
}

/// Bob's messages with these items, replying to Alice's where `replies`
/// says and mentioning her where `mentions` does.
fn calling(items: &[&str], replies: &[&str], mentions: &[&str]) -> Vec<Arc<ChatMessage>> {
    timeline(
        items
            .iter()
            .map(|item| ChatMessage {
                replies_to_me: replies.contains(item),
                mentions_me: mentions.contains(item),
                ..message(item, false)
            })
            .collect(),
    )
}

#[test]
fn a_matrix_rooms_new_replies_follow_its_receipt_or_its_newest_message() {
    let mut app = connected();
    let rooms = |last_read: &str| {
        Event::Rooms(RoomIndex {
            rooms: vec![
                ChatRoom {
                    last_read: Some(last_read.into()),
                    ..preview_room("dm", "DM", true, 2)
                },
                preview_room("other", "Other", true, 2),
            ],
            servers: vec![],
        })
    };
    let show = |app: &mut Application, items: &[&str]| {
        app.apply(Event::Timeline {
            room: "dm".into(),
            messages: calling(items, &["e:1", "e:3", "e:5"], &[]),
        });
    };
    // Its receipt is on the second message: the third is new.
    app.apply(rooms("e:2"));
    app.dispatch(Action::SelectRoom("dm".into()));
    show(&mut app, &["e:1", "e:2", "e:3"]);
    assert_eq!(highlighted(&app, false), ["e:3"]);

    // A receipt the timeline doesn't have, as on an event it leaves out,
    // makes what's newest when it opens the last message seen.
    app.dispatch(Action::SelectRoom("other".into()));
    app.apply(rooms("e:0"));
    app.dispatch(Action::SelectRoom("dm".into()));
    show(&mut app, &["e:1", "e:2", "e:3"]);
    assert!(highlighted(&app, false).is_empty());
    show(&mut app, &["e:1", "e:2", "e:3", "e:4", "e:5"]);
    assert_eq!(highlighted(&app, false), ["e:5"]);
}

#[test]
fn a_threads_default_name_is_discords() {
    let named = |body: &str| {
        default_thread_name(&ChatMessage {
            body: body.into(),
            ..Default::default()
        })
    };
    assert_eq!(named("- # Short\nmore"), "Short");
    assert_eq!(named(""), "Thread");
    assert_eq!(named(&"x".repeat(50)), format!("{}...", "x".repeat(40)));
}

#[test]
fn a_reactions_tooltip_and_window_ask_for_who_reacted() {
    use crate::chat::Reactor;
    let mut app = connected();
    let mut reacted = message("e:$bob", false);
    let reaction = |key: &str, count| Reaction {
        key: key.into(),
        count,
        mine: false,
    };
    reacted.reactions = vec![reaction("👍", 2), reaction("🎉", 5)];
    app.apply(Event::Timeline {
        room: "dm".into(),
        messages: timeline(vec![reacted]),
    });
    let person = |id: &str, me| Reactor {
        id: id.into(),
        name: id.to_uppercase(),
        me,
        ..Default::default()
    };
    let hover = |app: &mut Application, key: &str| {
        app.dispatch(Action::HoverReaction(Some(("e:$bob".into(), key.into()))))
    };

    // Hovering asks for the first three, once.
    assert!(matches!(
        hover(&mut app, "🎉").as_slice(),
        [Effect::Backend(Command::Reactors { key, after: None, limit: 3, .. })] if key == "🎉"
    ));
    assert!(
        app.state.reaction_tip().is_none(),
        "nothing shows until they come"
    );
    app.apply(Event::Reactors {
        room: "dm".into(),
        item: "e:$bob".into(),
        key: "🎉".into(),
        after: None,
        limit: TIP_PEOPLE,
        result: Ok(vec![
            person("a", true),
            person("b", false),
            person("c", false),
        ]),
    });
    let (tip, shown) = app.state.reaction_tip().unwrap();
    assert_eq!(
        tip.names.as_deref(),
        Some(&["A".into(), "B".into(), "C".into()][..])
    );
    assert_eq!(shown.count, 5);
    app.dispatch(Action::HoverReaction(None));
    assert!(app.state.reaction_tip().is_none());
    assert!(
        hover(&mut app, "🎉").is_empty(),
        "kept while its count stays"
    );

    // The window opens on the reaction most reacted with, a page at a time.
    assert!(matches!(
        app.dispatch(Action::ShowReactions { item: "e:$bob".into(), key: None }).as_slice(),
        [Effect::Backend(Command::Reactors { key, after: None, limit: 100, .. })] if key == "🎉"
    ));
    let keys: Vec<&str> = app
        .state
        .window_reactions()
        .iter()
        .map(|reaction| reaction.key.as_str())
        .collect();
    assert_eq!(keys, ["🎉", "👍"]);
    // The tooltip's page doesn't fill it.
    app.apply(Event::Reactors {
        room: "dm".into(),
        item: "e:$bob".into(),
        key: "🎉".into(),
        after: None,
        limit: TIP_PEOPLE,
        result: Ok(vec![person("a", true)]),
    });
    assert!(app.state.reactions.as_ref().unwrap().people.is_empty());
    app.apply(Event::Reactors {
        room: "dm".into(),
        item: "e:$bob".into(),
        key: "🎉".into(),
        after: None,
        limit: 100,
        result: Ok(vec![person("a", true), person("b", false)]),
    });
    // Fewer than a page: no one's after them, whatever the count.
    assert!(!app.state.more_reactors());
    assert!(app.dispatch(Action::MoreReactors).is_empty());

    // Only this account's own reaction goes from a Matrix room's window.
    assert!(app.dispatch(Action::RemoveReactor("b".into())).is_empty());
    assert!(matches!(
        app.dispatch(Action::RemoveReactor("a".into())).as_slice(),
        [Effect::Backend(Command::React { key, .. })] if key == "🎉"
    ));
    let people = &app.state.reactions.as_ref().unwrap().people;
    assert_eq!(people.len(), 1);

    // Another reaction asks again, from the start.
    assert!(matches!(
        app.dispatch(Action::ShowReactors("👍".into())).as_slice(),
        [Effect::Backend(Command::Reactors { key, after: None, .. })] if key == "👍"
    ));
    assert!(app.state.reactions.as_ref().unwrap().people.is_empty());
    app.dispatch(Action::CloseReactions);
    assert!(app.state.reactions.is_none());
}

#[test]
fn votes_go_to_discord_and_the_window_lists_who_voted() {
    use crate::chat::{Poll, PollAnswer};
    let mut app = connected();
    let answer = |id, votes, mine| PollAnswer {
        id,
        text: format!("Answer {id}"),
        votes,
        mine,
        ..Default::default()
    };
    let mut asked = message("e:$poll", true);
    asked.poll = Some(Poll {
        question: "Lunch?".into(),
        answers: vec![answer(1, 2, false), answer(2, 0, false)],
        can_end: true,
        ..Default::default()
    });
    let mut closed = message("e:$closed", false);
    closed.poll = Some(Poll {
        answers: vec![answer(1, 1, false)],
        finalized: true,
        ..Default::default()
    });
    app.apply(Event::Timeline {
        room: "dm".into(),
        messages: timeline(vec![asked, closed]),
    });
    let vote = |app: &mut Application, item: &str, answers: Vec<u64>| {
        app.dispatch(Action::Vote {
            item: item.into(),
            answers,
        })
    };

    assert!(matches!(
        vote(&mut app, "e:$poll", vec![2]).as_slice(),
        [Effect::Backend(Command::Vote { item, answers, .. })] if item == "e:$poll" && answers == &[2]
    ));
    // Taking it back votes for none.
    assert!(matches!(
        vote(&mut app, "e:$poll", vec![]).as_slice(),
        [Effect::Backend(Command::Vote { answers, .. })] if answers.is_empty()
    ));
    // One answer only, of those it has, while it's open.
    assert!(vote(&mut app, "e:$poll", vec![1, 2]).is_empty());
    assert!(vote(&mut app, "e:$poll", vec![9]).is_empty());
    assert!(vote(&mut app, "e:$closed", vec![1]).is_empty());

    // Closing it asks first, and only its author may.
    app.dispatch(Action::AskEndPoll("e:$closed".into()));
    assert!(app.state.confirm_end_poll.is_none());
    app.dispatch(Action::AskEndPoll("e:$poll".into()));
    assert_eq!(app.state.confirm_end_poll.as_deref(), Some("e:$poll"));
    app.dispatch(Action::CancelEndPoll);
    assert!(app.dispatch(Action::EndPoll).is_empty());
    app.dispatch(Action::AskEndPoll("e:$poll".into()));
    assert!(matches!(
        app.dispatch(Action::EndPoll).as_slice(),
        [Effect::Backend(Command::EndPoll { item, .. })] if item == "e:$poll"
    ));
    assert!(app.state.confirm_end_poll.is_none());

    // Who voted shows by answer, the first unless one is asked for.
    assert!(matches!(
        app.dispatch(Action::ShowVoters {
            item: "e:$poll".into(),
            answer: None
        })
        .as_slice(),
        [Effect::Backend(Command::Voters {
            answer: 1,
            after: None,
            limit: 100,
            ..
        })]
    ));
    let ids: Vec<u64> = app
        .state
        .window_answers()
        .iter()
        .map(|answer| answer.id)
        .collect();
    assert_eq!(ids, [1, 2]);
    assert!(app.state.window_reactions().is_empty());
    app.apply(Event::Reactors {
        room: "dm".into(),
        item: "e:$poll".into(),
        key: "1".into(),
        after: None,
        limit: 100,
        result: Ok(vec![crate::chat::Reactor {
            id: "a".into(),
            me: true,
            ..Default::default()
        }]),
    });
    assert_eq!(app.state.reactions.as_ref().unwrap().people.len(), 1);
    // Both counted votes haven't come, but the page came short.
    assert!(!app.state.more_reactors());
    // A vote isn't taken back from the window.
    assert!(app.dispatch(Action::RemoveReactor("a".into())).is_empty());
    assert!(matches!(
        app.dispatch(Action::ShowReactors("2".into())).as_slice(),
        [Effect::Backend(Command::Voters { answer: 2, .. })]
    ));
}

#[test]
fn discords_list_of_favourite_gifs_is_what_is_fetched_ahead() {
    use crate::chat::{FavoriteGif, Gif};
    let mut app = Application::default();
    let gif = |name: &str, src: &str| Gif {
        url: format!("https://klipy.com/gifs/{name}"),
        src: src.into(),
        ..Default::default()
    };
    let favorite = |name: &str, src: &str| FavoriteGif::of(&gif(name, src), &[]);
    // The list kept on disk may be out of date, and fetches nothing.
    let kept = app.apply(Event::KeptFavoriteGifs(vec![favorite("old", "old.webp")]));
    assert!(kept.is_empty());
    // Each picture once.
    let effects = app.apply(Event::FavoriteGifs(Ok(vec![
        favorite("one", "one.webp"),
        favorite("again", "one.webp"),
        favorite("two", "two.webp"),
        favorite("none", ""),
    ])));
    assert!(matches!(
        effects.as_slice(),
        [Effect::Backend(Command::Discord(DiscordCommand::PrefetchFavorites(urls)))]
            if urls == &["one.webp", "two.webp"]
    ));
}

#[test]
fn no_favourite_gifs_left_still_lets_go_of_those_kept() {
    let mut app = Application::default();
    let effects = app.apply(Event::FavoriteGifs(Ok(vec![])));
    assert!(matches!(
        effects.as_slice(),
        [Effect::Backend(Command::Discord(DiscordCommand::PrefetchFavorites(urls)))]
            if urls.is_empty()
    ));
}

#[test]
fn going_idle_while_signed_out_tells_nobody() {
    let inactive = || Action::Inactive {
        since: Some(1),
        show_idle: true,
    };
    let mut app = Application::default();
    assert!(app.dispatch(inactive()).is_empty());
    let mut app = connected();
    assert!(matches!(
        app.dispatch(inactive()).as_slice(),
        [Effect::Backend(Command::Discord(
            DiscordCommand::Inactive { .. }
        ))]
    ));
}

#[test]
fn discord_emoji_favourites_and_uses_rank_and_last_through_partial_updates() {
    let mut app = connected();
    let now = crate::clock::now_ms();
    let used = |total, days: &[u64]| crate::chat::PlaceUses {
        total,
        recent: days.iter().map(|days| now - days * 86_400_000).collect(),
    };
    app.apply(Event::DiscordEmojis(crate::chat::DiscordEmojis {
        favorites: Some(vec!["skull_crossbones".into()]),
        used: Some(vec![
            ("thumbsup".into(), used(2, &[300])),
            ("joy".into(), used(9, &[0, 0])),
            ("sob".into(), used(1, &[])),
        ]),
        reactions: Some(vec![("fire".into(), used(1, &[0]))]),
    }));
    // Used most lately first; even an old use counts for something, but one
    // with no recent uses isn't frequent.
    let lists = &app.state.discord_emojis;
    assert_eq!(lists.frequent, ["joy", "thumbsup"]);
    assert_eq!(lists.reactions, ["fire"]);
    // An update that leaves the uses out didn't change them.
    app.apply(Event::DiscordEmojis(crate::chat::DiscordEmojis {
        favorites: Some(vec!["heart".into()]),
        ..Default::default()
    }));
    let lists = &app.state.discord_emojis;
    assert_eq!(lists.favorites, ["heart"]);
    assert_eq!(lists.frequent, ["joy", "thumbsup"]);
    assert_eq!(lists.reactions, ["fire"]);
}

#[test]
fn only_as_many_frequent_emoji_as_discord_keeps_stay() {
    let mut app = connected();
    let now = crate::clock::now_ms();
    let used = (0..100)
        .map(|index| {
            (
                format!("emoji{index:03}"),
                crate::chat::PlaceUses {
                    total: 100 - index,
                    recent: vec![now],
                },
            )
        })
        .collect();
    app.apply(Event::DiscordEmojis(crate::chat::DiscordEmojis {
        used: Some(used),
        ..Default::default()
    }));
    let frequent = &app.state.discord_emojis.frequent;
    assert_eq!(frequent.len(), 42);
    assert_eq!(frequent[0], "emoji000");
}

#[cfg(feature = "cordn")]
mod cordn;

#[test]
fn a_video_call_joins_then_turns_the_camera_on_once_connected_and_forgets_a_failed_join() {
    let films = |effects: &[Effect]| {
        effects
            .iter()
            .filter(|effect| {
                matches!(
                    effect,
                    Effect::Backend(Command::Voice(voice::Command::Video(true)))
                )
            })
            .count()
    };
    let mut app = bob_live_in_lounge();
    let me = || in_call("@alice:test", true, false);
    assert!(matches!(
        app.dispatch(Action::StartVideoCall("lounge".into())).as_slice(),
        [Effect::Backend(Command::Voice(voice::Command::Join(room)))] if room == "lounge"
    ));
    assert_eq!(app.state.pending_camera.as_deref(), Some("lounge"));
    assert_eq!(
        films(&app.apply(call(Phase::Joining, "lounge", vec![me()]))),
        0
    );
    assert_eq!(
        films(&app.apply(call(Phase::Connected, "lounge", vec![me()]))),
        1
    );
    assert!(app.state.pending_camera.is_none());
    // Filmed once.
    assert_eq!(
        films(&app.apply(call(Phase::Connected, "lounge", vec![me()]))),
        0
    );

    // A join that fails forgets the camera.
    let mut app = bob_live_in_lounge();
    app.dispatch(Action::StartVideoCall("lounge".into()));
    app.apply(call(Phase::Joining, "lounge", vec![]));
    app.apply(Event::Voice(voice::State {
        error: Some("Discord voice took too long to connect. Try again.".into()),
        ..Default::default()
    }));
    assert!(app.state.pending_camera.is_none());
}

#[test]
fn back_and_forward_walk_the_conversations_visited_without_recording_the_walk() {
    let mut app = connected();
    app.state.selected = None;
    app.dispatch(Action::Open("general".into()));
    app.state.nav_back.clear();
    assert!(!app.state.can_go_back() && !app.state.can_go_forward());
    app.dispatch(Action::Open("games".into()));
    app.dispatch(Action::Open("dm".into()));
    assert_eq!(app.state.selected.as_deref(), Some("dm"));
    assert!(app.state.can_go_back() && !app.state.can_go_forward());

    app.dispatch(Action::NavigateBack);
    assert_eq!(app.state.selected.as_deref(), Some("games"));
    app.dispatch(Action::NavigateBack);
    assert_eq!(app.state.selected.as_deref(), Some("general"));
    assert!(!app.state.can_go_back() && app.state.can_go_forward());
    // Nowhere further back.
    assert!(app.dispatch(Action::NavigateBack).is_empty());
    assert_eq!(app.state.selected.as_deref(), Some("general"));

    app.dispatch(Action::NavigateForward);
    assert_eq!(app.state.selected.as_deref(), Some("games"));
    // Opening something new drops what was forward, as a browser does.
    app.dispatch(Action::Open("lounge".into()));
    assert!(!app.state.can_go_forward());
    app.dispatch(Action::NavigateBack);
    assert_eq!(app.state.selected.as_deref(), Some("games"));
    app.dispatch(Action::NavigateBack);
    assert_eq!(app.state.selected.as_deref(), Some("general"));
}

#[test]
fn back_and_forward_return_to_the_screens_of_the_dm_list() {
    let mut app = connected();
    app.state.nav_back.clear();
    let screen = |app: &Application| app.state.dm_screen;
    app.dispatch(Action::OpenDmScreen(DmScreen::Friends));
    // Opening the screen already open records nothing.
    app.dispatch(Action::OpenDmScreen(DmScreen::Friends));
    app.dispatch(Action::OpenDmScreen(DmScreen::Requests));
    assert_eq!(
        app.state.nav_back,
        [
            HistoryPlace::Room("dm".into()),
            HistoryPlace::Dm(DmScreen::Friends)
        ]
    );
    assert!(app.state.can_go_back() && !app.state.can_go_forward());

    app.dispatch(Action::NavigateBack);
    assert_eq!(screen(&app), Some(DmScreen::Friends));
    assert_eq!(app.state.selected, None);
    assert!(app.state.can_go_back() && app.state.can_go_forward());
    app.dispatch(Action::NavigateBack);
    assert_eq!(screen(&app), None);
    assert_eq!(app.state.selected.as_deref(), Some("dm"));
    assert!(!app.state.can_go_back() && app.state.can_go_forward());

    // Forward goes through the screens again, and the walk records nothing.
    app.dispatch(Action::NavigateForward);
    assert_eq!(screen(&app), Some(DmScreen::Friends));
    app.dispatch(Action::NavigateForward);
    assert_eq!(screen(&app), Some(DmScreen::Requests));
    assert!(!app.state.can_go_forward());
    assert!(app.state.nav_forward.is_empty());
    assert_eq!(app.state.nav_back.len(), 2);

    // A new visit drops what was forward.
    app.dispatch(Action::NavigateBack);
    app.dispatch(Action::SelectRoom("dm".into()));
    assert!(!app.state.can_go_forward());
    app.dispatch(Action::NavigateBack);
    assert_eq!(screen(&app), Some(DmScreen::Friends));
}

#[test]
fn back_from_a_server_returns_to_the_friends_list_among_the_direct_messages() {
    let mut app = connected();
    app.state.nav_back.clear();
    app.dispatch(Action::OpenDmScreen(DmScreen::Friends));
    app.dispatch(Action::Navigate(Navigation::Server("friends".into())));
    assert_eq!(app.state.dm_screen, None);
    assert!(app.state.selected.is_some());
    app.dispatch(Action::NavigateBack);
    assert_eq!(app.state.navigation, Navigation::DirectMessages);
    assert_eq!(app.state.dm_screen, Some(DmScreen::Friends));
    assert_eq!(app.state.selected, None);
    app.dispatch(Action::NavigateForward);
    assert_eq!(app.state.navigation, Navigation::Server("friends".into()));
    assert_eq!(app.state.dm_screen, None);
}

#[test]
fn a_place_that_is_gone_is_skipped_and_the_history_keeps_fifty() {
    let mut app = connected();
    app.state.nav_back.clear();
    app.dispatch(Action::OpenDmScreen(DmScreen::Friends));
    app.dispatch(Action::SelectRoom("dm".into()));
    app.dispatch(Action::Open("games".into()));
    // Behind "games" are "dm", the friends list and "dm" again; with "dm"
    // gone the arrow still has the screen to go to.
    app.state.rooms.retain(|room| room.id != "dm");
    assert!(app.state.can_go_back());
    app.dispatch(Action::NavigateBack);
    assert_eq!(app.state.dm_screen, Some(DmScreen::Friends));
    assert!(!app.state.can_go_back());

    let mut app = connected();
    app.state.nav_back.clear();
    for turn in 0..80 {
        let screen = if turn % 2 == 0 {
            DmScreen::Friends
        } else {
            DmScreen::Requests
        };
        app.dispatch(Action::OpenDmScreen(screen));
        app.dispatch(Action::SelectRoom("dm".into()));
    }
    assert_eq!(app.state.nav_back.len(), 50);
}

/// The account's card keeps its main profile: a card of the account opened
/// in a server, whose banner, bio and theme are the server's, leaves it be.
#[test]
fn the_account_card_keeps_the_main_profile_not_a_servers() {
    let mut app = Application::default();
    app.state.discord_user = Some("1".into());
    let main = Profile {
        id: "1".into(),
        bio: "main".into(),
        theme: Some([1, 2]),
        ..Default::default()
    };
    app.apply(Event::Profile {
        user: "1".into(),
        result: Ok(main.clone()),
    });
    app.apply(Event::KeptProfile {
        user: "1".into(),
        profile: Profile {
            bio: "server".into(),
            theme: Some([3, 4]),
            joined: Some("1 September 2026".into()),
            ..main.clone()
        },
    });
    app.apply(Event::Profile {
        user: "1".into(),
        result: Ok(Profile {
            bio: "server".into(),
            joined: Some("1 September 2026".into()),
            ..main.clone()
        }),
    });
    assert_eq!(app.state.account_profile.as_deref(), Some(&main));
}

