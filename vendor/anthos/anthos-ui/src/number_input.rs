//! Unified numeric stepper field matching `shadcn/ui` v4 input & button-group conventions.

use std::sync::Arc;

use anthos_core::{refine_style, ActiveTheme, ControlSize, Disableable, Sizable, StyledExt};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{slot_id, Controllable};
use anthos_text::InputState;
use gpui::{
    div, prelude::*, px, App, CursorStyle, ElementId, IntoElement, MouseButton, Pixels,
    RenderOnce, SharedString, StyleRefinement, Styled, Window,
};

/// Clamp `value` into `[min, max]` and round to `precision` fractional digits.
pub fn clamp_number(value: f64, min: f64, max: f64, precision: usize) -> f64 {
    let (lo, hi) = if min <= max { (min, max) } else { (max, min) };
    if !value.is_finite() {
        return if lo.is_finite() { lo } else { 0.0 };
    }
    let clamped = value.clamp(lo, hi);
    let factor = 10_f64.powi(precision.min(12) as i32);
    let rounded = if factor.is_finite() && factor > 0.0 {
        (clamped * factor).round() / factor
    } else {
        clamped
    };
    let out = rounded.clamp(lo, hi);
    if out == 0.0 { 0.0 } else { out }
}

/// Snap `value` onto the nearest multiple of `step` anchored at `min` (or `0.0`), clamped & rounded.
pub fn snap_number_to_step(value: f64, min: f64, max: f64, step: f64, precision: usize) -> f64 {
    let (lo, hi) = if min <= max { (min, max) } else { (max, min) };
    if !value.is_finite() {
        return if lo.is_finite() { lo } else { 0.0 };
    }
    let mut v = value.clamp(lo, hi);
    if step > 0.0 && step.is_finite() {
        let anchor = if lo.is_finite() { lo } else { 0.0 };
        v = anchor + ((v - anchor) / step).round() * step;
    }
    clamp_number(v, lo, hi, precision)
}

/// Advance `value` by `delta_steps * step`, clamping to `[min, max]` and rounding to `precision`.
pub fn step_number(
    value: f64,
    delta_steps: f64,
    min: f64,
    max: f64,
    step: f64,
    precision: usize,
) -> f64 {
    let effective_step = if step > 0.0 && step.is_finite() { step } else { 1.0 };
    clamp_number(value + delta_steps * effective_step, min, max, precision)
}

/// Format a numeric value with fixed decimal `precision` (normalizing `-0.0` to `0.0`).
pub fn format_number(value: f64, precision: usize) -> String {
    let clean = if value == 0.0 { 0.0 } else { value };
    format!("{:.prec$}", clean, prec = precision.min(12))
}

/// `shadcn/ui` v4 numeric input with integrated `-` / `+` stepper buttons and unit adornments.
#[derive(IntoElement)]
pub struct NumberInput {
    id: ElementId,
    style: StyleRefinement,
    size: ControlSize,
    value: f64,
    min: f64,
    max: f64,
    step: f64,
    precision: usize,
    prefix: Option<SharedString>,
    suffix: Option<SharedString>,
    disabled: bool,
    width: Option<Pixels>,
    on_change: Option<Arc<dyn Fn(f64, &mut Window, &mut App) + 'static>>,
}

impl NumberInput {
    pub fn new(id: impl Into<ElementId>, value: f64) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            size: ControlSize::Md,
            value,
            min: f64::NEG_INFINITY,
            max: f64::INFINITY,
            step: 1.0,
            precision: 0,
            prefix: None,
            suffix: None,
            disabled: false,
            width: None,
            on_change: None,
        }
    }

    pub fn value(mut self, value: f64) -> Self {
        self.value = value;
        self
    }

    pub fn min(mut self, min: f64) -> Self {
        self.min = min;
        self
    }

    pub fn max(mut self, max: f64) -> Self {
        self.max = max;
        self
    }

    pub fn step(mut self, step: f64) -> Self {
        self.step = step.abs().max(1e-9);
        self
    }

    pub fn precision(mut self, precision: usize) -> Self {
        self.precision = precision.min(12);
        self
    }

    pub fn prefix(mut self, prefix: impl Into<SharedString>) -> Self {
        self.prefix = Some(prefix.into());
        self
    }

    pub fn suffix(mut self, suffix: impl Into<SharedString>) -> Self {
        self.suffix = Some(suffix.into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn width(mut self, width: Pixels) -> Self {
        self.width = Some(width);
        self
    }

    pub fn on_change(mut self, handler: impl Fn(f64, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Arc::new(handler));
        self
    }
}

impl Styled for NumberInput {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Sizable for NumberInput {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
}

impl Disableable for NumberInput {
    fn with_disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl RenderOnce for NumberInput {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (lo, hi) = if self.min <= self.max {
            (self.min, self.max)
        } else {
            (self.max, self.min)
        };
        let step = self.step;
        let precision = self.precision;
        let disabled = self.disabled;
        let initial = clamp_number(self.value, lo, hi, precision);

        let val_ctrl = Controllable::new(
            slot_id(&self.id, "val"),
            self.on_change.is_some().then_some(initial),
            initial,
            window,
            cx,
        );
        let current = clamp_number(val_ctrl.get(), lo, hi, precision);
        let emit = val_ctrl.emitter(self.on_change);
        let formatted = SharedString::from(format_number(current, precision));

        let input_state = window.use_keyed_state(slot_id(&self.id, "text"), cx, |_, cx| {
            let mut s = InputState::new(cx);
            s.content = formatted.clone();
            s.selected_range = formatted.len()..formatted.len();
            s
        });

        let emit_typing = emit.clone();
        let emit_submit = emit.clone();
        let state_for_submit = input_state.clone();
        let fmt_sync = formatted.clone();
        input_state.update(cx, |s, cx| {
            s.disabled = disabled;
            s.on_change = Some(Arc::new(move |raw: String, win, app| {
                if let Ok(parsed) = raw.trim().parse::<f64>() {
                    let next = clamp_number(parsed, lo, hi, precision);
                    emit_typing(next, win, app);
                }
            }));
            s.on_submit = Some(Arc::new(move |raw: String, win, app| {
                let next = raw
                    .trim()
                    .parse::<f64>()
                    .map(|p| clamp_number(p, lo, hi, precision))
                    .unwrap_or(current);
                let label = format_number(next, precision);
                state_for_submit.update(app, |st, cx| st.set_content(label, cx));
                emit_submit(next, win, app);
            }));
            if !s.focus_handle.is_focused(window) && s.content != fmt_sync {
                s.set_content(fmt_sync, cx);
                cx.notify();
            }
        });

        let is_focused = input_state.read(cx).focus_handle.is_focused(window);
        let can_dec = !disabled && current > lo;
        let can_inc = !disabled && current < hi;

        let make_stepper = |slot: &'static str, icon: Lucide, delta: f64, enabled: bool| {
            let emit_step = emit.clone();
            let state_step = input_state.clone();
            div()
                .id(slot_id(&self.id, slot))
                .w(px(32.0))
                .h_full()
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .border_l_1()
                .border_color(theme.border)
                .when(slot == "inc", |d| d.rounded_r_inner(theme.radius_md()))
                .when(enabled, |d| {
                    d
                        .hover(|s| s.bg(theme.accent).text_color(theme.accent_foreground))
                        .on_mouse_down(MouseButton::Left, move |_, win, app| {
                            app.stop_propagation();
                            let next = step_number(current, delta, lo, hi, step, precision);
                            let label = format_number(next, precision);
                            state_step.update(app, |st, cx| st.set_content(label, cx));
                            emit_step(next, win, app);
                        })
                })
                .when(!enabled, |d| d.opacity(0.4).cursor_not_allowed())
                .child(Icon::new(icon).size(px(14.0)).color(if enabled {
                    theme.foreground
                } else {
                    theme.muted_foreground
                }))
        };

        let dec_btn = make_stepper("dec", Lucide::Minus, -1.0, can_dec);
        let inc_btn = make_stepper("inc", Lucide::Plus, 1.0, can_inc);
        let state_focus = input_state.clone();

        let h_px = px(self.size.height_px());
        let font_px = px(self.size.font_px());

        let root = div()
            .id(self.id)
            .when_some(self.width, |d, w| d.w(w))
            .when(self.width.is_none(), |d| d.w_full())
            .h(h_px)
            .flex()
            .items_center()
            .overflow_hidden()
            .rounded(theme.radius_md())
            .border_1()
            .border_color(if is_focused { theme.ring } else { theme.input })
            .bg(theme.background)
            .text_size(font_px)
            .text_color(theme.foreground)
            .elevation_xs()
            .focus_ring(&theme, is_focused)
            .disabled_style(disabled)
            .when_some(self.prefix, |d, pfx| {
                d.child(
                    div()
                        .pl_3()
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(pfx),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .h_full()
                    .px_2p5()
                    .flex()
                    .items_center()
                    .cursor(if disabled {
                        CursorStyle::OperationNotAllowed
                    } else {
                        CursorStyle::IBeam
                    })
                    .when(!disabled, |d| {
                        d.on_mouse_down(MouseButton::Left, move |_, win, app| {
                            state_focus.update(app, |s, cx| win.focus(&s.focus_handle, cx));
                        })
                    })
                    .child(input_state),
            )
            .when_some(self.suffix, |d, sfx| {
                d.child(
                    div()
                        .pr_2p5()
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(sfx),
                )
            })
            .child(dec_btn)
            .child(inc_btn);

        refine_style(root, &self.style)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_to_bounds_and_rounds_precision() {
        assert_eq!(clamp_number(-12.4, 0.0, 100.0, 1), 0.0);
        assert_eq!(clamp_number(145.0, 0.0, 100.0, 0), 100.0);
        assert_eq!(clamp_number(0.30000000000000004, 0.0, 2.0, 2), 0.3);
        assert_eq!(format_number(-0.0, 2), "0.00");
    }

    #[test]
    fn steps_and_snaps_without_float_drift() {
        let next = step_number(0.7, 1.0, 0.0, 2.0, 0.1, 1);
        assert_eq!(next, 0.8);
        assert_eq!(step_number(1.95, 1.0, 0.0, 2.0, 0.1, 1), 2.0);
        assert_eq!(snap_number_to_step(13.0, 0.0, 100.0, 5.0, 0), 15.0);
        assert_eq!(snap_number_to_step(12.0, 0.0, 100.0, 5.0, 0), 10.0);
    }
}
