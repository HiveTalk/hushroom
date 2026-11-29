//! Axis-locked pointer-captured drag-to-reorder primitive (`@dnd-kit/sortable` / Framer `Reorder` equivalent).
//!
//! Built on [`PointerDrag`] so fast vertical or horizontal drags never drop pointer capture:
//! - The grabbed item lifts into a floating `absolute()` grip layer (`CursorStyle::ClosedHand`,
//!   elevated shadow, ring highlight) moving 1:1 with the user's cursor.
//! - Non-dragged sibling items smoothly glide (`~140ms` exponential ease-out) around the moving
//!   card via relative offsets while an exact-dimension in-flow spacer preserves 100% constant
//!   outer container height (`0.0px` page reflow).

mod session;

use std::sync::Arc;

use anthos_core::{ActiveTheme, Instant};
use gpui::{
    div, prelude::*, px, AnyElement, App, CursorStyle, ElementId, IntoElement, RenderOnce, Window,
};

use crate::drag::{DragAxis, PointerDrag};
use crate::id::{child_id, slot_id};

pub use session::{compute_drop_index, reorder_vec, target_displacement};
use session::{schedule_slide_tick, SortableSession};

/// Vertical or horizontal drag-reorderable list container.
#[derive(IntoElement)]
pub struct SortableList {
    id: ElementId,
    axis: DragAxis,
    item_stride: f32,
    gap_px: f32,
    items: Vec<AnyElement>,
    on_reorder: Option<Arc<dyn Fn(usize, usize, &mut Window, &mut App) + 'static>>,
}

impl SortableList {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            axis: DragAxis::Vertical,
            item_stride: 44.0,
            gap_px: 0.0,
            items: Vec::new(),
            on_reorder: None,
        }
    }

    pub fn axis(mut self, axis: DragAxis) -> Self {
        self.axis = axis;
        self
    }

    /// Approximate height (vertical) or width (horizontal) of one item in pixels,
    /// used as initial fallback before the first drag frame measures exact bounds.
    pub fn item_stride(mut self, stride_px: f32) -> Self {
        self.item_stride = stride_px.max(16.0);
        self
    }

    pub fn gap(mut self, gap_px: f32) -> Self {
        self.gap_px = gap_px.max(0.0);
        self
    }

    pub fn item(mut self, element: impl IntoElement) -> Self {
        self.items.push(element.into_any_element());
        self
    }

    pub fn items(mut self, elements: impl IntoIterator<Item = impl IntoElement>) -> Self {
        for el in elements {
            self.items.push(el.into_any_element());
        }
        self
    }

    pub fn on_reorder(
        mut self,
        handler: impl Fn(usize, usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_reorder = Some(Arc::new(handler));
        self
    }
}

impl RenderOnce for SortableList {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let total = self.items.len();
        let axis = self.axis;
        let on_reorder = self.on_reorder;

        let session = window.use_keyed_state(
            slot_id(&self.id, "sortable_session"),
            cx,
            |_, _| SortableSession::default(),
        );
        let snap = session.read(cx).clone();
        let item_extent = if snap.measured_item_px > 1.0 {
            snap.measured_item_px
        } else {
            self.item_stride
        };
        let stride = (item_extent + self.gap_px).max(16.0);
        let fallback_stride = (self.item_stride + self.gap_px).max(16.0);
        let gap_px = self.gap_px;
        let target_idx = snap
            .active_from
            .filter(|_| snap.dragging)
            .map(|from| compute_drop_index(from, total, snap.delta_px, stride));

        let is_vertical = matches!(axis, DragAxis::Vertical | DragAxis::Both);
        let mut container = div()
            .id(self.id.clone())
            .relative()
            .flex()
            .w_full()
            .min_w_0()
            .gap(px(gap_px));

        container = if is_vertical {
            container.flex_col()
        } else {
            container.flex_row().items_center()
        };

        // Subtle landing-slot well painted behind all siblings at `target_idx * stride`
        if let Some(target) = target_idx {
            let slot_origin = target as f32 * stride;
            let well = if is_vertical {
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(slot_origin))
                    .h(px(item_extent))
                    .rounded(theme.radius_md())
                    .border_1()
                    .border_color(theme.primary.opacity(0.35))
                    .bg(theme.muted.opacity(0.28))
            } else {
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(slot_origin))
                    .w(px(item_extent))
                    .rounded(theme.radius_md())
                    .border_1()
                    .border_color(theme.primary.opacity(0.35))
                    .bg(theme.muted.opacity(0.28))
            };
            container = container.child(well);
        }

        let mut floating_item: Option<(usize, AnyElement)> = None;

        for (idx, child) in self.items.into_iter().enumerate() {
            let is_dragged = snap.dragging && snap.active_from == Some(idx);

            let slot = if is_dragged {
                floating_item = Some((idx, child));
                // Invisible exact-dimension spacer keeps outer container layout 100% invariant
                // while keeping `PointerDrag` mounted with the same `drag_id` & pointer capture.
                if is_vertical {
                    div().w_full().min_w_0().h(px(item_extent))
                } else {
                    div().h_full().w(px(item_extent))
                }
            } else {
                let offset = snap.visual_offsets.get(idx).copied().unwrap_or(0.0);
                if is_vertical {
                    div()
                        .w_full()
                        .min_w_0()
                        .relative()
                        .top(px(offset))
                        .child(child)
                } else {
                    div()
                        .relative()
                        .left(px(offset))
                        .child(child)
                }
            };

            let sess_start = session.clone();
            let sess_move = session.clone();
            let sess_end = session.clone();
            let reorder_cb = on_reorder.clone();
            let drag_id = child_id(&self.id, "sort_row", idx);

            let drag_wrapped = PointerDrag::new(drag_id, slot)
                .axis(axis)
                .cursor(CursorStyle::OpenHand)
                .active_cursor(CursorStyle::ClosedHand)
                .on_drag_start(move |_, _, app| {
                    sess_start.update(app, |s, _| {
                        s.active_from = Some(idx);
                        s.dragging = false;
                        s.delta_px = 0.0;
                        s.visual_offsets.resize(total, 0.0);
                        s.visual_offsets.fill(0.0);
                        s.anim_scheduled = false;
                        s.last_tick = None;
                    });
                })
                .on_drag_move(move |frame, win, app| {
                    let (delta, measured) = if is_vertical {
                        (
                            f32::from(frame.position.y - frame.start_position.y),
                            f32::from(frame.element_bounds.size.height),
                        )
                    } else {
                        (
                            f32::from(frame.position.x - frame.start_position.x),
                            f32::from(frame.element_bounds.size.width),
                        )
                    };
                    let should_start_tick = sess_move.update(app, |s, app| {
                        if measured > 1.0 {
                            s.measured_item_px = measured;
                        }
                        s.delta_px = delta;
                        if delta.abs() >= 3.0 {
                            s.dragging = true;
                        }
                        let mut kick = false;
                        if s.dragging {
                            let cur_stride = if s.measured_item_px > 1.0 {
                                (s.measured_item_px + gap_px).max(16.0)
                            } else {
                                fallback_stride
                            };
                            let target = compute_drop_index(idx, total, delta, cur_stride);
                            s.visual_offsets.resize(total, 0.0);
                            let needs_slide = (0..total).any(|i| {
                                let goal = target_displacement(i, idx, target, cur_stride);
                                (s.visual_offsets[i] - goal).abs() > 0.35
                            });
                            if needs_slide && !s.anim_scheduled {
                                s.anim_scheduled = true;
                                s.last_tick = Some(Instant::now());
                                kick = true;
                            }
                            app.notify();
                        }
                        kick
                    });
                    if should_start_tick {
                        schedule_slide_tick(&sess_move, total, gap_px, fallback_stride, win);
                    }
                })
                .on_drag_end(move |win, app| {
                    let (was_dragging, from_opt, end_delta, end_measured) = {
                        let r = sess_end.read(app);
                        (r.dragging, r.active_from, r.delta_px, r.measured_item_px)
                    };
                    sess_end.update(app, |s, app| {
                        s.active_from = None;
                        s.dragging = false;
                        s.delta_px = 0.0;
                        s.visual_offsets.fill(0.0);
                        s.anim_scheduled = false;
                        s.last_tick = None;
                        if was_dragging {
                            app.notify();
                        }
                    });
                    if was_dragging {
                        if let Some(from) = from_opt {
                            let end_stride = if end_measured > 1.0 {
                                (end_measured + gap_px).max(16.0)
                            } else {
                                fallback_stride
                            };
                            let to = compute_drop_index(from, total, end_delta, end_stride);
                            if from != to {
                                if let Some(ref cb) = reorder_cb {
                                    cb(from, to, win, app);
                                }
                            }
                        }
                    }
                });

            container = if is_vertical {
                container.child(div().w_full().min_w_0().child(drag_wrapped))
            } else {
                container.child(div().child(drag_wrapped))
            };
        }

        // Paint the floating gripped tile LAST so it stays elevated above every sliding sibling
        if let Some((from, dragged_child)) = floating_item {
            let max_origin = (total.saturating_sub(1) as f32) * stride;
            let float_pos = (from as f32 * stride + snap.delta_px).clamp(-6.0, max_origin + 6.0);
            let gripped = if is_vertical {
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(float_pos))
                    .rounded(theme.radius_md())
                    .bg(theme.card)
                    .border_1()
                    .border_color(theme.ring)
                    .shadow_lg()
                    .cursor(CursorStyle::ClosedHand)
                    .child(dragged_child)
            } else {
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(float_pos))
                    .w(px(item_extent))
                    .rounded(theme.radius_md())
                    .bg(theme.card)
                    .border_1()
                    .border_color(theme.ring)
                    .shadow_lg()
                    .cursor(CursorStyle::ClosedHand)
                    .child(dragged_child)
            };
            container = container.child(gripped);
        }

        container
    }
}
