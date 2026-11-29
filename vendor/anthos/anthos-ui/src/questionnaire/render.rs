use anthos_core::{is_focus_visible, refine_style, ActiveTheme, StyledExt};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{child_id, slot_id, Controllable};
use gpui::{
    div, prelude::*, px, App, FontWeight, IntoElement, KeyDownEvent, RenderOnce, SharedString,
    Window,
};

use crate::button::{Button, ButtonSize, ButtonVariant};
use crate::kbd::Kbd;

use super::Questionnaire;

impl RenderOnce for Questionnaire {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let sel_state = Controllable::new(
            slot_id(&self.id, "sel"),
            self.selected,
            self.default_selected,
            window,
            cx,
        );
        let cur_sel = sel_state.get();
        let emit_sel = sel_state.emitter(self.on_selection_change);

        let done_state = window.use_keyed_state(slot_id(&self.id, "done"), cx, |_, _| false);
        let is_done = self.submitted || *done_state.read(cx);
        let locked = is_done || self.disabled;

        let focus = window
            .use_keyed_state(slot_id(&self.id, "focus"), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        let is_focused = is_focus_visible(&focus, window);

        let multi = self.multi_select;
        let opt_count = self.options.len();

        let option_rows: Vec<gpui::AnyElement> = self
            .options
            .into_iter()
            .enumerate()
            .map(|(idx, opt)| {
                let is_selected = cur_sel.contains(&idx);
                let cur_clone = cur_sel.clone();
                let emit_click = emit_sel.clone();
                let row_id = child_id(&self.id, "q_opt", idx);

                let indicator = if multi {
                    div()
                        .mt_0p5()
                        .size(px(16.0))
                        .flex_shrink_0()
                        .rounded(theme.radius_xs())
                        .border_1()
                        .border_color(if is_selected {
                            theme.primary
                        } else {
                            theme.input
                        })
                        .bg(if is_selected {
                            theme.primary
                        } else {
                            gpui::transparent_black()
                        })
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(is_selected, |d| {
                            d.child(
                                Icon::new(Lucide::Check)
                                    .size(px(11.0))
                                    .color(theme.primary_foreground),
                            )
                        })
                } else {
                    div()
                        .mt_0p5()
                        .size(px(16.0))
                        .flex_shrink_0()
                        .rounded(theme.radius_full())
                        .border_1()
                        .border_color(if is_selected {
                            theme.primary
                        } else {
                            theme.input
                        })
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(is_selected, |d| {
                            d.child(
                                div()
                                    .size(px(8.0))
                                    .rounded(theme.radius_full())
                                    .bg(theme.primary),
                            )
                        })
                };

                let mut row = div()
                    .id(row_id)
                    .w_full()
                    .min_w_0()
                    .px_3p5()
                    .py_2p5()
                    .rounded(theme.radius_md())
                    .border_1()
                    .border_color(if is_selected {
                        theme.primary.opacity(0.75)
                    } else {
                        theme.border
                    })
                    .bg(if is_selected {
                        theme.primary.opacity(0.10)
                    } else {
                        theme.background.opacity(0.5)
                    })
                    .flex()
                    .items_start()
                    .justify_between()
                    .gap_3();

                if !locked {
                    row = row
                        .hover(|s| s.bg(theme.accent.opacity(0.45)))
                        .on_click(move |_, win, app| {
                            let mut next = cur_clone.clone();
                            if multi {
                                if let Some(pos) = next.iter().position(|&i| i == idx) {
                                    next.remove(pos);
                                } else {
                                    next.push(idx);
                                    next.sort_unstable();
                                }
                            } else {
                                next = vec![idx];
                            }
                            emit_click(next, win, app);
                        });
                } else {
                    row = row.cursor_not_allowed();
                }

                row.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_start()
                        .gap_2p5()
                        .child(indicator)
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
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(theme.foreground)
                                                .child(opt.label),
                                        )
                                        .when(opt.recommended, |d| {
                                            d.child(
                                                div()
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded(theme.radius_xs())
                                                    .bg(theme.primary.opacity(0.15))
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(theme.primary)
                                                    .child("Recommended"),
                                            )
                                        }),
                                )
                                .children(opt.description.map(|desc| {
                                    div()
                                        .text_xs()
                                        .line_height(px(18.0))
                                        .text_color(theme.muted_foreground)
                                        .child(desc)
                                })),
                        ),
                )
                .child(div().flex_shrink_0().child(Kbd::new(format!("{}", idx + 1))))
                .into_any_element()
            })
            .collect();

        let sel_submit = cur_sel.clone();
        let on_sub = self.on_submit;
        let done_sub = done_state.clone();
        let sub_btn_id = slot_id(&self.id, "submit");
        let skip_btn_id = slot_id(&self.id, "skip");

        let footer = div()
            .w_full()
            .px_4()
            .py_2p5()
            .border_t_1()
            .border_color(theme.border)
            .bg(theme.muted.opacity(0.30))
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(if is_done {
                        SharedString::from("Response recorded")
                    } else if multi {
                        SharedString::from(format!(
                            "{} selected · Keys 1–{opt_count}",
                            cur_sel.len()
                        ))
                    } else {
                        SharedString::from(format!("Single choice · Keys 1–{opt_count}"))
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .children(self.on_skip.filter(|_| !locked).map(|skip_cb| {
                        Button::new(skip_btn_id, "Skip")
                            .size(ButtonSize::Sm)
                            .variant(ButtonVariant::Ghost)
                            .on_click(move |_, win, app| skip_cb(win, app))
                    }))
                    .child(
                        Button::new(
                            sub_btn_id,
                            if is_done {
                                SharedString::from("Confirmed")
                            } else {
                                self.submit_label
                            },
                        )
                        .size(ButtonSize::Sm)
                        .disabled(locked || sel_submit.is_empty())
                        .icon(if is_done {
                            Lucide::Check
                        } else {
                            Lucide::ArrowRight
                        })
                        .on_click(move |_, win, app| {
                            done_sub.update(app, |v, app| {
                                *v = true;
                                app.notify();
                            });
                            if let Some(ref cb) = on_sub {
                                cb(sel_submit.clone(), win, app);
                            }
                        }),
                    ),
            );

        let cur_key_sel = cur_sel;
        let emit_key = emit_sel;
        let disabled = self.disabled;

        let root = div()
            .id(self.id)
            .w_full()
            .min_w_0()
            .rounded(theme.radius_xl())
            .border_1()
            .border_color(theme.border)
            .bg(theme.card)
            .elevation_xs()
            .overflow_hidden()
            .disabled_style(disabled)
            .focus_ring(&theme, is_focused && !disabled)
            .when(!disabled, |d| {
                d.track_focus(&focus).on_key_down(move |ev: &KeyDownEvent, win, app| {
                    if locked || opt_count == 0 {
                        return;
                    }
                    let k = ev.keystroke.key.as_str();
                    if k.len() == 1 {
                        if let Some(d) = k.chars().next().and_then(|c| c.to_digit(10)) {
                            let idx = (d as usize).wrapping_sub(1);
                            if idx < opt_count {
                                app.stop_propagation();
                                let mut next = cur_key_sel.clone();
                                if multi {
                                    if let Some(pos) = next.iter().position(|&i| i == idx) {
                                        next.remove(pos);
                                    } else {
                                        next.push(idx);
                                        next.sort_unstable();
                                    }
                                } else {
                                    next = vec![idx];
                                }
                                emit_key(next, win, app);
                            }
                        }
                    }
                })
            })
            .flex()
            .flex_col()
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .children(self.step_label.map(|step| {
                                div()
                                    .text_xs()
                                    .font_family(theme.font_mono.clone())
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.primary)
                                    .child(step)
                            }))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.foreground)
                                    .child(self.question),
                            )
                            .children(self.subtitle.map(|sub| {
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(sub)
                            })),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .children(option_rows),
                    ),
            )
            .child(footer);

        refine_style(root, &self.style)
    }
}
