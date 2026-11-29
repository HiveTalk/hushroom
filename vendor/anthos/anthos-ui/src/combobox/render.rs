use anthos_core::{refine_style, ActiveTheme, StyledExt};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::roving::{move_index, nav_key, NavKey, Orientation};
use anthos_primitives::{child_id, slot_id, Align, Controllable, Popper, Side};
use anthos_text::Input;
use gpui::{
    canvas, div, prelude::*, px, App, CursorStyle, IntoElement, KeyDownEvent, MouseButton,
    RenderOnce, SharedString, Window,
};

use super::{Combobox, ComboboxItem};

impl RenderOnce for Combobox {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let disabled = self.disabled;

        let open_ctrl = Controllable::new(
            slot_id(&self.id, "open"),
            self.is_open,
            false,
            window,
            cx,
        );
        let is_open = open_ctrl.get() && !disabled;
        let emit_open = open_ctrl.emitter(self.on_toggle);

        let sel_ctrl = Controllable::new(
            slot_id(&self.id, "selected"),
            self.selected,
            self.default_selected,
            window,
            cx,
        );
        let selected_val = sel_ctrl.get();
        let sel_setter = sel_ctrl.setter();

        let search_state = window.use_keyed_state(
            slot_id(&self.id, "query"),
            cx,
            |_, _| String::new(),
        );
        let query = search_state.read(cx).clone();

        let width_state = window.use_keyed_state(
            slot_id(&self.id, "trigger_width"),
            cx,
            |_, _| px(240.0),
        );
        let menu_width = *width_state.read(cx);

        let hi_state = window.use_keyed_state(slot_id(&self.id, "hi"), cx, |_, _| Some(0usize));
        let hi_idx = *hi_state.read(cx);

        let display_label = if let Some(ref sel) = selected_val {
            self.items
                .iter()
                .find(|it| it.value == *sel)
                .map(|it| it.label.clone())
                .unwrap_or_else(|| self.placeholder.clone())
        } else {
            self.placeholder.clone()
        };

        let has_selection = selected_val.is_some();
        let next_open = !is_open;
        let emit_trigger = emit_open.clone();
        let search_clear = search_state.clone();
        let hi_reset = hi_state.clone();

        let h_px = px(self.size.height_px());
        let font_px = px(self.size.font_px());
        let pad_x = px(self.size.pad_x_px());

        let trigger = div()
            .id(slot_id(&self.id, "trigger"))
            .relative()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .w(px(240.0))
            .max_w_full()
            .min_w_0()
            .overflow_hidden()
            .h(h_px)
            .px(pad_x)
            .rounded(theme.radius_md())
            .border_1()
            .border_color(theme.input_border())
            .bg(theme.input_surface())
            .elevation_xs()
            .disabled_style(disabled)
            .text_size(font_px)
            .text_color(if has_selection {
                theme.foreground
            } else {
                theme.muted_foreground
            })
            .child({
                let ws = width_state;
                canvas(
                    move |bounds, _win, cx| {
                        let w = bounds.size.width;
                        if w > px(1.0) && (w - *ws.read(cx)).abs() > px(0.5) {
                            ws.update(cx, |stored, _| *stored = w);
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0()
            })
            .when(!disabled, |d| {
                d.hover(|s| s.bg(theme.input_surface_hover()).text_color(theme.accent_foreground))
                    .on_mouse_down(MouseButton::Left, move |_ev, window, cx| {
                        cx.stop_propagation();
                        if next_open {
                            search_clear.update(cx, |q, _| q.clear());
                            hi_reset.update(cx, |h, _| *h = Some(0));
                        }
                        emit_trigger(next_open, window, cx);
                    })
            })
            .when(disabled, |d| d.cursor(CursorStyle::OperationNotAllowed))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .whitespace_nowrap()
                    .child(display_label),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(theme.muted_foreground)
                    .child(Icon::new(Lucide::ChevronsUpDown).size(px(14.0))),
            );

        let combo_id = self.id.clone();
        let items = self.items;
        let on_select = self.on_select;
        let search_placeholder = self.search_placeholder;
        let empty_text = self.empty_text;
        let close_on_pick = emit_open.clone();

        let root = Popper::new(self.id)
            .open(is_open)
            .side(Side::Bottom)
            .align(Align::Start)
            .side_offset(px(4.0))
            .priority(65)
            .on_open_change_arc(Some(emit_open))
            .trigger(trigger)
            .content(move |win, _app| {
                let q_lower = query.trim().to_lowercase();
                let filtered: Vec<(usize, ComboboxItem)> = items
                    .into_iter()
                    .enumerate()
                    .filter(|(_, it)| {
                        q_lower.is_empty()
                            || it.label.to_lowercase().contains(&q_lower)
                            || it.value.to_lowercase().contains(&q_lower)
                    })
                    .collect();

                let max_vp_w = (win.viewport_size().width - px(24.0)).max(px(180.0));
                let pop_w = menu_width.max(px(220.0)).min(max_vp_w);

                let s_state = search_state.clone();
                let hi_for_input = hi_state.clone();
                let input_id = slot_id(&combo_id, "search_input");
                let search_header = div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2p5()
                    .py_1()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        Icon::new(Lucide::Search)
                            .size(px(14.0))
                            .color(theme.muted_foreground),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(input_id)
                                .value(query)
                                .chromeless(true)
                                .placeholder(search_placeholder)
                                .on_change(move |val, _w, cx| {
                                    s_state.update(cx, |q, cx| {
                                        *q = val;
                                        cx.notify();
                                    });
                                    hi_for_input.update(cx, |h, _| *h = Some(0));
                                }),
                        ),
                    );

                let num_filtered = filtered.len();
                let disabled_flags: Vec<bool> = filtered.iter().map(|(_, it)| it.disabled).collect();
                let filtered_vals: Vec<SharedString> =
                    filtered.iter().map(|(_, it)| it.value.clone()).collect();
                let sel_set_k = sel_setter.clone();
                let sel_cb_k = on_select.clone();
                let close_k = close_on_pick.clone();
                let hi_k = hi_state.clone();

                let mut list_div = div().flex().flex_col().gap_0p5().p_1();
                if filtered.is_empty() {
                    list_div = list_div.child(
                        div()
                            .py_6()
                            .text_center()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(empty_text),
                    );
                } else {
                    for (pos, (idx, item)) in filtered.into_iter().enumerate() {
                        let is_checked = selected_val.as_ref() == Some(&item.value);
                        let is_hi = hi_idx == Some(pos);
                        let item_val = item.value.clone();
                        let item_id = child_id(&combo_id, "item", idx);
                        let sel_set = sel_setter.clone();
                        let sel_cb = on_select.clone();
                        let close_cb = close_on_pick.clone();

                        list_div = list_div.child(
                            div()
                                .id(item_id)
                                .flex()
                                .items_center()
                                .justify_between()
                                .px_2()
                                .py_1p5()
                                .rounded(theme.radius_sm())
                                .text_sm()
                                .when(is_hi, |d| d.bg(theme.accent).text_color(theme.accent_foreground))
                                .when(!item.disabled, |d| {
                                    d.hover(|s| s.bg(theme.accent).text_color(theme.accent_foreground))
                                        .on_click(move |_ev, win, app| {
                                            let next_sel = if is_checked {
                                                SharedString::default()
                                            } else {
                                                item_val.clone()
                                            };
                                            sel_set(
                                                if next_sel.is_empty() {
                                                    None
                                                } else {
                                                    Some(next_sel.clone())
                                                },
                                                app,
                                            );
                                            if let Some(ref cb) = sel_cb {
                                                cb(next_sel, win, app);
                                            }
                                            close_cb(false, win, app);
                                        })
                                })
                                .when(item.disabled, |d| {
                                    d.opacity(0.45).cursor(CursorStyle::OperationNotAllowed)
                                })
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .whitespace_nowrap()
                                        .child(item.label),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .size(px(16.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .when(is_checked, |d| {
                                            d.child(
                                                Icon::new(Lucide::Check)
                                                    .size(px(14.0))
                                                    .color(theme.foreground),
                                            )
                                        }),
                                ),
                        );
                    }
                }

                div()
                    .w(pop_w)
                    .max_h(px(280.0))
                    .overflow_hidden()
                    .surface_popover(&theme)
                    .on_key_down(move |ev: &KeyDownEvent, win, app| {
                        if let Some(intent) = nav_key(&ev.keystroke.key, Orientation::Vertical) {
                            match intent {
                                NavKey::Next | NavKey::Prev | NavKey::First | NavKey::Last => {
                                    if let Some(next_pos) = move_index(
                                        hi_idx,
                                        num_filtered,
                                        intent,
                                        true,
                                        |i| disabled_flags.get(i).copied().unwrap_or(false),
                                    ) {
                                        app.stop_propagation();
                                        hi_k.update(app, |h, cx| {
                                            *h = Some(next_pos);
                                            cx.notify();
                                        });
                                    }
                                }
                                NavKey::Activate => {
                                    if let Some(pos) = hi_idx {
                                        if let Some(val) = filtered_vals.get(pos) {
                                            if !disabled_flags.get(pos).copied().unwrap_or(false) {
                                                app.stop_propagation();
                                                sel_set_k(Some(val.clone()), app);
                                                if let Some(ref cb) = sel_cb_k {
                                                    cb(val.clone(), win, app);
                                                }
                                                close_k(false, win, app);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    })
                    .child(search_header)
                    .child(
                        div()
                            .id(slot_id(&combo_id, "menu-scroll"))
                            .max_h(px(232.0))
                            .overflow_y_scroll()
                            .on_scroll(|_, _, cx| cx.stop_propagation())
                            .child(list_div),
                    )
            });

        refine_style(div().child(root), &self.style)
    }
}
