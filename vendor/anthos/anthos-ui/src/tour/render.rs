use anthos_core::{is_focus_visible, refine_style, ActiveTheme, StyledExt};
use anthos_primitives::{child_id, slot_id, Controllable, ViewportDock};
use gpui::{
    div, prelude::*, px, App, FontWeight, IntoElement, KeyDownEvent, RenderOnce, SharedString,
    Window,
};

use crate::badge::{Badge, BadgeVariant};
use crate::button::{Button, ButtonSize, ButtonVariant};

use super::Tour;

impl RenderOnce for Tour {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let open_state = Controllable::new(
            slot_id(&self.id, "open"),
            self.open,
            self.default_open,
            window,
            cx,
        );
        let step_state = Controllable::new(
            slot_id(&self.id, "step"),
            self.current_step,
            self.default_step,
            window,
            cx,
        );
        let focus = window
            .use_keyed_state(slot_id(&self.id, "focus"), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        let is_focused = is_focus_visible(&focus, window);

        let is_open = open_state.get();
        let total = self.steps.len();
        if !is_open || total == 0 {
            return div().into_any_element();
        }

        let safe_step = step_state.get().min(total - 1);
        let is_last = safe_step + 1 >= total;
        let active_item = self.steps[safe_step].clone();

        let emit_open = open_state.emitter(self.on_open_change);
        let emit_step = step_state.emitter(self.on_step_change);

        let tour_id = self.id.clone();
        let skip_open = emit_open.clone();
        let next_open = emit_open.clone();
        let esc_open = emit_open;
        let prev_step = emit_step.clone();
        let next_step = emit_step.clone();
        let key_step = emit_step.clone();

        let dots = (0..total).map(|idx| {
            let dot_emit = emit_step.clone();
            let is_cur = idx == safe_step;
            let is_done = idx < safe_step;
            div()
                .id(child_id(&tour_id, "dot", idx))
                .h(px(6.0))
                .w(if is_cur { px(16.0) } else { px(6.0) })
                .rounded(theme.radius_full())
                .bg(if is_cur {
                    theme.primary
                } else if is_done {
                    theme.primary.opacity(0.45)
                } else {
                    theme.border
                })
                .on_click(move |_ev, w, app| dot_emit(idx, w, app))
        });

        let dock_opt = self.placement.dock_corner();
        let mut card = div()
            .id(self.id)
            .w(px(380.0))
            .max_w_full()
            .min_w_0()
            .overflow_hidden()
            .flex()
            .flex_col()
            .rounded(theme.radius_xl())
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .track_focus(&focus)
            .focus_ring(&theme, is_focused)
            .on_key_down(move |ev: &KeyDownEvent, win, app| match ev.keystroke.key.as_str() {
                "escape" => {
                    app.stop_propagation();
                    esc_open(false, win, app);
                }
                "left" if safe_step > 0 => {
                    app.stop_propagation();
                    key_step(safe_step - 1, win, app);
                }
                "right" if !is_last => {
                    app.stop_propagation();
                    key_step(safe_step + 1, win, app);
                }
                _ => {}
            })
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .px_4()
                    .pt_4()
                    .pb_2()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        Badge::new(SharedString::from(format!(
                            "Step {} of {}",
                            safe_step + 1,
                            total
                        )))
                        .variant(BadgeVariant::Secondary),
                    )
                    .child(Badge::mono(active_item.target_label)),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .px_4()
                    .pb_3()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child(active_item.title),
                    )
                    .child(
                        div()
                            .text_sm()
                            .line_height(px(20.0))
                            .text_color(theme.muted_foreground)
                            .child(active_item.description),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .rounded_b_inner(theme.radius_xl())
                    .px_4()
                    .py_3()
                    .border_t_1()
                    .border_color(theme.border)
                    .bg(theme.muted.opacity(0.30))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().flex().items_center().gap_1().children(dots))
                            .child(
                                Button::new(slot_id(&tour_id, "skip"), "Skip Tour")
                                    .variant(ButtonVariant::Ghost)
                                    .size(ButtonSize::Xs)
                                    .on_click(move |_ev, w, app| skip_open(false, w, app)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                Button::new(slot_id(&tour_id, "prev"), "Previous")
                                    .variant(ButtonVariant::Outline)
                                    .size(ButtonSize::Xs)
                                    .disabled(safe_step == 0)
                                    .on_click(move |_ev, w, app| {
                                        prev_step(safe_step.saturating_sub(1), w, app);
                                    }),
                            )
                            .child(
                                Button::new(
                                    slot_id(&tour_id, "next"),
                                    if is_last { "Finish" } else { "Next" },
                                )
                                .size(ButtonSize::Xs)
                                .on_click(move |_ev, w, app| {
                                    if is_last {
                                        next_open(false, w, app);
                                    } else {
                                        next_step(safe_step + 1, w, app);
                                    }
                                }),
                            ),
                    ),
            );

        if let Some(corner) = dock_opt {
            card = refine_style(card.occlude().elevation_lg(), &self.style);
            ViewportDock::new(corner, card)
                .inset(self.inset)
                .priority(98)
                .into_any_element()
        } else {
            refine_style(card.elevation_sm(), &self.style).into_any_element()
        }
    }
}
