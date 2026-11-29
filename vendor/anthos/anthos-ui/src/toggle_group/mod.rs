//! ToggleGroup matching `shadcn/ui` v4 (`registry/new-york-v4/ui/toggle-group.tsx`).

mod render;

use std::collections::BTreeSet;
use std::sync::Arc;

use anthos_icons::Lucide;
use anthos_primitives::{ControlSize, Disableable, Sizable};
use gpui::{App, ElementId, FocusHandle, IntoElement, SharedString, StyleRefinement, Styled, Window};

use crate::toggle::{ToggleSize, ToggleVariant};

pub struct ToggleItem {
    pub value: SharedString,
    pub label: Option<SharedString>,
    pub icon: Option<Lucide>,
    pub is_active: Option<bool>,
    pub disabled: bool,
}

impl ToggleItem {
    pub fn new(value: impl Into<SharedString>) -> Self {
        Self {
            value: value.into(),
            label: None,
            icon: None,
            is_active: None,
            disabled: false,
        }
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn icon(mut self, icon: Lucide) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn active(mut self, active: bool) -> Self {
        self.is_active = Some(active);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

#[derive(IntoElement)]
pub struct ToggleGroup {
    pub(super) id: ElementId,
    pub(super) style: StyleRefinement,
    pub(super) multiple: bool,
    pub(super) disabled: bool,
    pub(super) variant: ToggleVariant,
    pub(super) size: ToggleSize,
    pub(super) default_index: Option<usize>,
    pub(super) default_indices: BTreeSet<usize>,
    pub(super) focus_handle: Option<FocusHandle>,
    pub(super) items: Vec<ToggleItem>,
    pub(super) on_change: Option<Arc<dyn Fn(usize, &mut Window, &mut App) + 'static>>,
    pub(super) on_multi_change: Option<Arc<dyn Fn(Vec<usize>, &mut Window, &mut App) + 'static>>,
}

impl ToggleGroup {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            multiple: false,
            disabled: false,
            variant: ToggleVariant::Default,
            size: ToggleSize::Default,
            default_index: None,
            default_indices: BTreeSet::new(),
            focus_handle: None,
            items: Vec::new(),
            on_change: None,
            on_multi_change: None,
        }
    }

    pub fn multiple(mut self, enabled: bool) -> Self {
        self.multiple = enabled;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn variant(mut self, variant: ToggleVariant) -> Self {
        self.variant = variant;
        self
    }

    pub fn size(mut self, size: ToggleSize) -> Self {
        self.size = size;
        self
    }

    pub fn default_index(mut self, index: Option<usize>) -> Self {
        self.default_index = index;
        self
    }

    pub fn default_indices(mut self, indices: impl IntoIterator<Item = usize>) -> Self {
        self.multiple = true;
        self.default_indices = indices.into_iter().collect();
        self
    }

    pub fn track_focus(mut self, handle: &FocusHandle) -> Self {
        self.focus_handle = Some(handle.clone());
        self
    }

    pub fn item(
        mut self,
        value: impl Into<SharedString>,
        label: impl Into<SharedString>,
        is_active: bool,
    ) -> Self {
        self.items.push(ToggleItem {
            value: value.into(),
            label: Some(label.into()),
            icon: None,
            is_active: Some(is_active),
            disabled: false,
        });
        self
    }

    pub fn option(
        mut self,
        value: impl Into<SharedString>,
        label: impl Into<SharedString>,
    ) -> Self {
        self.items.push(ToggleItem {
            value: value.into(),
            label: Some(label.into()),
            icon: None,
            is_active: None,
            disabled: false,
        });
        self
    }

    pub fn item_entry(mut self, item: ToggleItem) -> Self {
        self.items.push(item);
        self
    }

    pub fn on_change(
        mut self,
        handler: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Arc::new(handler));
        self
    }

    pub fn on_multi_change(
        mut self,
        handler: impl Fn(Vec<usize>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.multiple = true;
        self.on_multi_change = Some(Arc::new(handler));
        self
    }
}

impl Styled for ToggleGroup {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Sizable for ToggleGroup {
    fn with_control_size(self, size: ControlSize) -> Self {
        match size {
            ControlSize::Xs | ControlSize::Sm => self.size(ToggleSize::Sm),
            ControlSize::Md => self.size(ToggleSize::Default),
            ControlSize::Lg => self.size(ToggleSize::Lg),
        }
    }
}

impl Disableable for ToggleGroup {
    fn with_disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}
