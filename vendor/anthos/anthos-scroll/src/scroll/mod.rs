mod physics;
mod viewport;

use anthos_core::Instant;

use gpui::{point, px, Context, ScrollHandle, Window};

pub use viewport::SmoothScrollViewport;

/// Browser-grade compositor smooth scrolling controller for GPUI.
///
/// Implements the exact scrolling physics of modern browser engines (Chromium / Blink):
/// 1. **Zero-Latency Touchpad / Trackpad Tracking:** Applies `ScrollDelta::Pixels` 1:1 immediately
///    at display refresh rate (120–240Hz), bypassing animation curves completely.
/// 2. **Browser-Grade Impulse Ease-Out for Notched Wheels:** Instead of sluggish springs that hesitate
///    at frame 0 with zero velocity, uses a snappy 140ms Cubic Ease-Out curve where the very first frame
///    absorbs ~30% of the delta. This matches the tactile click of mechanical wheel notches.
/// 3. **Momentum Flinging:** Rapid wheel notches coalesce and accelerate smoothly, allowing the user
///    to traverse long pages with effortless finger flicks.
pub struct SmoothScrollState {
    pub(super) scroll_handle: ScrollHandle,
    pub(super) current_y: f32,
    pub(super) target_y: f32,
    pub(super) start_y: f32,
    pub(super) anim_start: Option<Instant>,
    pub(super) anim_duration_ms: f32,
    pub(super) is_animating: bool,
    pub(super) pixels_per_line: f32,
    pub(super) last_wheel_time: Option<Instant>,
    pub(super) consecutive_wheels: u32,
    pub(super) is_dragging_thumb: bool,
    pub(super) drag_start_mouse_y: f32,
    pub(super) drag_start_scroll_y: f32,
    pub(super) stick_to_bottom: bool,
    pub(super) user_scrolled_up: bool,
    pub(super) pending_scroll_to_bottom: bool,
    pub(super) last_observed_max_y: f32,
    pub(super) last_observed_viewport_w: f32,
    pub(super) last_observed_viewport_h: f32,
}

impl SmoothScrollState {
    pub fn new() -> Self {
        Self {
            scroll_handle: ScrollHandle::new(),
            current_y: 0.0,
            target_y: 0.0,
            start_y: 0.0,
            anim_start: None,
            anim_duration_ms: 140.0,
            is_animating: false,
            pixels_per_line: 38.0,
            last_wheel_time: None,
            consecutive_wheels: 0,
            is_dragging_thumb: false,
            drag_start_mouse_y: 0.0,
            drag_start_scroll_y: 0.0,
            stick_to_bottom: false,
            user_scrolled_up: false,
            pending_scroll_to_bottom: false,
            last_observed_max_y: 0.0,
            last_observed_viewport_w: 0.0,
            last_observed_viewport_h: 0.0,
        }
    }

    /// Create a scroll state configured for live chat / log streams that stay pinned to the
    /// bottom as new items arrive until the user manually scrolls upward.
    pub fn new_sticky() -> Self {
        let mut s = Self::new();
        s.stick_to_bottom = true;
        s.pending_scroll_to_bottom = true;
        s
    }

    pub fn set_stick_to_bottom(&mut self, sticky: bool) {
        self.stick_to_bottom = sticky;
    }

    pub fn is_animating(&self) -> bool {
        self.is_animating
    }

    pub fn is_dragging_thumb(&self) -> bool {
        self.is_dragging_thumb
    }

    pub fn is_user_scrolled_up(&self) -> bool {
        self.user_scrolled_up
    }

    pub fn reset_user_scrolled_up(&mut self) {
        self.user_scrolled_up = false;
    }

    /// Returns `true` when the scroll viewport is at (or gliding to) the bottom within `threshold_px`.
    pub fn is_near_bottom(&self, threshold_px: f32) -> bool {
        if self.stick_to_bottom
            && !self.user_scrolled_up
            && (self.is_animating || self.pending_scroll_to_bottom)
        {
            return true;
        }
        let max_y = self.max_offset_y();
        if max_y <= 1.0 {
            return true;
        }
        let ref_y = if self.is_animating {
            self.target_y.max(self.current_y)
        } else {
            self.current_y
        };
        (max_y - ref_y) <= threshold_px.max(4.0)
    }

    /// Re-targets an active sticky glide in place when additional bottom content arrives mid-flight.
    pub(super) fn retarget_sticky_glide(&mut self, max_y: f32) {
        if max_y > self.target_y + 0.5 {
            self.start_y = self.current_y;
            self.target_y = max_y;
            self.anim_start = Some(Instant::now());
            self.anim_duration_ms = 135.0;
        }
    }

    pub fn handle(&self) -> &ScrollHandle {
        &self.scroll_handle
    }

    pub fn max_offset_y(&self) -> f32 {
        f32::from(self.scroll_handle.max_offset().y).max(0.0)
    }

    pub fn viewport_height(&self) -> f32 {
        let h = f32::from(self.scroll_handle.bounds().size.height);
        if h > 1.0 {
            h
        } else {
            300.0
        }
    }

    pub fn current_offset_y(&self) -> f32 {
        self.current_y
    }

    /// Returns the current vertical scroll offset in pixels (`0.0..=max_offset_y()`).
    pub fn scroll_y(&self) -> f32 {
        self.current_y
    }

    /// Synchronously locks the vertical scroll position to `y` (clamped to `0.0..=max_offset_y()`)
    /// without starting an animation loop, updating the underlying `ScrollHandle` immediately.
    pub fn set_scroll_y_synced(&mut self, y: f32) {
        let safe_y = if y.is_finite() { y } else { 0.0 };
        let clamped = safe_y.clamp(0.0, self.max_offset_y());
        self.current_y = clamped;
        self.target_y = clamped;
        self.start_y = clamped;
        self.is_animating = false;
        self.anim_start = None;
        self.scroll_handle.set_offset(point(px(0.0), px(-clamped)));
    }

    /// Synchronizes internal state if content size changed (e.g. tab switch or window resize).
    pub fn clamp_to_bounds(&mut self) {
        let has_measured_viewport = f32::from(self.scroll_handle.bounds().size.height) > 1.0;
        let max_y = self.max_offset_y();
        if max_y > 0.0 || has_measured_viewport {
            if self.target_y > max_y {
                self.target_y = max_y;
            }
            if self.current_y > max_y {
                self.current_y = max_y;
                self.start_y = max_y;
                self.is_animating = false;
                self.anim_start = None;
                self.apply_offset();
            }
        }
    }

    pub(super) fn apply_offset(&self) {
        self.scroll_handle
            .set_offset(point(px(0.0), px(-self.current_y)));
    }

    pub fn scroll_to_top(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.scroll_to_offset(0.0, window, cx);
    }

    /// Smoothly glide to an exact vertical offset `target_y` (clamped to `0.0..=max_offset_y()`),
    /// scheduling immediate frame redraws so nested and keyed scroll viewports always animate cleanly.
    pub fn scroll_to_offset(&mut self, target_y: f32, window: &mut Window, cx: &mut Context<Self>) {
        let max_y = self.max_offset_y();
        let clamped = if target_y.is_finite() {
            target_y.clamp(0.0, max_y)
        } else {
            0.0
        };
        if (clamped - self.current_y).abs() < 0.75 {
            self.current_y = clamped;
            self.target_y = clamped;
            self.start_y = clamped;
            self.is_animating = false;
            self.anim_start = None;
            self.apply_offset();
            cx.notify();
            window.refresh();
            return;
        }
        self.start_y = self.current_y;
        self.target_y = clamped;
        self.anim_start = Some(Instant::now());
        self.anim_duration_ms = 135.0;
        self.start_glide_loop(window, cx);
        cx.notify();
        window.refresh();
    }

    /// Smoothly glide to the true bottom of the scroll content, handling both already-laid-out
    /// viewports and newly mounted/appended turns whose `max_offset_y()` resolves on the next frame.
    pub fn scroll_to_bottom(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.user_scrolled_up = false;
        let known_max = self.max_offset_y();
        if known_max > 0.5 {
            self.scroll_to_offset(known_max, window, cx);
        } else {
            self.pending_scroll_to_bottom = true;
            self.scroll_handle.scroll_to_bottom();
            cx.notify();
            window.refresh();
        }
        let weak = cx.entity().downgrade();
        window.on_next_frame(move |window, cx| {
            let _ = weak.update(cx, |this, cx| {
                let max_y = this.max_offset_y();
                this.last_observed_max_y = max_y;
                if this.pending_scroll_to_bottom {
                    this.pending_scroll_to_bottom = false;
                    this.current_y = max_y;
                    this.target_y = max_y;
                    this.start_y = max_y;
                    this.apply_offset();
                    cx.notify();
                } else if max_y > known_max + 0.5 && !this.user_scrolled_up {
                    this.scroll_to_offset(max_y, window, cx);
                }
            });
            window.refresh();
        });
    }
}

/// Computes the intelligent vertical scroll offset when revealing a newly populated or streaming
/// conversational reply turn:
///
/// - **Fits without a full-page scroll** (`turn_height + top_breathing + bottom_breathing <= viewport_height`):
///   returns `max_offset_y` so the **entire new reply** sits cleanly above the bottom composer.
/// - **Exceeds a single viewport page** (`turn_height + top_breathing + bottom_breathing > viewport_height`):
///   returns `(turn_top_y - top_breathing).clamp(0.0, max_offset_y)` so the viewport anchors cleanly
///   at the **top of the new reply** instead of scrolling past its opening lines.
#[inline]
pub fn compute_intelligent_turn_scroll_y(
    turn_top_y: f32,
    turn_height: f32,
    viewport_height: f32,
    max_offset_y: f32,
) -> f32 {
    let max_y = max_offset_y.max(0.0);
    if max_y <= 0.5 {
        return 0.0;
    }
    let vp_h = viewport_height.max(120.0);
    let top_breathing = 16.0_f32;
    let bottom_breathing = 32.0_f32;
    if turn_height.max(0.0) + top_breathing + bottom_breathing <= vp_h {
        max_y
    } else {
        (turn_top_y.max(0.0) - top_breathing).clamp(0.0, max_y)
    }
}

impl Default for SmoothScrollState {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intelligent_turn_scroll_goes_to_bottom_when_reply_fits_viewport() {
        // Viewport is 720px tall; newly appended Gauntlet digest is 240px tall at content y = 900.
        // Total content = 900 + 240 + 32 = 1172 -> max_offset_y = 452.
        // Because 240 + 48 <= 720 (does NOT require a full-page scroll), scrolls to bottom (452.0).
        let y = compute_intelligent_turn_scroll_y(900.0, 240.0, 720.0, 452.0);
        assert!((y - 452.0).abs() < 1e-4);
    }

    #[test]
    fn intelligent_turn_scroll_anchors_to_turn_top_when_reply_exceeds_viewport() {
        // Viewport is 720px tall; newly appended long editorial reply is 1180px tall at content y = 900.
        // Total content = 900 + 1180 + 32 = 2112 -> max_offset_y = 1392.
        // Because 1180 + 48 > 720 (requires > 1 full page scroll), anchors cleanly at turn_top - 16 = 884.0!
        let y = compute_intelligent_turn_scroll_y(900.0, 1180.0, 720.0, 1392.0);
        assert!((y - 884.0).abs() < 1e-4);
    }

    #[test]
    fn intelligent_turn_scroll_clamps_first_turn_and_zero_overflow() {
        // Short thread with zero overflow stays at 0.0
        assert_eq!(compute_intelligent_turn_scroll_y(24.0, 180.0, 720.0, 0.0), 0.0);
        // Very first turn taller than viewport anchors at (24 - 16) = 8.0
        let y = compute_intelligent_turn_scroll_y(24.0, 1100.0, 720.0, 412.0);
        assert!((y - 8.0).abs() < 1e-4);
    }

    #[test]
    fn sticky_glide_retargets_in_place_when_messages_arrive_mid_animation() {
        let mut s = SmoothScrollState::new_sticky();
        s.pending_scroll_to_bottom = false;
        s.is_animating = true;
        s.current_y = 200.0;
        s.start_y = 180.0;
        s.target_y = 320.0;
        assert!(s.is_near_bottom(32.0));

        // Second message arrives during glide, pushing target_y further down cleanly.
        s.retarget_sticky_glide(480.0);
        assert!((s.start_y - 200.0).abs() < 1e-4);
        assert!((s.target_y - 480.0).abs() < 1e-4);
        assert!(s.is_near_bottom(32.0));
    }
}
