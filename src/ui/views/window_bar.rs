//! Integrated Anthos Handbook top window chrome (`36px`), Quick Theme Studio
//! `Popover`, Quick Switcher trigger (`Ctrl+K`), Inbox notification trigger,
//! and bottom `26px` `StatusBar` telemetry strip.

use kit::base::resolve_viewport;
use kit::core::ActiveTheme;
use kit::icons::{Icon, Lucide};
use kit::primitives::{Align, ControlSize, Side, Sizable};
use kit::ui::{
    Badge, BadgeVariant, Button, ButtonSize, ButtonVariant, Kbd, Popover, SegmentItem,
    SegmentedControl, SidebarTrigger, StatusBar, StatusBarItem, StatusBarTone,
};
use gpui::{
    App, Entity, FontWeight, MouseButton, SharedString, Window, WindowControlArea, div,
    prelude::*, px, svg,
};
use hushroom_core::application::{Action, Navigation};

use crate::ui::{
    Exit,
    layout_prefs::{MessageDensity, SidebarLayout},
    store::{SettingsSection, HushroomStore},
    theme::{self, ClientStyle, HushroomPalette},
    views::common::{attach_tooltip, icon_btn, short_id, unread_pill},
};

static NATIVE_CHROME: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the window was opened with the system's title bar: the setting
/// as it was at launch, since the window's frame is only made then.
pub fn set_native_chrome(native: bool) {
    NATIVE_CHROME.store(native, std::sync::atomic::Ordering::Relaxed);
}

fn native_chrome() -> bool {
    NATIVE_CHROME.load(std::sync::atomic::Ordering::Relaxed)
}

/// Drags the window when a dead zone of the bar is pressed, and toggles
/// maximized on a double-click, the way a framed titlebar behaves. Wired for
/// Linux only: compositors that refuse server-side decorations (GNOME/mutter
/// on stock Ubuntu) give the window no frame at all, so nothing else supplies
/// dragging — gpui's contract is that the app calls `start_window_move`
/// itself, and `WindowControlArea` is unimplemented on every platform in
/// gpui 0.3. macOS and Windows drag the window natively; Android windows do
/// not move.
fn drag_window(ev: &gpui::MouseDownEvent, window: &mut Window) {
    #[cfg(target_os = "linux")]
    {
        if ev.click_count == 2 {
            window.zoom_window();
        } else {
            window.start_window_move();
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = (ev, window);
}

/// Hushroom's own bar. Under the system's title bar it stays as a toolbar,
/// so what it holds (the sidebar, history, Jump To, Events, the Inbox,
/// settings) is still there, without room for the window buttons or
/// buttons of its own for the window.
pub fn render_window_bar(
    store: &Entity<HushroomStore>,
    window: &Window,
    cx: &App,
) -> gpui::AnyElement {
    let s = store.read(cx);
    let native = native_chrome();

    let p = cx.global::<HushroomPalette>().clone();
    let theme = cx.theme().clone();
    let vp = resolve_viewport(window, cx);
    let is_narrow = vp.width_px < 720.0;
    let is_medium = vp.width_px < 1040.0;
    let is_macos = cfg!(target_os = "macos");
    let is_android = cfg!(any(target_os = "android", target_os = "ios"));
    // On a phone the navigation drawer already carries the Inbox, Events,
    // Settings and Theme Studio entries, so the bar keeps only the drawer
    // trigger, the mark and Jump to chat.
    let show_bar_actions = !(is_android && is_narrow);
    let macos_traffic_inset = is_macos && !native && !window.is_fullscreen();
    let android_top_inset = if is_android { vp.safe_area.top } else { 0.0 };
    let bar_height = if is_android { 48.0 } else { 36.0 };
    let nav_btn_size = if is_android { 44.0 } else { 24.0 };
    let action_btn_h = if is_android { 44.0 } else { 26.0 };
    let popover_width = (vp.width_px - 24.0).clamp(240.0, 348.0);

    let signed_in = s.app.state.account.is_some() || s.app.state.preview;
    let preview_mode = s.app.state.preview;
    let can_back = s.app.state.can_go_back();
    let can_forward = s.app.state.can_go_forward();
    let theme_pop_open = s.theme_popover_open;

    let breadcrumb: SharedString = if !signed_in {
        "Onboarding · Cordn MLS".into()
    } else if let Some(room) = s.app.state.selected_room() {
        let prefix = match &s.app.state.navigation {
            Navigation::DirectMessages => "Direct Messages".to_owned(),
            Navigation::Server(sid) => s
                .app
                .state
                .servers
                .iter()
                .find(|srv| srv.id == *sid)
                .map(|srv| srv.name.clone())
                .unwrap_or_else(|| "Coordinator".to_owned()),
        };
        if room.direct {
            format!("{prefix}  /  @{}", room.name).into()
        } else {
            format!("{prefix}  /  #{}", room.name).into()
        }
    } else {
        match &s.app.state.navigation {
            Navigation::DirectMessages => "Direct Messages".into(),
            Navigation::Server(sid) => s
                .app
                .state
                .servers
                .iter()
                .find(|srv| srv.id == *sid)
                .map(|srv| srv.name.clone())
                .unwrap_or_else(|| "Coordinator".to_owned())
                .into(),
        }
    };

    let inbox_count = s.pending_invite_count() as u64
        + s.app
            .state
            .rooms
            .iter()
            .filter(|r| r.mention_badge() || (r.direct && r.unread_badge()))
            .count() as u64;
    let inbox_open = s.inbox_open;
    let events_open = s.events_page_showing();
    let events_count = crate::ui::views::events_page::count(
        &s.app.state.calendars,
        &s.app.state.rooms,
        crate::ui::views::calendar::now_seconds(),
    ) as u64;
    let maximized = window.is_maximized();
    let close_to_tray = s.layout.close_to_tray.unwrap_or(false);

    let store_sb = store.clone();
    let store_back = store.clone();
    let store_fwd = store.clone();
    let store_switch = store.clone();
    let store_inbox = store.clone();
    let store_events = store.clone();
    let store_settings = store.clone();
    let store_about = store.clone();
    let store_logout = store.clone();
    let store_close = store.clone();

    let mut bar_avail_update: Option<String> = None;
    if !is_narrow && !is_android {
        let (st, rel) = s
            .updates
            .evaluate(s.layout.update_nightlies, s.layout.skipped_update.as_deref());
        if st == crate::ui::updates::UpdateStatus::Available {
            bar_avail_update = rel.map(|r| r.tag);
        }
    }
    let store_upd = store.clone();

    div()
        .id("window-bar")
        .w_full()
        .h(px(bar_height + android_top_inset))
        .when(android_top_inset > 0.0, |d| d.pt(px(android_top_inset)))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .when(macos_traffic_inset, |d| d.pl(px(76.0)).pr_2p5())
        .when(!macos_traffic_inset, |d| d.px_2p5())
        .bg(p.rail)
        .border_b_1()
        .border_color(p.edge)
        // Left: Sidebar trigger, App logo/title, history arrows, context breadcrumb
        .child(
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .min_w_0()
                .when(signed_in, |d| {
                    d.child(
                        SidebarTrigger::new("winbar-sidebar-toggle")
                            .on_click(move |_, win, cx| {
                                store_sb.update(cx, |st, cx| {
                                    st.toggle_sidebar(win, cx);
                                });
                            })
                            .when(is_android, |t| t.w(px(44.0)).h(px(44.0))),
                    )
                    .child(div().h(px(14.0)).w(px(1.0)).bg(theme.border))
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .px_1()
                        .when(!is_android, |d| {
                    d.window_control_area(WindowControlArea::Drag)
                        .on_mouse_down(MouseButton::Left, move |ev, window, _cx| {
                            drag_window(ev, window)
                        })
                })
                        .child(
                            svg()
                                .path("hushroom/logo.svg")
                                .size(px(15.0))
                                .text_color(p.accent),
                        )
                        .when(!is_android || !is_narrow, |d| {
                            d.child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(p.text)
                                    .child("Hushroom"),
                            )
                        }),
                )
                .when(signed_in, |d| {
                    d.child(
                        div()
                            .id("nav-back")
                            .w(px(nav_btn_size))
                            .h(px(nav_btn_size))
                            .rounded(theme.control_radius(theme.radius_xs()))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(can_back, |el| {
                                let sb = store_back.clone();
                                el.hover(move |st| st.bg(p.hover))
                                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                        sb.update(cx, |st, cx| {
                                            st.dispatch(Action::NavigateBack, cx);
                                        });
                                    })
                            })
                            .child(Icon::new(Lucide::ArrowLeft).size(px(if is_android { 16.0 } else { 13.5 })).color(
                                if can_back { p.secondary } else { p.faint },
                            )),
                    )
                    .when(!is_android, |d| {
                        d.child(
                            div()
                                .id("nav-forward")
                                .w(px(nav_btn_size))
                                .h(px(nav_btn_size))
                                .rounded(theme.control_radius(theme.radius_xs()))
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(can_forward, |el| {
                                    let sf = store_fwd.clone();
                                    el.hover(move |st| st.bg(p.hover))
                                        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                            sf.update(cx, |st, cx| {
                                                st.dispatch(Action::NavigateForward, cx);
                                            });
                                        })
                                })
                                .child(Icon::new(Lucide::ArrowRight).size(px(13.5)).color(
                                    if can_forward { p.secondary } else { p.faint },
                                )),
                        )
                    })
                })
                .when(!is_medium, |d| {
                    d.child(div().h(px(13.0)).w(px(1.0)).bg(theme.border))
                        .child(
                            div()
                                .max_w(px(240.0))
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.muted)
                                .truncate()
                                .when(!is_android, |d| {
                    d.window_control_area(WindowControlArea::Drag)
                        .on_mouse_down(MouseButton::Left, move |ev, window, _cx| {
                            drag_window(ev, window)
                        })
                })
                                .child(breadcrumb),
                        )
                }),
        )
        // Center: Drag strip + Quick Switcher pill (`Ctrl+K`)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .px_2()
                .when(!is_android, |d| {
                    d.window_control_area(WindowControlArea::Drag)
                        .on_mouse_down(MouseButton::Left, move |ev, window, _cx| {
                            drag_window(ev, window)
                        })
                })
                .when(signed_in, |d| {
                    d.child(
                        div()
                            .id("titlebar-quick-switcher")
                            .h(px(if is_android { 44.0 } else { 24.0 }))
                            .w(px(if is_narrow { 160.0 } else { 256.0 }))
                            .max_w_full()
                            .pl_2p5()
                            .pr(px(5.0))
                            .rounded(theme.control_radius(theme.radius_sm()))
                            .border_1()
                            .border_color(theme.border)
                            .bg(theme.background.opacity(0.75))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .hover(|st| {
                                st.bg(theme.accent.opacity(0.6))
                                    .border_color(theme.ring.opacity(0.5))
                            })
                            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                                store_switch.update(cx, |st, cx| {
                                    st.switcher_selected_idx = 0;
                                    st.dispatch(Action::ToggleSwitcher, cx);
                                });
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(Icon::new(Lucide::Search).size(px(12.0)).color(p.muted))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(11.5))
                                            .text_color(p.muted)
                                            .child(if is_narrow {
                                                "Jump..."
                                            } else {
                                                "Jump to chat or command..."
                                            }),
                                    ),
                            )
                            .when(!is_narrow && !is_android, |el| {
                                el.child(Kbd::xs(if is_macos { "⌘K" } else { "Ctrl+K" }))
                            }),
                    )
                }),
        )
        // Right: Theme Studio Popover, Inbox, Settings, About, Min / Max / Close
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap_1()
                .when(show_bar_actions, |d| {
                    d.child(render_theme_studio_popover(
                        store,
                        theme_pop_open,
                        is_narrow,
                        popover_width,
                        cx,
                    ))
                })
                // Every group's events. Its count is of what is coming up
                // and asks for nothing, so it is not in the Inbox's red.
                .when(signed_in && show_bar_actions, |d| {
                    d.child(attach_tooltip(
                        div()
                            .id("title-events-btn")
                            .h(px(action_btn_h))
                            .px_2()
                            .rounded(theme.control_radius(theme.radius_sm()))
                            .flex()
                            .items_center()
                            .gap_1()
                            .bg(if events_open {
                                p.active
                            } else {
                                gpui::transparent_black()
                            })
                            .hover(move |st| st.bg(p.hover))
                            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                                store_events.update(cx, |st, cx| {
                                    st.toggle_events_page(cx);
                                });
                            })
                            .child(Icon::new(Lucide::CalendarDays).size(px(if is_android { 16.5 } else { 14.5 })).color(
                                if events_open {
                                    p.accent
                                } else {
                                    p.secondary
                                },
                            ))
                            .when(events_count > 0, |el| {
                                el.child(unread_pill(events_count, false, &p))
                            }),
                        "title-events-tip",
                        "Events: the calendar of every group",
                    ))
                })
                .when(signed_in && show_bar_actions, |d| {
                    d.child(attach_tooltip(
                        div()
                            .id("title-inbox-btn")
                            .h(px(action_btn_h))
                            .px_2()
                            .rounded(theme.control_radius(theme.radius_sm()))
                            .flex()
                            .items_center()
                            .gap_1()
                            .bg(if inbox_open {
                                p.active
                            } else {
                                gpui::transparent_black()
                            })
                            .hover(move |st| st.bg(p.hover))
                            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                                store_inbox.update(cx, |st, cx| {
                                    st.toggle_inbox(cx);
                                });
                            })
                            .child(Icon::new(Lucide::Inbox).size(px(14.5)).color(
                                if inbox_open || inbox_count > 0 {
                                    p.accent
                                } else {
                                    p.secondary
                                },
                            ))
                            .when(inbox_count > 0, |el| {
                                el.child(unread_pill(inbox_count, true, &p))
                            }),
                        "title-inbox-tip",
                        if is_macos {
                            "Inbox: Unreads, Mentions & Invites (⌘I)"
                        } else {
                            "Inbox: Unreads, Mentions & Invites (Ctrl+I)"
                        },
                    ))
                })
                .when_some(bar_avail_update, |d, tag| {
                    d.child(
                        Button::new("title-update-pill", format!("Update {tag}"))
                            .size(ButtonSize::Xs)
                            .variant(ButtonVariant::Secondary)
                            .icon(Lucide::Download)
                            .on_click(move |_, _, cx| {
                                store_upd.update(cx, |st, cx| {
                                    st.open_settings(SettingsSection::About, cx);
                                });
                            }),
                    )
                })
                .when(show_bar_actions, |d| {
                    d.child(icon_btn(
                        "title-settings-btn",
                        Lucide::SlidersHorizontal,
                        if is_macos {
                            "Settings (⌘,)"
                        } else {
                            "Settings (Ctrl+,)"
                        },
                        s.settings_open,
                        Side::Bottom,
                        &p,
                        move |_, cx| {
                            store_settings.update(cx, |st, cx| {
                                let sec = st.active_settings;
                                st.open_settings(sec, cx);
                            });
                        },
                    ))
                })
                .when(signed_in && show_bar_actions, |d| {
                    d.child(
                        Button::new(
                            "title-logout-btn",
                            if preview_mode { "Exit Preview" } else { "Sign Out" },
                        )
                        .size(ButtonSize::Xs)
                        .variant(ButtonVariant::Secondary)
                        .icon(Lucide::LogOut)
                        .on_click(move |_, _, cx| {
                            store_logout.update(cx, |s, cx| {
                                if s.app.state.preview {
                                    s.dispatch(Action::Logout, cx);
                                } else {
                                    s.confirm_sign_out = true;
                                    cx.notify();
                                }
                            });
                        }),
                    )
                })
                .when(!is_narrow, |d| {
                    d.child(icon_btn(
                        "title-about-btn",
                        Lucide::Info,
                        "About Hushroom",
                        false,
                        Side::Bottom,
                        &p,
                        move |_, cx| {
                            store_about.update(cx, |st, cx| {
                                st.open_settings(SettingsSection::About, cx);
                            });
                        },
                    ))
                })
                .when(!is_macos && !is_android && !native, |d| {
                    d.child(div().w(px(1.0)).h(px(15.0)).mx_1().bg(p.line))
                        .child(
                            div()
                                .id("win-min")
                                .w(px(32.0))
                                .h(px(26.0))
                                .rounded(theme.control_radius(theme.radius_xs()))
                                .flex()
                                .items_center()
                                .justify_center()
                                .window_control_area(WindowControlArea::Min)
                                .hover(move |st| st.bg(p.hover))
                                .on_mouse_down(MouseButton::Left, |_, window, _| {
                                    window.minimize_window();
                                })
                                .child(Icon::new(Lucide::Minus).size(px(13.5)).color(p.secondary)),
                        )
                        .child(
                            div()
                                .id("win-max")
                                .w(px(32.0))
                                .h(px(26.0))
                                .rounded(theme.control_radius(theme.radius_xs()))
                                .flex()
                                .items_center()
                                .justify_center()
                                .window_control_area(WindowControlArea::Max)
                                .hover(move |st| st.bg(p.hover))
                                .on_mouse_down(MouseButton::Left, |_, window, _| {
                                    window.zoom_window();
                                })
                                .child(
                                    Icon::new(if maximized {
                                        Lucide::Minimize2
                                    } else {
                                        Lucide::Maximize2
                                    })
                                    .size(px(12.5))
                                    .color(p.secondary),
                                ),
                        )
                        .child(
                            div()
                                .id("win-close")
                                .w(px(34.0))
                                .h(px(26.0))
                                .rounded(theme.control_radius(theme.radius_xs()))
                                .flex()
                                .items_center()
                                .justify_center()
                                .window_control_area(WindowControlArea::Close)
                                .hover(move |st| st.bg(p.danger))
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    if close_to_tray {
                                        window.minimize_window();
                                    } else {
                                        store_close.update(cx, |st, _| {
                                            st.exit_reason.set(Some(Exit::Closed));
                                        });
                                        cx.quit();
                                    }
                                })
                                .child(Icon::new(Lucide::X).size(px(13.5)).color(p.secondary)),
                        )
                }),
        )
        .into_any_element()
}

/// Handbook-inspired Quick Theme Studio Popover mounted in the window header bar.
fn render_theme_studio_popover(
    store: &Entity<HushroomStore>,
    theme_open: bool,
    compact_trigger: bool,
    popover_width: f32,
    cx: &App,
) -> gpui::AnyElement {
    let theme = cx.theme().clone();
    let s = store.read(cx);
    let (_, _, active_theme_name) = theme::resolve_layout_themes(&s.layout);
    let cur_sidebar = s.layout.sidebar_layout;
    let cur_density = s.layout.message_density;
    let cur_style = s.layout.client_style;

    // Polarity selector: Light (0) | Dark (1)
    let want_dark = cx.global::<HushroomPalette>().dark;
    let mode_idx = if want_dark { 1 } else { 0 };
    let st_mode = store.clone();
    let mode_seg = SegmentedControl::new("winbar-theme-family-seg")
        .with_control_size(ControlSize::Xs)
        .full_width(true)
        .selected(mode_idx)
        .item(SegmentItem::new("pol-light", "Light").icon(Lucide::Sun))
        .item(SegmentItem::new("pol-dark", "Dark").icon(Lucide::Moon))
        .on_select(move |idx, win, cx| {
            st_mode.update(cx, |st, cx| {
                st.set_theme_polarity(idx == 1, win, cx);
            });
        });

    // Sidebar layout segmented control
    let sidebar_idx = match cur_sidebar {
        SidebarLayout::Coordinators => 0,
        SidebarLayout::Sections => 1,
        SidebarLayout::FolderRail => 2,
    };
    let st_side = store.clone();
    let sidebar_seg = SegmentedControl::new("wb-sidebar-layout-seg")
        .with_control_size(ControlSize::Xs)
        .full_width(true)
        .selected(sidebar_idx)
        .item(SegmentItem::new("side-coords", "Coordinators"))
        .item(SegmentItem::new("side-sections", "Folder Sections"))
        .item(SegmentItem::new("side-rail", "Folder Rail"))
        .on_select(move |idx, _, cx| {
            let next = match idx {
                1 => SidebarLayout::Sections,
                2 => SidebarLayout::FolderRail,
                _ => SidebarLayout::Coordinators,
            };
            st_side.update(cx, |st, cx| st.set_sidebar_layout(next, cx));
        });

    // Message layout style & density row
    let st_den = store.clone();
    let density_seg = SegmentedControl::new("wb-density-seg")
        .with_control_size(ControlSize::Xs)
        .full_width(true)
        .selected(if cur_density == MessageDensity::Compact { 1 } else { 0 })
        .item(SegmentItem::new("cozy", "Cozy"))
        .item(SegmentItem::new("compact", "Compact"))
        .on_select(move |idx, _, cx| {
            st_den.update(cx, |st, cx| {
                st.set_density(
                    if idx == 1 {
                        MessageDensity::Compact
                    } else {
                        MessageDensity::Cozy
                    },
                    cx,
                );
            });
        });

    let st_sty = store.clone();
    let compact_style_labels = cfg!(any(target_os = "android", target_os = "ios"));
    let style_seg = SegmentedControl::new("wb-client-style-seg")
        .with_control_size(ControlSize::Xs)
        .full_width(true)
        .selected(if cur_style == ClientStyle::Classic { 1 } else { 0 })
        .item(SegmentItem::new(
            "hushroom",
            if compact_style_labels { "Rows" } else { "Stream Rows" },
        ))
        .item(SegmentItem::new(
            "classic",
            if compact_style_labels { "Bubbles" } else { "Chat Bubbles" },
        ))
        .on_select(move |idx, _, cx| {
            st_sty.update(cx, |st, cx| {
                st.set_client_style(
                    if idx == 1 {
                        ClientStyle::Classic
                    } else {
                        ClientStyle::Hushroom
                    },
                    cx,
                );
            });
        });

    let st_open_full = store.clone();
    let pop_body = div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_2p5()
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Theme Studio"),
                )
                .child(
                    Badge::new(active_theme_name.clone())
                        .size(ControlSize::Xs)
                        .variant(BadgeVariant::Secondary),
                ),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("Sidebar Layout"),
                )
                .child(sidebar_seg),
        )
        .child(mode_seg)
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .gap_2()
                .child(div().flex_1().min_w_0().child(density_seg))
                .child(div().flex_1().min_w_0().child(style_seg)),
        )
        .child(
            Button::new("wb-open-appearance-settings", "Open Full Appearance Studio…")
                .size(ButtonSize::Xs)
                .variant(ButtonVariant::Outline)
                .icon(Lucide::Palette)
                .full_width(true)
                .on_click(move |_, _, cx| {
                    st_open_full.update(cx, |st, cx| {
                        st.theme_popover_open = false;
                        st.open_settings(SettingsSection::Appearance, cx);
                    });
                }),
        );

    let st_chg = store.clone();
    let trigger_label = if compact_trigger {
        SharedString::from("")
    } else {
        SharedString::from(active_theme_name)
    };

    Popover::new("winbar-theme-popover")
        .open(theme_open)
        .side(Side::Bottom)
        .align(Align::End)
        .width(px(popover_width))
        .on_open_change(move |open, _, cx| {
            st_chg.update(cx, |st, cx| {
                st.theme_popover_open = open;
                cx.notify();
            });
        })
        .trigger(
            Button::new("winbar-theme-pop-btn", trigger_label)
                .size(ButtonSize::Xs)
                .variant(if theme_open {
                    ButtonVariant::Secondary
                } else {
                    ButtonVariant::Outline
                })
                .icon(Lucide::Palette),
        )
        .content(pop_body)
        .into_any_element()
}

/// Optional `26px` bottom Anthos [`StatusBar`] showing live Cordn MLS, relay,
/// audio, and theme telemetry.
pub fn render_status_bar(
    store: &Entity<HushroomStore>,
    _window: &Window,
    cx: &App,
) -> Option<gpui::AnyElement> {
    if cfg!(any(target_os = "android", target_os = "ios")) {
        return None;
    }
    let s = store.read(cx);
    if !s.layout.show_status_bar() {
        return None;
    }

    let signed_in = s.app.state.account.is_some();
    let is_preview = s.app.state.preview;
    let (_, _, theme_name) = theme::resolve_layout_themes(&s.layout);
    let zoom_pct = s.layout.zoom_pct().round() as u32;
    let invite_count = s.pending_invite_count();

    let (coord_count, relay_count, unreachable_count, own_npub) = s
        .app
        .state
        .cordn
        .as_ref()
        .map(|sc| {
            // Each relay once, however many coordinators share it.
            let relays = sc
                .coordinators
                .iter()
                .flat_map(|c| c.relays.iter())
                .chain(sc.discovery_relays.iter())
                .map(|relay| relay.trim_end_matches('/'))
                .collect::<std::collections::HashSet<_>>();
            // Those Hushroom stopped trying, which settings can try again.
            let unreachable = relays
                .iter()
                .filter(|relay| {
                    sc.relay_health.get(**relay).is_some_and(|health| {
                        health.state == hushroom_core::chat::RelayState::Unreachable
                    })
                })
                .count();
            (sc.coordinators.len(), relays.len(), unreachable, sc.npub.clone())
        })
        .unwrap_or((s.app.state.servers.len(), 0, 0, String::new()));

    let (conn_label, conn_icon, conn_tone) = if signed_in {
        (
            "Cordn MLS · Connected",
            Lucide::Shield,
            StatusBarTone::Success,
        )
    } else if is_preview {
        (
            "Local Preview Mode",
            Lucide::Sparkles,
            StatusBarTone::Warning,
        )
    } else {
        ("Not Signed In", Lucide::Lock, StatusBarTone::Muted)
    };

    let (mic_label, mic_icon, mic_tone) = if s.app.state.voice.active() {
        (
            "Voice Connected",
            Lucide::Wifi,
            StatusBarTone::Success,
        )
    } else if s.app.state.voice.muted {
        ("Mic Muted", Lucide::MicOff, StatusBarTone::Warning)
    } else {
        ("Audio Ready", Lucide::Mic, StatusBarTone::Muted)
    };

    let st_coords = store.clone();
    let st_invites = store.clone();
    let st_voice = store.clone();
    let st_appear = store.clone();

    let mut bar = StatusBar::new("hushroom-status-bar")
        .left(
            StatusBarItem::new(conn_label)
                .id("sb-conn-status")
                .icon(conn_icon)
                .tone(conn_tone),
        )
        .left(
            StatusBarItem::new(if unreachable_count > 0 {
                format!(
                    "{coord_count} coordinator(s) · {relay_count} relay(s) · {unreachable_count} unreachable"
                )
            } else {
                format!("{coord_count} coordinator(s) · {relay_count} relay(s)")
            })
            .id("sb-coords-status")
            .icon(Lucide::Server)
            .tone(if unreachable_count > 0 {
                StatusBarTone::Warning
            } else {
                StatusBarTone::Muted
            })
            .on_click(move |_, _, cx| {
                st_coords.update(cx, |st, cx| {
                    st.open_settings(SettingsSection::Coordinators, cx);
                });
            }),
        );

    if invite_count > 0 {
        bar = bar.left(
            StatusBarItem::new(format!("{invite_count} pending invite(s)"))
                .id("sb-invites-status")
                .icon(Lucide::UserPlus)
                .tone(StatusBarTone::Primary)
                .on_click(move |_, _, cx| {
                    st_invites.update(cx, |st, cx| {
                        st.inbox_tab = crate::ui::store::InboxTab::Invites;
                        st.inbox_open = true;
                        cx.notify();
                    });
                }),
        );
    }

    if !own_npub.is_empty() {
        let npub_cp = own_npub.clone();
        bar = bar.left(
            StatusBarItem::new(short_id(&own_npub))
                .id("sb-own-npub")
                .icon(Lucide::Key)
                .on_click(move |_, _, cx| {
                    crate::ui::views::common::copy_with_toast("npub", npub_cp.clone(), cx);
                }),
        );
    }

    bar = bar
        .right(
            StatusBarItem::new("MLS RFC 9420 · NIP-59")
                .id("sb-e2ee-spec")
                .icon(Lucide::Lock)
                .tone(StatusBarTone::Muted),
        )
        .right(
            StatusBarItem::new(mic_label)
                .id("sb-voice-status")
                .icon(mic_icon)
                .tone(mic_tone)
                .on_click(move |_, _, cx| {
                    st_voice.update(cx, |st, cx| {
                        st.open_settings(SettingsSection::Voice, cx);
                    });
                }),
        )
        .right(
            StatusBarItem::new(format!("{theme_name} · {zoom_pct}%"))
                .id("sb-theme-status")
                .icon(Lucide::Palette)
                .tone(StatusBarTone::Default)
                .on_click(move |_, _, cx| {
                    st_appear.update(cx, |st, cx| {
                        st.open_settings(SettingsSection::Appearance, cx);
                    });
                }),
        );

    Some(bar.into_any_element())
}
