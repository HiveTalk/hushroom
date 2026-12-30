use anthos_base::resolve_viewport;
use anthos_core::{is_focus_visible, ActiveTheme};
use anthos_primitives::{slot_id, Controllable};
use gpui::{
    fill, point, px, quad, relative, size, App, BorderStyle, Bounds, Corners, CursorStyle,
    DispatchPhase, Edges, Element, ElementId, GlobalElementId, HitboxBehavior, InspectorElementId,
    KeyDownEvent, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    Style, TouchDragEvent, TouchPhase, Window,
};
use refineable::Refineable as _;

use super::{Slider, SliderLayoutState, SliderPrepaintState};

impl Element for Slider {
    type RequestLayoutState = SliderLayoutState;
    type PrepaintState = SliderPrepaintState;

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
        let val_ctrl = Controllable::new(
            slot_id(&self.id, "val"),
            self.on_change.is_some().then_some(self.value),
            self.value,
            window,
            cx,
        );
        let drag_state = window.use_keyed_state(
            slot_id(&self.id, "active_drag"),
            cx,
            |_, _| false,
        );
        let focus = window
            .use_keyed_state(slot_id(&self.id, "focus"), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();

        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        style.min_size.width = px(112.0 * self.scale).into();
        let base_h = self.custom_height.unwrap_or(px(28.0));
        // Fingers need a taller target than the painted track; the extra
        // height is dead space around the centered thumb on touch devices.
        let base_h = if resolve_viewport(window, cx).touch_density.is_touch() {
            base_h.max(px(44.0))
        } else {
            base_h
        };
        style.size.height = (base_h * self.scale).into();
        style.refine(&self.style);
        (
            window.request_layout(style, [], cx),
            SliderLayoutState {
                val_ctrl,
                drag_state,
                focus,
            },
        )
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout_state: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        if !self.disabled {
            window.set_focus_handle(&layout_state.focus, cx);
        }
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        SliderPrepaintState { hitbox }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout_state: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let theme = cx.theme().clone();
        let resolved_val = layout_state.val_ctrl.get();
        let emit_val = layout_state.val_ctrl.emitter(self.on_change.clone());
        let drag_state = layout_state.drag_state.clone();
        let focus = layout_state.focus.clone();

        let is_dragging = *drag_state.read(cx);
        let is_hovered = prepaint.hitbox.is_hovered(window);
        let focus_visible = is_focus_visible(&focus, window);

        if self.disabled {
            window.set_cursor_style(CursorStyle::OperationNotAllowed, &prepaint.hitbox);
        }

        let s = self.scale;
        let accent = self.accent_color.unwrap_or(theme.primary);
        let track_bg = self.track_color.unwrap_or(theme.secondary);
        let thumb_bg = self.thumb_fill.unwrap_or(theme.background);

        let thumb_diameter = px(16.0 * s);
        let thumb_radius = px(8.0 * s);
        let track_height = px((6.0 * s).max(1.5));
        let usable_width = (bounds.size.width - thumb_diameter).max(px(1.0));
        let span = (self.max - self.min).max(f32::EPSILON);
        let ratio = ((resolved_val - self.min) / span).clamp(0.0, 1.0);

        let center_y = bounds.top() + bounds.size.height * 0.5;
        let thumb_center_x = bounds.left() + thumb_radius + usable_width * ratio;

        let alpha = if self.disabled { 0.5 } else { 1.0 };

        // 1. Background pill track (honors RadiusPreset via theme.radius_half)
        let track_radius = theme.radius_half(track_height);
        let track_bounds = Bounds::new(
            point(bounds.left(), center_y - track_height * 0.5),
            size(bounds.size.width, track_height),
        );
        window.paint_quad(quad(
            track_bounds,
            Corners::all(track_radius),
            track_bg.opacity(alpha),
            Edges::default(),
            gpui::transparent_black(),
            BorderStyle::default(),
        ));

        // 2. Active filled range
        let fill_width = (thumb_center_x - bounds.left()).clamp(px(0.0), bounds.size.width);
        if fill_width > px(0.5) {
            let fill_bounds = Bounds::new(
                point(bounds.left(), center_y - track_height * 0.5),
                size(fill_width, track_height),
            );
            let fill_radius = theme.radius_half(fill_width.min(track_height));
            window.paint_quad(quad(
                fill_bounds,
                Corners::all(fill_radius),
                accent.opacity(alpha),
                Edges::default(),
                gpui::transparent_black(),
                BorderStyle::default(),
            ));
        }

        // 3. Shadcn v4 hover / active drag / keyboard focus-visible halo ring
        if !self.disabled && (is_hovered || is_dragging || focus_visible) {
            let halo_size = if is_dragging || focus_visible {
                px(24.0 * s)
            } else {
                px(22.0 * s)
            };
            let halo_half = halo_size * 0.5;
            let halo_radius = theme.radius_half(halo_size);
            let halo_opacity = if is_dragging || focus_visible {
                0.35
            } else {
                0.18
            };
            let halo_bounds = Bounds::new(
                point(thumb_center_x - halo_half, center_y - halo_half),
                size(halo_size, halo_size),
            );
            let halo_tint = self.accent_color.unwrap_or(theme.ring);
            window.paint_quad(
                fill(halo_bounds, halo_tint.opacity(halo_opacity))
                    .corner_radii(Corners::all(halo_radius)),
            );
        }

        // 4. Crisp circular/squircle thumb
        let thumb_bounds = Bounds::new(
            point(thumb_center_x - thumb_radius, center_y - thumb_radius),
            size(thumb_diameter, thumb_diameter),
        );
        let thumb_corner_r = theme.radius_half(thumb_diameter);
        window.paint_quad(quad(
            thumb_bounds,
            Corners::all(thumb_corner_r),
            thumb_bg.opacity(alpha),
            Edges::all(px((2.0 * s).max(1.0))),
            accent.opacity(alpha),
            BorderStyle::default(),
        ));

        // 5. Window-level pointer capture & keyboard navigation listeners
        if !self.disabled {
            let min = self.min;
            let max = self.max;
            let step = self.step;
            let left_anchor = f32::from(bounds.left() + thumb_radius);
            let span_px = f32::from(usable_width).max(1.0);

            let compute_value = move |mouse_x: Pixels| -> f32 {
                let raw_t = ((f32::from(mouse_x) - left_anchor) / span_px).clamp(0.0, 1.0);
                let mut val = min + raw_t * (max - min);
                if step > 0.0 {
                    val = ((val - min) / step).round() * step + min;
                }
                val.clamp(min, max)
            };

            let hitbox = prepaint.hitbox.clone();
            let focus_down = focus.clone();
            let emit_down = emit_val.clone();
            let drag_down = drag_state.clone();
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble
                    && event.button == MouseButton::Left
                    && hitbox.is_hovered(window)
                {
                    window.capture_pointer(hitbox.id);
                    window.prevent_default();
                    window.focus(&focus_down, cx);
                    drag_down.update(cx, |d, cx| {
                        *d = true;
                        cx.notify();
                    });
                    let next_val = compute_value(event.position.x);
                    emit_down(next_val, window, cx);
                    window.refresh();
                    cx.stop_propagation();
                }
            });

            let emit_move = emit_val.clone();
            let drag_move = drag_state.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture || !*drag_move.read(cx) {
                    return;
                }
                if event.dragging() {
                    let next_val = compute_value(event.position.x);
                    emit_move(next_val, window, cx);
                    window.refresh();
                    cx.stop_propagation();
                } else {
                    drag_move.update(cx, |d, cx| {
                        *d = false;
                        cx.notify();
                    });
                    window.release_pointer();
                    window.refresh();
                }
            });

            let drag_up = drag_state;
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture
                    && event.button == MouseButton::Left
                    && *drag_up.read(cx)
                {
                    drag_up.update(cx, |d, cx| {
                        *d = false;
                        cx.notify();
                    });
                    window.release_pointer();
                    window.refresh();
                }
            });

            // Touch drags never become MouseMoveEvents: GPUI's recognizer
            // offers a TouchDragEvent when the touch starts, and
            // prevent_default() claims it ahead of scroll or tap synthesis.
            // Only claim touches that began on this slider's hitbox.
            let emit_touch = emit_val.clone();
            let drag_touch = layout_state.drag_state.clone();
            let focus_touch = layout_state.focus.clone();
            let hitbox_touch = prepaint.hitbox.clone();
            window.on_mouse_event(move |event: &TouchDragEvent, phase, window, cx| {
                match (event.phase, phase) {
                    (TouchPhase::Started, DispatchPhase::Bubble) => {
                        if !hitbox_touch.is_hovered(window) {
                            return;
                        }
                        window.prevent_default();
                        window.focus(&focus_touch, cx);
                        drag_touch.update(cx, |d, cx| {
                            *d = true;
                            cx.notify();
                        });
                        let next_val = compute_value(event.position.x);
                        emit_touch(next_val, window, cx);
                        window.refresh();
                        cx.stop_propagation();
                    }
                    (TouchPhase::Moved, DispatchPhase::Capture) => {
                        if !*drag_touch.read(cx) {
                            return;
                        }
                        let next_val = compute_value(event.position.x);
                        emit_touch(next_val, window, cx);
                        window.refresh();
                        cx.stop_propagation();
                    }
                    (TouchPhase::Ended | TouchPhase::Cancelled, DispatchPhase::Capture) => {
                        if !*drag_touch.read(cx) {
                            return;
                        }
                        drag_touch.update(cx, |d, cx| {
                            *d = false;
                            cx.notify();
                        });
                        window.refresh();
                    }
                    _ => {}
                }
            });

            let focus_key = focus;
            let emit_key = emit_val;
            let key_step = if step > 0.0 {
                step
            } else {
                ((max - min) * 0.01).max(0.01)
            };
            window.on_key_event(move |event: &KeyDownEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble || !focus_key.is_focused(window) {
                    return;
                }
                let next = match event.keystroke.key.as_str() {
                    "left" | "down" => Some((resolved_val - key_step).clamp(min, max)),
                    "right" | "up" => Some((resolved_val + key_step).clamp(min, max)),
                    "home" => Some(min),
                    "end" => Some(max),
                    _ => None,
                };
                if let Some(v) = next {
                    cx.stop_propagation();
                    emit_key(v, window, cx);
                    window.refresh();
                }
            });
        }
    }
}
