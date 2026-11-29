//! Resizable split panel layout matching `shadcn/ui` v4 (`registry/new-york-v4/ui/resizable.tsx`).
//!
//! Powered by [`anthos_primitives::PointerDrag`] (W3C `setPointerCapture` window drag)
//! and [`anthos_primitives::Controllable`], supporting 1:1 mouse scrubbing in both
//! `Horizontal` and `Vertical` orientations, nested panel groups, and keyboard
//! `Arrow` / `Home` / `End` splitter adjustments.

mod render;

use std::sync::Arc;

use gpui::{AnyElement, App, ElementId, IntoElement, StyleRefinement, Styled, Window};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ResizableOrientation {
    #[default]
    Horizontal,
    Vertical,
}

pub enum ResizableEntry {
    Panel(ResizablePanel),
    Handle(ResizableHandle),
}

pub trait IntoResizableItem {
    fn into_resizable_item(self) -> ResizableEntry;
}

impl IntoResizableItem for ResizablePanel {
    fn into_resizable_item(self) -> ResizableEntry {
        ResizableEntry::Panel(self)
    }
}

impl IntoResizableItem for ResizableHandle {
    fn into_resizable_item(self) -> ResizableEntry {
        ResizableEntry::Handle(self)
    }
}

/// A split panel layout container with automatic 1:1 drag & keyboard resizing.
#[derive(IntoElement)]
pub struct ResizablePanelGroup {
    pub(super) id: ElementId,
    pub(super) style: StyleRefinement,
    pub(super) orientation: ResizableOrientation,
    pub(super) frameless: bool,
    pub(super) entries: Vec<ResizableEntry>,
}

impl ResizablePanelGroup {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            orientation: ResizableOrientation::Horizontal,
            frameless: false,
            entries: Vec::new(),
        }
    }

    pub fn orientation(mut self, orientation: ResizableOrientation) -> Self {
        self.orientation = orientation;
        self
    }

    /// Omit the outer rounded border frame when mounted flush against a full-bleed window shell.
    pub fn frameless(mut self, frameless: bool) -> Self {
        self.frameless = frameless;
        self
    }

    pub fn child(mut self, child: impl IntoResizableItem) -> Self {
        self.entries.push(child.into_resizable_item());
        self
    }
}

impl Styled for ResizablePanelGroup {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

/// A panel inside a [`ResizablePanelGroup`].
pub struct ResizablePanel {
    pub(super) id: ElementId,
    pub(super) default_size: Option<f32>,
    pub(super) min_size: f32,
    pub(super) children: Vec<AnyElement>,
}

impl ResizablePanel {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            default_size: None,
            min_size: 0.10,
            children: Vec::new(),
        }
    }

    /// Initial fraction (`0.0..=1.0` or `0.0..=100.0` percentage) of the group axis.
    pub fn default_size(mut self, size: f32) -> Self {
        let normalized = if size > 1.0 { size / 100.0 } else { size };
        self.default_size = Some(normalized.clamp(0.05, 0.95));
        self
    }

    pub fn min_size(mut self, min_size: f32) -> Self {
        let normalized = if min_size > 1.0 {
            min_size / 100.0
        } else {
            min_size
        };
        self.min_size = normalized.clamp(0.05, 0.45);
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }
}

/// A draggable divider between two [`ResizablePanel`]s.
pub struct ResizableHandle {
    pub(super) id: ElementId,
    pub(super) with_handle: bool,
    pub(super) orientation: Option<ResizableOrientation>,
    pub(super) on_drag: Option<Arc<dyn Fn(f32, &mut Window, &mut App) + 'static>>,
}

impl ResizableHandle {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            with_handle: false,
            orientation: None,
            on_drag: None,
        }
    }

    pub fn with_handle(mut self, with_handle: bool) -> Self {
        self.with_handle = with_handle;
        self
    }

    pub fn orientation(mut self, orientation: ResizableOrientation) -> Self {
        self.orientation = Some(orientation);
        self
    }

    pub fn on_drag(
        mut self,
        handler: impl Fn(f32, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_drag = Some(Arc::new(handler));
        self
    }
}

pub(super) fn compute_initial_fractions(panels: &[&ResizablePanel]) -> Vec<f32> {
    let n = panels.len();
    if n == 0 {
        return Vec::new();
    }
    let mut specified_sum = 0.0f32;
    let mut unspecified_count = 0usize;
    for p in panels {
        if let Some(s) = p.default_size {
            specified_sum += s;
        } else {
            unspecified_count += 1;
        }
    }
    let fallback = if unspecified_count > 0 {
        ((1.0 - specified_sum).max(0.1 * unspecified_count as f32)) / (unspecified_count as f32)
    } else {
        0.0
    };
    let mut raw: Vec<f32> = panels
        .iter()
        .map(|p| p.default_size.unwrap_or(fallback).max(p.min_size))
        .collect();
    let total: f32 = raw.iter().sum::<f32>().max(f32::EPSILON);
    for r in &mut raw {
        *r /= total;
    }
    raw
}

pub(super) fn adjust_pair(
    ratios: &mut [f32],
    left_idx: usize,
    delta_ratio: f32,
    min_a: f32,
    min_b: f32,
) {
    if left_idx + 1 >= ratios.len() {
        return;
    }
    let pair_sum = ratios[left_idx] + ratios[left_idx + 1];
    let next_left = (ratios[left_idx] + delta_ratio).clamp(min_a, (pair_sum - min_b).max(min_a));
    ratios[left_idx] = next_left;
    ratios[left_idx + 1] = (pair_sum - next_left).max(min_b);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adjust_pair_conserves_sum_and_clamps_minimums() {
        let mut ratios = vec![0.35, 0.65];
        adjust_pair(&mut ratios, 0, 0.20, 0.10, 0.10);
        assert!((ratios[0] - 0.55).abs() < 1e-5);
        assert!((ratios[1] - 0.45).abs() < 1e-5);

        adjust_pair(&mut ratios, 0, 0.90, 0.10, 0.10);
        assert!((ratios[0] - 0.90).abs() < 1e-5);
        assert!((ratios[1] - 0.10).abs() < 1e-5);
    }
}
