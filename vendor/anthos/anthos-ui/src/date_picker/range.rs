use anthos_core::{
    refine_style, ActiveTheme, ControlSize, Disableable, Sizable, StyledExt as _,
};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{slot_id, Align, Controllable, Popper, Side};
use gpui::{
    div, prelude::*, px, App, CursorStyle, ElementId, IntoElement, MouseButton, RenderOnce,
    SharedString, StyleRefinement, Styled, Window,
};

use crate::calendar::{Calendar, DateRange, SimpleDate};

/// Range DatePicker (`shadcn/ui` v4 "Date Picker With Range").
#[derive(IntoElement)]
pub struct DateRangePicker {
    id: ElementId,
    style: StyleRefinement,
    size: ControlSize,
    disabled: bool,
    default_range: DateRange,
    placeholder: SharedString,
}

impl DateRangePicker {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            size: ControlSize::Md,
            disabled: false,
            default_range: DateRange::new(
                Some(SimpleDate::new(2026, 11, 3)),
                Some(SimpleDate::new(2026, 11, 14)),
            ),
            placeholder: "Pick a date range".into(),
        }
    }

    pub fn default_range(mut self, range: DateRange) -> Self {
        self.default_range = range;
        self
    }

    pub fn placeholder(mut self, text: impl Into<SharedString>) -> Self {
        self.placeholder = text.into();
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl Styled for DateRangePicker {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Sizable for DateRangePicker {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
}

impl Disableable for DateRangePicker {
    fn with_disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl RenderOnce for DateRangePicker {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let disabled = self.disabled;

        let open_ctrl = Controllable::new(slot_id(&self.id, "open"), None, false, window, cx);
        let is_open = open_ctrl.get() && !disabled;
        let emit_open = open_ctrl.emitter(None);

        let range_ctrl = Controllable::new(
            slot_id(&self.id, "range"),
            None,
            self.default_range,
            window,
            cx,
        );
        let current_range = range_ctrl.get();
        let range_setter = range_ctrl.setter();

        let ym_state = window.use_keyed_state(slot_id(&self.id, "ym"), cx, |_, _| {
            current_range
                .start
                .map(|d| (d.year, d.month))
                .unwrap_or((2026, 11))
        });
        let viewed_ym = *ym_state.read(cx);

        let label_opt = current_range.format_label();
        let has_range = label_opt.is_some();
        let label = label_opt.unwrap_or(self.placeholder);

        let next_open = !is_open;
        let emit_trigger = emit_open.clone();

        let trigger = div()
            .id(slot_id(&self.id, "trigger"))
            .flex()
            .items_center()
            .gap_2()
            .w(px(268.0))
            .h(px(self.size.height_px()))
            .px_3()
            .rounded(theme.radius_md())
            .border_1()
            .border_color(theme.input_border())
            .bg(theme.input_surface())
            .elevation_xs()
            .disabled_style(disabled)
            .text_size(px(self.size.font_px()))
            .text_color(if has_range {
                theme.foreground
            } else {
                theme.muted_foreground
            })
            .when(!disabled, |d| {
                d.hover(|s| s.bg(theme.input_surface_hover()).text_color(theme.accent_foreground))
                    .on_mouse_down(MouseButton::Left, move |_ev, window, cx| {
                        cx.stop_propagation();
                        emit_trigger(next_open, window, cx);
                    })
            })
            .when(disabled, |d| d.cursor(CursorStyle::OperationNotAllowed))
            .child(
                div()
                    .text_color(theme.muted_foreground)
                    .child(Icon::new(Lucide::Calendar).size(px(15.0))),
            )
            .child(label);

        let cal = Calendar::new(slot_id(&self.id, "cal"))
            .viewed_month(viewed_ym.0, viewed_ym.1)
            .selected_range(current_range)
            .on_month_change(move |ym, _win, app| {
                ym_state.update(app, |s, app| {
                    *s = ym;
                    app.notify();
                });
            })
            .on_select_range(move |r, _win, app| {
                range_setter(r, app);
            });

        let pop = Popper::new(self.id)
            .open(is_open)
            .side(Side::Bottom)
            .align(Align::Start)
            .side_offset(px(4.0))
            .priority(65)
            .on_open_change_arc(Some(emit_open))
            .trigger(trigger)
            .content_element(div().rounded(theme.radius_md()).elevation_md(&theme).child(cal));

        refine_style(div().child(pop), &self.style)
    }
}
