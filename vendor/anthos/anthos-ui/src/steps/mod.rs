//! Multi-step wizard progress indicator matching `shadcn/ui` v4 (`registry/new-york-v4/ui/steps.tsx`).
//!
//! Upstream class spec:
//! - Root: `flex w-full gap-2 data-[orientation=vertical]:flex-col data-[orientation=vertical]:gap-0`
//! - Indicator: `flex size-8 shrink-0 items-center justify-center rounded-full border text-xs font-semibold transition-colors`
//! - Connector: `h-px flex-1 bg-border data-[completed=true]:bg-primary data-[orientation=vertical]:w-px data-[orientation=vertical]:h-full`

mod render;

use std::sync::Arc;

use anthos_core::{ControlSize, Disableable, Sizable};
use anthos_icons::Lucide;
use gpui::{App, ElementId, IntoElement, SharedString, StyleRefinement, Styled, Window};

/// Visual lifecycle status of an individual step in [`Steps`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum StepStatus {
    Completed,
    Current,
    #[default]
    Upcoming,
    Error,
}

/// Layout axis for [`Steps`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum StepsOrientation {
    #[default]
    Horizontal,
    Vertical,
}

/// Definition of a single stage inside a [`Steps`] workflow.
#[derive(Clone, Debug)]
pub struct StepItem {
    pub title: SharedString,
    pub description: Option<SharedString>,
    pub icon: Option<Lucide>,
    pub status: Option<StepStatus>,
}

impl StepItem {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            description: None,
            icon: None,
            status: None,
        }
    }

    pub fn description(mut self, desc: impl Into<SharedString>) -> Self {
        self.description = Some(desc.into());
        self
    }

    pub fn icon(mut self, icon: Lucide) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn status(mut self, status: StepStatus) -> Self {
        self.status = Some(status);
        self
    }
}

/// Resolve effective [`StepStatus`] from an item's explicit override or active wizard index.
pub fn resolve_step_status(
    index: usize,
    current: usize,
    explicit: Option<StepStatus>,
) -> StepStatus {
    if let Some(st) = explicit {
        return st;
    }
    if index < current {
        StepStatus::Completed
    } else if index == current {
        StepStatus::Current
    } else {
        StepStatus::Upcoming
    }
}

#[derive(IntoElement)]
pub struct Steps {
    pub(super) id: ElementId,
    pub(super) style: StyleRefinement,
    pub(super) size: ControlSize,
    pub(super) steps: Vec<StepItem>,
    pub(super) current: Option<usize>,
    pub(super) default_current: usize,
    pub(super) orientation: StepsOrientation,
    pub(super) disabled: bool,
    pub(super) on_select: Option<Arc<dyn Fn(usize, &mut Window, &mut App) + 'static>>,
}

impl Steps {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            size: ControlSize::Md,
            steps: Vec::new(),
            current: None,
            default_current: 0,
            orientation: StepsOrientation::Horizontal,
            disabled: false,
            on_select: None,
        }
    }

    pub fn current(mut self, current: usize) -> Self {
        self.current = Some(current);
        self
    }

    pub fn default_current(mut self, default_current: usize) -> Self {
        self.default_current = default_current;
        self
    }

    pub fn orientation(mut self, orientation: StepsOrientation) -> Self {
        self.orientation = orientation;
        self
    }

    pub fn step(mut self, step: StepItem) -> Self {
        self.steps.push(step);
        self
    }

    pub fn steps(mut self, steps: impl IntoIterator<Item = StepItem>) -> Self {
        self.steps.extend(steps);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_select(
        mut self,
        handler: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some(Arc::new(handler));
        self
    }
}

impl Styled for Steps {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Sizable for Steps {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
}

impl Disableable for Steps {
    fn with_disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_status_resolves_from_current_and_override() {
        assert_eq!(resolve_step_status(0, 2, None), StepStatus::Completed);
        assert_eq!(resolve_step_status(2, 2, None), StepStatus::Current);
        assert_eq!(resolve_step_status(3, 2, None), StepStatus::Upcoming);
        assert_eq!(
            resolve_step_status(1, 2, Some(StepStatus::Error)),
            StepStatus::Error
        );
    }
}
