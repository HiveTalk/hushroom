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
use gpui::{rems, App, Entity, FontWeight, SharedString, Window, div, prelude::*, px};
use hushroom_core::application::Action;

use crate::ui::{
    store::{SettingsSection, HushroomStore},
    theme::HushroomPalette,
};

pub fn render_settings_modal(
    store: &Entity<HushroomStore>,
    window: &mut Window,
    cx: &mut App,
) -> gpui::AnyElement {
    let p = cx.global::<HushroomPalette>().clone();
    let (active, search_input, search_q, signed_in, scroll_nav, scroll_body) = {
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
            s.settings_nav_scroll.clone(),
            s.settings_body_scroll.clone(),
        )
    };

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
                        || sec.scope_badge().to_ascii_lowercase().contains(&search_q))
            })
            .collect();
        if matching.is_empty() {
            continue;
        }
        let mut group = SidebarGroup::new().label(cat_name);
        for sec in matching {
            let is_active = sec == active;
            let st_nav = store.clone();
            group = group.child(
                SidebarMenuButton::new(
                    SharedString::from(format!("set-nav-{:?}", sec)),
                    sec.label(),
                )
                .icon(sec.icon())
                .active(is_active)
                .on_click(move |_, _, cx| {
                    st_nav.update(cx, |st, cx| {
                        st.open_settings(sec, cx);
                    });
                }),
            );
        }
        nav_groups.push(group.into_any_element());
    }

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
    let st_logout = store.clone();
    let st_search = store.clone();
    let st_compact_base = store.clone();

    let matching_for_compact: Vec<SettingsSection> = SettingsSection::all_visible()
        .iter()
        .copied()
        .filter(|sec| {
            search_q.is_empty()
                || sec.label().to_ascii_lowercase().contains(&search_q)
                || sec.scope_badge().to_ascii_lowercase().contains(&search_q)
        })
        .collect();

    ModalPortal::new("hushroom-settings-modal")
        .open(true)
        .layout(ModalLayout::Centered)
        .on_open_change(move |open, _, cx| {
            if !open {
                st_open.update(cx, |s, cx| {
                    s.settings_open = false;
                    s.recording_ptt = false;
                    s.recording_keybind_id = None;
                    cx.notify();
                });
            }
        })
        .content(move |win, cx| {
            let vp_w = f32::from(win.viewport_size().width);
            let compact_settings = vp_w < 720.0;
            let body_pad = if compact_settings {
                cx.theme().space(Space::Lg)
            } else {
                cx.theme().space(Space::Xl)
            };
            let st_s = st_search.clone();
            let st_s_clear = st_search.clone();
            let search_widget = SearchInput::new("settings-search-in")
                .state(&search_input)
                .with_control_size(ControlSize::Sm)
                .placeholder("Search settings...")
                .clearable(true)
                .on_change(move |_, _, cx| {
                    st_s.update(cx, |_, cx| cx.notify());
                })
                .on_clear(move |_, cx| {
                    st_s_clear.update(cx, |_, cx| cx.notify());
                });

            let mut sidebar = Sidebar::new("settings-sidebar")
                .width(248.0)
                .header(
                    SearchInput::new("settings-sidebar-search-in")
                        .state(&search_input)
                        .with_control_size(ControlSize::Sm)
                        .placeholder("Search settings...")
                        .clearable(true)
                        .on_change({
                            let st_s2 = st_search.clone();
                            move |_, _, cx| st_s2.update(cx, |_, cx| cx.notify())
                        })
                        .on_clear({
                            let st_c2 = st_search.clone();
                            move |_, cx| st_c2.update(cx, |_, cx| cx.notify())
                        }),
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
                let st_lo = st_logout.clone();
                // The other identities saved on this device switch in place
                // — a park, not a sign-out — then the picker for a new or
                // imported one.
                #[cfg(feature = "cordn")]
                let switch_menu = {
                    let (can_switch, switchable) = {
                        let s = st_compact_base.read(cx);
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
                            let st_sw = st_compact_base.clone();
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
                        let st_picker = st_compact_base.clone();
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

            let compact_nav_strip = compact_settings.then(|| {
                let mut chips = div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1();
                for sec in matching_for_compact {
                    let st_chip = st_compact_base.clone();
                    chips = chips.child(
                        Button::new(
                            SharedString::from(format!("set-chip-{:?}", sec)),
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
                    .child(chips)
            });

            let mut modal_box = div()
                .w(px(1020.0))
                .max_w_full()
                .h(px(700.0))
                .max_h_full()
                .rounded(p.scaled_radius(rems(0.75)))
                .overflow_hidden()
                .bg(p.chat)
                .border_1()
                .border_color(p.line)
                .shadow_2xl()
                .flex();
            if !compact_settings {
                modal_box = modal_box.child(sidebar);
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
                                    .child(
                                        Icon::new(active.icon()).size(px(16.0)).color(p.accent),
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
                                Button::new("settings-close-esc", "ESC")
                                    .icon(Lucide::X)
                                    .variant(ButtonVariant::Outline)
                                    .size(ButtonSize::Sm)
                                    .on_click(move |_, _, cx| {
                                        st_close.update(cx, |s, cx| {
                                            s.settings_open = false;
                                            s.recording_ptt = false;
                                            s.recording_keybind_id = None;
                                            cx.notify();
                                        });
                                    }),
                            ),
                    )
                    .when_some(compact_nav_strip, |d, strip| d.child(strip))
                    .child(
                        div()
                            .flex_1()
                            .w_full()
                            .min_h_0()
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
                            ),
                    ),
            )
        })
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
