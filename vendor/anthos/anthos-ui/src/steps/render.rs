use anthos_core::{is_focus_visible, refine_style, ActiveTheme, StyledExt};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{
    child_id,
    roving::{move_index, nav_key, NavKey, Orientation},
    slot_id, Controllable,
};
use gpui::{
    div, prelude::*, px, App, FontWeight, IntoElement, KeyDownEvent, RenderOnce, SharedString,
    Window,
};

use super::{resolve_step_status, StepStatus, Steps, StepsOrientation};

impl RenderOnce for Steps {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let total = self.steps.len();
        let state = Controllable::new(
            slot_id(&self.id, "current"),
            self.current,
            self.default_current,
            window,
            cx,
        );
        let current = state.get();
        let emit = state.emitter(self.on_select);
        let focus = window
            .use_keyed_state(slot_id(&self.id, "focus"), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        let is_focused = is_focus_visible(&focus, window);
        let disabled = self.disabled;
        let is_vertical = self.orientation == StepsOrientation::Vertical;

        let roving_orient = if is_vertical {
            Orientation::Vertical
        } else {
            Orientation::Horizontal
        };
        let emit_key = emit.clone();
        let parent_id = self.id.clone();

        let children = self.steps.into_iter().enumerate().map(|(idx, item)| {
            let status = resolve_step_status(idx, current, item.status);
            let is_last = idx + 1 >= total;

            let (circle_bg, circle_border, circle_fg, title_fg) = match status {
                StepStatus::Completed => (
                    theme.primary,
                    theme.primary,
                    theme.primary_foreground,
                    theme.foreground,
                ),
                StepStatus::Current => (
                    theme.primary.opacity(0.12),
                    theme.primary,
                    theme.primary,
                    theme.foreground,
                ),
                StepStatus::Upcoming => (
                    theme.muted.opacity(0.45),
                    theme.border,
                    theme.muted_foreground,
                    theme.muted_foreground,
                ),
                StepStatus::Error => (
                    theme.destructive.opacity(0.12),
                    theme.destructive,
                    theme.destructive,
                    theme.destructive,
                ),
            };

            let badge_inner = match status {
                StepStatus::Completed => Icon::new(Lucide::Check)
                    .size(px(15.0))
                    .color(circle_fg)
                    .into_any_element(),
                StepStatus::Error => Icon::new(item.icon.unwrap_or(Lucide::AlertCircle))
                    .size(px(15.0))
                    .color(circle_fg)
                    .into_any_element(),
                StepStatus::Current | StepStatus::Upcoming => {
                    if let Some(ic) = item.icon {
                        Icon::new(ic).size(px(15.0)).color(circle_fg).into_any_element()
                    } else {
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(circle_fg)
                            .child(SharedString::from(format!("{}", idx + 1)))
                            .into_any_element()
                    }
                }
            };

            let emit_click = emit.clone();
            let circle = div()
                .id(child_id(&parent_id, "step", idx))
                .size(px(32.0))
                .flex_shrink_0()
                .rounded(theme.radius_full())
                .border_1()
                .border_color(circle_border)
                .bg(circle_bg)
                .flex()
                .items_center()
                .justify_center()
                .when(!disabled, |d| {
                    d
                        .hover(|s| s.border_color(theme.primary))
                        .on_click(move |_ev, win, app| {
                            emit_click(idx, win, app);
                        })
                })
                .child(badge_inner);

            let connector_color = if status == StepStatus::Completed {
                theme.primary
            } else {
                theme.border
            };

            if is_vertical {
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_stretch()
                    .gap_3()
                    .child(
                        div()
                            .w(px(32.0))
                            .flex_shrink_0()
                            .flex()
                            .flex_col()
                            .items_center()
                            .child(circle)
                            .when(!is_last, |d| {
                                d.child(
                                    div()
                                        .w(px(1.0))
                                        .flex_1()
                                        .min_h(px(24.0))
                                        .my_1()
                                        .bg(connector_color),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .pt_1()
                            .pb(if is_last { px(0.0) } else { px(18.0) })
                            .gap_0p5()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(title_fg)
                                    .child(item.title),
                            )
                            .children(item.description.map(|desc| {
                                div()
                                    .text_xs()
                                    .line_height(px(18.0))
                                    .text_color(theme.muted_foreground)
                                    .child(desc)
                            })),
                    )
                    .into_any_element()
            } else {
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(circle)
                            .when(!is_last, |d| {
                                d.child(
                                    div()
                                        .flex_1()
                                        .min_w(px(16.0))
                                        .h(px(1.0))
                                        .bg(connector_color),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .w_full()
                            .min_w_0()
                            .pr_3()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(title_fg)
                                    .child(item.title),
                            )
                            .children(item.description.map(|desc| {
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(desc)
                            })),
                    )
                    .into_any_element()
            }
        });

        let root = div()
            .id(self.id)
            .w_full()
            .min_w_0()
            .rounded(theme.radius_md())
            .track_focus(&focus)
            .focus_ring(&theme, is_focused)
            .disabled_style(disabled)
            .flex()
            .when(is_vertical, |d| d.flex_col())
            .when(!is_vertical, |d| d.items_start().gap_2())
            .when(!disabled && total > 0, |d| {
                d.on_key_down(move |ev: &KeyDownEvent, win, app| {
                    if let Some(key) = nav_key(&ev.keystroke.key, roving_orient) {
                        if key != NavKey::Activate {
                            if let Some(next) = move_index(Some(current), total, key, false, |_| false) {
                                app.stop_propagation();
                                emit_key(next, win, app);
                            }
                        }
                    }
                })
            })
            .children(children);
        refine_style(root, &self.style)
    }
}
