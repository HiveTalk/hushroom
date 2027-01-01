//! Unit tests covering Hushroom's GPUI + Anthos UI presentation helpers,
//! palette & theme mapping, Voice & Video device catalog, Layout serialization,
//! and Cordn Coordinator vs 2-party DM state routing.

use std::path::PathBuf;

use kit::core::RadiusPreset;
use gpui::{RenderImage, hsla};
use image::{Frame, RgbaImage};
use hushroom_core::{
    application::{Action, Application, Navigation},
    chat::{
        ChatRoom, ChatServer, Event, Picture, Pixels, Reacts, RoomIndex, CordnJoinRequest,
        CordnSnapshot, CordnWelcome, decode_picture,
    },
    network::Network,
    sounds::Sound,
    cordn_chat,
    voice::Device,
    cordn::{GroupRef, links},
};

use super::{
    images::{CACHED_URL_IMAGES, ImageCache, make_shown_pixels, picture_to_render_image, shown_image},
    layout_prefs::{AnthosBaseChoice, InputMode, Layout, MessageDensity, RadiusChoice},
    store::{
        InboxTab, RightInspectorTab, SettingsSection, SwitcherFilter, HushroomStore, device_rows,
        lookup_room_invite_link, resolve_preferred_inbox_tab, shown_room_invite_link,
        welcome_collision, WelcomeCollision,
    },
    cordn_theme,
    theme::{self, ClientStyle, CustomTheme, HushroomPalette},
};

pub(crate) fn test_room(id: &str, name: &str, direct: bool, members: u64) -> ChatRoom {
    ChatRoom {
        id: id.to_owned(),
        network: Network::Cordn,
        capabilities: Network::Cordn.capabilities(),
        name: name.to_owned(),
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
        person: None,
        people: vec![],
        ringing: vec![],
        incoming: false,
        avatar: None,
        decoration: None,
        nameplate: None,
        style: None,
        upload_limit: 25 * 1024 * 1024,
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

#[test]
fn picture_to_render_image_swaps_rgba_to_bgra_and_rejects_invalid() {
    // 2x1 RGBA picture: [R=10, G=20, B=30, A=255], [R=40, G=50, B=60, A=128]
    let pic = Picture {
        width: 2,
        height: 1,
        rgba: Pixels::new(2, 1, vec![10, 20, 30, 255, 40, 50, 60, 128]),
        animation: None,
    };
    let rendered: std::sync::Arc<RenderImage> =
        picture_to_render_image(&pic).expect("valid picture should convert");
    // GPUI stores Frame bytes intact; confirm BGRA pixel order inside Frame 0.
    assert_eq!(rendered.size(0), gpui::size(gpui::DevicePixels(2), gpui::DevicePixels(1)));
    let bytes = rendered.as_bytes(0).expect("frame 0 present");
    assert_eq!(bytes, &[30u8, 20, 10, 255, 60, 50, 40, 128]);

    // Invalid zero dimensions or short buffers must return None cleanly.
    let empty_dim = Picture {
        width: 0,
        height: 4,
        rgba: Pixels::new(0, 4, vec![]),
        animation: None,
    };
    assert!(picture_to_render_image(&empty_dim).is_none());

    let truncated = Picture {
        width: 2,
        height: 2,
        rgba: Pixels::new(2, 2, vec![1, 2, 3, 4]),
        animation: None,
    };
    assert!(picture_to_render_image(&truncated).is_none());
    let _ = (RgbaImage::new(1, 1), Frame::new(RgbaImage::new(1, 1)));
}

fn three_frame_gif(width: u32, height: u32) -> Vec<u8> {
    let mut data = Vec::new();
    {
        let mut encoder = image::codecs::gif::GifEncoder::new(&mut data);
        for index in 0..3u8 {
            let frame = Frame::from_parts(
                RgbaImage::from_pixel(width, height, image::Rgba([index * 20, 0, 0, 255])),
                0,
                0,
                image::Delay::from_numer_denom_ms(50, 1),
            );
            encoder.encode_frame(frame).expect("gif frame encodes");
        }
    }
    data
}

#[test]
fn picture_to_render_image_converts_only_an_animations_first_frame() {
    let picture = decode_picture(&three_frame_gif(4, 3), 20, 20).expect("animated gif decodes");
    assert!(picture.animation.is_some());

    // Every frame held converted is what took a gigabyte: one is converted
    // here, and the cache plays the rest a frame at a time.
    let rendered = picture_to_render_image(&picture).expect("animation converts");
    assert_eq!(rendered.frame_count(), 1);
    assert_eq!(rendered.as_bytes(0).expect("first frame").len(), 4 * 3 * 4);
    assert_eq!(rendered.as_bytes(0).expect("first frame")[2], 0);
}

#[test]
fn image_cache_plays_an_animation_a_frame_at_a_time() {
    use std::{future::Future, task::Poll, time::Duration};

    let picture = std::sync::Arc::new(
        decode_picture(&three_frame_gif(4, 3), 20, 20).expect("animated gif decodes"),
    );
    let cache = ImageCache::default();
    let clock = cache.clock();
    let mut due = std::pin::pin!(clock.next_due());
    let mut poll = || {
        let mut context = std::task::Context::from_waker(std::task::Waker::noop());
        due.as_mut().poll(&mut context)
    };
    let red = |image: &std::sync::Arc<RenderImage>| {
        assert_eq!(image.frame_count(), 1, "one frame converted at a time");
        // BGRA: red is the third byte.
        image.as_bytes(0).expect("frame")[2]
    };

    cache.mark_frame(true);
    let first = cache.get_picture(&picture).expect("first frame");
    assert_eq!(red(&first), 0);
    assert!(poll().is_ready(), "showing an animation asks for a redraw");
    assert!(poll().is_pending(), "and only once per frame due");

    // Not yet due: the same frame, and nothing retired.
    let again = cache.get_picture(&picture).expect("same frame");
    assert!(std::sync::Arc::ptr_eq(&first, &again));
    assert_eq!(cache.pending_drop_count(), 0);

    let mut shown = Vec::new();
    for _ in 0..3 {
        std::thread::sleep(Duration::from_millis(60));
        let image = cache.get_picture(&picture).expect("next frame");
        shown.push(red(&image));
    }
    // It loops back to the first frame, retiring each frame it replaced.
    assert_eq!(shown, [20, 40, 0]);
    assert_eq!(cache.pending_drop_count(), 3);
    assert!(matches!(poll(), Poll::Ready(_)));

    // A window that isn't active holds the frame on screen.
    cache.mark_frame(false);
    let held = cache.get_picture(&picture).expect("held frame");
    std::thread::sleep(Duration::from_millis(60));
    assert!(std::sync::Arc::ptr_eq(
        &held,
        &cache.get_picture(&picture).expect("still held")
    ));
    assert!(poll().is_pending(), "nothing to redraw for");
}

#[test]
fn all_built_in_themes_map_to_anthos_and_custom_themes_round_trip() {
    assert_eq!(theme::BUILT_IN.len(), 14);
    let ids: std::collections::HashSet<_> = theme::BUILT_IN.iter().map(|t| t.id).collect();
    assert_eq!(ids.len(), theme::BUILT_IN.len(), "built-in theme ids repeat");
    assert_eq!(theme::lookup(None, &[]).0, "hushroom");
    assert_eq!(theme::lookup(Some("gone"), &[]).0, "yap");
    assert_eq!(theme::HushroomPalette::default(), theme::DEFAULT.palette);
    let navy = theme::lookup(Some("navy"), &[]);
    let navy_light = theme::lookup(Some("navy-light"), &[]);
    assert_eq!((navy.0, navy.1.dark), ("navy", true));
    assert_eq!((navy_light.0, navy_light.1.dark), ("navy-light", false));
    for bt in theme::BUILT_IN {
        let anthos = theme::to_anthos_theme(
            &bt.palette,
            AnthosBaseChoice::Neutral.into_base_color(),
            RadiusPreset::Default,
        );
        assert_eq!(anthos.is_dark, bt.palette.dark, "theme {} dark mismatch", bt.id);
        assert_eq!(anthos.background, bt.palette.chat);
        assert_eq!(anthos.primary, bt.palette.accent);
        assert_eq!(anthos.destructive, bt.palette.danger);
        assert_eq!(anthos.sidebar, bt.palette.sidebar);
    }

    let mut custom = vec![CustomTheme {
        id: "dup".to_owned(),
        name: "Amber Neon".to_owned(),
        base: "yap",
        palette: {
            let mut pal = theme::YAP.palette;
            pal.set_slot(4, hsla(0.12, 0.9, 0.55, 1.0));
            pal
        },
        twin: None,
    }];
    theme::tidy_custom(&mut custom);
    assert!(custom[0].id.starts_with("custom:"));
    assert_eq!(theme::next_custom_id(&custom), "custom:2");

    let json = serde_json::to_string_pretty(&custom[0]).expect("serialize custom theme");
    let decoded: CustomTheme = serde_json::from_str(&json).expect("deserialize custom theme");
    assert_eq!(decoded.name, "Amber Neon");
    assert_eq!(decoded.id, custom[0].id);
    assert_eq!(decoded.base, "yap");
}

#[test]
fn voice_device_rows_include_default_attached_and_disconnected() {
    let attached = vec![
        Device {
            id: "mic-1".to_owned(),
            name: "USB Condenser Mic".to_owned(),
        },
        Device {
            id: "mic-2".to_owned(),
            name: "Headset Mic".to_owned(),
        },
    ];

    let rows = device_rows(&attached, None);
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].id, "");
    assert_eq!(rows[0].label, "Default");
    assert_eq!(rows[1].label, "USB Condenser Mic");
    assert_eq!(rows[2].label, "Headset Mic");

    let with_saved_attached = device_rows(&attached, Some("mic-2"));
    assert_eq!(with_saved_attached.len(), 3);

    let with_disconnected = device_rows(&attached, Some("missing-dac"));
    assert_eq!(with_disconnected.len(), 4);
    assert_eq!(with_disconnected[3].id, "missing-dac");
    assert_eq!(with_disconnected[3].label, "missing-dac (disconnected)");
}

#[test]
fn settings_sections_include_coordinators_relays_and_voice() {
    let sections = SettingsSection::all_visible();
    assert!(sections.contains(&SettingsSection::Account));
    assert!(sections.contains(&SettingsSection::Coordinators));
    assert!(sections.contains(&SettingsSection::Relays));
    assert!(sections.contains(&SettingsSection::Voice));
    assert!(sections.contains(&SettingsSection::Appearance));
    assert!(sections.contains(&SettingsSection::About));
}

#[test]
fn layout_json_round_trip_preserves_anthos_and_hushroom_settings() {
    let mut layout = Layout::default();
    layout.theme = Some("bonfire".to_owned());
    layout.client_style = ClientStyle::Classic;
    layout.anthos_base = AnthosBaseChoice::TokyoNight;
    layout.radius_preset = RadiusChoice::Balanced;
    layout.message_density = MessageDensity::Compact;
    layout.input_mode = InputMode::PushToTalk;
    layout.zoom = Some(120.0);
    layout.sidebar_width = Some(312.0);
    layout.members_hidden = true;
    layout.system_title_bar = Some(true);

    let dir = std::env::temp_dir().join(format!(
        "hushroom-layout-test-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(1)
    ));
    layout.write(&dir);
    let read_back = Layout::read(&dir);
    let _ = std::fs::remove_dir_all(&dir);

    assert_eq!(read_back.theme.as_deref(), Some("bonfire"));
    assert_eq!(read_back.client_style, ClientStyle::Classic);
    assert_eq!(read_back.anthos_base, AnthosBaseChoice::TokyoNight);
    assert_eq!(read_back.radius_preset, RadiusChoice::Balanced);
    assert_eq!(read_back.message_density, MessageDensity::Compact);
    assert_eq!(read_back.input_mode, InputMode::PushToTalk);
    assert_eq!(read_back.zoom_pct(), 120.0);
    assert_eq!(read_back.sidebar_px(), 312.0);
    assert!(read_back.members_hidden);
    assert_eq!(read_back.system_title_bar, Some(true));
}

#[test]
fn cordn_routes_two_member_dm_vs_three_member_coordinator_channel_and_inbox() {
    let mut app = Application::default();
    let coord_pk = "11223344556677889900aabbccddeeff11223344556677889900aabbccddeeff";
    let srv_id = cordn_chat::server_id(coord_pk);
    let dm_id = cordn_chat::room_id("aaaaaaaaaaaaaaaa");
    let grp_id = cordn_chat::room_id("bbbbbbbbbbbbbbbb");

    app.apply(Event::Connected {
        user: "npub1alice".into(),
        trusted: true,
        storage: "encrypted",
    });
    app.apply(Event::Cordn(CordnSnapshot {
        pubkey_hex: "00".repeat(32),
        npub: "npub1alice".into(),
        welcomes: vec![CordnWelcome {
            kp_ref: "kp-1".into(),
            coordinator: coord_pk.into(),
            group_name: "Invite Chat".into(),
            ..Default::default()
        }],
        join_requests: vec![CordnJoinRequest {
            gid: "bbbbbbbbbbbbbbbb".into(),
            group_name: "Builders".into(),
            requester_pk: "ff".repeat(32),
            requester_name: "Charlie".into(),
            coordinator: coord_pk.into(),
            kp_ref: None,
            at_ms: 1000,
        }],
        ..Default::default()
    }));

    app.apply(Event::Rooms(RoomIndex {
        rooms: vec![
            test_room(&dm_id, "Bob", true, 2),
            test_room(&grp_id, "Builders", false, 3),
        ],
        servers: vec![ChatServer {
            id: srv_id.clone(),
            name: "Main Coordinator".into(),
            channels: vec![grp_id.clone()],
            discord: false,
            ..Default::default()
        }],
    }));

    // In DirectMessages navigation, scoped_rooms lists the 2-member DM under peer's name ("Bob").
    app.dispatch(Action::Navigate(Navigation::DirectMessages));
    let dm_names: Vec<_> = app.state.scoped_rooms().map(|r| r.name.as_str()).collect();
    assert_eq!(dm_names, vec!["Bob"]);

    // In Coordinator navigation, scoped_rooms lists the 3-member group channel ("Builders").
    app.dispatch(Action::Navigate(Navigation::Server(srv_id)));
    let ch_names: Vec<_> = app.state.scoped_rooms().map(|r| r.name.as_str()).collect();
    assert_eq!(ch_names, vec!["Builders"]);

    let snap = app.state.cordn.as_ref().expect("staircase snapshot");
    assert_eq!(snap.welcomes.len(), 1);
    assert_eq!(snap.join_requests.len(), 1);
    assert_eq!(snap.welcomes.len() + snap.join_requests.len(), 2);

    // When Inbox opens with 0 unreads/mentions and pending welcomes/join requests,
    // it surfaces Invites immediately while preserving any manually chosen tab.
    assert_eq!(
        resolve_preferred_inbox_tab(InboxTab::Unreads, 0, 0, snap.welcomes.len() + snap.join_requests.len()),
        InboxTab::Invites
    );
    assert_eq!(
        resolve_preferred_inbox_tab(InboxTab::Unreads, 2, 0, 1),
        InboxTab::Unreads
    );
    assert_eq!(
        resolve_preferred_inbox_tab(InboxTab::Unreads, 0, 3, 0),
        InboxTab::Mentions
    );
    assert_eq!(
        resolve_preferred_inbox_tab(InboxTab::Mentions, 0, 0, 0),
        InboxTab::Mentions
    );
    let _ = PathBuf::new();
}

#[test]
fn cordn_invite_links_round_trip_and_lookup_resolves_prefixed_keys() {
    let coord_pk = "11223344556677889900aabbccddeeff11223344556677889900aabbccddeeff";
    let gid = "bbbbbbbbbbbbbbbb";
    let room_key = cordn_chat::room_id(gid);
    let gref = GroupRef::new(
        gid,
        Some(coord_pk.to_owned()),
        vec!["wss://relay.example.com".to_owned()],
    );

    let web_url = links::group_share(&gref, Some("Builders"), None).expect("web invite link");
    assert!(web_url.starts_with("https://cordn.net/chat/cordn1"), "{web_url}");

    let code = links::group_code(&gref, Some("Builders"), None).expect("cordn1 invite code");
    assert!(code.starts_with("cordn1"));

    for raw in [&web_url, &code] {
        let parsed = links::parse(raw).link.expect("valid Cordn group link");
        match parsed {
            links::CordnLink::Group {
                reference,
                metadata,
                ..
            } => {
                assert_eq!(reference.gid, gid);
                assert_eq!(reference.coordinator_pubkey.as_deref(), Some(coord_pk));
                assert_eq!(
                    reference.relays,
                    vec!["wss://relay.example.com".to_owned()]
                );
                assert_eq!(
                    metadata.and_then(|m| m.name).as_deref(),
                    Some("Builders")
                );
            }
            other => panic!("expected Group link, got {other:?}"),
        }
    }

    let mut snap = CordnSnapshot::default();
    snap.group_links.insert(room_key.clone(), web_url.clone());
    assert_eq!(lookup_room_invite_link(&snap, &room_key), Some(web_url.as_str()));
    assert_eq!(
        lookup_room_invite_link(&snap, gid),
        None,
        "bare gid without staircase: entry shouldn't hit prefixed map unless fallback key exists"
    );

    let mut bare_snap = CordnSnapshot::default();
    bare_snap.group_links.insert(gid.to_owned(), code.clone());
    assert_eq!(lookup_room_invite_link(&bare_snap, &room_key), Some(code.as_str()));

    // the invite field and QR show the link as the copy button copies it
    use hushroom_core::chat::{InviteLinkStyle, restyle_group_link};
    let mut layout = crate::ui::layout_prefs::Layout::default();
    for style in InviteLinkStyle::ALL {
        layout.invite_link_style = style;
        layout.invite_link_custom = "chat.example.org".into();
        let shown = shown_room_invite_link(&snap, &room_key, &layout).unwrap();
        assert!(!shown.contains("staircase"), "{style:?}: {shown}");
        let want = match style {
            InviteLinkStyle::Raw => web_url.clone(),
            _ => restyle_group_link(&web_url, style, Some("chat.example.org")),
        };
        assert_eq!(shown, want, "{style:?}");
    }
    // a bare code is shown as it is, whatever the style
    layout.invite_link_style = InviteLinkStyle::CordnWeb;
    assert_eq!(
        shown_room_invite_link(&bare_snap, &room_key, &layout),
        Some(code.clone())
    );
}

#[test]
fn all_twelve_anthos_handbook_palettes_resolve_in_light_and_dark_modes() {
    assert_eq!(AnthosBaseChoice::ALL.len(), 12);
    let mut curated_count = 0;
    for &choice in &AnthosBaseChoice::ALL {
        if choice.is_curated() {
            curated_count += 1;
        }
        let base_color = choice.into_base_color();
        assert_eq!(AnthosBaseChoice::from_base_color(base_color), choice);

        let mut dark_layout = Layout::default();
        dark_layout.use_anthos_palette = true;
        dark_layout.anthos_base = choice;
        dark_layout.anthos_dark_mode = Some(true);
        dark_layout.radius_preset = RadiusChoice::Balanced;

        let (dark_pal, dark_theme, dark_name) = theme::resolve_layout_themes(&dark_layout);
        assert!(dark_pal.dark);
        assert!(dark_theme.is_dark);
        assert!(!dark_name.is_empty());

        let mut light_layout = dark_layout.clone();
        light_layout.anthos_dark_mode = Some(false);
        let (light_pal, light_theme, light_name) = theme::resolve_layout_themes(&light_layout);
        assert!(!light_pal.dark);
        assert!(!light_theme.is_dark);
        assert!(!light_name.is_empty());

        assert!(
            (dark_pal.chat.l - light_pal.chat.l).abs() > 0.25,
            "Palette {:?} must have distinct light and dark background lightness",
            choice
        );
    }
    assert_eq!(curated_count, 7);

    for &rc in &RadiusChoice::ALL {
        assert_eq!(RadiusChoice::from_preset(rc.into_preset()), rc);
        assert!(!rc.short_label().is_empty());
    }
}

#[test]
fn right_inspector_tabs_switcher_filters_and_settings_metadata_are_complete() {
    let tabs = [
        RightInspectorTab::Members,
        RightInspectorTab::Info,
        RightInspectorTab::Search,
    ];
    assert_eq!(tabs.len(), 3);

    let filters = [
        SwitcherFilter::All,
        SwitcherFilter::DirectMessages,
        SwitcherFilter::Channels,
        SwitcherFilter::Coordinators,
    ];
    assert_eq!(filters.len(), 4);

    for &sec in SettingsSection::all_visible() {
        let _ = sec.icon();
        assert!(!sec.label().is_empty());
        assert!(!sec.category().is_empty());
        assert!(!sec.scope_badge().is_empty());
    }
}

#[test]
fn image_cache_supports_readonly_render_lookups_and_queues_missing_urls() {
    let cache = ImageCache::default();
    let mut pictures = std::collections::HashMap::new();

    // Missing URL is queued once via &self without mutating HushroomStore
    assert!(cache.get_or_queue("https://example.com/a.png", &pictures).is_none());
    assert!(cache.get_or_queue("https://example.com/a.png", &pictures).is_none());
    assert_eq!(
        cache.take_pending(),
        vec!["https://example.com/a.png".to_owned()]
    );
    assert!(cache.take_pending().is_empty());

    // Once decoded picture arrives, get_or_queue(&self) converts and caches it
    let pic = std::sync::Arc::new(Picture {
        width: 1,
        height: 1,
        rgba: Pixels::new(1, 1, vec![10, 20, 30, 255]),
        animation: None,
    });
    pictures.insert("https://example.com/a.png".to_owned(), pic.clone());
    let img1 = cache
        .get_or_queue("https://example.com/a.png", &pictures)
        .expect("cached render image");
    let img2 = cache
        .get_or_queue("https://example.com/a.png", &pictures)
        .expect("same arc pointer returns cached RenderImage");
    assert!(std::sync::Arc::ptr_eq(&img1, &img2));

    let inline1 = cache.get_picture(&pic).expect("inline picture");
    let inline2 = cache.get_picture(&pic).expect("cached inline picture");
    assert!(std::sync::Arc::ptr_eq(&inline1, &inline2));
}

#[test]
fn image_cache_evicts_least_recently_shown_urls_past_capacity() {
    let cache = ImageCache::default();
    let mut pictures = std::collections::HashMap::new();
    let picture = || {
        std::sync::Arc::new(Picture {
            width: 1,
            height: 1,
            rgba: Pixels::new(1, 1, vec![10, 20, 30, 255]),
            animation: None,
        })
    };
    let url = |i: usize| format!("https://example.com/{i}.png");

    // Fill to capacity in order, keeping the oldest entry's conversion: nothing retires yet.
    let mut oldest_first = None;
    for i in 0..CACHED_URL_IMAGES {
        pictures.insert(url(i), picture());
        let img = cache
            .get_or_queue(&url(i), &pictures)
            .expect("inserts convert");
        if i == 0 {
            oldest_first = Some(img);
        }
    }
    let oldest_first = oldest_first.expect("first entry captured");
    assert_eq!(cache.pending_drop_count(), 0);

    // Two frame boundaries age untouched entries past the two-frame on-screen
    // grace window while keeping the touched survivor inside it.
    cache.mark_frame(true);

    // Touch one middle entry so it outranks its neighbors.
    let survivor = cache
        .get_or_queue(&url(3), &pictures)
        .expect("survivor cached");

    cache.mark_frame(true);

    // One insert past capacity retires the least recently shown, down to three quarters of it.
    pictures.insert(url(CACHED_URL_IMAGES), picture());
    assert!(
        cache
            .get_or_queue(&url(CACHED_URL_IMAGES), &pictures)
            .is_some()
    );
    let retired = CACHED_URL_IMAGES + 1 - (CACHED_URL_IMAGES * 3 / 4);
    assert_eq!(cache.pending_drop_count(), retired);

    // The touched entry still serves the same conversion; the untouched oldest
    // was evicted, so it converts afresh when asked for again.
    assert!(std::sync::Arc::ptr_eq(
        &survivor,
        &cache
            .get_or_queue(&url(3), &pictures)
            .expect("survivor still cached")
    ));
    assert!(!std::sync::Arc::ptr_eq(
        &oldest_first,
        &cache
            .get_or_queue(&url(0), &pictures)
            .expect("oldest converts afresh after eviction")
    ));
}

#[test]
fn chat_markdown_preserves_shift_enter_line_breaks_and_parses_git_blocks() {
    use super::views::chat_markdown::{
        ChatBlock, extract_cordn_invite, parse_chat_blocks,
    };
    use hushroom_core::git_links::{
        extract_git_links, is_unified_diff, normalize_unified_diff,
    };

    // 1. Shift+Enter single newlines stay as distinct lines inside a paragraph;
    // double newlines start a new paragraph block.
    let multi = "First line\nSecond line\nThird line\n\nNext paragraph";
    let blocks = parse_chat_blocks(multi);
    assert_eq!(blocks.len(), 2);
    assert_eq!(
        blocks[0],
        ChatBlock::Paragraph(vec![
            "First line".into(),
            "Second line".into(),
            "Third line".into(),
        ])
    );
    assert_eq!(
        blocks[1],
        ChatBlock::Paragraph(vec!["Next paragraph".into()])
    );

    // 2. Fenced code block with filename and fenced diff block
    let code_and_diff = concat!(
        "```rust:src/main.rs\nfn main() {\n    println!(\"hi\");\n}\n```\n",
        "```diff\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,2 +1,2 @@\n-old()\n+new()\n```"
    );
    let cd_blocks = parse_chat_blocks(code_and_diff);
    assert_eq!(cd_blocks.len(), 2);
    assert!(matches!(
        &cd_blocks[0],
        ChatBlock::Code {
            lang,
            filename: Some(f),
            is_diff: false,
            ..
        } if lang == "rust" && f == "src/main.rs"
    ));
    assert!(matches!(
        &cd_blocks[1],
        ChatBlock::Code {
            is_diff: true,
            ..
        }
    ));

    // 3. Raw unfenced commit header + diff --git
    let raw_commit_diff = concat!(
        "commit b91590143adce5\n",
        "Author: Tek <tek@relay.tools>\n\n",
        "    Fix multiline chat input and git diff view\n\n",
        "diff --git a/src/ui/composer.rs b/src/ui/composer.rs\n",
        "--- a/src/ui/composer.rs\n",
        "+++ b/src/ui/composer.rs\n",
        "@@ -10,2 +10,2 @@\n",
        "-let old = false;\n",
        "+let new = true;\n"
    );
    let raw_blocks = parse_chat_blocks(raw_commit_diff);
    assert!(matches!(
        &raw_blocks[0],
        ChatBlock::CommitHeader(hdr) if hdr.sha == "b91590143adce5"
    ));
    assert!(raw_blocks.iter().any(|b| matches!(b, ChatBlock::Code { is_diff: true, .. })));

    assert!(is_unified_diff("diff", "-old\n+new"));
    let (norm, file, added, removed) = normalize_unified_diff(
        "diff --git a/src/app.rs b/src/app.rs\n--- a/src/app.rs\n+++ b/src/app.rs\n-old\n+new",
    );
    assert_eq!(file.as_deref(), Some("src/app.rs"));
    assert_eq!(added, 1);
    assert_eq!(removed, 1);
    assert!(norm.contains("- old") && norm.contains("+ new"));

    // 4. Git link extraction (gitworkshop.dev + forge issues/PRs/commits) & backtick-wrapped invite links
    let msg_with_links = "Check `https://github.com/opensauce/staircase/issues/42` and Https://code.relay.tools/opensauce/staircase/pulls/108 or commit https://code.relay.tools/opensauce/staircase/commit/b91590143adce5";
    let git_refs = extract_git_links(msg_with_links);
    assert_eq!(git_refs.len(), 3);
    assert!(git_refs[0].1.is_issue());
    assert_eq!(git_refs[0].1.short_ref().as_deref(), Some("#42"));
    assert!(git_refs[1].1.is_pr());
    assert_eq!(git_refs[1].1.short_ref().as_deref(), Some("#108"));
    assert!(git_refs[2].1.is_commit());
    assert_eq!(git_refs[2].1.short_ref().as_deref(), Some("b9159014"));

    let coord_pk = "11223344556677889900aabbccddeeff11223344556677889900aabbccddeeff";
    let gref = GroupRef::new(
        "bbbbbbbbbbbbbbbb",
        Some(coord_pk.to_owned()),
        vec!["wss://relay.example.com".to_owned()],
    );
    let code = links::group_code(&gref, Some("Builders"), None).unwrap();
    let backtick_body = format!("Join our group: `{code}`.");
    let invite = extract_cordn_invite(&backtick_body).expect("backtick link should parse");
    assert_eq!(invite.link, code);
    assert_eq!(invite.name.as_deref(), Some("Builders"));
    assert_eq!(invite.action(), "Join Group");
}

#[test]
fn mention_letterlike_folding_and_nip05_matching_work() {
    use hushroom_core::mention::{Candidate, fold_letterlike, matching};

    assert_eq!(fold_letterlike("₿²"), "b2");
    assert_eq!(fold_letterlike("Ａｌｉｃｅ"), "alice");

    let cands = vec![
        Candidate {
            name: "₿²".into(),
            username: Some("bit2 · satoshi@relay.tools · npub1xyz".into()),
            mention: "nostr:npub1xyz".into(),
            avatar: None,
            color: None,
            group: false,
            channel: false,
            voice: false,
        },
        Candidate {
            name: "Alice".into(),
            username: Some("alice@cordn.net · npub1abc".into()),
            mention: "nostr:npub1abc".into(),
            avatar: None,
            color: None,
            group: false,
            channel: false,
            voice: false,
        },
    ];

    let by_b = matching(&cands, "b", 8);
    assert_eq!(by_b.len(), 1);
    assert_eq!(by_b[0].name, "₿²");

    let by_nip05 = matching(&cands, "satoshi", 8);
    assert_eq!(by_nip05.len(), 1);
    assert_eq!(by_nip05[0].name, "₿²");
}

#[test]
fn views_enforce_pointer_cursor_only_on_external_links() {
    fn visit_dir(dir: &std::path::Path, violations: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).expect("read views dir") {
            let entry = entry.expect("dir entry");
            let path = entry.path();
            if path.is_dir() {
                visit_dir(&path, violations);
                continue;
            }
            if path.extension().and_then(|e| e.to_str()) != Some("rs") {
                continue;
            }
            let rel = path
                .to_string_lossy()
                .replace('\\', "/");
            let allowed = rel.ends_with("src/ui/views/chat_markdown.rs")
                || rel.ends_with("src/ui/views/settings/preferences.rs");
            if allowed {
                continue;
            }
            let content = std::fs::read_to_string(&path).expect("read view file");
            for (idx, line) in content.lines().enumerate() {
                if line.contains("cursor_pointer") {
                    violations.push(format!("{}:{}: {}", rel, idx + 1, line.trim()));
                }
            }
        }
    }

    let views_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .join("ui")
        .join("views");
    let mut violations = Vec::new();
    visit_dir(&views_dir, &mut violations);
    assert!(
        violations.is_empty(),
        "Handbook rule violation: pointer cursors are reserved strictly for external links:\n{}",
        violations.join("\n")
    );
}

#[test]
fn call_grid_layout_and_privacy_code_formatting() {
    use super::views::call_stage::{format_privacy_code_groups, grid_columns};

    assert_eq!(grid_columns(0), 1);
    assert_eq!(grid_columns(1), 1);
    assert_eq!(grid_columns(2), 2);
    assert_eq!(grid_columns(3), 2);
    assert_eq!(grid_columns(4), 2);
    assert_eq!(grid_columns(5), 3);
    assert_eq!(grid_columns(6), 3);
    assert_eq!(grid_columns(9), 3);

    let groups = format_privacy_code_groups("12345 67890-12345 67890-12345 67890");
    assert_eq!(
        groups,
        vec![
            "12345",
            "67890",
            "12345",
            "67890",
            "12345",
            "67890",
        ]
    );
    assert!(format_privacy_code_groups("").is_empty());
}

#[test]
fn image_cache_tracks_retired_feed_frames_for_gpu_eviction() {
    use hushroom_core::picture::Feed;

    let feed = Feed::default();
    feed.show_at(Some((1, 1)));

    let mut sink = feed.bgra_sink();
    sink(&[10, 20, 30, 255], 4, 1, 1);

    let cache = ImageCache::default();
    let first = cache.get_feed_frame("local-screen", &feed, 1, 1);
    assert!(first.is_some());
    assert_eq!(cache.pending_drop_count(), 0);

    sink(&[40, 50, 60, 255], 4, 1, 1);
    let second = cache.get_feed_frame("local-screen", &feed, 1, 1);
    assert!(second.is_some());
    assert_eq!(cache.pending_drop_count(), 1);

    cache.release_all_feed_frames();
    assert_eq!(cache.pending_drop_count(), 2);
}

#[test]
fn layout_defaults_stream_quality_to_source_60fps_high_quality() {
    use hushroom_core::voice::{Resolution, StreamCodec};

    let layout = Layout::default();
    assert_eq!(layout.effective_share_resolution(), Resolution::Source);
    assert_eq!(layout.effective_share_fps(), 60);
    assert!(layout.effective_share_high_quality());
    assert_eq!(layout.effective_share_bitrate_mbps(), 15);
    assert_eq!(layout.effective_share_codec(), StreamCodec::Vp8);
    assert!(layout.effective_share_include_cursor());
    assert!(layout.effective_share_local_mirror());
}

#[test]
fn contained_video_rect_preserves_aspect_ratio_across_thin_and_wide_containers() {
    use super::views::call_stage::compute_contained_rect;

    let cases = [
        (320.0_f32, 800.0_f32, 1920.0_f32, 1080.0_f32),
        (600.0, 600.0, 1920.0, 1080.0),
        (1600.0, 360.0, 1920.0, 1080.0),
        (2400.0, 400.0, 1080.0, 1920.0),
    ];
    for (aw, ah, mw, mh) in cases {
        let (fw, fh) = compute_contained_rect(aw, ah, mw, mh);
        assert!(
            fw <= aw + 1e-3 && fh <= ah + 1e-3,
            "contained ({fw}, {fh}) exceeded ({aw}, {ah})"
        );
        let expected_ar = mw / mh;
        let actual_ar = fw / fh;
        assert!(
            (actual_ar - expected_ar).abs() < 1e-3,
            "aspect ratio drifted: expected {expected_ar}, got {actual_ar}"
        );
    }
}

#[test]
fn pip_spring_converges_and_overshoots_smoothly() {
    use super::views::call_stage::step_pip_spring;

    let target = (88.0_f32, 56.0_f32);
    let mut pos = (200.0_f32, 200.0_f32);
    let mut vel = (-320.0_f32, -240.0_f32);
    let mut min_x = pos.0;
    let mut active = true;

    for _ in 0..240 {
        let (np, nv, a) = step_pip_spring(pos, vel, target, 0.016);
        pos = np;
        vel = nv;
        active = a;
        if pos.0 < min_x {
            min_x = pos.0;
        }
        if !active {
            break;
        }
    }

    assert!(min_x < target.0, "expected reactive corner bounce overshoot below {}, got {min_x}", target.0);
    assert!(!active, "expected PiP spring to settle within 240 steps");
    assert!((pos.0 - target.0).abs() < 1e-3);
    assert!((pos.1 - target.1).abs() < 1e-3);
}

#[test]
fn layout_persists_non_video_filter_and_call_chat_width() {
    let def = Layout::default();
    assert!(def.effective_show_non_video_participants());
    assert_eq!(def.effective_call_chat_px(), 360.0);

    let mut custom = Layout::default();
    custom.show_non_video_participants = Some(false);
    custom.call_chat_width = Some(420.0);
    let json = serde_json::to_string(&custom).expect("serialize layout");
    let decoded: Layout = serde_json::from_str(&json).expect("deserialize layout");
    assert!(!decoded.effective_show_non_video_participants());
    assert_eq!(decoded.effective_call_chat_px(), 420.0);
}

#[test]
fn account_voice_toggles_outside_calls_set_how_the_next_call_starts() {
    let mut layout = Layout::default();
    assert_eq!(HushroomStore::join_voice_state(&layout), (false, false));

    assert_eq!(HushroomStore::toggle_join_mute(&mut layout), Sound::Mute);
    assert_eq!(HushroomStore::join_voice_state(&layout), (true, false));
    assert_eq!(HushroomStore::toggle_join_mute(&mut layout), Sound::Unmute);
    assert_eq!(HushroomStore::join_voice_state(&layout), (false, false));

    assert_eq!(HushroomStore::toggle_join_deafen(&mut layout), Sound::Deafen);
    assert_eq!(HushroomStore::join_voice_state(&layout), (true, true));
    assert_eq!(HushroomStore::toggle_join_mute(&mut layout), Sound::Undeafen);
    assert_eq!(
        HushroomStore::join_voice_state(&layout),
        (false, false),
        "unmuting a deafened join undeafens it too"
    );

    layout.deafen_on_join = true;
    assert_eq!(HushroomStore::toggle_join_deafen(&mut layout), Sound::Undeafen);
    assert_eq!(HushroomStore::join_voice_state(&layout), (false, false));
}

#[test]
fn sound_effects_are_quiet_while_deafened_except_undeafening() {
    let mut voice = hushroom_core::voice::State::default();
    assert!(HushroomStore::sound_effect_audible(&voice, Sound::Message));
    voice.phase = hushroom_core::voice::Phase::Connected;
    voice.deafened = true;
    assert!(!HushroomStore::sound_effect_audible(&voice, Sound::Message));
    assert!(!HushroomStore::sound_effect_audible(&voice, Sound::Join));
    assert!(HushroomStore::sound_effect_audible(&voice, Sound::Deafen));
    assert!(HushroomStore::sound_effect_audible(&voice, Sound::Undeafen));
    voice.deafened = false;
    assert!(HushroomStore::sound_effect_audible(&voice, Sound::Message));
}

#[test]
fn sound_gain_follows_the_master_slider_and_per_sound_share() {
    let mut layout = Layout::default();
    assert_eq!(HushroomStore::sound_gain(&layout, Sound::Message), 1.0);

    layout.sound_volume = Some(50);
    assert_eq!(HushroomStore::sound_gain(&layout, Sound::Message), 0.25);
    layout.sound_volume = Some(200);
    assert_eq!(HushroomStore::sound_gain(&layout, Sound::Message), 4.0);

    layout.sound_volume = Some(100);
    layout.each_sound.insert(Sound::Message, 50);
    assert_eq!(
        HushroomStore::sound_gain(&layout, Sound::Message),
        1.0,
        "per-sound volumes wait for their adjustment setting"
    );
    layout.adjust_each_sound = true;
    assert_eq!(HushroomStore::sound_gain(&layout, Sound::Message), 0.5);
    layout.each_sound.insert(Sound::Message, 0);
    assert_eq!(HushroomStore::sound_gain(&layout, Sound::Message), 0.0);
}

#[test]
fn views_never_toggle_display_none_in_hover_styles() {
    fn visit_dir(dir: &std::path::Path, violations: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).expect("read views dir") {
            let entry = entry.expect("dir entry");
            let path = entry.path();
            if path.is_dir() {
                visit_dir(&path, violations);
                continue;
            }
            if path.extension().and_then(|e| e.to_str()) != Some("rs") {
                continue;
            }
            let rel = path.to_string_lossy().replace('\\', "/");
            let content = std::fs::read_to_string(&path).expect("read view file");
            let lines: Vec<&str> = content.lines().collect();
            for (idx, line) in lines.iter().enumerate() {
                let has_hover = line.contains(".hover(") || line.contains(".group_hover(");
                if has_hover && line.contains(".hidden()") {
                    violations.push(format!("{}:{}: {}", rel, idx + 1, line.trim()));
                }
                if idx > 0 && lines[idx - 1].trim() == ".hidden()" && has_hover {
                    violations.push(format!("{}:{}: .hidden() before {}", rel, idx + 1, line.trim()));
                }
            }
        }
    }

    let views_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .join("ui")
        .join("views");
    let mut violations = Vec::new();
    visit_dir(&views_dir, &mut violations);
    assert!(
        violations.is_empty(),
        "GPUI crash hazard: never toggle .hidden() (Display::None) inside hover/group_hover:\n{}",
        violations.join("\n")
    );
}

#[test]
fn focused_stage_layout_maximizes_stream_never_lifts_and_only_deducts_strip_height() {
    use super::views::call_stage::compute_focused_stage_layout;

    // 1. Wide/full-height stage (1600x800, 1920x1080 stream, 96px strip)
    let hidden = compute_focused_stage_layout(1600.0, 800.0, 1920.0, 1080.0, 96.0, 0.0);
    assert!((hidden.video_h - 800.0).abs() < 1e-3);
    assert!(hidden.video_y.abs() < 1e-3);
    assert!(hidden.strip_clip_h.abs() < 1e-3);

    let shown = compute_focused_stage_layout(1600.0, 800.0, 1920.0, 1080.0, 96.0, 1.0);
    assert!((shown.video_h - 704.0).abs() < 1e-3); // 800 - 96
    assert!(shown.video_y.abs() < 1e-3); // 0px upward lift
    assert!((shown.strip_y - 704.0).abs() < 1e-3);
    assert!((shown.strip_clip_h - 96.0).abs() < 1e-3);
    assert!(shown.strip_inner_offset_y.abs() < 1e-3);

    // 2. Letterboxed stage (900x900, 1920x1080 stream, 96px strip)
    let lb0 = compute_focused_stage_layout(900.0, 900.0, 1920.0, 1080.0, 96.0, 0.0);
    let lb5 = compute_focused_stage_layout(900.0, 900.0, 1920.0, 1080.0, 96.0, 0.5);
    let lb1 = compute_focused_stage_layout(900.0, 900.0, 1920.0, 1080.0, 96.0, 1.0);
    for (p, geom, clip, offset) in [
        (0.0, lb0, 0.0_f32, -96.0_f32),
        (0.5, lb5, 48.0, -48.0),
        (1.0, lb1, 96.0, 0.0),
    ] {
        assert!((geom.video_y - lb0.video_y).abs() < 1e-3, "lifted at t={p}");
        assert!((geom.video_w - lb0.video_w).abs() < 1e-3, "width changed at t={p}");
        assert!((geom.video_h - lb0.video_h).abs() < 1e-3, "height changed at t={p}");
        assert!((geom.strip_y - (geom.video_y + geom.video_h)).abs() < 1e-3);
        assert!((geom.strip_clip_h - clip).abs() < 1e-3);
        assert!((geom.strip_inner_offset_y - offset).abs() < 1e-3);
    }

    // 3. Intermediate stage (1200x740, 1920x1080 stream, 96px strip -> 32.5px initial top/bottom letterbox)
    for t in [0.0_f32, 0.25, 0.5, 0.75, 1.0] {
        let g = compute_focused_stage_layout(1200.0, 740.0, 1920.0, 1080.0, 96.0, t);
        assert!((g.video_y - 32.5).abs() < 1e-3, "video_y shifted at t={t}: {}", g.video_y);
        assert!(g.strip_y + g.strip_clip_h <= 740.0 + 1e-3);
    }

    // 4. Non-video speaker fill mode (media_w = 0, media_h = 0) fills full stage without vertical collapse
    let nv0 = compute_focused_stage_layout(1200.0, 740.0, 0.0, 0.0, 96.0, 0.0);
    assert!((nv0.video_w - 1200.0).abs() < 1e-3);
    assert!((nv0.video_h - 740.0).abs() < 1e-3);
    assert!(nv0.video_y.abs() < 1e-3);

    let nv1 = compute_focused_stage_layout(1200.0, 740.0, 0.0, 0.0, 96.0, 1.0);
    assert!((nv1.video_w - 1200.0).abs() < 1e-3);
    assert!((nv1.video_h - (740.0 - 96.0)).abs() < 1e-3);
    assert!(nv1.video_y.abs() < 1e-3);
    assert!((nv1.strip_y - (740.0 - 96.0)).abs() < 1e-3);
}

#[test]
fn stream_watch_tracker_defaults_single_and_progressively_adds_multi_streams() {
    use std::collections::HashSet;
    use super::store::StreamWatchTracker;

    let mut tracker = StreamWatchTracker::default();
    let mut focused: Option<String> = None;

    // 1. Newly started local share auto-watches once when watched is empty and local mirror is on.
    let active: HashSet<String> = ["screen:me".to_owned(), "screen:alice".to_owned()]
        .into_iter()
        .collect();
    tracker.sync(&active, Some("screen:me"), true, &mut focused);
    assert_eq!(tracker.watched.len(), 1);
    assert!(tracker.watched.contains("screen:me"));

    // 2. Switching to a single peer stream ("Watch" / "Watch Stream") replaces watched set cleanly.
    tracker.watch_single("screen:alice", true, &mut focused);
    assert_eq!(tracker.watched.len(), 1);
    assert!(tracker.watched.contains("screen:alice"));
    assert_eq!(focused.as_deref(), Some("screen:alice"));

    // 3. Adding a secondary stream ("Eye+") keeps existing streams AND tiles all watched feeds (`focused == None`).
    let mut bob_active = active.clone();
    bob_active.insert("screen:bob".to_owned());
    tracker.watch_additional("screen:bob", &mut focused);
    assert_eq!(tracker.watched.len(), 2);
    assert!(tracker.watched.contains("screen:alice"));
    assert!(tracker.watched.contains("screen:bob"));
    assert!(focused.is_none());

    // 4. Stopping one stream preserves the remaining watched stream and auto-focuses it when focused was cleared or stopped.
    tracker.stop_watching("screen:alice", &mut focused);
    assert_eq!(tracker.watched.len(), 1);
    assert!(tracker.watched.contains("screen:bob"));

    // 5. Stopping the last watched stream leaves `watched` empty (enabling hidden-non-video fallback)
    // and does NOT re-auto-watch an already-running local share.
    tracker.stop_watching("screen:bob", &mut focused);
    assert!(tracker.watched.is_empty());
    assert!(focused.is_none());

    tracker.sync(&bob_active, Some("screen:me"), true, &mut focused);
    assert!(tracker.watched.is_empty());

    // 6. Re-starting local share resets `seen_local_share` so next local share auto-watches if empty.
    let remote_only: HashSet<String> = ["screen:alice".to_owned()].into_iter().collect();
    tracker.sync(&remote_only, None, true, &mut focused);
    assert!(!tracker.seen_local_share);

    // If user is already watching Alice, a new local share does not override their selection.
    tracker.watch_single("screen:alice", true, &mut focused);
    tracker.sync(&active, Some("screen:me"), true, &mut focused);
    assert_eq!(tracker.watched.len(), 1);
    assert!(tracker.watched.contains("screen:alice"));
}

#[test]
fn activities_catalog_filters_and_layout_records_recents() {
    use super::views::activities::matching_activities;

    let all = matching_activities("");
    assert!(!all.is_empty());
    assert_eq!(all[0].id, "chess");

    let by_name = matching_activities("CHESS");
    assert_eq!(by_name.len(), 1);
    assert_eq!(by_name[0].id, "chess");

    let by_kw = matching_activities("nip-64");
    assert_eq!(by_kw.len(), 1);

    assert!(matching_activities("nonexistent-activity-xyz").is_empty());

    let mut layout = Layout::default();
    assert_eq!(layout.effective_recent_activities(), vec!["chess".to_owned()]);
    layout.record_recent_activity("other");
    assert_eq!(
        layout.effective_recent_activities(),
        vec!["other".to_owned(), "chess".to_owned()]
    );
    layout.record_recent_activity("chess");
    assert_eq!(
        layout.effective_recent_activities(),
        vec!["chess".to_owned(), "other".to_owned()]
    );
}

#[test]
fn peer_avatar_url_resolves_across_member_account_messages_contacts_and_dm() {
    use std::sync::Arc;
    use hushroom_core::chat::{ChatMember, ChatMessage, Contact, Role};

    let mut app = Application::default();
    app.state.account = Some("npub1own".into());
    app.state.account_avatar = Some("https://cdn.example/own.png".into());

    // 1. Explicit non-empty URL always wins.
    let (url, is_own) = HushroomStore::resolve_peer_avatar_url(
        &app.state,
        "npub1own",
        Some("https://cdn.example/explicit.png"),
        Some("https://cdn.example/dm.png"),
    );
    assert_eq!(url.as_deref(), Some("https://cdn.example/explicit.png"));
    assert!(is_own);

    // 2. Members lookup matches case-insensitively when explicit avatar is absent/blank.
    app.state.members = Some(Ok(Arc::new(vec![ChatMember {
        id: "npub1Peer".into(),
        bot: false,
        name: "Cloud Fodder".into(),
        username: None,
        role: Role::Member,
        avatar: Some("https://cdn.example/member.png".into()),
        decoration: None,
        nameplate: None,
        style: None,
        group: None,
        group_icon: None,
        role_icon: None,
        presence: None,
        color: None,
        activity: None,
        activities: Default::default(),
        roles: Arc::from([]),
        timed_out_until: None,
        tag: None,
        boosting_since: None,
    }])));
    let (url, is_own) = HushroomStore::resolve_peer_avatar_url(&app.state, "npub1peer", Some("  "), None);
    assert_eq!(url.as_deref(), Some("https://cdn.example/member.png"));
    assert!(!is_own);

    // 3. Own account falls back to `account_avatar` (and `cordn.own_picture`) and ignores remote DM avatar.
    app.state.members = Some(Ok(Arc::new(vec![])));
    let (url, is_own) = HushroomStore::resolve_peer_avatar_url(
        &app.state,
        "NPUB1OWN",
        None,
        Some("https://cdn.example/dm.png"),
    );
    assert_eq!(url.as_deref(), Some("https://cdn.example/own.png"));
    assert!(is_own);

    app.state.account_avatar = None;
    let mut snap = CordnSnapshot::default();
    snap.npub = "npub1staircase_own".into();
    snap.own_picture = Some("https://cdn.example/staircase-own.png".into());
    snap.contacts.push(Contact {
        id: "npub1Contact".into(),
        name: "Contact".into(),
        avatar: Some("https://cdn.example/contact.png".into()),
        detail: String::new(),
        discord: false,
    });
    app.state.cordn = Some(std::sync::Arc::new(snap));

    let (url, is_own) = HushroomStore::resolve_peer_avatar_url(
        &app.state,
        "npub1staircase_own",
        None,
        Some("https://cdn.example/dm.png"),
    );
    assert_eq!(url.as_deref(), Some("https://cdn.example/staircase-own.png"));
    assert!(is_own);

    // Clear own_picture -> own account must NOT pick up DM room's remote avatar.
    std::sync::Arc::make_mut(app.state.cordn.as_mut().unwrap()).own_picture = None;
    let (url, is_own) = HushroomStore::resolve_peer_avatar_url(
        &app.state,
        "npub1own",
        None,
        Some("https://cdn.example/dm.png"),
    );
    assert_eq!(url, None);
    assert!(is_own);

    // 4. Recent message sender fallback matches case-insensitively.
    app.state.messages = Arc::new(vec![Arc::new(ChatMessage {
        sender: "npub1Author".into(),
        avatar: Some("https://cdn.example/msg-author.png".into()),
        ..Default::default()
    })]);
    let (url, _) = HushroomStore::resolve_peer_avatar_url(&app.state, "npub1author", None, None);
    assert_eq!(url.as_deref(), Some("https://cdn.example/msg-author.png"));

    // 5. Cordn contacts fallback matches case-insensitively.
    let (url, _) = HushroomStore::resolve_peer_avatar_url(&app.state, "npub1contact", None, None);
    assert_eq!(url.as_deref(), Some("https://cdn.example/contact.png"));

    // 6. Direct DM room avatar fallback applies for remote peers.
    let (url, is_own) = HushroomStore::resolve_peer_avatar_url(
        &app.state,
        "npub1remote",
        None,
        Some("https://cdn.example/dm.png"),
    );
    assert_eq!(url.as_deref(), Some("https://cdn.example/dm.png"));
    assert!(!is_own);
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "gpui_macos::MacPlatform requires AppKit's OS main thread, which libtest worker threads aren't")]
fn chess_hushroom_room_mode_defers_wire_emit_without_double_lease_panic() {
    use std::sync::{Arc, Mutex};
    use chess_core::ChessWireMessage;
    use gpui::AppContext as _;

    let captured: Arc<Mutex<Vec<(String, ChessWireMessage)>>> = Arc::new(Mutex::new(Vec::new()));
    let captured_cb = Arc::clone(&captured);

    gpui_platform::headless().run(move |cx| {
        let chess = cx.new(anthos_chess::ChessActivityState::new);
        let chess_weak = chess.downgrade();
        let captured_inner = Arc::clone(&captured_cb);

        chess.update(cx, |st, _| {
            st.game_id = "chess-test-hushroom".to_owned();
            st.set_wire_sender(Some(Arc::new(move |outgoing, app| {
                // Re-read the leased entity inside wire_sender (previously caused double_lease_panic).
                let gid = chess_weak
                    .read_with(app, |state, _| state.game_id.clone())
                    .expect("chess entity readable inside deferred wire_sender");
                captured_inner.lock().unwrap().push((gid, outgoing.wire));
                app.quit();
            })));
        });

        // Guard against hanging if deferred emission ever regresses.
        let bg = cx.background_executor().clone();
        cx.spawn(async move |cx| {
            bg.timer(std::time::Duration::from_secs(2)).await;
            let _ = cx.update(|app| app.quit());
        })
        .detach();

        chess.update(cx, |st, cx| {
            st.set_mode(anthos_chess::GameMode::HushroomRoom, cx);
        });
    });

    let events = captured.lock().unwrap();
    assert_eq!(events.len(), 1, "expected Invite wire event from HushroomRoom switch");
    assert_eq!(events[0].0, "chess-test-hushroom");
    assert!(matches!(
        events[0].1,
        ChessWireMessage::Invite { ref game_id, .. } if game_id == "chess-test-hushroom"
    ));
}

#[test]
fn responsive_shell_and_inspector_breakpoints_follow_kit_rules() {
    use crate::ui::views::common::{is_compact_shell_width, should_show_inline_inspector};

    assert!(is_compact_shell_width(520.0));
    assert!(is_compact_shell_width(759.0));
    assert!(!is_compact_shell_width(760.0));

    assert!(!should_show_inline_inspector(720.0, false, true));
    assert!(!should_show_inline_inspector(959.0, false, true));
    assert!(should_show_inline_inspector(960.0, false, true));
    assert!(should_show_inline_inspector(640.0, true, true));
    assert!(!should_show_inline_inspector(1280.0, true, false));
}

#[test]
fn coordinator_rail_fallback_colors_use_identity_not_repeated_labels() {
    use crate::ui::views::common::fallback_avatar_color;

    let palette = HushroomPalette::default();
    let first = format!("staircase:coord:{}", "a".repeat(64));
    let second = format!("staircase:coord:{}", "b".repeat(64));
    assert_ne!(
        fallback_avatar_color(&first, &palette),
        fallback_avatar_color(&second, &palette)
    );
}

#[test]
fn style_profile_persists_all_variants_and_defaults_on_legacy_json() {
    use kit::StyleProfile;

    let legacy_json = r#"{"theme":"bonfire","zoom":110.0,"members_hidden":true}"#;
    let legacy: Layout = serde_json::from_str(legacy_json).expect("parse legacy layout json");
    assert_eq!(legacy.style_profile, StyleProfile::Crisp);
    assert_eq!(legacy.theme.as_deref(), Some("bonfire"));
    assert_eq!(legacy.zoom_pct(), 110.0);

    for &profile in &StyleProfile::ALL {
        let mut layout = Layout::default();
        layout.style_profile = profile;
        let json = serde_json::to_string(&layout).expect("serialize layout with style_profile");
        let decoded: Layout =
            serde_json::from_str(&json).expect("deserialize layout with style_profile");
        assert_eq!(decoded.style_profile, profile);
    }
}

#[test]
fn style_profile_applies_to_anthos_theme_while_preserving_hushroom_surface_tokens() {
    use kit::StyleProfile;
    use gpui::px;

    for &profile in &StyleProfile::ALL {
        let mut yap_layout = Layout::default();
        yap_layout.theme = Some("yap".to_owned());
        yap_layout.use_anthos_palette = false;
        yap_layout.radius_preset = RadiusChoice::Default;
        yap_layout.style_profile = profile;

        let (pal, anthos_theme, _) = theme::resolve_layout_themes(&yap_layout);
        assert_eq!(anthos_theme.profile, profile);
        assert_eq!(anthos_theme.background, pal.chat);
        // The palette the views get is profile-scaled; the theme keeps the
        // raw tokens and scales them at its own call sites.
        let expected_raised = if profile == StyleProfile::Glass {
            anthos_theme.card.opacity(0.72)
        } else {
            anthos_theme.card
        };
        assert_eq!(pal.raised, expected_raised);
        let expected_line_a =
            (anthos_theme.border.a * profile.border_alpha_scale()).clamp(0.0, 1.0);
        assert!((pal.line.a - expected_line_a).abs() < 1e-4);
        assert_eq!(pal.style_profile, profile);
        assert_eq!(anthos_theme.popover, pal.panel);
        assert_eq!(anthos_theme.sidebar, pal.sidebar);
        assert!(anthos_theme.is_dark);
        assert!((anthos_theme.input.a - 0.16).abs() < 1e-4);

        let expected_border_a =
            (anthos_theme.border.a * profile.border_alpha_scale()).clamp(0.0, 1.0);
        assert!((anthos_theme.effective_border().a - expected_border_a).abs() < 1e-4);

        let scaled_md = f32::from(anthos_theme.control_radius(anthos_theme.radius_md()));
        let expected_md = f32::from(anthos_theme.radius_md()) * profile.radius_scale();
        assert!((scaled_md - expected_md).abs() < 1e-3);

        if profile == StyleProfile::Glass {
            assert!(anthos_theme.card_surface_bg().a < 0.8);
        } else {
            assert_eq!(anthos_theme.card_surface_bg(), anthos_theme.card);
        }

        let mut anthos_layout = Layout::default();
        anthos_layout.use_anthos_palette = true;
        anthos_layout.anthos_base = AnthosBaseChoice::TokyoNight;
        anthos_layout.anthos_dark_mode = Some(true);
        anthos_layout.radius_preset = RadiusChoice::Sharp;
        anthos_layout.style_profile = profile;
        let (_, tn_theme, _) = theme::resolve_layout_themes(&anthos_layout);
        assert_eq!(tn_theme.profile, profile);
        assert_eq!(tn_theme.control_radius(px(8.0)), px(0.0));
    }
}

#[test]
fn wcag_contrast_invariants_hold_across_built_in_and_anthos_themes() {
    use kit::wcag_contrast;

    for bt in theme::BUILT_IN {
        let text_ratio = wcag_contrast(bt.palette.text, bt.palette.chat);
        assert!(
            text_ratio >= 4.5,
            "Built-in theme '{}' text/chat contrast {:.2} below WCAG AA 4.5",
            bt.id,
            text_ratio
        );
        let accent_ink_ratio = wcag_contrast(bt.palette.on_accent, bt.palette.accent);
        assert!(
            accent_ink_ratio >= 3.0,
            "Built-in theme '{}' on_accent/accent contrast {:.2} below WCAG 3.0",
            bt.id,
            accent_ink_ratio
        );
    }

    for &choice in &AnthosBaseChoice::ALL {
        for dark in [true, false] {
            let mut layout = Layout::default();
            layout.use_anthos_palette = true;
            layout.anthos_base = choice;
            layout.anthos_dark_mode = Some(dark);
            let (pal, anthos_theme, name) = theme::resolve_layout_themes(&layout);

            let fg_ratio = wcag_contrast(anthos_theme.foreground, anthos_theme.background);
            assert!(
                fg_ratio >= 4.5,
                "Anthos theme '{}' fg/bg contrast {:.2} below WCAG AA 4.5",
                name,
                fg_ratio
            );
            let primary_ratio =
                wcag_contrast(anthos_theme.primary_foreground, anthos_theme.primary);
            assert!(
                primary_ratio >= 3.0,
                "Anthos theme '{}' primary ink contrast {:.2} below WCAG 3.0",
                name,
                primary_ratio
            );
            assert!((wcag_contrast(pal.text, pal.chat) - fg_ratio).abs() < 1e-3);
        }
    }
}

#[test]
fn video_time_formatting_and_timed_frame_cache_work() {
    use super::views::message_row::format_video_time;

    assert_eq!(format_video_time(0), "0:00");
    assert_eq!(format_video_time(5_400), "0:05");
    assert_eq!(format_video_time(65_000), "1:05");
    assert_eq!(format_video_time(3_723_000), "1:02:03");

    let frames = hushroom_core::frames::Frames::create(4, 2).expect("frames");
    let path = frames.path().expect("frames path");
    let mut writer = hushroom_core::frames::Writer::open(&path).expect("writer");
    frames.unlink();

    let cache = ImageCache::default();
    let (img0, t0) = cache.get_video_file_frame_timed("message-video", &frames);
    assert!(img0.is_none());
    assert_eq!(t0, 0);

    writer.write_timed(2, 1, 12_340, |px| px.fill(255));
    let (img1, t1) = cache.get_video_file_frame_timed("message-video", &frames);
    assert!(img1.is_some());
    assert_eq!(t1, 12_340);

    // Without a newer frame, the cached frame and timestamp persist.
    let (img2, t2) = cache.get_video_file_frame_timed("message-video", &frames);
    assert!(std::sync::Arc::ptr_eq(img1.as_ref().unwrap(), img2.as_ref().unwrap()));
    assert_eq!(t2, 12_340);

    // Manual scrub updates cached time immediately; release resets it.
    cache.set_feed_frame_time("message-video", 30_000);
    let (_, t3) = cache.get_video_file_frame_timed("message-video", &frames);
    assert_eq!(t3, 30_000);

    cache.release_feed_frame("message-video");
    let (img4, t4) = cache.get_video_file_frame_timed("message-video", &frames);
    assert!(img4.is_none());
    assert_eq!(t4, 0);
}






/// The Navy theme as the Cordn site exports it.
const CORDN_NAVY: &str = r##"{
	"format": "cordn-theme",
	"version": 1,
	"name": "Navy (custom)",
	"light": {
		"background": "#eef2f9",
		"foreground": "#24304a",
		"card": "#f7f9fd",
		"card-foreground": "#24304a",
		"popover": "#fbfcfe",
		"popover-foreground": "#24304a",
		"primary": "#1f3f7a",
		"primary-foreground": "#f0f5fd",
		"secondary": "#dfe7f4",
		"secondary-foreground": "#2b3b5c",
		"muted": "#e3eaf5",
		"muted-foreground": "#5a6a88",
		"accent": "#d9e4f6",
		"accent-foreground": "#1f3f7a",
		"destructive": "#b3362f",
		"border": "#d3ddef",
		"input": "#c8d5ea",
		"ring": "#4a71b5",
		"radius": "0.6rem"
	},
	"dark": {
		"background": "#101a2b",
		"foreground": "#c3cede",
		"card": "#16213a",
		"card-foreground": "#c3cede",
		"popover": "#1a2745",
		"popover-foreground": "#c3cede",
		"primary": "#8fb0dd",
		"primary-foreground": "#0e1830",
		"secondary": "#1d2a4a",
		"secondary-foreground": "#cdd9ec",
		"muted": "#1a2440",
		"muted-foreground": "#8598b8",
		"accent": "#22325a",
		"accent-foreground": "#d3def0",
		"destructive": "#e08585",
		"border": "#263456",
		"input": "#2c3c62",
		"ring": "#8fb0dd",
		"radius": "0.6rem"
	}
}"##;

fn palette_hexes(p: &HushroomPalette) -> Vec<(&'static str, String)> {
    HushroomPalette::TOKEN_NAMES
        .iter()
        .map(|name| (*name, theme::hsla_to_hex(p.token(name).expect("known token"))))
        .collect()
}

#[test]
fn cordn_navy_file_imports_as_the_built_in_navy_themes() {
    let navy = cordn_theme::parse(CORDN_NAVY).expect("parse Cordn Navy");
    assert_eq!(navy.name, "Navy (custom)");
    assert!(navy.dark.dark && !navy.light.dark);
    assert_eq!(palette_hexes(&navy.dark), palette_hexes(&theme::NAVY.palette));
    assert_eq!(palette_hexes(&navy.light), palette_hexes(&theme::NAVY_LIGHT.palette));
}

#[test]
fn cordn_theme_export_reads_back_as_the_same_theme() {
    let navy = cordn_theme::parse(CORDN_NAVY).expect("parse Cordn Navy");
    let text = cordn_theme::export(&navy.name, &navy.light, &navy.dark, 9.6);
    let json: serde_json::Value = serde_json::from_str(&text).expect("export is JSON");
    assert_eq!(json["format"], "cordn-theme");
    assert_eq!(json["version"], 1);
    assert_eq!(json["dark"]["background"], "#101a2b");
    assert_eq!(json["light"]["primary"], "#1f3f7a");
    assert_eq!(json["dark"]["radius"], "0.6rem");
    let again = cordn_theme::parse(&text).expect("parse exported theme");
    assert_eq!(palette_hexes(&again.dark), palette_hexes(&navy.dark));
    assert_eq!(palette_hexes(&again.light), palette_hexes(&navy.light));
    assert_eq!(cordn_theme::file_name("Navy (custom)"), "navy-custom.json");
}

#[test]
fn cordn_theme_import_names_what_is_wrong() {
    let not_cordn = CORDN_NAVY.replace("\"cordn-theme\"", "\"vscode-theme\"");
    assert!(cordn_theme::parse(&not_cordn).unwrap_err().contains("vscode-theme"));
    let newer = CORDN_NAVY.replace("\"version\": 1", "\"version\": 2");
    assert!(cordn_theme::parse(&newer).unwrap_err().contains("version 2"));
    let missing = CORDN_NAVY.replacen("\"primary\": \"#1f3f7a\",", "", 1);
    let err = cordn_theme::parse(&missing).unwrap_err();
    assert!(err.starts_with("Light:") && err.contains("\"primary\""), "{err}");
    let bad = CORDN_NAVY.replace("\"#e08585\"", "\"oklch(0.7 0.1 20)\"");
    let err = cordn_theme::parse(&bad).unwrap_err();
    assert!(err.starts_with("Dark:") && err.contains("\"destructive\""), "{err}");
    assert!(cordn_theme::parse("not json").is_err());
}

#[test]
fn custom_themes_keep_every_color_and_their_twin_across_a_save() {
    let custom = CustomTheme {
        id: "custom:1".to_owned(),
        name: "Paired".to_owned(),
        base: "yap",
        palette: theme::TOKYO_NIGHT.palette,
        twin: Some(theme::CATPPUCCIN_LATTE.palette),
    };
    let json = serde_json::to_string(&custom).expect("serialize custom theme");
    let decoded: CustomTheme = serde_json::from_str(&json).expect("deserialize custom theme");
    assert_eq!(palette_hexes(&decoded.palette), palette_hexes(&custom.palette));
    let twin = decoded.twin.expect("twin kept");
    assert!(!twin.dark);
    assert_eq!(palette_hexes(&twin), palette_hexes(&theme::CATPPUCCIN_LATTE.palette));

    let single = CustomTheme { twin: None, ..custom };
    let json = serde_json::to_string(&single).expect("serialize custom theme");
    assert!(!json.contains("twin"), "{json}");
    let decoded: CustomTheme = serde_json::from_str(&json).expect("deserialize custom theme");
    assert!(decoded.twin.is_none());
}

#[test]
fn custom_themes_saved_with_six_colors_still_load() {
    let old = r##"{"id":"custom:3","name":"Old","base":"yap","dark":true,
        "colours":{"rail":"#121214","sidebar":"#121214","chat":"#1a1a1e",
        "text":"#efeff1","accent":"#5865f2","danger":"#d22d39"}}"##;
    let decoded: CustomTheme = serde_json::from_str(old).expect("deserialize old custom theme");
    let p = decoded.palette;
    assert_eq!(theme::hsla_to_hex(p.accent), "#5865f2");
    assert_eq!(p.accent_hover, p.accent);
    assert_eq!(p.panel, p.sidebar);
    assert_eq!(p.stage, p.chat);
    assert_eq!(p.danger_hover, p.danger);
    assert_eq!(p.raised, theme::YAP.palette.raised);
    assert!(decoded.twin.is_none());
}

/// What a chat bubble of `variant` is filled with, laid over the chat
/// background, as the kit's `Bubble` paints it.
fn bubble_surface(variant: kit::ui::BubbleVariant, t: &kit::core::Theme) -> gpui::Hsla {
    use kit::ui::BubbleVariant;
    let fill = match variant {
        BubbleVariant::Default => t.primary,
        BubbleVariant::Secondary => t.secondary,
        BubbleVariant::Muted => t.muted,
        BubbleVariant::Tinted => t.primary.opacity(0.13),
        BubbleVariant::Outline => t.card,
        other => panic!("no surface worked out for {other:?}"),
    };
    let top: gpui::Rgba = fill.into();
    let under: gpui::Rgba = t.background.into();
    let mix = |a: f32, b: f32| a * top.a + b * (1.0 - top.a);
    gpui::Rgba {
        r: mix(top.r, under.r),
        g: mix(top.g, under.g),
        b: mix(top.b, under.b),
        a: 1.0,
    }
    .into()
}

#[test]
fn chat_bubble_text_is_readable_in_every_theme() {
    use kit::wcag_contrast;

    let mut layouts = Vec::new();
    for bt in theme::BUILT_IN {
        let mut layout = Layout::default();
        layout.theme = Some(bt.id.to_owned());
        layouts.push(layout);
    }
    for &choice in &AnthosBaseChoice::ALL {
        for dark in [true, false] {
            let mut layout = Layout::default();
            layout.use_anthos_palette = true;
            layout.anthos_base = choice;
            layout.anthos_dark_mode = Some(dark);
            layouts.push(layout);
        }
    }
    for layout in layouts {
        let (_, t, name) = theme::resolve_layout_themes(&layout);
        for own in [true, false] {
            let surface = bubble_surface(super::views::message_row::bubble_variant(own), &t);
            let ratio = wcag_contrast(t.foreground, surface);
            assert!(
                ratio >= 4.5,
                "{name}: text in {} bubble has contrast {ratio:.2}, below WCAG AA 4.5",
                if own { "your own" } else { "someone else's" },
            );
        }
    }
}

#[test]
fn a_zoomed_copy_is_made_ready_to_draw_as_it_is_decoded() {
    // The viewer's larger copy is one image, made off the window's thread:
    // no RGBA copy is kept beside it and the image cache never holds it.
    hushroom_core::chat::set_shown_pixels(make_shown_pixels);
    let mut png = Vec::new();
    RgbaImage::from_pixel(4, 2, image::Rgba([10, 20, 30, 255]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    let picture = hushroom_core::chat::decode_shown_picture(&png, 4096).unwrap();
    let image = shown_image(&picture).expect("made as the UI's own image");
    assert_eq!(image.as_bytes(0).unwrap(), &[30, 20, 10, 255].repeat(8)[..]);
    assert!(
        std::ptr::eq(image.as_bytes(0).unwrap(), &*picture.rgba),
        "the picture's pixels are the image's, not a copy"
    );
    assert!(shown_image(&decode_picture(&png, 4, 2).unwrap()).is_none());

    // Let go, it waits for the next frame to leave the GPU atlas.
    let cache = ImageCache::default();
    cache.retire(image);
    assert_eq!(cache.pending_drop_count(), 1);
}

#[test]
fn the_hushroom_themes_pair_and_read_at_wcag_aa() {
    use super::hushroom_theme::{HUSHROOM, HUSHROOM_LIGHT, twin};
    use kit::wcag_contrast;

    assert!(HUSHROOM.palette.dark);
    assert!(!HUSHROOM_LIGHT.palette.dark);
    assert_eq!(twin(HUSHROOM.id), Some(HUSHROOM_LIGHT.id));
    assert_eq!(twin(HUSHROOM_LIGHT.id), Some(HUSHROOM.id));
    assert_eq!(twin("yap"), None);
    for bt in [HUSHROOM, HUSHROOM_LIGHT] {
        assert!(theme::BUILT_IN.iter().any(|t| t.id == bt.id));
        let p = bt.palette;
        // Every color that is drawn as text, on every surface text sits on.
        let surfaces = [
            ("rail", p.rail),
            ("sidebar", p.sidebar),
            ("panel", p.panel),
            ("chat", p.chat),
            ("raised", p.raised),
            ("field", p.field),
            ("sunken", p.sunken),
            ("hover", p.hover),
            ("active", p.active),
            ("button_default", p.button_default),
        ];
        let texts = [
            ("text", p.text),
            ("secondary", p.secondary),
            ("muted", p.muted),
            ("accent", p.accent),
            ("link", p.link),
            ("live", p.live),
            ("loud", p.loud),
            ("danger", p.danger),
        ];
        for (fg_name, fg) in texts {
            for (bg_name, bg) in surfaces {
                let ratio = wcag_contrast(fg, bg);
                assert!(
                    ratio >= 4.5,
                    "{}: {fg_name} on {bg_name} is {ratio:.2}, under 4.5",
                    bt.id
                );
            }
        }
        // Text on the filled colors.
        for (name, fg, bg) in [
            ("on_accent on accent", p.on_accent, p.accent),
            ("on_accent on accent_hover", p.on_accent, p.accent_hover),
            ("on_danger on danger", p.on_danger, p.danger),
            ("on_danger on danger_hover", p.on_danger, p.danger_hover),
            ("text on button_default_hover", p.text, p.button_default_hover),
        ] {
            let ratio = wcag_contrast(fg, bg);
            assert!(ratio >= 4.5, "{}: {name} is {ratio:.2}, under 4.5", bt.id);
        }
        // Faint, for hints and timestamps, is held to 3:1, under the 4.5
        // of body text, as Yap's is.
        for (bg_name, bg) in surfaces {
            let ratio = wcag_contrast(p.faint, bg);
            assert!(ratio >= 3.0, "{}: faint on {bg_name} is {ratio:.2}", bt.id);
        }
    }
}

/// A welcome naming a group id the rooms list already carries collides as
/// the same group; naming only a room's name collides by name; the fallback
/// names of unread groups and direct messages collide with nothing.
#[test]
fn welcome_collisions_match_rooms_by_id_then_name() {
    use std::sync::Arc;
    use WelcomeCollision::*;

    let gid = "cccccccccccccccc";
    let cordn_room = Arc::new(test_room(&cordn_chat::room_id(gid), "spore-general", false, 5));
    let plain_room = Arc::new(test_room("friday", "Friday crew", true, 3));
    let fallback_room = Arc::new(test_room("dmx", "Direct Message", true, 2));
    let rooms = vec![cordn_room, plain_room, fallback_room];

    // The same group id is the one arrangement this client cannot carry,
    // and it wins over a matching name.
    assert_eq!(
        welcome_collision(Some(gid), "spore-general", &rooms),
        Some(SameGroup)
    );
    // …even when the hex arrives in another case.
    assert_eq!(
        welcome_collision(Some(&gid.to_uppercase()), "anything", &rooms),
        Some(SameGroup)
    );
    // A room without the cordn prefix does not match a group id.
    assert_eq!(welcome_collision(Some("friday"), "anything", &rooms), None);
    // A name the list already has warns, case and whitespace aside.
    assert_eq!(welcome_collision(None, "Friday crew", &rooms), Some(SameName));
    assert_eq!(welcome_collision(None, "  friday CREW ", &rooms), Some(SameName));
    // A name the list does not have is no collision.
    assert_eq!(welcome_collision(None, "weekend plans", &rooms), None);
    // The fallback names match nothing, or every unread invite would warn.
    for generic in [
        "",
        "Encrypted Group",
        "direct message",
        "Unnamed Group",
        "group invitation",
    ] {
        assert_eq!(welcome_collision(None, generic, &rooms), None, "{generic:?}");
    }
}

#[test]
fn inbox_row_model_orders_only_activatable_rows() {
    use std::sync::Arc;
    use super::store::{InboxRow, inbox_row_model};

    let mut unread = test_room("r1", "one", false, 4);
    unread.unread = 3;
    let mut mentioned = test_room("r2", "two", false, 4);
    mentioned.mentions = 1;
    let mut both = test_room("r3", "three", false, 4);
    both.unread = 2;
    both.mentions = 2;
    let quiet = test_room("r4", "four", false, 4);
    let rooms = vec![
        Arc::new(unread),
        Arc::new(mentioned),
        Arc::new(both),
        Arc::new(quiet),
    ];

    let rows = inbox_row_model(InboxTab::Unreads, &rooms, &[], &[], &[], 0);
    assert_eq!(
        rows,
        vec![
            InboxRow::OpenRoom("r1".to_owned()),
            InboxRow::OpenRoom("r3".to_owned()),
        ]
    );
    let rows = inbox_row_model(InboxTab::Mentions, &rooms, &[], &[], &[], 0);
    assert_eq!(
        rows,
        vec![
            InboxRow::OpenRoom("r2".to_owned()),
            InboxRow::OpenRoom("r3".to_owned()),
        ]
    );

    let welcomes = vec![
        CordnWelcome {
            kp_ref: "kp-a".to_owned(),
            ..Default::default()
        },
        CordnWelcome {
            kp_ref: "kp-b".to_owned(),
            ..Default::default()
        },
    ];
    let join_requests = vec![CordnJoinRequest {
        gid: "gid-1".to_owned(),
        requester_pk: "pk-1".to_owned(),
        ..Default::default()
    }];
    let sent = vec![("coord-1".to_owned(), "gid-9".to_owned())];

    let rows = inbox_row_model(InboxTab::Invites, &[], &welcomes, &join_requests, &sent, 1);
    assert_eq!(
        rows,
        vec![
            InboxRow::AcceptWelcome("kp-a".to_owned()),
            InboxRow::AcceptWelcome("kp-b".to_owned()),
            InboxRow::ApproveJoin("gid-1".to_owned(), "pk-1".to_owned()),
            InboxRow::StopWaiting("coord-1".to_owned(), "gid-9".to_owned()),
        ]
    );

    let rows = inbox_row_model(InboxTab::Invites, &[], &welcomes, &join_requests, &sent, 2);
    assert_eq!(
        rows,
        vec![
            InboxRow::DismissAnswered,
            InboxRow::AcceptWelcome("kp-a".to_owned()),
            InboxRow::AcceptWelcome("kp-b".to_owned()),
            InboxRow::ApproveJoin("gid-1".to_owned(), "pk-1".to_owned()),
            InboxRow::StopWaiting("coord-1".to_owned(), "gid-9".to_owned()),
        ]
    );

    assert!(inbox_row_model(InboxTab::Invites, &[], &[], &[], &[], 0).is_empty());
}
