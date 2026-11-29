//! Guided spotlight walkthrough card matching `shadcn/ui` v4 (`registry/new-york-v4/ui/tour.tsx`).

mod render;

use std::sync::Arc;

use anthos_primitives::DockCorner;
use gpui::{App, ElementId, IntoElement, Pixels, SharedString, StyleRefinement, Styled, Window, px};

/// Definition of a single spotlight anchor stop in [`Tour`].
#[derive(Clone, Debug)]
pub struct TourStep {
    pub target_label: SharedString,
    pub title: SharedString,
    pub description: SharedString,
}

impl TourStep {
    pub fn new(
        target_label: impl Into<SharedString>,
        title: impl Into<SharedString>,
        description: impl Into<SharedString>,
    ) -> Self {
        Self {
            target_label: target_label.into(),
            title: title.into(),
            description: description.into(),
        }
    }
}

/// Rendering mode for [`Tour`]: inline card or viewport-corner docked overlay via [`ViewportDock`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TourPlacement {
    #[default]
    Inline,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl TourPlacement {
    pub(super) fn dock_corner(self) -> Option<DockCorner> {
        match self {
            Self::Inline => None,
            Self::TopLeft => Some(DockCorner::TopLeft),
            Self::TopRight => Some(DockCorner::TopRight),
            Self::BottomLeft => Some(DockCorner::BottomLeft),
            Self::BottomRight => Some(DockCorner::BottomRight),
        }
    }
}

#[derive(IntoElement)]
pub struct Tour {
    pub(super) id: ElementId,
    pub(super) style: StyleRefinement,
    pub(super) steps: Vec<TourStep>,
    pub(super) open: Option<bool>,
    pub(super) default_open: bool,
    pub(super) current_step: Option<usize>,
    pub(super) default_step: usize,
    pub(super) placement: TourPlacement,
    pub(super) inset: Pixels,
    pub(super) on_step_change: Option<Arc<dyn Fn(usize, &mut Window, &mut App) + 'static>>,
    pub(super) on_open_change: Option<Arc<dyn Fn(bool, &mut Window, &mut App) + 'static>>,
}

impl Tour {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            steps: Vec::new(),
            open: None,
            default_open: true,
            current_step: None,
            default_step: 0,
            placement: TourPlacement::Inline,
            inset: px(20.0),
            on_step_change: None,
            on_open_change: None,
        }
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = Some(open);
        self
    }

    pub fn default_open(mut self, default_open: bool) -> Self {
        self.default_open = default_open;
        self
    }

    pub fn current_step(mut self, step: usize) -> Self {
        self.current_step = Some(step);
        self
    }

    pub fn default_step(mut self, step: usize) -> Self {
        self.default_step = step;
        self
    }

    pub fn step(mut self, step: TourStep) -> Self {
        self.steps.push(step);
        self
    }

    pub fn steps(mut self, steps: impl IntoIterator<Item = TourStep>) -> Self {
        self.steps.extend(steps);
        self
    }

    /// Dock the tour card to `BottomRight` via [`ViewportDock`] when `true`, or render inline when `false`.
    pub fn docked(mut self, docked: bool) -> Self {
        self.placement = if docked {
            TourPlacement::BottomRight
        } else {
            TourPlacement::Inline
        };
        self
    }

    pub fn placement(mut self, placement: TourPlacement) -> Self {
        self.placement = placement;
        self
    }

    pub fn inset(mut self, inset: Pixels) -> Self {
        self.inset = inset;
        self
    }

    pub fn on_step_change(
        mut self,
        handler: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_step_change = Some(Arc::new(handler));
        self
    }

    pub fn on_open_change(
        mut self,
        handler: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open_change = Some(Arc::new(handler));
        self
    }
}

impl Styled for Tour {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tour_placement_maps_to_expected_dock_corner() {
        assert_eq!(TourPlacement::Inline.dock_corner(), None);
        assert_eq!(
            TourPlacement::BottomRight.dock_corner(),
            Some(DockCorner::BottomRight)
        );
    }
}
