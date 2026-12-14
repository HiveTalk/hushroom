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
fn turning_embedded_notes_off_tells_the_backend_and_the_preview_asks_nothing() {
    let mut app = connected();
    let effects = app.dispatch(Action::EmbeddedNotes(false));
    assert!(matches!(
        effects.as_slice(),
        [Effect::Backend(Command::EmbeddedNotes(false))]
    ));
    let mut preview = connected();
    preview.state.preview = true;
    assert!(preview.dispatch(Action::EmbeddedNotes(true)).is_empty());
}

#[test]
fn a_reminder_is_titled_with_its_group_and_comes_whatever_the_group_is_set_to() {
    let mut app = connected();
    let remind = |app: &mut Application, room: &str| {
        app.apply(Event::Remind(chat::Reminder {
            room: room.into(),
            body: "📅 Meetup starts in 10 minutes".into(),
        }))
    };
    let shown = |effects: Vec<Effect>| match effects.as_slice() {
        // Its own effect and no message's, so that reminders can be turned
        // off by themselves.
        [Effect::Remind(alert)] => {
            assert!(alert.reminder && !alert.call && !alert.mention);
            assert_eq!(alert.body, "📅 Meetup starts in 10 minutes");
            (alert.room.clone(), alert.title.clone())
        }
        _ => panic!("expected one reminder"),
    };
    assert_eq!(
        shown(remind(&mut app, "games")),
        ("games".into(), "games".into())
    );

    // A muted group still reminds, and so does one open on screen: the
    // reminder is for an event the person said they would go to, and no
    // message that they are already reading.
    let at = app
        .state
        .rooms
        .iter()
        .position(|room| room.id == "games")
        .unwrap();
    let mut room = (*app.state.rooms[at]).clone();
    room.muted = true;
    app.state.rooms[at] = Arc::new(room);
    shown(remind(&mut app, "games"));
    app.dispatch(Action::WindowFocused(true));
    app.dispatch(Action::SelectRoom("games".into()));
    shown(remind(&mut app, "games"));

    // One for a group that is not listed, as after leaving it, is dropped.
    assert!(remind(&mut app, "unknown").is_empty());
}

#[test]
fn what_is_coming_up_is_kept_by_group_and_dropped_with_its_last_event() {
    use crate::calendar_event::{CalendarEvent, Listed};

    let mut app = connected();
    let listed = |title: &str| Listed {
        event: Arc::new(CalendarEvent {
            title: title.into(),
            ..Default::default()
        }),
        item: format!("row-{title}"),
    };
    let titles = |app: &Application, room: &str| -> Vec<String> {
        app.state
            .calendars
            .get(room)
            .into_iter()
            .flatten()
            .map(|listed| listed.event.title.clone())
            .collect()
    };
    let calendar = |room: &str, events: Vec<Listed>| Event::Calendar {
        room: room.into(),
        events,
    };

    app.apply(calendar("games", vec![listed("Meetup"), listed("Finals")]));
    app.apply(calendar("general", vec![listed("Standup")]));
    assert_eq!(titles(&app, "games"), ["Meetup", "Finals"]);
    assert_eq!(titles(&app, "general"), ["Standup"]);

    // What comes for a group replaces what was kept for it, and no other's.
    app.apply(calendar("games", vec![listed("Finals")]));
    assert_eq!(titles(&app, "games"), ["Finals"]);
    assert_eq!(titles(&app, "general"), ["Standup"]);

    // A group with nothing left, or left itself, is not kept at all.
    app.apply(calendar("games", vec![]));
    assert!(!app.state.calendars.contains_key("games"));

    // Signing out forgets every group's.
    app.apply(Event::LoggedOut);
    assert!(app.state.calendars.is_empty());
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

/// The lists as the backend sent them last, with one more unread in `room`,
/// as a message arriving sends them again.
fn lists_after_a_message(app: &Application, room: &str) -> Event {
    let mut rooms = owned(&app.listed_rooms);
    for listed in &mut rooms {
        if listed.id == room {
            listed.unread += 1;
        }
    }
    Event::Rooms(RoomIndex {
        rooms,
        servers: owned(&app.listed_servers),
    })
}

#[test]
fn closing_a_conversation_shows_none_until_one_is_chosen() {
    let mut app = connected();
    assert_eq!(app.state.selected.as_deref(), Some("dm"));
    assert!(matches!(
        app.dispatch(Action::CloseConversation).as_slice(),
        [Effect::Backend(Command::CloseRoom)]
    ));
    assert_eq!(app.state.selected, None);
    assert!(app.state.selected_room().is_none());
    // With none open there is nothing to close.
    assert!(app.dispatch(Action::CloseConversation).is_empty());

    // The lists coming again, as they do with each message, open none.
    let lists = lists_after_a_message(&app, "dm");
    assert!(app.apply(lists).is_empty());
    assert_eq!(app.state.selected, None);

    // Choosing it opens it, and the lists pick for themselves again.
    app.dispatch(Action::SelectRoom("dm".into()));
    assert_eq!(app.state.selected.as_deref(), Some("dm"));
    assert!(!app.closed);
}

#[test]
fn a_closed_conversation_comes_back_by_going_back_or_to_its_server() {
    let mut app = connected();
    app.dispatch(Action::Navigate(Navigation::Server("friends".into())));
    app.dispatch(Action::SelectRoom("games".into()));
    app.dispatch(Action::CloseConversation);
    assert_eq!(app.state.selected, None);
    assert!(app.state.can_go_back());
    app.dispatch(Action::NavigateBack);
    assert_eq!(app.state.selected.as_deref(), Some("games"));

    // Going elsewhere and returning shows the channel that was closed.
    app.dispatch(Action::CloseConversation);
    app.dispatch(Action::Navigate(Navigation::DirectMessages));
    assert_eq!(app.state.selected.as_deref(), Some("dm"));
    app.dispatch(Action::Navigate(Navigation::Server("friends".into())));
    assert_eq!(app.state.selected.as_deref(), Some("games"));
}

#[test]
fn a_conversation_stays_open_under_a_dialog_and_closing_it_drops_its_edit() {
    let mut app = editing_app();
    app.dispatch(Action::ToggleSwitcher);
    assert!(app.state.overlay_open());
    assert!(app.dispatch(Action::CloseConversation).is_empty());
    assert_eq!(app.state.selected.as_deref(), Some("dm"));
    app.dispatch(Action::CloseSwitcher);
    assert!(!app.state.overlay_open());

    app.dispatch(Action::Edit("e:$mine".into()));
    assert!(app.state.edit().is_some());
    app.dispatch(Action::CloseConversation);
    assert_eq!(app.state.selected, None);
    assert!(app.state.edit().is_none());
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
    // Up to five, and nothing goes until Send.
    let general = (*app.state.rooms[1]).clone();
    for id in ["c1", "c2", "c3", "c4", "c5"] {
        app.state.rooms.push(Arc::new(ChatRoom {
            id: id.into(),
            ..general.clone()
        }));
    }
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
fn pinned_dms_come_first_in_the_order_pinned() {
    let mut app = connected();
    app.apply(Event::Rooms(RoomIndex {
        rooms: vec![
            preview_room("dm-a", "Ann", true, 2),
            preview_room("dm-b", "Ben", true, 2),
            preview_room("dm-c", "Cat", true, 2),
            preview_room("general", "general", false, 3),
        ],
        servers: Vec::new(),
    }));
    app.dispatch(Action::Navigate(Navigation::DirectMessages));
    let order = |app: &Application| -> Vec<String> {
        app.state.scoped_rooms().map(|r| r.name.clone()).collect()
    };
    assert_eq!(order(&app), ["Ann", "Ben", "Cat"]);
    app.dispatch(Action::Pin {
        room: "dm-c".into(),
        pinned: true,
    });
    app.dispatch(Action::Pin {
        room: "dm-b".into(),
        pinned: true,
    });
    assert_eq!(order(&app), ["Cat", "Ben", "Ann"]);
    app.dispatch(Action::Pin {
        room: "dm-c".into(),
        pinned: false,
    });
    assert_eq!(order(&app), ["Ben", "Ann", "Cat"]);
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
    assert!(app.state.sending.is_empty());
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
fn a_send_in_one_room_leaves_the_others_free() {
    let mut app = connected();
    app.dispatch(Action::SetDraft("To the DM".into()));
    send_command(app.dispatch(Action::Send));
    app.dispatch(Action::Navigate(Navigation::Server("friends".into())));
    let other = app.state.selected.clone().expect("a channel opens");
    app.apply(Event::Timeline {
        room: other,
        messages: timeline(vec![]),
    });
    app.dispatch(Action::SetDraft("To the room".into()));
    assert!(app.state.can_send(), "each room waits on its own send");
    let Command::Send { room, .. } = send_command(app.dispatch(Action::Send)) else {
        unreachable!()
    };
    assert_ne!(room, "dm");
    assert!(app.dispatch(Action::Send).is_empty(), "one send at a time in a room");
    assert_eq!(app.state.sending.len(), 2);
    app.apply(Event::SendResult {
        room: room.clone(),
        body: "To the room".into(),
        result: Ok(()),
    });
    assert_eq!(app.state.draft(), "");
    assert!(app.state.sending.contains("dm"));
    app.apply(Event::SendResult {
        room: "dm".into(),
        body: "To the DM".into(),
        result: Err("offline".to_string()),
    });
    assert!(app.state.sending.is_empty());
    assert_eq!(
        app.state.drafts.get("dm").map(String::as_str),
        Some("To the DM"),
        "a failed send keeps its own room's draft"
    );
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
    app.dispatch(Action::ToggleReplyPing);
    app.dispatch(Action::SetDraft("@silent hi".into()));
    let Command::Send { body, options, .. } = send_command(app.dispatch(Action::Send)) else {
        unreachable!()
    };
    assert_eq!(body, "@silent hi", "the draft goes as typed");
    assert_eq!(options, crate::chat::SendOptions { quiet_reply: true });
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
        "a room without spoilers has no spoiler files"
    );
    let room = app
        .state
        .rooms
        .iter_mut()
        .map(Arc::make_mut)
        .find(|room| room.id == "dm")
        .unwrap();
    room.capabilities = Network::Cordn.capabilities();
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
fn each_file_after_the_first_carries_its_own_caption() {
    let folder = tempfile::tempdir().unwrap();
    let file = |name: &str| {
        let path = folder.path().join(name);
        std::fs::File::create(&path).unwrap().set_len(3).unwrap();
        path
    };
    let (sticker, cat, dog, notes) = (
        file("sticker.png"),
        file("cat.png"),
        file("dog.png"),
        file("notes.txt"),
    );
    let mut app = connected();
    app.state.strip_tracking = true;
    app.dispatch(Action::Stage(vec![
        sticker.clone(),
        cat.clone(),
        dog.clone(),
        notes.clone(),
    ]));
    app.dispatch(Action::ToggleShrinkInline(0));
    assert_eq!(
        chat::draft_caption_index(app.state.staged()),
        Some(1),
        "a file sent inline is text, so the next file takes the draft"
    );
    app.dispatch(Action::SetStagedCaption(0, "ignored: sent inline".into()));
    app.dispatch(Action::SetStagedCaption(1, "ignored: the draft captions it".into()));
    app.dispatch(Action::SetStagedCaption(
        2,
        "  a dog https://example.com/d?utm_source=x \n".into(),
    ));
    app.dispatch(Action::SetStagedCaption(3, "   ".into()));
    app.dispatch(Action::SetStagedCaption(9, "no such file".into()));
    app.dispatch(Action::SetDraft("both of them".into()));
    let Command::Send { body, files, .. } = send_command(app.dispatch(Action::Send)) else {
        unreachable!()
    };
    assert_eq!(body, "both of them");
    let captions: Vec<_> = files.iter().map(|file| file.caption.as_str()).collect();
    assert_eq!(
        captions,
        ["", "", "a dog https://example.com/d", ""],
        "captions go trimmed and in wire form; a blank one is none"
    );
    app.apply(Event::SendResult {
        room: "dm".into(),
        body,
        result: Err("offline".into()),
    });
    assert_eq!(
        app.state.staged()[2].caption,
        "  a dog https://example.com/d?utm_source=x \n",
        "a failed send keeps each caption as typed"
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
    assert!(app.state.sending.is_empty());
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

fn said(item: &str, body: &str) -> ChatMessage {
    ChatMessage {
        body: body.into(),
        ..message(item, false)
    }
}

/// Signed in, with a DM and a channel that can both be searched, and the DM
/// open and showing `messages`.
fn searchable(messages: Vec<ChatMessage>) -> Application {
    let mut app = connected();
    let room = |id: &str, direct: bool| ChatRoom {
        capabilities: crate::network::Capabilities {
            search: true,
            ..Default::default()
        },
        ..preview_room(id, id, direct, 2)
    };
    app.apply(Event::Rooms(RoomIndex {
        rooms: vec![room("dm", true), room("general", false)],
        servers: vec![ChatServer {
            id: "friends".into(),
            name: "Friends".into(),
            channels: vec!["general".into()],
            ..Default::default()
        }],
    }));
    app.apply(Event::Timeline {
        room: "dm".into(),
        messages: timeline(messages),
    });
    assert_eq!(app.state.search_place().as_deref(), Some("dm"));
    app
}

/// The items a search lists, in the order it lists them.
fn found(app: &Application) -> Vec<&str> {
    let search = app.state.search_shown().expect("a search is showing");
    search
        .results
        .iter()
        .map(|hit| hit.message.item.as_str())
        .collect()
}

#[test]
fn a_search_finds_the_messages_holding_every_word_newest_first() {
    let mut app = searchable(vec![
        said("e:1", "Lunch at noon?"),
        said("e:2", "noon works"),
        said("e:3", "LUNCH moved to one"),
        ChatMessage {
            notice: Some(chat::Notice {
                kind: chat::NoticeKind::SyncIssue,
                text: "lunch".into(),
            }),
            ..said("e:4", "lunch")
        },
        ChatMessage {
            deleted: true,
            ..said("e:5", "lunch")
        },
    ]);

    // Whatever the case, and not what is a notice or was deleted.
    let effects = app.dispatch(Action::Search(" lunch ".into()));
    assert!(effects.is_empty(), "nothing is asked of a backend");
    assert_eq!(found(&app), ["e:3", "e:1"]);
    let search = app.state.search_shown().unwrap();
    assert_eq!((search.total, search.next, search.loading), (2, 2, false));
    assert_eq!(search.query, "lunch");
    assert!(search.results.iter().all(|hit| hit.room == "dm"));
    assert!(!search.more());

    // Every word has to be there, in any order.
    app.dispatch(Action::Search("NOON lunch".into()));
    assert_eq!(found(&app), ["e:1"]);

    // Nothing found is an answer, not a wait.
    app.dispatch(Action::Search("dinner".into()));
    let search = app.state.search_shown().unwrap();
    assert_eq!((search.total, search.loading), (0, false));
    assert!(search.results.is_empty());

    // An empty query ends the search.
    app.dispatch(Action::Search("  ".into()));
    assert_eq!(app.state.search, None);
}

#[test]
fn a_search_lists_a_page_and_more_when_asked() {
    let all = (1..=60).map(|n| said(&format!("e:{n}"), &format!("match {n}")));
    let mut app = searchable(all.collect());

    app.dispatch(Action::Search("match".into()));
    let search = app.state.search_shown().unwrap();
    assert_eq!((search.total, search.next), (60, 25));
    assert!(search.more());
    assert_eq!(found(&app)[0], "e:60");
    assert_eq!(found(&app)[24], "e:36");

    app.dispatch(Action::MoreResults);
    assert_eq!(found(&app).len(), 50);
    app.dispatch(Action::MoreResults);
    let search = app.state.search_shown().unwrap();
    assert_eq!((search.total, search.next), (60, 60));
    assert!(!search.more());
    assert_eq!(found(&app)[59], "e:1");

    // With all of them listed there is no more to add.
    app.dispatch(Action::MoreResults);
    assert_eq!(found(&app).len(), 60);
}

#[test]
fn a_search_follows_its_conversation_as_the_messages_change() {
    let mut app = searchable(vec![said("e:1", "hello there"), said("e:2", "bye")]);
    app.dispatch(Action::Search("hello".into()));
    assert_eq!(found(&app), ["e:1"]);

    // One is edited out of the results and a new one comes into them.
    app.apply(Event::Timeline {
        room: "dm".into(),
        messages: timeline(vec![
            said("e:1", "goodbye there"),
            said("e:2", "bye"),
            said("e:3", "hello again"),
        ]),
    });
    assert_eq!(found(&app), ["e:3"]);
    assert_eq!(app.state.search_shown().unwrap().total, 1);

    // Asked before a conversation's messages have come, it waits for them.
    app.dispatch(Action::Navigate(Navigation::Server("friends".into())));
    app.dispatch(Action::SelectRoom("general".into()));
    assert_eq!(app.state.search_shown(), None, "the DM's search is not this room's");
    assert!(!app.state.room_ready);
    app.dispatch(Action::Search("standup".into()));
    let search = app.state.search_shown().unwrap();
    assert!(search.loading && search.results.is_empty());
    app.apply(Event::Timeline {
        room: "general".into(),
        messages: timeline(vec![said("e:9", "standup at ten")]),
    });
    assert_eq!(found(&app), ["e:9"]);
    assert!(!app.state.search_shown().unwrap().loading);
}

/// What a search of every conversation asked the backend for, if it asked.
#[cfg(feature = "cordn")]
fn asked_everywhere(effects: &[Effect]) -> Option<(&str, u32)> {
    match effects {
        [Effect::Backend(Command::Cordn(chat::CordnCommand::Search { query, limit }))] => {
            Some((query.as_str(), *limit))
        }
        _ => None,
    }
}

#[cfg(feature = "cordn")]
fn hit(room: &str, item: &str, body: &str) -> chat::SearchHit {
    chat::SearchHit {
        room: room.into(),
        message: said(item, body),
    }
}

#[cfg(feature = "cordn")]
#[test]
fn a_search_of_every_conversation_asks_the_backend_and_lists_what_it_answers() {
    let mut app = searchable(vec![said("e:1", "lunch here")]);
    assert!(app.state.searches_everywhere());

    // The scope is chosen with no search showing: nothing is asked yet.
    assert!(app.dispatch(Action::SearchEverywhere(true)).is_empty());
    let effects = app.dispatch(Action::Search(" lunch ".into()));
    assert_eq!(asked_everywhere(&effects), Some(("lunch", 25)));
    let search = app.state.search_shown().unwrap();
    assert!(search.everywhere && search.loading && search.results.is_empty());

    app.apply(Event::SearchResults {
        query: "lunch".into(),
        limit: 25,
        result: Ok((vec![hit("general", "e:7", "team lunch"), hit("dm", "e:1", "lunch here")], 2)),
    });
    let search = app.state.search_shown().unwrap();
    assert_eq!(found(&app), ["e:7", "e:1"]);
    assert_eq!(search.results[0].room, "general");
    assert_eq!((search.total, search.next, search.loading), (2, 2, false));

    // An answer to a query no longer asked changes nothing.
    app.apply(Event::SearchResults {
        query: "lun".into(),
        limit: 25,
        result: Ok((vec![], 0)),
    });
    assert_eq!(found(&app), ["e:7", "e:1"]);

    // Typing on asks again, and what was found shows until the answer.
    let effects = app.dispatch(Action::Search("lunch here".into()));
    assert_eq!(asked_everywhere(&effects), Some(("lunch here", 25)));
    let search = app.state.search_shown().unwrap();
    assert!(search.loading);
    assert_eq!(found(&app), ["e:7", "e:1"]);

    // Back to this conversation alone: its own messages answer at once,
    // and the backend is told to stop reading.
    let effects = app.dispatch(Action::SearchEverywhere(false));
    assert_eq!(asked_everywhere(&effects), Some(("", 0)));
    let search = app.state.search_shown().unwrap();
    assert!(!search.everywhere && !search.loading);
    assert_eq!(found(&app), ["e:1"]);

    // Ending a search of every conversation ends the backend's read too.
    app.dispatch(Action::SearchEverywhere(true));
    let effects = app.dispatch(Action::Search(String::new()));
    assert_eq!(asked_everywhere(&effects), Some(("", 0)));
    assert_eq!(app.state.search, None);
}

#[cfg(feature = "cordn")]
#[test]
fn a_search_of_every_conversation_asks_for_more_and_drops_an_older_answer() {
    let mut app = searchable(vec![]);
    app.dispatch(Action::SearchEverywhere(true));
    app.dispatch(Action::Search("match".into()));
    let page = |n: u32| (0..n).map(|i| hit("general", &format!("e:{i}"), "match")).collect();
    app.apply(Event::SearchResults {
        query: "match".into(),
        limit: 25,
        result: Ok((page(25), 40)),
    });
    assert!(app.state.search_shown().unwrap().more());

    let effects = app.dispatch(Action::MoreResults);
    assert_eq!(asked_everywhere(&effects), Some(("match", 50)));
    // The answer to the first request, come late, is not the one waited for.
    app.apply(Event::SearchResults {
        query: "match".into(),
        limit: 25,
        result: Ok((page(3), 3)),
    });
    assert_eq!(found(&app).len(), 25);
    app.apply(Event::SearchResults {
        query: "match".into(),
        limit: 50,
        result: Ok((page(40), 40)),
    });
    let search = app.state.search_shown().unwrap();
    assert_eq!((search.total, search.next, search.loading), (40, 40, false));
    assert!(!search.more());
    assert!(app.dispatch(Action::MoreResults).is_empty());
}

#[cfg(feature = "cordn")]
#[test]
fn a_search_of_every_conversation_says_when_it_could_not_read_them() {
    let mut app = searchable(vec![]);
    app.dispatch(Action::SearchEverywhere(true));
    app.dispatch(Action::Search("hello".into()));
    app.apply(Event::SearchResults {
        query: "hello".into(),
        limit: 25,
        result: Ok((vec![hit("general", "e:9", "hello all")], 1)),
    });
    app.dispatch(Action::Search("hello all".into()));
    assert_eq!(found(&app), ["e:9"], "shown until the answer");

    app.apply(Event::SearchResults {
        query: "hello all".into(),
        limit: 25,
        result: Err("Couldn't read the conversations to search them.".into()),
    });
    let search = app.state.search_shown().unwrap();
    assert!(!search.loading, "it is not left waiting");
    assert!(search.results.is_empty() && search.total == 0);
    assert_eq!(
        search.error.as_deref(),
        Some("Couldn't read the conversations to search them.")
    );

    // The next answer that comes clears it.
    app.dispatch(Action::Search("hello".into()));
    app.apply(Event::SearchResults {
        query: "hello".into(),
        limit: 25,
        result: Ok((vec![], 0)),
    });
    assert_eq!(app.state.search_shown().unwrap().error, None);
}

#[cfg(feature = "cordn")]
#[test]
fn a_search_of_every_conversation_stays_as_its_results_are_opened() {
    let mut app = searchable(vec![said("e:1", "hello there")]);
    app.dispatch(Action::SearchEverywhere(true));
    app.dispatch(Action::Search("hello".into()));
    app.apply(Event::SearchResults {
        query: "hello".into(),
        limit: 25,
        result: Ok((vec![
            hit("general", "e:9", "hello all"),
            hit("general", "e:8", "hello again"),
            hit("dm", "e:1", "hello there"),
        ], 3)),
    });

    // Opening a result in another conversation keeps the list.
    app.dispatch(Action::JumpInRoom {
        room: "general".into(),
        item: "e:9".into(),
    });
    assert_eq!(app.state.selected.as_deref(), Some("general"));
    assert_eq!(found(&app), ["e:9", "e:8", "e:1"]);

    // That conversation's messages come: one result was deleted since the
    // backend read it and one no longer says the word. The other
    // conversation's result is left as it was read.
    app.apply(window("general", chat::Direction::Around, true));
    app.apply(Event::Timeline {
        room: "general".into(),
        messages: timeline(vec![said("e:8", "goodbye again")]),
    });
    assert_eq!(found(&app), ["e:1"]);
    let search = app.state.search_shown().unwrap();
    assert_eq!((search.total, search.next), (1, 1));

    // Back in the first conversation its result is edited and still says
    // the word: it stays, saying what the message says now.
    app.dispatch(Action::Navigate(Navigation::DirectMessages));
    app.dispatch(Action::SelectRoom("dm".into()));
    app.apply(Event::Timeline {
        room: "dm".into(),
        messages: timeline(vec![ChatMessage {
            edited: true,
            ..said("e:1", "hello everyone")
        }]),
    });
    let search = app.state.search_shown().unwrap();
    assert_eq!(found(&app), ["e:1"]);
    assert_eq!(search.results[0].message.body, "hello everyone");
    assert!(search.results[0].message.edited);
    assert_eq!(search.total, 1);

    // The sample conversations have no backend to read them.
    let mut preview = Application::default();
    preview.dispatch(Action::Preview);
    assert!(!preview.state.searches_everywhere());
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

#[test]
fn the_rooms_someone_is_in_are_found_by_their_key_in_either_case() {
    let groups = vec![
        ("a".to_owned(), vec!["ABCD", "ef01"]),
        ("b".to_owned(), vec!["ef01"]),
        ("c".to_owned(), vec![]),
        ("d".to_owned(), vec!["abcd"]),
    ];
    assert_eq!(chat::rooms_with_member("abcd", groups.clone()), ["a", "d"]);
    assert_eq!(chat::rooms_with_member("EF01", groups.clone()), ["a", "b"]);
    assert!(chat::rooms_with_member("9999", groups).is_empty());
}

#[test]
fn a_sample_card_shows_a_banner_an_about_and_the_groups_in_common() {
    let mut app = Application::default();
    app.dispatch(Action::Preview);
    let effects = app.dispatch(Action::ShowProfile {
        user: "@sam:preview.local".into(),
        large: false,
    });
    // The preview asks no backend who Sam is.
    assert!(!effects.iter().any(|effect| matches!(effect, Effect::Backend(Command::Cordn(_)))));
    let view = app.state.profile.as_ref().expect("a card");
    assert!(view.profile.bio.contains("co-op"));
    assert_eq!(view.profile.nip05.as_deref(), Some("sam@preview.local"));
    let banner = view.profile.banner.as_deref().expect("a banner");
    assert!(app.state.pictures.contains_key(banner));
    let groups = view.groups.as_ref().expect("groups worked out");
    let rooms: Vec<_> = groups.iter().map(|g| g.room.as_str()).collect();
    // Every group Sam is in, in the room list's order; not the DMs with
    // them, "sam" and "party".
    assert_eq!(
        rooms,
        [
            "general",
            "games",
            "weekend",
            "announcements",
            "looking-for-group",
            "lounge",
            "party-voice"
        ]
    );
    assert_eq!(groups[0].name, "general");
    assert_eq!(groups[0].description, "Everything that isn't games.");
    assert!(groups[5].voice);

    // Morgan is only in the rooms everyone is in, and has no profile.
    app.dispatch(Action::ShowProfile {
        user: "@morgan:preview.local".into(),
        large: true,
    });
    let view = app.state.profile.as_ref().expect("a card");
    assert!(view.profile.bio.is_empty());
    assert_eq!(view.profile.banner, None);
    let rooms: Vec<_> = view.groups.iter().flatten().map(|g| g.room.as_str()).collect();
    assert_eq!(rooms, ["general", "games", "weekend", "lounge", "party-voice"]);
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
    let id = "war-room";
    let mut room = preview_room(id, "War room", false, 3);
    room.voice = true;
    room.mentions = 1;
    // Its chat shows beside its call.
    room.capabilities = Network::Cordn.capabilities();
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
        [Profile, Pin, LeaveGroup, CopyLink, CopyId]
    );
    assert_eq!(
        app.state.menu_choices("general"),
        [MarkRead, Invite, LeaveGroup, CopyLink, CopyId]
    );
    assert_eq!(
        app.state.menu_choices("lounge"),
        [JoinVoice, Invite, LeaveGroup, CopyLink, CopyId]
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

#[cfg(feature = "cordn")]
#[test]
fn rooms_and_servers_name_themselves_as_cordn_knows_them() {
    assert_eq!(network_id("staircase:coord:abc"), "abc");
    assert_eq!(network_id("staircase:g1"), "g1");
    assert_eq!(network_id("elsewhere"), "elsewhere");
    assert!(network_link("staircase:coord:abc").is_some());
    assert!(network_link("staircase:g1").is_some());
    assert_eq!(network_link("elsewhere"), None);
}

#[test]
fn peoples_menus_offer_their_profile_and_message_them_in_a_dm_there_is() {
    use MenuChoice::*;
    let mut app = connected();
    // This account's own menu offers no DM.
    assert_eq!(app.state.person_choices("@alice:test"), [Profile, CopyId]);
    // In their own DM, someone's menu is the DM's.
    assert_eq!(
        app.state.person_choices("@dm:preview.local"),
        [Profile, Pin, LeaveGroup, CopyId]
    );
    // An existing DM opens; without one there's nothing to open.
    app.dispatch(Action::SelectRoom("general".into()));
    app.dispatch(Action::MessagePerson("@dm:preview.local".into()));
    assert_eq!(app.state.selected.as_deref(), Some("dm"));
    assert!(
        app.dispatch(Action::MessagePerson("@bob:test".into()))
            .is_empty()
    );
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
    app.dispatch(Action::Navigate(Navigation::Server("friends".into())));
    assert!(app.state.video.is_none(), "leaving the room stops it");
}

#[test]
fn stepping_through_a_messages_images_keeps_the_ones_that_have_loaded() {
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
    let with_images = |item: &str| ChatMessage {
        id: item.into(),
        item: item.into(),
        attachments: vec![
            file("one.png", true),
            file("notes.txt", false),
            file("two.png", true),
        ],
        ..Default::default()
    };
    app.apply(Event::Timeline {
        room: "dm".into(),
        messages: timeline(vec![with_images("e:m"), with_images("e:n")]),
    });
    let view = |item: &str, index| Action::ViewImage {
        item: item.into(),
        index,
    };
    let arrive = |app: &mut Application, item: &str, index| {
        app.apply(Event::Image {
            room: "dm".into(),
            item: item.into(),
            index,
            picture: Ok(Arc::new(Picture::default())),
        });
    };
    let loaded = |app: &Application| {
        let viewer = app.state.viewer.as_ref().unwrap();
        let mut loaded: Vec<usize> = viewer
            .pictures
            .iter()
            .filter(|(_, picture)| picture.is_some())
            .map(|(index, _)| *index)
            .collect();
        loaded.sort_unstable();
        (viewer.item.clone(), viewer.index, loaded)
    };

    assert!(matches!(
        app.dispatch(view("e:m", 0)).as_slice(),
        [Effect::Backend(Command::ViewImage { item, index: 0, .. })] if item == "e:m"
    ));
    arrive(&mut app, "e:m", 0);
    assert!(app.dispatch(view("e:m", 1)).is_empty(), "a file isn't an image");
    assert_eq!(loaded(&app), ("e:m".into(), 0, vec![0]));

    // The next image is asked for, and the first is still there to go back to.
    assert!(matches!(
        app.dispatch(view("e:m", 2)).as_slice(),
        [Effect::Backend(Command::ViewImage { item, index: 2, .. })] if item == "e:m"
    ));
    assert_eq!(loaded(&app), ("e:m".into(), 2, vec![0]));
    arrive(&mut app, "e:m", 2);
    assert!(app.dispatch(view("e:m", 0)).is_empty(), "nothing to ask for again");
    assert_eq!(loaded(&app), ("e:m".into(), 0, vec![0, 2]));

    // Another message's images start from nothing.
    assert!(matches!(
        app.dispatch(view("e:n", 0)).as_slice(),
        [Effect::Backend(Command::ViewImage { item, index: 0, .. })] if item == "e:n"
    ));
    assert_eq!(loaded(&app), ("e:n".into(), 0, vec![]));
    // And so does the first message's once the viewer has closed.
    app.dispatch(Action::CloseImage);
    app.dispatch(view("e:m", 0));
    assert_eq!(loaded(&app), ("e:m".into(), 0, vec![]));
}

/// Zoomed past its viewing size, the picture in front is decoded again
/// larger, once for each size asked; the copy goes when another picture
/// comes to the front or the viewer closes.
#[test]
fn a_zoomed_picture_is_decoded_again_larger_and_let_go_with_it() {
    let mut app = connected();
    let image = |name: &str| chat::Attachment {
        name: name.into(),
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
        description: None,
    };
    app.apply(Event::Timeline {
        room: "dm".into(),
        messages: timeline(vec![ChatMessage {
            id: "e:m".into(),
            item: "e:m".into(),
            attachments: vec![image("one.jpg"), image("two.jpg")],
            ..Default::default()
        }]),
    });
    let sharpen = |index, side| Action::SharpenImage {
        item: "e:m".into(),
        index,
        side,
    };
    let sharp_comes = |app: &mut Application, index, side| {
        app.apply(Event::SharpImage {
            room: "dm".into(),
            item: "e:m".into(),
            index,
            side,
            picture: Some(Arc::new(Picture::default())),
        })
    };
    let held = |app: &Application| {
        app.state
            .viewer
            .as_ref()
            .and_then(|viewer| viewer.sharp.as_ref())
            .map(|sharp| (sharp.index, sharp.side, sharp.picture.is_some()))
    };

    app.dispatch(Action::ViewImage {
        item: "e:m".into(),
        index: 0,
    });
    assert!(
        app.dispatch(sharpen(0, 3072)).is_empty(),
        "nothing to decode again before the picture is here"
    );
    app.apply(Event::Image {
        room: "dm".into(),
        item: "e:m".into(),
        index: 0,
        picture: Ok(Arc::new(Picture::default())),
    });
    assert!(matches!(
        app.dispatch(sharpen(0, 3072)).as_slice(),
        [Effect::Backend(Command::SharpImage { index: 0, side: 3072, .. })]
    ));
    assert!(app.dispatch(sharpen(0, 2560)).is_empty(), "as large is on its way");
    assert!(app.dispatch(sharpen(1, 3072)).is_empty(), "only the picture in front");
    // Zoomed in fast: one decode at a time, the largest asked for next.
    assert!(app.dispatch(sharpen(0, 3328)).is_empty(), "one is being decoded");
    assert!(app.dispatch(sharpen(0, 3584)).is_empty(), "one is being decoded");
    assert!(sharp_comes(&mut app, 0, 2048).is_empty());
    assert_eq!(held(&app), Some((0, 3584, false)), "not the size asked");
    assert!(matches!(
        sharp_comes(&mut app, 0, 3072).as_slice(),
        [Effect::Backend(Command::SharpImage { index: 0, side: 3584, .. })]
    ));
    assert_eq!(held(&app), Some((0, 3584, true)), "held until the larger comes");
    assert!(sharp_comes(&mut app, 0, 3584).is_empty());
    assert_eq!(held(&app), Some((0, 3584, true)));
    assert!(app.dispatch(sharpen(0, 3584)).is_empty(), "as large is held");

    // Larger still, and capped: the copy held stays until the new one comes.
    assert!(matches!(
        app.dispatch(sharpen(0, 9000)).as_slice(),
        [Effect::Backend(Command::SharpImage { side: chat::SHARP_VIEW_MOST, .. })]
    ));
    assert_eq!(held(&app), Some((0, chat::SHARP_VIEW_MOST, true)));

    // Another picture in front lets it go, and so does closing. Its decode
    // still on the way, the next picture's waits for it.
    app.dispatch(Action::ViewImage {
        item: "e:m".into(),
        index: 1,
    });
    assert_eq!(held(&app), None);
    app.apply(Event::Image {
        room: "dm".into(),
        item: "e:m".into(),
        index: 1,
        picture: Ok(Arc::new(Picture::default())),
    });
    assert!(
        app.dispatch(sharpen(1, 3072)).is_empty(),
        "the last picture's decode is on its way"
    );
    assert!(matches!(
        sharp_comes(&mut app, 0, chat::SHARP_VIEW_MOST).as_slice(),
        [Effect::Backend(Command::SharpImage { index: 1, side: 3072, .. })]
    ));
    assert_eq!(held(&app), Some((1, 3072, false)), "one that comes late is not kept");
    assert!(sharp_comes(&mut app, 1, 3072).is_empty());
    assert_eq!(held(&app), Some((1, 3072, true)));
    app.dispatch(Action::ViewImage {
        item: "e:m".into(),
        index: 0,
    });
    assert_eq!(held(&app), None);
    assert_eq!(app.dispatch(sharpen(0, 3072)).len(), 1);
    app.dispatch(Action::CloseImage);
    assert!(app.state.viewer.is_none());

    // Opened again while that decode is on its way: the new one waits for it.
    app.dispatch(Action::ViewImage {
        item: "e:m".into(),
        index: 0,
    });
    app.apply(Event::Image {
        room: "dm".into(),
        item: "e:m".into(),
        index: 0,
        picture: Ok(Arc::new(Picture::default())),
    });
    assert!(
        app.dispatch(sharpen(0, 2560)).is_empty(),
        "the closed viewer's decode is on its way"
    );
    // It is of the same picture and larger, so it is kept, and nothing
    // smaller is decoded after it.
    assert!(sharp_comes(&mut app, 0, 3072).is_empty());
    assert_eq!(held(&app), Some((0, 2560, true)));
    assert!(app.dispatch(sharpen(0, 3072)).is_empty(), "as large is held");
    assert_eq!(app.dispatch(sharpen(0, 3584)).len(), 1);

    // An answer with nothing, as for a message that is gone, ends the wait
    // all the same: the next is asked for at once.
    app.dispatch(Action::ViewImage {
        item: "e:m".into(),
        index: 1,
    });
    app.apply(Event::Image {
        room: "dm".into(),
        item: "e:m".into(),
        index: 1,
        picture: Ok(Arc::new(Picture::default())),
    });
    assert!(app.dispatch(sharpen(1, 2048)).is_empty(), "one is on its way");
    let nothing = app.apply(Event::SharpImage {
        room: "dm".into(),
        item: "e:m".into(),
        index: 0,
        side: 3584,
        picture: None,
    });
    assert!(matches!(
        nothing.as_slice(),
        [Effect::Backend(Command::SharpImage { index: 1, side: 2048, .. })]
    ));
    assert!(app.apply(Event::SharpImage {
        room: "dm".into(),
        item: "e:m".into(),
        index: 1,
        side: 2048,
        picture: None,
    })
    .is_empty());
    assert_eq!(app.dispatch(sharpen(1, 2560)).len(), 1, "nothing is left waiting");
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
fn mentions_go_as_the_persons_address() {
    const SAM: &str = "3bf0c63fcb93463407af97a5e5ee64fa883d107ef9e558472c4eb9aaaefa459d";
    let mut app = connected();
    app.apply(Event::Members {
        room: "dm".into(),
        members: Ok(vec![member(SAM, "Sam")]),
    });
    // Every member is listed, so nothing is searched for.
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
    let address = crate::cordn_chat::user_mention_uri(SAM, None);
    assert!(address.starts_with("nostr:npub1"));
    assert_eq!(body, format!("{address} are you in?"));
    assert_eq!(app.state.mention_query, None);
    app.apply(Event::SendResult {
        room: "dm".into(),
        body,
        result: Ok(()),
    });
    assert_eq!(app.state.draft(), "", "the sent draft is cleared");
}

#[test]
fn avatars_turned_off_are_let_go_and_not_asked_for_until_turned_on() {
    let mut app = connected();
    let arrive = |app: &mut Application, url: &str| {
        app.apply(Event::Picture {
            url: url.into(),
            picture: Arc::new(Picture::default()),
        });
    };
    let asked = |effects: &[Effect], url: &str| {
        effects.iter().any(|effect| {
            matches!(effect, Effect::Backend(Command::Pictures(urls)) if urls.iter().any(|u| u == url))
        })
    };
    arrive(&mut app, "ann.png");
    assert!(app.state.pictures.contains_key("ann.png"));

    let off = chat::MediaPrivacy {
        avatars: false,
        ..Default::default()
    };
    let effects = app.dispatch(Action::MediaPrivacy(off));
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, Effect::Backend(Command::MediaPrivacy(m)) if *m == off)),
        "the backend is told"
    );
    assert!(app.state.pictures.is_empty(), "the avatars here go at once");
    let effects = app.dispatch(Action::LoadPictures(vec!["bob.png".into()]));
    assert!(!asked(&effects, "bob.png"), "none is asked for");
    arrive(&mut app, "bob.png");
    assert!(
        app.state.pictures.is_empty(),
        "one asked for before doesn't show"
    );

    app.dispatch(Action::MediaPrivacy(chat::MediaPrivacy::default()));
    let effects = app.dispatch(Action::LoadPictures(vec!["bob.png".into()]));
    assert!(asked(&effects, "bob.png"), "asked for once they're on again");
}

/// Whether `effects` ask the backend for the picture at `url`.
fn asks_for_picture(effects: &[Effect], url: &str) -> bool {
    effects.iter().any(|effect| {
        matches!(effect, Effect::Backend(Command::Pictures(urls)) if urls.iter().any(|u| u == url))
    })
}

fn picture_failed(app: &mut Application, url: &str, transient: bool) {
    app.apply(Event::PictureFailed {
        url: url.into(),
        transient,
    });
}

/// After the wait of the `nth` passing failure, from now, with a second to
/// spare.
fn after_backoff(nth: usize) -> std::time::Instant {
    std::time::Instant::now() + picture_retry::BACKOFF[nth] + std::time::Duration::from_secs(1)
}

#[test]
fn an_avatar_that_failed_for_now_is_asked_for_again_after_a_while() {
    let mut app = connected();
    let load = |app: &mut Application| app.dispatch(Action::LoadPictures(vec!["bob.png".into()]));
    assert!(asks_for_picture(&load(&mut app), "bob.png"));
    picture_failed(&mut app, "bob.png", true);
    assert!(!asks_for_picture(&load(&mut app), "bob.png"), "not at once");
    let due = app.next_picture_retry().expect("a retry is due later");
    assert!(due > std::time::Instant::now() + std::time::Duration::from_secs(20));

    app.release_pictures(std::time::Instant::now());
    assert!(app.take_released_pictures().is_empty(), "not yet");
    assert!(!asks_for_picture(&load(&mut app), "bob.png"));

    app.release_pictures(after_backoff(0));
    assert_eq!(
        app.take_released_pictures(),
        ["bob.png"],
        "the window forgets it asked"
    );
    assert_eq!(app.next_picture_retry(), None, "no other retry is waiting");
    assert!(
        asks_for_picture(&load(&mut app), "bob.png"),
        "asked for again as it shows"
    );
    app.apply(Event::Picture {
        url: "bob.png".into(),
        picture: Arc::new(Picture::default()),
    });
    assert!(app.state.pictures.contains_key("bob.png"));
}

#[test]
fn a_failing_avatar_waits_longer_each_time_and_then_is_left() {
    let mut app = connected();
    let load = |app: &mut Application| app.dispatch(Action::LoadPictures(vec!["bob.png".into()]));
    load(&mut app);
    for nth in 0..picture_retry::BACKOFF.len() {
        let failed_at = std::time::Instant::now();
        picture_failed(&mut app, "bob.png", true);
        let due = app.next_picture_retry().expect("a retry is due");
        let wait = due - failed_at;
        assert!(
            wait >= picture_retry::BACKOFF[nth]
                && wait < picture_retry::BACKOFF[nth] + std::time::Duration::from_secs(5),
            "failure {nth} waits {wait:?}"
        );
        app.release_pictures(after_backoff(nth));
        assert_eq!(app.take_released_pictures(), ["bob.png"]);
        assert!(asks_for_picture(&load(&mut app), "bob.png"), "retry {nth}");
    }
    picture_failed(&mut app, "bob.png", true);
    assert_eq!(app.next_picture_retry(), None, "no more retries this run");
    app.release_pictures(after_backoff(2) + picture_retry::BACKOFF[2]);
    assert!(app.take_released_pictures().is_empty());
    assert!(!asks_for_picture(&load(&mut app), "bob.png"));
}

#[test]
fn a_refused_avatar_is_not_asked_for_again_even_once_off_screen() {
    let mut app = connected();
    let load = |app: &mut Application| app.dispatch(Action::LoadPictures(vec!["gone.png".into()]));
    load(&mut app);
    picture_failed(&mut app, "gone.png", false);
    assert_eq!(app.next_picture_retry(), None, "no retry is waiting");
    // As keeping many pictures does, once it's off screen.
    app.requested_pictures.remove("gone.png");
    assert!(!asks_for_picture(&load(&mut app), "gone.png"));
    app.release_pictures(after_backoff(2));
    assert!(!asks_for_picture(&load(&mut app), "gone.png"));
}

#[test]
fn an_avatar_waiting_for_its_retry_is_not_asked_for_early_once_off_screen() {
    let mut app = connected();
    let load = |app: &mut Application| app.dispatch(Action::LoadPictures(vec!["bob.png".into()]));
    load(&mut app);
    picture_failed(&mut app, "bob.png", true);
    app.requested_pictures.remove("bob.png");
    assert!(!asks_for_picture(&load(&mut app), "bob.png"));
}

#[test]
fn a_second_failure_while_waiting_keeps_one_retry() {
    let mut app = connected();
    let load = |app: &mut Application| app.dispatch(Action::LoadPictures(vec!["bob.png".into()]));
    load(&mut app);
    picture_failed(&mut app, "bob.png", true);
    let due = app.next_picture_retry();
    picture_failed(&mut app, "bob.png", true);
    assert_eq!(app.next_picture_retry(), due, "the same retry");
    app.release_pictures(after_backoff(0));
    assert_eq!(app.take_released_pictures(), ["bob.png"]);
    load(&mut app);
    let failed_at = std::time::Instant::now();
    picture_failed(&mut app, "bob.png", true);
    let wait = app.next_picture_retry().unwrap() - failed_at;
    assert!(
        wait < picture_retry::BACKOFF[2],
        "counted as the second failure, not the third: {wait:?}"
    );
}

#[test]
fn avatars_that_failed_together_are_let_go_together() {
    let mut app = connected();
    let urls: Vec<String> = (0..50).map(|index| format!("{index}.png")).collect();
    app.dispatch(Action::LoadPictures(urls.clone()));
    for url in &urls {
        picture_failed(&mut app, url, true);
    }
    app.release_pictures(app.next_picture_retry().unwrap());
    assert_eq!(app.take_released_pictures().len(), urls.len());
    assert_eq!(app.next_picture_retry(), None, "one wake-up for them all");
}

#[test]
fn with_avatars_off_no_retry_waits_and_turned_on_they_start_afresh() {
    let mut app = connected();
    let load = |app: &mut Application| app.dispatch(Action::LoadPictures(vec!["bob.png".into()]));
    load(&mut app);
    picture_failed(&mut app, "bob.png", false);
    app.dispatch(Action::MediaPrivacy(chat::MediaPrivacy {
        avatars: false,
        ..Default::default()
    }));
    assert_eq!(app.next_picture_retry(), None);
    app.release_pictures(after_backoff(2));
    assert!(!asks_for_picture(&load(&mut app), "bob.png"), "off asks for none");
    app.dispatch(Action::MediaPrivacy(chat::MediaPrivacy::default()));
    assert!(
        asks_for_picture(&load(&mut app), "bob.png"),
        "turning them on again tries even a refused one afresh"
    );
}

#[test]
fn a_picture_on_screen_outside_the_rows_is_asked_for_again_when_let_go() {
    let mut app = connected();
    let emoji = "https://cdn.discordapp.com/emojis/7.png";
    app.state.messages = Arc::new(vec![Arc::new(ChatMessage {
        item: "m1".into(),
        emoji: vec![hushroom_core_emoji(emoji)],
        ..Default::default()
    })]);
    app.visible_messages = vec!["m1".into()];
    let effects = app.dispatch(Action::RetryPictures);
    assert!(asks_for_picture(&effects, emoji), "asked for as it shows");
    picture_failed(&mut app, emoji, true);
    assert!(!asks_for_picture(&app.dispatch(Action::RetryPictures), emoji));
    app.release_pictures(after_backoff(0));
    let effects = app.dispatch(Action::RetryPictures);
    assert!(
        asks_for_picture(&effects, emoji),
        "still on screen, it's asked for again"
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
fn animation_pins_cover_viewport_emoji_not_every_loaded_message() {
    let mut app = connected();
    app.state.messages = Arc::new(
        (0..100)
            .map(|index| {
                Arc::new(ChatMessage {
                    item: format!("m{index}"),
                    emoji: vec![hushroom_core_emoji(&format!("emoji-{index}.gif"))],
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

fn hushroom_core_emoji(picture: &str) -> crate::chat::CustomEmoji {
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

/// Which of the selected room's messages the timeline highlights, by item.
fn highlighted(app: &Application) -> Vec<String> {
    let (messages, seen) = (&app.state.messages, app.state.seen.as_deref());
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
    assert_eq!(highlighted(&app), ["e:3"]);

    // A receipt the timeline doesn't have, as on an event it leaves out,
    // makes what's newest when it opens the last message seen.
    app.dispatch(Action::SelectRoom("other".into()));
    app.apply(rooms("e:0"));
    app.dispatch(Action::SelectRoom("dm".into()));
    show(&mut app, &["e:1", "e:2", "e:3"]);
    assert!(highlighted(&app).is_empty());
    show(&mut app, &["e:1", "e:2", "e:3", "e:4", "e:5"]);
    assert_eq!(highlighted(&app), ["e:5"]);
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
