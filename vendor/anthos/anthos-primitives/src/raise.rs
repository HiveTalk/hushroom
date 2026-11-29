//! Hierarchical z-order overlay elevation (`raise`).
//!
//! Automatically increments deferred draw priority when floating surfaces nest
//! inside one another (e.g. a `Select` or `Tooltip` opened inside a `Dialog` or
//! `Popover`), eliminating manual z-index bookkeeping across components.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, Pixels, Window,
};

thread_local! {
    static OVERLAY_STATE: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
}

/// Returns the active hierarchical overlay nesting depth during `prepaint` (`0` at root).
#[inline]
pub fn current_overlay_depth() -> usize {
    OVERLAY_STATE.with(|c| c.get().0)
}

/// Returns the effective priority of the enclosing overlay during `prepaint` (`0` at root).
#[inline]
pub fn current_overlay_priority() -> usize {
    OVERLAY_STATE.with(|c| c.get().1)
}

/// Pure helper computing the effective deferred draw priority for `base_priority` at `nesting_depth`.
#[inline]
pub fn compute_overlay_priority(base_priority: usize, nesting_depth: usize) -> usize {
    base_priority + nesting_depth * 10
}

/// Computes effective deferred draw priority for a raised overlay, guaranteeing nested overlays
/// always paint above their enclosing parent overlay (e.g. a `Select(60)` inside a `Sheet(85)`
/// resolves to `95`, above the `Sheet`).
#[inline]
pub fn compute_nested_overlay_priority(
    base_priority: usize,
    parent_priority: usize,
    nesting_depth: usize,
) -> usize {
    if parent_priority == 0 {
        base_priority
    } else {
        (parent_priority + 10).max(compute_overlay_priority(base_priority, nesting_depth))
    }
}

struct OverlayDepthGuard {
    prev: (usize, usize),
}

impl OverlayDepthGuard {
    #[inline]
    fn enter(depth: usize, priority: usize) -> Self {
        let prev = OVERLAY_STATE.with(|cell| {
            let old = cell.get();
            cell.set((depth, priority));
            old
        });
        Self { prev }
    }

    #[cfg(test)]
    #[inline]
    fn increment() -> (Self, usize) {
        let (prev_depth, prev_prio) = OVERLAY_STATE.with(Cell::get);
        let next = prev_depth + 1;
        (Self::enter(next, prev_prio), next)
    }
}

impl Drop for OverlayDepthGuard {
    #[inline]
    fn drop(&mut self) {
        OVERLAY_STATE.with(|cell| cell.set(self.prev));
    }
}

/// Internal scope wrapper that restores the parent overlay's nesting depth while
/// GPUI's multi-round `prepaint_deferred_draws` prepaints the deferred child subtree.
struct RaisedScope {
    state_slot: Rc<Cell<(usize, usize)>>,
    child: AnyElement,
}

impl Element for RaisedScope {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let layout_id = self.child.request_layout(window, cx);
        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (depth, prio) = self.state_slot.get();
        let _guard = OverlayDepthGuard::enter(depth, prio);
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

/// Elevate `child` into GPUI's deferred draw pass with automatic nesting-aware z-order priority.
pub fn raise(base_priority: usize, child: impl IntoElement) -> RaisedOverlay {
    let state_slot = Rc::new(Cell::new((0, 0)));
    let scoped = RaisedScope {
        state_slot: state_slot.clone(),
        child: child.into_any_element(),
    }
    .into_any_element();
    RaisedOverlay {
        base_priority,
        state_slot,
        child: Some(scoped),
    }
}

/// Nesting-aware replacement for `gpui::Deferred` constructed via [`raise`].
pub struct RaisedOverlay {
    base_priority: usize,
    state_slot: Rc<Cell<(usize, usize)>>,
    child: Option<AnyElement>,
}

impl RaisedOverlay {
    pub fn with_priority(mut self, base_priority: usize) -> Self {
        self.base_priority = base_priority;
        self
    }

    pub fn priority(mut self, base_priority: usize) -> Self {
        self.base_priority = base_priority;
        self
    }
}

impl Element for RaisedOverlay {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let layout_id = self.child.as_mut().unwrap().request_layout(window, cx);
        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        _cx: &mut App,
    ) {
        let (prev_depth, parent_priority) = OVERLAY_STATE.with(Cell::get);
        let next_depth = prev_depth + 1;
        let effective_priority =
            compute_nested_overlay_priority(self.base_priority, parent_priority, prev_depth);
        let _guard = OverlayDepthGuard::enter(next_depth, effective_priority);
        self.state_slot.set((next_depth, effective_priority));
        let child = self.child.take().unwrap();
        let element_offset = window.element_offset();
        window.defer_draw(child, element_offset, effective_priority, None);
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        _window: &mut Window,
        _cx: &mut App,
    ) {
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_hierarchical_overlay_priorities() {
        assert_eq!(compute_overlay_priority(50, 0), 50);
        assert_eq!(compute_overlay_priority(50, 1), 60);
        assert_eq!(compute_overlay_priority(50, 2), 70);
        assert_eq!(compute_overlay_priority(90, 3), 120);
    }

    #[test]
    fn nested_overlay_always_outranks_enclosing_modal_or_sheet() {
        assert_eq!(compute_nested_overlay_priority(85, 0, 0), 85);
        assert_eq!(compute_nested_overlay_priority(60, 85, 1), 95);
        assert_eq!(compute_nested_overlay_priority(60, 90, 1), 100);
        assert_eq!(compute_nested_overlay_priority(60, 100, 2), 110);
    }

    #[test]
    fn depth_guard_tracks_and_restores_nesting() {
        assert_eq!(current_overlay_depth(), 0);
        assert_eq!(current_overlay_priority(), 0);
        {
            let (_g1, d1) = OverlayDepthGuard::increment();
            assert_eq!(d1, 1);
            assert_eq!(current_overlay_depth(), 1);
            {
                let (_g2, d2) = OverlayDepthGuard::increment();
                assert_eq!(d2, 2);
                assert_eq!(current_overlay_depth(), 2);
            }
            assert_eq!(current_overlay_depth(), 1);
        }
        assert_eq!(current_overlay_depth(), 0);
    }
}
