//! `ColorValue` & `ColorPicker` matching `shadcn/ui` v4 card, popover, and slider conventions.

mod value;

pub use value::{ColorValue, COLOR_PRESETS};

use std::sync::Arc;

use anthos_core::{refine_style, ActiveTheme, ControlSize, Disableable, Sizable, StyledExt};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{child_id, slot_id, Align, Controllable, Side};
use gpui::{
    div, prelude::*, px, App, ElementId, FontWeight, Hsla, IntoElement, MouseButton, RenderOnce,
    SharedString, StyleRefinement, Styled, Window,
};

use crate::badge::Badge;
use crate::popover::Popover;
use crate::slider::Slider;

/// `shadcn/ui` v4 color picker surface (inline card or floating `Popover`) with 12 swatches & HSLA sliders.
#[derive(IntoElement)]
pub struct ColorPicker {
    id: ElementId,
    style: StyleRefinement,
    size: ControlSize,
    value: ColorValue,
    popover: bool,
    disabled: bool,
    on_change: Option<Arc<dyn Fn(ColorValue, &mut Window, &mut App) + 'static>>,
}

impl ColorPicker {
    pub fn new(id: impl Into<ElementId>, value: ColorValue) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            size: ControlSize::Md,
            value,
            popover: false,
            disabled: false,
            on_change: None,
        }
    }

    pub fn popover(mut self, popover: bool) -> Self {
        self.popover = popover;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_change(
        mut self,
        handler: impl Fn(ColorValue, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Arc::new(handler));
        self
    }
}

impl Styled for ColorPicker {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Sizable for ColorPicker {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
}

impl Disableable for ColorPicker {
    fn with_disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl RenderOnce for ColorPicker {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let disabled = self.disabled;

        let ctrl = Controllable::new(
            slot_id(&self.id, "color"),
            self.on_change.is_some().then_some(self.value),
            self.value,
            window,
            cx,
        );
        let current = ctrl.get();
        let emit = ctrl.emitter(self.on_change);
        let current_hex = current.to_hex();
        let preview_fill = Hsla::from(current);

        let swatches = ColorValue::presets()
            .into_iter()
            .enumerate()
            .map(|(idx, (_name, preset))| {
                let is_active = preset.to_hex() == current_hex;
                let next_color = ColorValue { a: current.a, ..preset };
                let emit_sw = emit.clone();
                let check_fg = if preset.l > 0.62 {
                    Hsla { h: 0.0, s: 0.0, l: 0.08, a: 1.0 }
                } else {
                    Hsla { h: 0.0, s: 0.0, l: 0.98, a: 1.0 }
                };
                div()
                    .id(child_id(&self.id, "swatch", idx))
                    .size(px(28.0))
                    .rounded(theme.radius_sm())
                    .when(is_active, |d| {
                        d.border_2().border_color(theme.foreground)
                    })
                    .when(!is_active, |d| {
                        d.border_1().border_color(theme.border)
                    })
                    .bg(Hsla::from(preset))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(!disabled, |d| {
                        d
                            .on_mouse_down(MouseButton::Left, move |_, win, app| {
                                app.stop_propagation();
                                emit_sw(next_color, win, app);
                            })
                    })
                    .when(is_active, |d| {
                        d.child(Icon::new(Lucide::Check).size(px(13.0)).color(check_fg))
                    })
            })
            .collect::<Vec<_>>();

        let make_slider = |slot: &'static str,
                           label: &'static str,
                           readout: String,
                           val: f32,
                           max: f32,
                           map_next: fn(ColorValue, f32) -> ColorValue| {
            let emit_sl = emit.clone();
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_xs()
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.foreground)
                                .child(label),
                        )
                        .child(
                            div()
                                .text_color(theme.muted_foreground)
                                .child(SharedString::from(readout)),
                        ),
                )
                .child(
                    Slider::new(slot_id(&self.id, slot), val)
                        .min(0.0)
                        .max(max)
                        .step(1.0)
                        .disabled(disabled)
                        .on_change(move |v, win, app| {
                            emit_sl(map_next(current, v), win, app);
                        }),
                )
        };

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
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .child(
                                div()
                                    .size(px(28.0))
                                    .rounded(theme.radius_sm())
                                    .border_1()
                                    .border_color(theme.border)
                                    .bg(preview_fill),
                            )
                            .child(Badge::mono(current_hex.clone())),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!("{:.0}% alpha", current.a * 100.0)),
                    ),
            )
            .child(div().flex().flex_wrap().gap_1p5().children(swatches))
            .child(make_slider(
                "hue",
                "Hue",
                format!("{:.0}°", current.h * 360.0),
                current.h * 360.0,
                360.0,
                |c, v| ColorValue { h: (v / 360.0).clamp(0.0, 1.0), ..c },
            ))
            .child(make_slider(
                "sat",
                "Saturation",
                format!("{:.0}%", current.s * 100.0),
                current.s * 100.0,
                100.0,
                |c, v| ColorValue { s: (v / 100.0).clamp(0.0, 1.0), ..c },
            ))
            .child(make_slider(
                "lit",
                "Lightness",
                format!("{:.0}%", current.l * 100.0),
                current.l * 100.0,
                100.0,
                |c, v| ColorValue { l: (v / 100.0).clamp(0.0, 1.0), ..c },
            ))
            .child(make_slider(
                "alpha",
                "Opacity",
                format!("{:.0}%", current.a * 100.0),
                current.a * 100.0,
                100.0,
                |c, v| ColorValue { a: (v / 100.0).clamp(0.0, 1.0), ..c },
            ));

        if self.popover {
            let trigger = div()
                .h(px(self.size.height_px()))
                .px_3()
                .rounded(theme.radius_md())
                .border_1()
                .border_color(theme.input_border())
                .bg(theme.input_surface())
                .elevation_xs()
                .flex()
                .items_center()
                .gap_2()
                .text_size(px(self.size.font_px()))
                .child(
                    div()
                        .size(px(16.0))
                        .rounded(theme.radius_xs())
                        .border_1()
                        .border_color(theme.border)
                        .bg(preview_fill),
                )
                .child(div().text_color(theme.foreground).child(current_hex));

            let pop = Popover::new(slot_id(&self.id, "pop"))
                .side(Side::Bottom)
                .align(Align::Start)
                .width(px(288.0))
                .trigger(trigger)
                .content(body);
            refine_style(div().child(pop), &self.style).into_any_element()
        } else {
            let card = div()
                .id(self.id)
                .w(px(288.0))
                .p_4()
                .surface_card(&theme)
                .child(body);
            refine_style(card, &self.style).into_any_element()
        }
    }
}
