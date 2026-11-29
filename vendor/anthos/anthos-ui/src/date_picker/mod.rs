//! DatePicker & DateRangePicker matching `shadcn/ui` v4 (`Popover` + `Calendar` composition).

mod range;

pub use range::DateRangePicker;

use std::sync::Arc;

use anthos_core::{
    refine_style, ActiveTheme, ControlSize, Disableable, Sizable, StyledExt as _,
};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{slot_id, Align, Controllable, Popper, Side};
use gpui::{
    div, prelude::*, px, App, CursorStyle, ElementId, IntoElement, MouseButton, RenderOnce,
    SharedString, StyleRefinement, Styled, Window,
};

use crate::calendar::{Calendar, SimpleDate};

#[derive(IntoElement)]
pub struct DatePicker {
    id: ElementId,
    style: StyleRefinement,
    size: ControlSize,
    disabled: bool,
    selected: Option<Option<SimpleDate>>,
    default_date: Option<SimpleDate>,
    selected_label_override: Option<Option<SharedString>>,
    placeholder: SharedString,
    is_open: Option<bool>,
    on_toggle: Option<Arc<dyn Fn(bool, &mut Window, &mut App) + 'static>>,
    on_select_date: Option<Arc<dyn Fn(SimpleDate, &mut Window, &mut App) + 'static>>,
    on_select: Option<Arc<dyn Fn(SharedString, &mut Window, &mut App) + 'static>>,
}

impl DatePicker {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            size: ControlSize::Md,
            disabled: false,
            selected: None,
            default_date: None,
            selected_label_override: None,
            placeholder: "Pick a date".into(),
            is_open: None,
            on_toggle: None,
            on_select_date: None,
            on_select: None,
        }
    }

    pub fn date(mut self, date: Option<SimpleDate>) -> Self {
        self.selected = Some(date);
        self
    }

    pub fn default_date(mut self, date: SimpleDate) -> Self {
        self.default_date = Some(date);
        self
    }

    pub fn selected_date(mut self, date: Option<impl Into<SharedString>>) -> Self {
        self.selected_label_override = Some(date.map(Into::into));
        self
    }

    pub fn placeholder(mut self, text: impl Into<SharedString>) -> Self {
        self.placeholder = text.into();
        self
    }

    pub fn open(mut self, is_open: bool) -> Self {
        self.is_open = Some(is_open);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_toggle(
        mut self,
        handler: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_toggle = Some(Arc::new(handler));
        self
    }

    pub fn on_select_date(
        mut self,
        handler: impl Fn(SimpleDate, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select_date = Some(Arc::new(handler));
        self
    }

    pub fn on_select(
        mut self,
        handler: impl Fn(SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some(Arc::new(handler));
        self
    }
}

impl Styled for DatePicker {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Sizable for DatePicker {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
}

impl Disableable for DatePicker {
    fn with_disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl RenderOnce for DatePicker {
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

        let date_ctrl = Controllable::new(
            slot_id(&self.id, "date"),
            self.selected,
            self.default_date,
            window,
            cx,
        );
        let current_date = date_ctrl.get();
        let date_setter = date_ctrl.setter();

        let viewed_ym_state = window.use_keyed_state(slot_id(&self.id, "ym"), cx, |_, _| {
            current_date
                .map(|d| (d.year, d.month))
                .unwrap_or((2026, 11))
        });
        let viewed_ym = *viewed_ym_state.read(cx);

        let display_label: Option<SharedString> = match self.selected_label_override {
            Some(explicit) => explicit,
            None => current_date.map(|d| d.format_long()),
        };

        let has_date = display_label.is_some();
        let label = display_label.unwrap_or(self.placeholder);

        let next_open = !is_open;
        let emit_trigger = emit_open.clone();

        let trigger = div()
            .id(slot_id(&self.id, "trigger"))
            .flex()
            .items_center()
            .gap_2()
            .w(px(240.0))
            .h(px(self.size.height_px()))
            .px_3()
            .rounded(theme.radius_md())
            .border_1()
            .border_color(theme.input_border())
            .bg(theme.input_surface())
            .elevation_xs()
            .disabled_style(disabled)
            .text_size(px(self.size.font_px()))
            .text_color(if has_date {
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

        let cal_id = slot_id(&self.id, "cal");
        let on_sel_date = self.on_select_date;
        let on_sel_str = self.on_select;
        let close_on_pick = emit_open.clone();
        let ym_on_pick = viewed_ym_state.clone();
        let ym_on_nav = viewed_ym_state;

        let cal = Calendar::new(cal_id)
            .viewed_month(viewed_ym.0, viewed_ym.1)
            .selected_date(current_date)
            .on_month_change(move |ym, _win, app| {
                ym_on_nav.update(app, |s, app| {
                    *s = ym;
                    app.notify();
                });
            })
            .on_select_date(move |date, win, app| {
                date_setter(Some(date), app);
                ym_on_pick.update(app, |s, _| *s = (date.year, date.month));
                if let Some(ref cb) = on_sel_date {
                    cb(date, win, app);
                }
                if let Some(ref cb) = on_sel_str {
                    cb(date.format_long(), win, app);
                }
                close_on_pick(false, win, app);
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
