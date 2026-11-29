//! Select matching `shadcn/ui` v4 (`registry/new-york-v4/ui/select.tsx`).

mod render;

use std::sync::Arc;

use anthos_core::{ControlSize, Disableable, Sizable};
use gpui::{App, ElementId, IntoElement, SharedString, StyleRefinement, Styled, Window};

#[derive(Clone)]
pub struct SelectOption {
    pub value: SharedString,
    pub label: SharedString,
    pub disabled: bool,
}

impl SelectOption {
    pub fn new(value: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            disabled: false,
        }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

#[derive(IntoElement)]
pub struct Select {
    pub(super) id: ElementId,
    pub(super) style: StyleRefinement,
    pub(super) size: ControlSize,
    pub(super) placeholder: SharedString,
    pub(super) options: Vec<SelectOption>,
    pub(super) selected_index: Option<Option<usize>>,
    pub(super) default_selected: Option<usize>,
    pub(super) value: Option<SharedString>,
    pub(super) default_value: Option<SharedString>,
    pub(super) is_open: Option<bool>,
    pub(super) disabled: bool,
    pub(super) on_toggle: Option<Arc<dyn Fn(&mut Window, &mut App) + 'static>>,
    pub(super) on_close: Option<Arc<dyn Fn(&mut Window, &mut App) + 'static>>,
    pub(super) on_open_change: Option<Arc<dyn Fn(bool, &mut Window, &mut App) + 'static>>,
    pub(super) on_select: Option<Arc<dyn Fn(usize, &mut Window, &mut App) + 'static>>,
    pub(super) on_change: Option<Arc<dyn Fn(SharedString, &mut Window, &mut App) + 'static>>,
}

impl Select {
    pub fn new(id: impl Into<ElementId>, placeholder: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            size: ControlSize::Md,
            placeholder: placeholder.into(),
            options: Vec::new(),
            selected_index: None,
            default_selected: None,
            value: None,
            default_value: None,
            is_open: None,
            disabled: false,
            on_toggle: None,
            on_close: None,
            on_open_change: None,
            on_select: None,
            on_change: None,
        }
    }

    pub fn option(mut self, value: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        self.options.push(SelectOption::new(value, label));
        self
    }

    /// Appends a configured [`SelectOption`] (e.g. with `.disabled(true)`).
    pub fn option_entry(mut self, option: SelectOption) -> Self {
        self.options.push(option);
        self
    }

    pub fn selected(mut self, index: Option<usize>) -> Self {
        self.selected_index = Some(index);
        self
    }

    pub fn default_selected(mut self, index: usize) -> Self {
        self.default_selected = Some(index);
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

    pub fn on_toggle(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Arc::new(handler));
        self
    }

    pub fn on_close(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Arc::new(handler));
        self
    }

    pub fn on_open_change(
        mut self,
        handler: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open_change = Some(Arc::new(handler));
        self
    }

    pub fn on_select(mut self, handler: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Arc::new(handler));
        self
    }

    /// Selects the option matching [`SelectOption::value`] when controlled.
    pub fn value(mut self, value: impl Into<SharedString>) -> Self {
        self.value = Some(value.into());
        self
    }

    /// Initial selected option value when used uncontrolled.
    pub fn default_value(mut self, value: impl Into<SharedString>) -> Self {
        self.default_value = Some(value.into());
        self
    }

    /// Fires with the chosen [`SelectOption::value`] whenever selection changes.
    pub fn on_change(
        mut self,
        handler: impl Fn(SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Arc::new(handler));
        self
    }
}

impl Styled for Select {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Sizable for Select {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
}

impl Disableable for Select {
    fn with_disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}
