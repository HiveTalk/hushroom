//! Searchable Combobox matching `shadcn/ui` v4 (`Popover` + `Command` composition).

mod render;

use std::sync::Arc;

use anthos_core::{ControlSize, Disableable, Sizable};
use gpui::{App, ElementId, IntoElement, SharedString, StyleRefinement, Styled, Window};

#[derive(Clone, Debug)]
pub struct ComboboxItem {
    pub value: SharedString,
    pub label: SharedString,
    pub disabled: bool,
}

impl ComboboxItem {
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
pub struct Combobox {
    pub(super) id: ElementId,
    pub(super) style: StyleRefinement,
    pub(super) size: ControlSize,
    pub(super) disabled: bool,
    pub(super) placeholder: SharedString,
    pub(super) search_placeholder: SharedString,
    pub(super) empty_text: SharedString,
    pub(super) selected: Option<Option<SharedString>>,
    pub(super) default_selected: Option<SharedString>,
    pub(super) is_open: Option<bool>,
    pub(super) items: Vec<ComboboxItem>,
    pub(super) on_toggle: Option<Arc<dyn Fn(bool, &mut Window, &mut App) + 'static>>,
    pub(super) on_select: Option<Arc<dyn Fn(SharedString, &mut Window, &mut App) + 'static>>,
}

impl Combobox {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            size: ControlSize::Md,
            disabled: false,
            placeholder: "Select option...".into(),
            search_placeholder: "Search...".into(),
            empty_text: "No results found.".into(),
            selected: None,
            default_selected: None,
            is_open: None,
            items: Vec::new(),
            on_toggle: None,
            on_select: None,
        }
    }

    pub fn placeholder(mut self, text: impl Into<SharedString>) -> Self {
        self.placeholder = text.into();
        self
    }

    pub fn search_placeholder(mut self, text: impl Into<SharedString>) -> Self {
        self.search_placeholder = text.into();
        self
    }

    pub fn empty_text(mut self, text: impl Into<SharedString>) -> Self {
        self.empty_text = text.into();
        self
    }

    pub fn selected(mut self, value: Option<impl Into<SharedString>>) -> Self {
        self.selected = Some(value.map(Into::into));
        self
    }

    pub fn default_selected(mut self, value: impl Into<SharedString>) -> Self {
        self.default_selected = Some(value.into());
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

    pub fn item(mut self, value: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        self.items.push(ComboboxItem::new(value, label));
        self
    }

    pub fn items(mut self, items: impl IntoIterator<Item = ComboboxItem>) -> Self {
        self.items.extend(items);
        self
    }

    pub fn on_toggle(
        mut self,
        handler: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_toggle = Some(Arc::new(handler));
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

impl Styled for Combobox {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Sizable for Combobox {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
}

impl Disableable for Combobox {
    fn with_disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}
