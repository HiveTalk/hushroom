//! Full-window Settings modal (`ModalPortal`) housing all 11 Hushroom + Cordn sections.

pub mod account;
pub mod appearance;
pub mod preferences;
pub mod cordn;
pub mod key_packages;
pub mod voice;

use kit::core::{ActiveTheme, Space};
use kit::icons::{Icon, Lucide};
use kit::primitives::{Align, ControlSize, ModalLayout, ModalPortal, Side, Sizable};
use kit::scroll::SmoothScrollViewport;
use kit::ui::{
    Badge, BadgeVariant, Button, ButtonSize, ButtonVariant, DropdownMenu, DropdownMenuItem,
    HeaderBar, HeaderSurface, SearchInput, Separator, Sidebar, SidebarGroup, SidebarMenuButton,
    Switch,
};
use gpui::{
    rems, App, Entity, FontWeight, KeyDownEvent, MouseButton, SharedString, Window, anchored,
    deferred, div, point, prelude::*, px,
};
use hushroom_core::application::Action;

use crate::ui::{
    store::{SettingsSection, HushroomStore},
    theme::HushroomPalette,
    views::common::icon_btn,
};

pub fn render_settings_modal(
    store: &Entity<HushroomStore>,
    window: &mut Window,
    cx: &mut App,
) -> gpui::AnyElement {
    let p = cx.global::<HushroomPalette>().clone();
    let (active, search_input, search_q, signed_in, nav_open, scroll_nav, scroll_body, recording_in_app) = {
        let s = store.read(cx);
        if !s.settings_open {
            return div().into_any_element();
        }
        let search_input = s.settings_search_input.clone();
        let search_q = search_input.read(cx).content.trim().to_ascii_lowercase();
        let signed_in = s.app.state.account.is_some() || s.app.state.preview;
        (
            s.active_settings,
            search_input,
            search_q,
            signed_in,
            s.settings_nav_open,
            s.settings_nav_scroll.clone(),
            s.settings_body_scroll.clone(),
            s.recording_in_app_key.is_some(),
        )
    };

    let body: gpui::AnyElement = match active {
        SettingsSection::Account => account::render(store, cx),
        SettingsSection::Coordinators => cordn::render_coordinators(store, cx),
        SettingsSection::KeyPackages => key_packages::render(store, cx),
        SettingsSection::Relays => cordn::render_relays(store, cx),
        SettingsSection::Voice => voice::render(store, cx),
        SettingsSection::Appearance => appearance::render(store, window, cx),
        SettingsSection::Messages => div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_4()
            .child(preferences::render_messages(store, cx))
            .child(preferences::render_chat(store, cx))
            .into_any_element(),
        SettingsSection::Notifications => preferences::render_notifications(store, cx),
        SettingsSection::Sounds => preferences::render_sounds(store, cx),
        SettingsSection::Keybinds => preferences::render_keybinds(store, cx),
        SettingsSection::Advanced => preferences::render_advanced(store, cx),
        SettingsSection::About => preferences::render_about(store, cx),
    };

    let st_open = store.clone();
    let st_close = store.clone();
    let st_nav_toggle = store.clone();
    let st_scrim = store.clone();
    let st_esc = store.clone();
    let st_sections = store.clone();

    // Phone-width Settings become a full-screen sheet with the section list
    // collapsed behind a menu button, instead of a cramped side pane + pill row.
    let compact_settings = f32::from(window.viewport_size().width) < 720.0;
    let (safe_top, safe_bottom) = if cfg!(any(target_os = "android", target_os = "ios")) {
        let vp = kit::base::resolve_viewport(window, cx);
        (vp.safe_area.top, vp.safe_area.bottom)
    } else {
        (0.0, 0.0)
    };

    // Phone-width quick switcher: every visible section as a chip under the
    // header, filtered by the same query the sidebar search uses.
    let compact_sections: Vec<SettingsSection> = SettingsSection::all_visible()
        .iter()
        .copied()
        .filter(|sec| {
            search_q.is_empty()
                || sec.label().to_ascii_lowercase().contains(&search_q)
                || sec
                    .scope_badge()
                    .to_ascii_lowercase()
                    .contains(&search_q)
        })
        .collect();
    let compact_search = search_input.clone();

    // Builds the section sidebar (search + grouped sections + footer). Called at
    // most once per render: as the left pane on wide layouts, or inside the
    // collapsible drawer on phone widths.
    let build_sidebar = {
        let st_sb = store.clone();
        move |cx: &mut App| -> gpui::AnyElement {
            // Left nav categories using Anthos SidebarGroup + SidebarMenuButton
            let mut nav_groups: Vec<gpui::AnyElement> = Vec::new();
            for cat_name in ["USER & CORDN", "APP SETTINGS", "SYSTEM"] {
                let matching: Vec<SettingsSection> = SettingsSection::all_visible()
                    .iter()
                    .copied()
                    .filter(|sec| {
                        sec.category() == cat_name
                            && (search_q.is_empty()
                                || sec.label().to_ascii_lowercase().contains(&search_q)
                                || sec
                                    .scope_badge()
                                    .to_ascii_lowercase()
                                    .contains(&search_q))
                    })
                    .collect();
                if matching.is_empty() {
                    continue;
                }
                let mut group = SidebarGroup::new().label(cat_name);
                for sec in matching {
                    let is_active = sec == active;
                    let st_nav = st_sb.clone();
                    group = group.child(
                        SidebarMenuButton::new(
                            SharedString::from(format!("set-nav-{:?}", sec)),
                            sec.label(),
                        )
                        .icon(sec.icon())
                        .active(is_active)
                        .on_click(move |_, _, cx| {
                            st_nav.update(cx, |st, cx| {
                                st.settings_nav_open = false;
                                st.open_settings(sec, cx);
                            });
                        }),
                    );
                }
                nav_groups.push(group.into_any_element());
            }

            let st_s2 = st_sb.clone();
            let st_c2 = st_sb.clone();
            let mut sidebar = Sidebar::new("settings-sidebar")
                .width(248.0)
                .header(
                    SearchInput::new("settings-sidebar-search-in")
                        .state(&search_input)
                        .with_control_size(ControlSize::Sm)
                        .placeholder("Search settings...")
                        .clearable(true)
                        .on_change(move |_, _, cx| st_s2.update(cx, |_, cx| cx.notify()))
                        .on_clear(move |_, cx| st_c2.update(cx, |_, cx| cx.notify())),
                )
                .child(
                    div()
                        .flex_1()
                        .w_full()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .child(
                            SmoothScrollViewport::new("settings-nav-vp", &scroll_nav).child(
                                div()
                                    .w_full()
                                    .flex()
                                    .flex_col()
                                    .gap_2()
                                    .children(nav_groups),
                            ),
                        ),
                );
            if signed_in {
                let st_lo = st_sb.clone();
                // The other identities saved on this device switch in place
                // — a park, not a sign-out — then the picker for a new or
                // imported one.
                #[cfg(feature = "cordn")]
                let switch_menu = {
                    let (can_switch, switchable) = {
                        let s = st_sb.read(cx);
                        (
                            s.app.state.account.is_some() && !s.app.state.preview,
                            s.switchable_accounts(),
                        )
                    };
                    can_switch.then(|| {
                        let mut menu = DropdownMenu::new("settings-switch-account-menu")
                            .align(Align::End)
                            .side(Side::Top)
                            .trigger(
                                Button::new("settings-switch-account-btn", "Switch Identity…")
                                    .variant(ButtonVariant::Default)
                                    .size(ButtonSize::Sm)
                                    .icon(Lucide::Users)
                                    .full_width(true),
                            );
                        for account in switchable {
                            let label = account
                                .name
                                .clone()
                                .unwrap_or_else(|| account.short_npub.clone());
                            let pk = account.pubkey.clone();
                            let st_sw = st_sb.clone();
                            menu = menu.item(
                                DropdownMenuItem::new(format!("Switch to {label}"))
                                    .icon(Lucide::Users)
                                    .on_click(move |_, cx| {
                                        st_sw.update(cx, |st, cx| {
                                            st.request_switch_account(Some(pk.clone()), cx);
                                        });
                                    }),
                            );
                        }
                        let st_picker = st_sb.clone();
                        menu
                            .item(
                                DropdownMenuItem::new("Switch / Add Identity…")
                                    .icon(Lucide::UserPlus)
                                    .on_click(move |_, cx| {
                                        st_picker.update(cx, |st, cx| {
                                            st.request_switch_account(None, cx);
                                        });
                                    }),
                            )
                            .into_any_element()
                    })
                };
                #[cfg(not(feature = "cordn"))]
                let switch_menu: Option<gpui::AnyElement> = None;
                sidebar = sidebar.footer(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .children(switch_menu)
                        .child(Separator::horizontal())
                        .child(
                            Button::new("settings-logout-btn", "Log Out")
                                .variant(ButtonVariant::Destructive)
                                .size(ButtonSize::Sm)
                                .icon(Lucide::LogOut)
                                .full_width(true)
                                .on_click(move |_, _, cx| {
                                    st_lo.update(cx, |s, cx| {
                                        if s.app.state.preview {
                                            s.settings_open = false;
                                            s.dispatch(Action::Logout, cx);
                                        } else {
                                            s.confirm_sign_out = true;
                                            cx.notify();
                                        }
                                    });
                                }),
                        ),
                );
            }
            sidebar.into_any_element()
        }
    };

    let close_settings = move |open: bool, _: &mut Window, cx: &mut App| {
        if !open {
            st_open.update(cx, |s, cx| {
                s.settings_open = false;
                s.settings_nav_open = false;
                s.recording_ptt = false;
                s.recording_keybind_id = None;
                s.recording_in_app_key = None;
                cx.notify();
            });
        }
    };
    // The settings panel, built once and wrapped below: a full-screen sheet
    // on phone widths, a centered dialog on wider layouts.
    let panel = move |win: &mut Window, cx: &mut App| -> gpui::AnyElement {
            let vp_size = win.viewport_size();
            let body_pad = if compact_settings {
                cx.theme().space(Space::Lg)
            } else {
                cx.theme().space(Space::Xl)
            };

            let mut modal_box = div()
                .when(compact_settings, |d| {
                    d.w(vp_size.width)
                        .h(vp_size.height)
                        .pt(px(safe_top))
                        .pb(px(safe_bottom))
                })
                .when(!compact_settings, |d| {
                    // Fit within the actual window: percentage max-constraints
                    // cannot resolve through the portal's slide element, so the
                    // dialog must be sized from the viewport in absolute pixels.
                    let fit_w = (f32::from(vp_size.width) - 64.0).max(320.0);
                    let fit_h = (f32::from(vp_size.height) - 64.0).max(320.0);
                    d.w(px(1020.0f32.min(fit_w)))
                        .h(px(700.0f32.min(fit_h)))
                        .rounded(p.scaled_radius(rems(0.75)))
                        .border_1()
                        .border_color(p.line)
                        .shadow_2xl()
                })
                .overflow_hidden()
                .bg(p.chat)
                .flex()
                // On phone widths the section drawer sits over the body; while
                // it is open, Escape / Android Back closes just the drawer.
                .on_key_down(move |ev: &KeyDownEvent, _, cx| {
                    if compact_settings && nav_open && ev.keystroke.key == "escape" {
                        cx.stop_propagation();
                        st_esc.update(cx, |s, cx| {
                            s.settings_nav_open = false;
                            cx.notify();
                        });
                    }
                });
            if !compact_settings {
                modal_box = modal_box.child(build_sidebar(cx));
            }
            // Right active content pane
            modal_box.child(
                div()
                    .flex_1()
                    .h_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        HeaderBar::new("settings-top-header")
                            .height(48.0)
                            .surface(HeaderSurface::Background)
                            .leading(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .when(compact_settings, |d| {
                                        d.child(icon_btn(
                                            "settings-nav-toggle",
                                            Lucide::Menu,
                                            "Sections",
                                            nav_open,
                                            Side::Left,
                                            &p,
                                            move |_, cx| {
                                                st_nav_toggle.update(cx, |s, cx| {
                                                    s.settings_nav_open = !s.settings_nav_open;
                                                    cx.notify();
                                                });
                                            },
                                        ))
                                    })
                                    .child(
                                        Icon::new(active.icon())
                                            .size(px(16.0))
                                            .color(p.accent),
                                    )
                                    .child(
                                        div()
                                            .text_base()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(p.text)
                                            .child(active.label()),
                                    )
                                    .child(
                                        Badge::new(active.scope_badge())
                                            .variant(BadgeVariant::Secondary),
                                    ),
                            )
                            .trailing(
                                Button::new(
                                    "settings-close-esc",
                                    if cfg!(any(target_os = "android", target_os = "ios")) {
                                        "Close"
                                    } else {
                                        "ESC"
                                    },
                                )
                                    .icon(Lucide::X)
                                    .variant(ButtonVariant::Outline)
                                    .size(ButtonSize::Sm)
                                    .on_click(move |_, _, cx| {
                                        st_close.update(cx, |s, cx| {
                                            s.settings_open = false;
                                            s.settings_nav_open = false;
                                            s.recording_ptt = false;
                                            s.recording_keybind_id = None;
                                            cx.notify();
                                        });
                                    }),
                            ),
                    )
                    .when(compact_settings, |d| {
                        let st_search_chg = st_sections.clone();
                        let st_search_clear = st_sections.clone();
                        let search_widget = SearchInput::new("settings-search-in")
                            .state(&compact_search)
                            .with_control_size(ControlSize::Sm)
                            .placeholder("Search settings...")
                            .clearable(true)
                            .on_change(move |_, _, cx| {
                                st_search_chg.update(cx, |_, cx| cx.notify());
                            })
                            .on_clear(move |_, cx| {
                                st_search_clear.update(cx, |_, cx| cx.notify());
                            });
                        let mut chips = div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1();
                        for sec in &compact_sections {
                            let sec = *sec;
                            let st_chip = st_sections.clone();
                            chips = chips.child(
                                Button::new(
                                    SharedString::from(format!("set-chip-{sec:?}")),
                                    sec.label(),
                                )
                                .size(ButtonSize::Xs)
                                .variant(if sec == active {
                                    ButtonVariant::Default
                                } else {
                                    ButtonVariant::Outline
                                })
                                .on_click(move |_, _, cx| {
                                    st_chip.update(cx, |st, cx| st.open_settings(sec, cx));
                                }),
                            );
                        }
                        d.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .px_3()
                                .py_2()
                                .bg(p.rail)
                                .border_b_1()
                                .border_color(p.line)
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(search_widget)
                                .child(chips),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .w_full()
                            .min_h_0()
                            .relative()
                            .flex()
                            .flex_col()
                            .child(
                                SmoothScrollViewport::new("settings-body-vp", &scroll_body)
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .p(body_pad)
                                            .flex()
                                            .flex_col()
                                            .gap_5()
                                            .child(body),
                                    ),
                            )
                            .when(compact_settings && nav_open, |d| {
                                d.child(
                                    div()
                                        .id("settings-nav-overlay")
                                        .absolute()
                                        .inset_0()
                                        .flex()
                                        .child(build_sidebar(cx))
                                        .child(
                                            div()
                                                .id("settings-nav-scrim")
                                                .occlude()
                                                .flex_1()
                                                .h_full()
                                                .bg(gpui::black().opacity(0.45))
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    move |_, window, cx| {
                                                        window.prevent_default();
                                                        cx.stop_propagation();
                                                        st_scrim.update(cx, |s, cx| {
                                                            s.settings_nav_open = false;
                                                            cx.notify();
                                                        });
                                                    },
                                                ),
                                        ),
                                )
                            }),
                    ),
            )
            .into_any_element()
    };

    if compact_settings {
        // Full-screen sheet on phone widths through the deferred overlay pass.
        let layer_size = window.viewport_size();
        return div()
            .absolute()
            .size_0()
            .child(
                deferred(
                    anchored()
                        .position(point(px(0.0), px(0.0)))
                        .child(
                            div()
                                .id("settings-sheet-layer")
                                .relative()
                                .w(layer_size.width)
                                .h(layer_size.height)
                                .occlude()
                                .child(panel(window, cx)),
                        ),
                )
                .with_priority(90),
            )
            .into_any_element();
    }

    ModalPortal::new("hushroom-settings-modal")
        .open(true)
        .layout(ModalLayout::Centered)
        // While a shortcut recording waits for its key, Escape is that
        // recording's cancel, not the dialog's close: the portal would
        // swallow it before the window's recorder ever saw it.
        .dismiss_on_escape(!recording_in_app)
        .on_open_change(close_settings)
        .content(move |win, cx| panel(win, cx))
        .into_any_element()
}

/// Helper row for boolean `Switch` preferences in Settings.
pub fn toggle_row(
    id: impl Into<SharedString>,
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    checked: bool,
    p: &HushroomPalette,
    on_change: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> gpui::AnyElement {
    let id = id.into();
    div()
        .w_full()
        .min_w_0()
        .py_1p5()
        .flex()
        .items_center()
        .justify_between()
        .gap_4()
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
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text)
                        .child(title.into()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(p.muted)
                        .child(description.into()),
                ),
        )
        .child(
            Switch::new(id)
                .checked(checked)
                .on_checked_change(on_change),
        )
        .into_any_element()
}

/// A preference this system has no way to act on, shown so people know it
/// isn't theirs to turn on: its switch is off and stays off, and `why` says
/// so, as [`NOT_ON_THIS_SYSTEM`] does.
pub fn unavailable_row(
    id: impl Into<SharedString>,
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    why: &'static str,
    p: &HushroomPalette,
) -> gpui::AnyElement {
    div()
        .w_full()
        .min_w_0()
        .py_1p5()
        .flex()
        .items_center()
        .justify_between()
        .gap_4()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.muted)
                                .child(title.into()),
                        )
                        .child(Badge::new(why).variant(BadgeVariant::Outline)),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(p.muted)
                        .child(description.into()),
                ),
        )
        .child(Switch::new(id.into()).checked(false).disabled(true))
        .into_any_element()
}

/// Hushroom does it on other systems and has no way to on this one yet.
pub const NOT_ON_THIS_SYSTEM: &str = if cfg!(target_os = "macos") {
    "Not on macOS yet"
} else {
    "Not on this system yet"
};

pub fn labeled_field(
    label: impl Into<SharedString>,
    child: impl IntoElement,
    p: &HushroomPalette,
) -> gpui::AnyElement {
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_1p5()
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.secondary)
                .child(label.into()),
        )
        .child(child)
        .into_any_element()
}
