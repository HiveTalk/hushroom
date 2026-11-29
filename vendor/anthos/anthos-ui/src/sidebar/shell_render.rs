//! Desktop animated dual-rail rendering and compact animated slide-over sheet for [`SidebarShell`].

use std::time::Duration;

use anthos_core::{refine_style, ActiveTheme, StyledExt as _};
use anthos_primitives::slot_id;
use gpui::{div, prelude::*, px, App, IntoElement, MouseButton, RenderOnce, Window};

use super::rail::SidebarRail;
use super::shell::SidebarShell;
use super::state::{SidebarCollapsible, SidebarSide, SidebarVariant};

const SIDEBAR_ANIM_MS: u64 = 200;

impl RenderOnce for SidebarShell {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let vp = anthos_base::resolve_viewport(window, cx);
        let is_compact = vp.width_px < self.breakpoint_px;
        let shell_id = self.id;
        let anim_dur = if self.is_resizing {
            Duration::ZERO
        } else {
            Duration::from_millis(SIDEBAR_ANIM_MS)
        };

        if !is_compact {
            let is_inset = self.variant == SidebarVariant::Inset;
            let is_floating = self.variant == SidebarVariant::Floating;
            let extra_float = if is_floating { 16.0 } else { 0.0 };
            let target_w = if self.sidebar.is_none() {
                0.0
            } else {
                match self.collapsible {
                    SidebarCollapsible::None => self.width_px + extra_float,
                    SidebarCollapsible::Offcanvas => {
                        if self.desktop_open {
                            self.width_px + extra_float
                        } else {
                            0.0
                        }
                    }
                    SidebarCollapsible::Icon => {
                        if self.desktop_open {
                            self.width_px + extra_float
                        } else {
                            self.icon_width_px + extra_float
                        }
                    }
                }
            };
            let anim_w = anthos_base::transition(
                slot_id(&shell_id, "sb_w"),
                target_w,
                anim_dur,
                window,
                cx,
            );
            let show_sb_track = anim_w > 0.5 && self.sidebar.is_some();

            let sb_track = show_sb_track.then(|| {
                let sb = self.sidebar.unwrap();
                let offcanvas_left = self.collapsible == SidebarCollapsible::Offcanvas
                    && self.side == SidebarSide::Left;
                div()
                    .h_full()
                    .w(px(anim_w))
                    .flex_shrink_0()
                    .overflow_hidden()
                    .when(!is_floating, |d| d.bg(theme.sidebar))
                    .flex()
                    .when(offcanvas_left, |d| d.justify_end())
                    .child(sb)
            });

            let right_target_w = if self.right_sidebar.is_none() {
                0.0
            } else if self.right_open || self.right_collapsible == SidebarCollapsible::None {
                self.right_width_px
            } else {
                0.0
            };
            let right_anim_w = if self.right_sidebar.is_some() {
                anthos_base::transition(
                    slot_id(&shell_id, "rsb_w"),
                    right_target_w,
                    Duration::from_millis(SIDEBAR_ANIM_MS),
                    window,
                    cx,
                )
            } else {
                0.0
            };
            let right_track = (right_anim_w > 0.5).then(|| {
                let rsb = self.right_sidebar.unwrap();
                div()
                    .h_full()
                    .w(px(right_anim_w))
                    .flex_shrink_0()
                    .overflow_hidden()
                    .bg(theme.sidebar)
                    .flex()
                    .justify_start()
                    .child(rsb)
            });

            let content_el = self.content;
            let main_inner = if is_inset {
                div()
                    .flex_1()
                    .size_full()
                    .min_w_0()
                    .min_h_0()
                    .rounded(theme.radius_xl())
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.background)
                    .elevation_xs()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(content_el)
                    .into_any_element()
            } else {
                content_el
            };

            let main_pane = div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .overflow_hidden()
                .flex()
                .flex_col()
                .when(is_inset, |d| {
                    d.p_2()
                        .when(show_sb_track && self.side == SidebarSide::Left, |d| d.pl_0())
                        .when(show_sb_track && self.side == SidebarSide::Right, |d| d.pr_0())
                })
                .child(main_inner);

            let rail_el = (self.show_rail
                && !is_floating
                && self.collapsible != SidebarCollapsible::None)
                .then(|| {
                    let mut r = SidebarRail::new(slot_id(&shell_id, "rail"));
                    if let Some(cb) = self.on_desktop_toggle {
                        r = r.on_toggle(move |win, app| cb(win, app));
                    }
                    if self.rail_resizable
                        && let Some(cb) = self.on_desktop_resize
                    {
                        r = r.on_resize(move |dx, win, app| cb(dx, win, app));
                    }
                    if self.rail_resizable
                        && let Some(cb) = self.on_desktop_drag_state
                    {
                        r = r.on_drag_state(move |drag, win, app| cb(drag, win, app));
                    }
                    r
                });

            let mut root = div()
                .id(shell_id)
                .size_full()
                .min_w_0()
                .min_h_0()
                .overflow_hidden()
                .when(is_inset || is_floating, |d| d.bg(theme.sidebar))
                .flex();

            if self.side == SidebarSide::Left {
                root = root.children(sb_track).children(rail_el).child(main_pane);
            } else {
                root = root.child(main_pane).children(rail_el).children(sb_track);
            }
            if let Some(rt) = right_track {
                root = root.child(rt);
            }

            return refine_style(root, &self.style);
        }

        let max_drawer_w = (vp.width_px - 44.0).clamp(200.0, 320.0);
        let mob_p = anthos_base::transition(
            slot_id(&shell_id, "mob_p"),
            if self.mobile_open { 1.0 } else { 0.0 },
            Duration::from_millis(SIDEBAR_ANIM_MS),
            window,
            cx,
        );
        let on_close = self.on_mobile_close;
        let show_drawer = (mob_p > 0.01).then_some(self.sidebar).flatten();

        let root = div()
            .id(shell_id.clone())
            .relative()
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(self.content),
            )
            .when_some(show_drawer, |d, sb| {
                let drawer_w = (max_drawer_w * mob_p).max(1.0);
                d.child(
                    div()
                        .id(slot_id(&shell_id, "backdrop"))
                        .occlude()
                        .on_scroll(|_, _, cx| cx.stop_propagation())
                        .on_mouse_down(MouseButton::Left, move |_, win, app| {
                            app.stop_propagation();
                            if let Some(ref cb) = on_close {
                                cb(win, app);
                            }
                        })
                        .absolute()
                        .inset_0()
                        .bg(gpui::black().opacity(0.45 * mob_p))
                        .flex()
                        .when(self.side == SidebarSide::Right, |d| d.justify_end())
                        .child(
                            div()
                                .id(slot_id(&shell_id, "drawer"))
                                .occlude()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_scroll(|_, _, cx| cx.stop_propagation())
                                .h_full()
                                .w(px(drawer_w))
                                .overflow_hidden()
                                .bg(theme.sidebar)
                                .elevation_lg()
                                .flex()
                                .when(self.side == SidebarSide::Left, |d| d.justify_end())
                                .child(sb),
                        ),
                )
            });

        refine_style(root, &self.style)
    }
}
