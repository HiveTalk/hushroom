use anthos_core::Instant;

use gpui::{Entity, Window};

/// Reorder `items` in-place by moving the element at `from` to `to`.
pub fn reorder_vec<T>(items: &mut Vec<T>, from: usize, to: usize) {
    let len = items.len();
    if from >= len || to >= len || from == to {
        return;
    }
    let item = items.remove(from);
    items.insert(to, item);
}

/// Compute the clamped target index during a drag of `delta_px` across slots of `stride_px`.
pub fn compute_drop_index(from: usize, len: usize, delta_px: f32, stride_px: f32) -> usize {
    if len <= 1 || stride_px <= 1.0 {
        return 0;
    }
    let offset = (delta_px / stride_px).round() as isize;
    (from as isize + offset).clamp(0, (len - 1) as isize) as usize
}

/// Compute the target displacement (`-stride`, `+stride`, or `0.0`) for non-dragged slot `idx`
/// when `from` is hovering over `target`.
pub fn target_displacement(idx: usize, from: usize, target: usize, stride_px: f32) -> f32 {
    if idx == from {
        0.0
    } else if from < idx && idx <= target {
        -stride_px
    } else if target <= idx && idx < from {
        stride_px
    } else {
        0.0
    }
}

#[derive(Clone, Default)]
pub(super) struct SortableSession {
    pub(super) active_from: Option<usize>,
    pub(super) dragging: bool,
    pub(super) delta_px: f32,
    pub(super) measured_item_px: f32,
    pub(super) visual_offsets: Vec<f32>,
    pub(super) anim_scheduled: bool,
    pub(super) last_tick: Option<Instant>,
}

pub(super) fn schedule_slide_tick(
    session: &Entity<SortableSession>,
    total: usize,
    gap_px: f32,
    fallback_stride: f32,
    window: &mut Window,
) {
    let weak = session.downgrade();
    window.on_next_frame(move |window, cx| {
        let Some(strong) = weak.upgrade() else {
            return;
        };
        let keep_going = strong.update(cx, |s, cx| {
            let Some(from) = s.active_from.filter(|_| s.dragging) else {
                s.anim_scheduled = false;
                s.last_tick = None;
                return false;
            };

            let now = Instant::now();
            let dt = s
                .last_tick
                .map(|prev| now.duration_since(prev).as_secs_f32())
                .unwrap_or(0.016)
                .clamp(0.001, 0.05);
            s.last_tick = Some(now);

            let cur_stride = if s.measured_item_px > 1.0 {
                (s.measured_item_px + gap_px).max(16.0)
            } else {
                fallback_stride
            };
            let target = compute_drop_index(from, total, s.delta_px, cur_stride);
            s.visual_offsets.resize(total, 0.0);

            let blend = 1.0 - (-24.0 * dt).exp();
            let mut moving = false;
            for i in 0..total {
                let goal = target_displacement(i, from, target, cur_stride);
                let diff = goal - s.visual_offsets[i];
                if diff.abs() <= 0.35 {
                    s.visual_offsets[i] = goal;
                } else {
                    s.visual_offsets[i] += diff * blend;
                    moving = true;
                }
            }

            cx.notify();
            if !moving {
                s.anim_scheduled = false;
                s.last_tick = None;
            }
            moving
        });

        if keep_going {
            schedule_slide_tick(&strong, total, gap_px, fallback_stride, window);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reorders_items_forward_and_backward() {
        let mut v = vec!["a", "b", "c", "d"];
        reorder_vec(&mut v, 0, 2);
        assert_eq!(v, vec!["b", "c", "a", "d"]);
        reorder_vec(&mut v, 3, 1);
        assert_eq!(v, vec!["b", "d", "c", "a"]);
    }

    #[test]
    fn clamps_drop_index_within_bounds() {
        assert_eq!(compute_drop_index(1, 5, -500.0, 40.0), 0);
        assert_eq!(compute_drop_index(1, 5, 82.0, 40.0), 3);
        assert_eq!(compute_drop_index(1, 5, 500.0, 40.0), 4);
    }

    #[test]
    fn computes_sibling_slide_displacements() {
        // Dragging item 0 down to index 2 across stride 54px: items 1 and 2 slide UP (-54px)
        assert_eq!(target_displacement(0, 0, 2, 54.0), 0.0);
        assert_eq!(target_displacement(1, 0, 2, 54.0), -54.0);
        assert_eq!(target_displacement(2, 0, 2, 54.0), -54.0);
        assert_eq!(target_displacement(3, 0, 2, 54.0), 0.0);

        // Dragging item 3 up to index 1 across stride 54px: items 1 and 2 slide DOWN (+54px)
        assert_eq!(target_displacement(0, 3, 1, 54.0), 0.0);
        assert_eq!(target_displacement(1, 3, 1, 54.0), 54.0);
        assert_eq!(target_displacement(2, 3, 1, 54.0), 54.0);
        assert_eq!(target_displacement(3, 3, 1, 54.0), 0.0);
    }
}
