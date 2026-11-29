use std::collections::BTreeSet;

use anthos_core::{is_focus_visible, refine_style, ActiveTheme, StyledExt};
use anthos_icons::Icon;
use anthos_primitives::roving::{move_index, nav_key, NavKey, Orientation};
use anthos_primitives::{child_id, slot_id, Controllable};
use gpui::{div, prelude::*, px, App, IntoElement, KeyDownEvent, RenderOnce, Role, Window};

use crate::toggle::{ToggleSize, ToggleVariant};

use super::ToggleGroup;

impl RenderOnce for ToggleGroup {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let group_disabled = self.disabled;

        let any_explicit = self.items.iter().any(|it| it.is_active.is_some());
        let explicit_single = if !self.multiple && any_explicit {
            Some(self.items.iter().position(|it| it.is_active == Some(true)))
        } else {
            None
        };
        let explicit_multi = if self.multiple && any_explicit {
            Some(
                self.items
                    .iter()
                    .enumerate()
                    .filter_map(|(i, it)| (it.is_active == Some(true)).then_some(i))
                    .collect::<BTreeSet<_>>(),
            )
        } else {
            None
        };

        let single_ctrl = Controllable::new(
            slot_id(&self.id, "single"),
            explicit_single,
            self.default_index,
            window,
            cx,
        );
        let active_single = single_ctrl.get();
        let single_setter = single_ctrl.setter();

        let multi_ctrl = Controllable::new(
            slot_id(&self.id, "multi"),
            explicit_multi,
            self.default_indices,
            window,
            cx,
        );
        let active_multi = multi_ctrl.get();
        let multi_setter = multi_ctrl.setter();

        let focus = self.focus_handle.unwrap_or_else(|| {
            window
                .use_keyed_state(slot_id(&self.id, "focus"), cx, |_, cx| cx.focus_handle())
                .read(cx)
                .clone()
        });
        let is_focused = !group_disabled && is_focus_visible(&focus, window);

        let num_items = self.items.len();
        let disabled_flags: Vec<bool> = self
            .items
            .iter()
            .map(|it| group_disabled || it.disabled)
            .collect();

        let (h, px_pad, icon_sz) = match self.size {
            ToggleSize::Sm => (px(32.0), px(10.0), px(14.0)),
            ToggleSize::Default => (px(36.0), px(12.0), px(15.0)),
            ToggleSize::Lg => (px(40.0), px(16.0), px(16.0)),
        };

        let is_outline = self.variant == ToggleVariant::Outline;
        let is_multiple = self.multiple;
        let on_change = self.on_change;
        let on_multi = self.on_multi_change;
        let group_id = self.id.clone();

        let single_key = single_setter.clone();
        let on_change_key = on_change.clone();

        let mut root = div()
            .id(self.id)
            .role(Role::Group)
            .flex()
            .items_center()
            .rounded(theme.radius_md())
            .when(is_outline, |d| {
                d.border_1().border_color(theme.border).elevation_xs()
            })
            .when(!is_outline, |d| d.gap_1())
            .focus_ring(&theme, is_focused)
            .disabled_style(group_disabled)
            .when(!group_disabled, |d| {
                d.track_focus(&focus)
                    .on_key_down(move |ev: &KeyDownEvent, win, app| {
                        if is_multiple || num_items == 0 {
                            return;
                        }
                        if let Some(intent) = nav_key(&ev.keystroke.key, Orientation::Horizontal) {
                            if matches!(
                                intent,
                                NavKey::Next | NavKey::Prev | NavKey::First | NavKey::Last
                            ) {
                                if let Some(next_idx) = move_index(
                                    active_single,
                                    num_items,
                                    intent,
                                    true,
                                    |i| disabled_flags.get(i).copied().unwrap_or(false),
                                ) {
                                    app.stop_propagation();
                                    single_key(Some(next_idx), app);
                                    if let Some(ref cb) = on_change_key {
                                        cb(next_idx, win, app);
                                    }
                                }
                            }
                        }
                    })
            });

        root = root.children(self.items.into_iter().enumerate().map(|(idx, it)| {
            let item_disabled = group_disabled || it.disabled;
            let is_active = if is_multiple {
                active_multi.contains(&idx)
            } else {
                active_single == Some(idx)
            };
            let is_first = idx == 0;
            let is_last = idx + 1 == num_items;

            let bg = if is_active {
                theme.accent
            } else {
                gpui::transparent_black()
            };
            let fg = if is_active {
                theme.accent_foreground
            } else {
                theme.foreground
            };

            let item_id = child_id(&group_id, "toggle_item", idx);
            let s_set = single_setter.clone();
            let m_set = multi_setter.clone();
            let m_cur = active_multi.clone();
            let cb_s = on_change.clone();
            let cb_m = on_multi.clone();
            let f_click = focus.clone();

            let mut cell = div()
                .id(item_id)
                .flex()
                .items_center()
                .justify_center()
                .gap_1p5()
                .h(h)
                .px(px_pad)
                .bg(bg)
                .text_sm()
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(fg)
                .when(!is_outline, |d| d.rounded(theme.radius_md()))
                .when(is_outline && is_first, |d| {
                    d.rounded_l_inner(theme.radius_md())
                })
                .when(is_outline && is_last, |d| {
                    d.rounded_r_inner(theme.radius_md())
                })
                .when(is_outline && !is_last, |d| {
                    d.border_r_1().border_color(theme.border)
                });

            if item_disabled {
                cell = cell.disabled_style(true).cursor_not_allowed();
            } else {
                cell = cell
                    .hover(move |s| {
                        if is_active {
                            s.bg(theme.accent).text_color(theme.accent_foreground)
                        } else {
                            s.bg(theme.muted).text_color(theme.muted_foreground)
                        }
                    })
                    .on_click(move |_ev, win, app| {
                        win.focus(&f_click, app);
                        if is_multiple {
                            let mut next = m_cur.clone();
                            if !next.remove(&idx) {
                                next.insert(idx);
                            }
                            let vec_out: Vec<usize> = next.iter().copied().collect();
                            m_set(next, app);
                            if let Some(ref cb) = cb_m {
                                cb(vec_out, win, app);
                            }
                        } else {
                            let next = if active_single == Some(idx) && cb_s.is_none() {
                                None
                            } else {
                                Some(idx)
                            };
                            s_set(next, app);
                            if let Some(ref cb) = cb_s {
                                cb(idx, win, app);
                            }
                        }
                    });
            }

            cell.when_some(it.icon, |this, icon| {
                this.child(Icon::new(icon).size(icon_sz).color(fg))
            })
            .when_some(it.label, |this, label| this.child(label))
        }));

        refine_style(root, &self.style)
    }
}
