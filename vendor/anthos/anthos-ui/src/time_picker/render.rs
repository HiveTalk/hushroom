use std::sync::Arc;

use anthos_core::{refine_style, ActiveTheme, StyledExt};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{child_id, slot_id, Align, Controllable, Side};
use gpui::{
    div, prelude::*, px, App, FontWeight, IntoElement, MouseButton, RenderOnce, SharedString,
    Window,
};

use crate::badge::Badge;
use crate::popover::Popover;

use super::{TimePicker, TimeValue};

impl RenderOnce for TimePicker {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let disabled = self.disabled;
        let use_24h = self.use_24h;
        let show_seconds = self.show_seconds;

        let ctrl = Controllable::new(
            slot_id(&self.id, "time"),
            self.on_change.is_some().then_some(self.value),
            self.value,
            window,
            cx,
        );
        let current = ctrl.get();
        let emit = ctrl.emitter(self.on_change);

        let formatted_label = match (use_24h, show_seconds) {
            (true, false) => current.format_24h(),
            (true, true) => current.format_24h_with_seconds(),
            (false, false) => current.format_12h(),
            (false, true) => current.format_12h_with_seconds(),
        };

        let hour_display = if use_24h {
            format!("{:02}", current.hour)
        } else {
            let h12 = match current.hour % 12 {
                0 => 12,
                v => v,
            };
            format!("{:02}", h12)
        };

        let make_col = |up_slot: &'static str,
                        down_slot: &'static str,
                        caption: &'static str,
                        digits: String,
                        next_up: TimeValue,
                        next_down: TimeValue| {
            let emit_u = emit.clone();
            let emit_d = emit.clone();
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .id(slot_id(&self.id, up_slot))
                        .w(px(48.0))
                        .h(px(24.0))
                        .rounded(theme.radius_sm())
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(!disabled, |d| {
                            d
                                .hover(|s| s.bg(theme.accent))
                                .on_mouse_down(MouseButton::Left, move |_, win, app| {
                                    app.stop_propagation();
                                    emit_u(next_up, win, app);
                                })
                        })
                        .child(
                            Icon::new(Lucide::ChevronUp)
                                .size(px(14.0))
                                .color(theme.muted_foreground),
                        ),
                )
                .child(
                    div()
                        .w(px(48.0))
                        .h(px(36.0))
                        .rounded(theme.radius_md())
                        .border_1()
                        .border_color(theme.input)
                        .bg(theme.background)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.foreground)
                        .child(SharedString::from(digits)),
                )
                .child(
                    div()
                        .id(slot_id(&self.id, down_slot))
                        .w(px(48.0))
                        .h(px(24.0))
                        .rounded(theme.radius_sm())
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(!disabled, |d| {
                            d
                                .hover(|s| s.bg(theme.accent))
                                .on_mouse_down(MouseButton::Left, move |_, win, app| {
                                    app.stop_propagation();
                                    emit_d(next_down, win, app);
                                })
                        })
                        .child(
                            Icon::new(Lucide::ChevronDown)
                                .size(px(14.0))
                                .color(theme.muted_foreground),
                        ),
                )
                .child(div().text_xs().text_color(theme.muted_foreground).child(caption))
        };

        let colon = || {
            div()
                .pb_4()
                .text_base()
                .font_weight(FontWeight::BOLD)
                .text_color(theme.muted_foreground)
                .child(":")
        };

        let hour_up = TimeValue::new((current.hour + 1) % 24, current.minute, current.second);
        let hour_dn = TimeValue::new((current.hour + 23) % 24, current.minute, current.second);
        let min_up = TimeValue::new(current.hour, (current.minute + 1) % 60, current.second);
        let min_dn = TimeValue::new(current.hour, (current.minute + 59) % 60, current.second);
        let sec_up = TimeValue::new(current.hour, current.minute, (current.second + 1) % 60);
        let sec_dn = TimeValue::new(current.hour, current.minute, (current.second + 59) % 60);

        let meridiem_col = (!use_24h).then(|| {
            let is_pm = current.is_pm();
            let am_target = TimeValue::new(current.hour % 12, current.minute, current.second);
            let pm_target =
                TimeValue::new((current.hour % 12) + 12, current.minute, current.second);
            let emit_am = emit.clone();
            let emit_pm = emit.clone();

            let pill_btn = |slot: &'static str,
                            text: &'static str,
                            active: bool,
                            target: TimeValue,
                            cb: Arc<dyn Fn(TimeValue, &mut Window, &mut App)>| {
                div()
                    .id(slot_id(&self.id, slot))
                    .w(px(44.0))
                    .h(px(30.0))
                    .rounded(theme.radius_sm())
                    .bg(if active { theme.primary } else { theme.secondary })
                    .text_color(if active {
                        theme.primary_foreground
                    } else {
                        theme.secondary_foreground
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .when(!disabled, |d| {
                        d
                            .on_mouse_down(MouseButton::Left, move |_, win, app| {
                                app.stop_propagation();
                                cb(target, win, app);
                            })
                    })
                    .child(text)
            };

            div()
                .ml_1p5()
                .pb_4()
                .p_0p5()
                .rounded(theme.radius_md())
                .border_1()
                .border_color(theme.border)
                .bg(theme.secondary)
                .flex()
                .flex_col()
                .gap_0p5()
                .child(pill_btn("am", "AM", !is_pm, am_target, emit_am))
                .child(pill_btn("pm", "PM", is_pm, pm_target, emit_pm))
        });

        let preset_chips = TimeValue::PRESETS
            .into_iter()
            .enumerate()
            .map(|(idx, (lbl, target))| {
                let active = current.hour == target.hour
                    && current.minute == target.minute
                    && current.second == 0;
                let emit_p = emit.clone();
                div()
                    .id(child_id(&self.id, "preset", idx))
                    .flex_1()
                    .h(px(26.0))
                    .rounded(theme.radius_sm())
                    .border_1()
                    .border_color(if active { theme.primary } else { theme.border })
                    .bg(if active {
                        theme.primary.opacity(0.14)
                    } else {
                        theme.secondary
                    })
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if active {
                        theme.primary
                    } else {
                        theme.secondary_foreground
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(!disabled, |d| {
                        d
                            .hover(|s| s.bg(theme.accent).text_color(theme.accent_foreground))
                            .on_mouse_down(MouseButton::Left, move |_, win, app| {
                                app.stop_propagation();
                                emit_p(target, win, app);
                            })
                    })
                    .child(lbl)
            })
            .collect::<Vec<_>>();

        let body = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_3()
            .disabled_style(disabled)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                Icon::new(Lucide::Clock)
                                    .size(px(14.0))
                                    .color(theme.muted_foreground),
                            )
                            .child(Badge::mono(formatted_label.clone())),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(if use_24h { "24h" } else { "12h" }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap_1p5()
                    .child(make_col("h_up", "h_dn", "HR", hour_display, hour_up, hour_dn))
                    .child(colon())
                    .child(make_col(
                        "m_up",
                        "m_dn",
                        "MIN",
                        format!("{:02}", current.minute),
                        min_up,
                        min_dn,
                    ))
                    .when(show_seconds, |d| {
                        d.child(colon()).child(make_col(
                            "s_up",
                            "s_dn",
                            "SEC",
                            format!("{:02}", current.second),
                            sec_up,
                            sec_dn,
                        ))
                    })
                    .children(meridiem_col),
            )
            .child(div().w_full().flex().items_center().gap_1p5().children(preset_chips));

        let card_w = if show_seconds { px(296.0) } else { px(256.0) };
        let trig_h = px(self.size.height_px());
        if self.popover {
            let trigger = div()
                .w(px(180.0))
                .h(trig_h)
                .px_3()
                .rounded(theme.radius_md())
                .border_1()
                .border_color(theme.input_border())
                .bg(theme.input_surface())
                .elevation_xs()
                .flex()
                .items_center()
                .gap_2()
                .text_sm()
                .child(Icon::new(Lucide::Clock).size(px(15.0)).color(theme.muted_foreground))
                .child(div().text_color(theme.foreground).child(formatted_label));

            let pop = Popover::new(slot_id(&self.id, "pop"))
                .side(Side::Bottom)
                .align(Align::Start)
                .width(card_w)
                .trigger(trigger)
                .content(body);
            refine_style(div().child(pop), &self.style).into_any_element()
        } else {
            let root = div()
                .id(self.id)
                .w(card_w)
                .p_4()
                .surface_card(&theme)
                .child(body);
            refine_style(root, &self.style).into_any_element()
        }
    }
}
