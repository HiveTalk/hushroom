//! `TimeValue` & `TimePicker` matching `shadcn/ui` v4 popover, drum-stepper, and pill conventions.

mod render;
mod value;

pub use value::TimeValue;

use std::sync::Arc;

use anthos_core::{ControlSize, Disableable, Sizable};
use gpui::{App, ElementId, IntoElement, StyleRefinement, Styled, Window};

/// `shadcn/ui` v4 time selector with stepper columns, `AM`/`PM` toggle pill, and preset chips.
#[derive(IntoElement)]
pub struct TimePicker {
    pub(super) id: ElementId,
    pub(super) style: StyleRefinement,
    pub(super) size: ControlSize,
    pub(super) value: TimeValue,
    pub(super) use_24h: bool,
    pub(super) show_seconds: bool,
    pub(super) popover: bool,
    pub(super) disabled: bool,
    pub(super) on_change: Option<Arc<dyn Fn(TimeValue, &mut Window, &mut App) + 'static>>,
}

impl TimePicker {
    pub fn new(id: impl Into<ElementId>, value: TimeValue) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            size: ControlSize::Md,
            value,
            use_24h: false,
            show_seconds: false,
            popover: false,
            disabled: false,
            on_change: None,
        }
    }

    pub fn use_24h(mut self, use_24h: bool) -> Self {
        self.use_24h = use_24h;
        self
    }

    pub fn show_seconds(mut self, show_seconds: bool) -> Self {
        self.show_seconds = show_seconds;
        self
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
        handler: impl Fn(TimeValue, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Arc::new(handler));
        self
    }
}

impl Styled for TimePicker {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Sizable for TimePicker {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
}

impl Disableable for TimePicker {
    fn with_disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}
