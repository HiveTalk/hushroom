//! The preview, which shows Hushroom with sample rooms and no account.

use super::*;

impl Application {
    pub(super) fn start_preview(&mut self) -> Vec<Effect> {
        if self.state.busy || self.state.account.is_some() || self.state.preview {
            return vec![];
        }
        self.state.preview = true;
        self.state.servers = [
            ChatServer {
                id: "friends".into(),
                name: "Friends".into(),
                channels: vec![
                    "general".into(),
                    "games".into(),
                    "weekend".into(),
                    "lounge".into(),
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
            },
            ChatServer {
                id: "coop".into(),
                name: "Co-op crew".into(),
                channels: vec![
                    "announcements".into(),
                    "looking-for-group".into(),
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
            },
        ]
        .into_iter()
        .map(Arc::new)
        .collect();
        self.state.navigation = Navigation::Server("friends".into());
        self.state.rooms = [
            preview_room("general", "general", false, 4),
            preview_room("games", "games", false, 4),
            preview_room("weekend", "weekend plans", false, 4),
            preview_room("announcements", "announcements", false, 3),
            preview_room("looking-for-group", "looking-for-group", false, 3),
            ChatRoom {
                voice: true,
                ..preview_room("lounge", "Lounge", false, 4)
            },
            ChatRoom {
                voice: true,
                ..preview_room("party-voice", "Party", false, 3)
            },
            preview_room("sam", "Sam", true, 2),
            preview_room("riley", "Riley", true, 2),
            preview_room("party", "Friday crew", true, 3),
        ]
        .into_iter()
        .map(Arc::new)
        .collect();
        self.state.list_changes = self.state.list_changes.wrapping_add(1);
        // Sam's banner, drawn here: the preview fetches nothing.
        self.state
            .pictures
            .insert(PREVIEW_BANNER.into(), Arc::new(preview_banner()));
        for (room, lines) in [
            (
                "announcements",
                vec![(
                    "Riley",
                    "Welcome to Co-op crew. This server has its own channels.",
                )],
            ),
            (
                "looking-for-group",
                vec![("Sam", "Looking for one more for co-op tonight.")],
            ),
            (
                "general",
                vec![
                    ("Sam", "Anyone around tonight?"),
                    (
                        "Sam",
                        "Thinking **co-op** after nine, if people are up for it.",
                    ),
                    ("Riley", "Yep. I should be free after dinner."),
                    ("You", "Nice, let's get a game going."),
                    (
                        "Sam",
                        "This is the local preview. Pick a conversation on the left, or send a message below to try it out.",
                    ),
                ],
            ),
            (
                "games",
                vec![
                    ("Riley", "What are we playing next?"),
                    ("Sam", "Something co-op. I'm open to suggestions."),
                ],
            ),
            (
                "sam",
                vec![(
                    "Sam",
                    "Hey! This is a sample DM. Your preview messages stay on this computer.",
                )],
            ),
            (
                "party",
                vec![
                    ("Riley", "Who's joining on Friday?"),
                    ("Sam", "Count me in."),
                ],
            ),
        ] {
            self.samples.insert(
                room.into(),
                lines
                    .into_iter()
                    .enumerate()
                    .map(|(i, (author, body))| {
                        Arc::new(ChatMessage {
                            id: format!("{room}-{i}"),
                            item: format!("{room}-{i}"),
                            author: author.into(),
                            sender: author.into(),
                            formatted: has_markdown(body),
                            body: body.into(),
                            time: format!("19:{:02}", 20 + i),
                            own: author == "You",
                            can_edit: author == "You",
                            can_delete: author == "You",
                            ..sample_actions()
                        })
                    })
                    .collect(),
            );
        }
        // Each sample's newest line, as a list of chats shows it under its
        // name, the latest spoken in first.
        let rooms = std::mem::take(&mut self.state.rooms);
        self.state.rooms = rooms
            .into_iter()
            .enumerate()
            .map(|(ix, room)| match self.samples.get(&room.id).and_then(|lines| lines.last()) {
                Some(last) => {
                    let mut room = ChatRoom::clone(&room);
                    room.last_message = Some(Arc::from(crate::chat::notification_text(&last.body)));
                    room.last_active = 1_000 - ix as u64;
                    Arc::new(room)
                }
                None => room,
            })
            .collect();
        // A sample invite lifecycle, so the inbox's Invites tab can be tried
        // offline: two welcomes to answer — the second naming a room the
        // list already has, as an invite to one group from two coordinators
        // arrives, so the collision warning shows too — one join to approve,
        // and two rooms this account asked to join and still waits on — the
        // second without a name, as one comes through a bare link.
        self.state.cordn = Some(Arc::new(crate::chat::CordnSnapshot {
            npub: "npub1preview".into(),
            welcomes: vec![
                crate::chat::CordnWelcome {
                    kp_ref: "preview-kp".into(),
                    coordinator: "aa".repeat(32),
                    group_name: "Co-op crew".into(),
                    inviter_name: "Sam".into(),
                    ..Default::default()
                },
                crate::chat::CordnWelcome {
                    kp_ref: "preview-kp-2".into(),
                    coordinator: "ff".repeat(32),
                    group_name: "Friday crew".into(),
                    inviter_name: "Riley".into(),
                    ..Default::default()
                },
            ],
            join_requests: vec![crate::chat::CordnJoinRequest {
                gid: "bb".repeat(16),
                group_name: "weekend plans".into(),
                requester_pk: "cc".repeat(32),
                requester_name: "Riley".into(),
                coordinator: "aa".repeat(32),
                kp_ref: None,
                at_ms: 1000,
            }],
            sent_join_requests: vec![
                hushroom_cordn::store::SentJoinRequest {
                    coordinator: "aa".repeat(32),
                    gid: "dd".repeat(16),
                    name: Some("Nostr Health Group".into()),
                },
                hushroom_cordn::store::SentJoinRequest {
                    coordinator: "aa".repeat(32),
                    gid: "ee".repeat(16),
                    name: None,
                },
            ],
            ..Default::default()
        }));
        self.select("general".into())
    }

    /// The preview's devices as listed for it; nothing else about voice is real.
    pub fn preview_devices(&mut self, devices: Result<voice::Devices, String>) {
        if !self.state.preview {
            return;
        }
        match devices {
            Ok(devices) => {
                self.state.voice.microphones = devices.microphones;
                self.state.voice.speakers = devices.speakers;
                self.state.voice.cameras = devices.cameras;
            }
            Err(error) => self.state.voice.error = Some(error),
        }
    }

    /// A preview call's starting state, keeping the devices listed and chosen so far.
    pub(super) fn preview_voice(&self) -> voice::State {
        let voice = &self.state.voice;
        voice::State {
            microphones: voice.microphones.clone(),
            speakers: voice.speakers.clone(),
            cameras: voice.cameras.clone(),
            microphone: voice.microphone.clone(),
            speaker: voice.speaker.clone(),
            camera: voice.camera.clone(),
            ..Default::default()
        }
    }
}

pub(super) fn preview_room(id: &str, name: &str, direct: bool, members: u64) -> ChatRoom {
    ChatRoom {
        id: id.into(),
        network: Network::Cordn,
        // The samples forward and can be searched, and do nothing that
        // takes an account.
        capabilities: crate::network::Capabilities {
            forward: true,
            search: true,
            ..Default::default()
        },
        name: name.into(),
        direct,
        voice: false,
        encrypted: true,
        members,
        unread: 0,
        mentions: 0,
        muted: false,
        muted_until: None,
        last_read: None,
        locked: false,
        join_locked: false,
        read_only: false,
        reacts: Reacts::Any,
        slowed: false,
        timed_out_until: None,
        category: String::new(),
        category_id: None,
        request: false,
        person: (direct && members <= 2).then(|| format!("@{id}:preview.local")),
        people: vec![],
        ringing: vec![],
        incoming: false,
        avatar: None,
        decoration: None,
        nameplate: None,
        style: None,
        upload_limit: 50 * 1024 * 1024,
        presence: None,
        activity: None,
        activities: Default::default(),
        parent: None,
        forum: false,
        mark: Default::default(),
        unlisted: false,
        tag: None,
        official: false,
        empty: false,
        preview: None,
        voice_started: None,
        last_active: 0,
        last_message: None,
    }
}

/// Sample members whose names match the preview's messages.
pub(super) fn preview_members(room: &str) -> Vec<ChatMember> {
    use Role::{Admin, Member, Moderator};
    let people: &[(&str, Role)] = match room {
        "announcements" | "looking-for-group" => {
            &[("Riley", Admin), ("Sam", Member), ("You", Member)]
        }
        "party" => &[("Riley", Member), ("Sam", Member), ("You", Member)],
        "sam" => &[("Sam", Member), ("You", Member)],
        "riley" => &[("Riley", Member), ("You", Member)],
        _ => &[
            ("You", Admin),
            ("Sam", Moderator),
            ("Riley", Member),
            ("Morgan", Member),
        ],
    };
    let mut members: Vec<_> = people
        .iter()
        .map(|&(name, role)| ChatMember {
            bot: false,
            id: format!("@{}:preview.local", name.to_lowercase()),
            name: name.into(),
            username: None,
            role,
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
        })
        .collect();
    chat::sort_members(&mut members);
    members
}

/// The address Sam's sample banner is kept under.
pub(super) const PREVIEW_BANNER: &str = "preview:banner/sam";

/// What a sample person's profile says about them: their about, NIP-05
/// address and banner.
pub(super) fn preview_card(
    id: &str,
) -> Option<(&'static str, Option<&'static str>, Option<&'static str>)> {
    match id {
        "@sam:preview.local" => Some((
            "Plays co-op most evenings and hosts the Friday games. Ask about the board game shelf.",
            Some("sam@preview.local"),
            Some(PREVIEW_BANNER),
        )),
        "@riley:preview.local" => Some(("", Some("riley@preview.local"), None)),
        _ => None,
    }
}

/// What a sample group says it is for.
pub(super) fn preview_description(room: &str) -> &'static str {
    match room {
        "general" => "Everything that isn't games.",
        "games" => "What we're playing, and what's next.",
        "weekend" => "Plans for Saturday and Sunday.",
        "announcements" => "News from the crew. Admins post here.",
        "looking-for-group" => "Find people for a game tonight.",
        _ => "",
    }
}

/// A wide banner fading across the preview's colors, made of pixels: the
/// preview has no network to fetch a picture from.
fn preview_banner() -> Picture {
    let (width, height) = (480u32, 120u32);
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let t = x as f32 / (width - 1) as f32;
            let glow = 1.0 - (y as f32 / height as f32 - 0.5).abs();
            let mix = |a: f32, b: f32| ((a + (b - a) * t) * (0.7 + 0.3 * glow)) as u8;
            rgba.extend_from_slice(&[mix(40.0, 120.0), mix(60.0, 200.0), mix(140.0, 190.0), 255]);
        }
    }
    Picture {
        width,
        height,
        rgba: chat::Pixels::new(width, height, rgba),
        animation: None,
    }
}

/// Preview messages support every local action; sent ones are also editable.
pub(super) fn sample_actions() -> ChatMessage {
    ChatMessage {
        can_reply: true,
        can_edit: true,
        can_delete: true,
        can_react: true,
        can_forward: true,
        can_pin: true,
        ..Default::default()
    }
}
