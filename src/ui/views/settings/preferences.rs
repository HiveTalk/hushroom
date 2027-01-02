//! Settings preference panes: Messages & Media, Notifications, Sounds,
//! Keybinds, Advanced, and About.

use gpui::{App, Context, Entity, FontWeight, SharedString, div, prelude::*, px, rems};
use hushroom_core::{
    application::Action,
    sounds::{Sound, SoundSet},
};
use kit::icons::Lucide;
use kit::ui::{
    Alert, Badge, BadgeVariant, Button, ButtonSize, ButtonVariant, Card, CardDensity, Progress,
    Select, Slider,
};

use crate::{
    autostart, build_info, keybinds,
    ui::{
        browser,
        layout_prefs::{EnterKey, NotificationPrivacy},
        store::HushroomStore,
        theme::HushroomPalette,
        updates::UpdateStatus,
        views::{
            common::{SegmentedTab, copy_with_toast, render_avatar, segmented_tabs},
            settings::{NOT_ON_THIS_SYSTEM, toggle_row, unavailable_row},
        },
    },
};

pub fn render_messages(store: &Entity<HushroomStore>, cx: &App) -> gpui::AnyElement {
    let p = cx.global::<HushroomPalette>().clone();
    let s = store.read(cx);

    let strip_tracking = s.layout.strip_tracking.unwrap_or(true);
    let media = s.layout.media_privacy();
    let st = store.clone();
    let st_media = store.clone();
    let st_avatars = store.clone();

    Card::new()
        .density(CardDensity::Compact)
        .title("Messages, Privacy & Media")
        .child(toggle_row(
            "msg-strip-trk",
            "Strip Tracking Parameters from Links",
            "Remove utm_* / ref tracking tokens before sending URLs.",
            strip_tracking,
            &p,
            move |checked, _, cx| {
                st.update(cx, |st, cx| {
                    st.layout.strip_tracking = Some(checked);
                    st.dispatch(Action::StripTracking(checked), cx);
                    st.schedule_save_layout(cx);
                });
            },
        ))
        .child(toggle_row(
            "msg-auto-load",
            "Auto-load media",
            "Off shows a Load media button on each picture instead of fetching it, so its server doesn't learn your IP address. Custom emoji in messages show as their :shortcode:.",
            media.auto_load,
            &p,
            move |checked, _, cx| {
                st_media.update(cx, |st, cx| {
                    st.layout.media_auto_load = Some(checked);
                    set_media_privacy(st, cx);
                });
            },
        ))
        .child(toggle_row(
            "msg-load-avatars",
            "Load avatars and banners",
            "Off shows initials in place of profile pictures, group pictures and banners.",
            media.avatars,
            &p,
            move |checked, _, cx| {
                st_avatars.update(cx, |st, cx| {
                    st.layout.load_avatars = Some(checked);
                    if !checked {
                        // The copy of the account's picture the sign-in
                        // screen shows goes too.
                        hushroom_core::chat::forget_kept_picture(&st.root);
                    }
                    set_media_privacy(st, cx);
                });
            },
        ))
        .into_any_element()
}

/// Puts the media switches as the layout now says into effect, and saves
/// them. The next sign-in starts with them too.
fn set_media_privacy(st: &mut HushroomStore, cx: &mut Context<HushroomStore>) {
    let media = st.layout.media_privacy();
    hushroom_core::chat::set_starting_media_privacy(media);
    // Avatars turned back on are asked for again as they show.
    st.images.forget_requested_pictures();
    st.dispatch(Action::MediaPrivacy(media), cx);
    st.schedule_save_layout(cx);
    cx.notify();
}

/// Whether this system has desktop notifications: `notify` is written for
/// Linux, Windows and macOS.
const DESKTOP_ALERTS: bool = cfg!(any(
    target_os = "linux",
    windows,
    target_os = "macos",
    target_os = "android"
));

/// Whether this system has a tray: Linux and Windows do, as `tray` is
/// written for them alone.
const TRAY_ICON: bool = cfg!(any(target_os = "linux", windows));

/// What the timeline shows and what Enter does, as cordn.net's Chat
/// settings have them.
pub fn render_chat(store: &Entity<HushroomStore>, cx: &App) -> gpui::AnyElement {
    let p = cx.global::<HushroomPalette>().clone();
    let layout = &store.read(cx).layout;
    let collapse_long = layout.collapse_long_messages.unwrap_or(true);
    let embedded_notes = layout.embedded_notes.unwrap_or(true);
    let enter_key = layout.enter_key;

    let st_collapse = store.clone();
    let st_embeds = store.clone();
    let st_enter = store.clone();

    let mut enter_sel = Select::new("chat-enter-key", "Enter key")
        .selected(EnterKey::ALL.iter().position(|&mode| mode == enter_key));
    for (ix, mode) in EnterKey::ALL.iter().enumerate() {
        enter_sel = enter_sel.option(
            ix.to_string(),
            match mode {
                EnterKey::Auto => "Automatic (recommended)",
                EnterKey::Send => "Enter always sends",
                EnterKey::Newline => "Enter inserts a new line",
            },
        );
    }
    enter_sel = enter_sel.on_select(move |idx, _, cx| {
        if let Some(&mode) = EnterKey::ALL.get(idx) {
            st_enter.update(cx, |st, cx| {
                st.layout.enter_key = mode;
                st.schedule_save_layout(cx);
                cx.notify();
            });
        }
    });
    let send_with = if cfg!(target_os = "macos") {
        "⌘+Enter"
    } else {
        "Ctrl+Enter"
    };
    let enter_note = match enter_key {
        EnterKey::Auto if enter_key.sends(false, false) => {
            "Enter sends with a keyboard and inserts a new line on a touch screen. On this device, Enter sends the message; Shift+Enter inserts a new line.".to_owned()
        }
        EnterKey::Auto => format!(
            "Enter sends with a keyboard and inserts a new line on a touch screen. On this device, Enter inserts a new line; send with {send_with} or the send button."
        ),
        EnterKey::Send => "Shift+Enter inserts a new line, everywhere.".to_owned(),
        EnterKey::Newline => format!("Send with {send_with} or the send button."),
    };

    Card::new()
        .density(CardDensity::Compact)
        .title("Chat")
        .child(
            div()
                .w_full()
                .min_w_0()
                .py_1p5()
                .flex()
                .flex_col()
                .gap_1p5()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text)
                        .child("Enter key"),
                )
                .child(enter_sel)
                .child(div().text_xs().text_color(p.muted).child(enter_note)),
        )
        .child(toggle_row(
            "chat-collapse-long",
            "Collapse long messages",
            "Cut very long messages short behind a Show more button, keeping the timeline compact.",
            collapse_long,
            &p,
            move |checked, _, cx| {
                st_collapse.update(cx, |st, cx| {
                    st.layout.collapse_long_messages = Some(checked);
                    remeasure_timeline(st, cx);
                });
            },
        ))
        .child(toggle_row(
            "chat-embedded-notes",
            "Render embedded nostr notes",
            "Nostr links to notes and articles (nevent, naddr, note) show as cards, loading the note from relays. Turn off to keep them as links, with nothing loaded.",
            embedded_notes,
            &p,
            move |checked, _, cx| {
                st_embeds.update(cx, |st, cx| {
                    st.layout.embedded_notes = Some(checked);
                    hushroom_core::chat::set_starting_embedded_notes(checked);
                    st.dispatch(Action::EmbeddedNotes(checked), cx);
                    remeasure_timeline(st, cx);
                });
            },
        ))
        .into_any_element()
}

/// Saves a switch that changes how tall messages are, and has every row
/// of the timeline measured again as it next shows.
fn remeasure_timeline(st: &mut HushroomStore, cx: &mut gpui::Context<HushroomStore>) {
    st.timeline_list.remeasure();
    st.schedule_save_layout(cx);
    cx.notify();
}

pub fn render_notifications(store: &Entity<HushroomStore>, cx: &App) -> gpui::AnyElement {
    let p = cx.global::<HushroomPalette>().clone();
    let s = store.read(cx);

    let notifs = s.layout.notifications.unwrap_or(true);
    let notif_text = s.layout.notification_text.unwrap_or(true);
    let privacy = s.layout.effective_notification_privacy();
    let reminders = s.layout.event_reminders.unwrap_or(true);
    let close_tray = s.layout.close_to_tray.unwrap_or(false);

    let st1 = store.clone();
    let st2 = store.clone();
    let st3 = store.clone();
    let st4 = store.clone();
    let st_priv = store.clone();

    let privacy_tabs = segmented_tabs(
        "notif-privacy-tabs",
        vec![
            SegmentedTab::new(
                "priv-full",
                "Full text",
                privacy == NotificationPrivacy::FullText,
            ),
            SegmentedTab::new(
                "priv-sender",
                "Sender only",
                privacy == NotificationPrivacy::SenderOnly,
            ),
            SegmentedTab::new(
                "priv-nothing",
                "Nothing",
                privacy == NotificationPrivacy::Nothing,
            ),
        ],
        &p,
        move |idx, _, cx| {
            let mode = match idx {
                0 => NotificationPrivacy::FullText,
                1 => NotificationPrivacy::SenderOnly,
                _ => NotificationPrivacy::Nothing,
            };
            st_priv.update(cx, |st, cx| {
                st.layout.notification_privacy = Some(mode);
                match mode {
                    NotificationPrivacy::FullText => {
                        st.layout.notifications = Some(true);
                        st.layout.notification_text = Some(true);
                    }
                    NotificationPrivacy::SenderOnly => {
                        st.layout.notifications = Some(true);
                        st.layout.notification_text = Some(false);
                    }
                    NotificationPrivacy::Nothing => {
                        st.layout.notifications = Some(false);
                    }
                }
                st.schedule_save_layout(cx);
                cx.notify();
            });
        },
    );

    const ALERTS: (&str, &str) = if cfg!(target_os = "android") {
        (
            "Enable Notifications",
            "Show Android alerts when new messages or calls arrive.",
        )
    } else {
        (
            "Enable Desktop Notifications",
            "Show native OS toast alerts when new messages or calls arrive.",
        )
    };
    const TEXT: (&str, &str) = if cfg!(target_os = "android") {
        (
            "Show Message Text Preview",
            "Include message excerpts in notification banners.",
        )
    } else {
        (
            "Show Message Text Preview",
            "Include message excerpts in desktop notification banners.",
        )
    };
    const REMINDERS: (&str, &str) = (
        "Event Reminders",
        "Remind ten minutes before a calendar event starts that you posted or answered Going or Maybe to.",
    );
    const TRAY: (&str, &str) = (
        "Minimize to System Tray on Close",
        "Keep Cordn relays connected in the background when closing the window.",
    );

    let card = Card::new()
        .density(CardDensity::Compact)
        .title(if cfg!(target_os = "android") {
            "Notifications"
        } else {
            "Desktop Notifications & Tray"
        });
    let card = if DESKTOP_ALERTS {
        card.child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_1p5()
                .px_3()
                .py_2()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .child("Notification Privacy"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.muted)
                                .child("Choose whether banners show full message excerpts, sender names only, or no alert."),
                        ),
                )
                .child(privacy_tabs),
        )
        .child(toggle_row(
            "notif-en",
            ALERTS.0,
            ALERTS.1,
            notifs,
            &p,
            move |checked, _, cx| {
                st1.update(cx, |st, cx| {
                    st.layout.notifications = Some(checked);
                    st.schedule_save_layout(cx);
                    cx.notify();
                });
            },
        ))
        .child(toggle_row(
            "notif-txt",
            TEXT.0,
            TEXT.1,
            notif_text,
            &p,
            move |checked, _, cx| {
                st2.update(cx, |st, cx| {
                    st.layout.notification_text = Some(checked);
                    st.schedule_save_layout(cx);
                    cx.notify();
                });
            },
        ))
        .child(toggle_row(
            "notif-reminders",
            REMINDERS.0,
            REMINDERS.1,
            reminders,
            &p,
            move |checked, _, cx| {
                st3.update(cx, |st, cx| {
                    st.layout.event_reminders = Some(checked);
                    st.schedule_save_layout(cx);
                    cx.notify();
                });
            },
        ))
    } else {
        card.child(unavailable_row(
            "notif-en",
            ALERTS.0,
            ALERTS.1,
            NOT_ON_THIS_SYSTEM,
            &p,
        ))
        .child(unavailable_row(
            "notif-txt",
            TEXT.0,
            TEXT.1,
            NOT_ON_THIS_SYSTEM,
            &p,
        ))
        .child(unavailable_row(
            "notif-reminders",
            REMINDERS.0,
            REMINDERS.1,
            NOT_ON_THIS_SYSTEM,
            &p,
        ))
    };
    let card = if cfg!(target_os = "android") {
        let _ = (TRAY, close_tray, st4);
        card
    } else if TRAY_ICON {
        card.child(toggle_row(
            "notif-tray",
            TRAY.0,
            TRAY.1,
            close_tray,
            &p,
            move |checked, _, cx| {
                st4.update(cx, |st, cx| {
                    st.layout.close_to_tray = Some(checked);
                    st.schedule_save_layout(cx);
                    cx.notify();
                });
            },
        ))
    } else {
        card.child(unavailable_row(
            "notif-tray",
            TRAY.0,
            TRAY.1,
            NOT_ON_THIS_SYSTEM,
            &p,
        ))
    };
    card.into_any_element()
}

pub fn render_sounds(store: &Entity<HushroomStore>, cx: &App) -> gpui::AnyElement {
    let p = cx.global::<HushroomPalette>().clone();
    let s = store.read(cx);

    let set_idx = SoundSet::ALL
        .iter()
        .position(|ss| *ss == s.layout.sound_set)
        .unwrap_or(0);
    let sound_vol = f32::from(s.layout.sound_vol());
    let per_each = s.layout.each_sound.clone();

    let st_set = store.clone();
    let st_vol = store.clone();

    let mut set_sel = Select::new("snd-set-sel", "Instrument").selected(Some(set_idx));
    for (ix, ss) in SoundSet::ALL.iter().enumerate() {
        let lbl = match ss {
            SoundSet::NewKalimba => "Kalimba (Default)",
            SoundSet::Felt => "Felt Piano",
            SoundSet::Marimba => "Soft Marimba",
            SoundSet::Rhodes => "Rhodes Electric",
            SoundSet::Glow => "Glow Shimmer",
            SoundSet::Flute => "Wooden Flute",
        };
        set_sel = set_sel.option(ix.to_string(), lbl);
    }
    set_sel = set_sel.on_select(move |idx, _, cx| {
        if let Some(&ss) = SoundSet::ALL.get(idx) {
            st_set.update(cx, |st, cx| {
                st.layout.sound_set = ss;
                st.schedule_save_layout(cx);
                st.play_sound(Sound::Join);
                cx.notify();
            });
        }
    });

    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_4()
        .child(
            Card::new()
                .density(CardDensity::Compact)
                .title("Sound Pack & Master Volume")
                .child(set_sel)
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .pt_2()
                        .child(
                            div()
                                .flex()
                                .justify_between()
                                .text_xs()
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(p.secondary)
                                        .child("Master Notification Sound Volume"),
                                )
                                .child(div().text_color(p.muted).child(format!("{sound_vol:.0}%"))),
                        )
                        .child(
                            Slider::new("snd-master-vol", sound_vol)
                                .min(0.0)
                                .max(200.0)
                                .step(1.0)
                                .on_change(move |val, _, cx| {
                                    st_vol.update(cx, |st, cx| {
                                        st.layout.sound_volume = Some(val.round() as u8);
                                        st.schedule_save_layout(cx);
                                        cx.notify();
                                    });
                                }),
                        ),
                ),
        )
        .child(
            Card::new()
                .density(CardDensity::Compact)
                .title("Individual Sound Cues")
                .child(div().w_full().min_w_0().flex().flex_col().gap_1().children(
                    Sound::ALL.iter().enumerate().map(|(ix, &snd)| {
                        let st_play = store.clone();
                        let label = format!("{snd:?}");
                        let per = per_each.get(&snd).copied().unwrap_or(100);
                        div()
                            .w_full()
                            .py_1p5()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.text)
                                    .child(label),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(p.muted)
                                            .child(format!("{per}%")),
                                    )
                                    .child(
                                        Button::new(
                                            SharedString::from(format!("snd-play-{ix}")),
                                            "Test",
                                        )
                                        .size(ButtonSize::Xs)
                                        .variant(ButtonVariant::Secondary)
                                        .icon(Lucide::Volume2)
                                        .on_click(
                                            move |_, _, cx| {
                                                st_play.read(cx).play_sound(snd);
                                            },
                                        ),
                                    ),
                            )
                    }),
                )),
        )
        .into_any_element()
}

pub fn render_keybinds(store: &Entity<HushroomStore>, cx: &App) -> gpui::AnyElement {
    let p = cx.global::<HushroomPalette>().clone();
    let s = store.read(cx);

    let status = s.keybind_status.clone();
    let bindings = s.layout.keybinds.clone();
    let rec_id = s.recording_keybind_id;
    let st_add = store.clone();

    let rows: Vec<gpui::AnyElement> = bindings
        .into_iter()
        .enumerate()
        .map(|(ix, b)| {
            let bid = b.id;
            let is_rec = rec_id == Some(bid);
            let act_idx = keybinds::Action::OFFERED
                .iter()
                .position(|a| *a == b.action)
                .unwrap_or(0);
            let key_label = if is_rec {
                "Press shortcut keys...".to_owned()
            } else {
                b.keys
                    .as_ref()
                    .map(|k| k.name())
                    .unwrap_or_else(|| "Unset".to_owned())
            };

            let st_act = store.clone();
            let st_rec = store.clone();
            let st_del = store.clone();

            let mut sel = Select::new(SharedString::from(format!("kb-act-{ix}")), "Action")
                .selected(Some(act_idx));
            for (aix, &act) in keybinds::Action::OFFERED.iter().enumerate() {
                sel = sel.option(aix.to_string(), act.label());
            }
            sel = sel.on_select(move |idx, _, cx| {
                if let Some(&act) = keybinds::Action::OFFERED.get(idx) {
                    st_act.update(cx, |st, cx| {
                        if let Some(item) = st.layout.keybinds.iter_mut().find(|x| x.id == bid) {
                            item.action = act;
                        }
                        st.restart_keybinds_watcher();
                        st.schedule_save_layout(cx);
                        cx.notify();
                    });
                }
            });

            div()
                .w_full()
                .p_2p5()
                .rounded(p.scaled_radius(rems(0.5)))
                .bg(p.sunken)
                .border_1()
                .border_color(p.line)
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(div().flex_1().min_w_0().child(sel))
                        .child(
                            Button::new(SharedString::from(format!("kb-rec-{ix}")), key_label)
                                .size(ButtonSize::Sm)
                                .variant(if is_rec {
                                    ButtonVariant::Default
                                } else {
                                    ButtonVariant::Secondary
                                })
                                .icon(Lucide::Keyboard)
                                .on_click(move |_, _, cx| {
                                    st_rec.update(cx, |st, cx| {
                                        st.recording_ptt = false;
                                        st.recording_in_app_key = None;
                                        st.recording_keybind_id =
                                            if is_rec { None } else { Some(bid) };
                                        st.key_recorder = Default::default();
                                        cx.notify();
                                    });
                                }),
                        )
                        .child(
                            Button::new(SharedString::from(format!("kb-del-{ix}")), "")
                                .size(ButtonSize::Sm)
                                .variant(ButtonVariant::Destructive)
                                .icon(Lucide::Trash2)
                                .on_click(move |_, _, cx| {
                                    st_del.update(cx, |st, cx| {
                                        st.layout.keybinds.retain(|x| x.id != bid);
                                        st.restart_keybinds_watcher();
                                        st.schedule_save_layout(cx);
                                        cx.notify();
                                    });
                                }),
                        ),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(p.muted)
                        .child(b.action.description()),
                )
                .into_any_element()
        })
        .collect();

    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_4()
        .child(
            Card::new()
                .density(CardDensity::Compact)
                .title("Keybinds")
                .description(status.page_note())
                .header_action(
                    Button::new("kb-add-btn", "Add Keybind")
                        .size(ButtonSize::Xs)
                        .icon(Lucide::Plus)
                        .on_click(move |_, _, cx| {
                            st_add.update(cx, |st, cx| {
                                let next_id =
                                    st.layout.keybinds.iter().map(|b| b.id).max().unwrap_or(0) + 1;
                                st.layout.keybinds.push(keybinds::Binding {
                                    id: next_id,
                                    action: keybinds::Action::Unassigned,
                                    keys: None,
                                });
                                st.schedule_save_layout(cx);
                                cx.notify();
                            });
                        }),
                )
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .children(rows),
                ),
        )
        .child(render_in_app_keybinds(store, cx))
        .into_any_element()
}

/// The keyboard shortcuts card: every in-app binding with the key it fires
/// on, a record button rebinding it live, and a reset once it differs from
/// the default. Unlike the keybinds above, these are gpui keystrokes inside
/// Hushroom's window, not scan codes heard system-wide.
fn render_in_app_keybinds(store: &Entity<HushroomStore>, cx: &App) -> gpui::AnyElement {
    use crate::ui::in_app_keys;
    let p = cx.global::<HushroomPalette>().clone();
    let s = store.read(cx);
    let overrides = s.layout.in_app_keybinds.clone();
    let recording = s.recording_in_app_key;

    let rows: Vec<gpui::AnyElement> = in_app_keys::DEFS
        .iter()
        .map(|def| {
            let id = def.id;
            let keys = in_app_keys::resolved_keys(&overrides, id);
            let is_rec = recording == Some(id);
            let overridden = overrides.contains_key(id);
            let key_label = if is_rec {
                "Press keys...".to_owned()
            } else {
                in_app_keys::display(&keys)
            };
            let st_rec = store.clone();
            let st_reset = store.clone();
            let mut row = div()
                .w_full()
                .p_2p5()
                .rounded(p.scaled_radius(rems(0.5)))
                .bg(p.sunken)
                .border_1()
                .border_color(p.line)
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(div().text_size(px(12.5)).child(def.label))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(p.muted)
                                .child(def.blurb),
                        ),
                )
                .child(
                    Button::new(SharedString::from(format!("iak-rec-{id}")), key_label)
                        .size(ButtonSize::Sm)
                        .variant(if is_rec {
                            ButtonVariant::Default
                        } else {
                            ButtonVariant::Secondary
                        })
                        .icon(Lucide::Keyboard)
                        .on_click(move |_, _, cx| {
                            st_rec.update(cx, |st, cx| {
                                st.recording_ptt = false;
                                st.recording_keybind_id = None;
                                st.recording_in_app_key = if is_rec { None } else { Some(id) };
                                cx.notify();
                            });
                        }),
                );
            if overridden {
                row = row.child(
                    Button::new(SharedString::from(format!("iak-reset-{id}")), "Reset")
                        .size(ButtonSize::Sm)
                        .variant(ButtonVariant::Ghost)
                        .on_click(move |_, _, cx| {
                            st_reset.update(cx, |st, cx| {
                                st.recording_in_app_key = None;
                                st.set_in_app_keybind(id, None, cx);
                            });
                        }),
                );
            }
            row.into_any_element()
        })
        .collect();

    Card::new()
        .density(CardDensity::Compact)
        .title("Keyboard shortcuts")
        .description("Keys inside Hushroom's window. Click one and press the keys to rebind it; Escape cancels, Backspace unbinds it. A key already taken in the same place is refused.")
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_2()
                .children(rows),
        )
        .into_any_element()
}

pub fn render_advanced(store: &Entity<HushroomStore>, cx: &App) -> gpui::AnyElement {
    let p = cx.global::<HushroomPalette>().clone();
    let s = store.read(cx);

    let sys_bar = s.layout.system_title_bar.unwrap_or(false);
    let multi_win = s.layout.multiple_windows;
    let root_path = s.root.clone();
    // Where the key that opens the saved account is kept, once there is one.
    let key_storage_line = s.key_storage_line;
    let auto_supported = autostart::SUPPORTED;
    let auto_on = autostart::enabled();

    let st3 = store.clone();
    let st4 = store.clone();
    let st5 = store.clone();
    let st_clear = store.clone();

    let is_android = cfg!(target_os = "android");

    Card::new()
        .density(CardDensity::Compact)
        .title("System & Advanced")
        .when(!is_android, |c| {
            c.child(toggle_row(
                "adv-sys-bar",
                "Use Native OS Title Bar",
                "Use the OS window frame and title bar; Hushroom's own bar stays under it with its controls (takes effect next launch).",
                sys_bar,
                &p,
                move |checked, _, cx| {
                    st3.update(cx, |st, cx| {
                        st.layout.system_title_bar = Some(checked);
                        st.schedule_save_layout(cx);
                        cx.notify();
                    });
                },
            ))
            .child(toggle_row(
                "adv-multi-win",
                "Allow Multiple Windows",
                "Permit launching additional Hushroom windows instead of focusing the running instance.",
                multi_win,
                &p,
                move |checked, _, cx| {
                    st4.update(cx, |st, cx| {
                        st.layout.multiple_windows = checked;
                        st.schedule_save_layout(cx);
                        cx.notify();
                    });
                },
            ))
        })
        .when(!is_android && auto_supported, |c| {
            c.child(toggle_row(
                "adv-autostart",
                "Start Hushroom on Login",
                "Launch Hushroom automatically when signing into your OS.",
                auto_on,
                &p,
                move |checked, _, cx| {
                    let _ = autostart::set(checked);
                    st5.update(cx, |_, cx| cx.notify());
                },
            ))
        })
        .footer(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .gap_2()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .text_xs()
                        .text_color(p.muted)
                        .child(
                            div()
                                .truncate()
                                .child(format!("Data folder: {}", root_path.display())),
                        )
                        .when_some(key_storage_line, |d, line| {
                            d.child(div().truncate().child(line))
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .gap_2()
                        .child(
                            // Pictures and files kept from chats, up to 500 MB;
                            // they download again when shown.
                            Button::new("adv-clear-media", "Clear Media Cache")
                                .size(ButtonSize::Xs)
                                .variant(ButtonVariant::Secondary)
                                .icon(Lucide::Trash2)
                                .on_click(move |_, _, cx| {
                                    st_clear.update(cx, |s, cx| {
                                        s.cordn_cmd(
                                            hushroom_core::cordn_chat::CordnCommand::ClearMediaCache,
                                            cx,
                                        );
                                    });
                                }),
                        )
                        .when(!is_android, |d| {
                            d.child(
                                Button::new("adv-open-folder", "Open Data Folder")
                                    .size(ButtonSize::Xs)
                                    .variant(ButtonVariant::Secondary)
                                    .icon(Lucide::Folder)
                                    .on_click(move |_, _, _| {
                                        browser::open_folder(&root_path);
                                    }),
                            )
                        }),
                ),
        )
        .into_any_element()
}

pub fn render_about(store: &Entity<HushroomStore>, cx: &App) -> gpui::AnyElement {
    let p = cx.global::<HushroomPalette>().clone();
    let s = store.read(cx);

    let info = build_info::current();
    let (status, rel) = s.updates.evaluate(
        s.layout.update_nightlies,
        s.layout.skipped_update.as_deref(),
    );
    let nightlies = s.layout.update_nightlies;
    let check_auto = s.layout.checks_for_updates();

    let author_npub = hushroom_core::cordn_chat::HUSHROOM_AUTHOR_NPUB;
    let cordn_repo_url = hushroom_core::cordn_chat::CORDN_REPOSITORY_URL;

    let (session_author_name, session_author_avatar_url, session_author_about) = s
        .app
        .state
        .cordn
        .as_ref()
        .map(|snap| {
            if snap.npub.eq_ignore_ascii_case(author_npub) {
                let n = if !snap.own_display_name.trim().is_empty() {
                    Some(snap.own_display_name.clone())
                } else if !snap.own_name.trim().is_empty() {
                    Some(snap.own_name.clone())
                } else {
                    None
                };
                let ab = (!snap.own_about.trim().is_empty()).then(|| snap.own_about.clone());
                (n, snap.own_picture.clone(), ab)
            } else if let Some(contact) = snap
                .contacts
                .iter()
                .find(|c| c.detail.eq_ignore_ascii_case(author_npub))
            {
                (Some(contact.name.clone()), contact.avatar.clone(), None)
            } else {
                (None, None, None)
            }
        })
        .unwrap_or((None, None, None));

    let author_name = s
        .author_display_name
        .clone()
        .or(session_author_name)
        .unwrap_or_else(|| "HiveTalk".to_owned());
    let author_about = s.author_about.clone().or(session_author_about);
    let author_avatar_img = s.author_avatar.clone().or_else(|| {
        session_author_avatar_url
            .as_deref()
            .and_then(|u| s.images.get_or_queue(u, &s.app.state.pictures))
    });
    let author_fetching = s.author_fetching;

    let st_chk = store.clone();
    let st_auto = store.clone();
    let st_night = store.clone();
    let st_refresh_author = store.clone();
    let st_install = store.clone();
    let st_cancel = store.clone();
    let st_skip = store.clone();
    let upd_progress = s.updates.progress.clone();
    let upd_error = s.updates.install_error.clone();
    let is_installing = upd_progress.is_some();
    let install_target = rel.as_ref().map(crate::update::install::target);

    let status_badge = match status {
        UpdateStatus::Idle => Badge::new("Not Checked").variant(BadgeVariant::Secondary),
        UpdateStatus::Checking => Badge::new("Checking...").variant(BadgeVariant::Active),
        UpdateStatus::Current => Badge::new("Up to Date").variant(BadgeVariant::Success),
        UpdateStatus::Available => Badge::new("Update Available").variant(BadgeVariant::Warning),
        UpdateStatus::Skipped => Badge::new("Update Skipped").variant(BadgeVariant::Outline),
        UpdateStatus::Source => Badge::new("Source Build").variant(BadgeVariant::Mono),
        UpdateStatus::Failed => Badge::new("Check Failed").variant(BadgeVariant::Destructive),
    };

    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_4()
        .child(
            Card::new()
                .density(CardDensity::Compact)
                .title("Authored By")
                .description("Fetched live from Nostr profile relays (kind 0 metadata).")
                .header_action(Badge::new("Hushroom Author").variant(BadgeVariant::Active))
                .child(
                    div()
                        .w_full()
                        .p_3()
                        .rounded(p.scaled_radius(rems(0.5)))
                        .bg(p.sunken)
                        .border_1()
                        .border_color(p.line)
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(render_avatar(
                            author_avatar_img,
                            &author_name,
                            48.0,
                            None,
                            Some(hushroom_core::chat::Presence::Online),
                            p.sunken,
                            &p,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(p.text)
                                        .truncate()
                                        .child(author_name),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(p.accent)
                                        .truncate()
                                        .child(author_npub),
                                )
                                .when_some(author_about, |d, bio| {
                                    d.child(
                                        div()
                                            .pt_0p5()
                                            .text_xs()
                                            .text_color(p.secondary)
                                            .child(bio),
                                    )
                                }),
                        ),
                )
                .footer(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(
                            Button::new("about-copy-author-npub", "Copy Author npub1")
                                .size(ButtonSize::Sm)
                                .variant(ButtonVariant::Secondary)
                                .icon(Lucide::Copy)
                                .on_click(move |_, _, cx| {
                                    copy_with_toast("author npub", author_npub.to_owned(), cx);
                                }),
                        )
                        .child(
                            Button::new(
                                "about-refresh-author-btn",
                                if author_fetching {
                                    "Fetching Profile..."
                                } else {
                                    "Refresh Profile from Relays"
                                },
                            )
                            .size(ButtonSize::Sm)
                            .variant(ButtonVariant::Ghost)
                            .icon(Lucide::RefreshCw)
                            .disabled(author_fetching)
                            .on_click(move |_, _, cx| {
                                st_refresh_author.update(cx, |st, cx| {
                                    st.fetch_author_profile(cx);
                                });
                            }),
                        ),
                ),
        )
        .child(
            Card::new()
                .density(CardDensity::Compact)
                .title("Lineage & Cordn Specification")
                .description(
                    "Hushroom by HiveTalk is a fork of Umbra, which grew out of Yapfast, and implements the Cordn protocol.",
                )
                .header_action(Badge::new("Cordn MLS · RFC 9420").variant(BadgeVariant::Success))
                .child(
                    div()
                        .w_full()
                        .p_3()
                        .rounded(p.scaled_radius(rems(0.5)))
                        .bg(p.sunken)
                        .border_1()
                        .border_color(p.line)
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text)
                                .child("Cordn Protocol Repository (specification and reference client)"),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(p.link)
                                .truncate()
                                .child(cordn_repo_url),
                        ),
                )
                .footer(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            Button::new("about-open-cordn-repo", "Open Cordn Repository")
                                .size(ButtonSize::Sm)
                                .variant(ButtonVariant::Default)
                                .icon(Lucide::ExternalLink)
                                .on_click(move |_, _, _| browser::open(cordn_repo_url)),
                        )
                        .child(
                            Button::new("about-copy-cordn-repo", "Copy Repository URL")
                                .size(ButtonSize::Sm)
                                .variant(ButtonVariant::Secondary)
                                .icon(Lucide::Copy)
                                .on_click(move |_, _, cx| {
                                    copy_with_toast(
                                        "repository link",
                                        cordn_repo_url.to_owned(),
                                        cx,
                                    );
                                }),
                        ),
                ),
        )
        .child({
            let is_android = cfg!(target_os = "android");
            let rel_for_alert = rel.clone();
            let rel_for_footer = rel.clone();
            let target_reason = install_target.as_ref().and_then(|res| res.as_ref().err().cloned());
            let can_self_update = install_target.as_ref().is_some_and(|res| res.is_ok());

            if is_android {
                Card::new()
                    .density(CardDensity::Compact)
                    .title(info.headline())
                    .description(info.details())
                    .header_action(Badge::new("Android APK").variant(BadgeVariant::Active))
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.muted)
                            .child("Android builds are updated via Obtainium or Zapp."),
                    )
            } else {
                Card::new()
                    .density(CardDensity::Compact)
                    .title(info.headline())
                    .description(info.details())
                    .header_action(status_badge)
                    .when_some(rel_for_alert, |c, release| {
                        let desc = if release.notes.trim().is_empty() {
                            "Signed release ready to install.".to_owned()
                        } else {
                            release.notes
                        };
                        c.child(
                            Alert::default_variant()
                                .title(format!("Hushroom {} is available", release.tag))
                                .description(desc),
                        )
                    })
                    .when_some(upd_error, |c, err| {
                        c.child(Alert::destructive().title("Update Failed").description(err))
                    })
                    .when(status == UpdateStatus::Checking, |c| {
                        c.child(Progress::indeterminate("about-upd-prog"))
                    })
                    .when_some(upd_progress, |c, prog| {
                        use crate::update::install::Stage;
                        let (stage, frac) = prog.read();
                        let label = match stage {
                            Stage::Starting => "Verifying signed SHA256SUMS...".to_owned(),
                            Stage::Downloading => match frac {
                                Some(f) => format!("Downloading release ({:.0}%)...", (f * 100.0).clamp(0.0, 100.0)),
                                None => "Downloading release...".to_owned(),
                            },
                            Stage::Testing => "Verifying downloaded build...".to_owned(),
                            Stage::Installing => "Installing & restarting Hushroom...".to_owned(),
                        };
                        let bar = match frac {
                            Some(f) => Progress::new((f * 100.0).clamp(0.0, 100.0)).id("about-inst-prog"),
                            None => Progress::indeterminate("about-inst-prog"),
                        };
                        c.child(
                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap_1p5()
                                .child(div().text_xs().text_color(p.secondary).child(label))
                                .child(bar),
                        )
                    })
                    .when(!is_installing && status == UpdateStatus::Available, |c| {
                        c.when_some(target_reason, |d, reason| {
                            d.child(div().text_xs().text_color(p.muted).child(reason))
                        })
                    })
                    .child(toggle_row(
                        "about-auto-upd",
                        "Check for Updates on Launch",
                        "Ask GitHub for the list of releases when Hushroom starts.",
                        check_auto,
                        &p,
                        move |checked, _, cx| {
                            st_auto.update(cx, |st, cx| {
                                st.layout.update_check_on_launch = Some(checked);
                                st.schedule_save_layout(cx);
                                cx.notify();
                            });
                        },
                    ))
                    .child(toggle_row(
                        "about-nightlies",
                        "Include Pre-Release Nightly Builds",
                        "Opt into early preview releases.",
                        nightlies,
                        &p,
                        move |checked, _, cx| {
                            st_night.update(cx, |st, cx| {
                                st.layout.update_nightlies = checked;
                                st.schedule_save_layout(cx);
                                cx.notify();
                            });
                        },
                    ))
                    .footer({
                        let mut row = div().flex().flex_wrap().items_center().gap_2();
                        if is_installing {
                            row = row.child(
                                Button::new("about-upd-cancel", "Cancel Update")
                                    .size(ButtonSize::Sm)
                                    .variant(ButtonVariant::Destructive)
                                    .icon(Lucide::X)
                                    .on_click(move |_, _, cx| {
                                        st_cancel.update(cx, |st, cx| st.cancel_install_update(cx));
                                    }),
                            );
                        } else if let Some(release) = rel_for_footer {
                            let page_primary = release.page.clone();
                            let page_secondary = release.page.clone();
                            let skip_tag = release.tag.clone();
                            if can_self_update {
                                let rel_go = release.clone();
                                row = row.child(
                                    Button::new("about-upd-install", "Update and Restart")
                                        .size(ButtonSize::Sm)
                                        .variant(ButtonVariant::Default)
                                        .icon(Lucide::Download)
                                        .on_click(move |_, _, cx| {
                                            st_install.update(cx, |st, cx| {
                                                st.start_install_update(rel_go.clone(), cx);
                                            });
                                        }),
                                );
                            } else {
                                row = row.child(
                                    Button::new("about-upd-download", "Download Release")
                                        .size(ButtonSize::Sm)
                                        .variant(ButtonVariant::Default)
                                        .icon(Lucide::ExternalLink)
                                        .on_click(move |_, _, _| browser::open(&page_primary)),
                                );
                            }
                            row = row.child(
                                Button::new("about-upd-view", "View Release")
                                    .size(ButtonSize::Sm)
                                    .variant(ButtonVariant::Secondary)
                                    .icon(Lucide::ExternalLink)
                                    .on_click(move |_, _, _| browser::open(&page_secondary)),
                            );
                            if status == UpdateStatus::Available {
                                row = row.child(
                                    Button::new("about-upd-skip", "Skip Version")
                                        .size(ButtonSize::Sm)
                                        .variant(ButtonVariant::Ghost)
                                        .on_click(move |_, _, cx| {
                                            st_skip.update(cx, |st, cx| {
                                                st.skip_update_version(skip_tag.clone(), cx);
                                            });
                                        }),
                                );
                            }
                            row = row.child(
                                Button::new("about-check-btn", "Check for Updates")
                                    .size(ButtonSize::Sm)
                                    .variant(ButtonVariant::Secondary)
                                    .icon(Lucide::RefreshCw)
                                    .disabled(status == UpdateStatus::Checking)
                                    .on_click(move |_, _, cx| {
                                        st_chk.update(cx, |st, cx| st.check_for_updates(cx));
                                    }),
                            );
                        } else {
                            row = row
                                .child(
                                    Button::new("about-check-btn", "Check for Updates")
                                        .size(ButtonSize::Sm)
                                        .icon(Lucide::RefreshCw)
                                        .disabled(status == UpdateStatus::Checking)
                                        .on_click(move |_, _, cx| {
                                            st_chk.update(cx, |st, cx| st.check_for_updates(cx));
                                        }),
                                )
                                .child(
                                    Button::new("about-releases-btn", "GitHub Releases")
                                        .size(ButtonSize::Sm)
                                        .variant(ButtonVariant::Ghost)
                                        .icon(Lucide::ExternalLink)
                                        .on_click(move |_, _, _| {
                                            browser::open(crate::ui::updates::GITHUB);
                                        }),
                                );
                        }
                        row
                    })
            }
        })
        .into_any_element()
}
