use anthos_core::Instant;

use gpui::{Context, ScrollDelta, ScrollEvent, Window};

use super::SmoothScrollState;

impl SmoothScrollState {
    /// Synchronizes `SmoothScrollState` offsets immediately after `scroll_container::prepaint`
    /// has resolved Taffy's layout bounds. Returns `(metrics_changed, should_glide_sticky)`.
    pub(super) fn sync_from_handle_after_prepaint(&mut self) -> (bool, bool) {
        let max_y = self.max_offset_y();
        let prev_max = self.last_observed_max_y;
        let max_changed = (max_y - prev_max).abs() > 0.5;
        let grew = max_y > prev_max + 0.5;
        self.last_observed_max_y = max_y;

        let vp_size = self.scroll_handle.bounds().size;
        let vp_w = f32::from(vp_size.width).max(0.0);
        let vp_h = f32::from(vp_size.height).max(0.0);
        let had_prev_vp =
            self.last_observed_viewport_w > 1.0 && self.last_observed_viewport_h > 1.0;
        let viewport_changed = had_prev_vp
            && ((vp_w - self.last_observed_viewport_w).abs() > 0.5
                || (vp_h - self.last_observed_viewport_h).abs() > 0.5);
        if vp_w > 1.0 && vp_h > 1.0 {
            self.last_observed_viewport_w = vp_w;
            self.last_observed_viewport_h = vp_h;
        }
        let metrics_changed = max_changed || viewport_changed;

        let handle_y = (-f32::from(self.scroll_handle.offset().y)).clamp(0.0, max_y);
        if self.pending_scroll_to_bottom {
            self.current_y = handle_y;
            self.target_y = handle_y;
            self.start_y = handle_y;
            self.pending_scroll_to_bottom = false;
            return (metrics_changed, false);
        }

        // When the viewport itself resizes (squishing or expanding the window / split pane) while
        // the user was already pinned at the bottom, lock immediately to the new `max_y` so content
        // never creeps behind bottom chrome or strands mid-stream. Only a sticky (chat / log)
        // viewport follows its bottom: before the first layout `prev_max` reads 0, which counts as
        // "at the bottom", and a dialog or form opening would otherwise land on its last row.
        let was_at_bottom = prev_max <= 1.0 || (prev_max - self.current_y) <= 24.0;
        if self.stick_to_bottom
            && viewport_changed
            && was_at_bottom
            && !self.user_scrolled_up
            && !self.is_dragging_thumb
        {
            self.current_y = max_y;
            self.target_y = max_y;
            self.start_y = max_y;
            self.is_animating = false;
            self.anim_start = None;
            self.apply_offset();
            return (true, false);
        }

        // Keep `SmoothScrollState` synchronized if GPUI's `clamp_scroll_position` adjusted
        // `scroll_handle.offset` during prepaint (e.g. collapsing a large thinking block or resizing).
        if !self.is_animating && !self.is_dragging_thumb && (self.current_y - handle_y).abs() > 0.5 {
            self.current_y = handle_y;
            self.target_y = handle_y;
            self.start_y = handle_y;
        }

        let sticky_active =
            self.stick_to_bottom && !self.user_scrolled_up && !self.is_dragging_thumb && max_y > 0.5;
        let should_glide_sticky = if sticky_active {
            if self.is_animating {
                self.retarget_sticky_glide(max_y);
                false
            } else {
                grew || (max_y - self.current_y) > 1.0
            }
        } else {
            false
        };
        (metrics_changed, should_glide_sticky)
    }

    pub fn handle_wheel(
        &mut self,
        event: &ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let max_y = self.max_offset_y();
        if max_y <= 0.5 {
            // Do NOT stop propagation when this viewport has no scrollable overflow so nested
            // cards let wheel events bubble naturally to their parent scroll view.
            self.current_y = 0.0;
            self.target_y = 0.0;
            self.start_y = 0.0;
            self.is_animating = false;
            self.apply_offset();
            return;
        }

        // Trap wheel inside this scrollable viewport and prevent GPUI's default jump listener
        cx.stop_propagation();

        match event.delta {
            // Precision touchpad / trackpad / continuous pixel stream: 1:1 immediate tracking
            ScrollDelta::Pixels(px_delta) => {
                let dy = -f32::from(px_delta.y);
                let next = (self.current_y + dy).clamp(0.0, max_y);
                if dy < -0.5 {
                    self.user_scrolled_up = true;
                } else if (max_y - next) <= 20.0 {
                    self.user_scrolled_up = false;
                }
                self.current_y = next;
                self.target_y = next;
                self.start_y = next;
                self.is_animating = false;
                self.anim_start = None;
                self.apply_offset();
                cx.notify();
                window.refresh();
            }
            // Discrete notched mechanical mouse wheel: browser-grade impulse glide
            ScrollDelta::Lines(line_delta) => {
                let now = Instant::now();

                // Momentum flinging: consecutive rapid wheel clicks accelerate smoothly
                let multiplier = if let Some(last) = self.last_wheel_time {
                    let dt = now.duration_since(last).as_millis();
                    if dt < 160 {
                        self.consecutive_wheels = (self.consecutive_wheels + 1).min(5);
                        1.0 + (self.consecutive_wheels as f32 * 0.25)
                    } else {
                        self.consecutive_wheels = 0;
                        1.0
                    }
                } else {
                    self.consecutive_wheels = 0;
                    1.0
                };
                self.last_wheel_time = Some(now);

                let dy = -line_delta.y * self.pixels_per_line * multiplier;
                let base_y = if self.is_animating {
                    self.target_y
                } else {
                    self.current_y
                };
                let new_target = (base_y + dy).clamp(0.0, max_y);
                if dy < -0.5 {
                    self.user_scrolled_up = true;
                } else if (max_y - new_target) <= 20.0 {
                    self.user_scrolled_up = false;
                }

                // Apply an immediate 28% first-frame impulse so frame 0 responds instantaneously
                let first_step = (self.current_y + (new_target - self.current_y) * 0.28).clamp(0.0, max_y);
                self.current_y = first_step;
                self.start_y = first_step;
                self.target_y = new_target;
                self.anim_start = Some(now);
                self.anim_duration_ms = 135.0;

                self.apply_offset();
                self.start_glide_loop(window, cx);
                cx.notify();
                window.refresh();
            }
        }
    }

    pub(super) fn start_glide_loop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_animating {
            return;
        }
        self.is_animating = true;
        self.schedule_next_tick(window, cx);
    }

    fn schedule_next_tick(&self, window: &mut Window, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        window.on_next_frame(move |window, cx| {
            let _ = weak.update(cx, |this, cx| {
                this.step_glide(window, cx);
            });
        });
    }

    fn step_glide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_animating {
            return;
        }

        let max_y = self.max_offset_y();
        if self.stick_to_bottom && !self.user_scrolled_up {
            self.retarget_sticky_glide(max_y);
        }
        self.target_y = self.target_y.clamp(0.0, max_y);

        let now = Instant::now();
        let start = self.anim_start.unwrap_or(now);
        let elapsed_ms = now.duration_since(start).as_secs_f32() * 1000.0;
        let progress = (elapsed_ms / self.anim_duration_ms).clamp(0.0, 1.0);

        // Cubic Ease-Out: E(p) = 1 - (1 - p)^3
        let t = 1.0 - progress;
        let ease_out = 1.0 - t * t * t;

        let next_y = (self.start_y + (self.target_y - self.start_y) * ease_out).clamp(0.0, max_y);
        self.current_y = next_y;
        self.apply_offset();

        // Settle condition: full duration elapsed or sub-pixel distance remaining
        if progress >= 1.0 || (self.target_y - self.current_y).abs() < 0.25 {
            if self.stick_to_bottom && !self.user_scrolled_up {
                self.current_y = max_y;
                self.target_y = max_y;
            } else {
                self.current_y = self.target_y;
            }
            self.is_animating = false;
            self.anim_start = None;
            self.apply_offset();
            cx.notify();
            window.refresh();
        } else {
            cx.notify();
            window.refresh();
            self.schedule_next_tick(window, cx);
        }
    }
}
