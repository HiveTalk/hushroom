use std::sync::Arc;

use anthos_core::{
    is_focus_visible, motion, refine_style, shadow_xs, ActiveTheme, Space, StyledExt, WidgetStatus,
};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::roving::{move_index, nav_key, typeahead, NavKey, Orientation};
use anthos_primitives::{child_id, slot_id, Align, Controllable, Popper, Side, TransitionExt};
use gpui::{
    canvas, div, prelude::*, px, App, CursorStyle, IntoElement, KeyDownEvent, MouseButton,
    RenderOnce, Role, SharedString, Window,
};

use super::Select;

impl RenderOnce for Select {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();

        let open_ctrl = Controllable::new(
            slot_id(&self.id, "open"),
            self.is_open,
            false,
            window,
            cx,
        );
        let is_open = open_ctrl.get();
        let open_setter = open_ctrl.setter();

        let value_idx = self.value.as_ref().map(|v| {
            self.options.iter().position(|o| &o.value == v)
        });
        let controlled_idx = self.selected_index.or(value_idx);
        let default_idx = self.default_selected.or_else(|| {
            self.default_value
                .as_ref()
                .and_then(|v| self.options.iter().position(|o| &o.value == v))
        });

        let sel_ctrl = Controllable::new(
            slot_id(&self.id, "selected"),
            controlled_idx,
            default_idx,
            window,
            cx,
        );
        let selected_idx = sel_ctrl.get();
        let sel_setter = sel_ctrl.setter();
        let option_values: Vec<SharedString> =
            self.options.iter().map(|o| o.value.clone()).collect();
        let on_select_raw = self.on_select;
        let on_change_raw = self.on_change;
        let emit_pick: Arc<dyn Fn(usize, &mut Window, &mut App) + 'static> = {
            let setter = sel_setter.clone();
            Arc::new(move |idx: usize, win: &mut Window, app: &mut App| {
                setter(Some(idx), app);
                if let Some(ref cb) = on_select_raw {
                    cb(idx, win, app);
                }
                if let Some(ref cb) = on_change_raw
                    && let Some(val) = option_values.get(idx)
                {
                    cb(val.clone(), win, app);
                }
            })
        };

        let on_toggle = self.on_toggle;
        let on_close = self.on_close.or_else(|| on_toggle.clone());
        let on_open_ext = self.on_open_change;

        let set_open: Arc<dyn Fn(bool, &mut Window, &mut App) + 'static> = {
            let setter = open_setter.clone();
            Arc::new(move |next: bool, win: &mut Window, app: &mut App| {
                setter(next, app);
                if let Some(ref cb) = on_open_ext {
                    cb(next, win, app);
                }
                if next {
                    if let Some(ref t) = on_toggle {
                        t(win, app);
                    }
                } else if let Some(ref c) = on_close {
                    c(win, app);
                }
            })
        };

        let display_label = selected_idx
            .and_then(|idx| self.options.get(idx))
            .map(|opt| opt.label.clone())
            .unwrap_or(self.placeholder);
        let text_color = if selected_idx.is_some() {
            theme.foreground
        } else {
            theme.muted_foreground
        };

        let width_state = window.use_keyed_state(
            slot_id(&self.id, "trigger_width"),
            cx,
            |_, _| px(180.0),
        );
        let menu_width = *width_state.read(cx);

        let focus = window
            .use_keyed_state(slot_id(&self.id, "focus"), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        let is_focused = !self.disabled && is_focus_visible(&focus, window);

        let chevron_icon = if is_open {
            Lucide::ChevronUp
        } else {
            Lucide::ChevronDown
        };

        let trigger_h = px(self.size.height_px());
        let trigger_font = px(self.size.font_px());
        let trigger_px = px(self.size.pad_x_px());

        let status = WidgetStatus::idle()
            .disabled(self.disabled)
            .open(is_open && !self.disabled)
            .focused(is_focused);

        let border_target = if status.open {
            theme.ring
        } else {
            theme.effective_border()
        };
        let trigger_anim_id = slot_id(&self.id, "trigger_anim");

        let mut trigger = div()
            .id(slot_id(&self.id, "trigger"))
            .role(Role::ComboBox)
            .aria_expanded(status.open)
            .relative()
            .flex()
            .items_center()
            .justify_between()
            .gap(theme.space(Space::Sm))
            .h(trigger_h)
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .px(trigger_px)
            .rounded(theme.control_radius(theme.radius_md()))
            .border_1()
            .bg(theme.input_surface())
            .when(theme.profile.shadow_strength() > 0.0, |d| {
                d.shadow(shadow_xs())
            })
            .focus_ring(&theme, status.focused || status.open)
            .disabled_style(status.is_disabled())
            .child({
                let width_state = width_state.clone();
                canvas(
                    move |bounds, _window, cx| {
                        let w = bounds.size.width;
                        if w > px(1.0) && (w - *width_state.read(cx)).abs() > px(0.5) {
                            width_state.update(cx, |stored, _| *stored = w);
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0()
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .whitespace_nowrap()
                    .text_size(trigger_font)
                    .text_color(text_color)
                    .child(display_label),
            )
            .child(
                div().flex_shrink_0().child(
                    Icon::new(chevron_icon)
                        .size(px(16.0))
                        .color(theme.muted_foreground),
                ),
            );

        if self.disabled {
            trigger = trigger.cursor_not_allowed();
        } else {
            let toggle_mouse = set_open.clone();
            let toggle_key = set_open.clone();
            let next_open = !is_open;
            trigger = trigger
                .track_focus(&focus)
                .hover(|s| s.bg(theme.input_surface_hover()))
                .on_mouse_down(MouseButton::Left, move |_ev, win, app| {
                    app.stop_propagation();
                    toggle_mouse(next_open, win, app);
                })
                .on_key_down(move |ev: &KeyDownEvent, win, app| {
                    let k = ev.keystroke.key.as_str();
                    if k == "enter" || k == "space" || k == "down" {
                        app.stop_propagation();
                        toggle_key(true, win, app);
                    }
                });
        }

        let select_id = self.id.clone();
        let options = self.options;
        let close_on_pick = set_open.clone();
        let trigger_animated =
            trigger.with_transition(trigger_anim_id, border_target, motion::fast(), |d, c| {
                d.border_color(c)
            });

        let root = div()
            .w_full()
            .min_w_0()
            .child(
                Popper::new(self.id)
                    .full_width(true)
                    .open(is_open && !self.disabled)
                    .side(Side::Bottom)
                    .align(Align::Start)
                    .side_offset(px(4.0))
                    .priority(60)
                    .on_open_change_arc(Some(set_open))
                    .trigger(div().w_full().min_w_0().child(trigger_animated))
                    .content(move |win, _app| {
                        let num_options = options.len();
                        let disabled_flags: Vec<bool> = options.iter().map(|o| o.disabled).collect();
                        let labels: Vec<String> =
                            options.iter().map(|o| o.label.to_string()).collect();
                        let pick_k = emit_pick.clone();
                        let close_k = close_on_pick.clone();
                        let max_vp_w = (win.viewport_size().width - px(24.0)).max(px(140.0));
                        let resolved_w = menu_width.max(px(168.0)).min(max_vp_w);

                        div()
                            .id(slot_id(&select_id, "menu-scroll"))
                            .role(Role::ListBox)
                            .w(resolved_w)
                            .max_h(px(300.0))
                            .overflow_y_scroll()
                            .on_scroll(|_, _, cx| cx.stop_propagation())
                            .flex()
                            .flex_col()
                            .p_1()
                            .gap_0p5()
                            .surface_popover(&theme)
                            .on_key_down(move |ev: &KeyDownEvent, win, app| {
                                if let Some(intent) =
                                    nav_key(&ev.keystroke.key, Orientation::Vertical)
                                {
                                    match intent {
                                        NavKey::Next
                                        | NavKey::Prev
                                        | NavKey::First
                                        | NavKey::Last => {
                                            if let Some(new_idx) = move_index(
                                                selected_idx,
                                                num_options,
                                                intent,
                                                true,
                                                |i| disabled_flags.get(i).copied().unwrap_or(false),
                                            ) {
                                                app.stop_propagation();
                                                pick_k(new_idx, win, app);
                                            }
                                        }
                                        NavKey::Activate => {
                                            app.stop_propagation();
                                            close_k(false, win, app);
                                        }
                                    }
                                } else if ev.keystroke.key.chars().count() == 1 {
                                    let refs: Vec<&str> =
                                        labels.iter().map(|s| s.as_str()).collect();
                                    if let Some(found) =
                                        typeahead(&refs, selected_idx, &ev.keystroke.key)
                                    {
                                        if !disabled_flags.get(found).copied().unwrap_or(false) {
                                            pick_k(found, win, app);
                                        }
                                    }
                                }
                            })
                            .children(options.into_iter().enumerate().map(|(idx, opt)| {
                                let is_item_selected = selected_idx == Some(idx);
                                let pick_click = emit_pick.clone();
                                let close_fn = close_on_pick.clone();
                                let item_id = child_id(&select_id, "opt", idx);

                                div()
                                    .id(item_id)
                                    .role(Role::ListBoxOption)
                                    .aria_selected(is_item_selected)
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .px_2p5()
                                    .py_1p5()
                                    .rounded(theme.control_radius(theme.radius_sm()))
                                    .when(!opt.disabled, |d| {
                                        d.hover(|s| {
                                                s.bg(theme.accent)
                                                    .text_color(theme.accent_foreground)
                                            })
                                            .on_click(move |_ev, window, app| {
                                                pick_click(idx, window, app);
                                                close_fn(false, window, app);
                                            })
                                    })
                                    .when(opt.disabled, |d| {
                                        d.opacity(0.45).cursor(CursorStyle::OperationNotAllowed)
                                    })
                                    .when(is_item_selected, |d| {
                                        d.bg(theme.accent).text_color(theme.accent_foreground)
                                    })
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .whitespace_nowrap()
                                            .text_sm()
                                            .child(opt.label),
                                    )
                                    .when(is_item_selected, |d| {
                                        d.child(
                                            div().flex_shrink_0().child(
                                                Icon::new(Lucide::Check)
                                                    .size(px(14.0))
                                                    .color(theme.foreground),
                                            ),
                                        )
                                    })
                            }))
                    }),
            );

        refine_style(root, &self.style)
    }
}
