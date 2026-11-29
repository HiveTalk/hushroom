//! Smooth height-and-opacity expand/collapse container (`Radix CollapsibleContent` / `AccordionContent`).
//!
//! Measures the child's intrinsic natural height (`flex_shrink: 0`) during `prepaint`
//! and animates the outer layout box height between `0px` and `measured_height` with
//! `ContentMask` clipping and mid-flight reversal support.

use std::time::Duration;

use anthos_core::{motion, Instant};
use gpui::{
    div, prelude::*, px, relative, AnyElement, App, Bounds, ContentMask, Display, Element,
    ElementId, FlexDirection, GlobalElementId, InspectorElementId, IntoElement, LayoutId, Pixels,
    Style, Window,
};

use crate::id::slot_id;

struct CollapseCell {
    from_val: f32,
    to_open: bool,
    started_at: Instant,
    duration: Duration,
    measured_height: Option<Pixels>,
}

impl CollapseCell {
    fn value_at(&self, now: Instant) -> (f32, bool) {
        let target = if self.to_open { 1.0 } else { 0.0 };
        if motion::reduced_motion() || self.duration.is_zero() {
            return (target, false);
        }
        let t = ((now.saturating_duration_since(self.started_at)).as_secs_f32()
            / self.duration.as_secs_f32())
        .clamp(0.0, 1.0);
        let eased_t = motion::ease_out_cubic(t);
        let val = self.from_val + (target - self.from_val) * eased_t;
        (val, t < 1.0)
    }
}

pub struct CollapseLayoutState {
    inner: Option<AnyElement>,
    inner_layout_id: Option<LayoutId>,
    clip: bool,
    state: gpui::Entity<CollapseCell>,
}

pub struct Collapse {
    id: ElementId,
    is_open: bool,
    duration: Duration,
    child: Option<AnyElement>,
}

impl Collapse {
    pub fn new(id: impl Into<ElementId>, is_open: bool) -> Self {
        Self {
            id: id.into(),
            is_open,
            duration: motion::collapse(),
            child: None,
        }
    }

    pub fn spec(mut self, duration: Duration) -> Self {
        self.duration = duration;
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.child = Some(child.into_any_element());
        self
    }

    pub fn child_opt(mut self, child: Option<AnyElement>) -> Self {
        self.child = child;
        self
    }
}

impl Element for Collapse {
    type RequestLayoutState = CollapseLayoutState;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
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
        let now = Instant::now();
        let initial_open = self.is_open;
        let spec_dur = self.duration;

        let state = window.use_keyed_state(slot_id(&self.id, "collapse"), cx, |_, _| CollapseCell {
            from_val: if initial_open { 1.0 } else { 0.0 },
            to_open: initial_open,
            started_at: now - spec_dur,
            duration: spec_dur,
            measured_height: None,
        });

        let (factor, animating, measured_height) = state.update(cx, |cell, _| {
            let (cur, _) = cell.value_at(now);
            if cell.to_open != self.is_open {
                cell.from_val = cur;
                cell.to_open = self.is_open;
                cell.started_at = now;
                cell.duration = self.duration;
            }
            let (val, in_flight) = cell.value_at(now);
            (val, in_flight, cell.measured_height)
        });

        if animating {
            window.request_animation_frame();
        }

        let mounted = self.is_open || factor > 0.001;
        if !mounted || self.child.is_none() {
            let mut empty = Style::default();
            empty.size.width = relative(1.0).into();
            empty.size.height = px(0.0).into();
            return (
                window.request_layout(empty, [], cx),
                CollapseLayoutState {
                    inner: None,
                    inner_layout_id: None,
                    clip: false,
                    state,
                },
            );
        }

        let child = self.child.take().unwrap();
        let mut inner = div()
            .w_full()
            .flex_shrink_0()
            .opacity(factor.clamp(0.0, 1.0))
            .child(child)
            .into_any_element();

        let inner_layout_id = inner.request_layout(window, cx);

        let mut outer = Style::default();
        outer.display = Display::Flex;
        outer.flex_direction = FlexDirection::Column;
        outer.size.width = relative(1.0).into();

        let clip = factor < 0.999;
        if clip {
            let h = measured_height.unwrap_or_else(|| {
                window.request_animation_frame();
                px(0.0)
            });
            outer.size.height = (h * factor).into();
        }

        let layout_id = window.request_layout(outer, [inner_layout_id], cx);
        (
            layout_id,
            CollapseLayoutState {
                inner: Some(inner),
                inner_layout_id: Some(inner_layout_id),
                clip,
                state,
            },
        )
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        if let Some(inner_layout_id) = layout.inner_layout_id {
            let natural_h = window.layout_bounds(inner_layout_id).size.height;
            layout.state.update(cx, |cell, _| {
                cell.measured_height = Some(natural_h);
            });
        }
        if let Some(inner) = layout.inner.as_mut() {
            let mask = layout.clip.then_some(ContentMask { bounds });
            window.with_content_mask(mask, |window| {
                inner.prepaint(window, cx);
            });
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(inner) = layout.inner.as_mut() {
            let mask = layout.clip.then_some(ContentMask { bounds });
            window.with_content_mask(mask, |window| {
                inner.paint(window, cx);
            });
        }
    }
}
