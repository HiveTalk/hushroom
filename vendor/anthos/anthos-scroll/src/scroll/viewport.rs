use anthos_core::{refine_style, ActiveTheme, Instant};
use gpui::{
    canvas, div, fill, point, prelude::*, px, AnyElement, App, Bounds, Corners, CursorStyle,
    DispatchPhase, ElementId, Entity, Hitbox, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, RenderOnce, StyleRefinement, Styled, Window,
};

use super::SmoothScrollState;

struct ScrollbarPrepaint {
    track_hitbox: Hitbox,
    thumb_hitbox: Hitbox,
    thumb_bounds: Bounds<Pixels>,
    visual_bounds: Bounds<Pixels>,
    thumb_h: f32,
    scrollable_track_h: f32,
    max_offset_y: f32,
}

/// Complete Shadcn `ScrollArea` viewport wired to `SmoothScrollState`, complete with
/// a synchronous post-layout scrollbar thumb with window-level pointer capture.
#[derive(IntoElement)]
pub struct SmoothScrollViewport {
    id: ElementId,
    state: Entity<SmoothScrollState>,
    style: StyleRefinement,
    children: Vec<AnyElement>,
}

impl SmoothScrollViewport {
    pub fn new(id: impl Into<ElementId>, state: &Entity<SmoothScrollState>) -> Self {
        Self {
            id: id.into(),
            state: state.clone(),
            style: StyleRefinement::default(),
            children: Vec::new(),
        }
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }
}

impl Styled for SmoothScrollViewport {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for SmoothScrollViewport {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let state_entity = self.state.clone();

        state_entity.update(cx, |s, _| {
            if s.pending_scroll_to_bottom {
                s.handle().scroll_to_bottom();
            } else {
                s.clamp_to_bounds();
                if !s.is_animating && !s.is_dragging_thumb {
                    s.apply_offset();
                }
            }
        });

        let (scroll_handle, is_dragging_thumb) = {
            let s = state_entity.read(cx);
            (s.handle().clone(), s.is_dragging_thumb)
        };

        let wheel_entity = state_entity.clone();
        let sticky_entity = state_entity.clone();
        let viewport_id = self.id.clone();

        let state_prepaint = state_entity.clone();
        let handle_prepaint = scroll_handle;
        let state_paint = state_entity;

        let el = div()
            .id(self.id)
            .flex()
            .flex_col()
            .flex_1()
            .size_full()
            .min_w_0()
            .min_h_0()
            .relative()
            .overflow_hidden()
            .child(
                div()
                    .id((viewport_id.clone(), "scroll_container"))
                    .flex()
                    .flex_col()
                    .flex_1()
                    .w_full()
                    .min_w_0()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&scroll_handle_clone(&handle_prepaint))
                    .on_scroll(move |event, window, cx| {
                        wheel_entity.update(cx, |s, cx| s.handle_wheel(event, window, cx));
                    })
                    .child(
                        // Use `Display::Block` (`block()`) rather than `FlexDirection::Column` so
                        // children with `.w_full().max_w(px(N)).mx_auto()` have their width clamped
                        // to `min(container_w, N)` BEFORE Taffy measures wrapped text height.
                        div()
                            .block()
                            .w_full()
                            .min_w_0()
                            .flex_shrink_0()
                            .children(self.children),
                    ),
            )
            // Post-`scroll_container::prepaint` synchronization (runs in `prepaint` before `paint`!).
            // Never schedules extra `on_next_frame` full-window redraws merely because bounds/max_y changed.
            .child(
                canvas(
                    move |_, window, cx| {
                        let (_metrics_changed, should_glide_sticky) =
                            sticky_entity.update(cx, |s, _| s.sync_from_handle_after_prepaint());
                        if should_glide_sticky {
                            let weak = sticky_entity.downgrade();
                            window.on_next_frame(move |window, cx| {
                                let _ = weak.update(cx, |this, cx| {
                                    if !this.user_scrolled_up {
                                        let m = this.max_offset_y();
                                        this.scroll_to_offset(m, window, cx);
                                    }
                                });
                                window.refresh();
                            });
                        }
                    },
                    |_, _, _, _| (),
                )
                .size(px(0.0))
                .absolute(),
            )
            // Interactive Shadcn Scrollbar Track & Draggable Thumb painted synchronously from
            // current-frame post-prepaint ScrollHandle metrics (zero 1-frame thumb lag or flicker).
            .child(
                div()
                    .id((viewport_id, "scrollbar_track"))
                    .absolute()
                    .top(px(2.0))
                    .bottom(px(2.0))
                    .right(px(2.0))
                    .w(px(10.0))
                    .child(
                        canvas(
                            move |track_bounds: Bounds<Pixels>, window, cx| {
                                let max_offset_y = f32::from(handle_prepaint.max_offset().y).max(0.0);
                                let viewport_h = f32::from(handle_prepaint.bounds().size.height);
                                if max_offset_y <= 4.0 || viewport_h <= 8.0 {
                                    return None;
                                }
                                let track_h = f32::from(track_bounds.size.height).max(viewport_h);
                                let offset_y = state_prepaint
                                    .read(cx)
                                    .current_offset_y()
                                    .clamp(0.0, max_offset_y);
                                let total_h = (viewport_h + max_offset_y).max(1.0);
                                let thumb_ratio = (viewport_h / total_h).clamp(0.08, 0.65);
                                let thumb_h = (track_h * thumb_ratio).max(28.0).min(track_h);
                                let scrollable_track_h = (track_h - thumb_h).max(1.0);
                                let scroll_progress = (offset_y / max_offset_y).clamp(0.0, 1.0);
                                let thumb_top = scroll_progress * scrollable_track_h;

                                let thumb_bounds = Bounds::new(
                                    point(track_bounds.left(), track_bounds.top() + px(thumb_top)),
                                    gpui::size(track_bounds.size.width, px(thumb_h)),
                                );
                                let visual_bounds = Bounds::new(
                                    point(
                                        track_bounds.left() + px(2.0),
                                        track_bounds.top() + px(thumb_top),
                                    ),
                                    gpui::size(
                                        (track_bounds.size.width - px(4.0)).max(px(2.0)),
                                        px(thumb_h),
                                    ),
                                );
                                let track_hitbox = window
                                    .insert_hitbox(track_bounds, gpui::HitboxBehavior::Normal);
                                let thumb_hitbox = window
                                    .insert_hitbox(thumb_bounds, gpui::HitboxBehavior::Normal);
                                Some(ScrollbarPrepaint {
                                    track_hitbox,
                                    thumb_hitbox,
                                    thumb_bounds,
                                    visual_bounds,
                                    thumb_h,
                                    scrollable_track_h,
                                    max_offset_y,
                                })
                            },
                            move |track_bounds: Bounds<Pixels>, prepaint, window, _cx| {
                                let Some(sb) = prepaint else {
                                    return;
                                };
                                let hovered = sb.thumb_hitbox.is_hovered(window);
                                let thumb_color = if is_dragging_thumb {
                                    theme.muted_foreground
                                } else if hovered {
                                    theme.muted_foreground.opacity(0.85)
                                } else {
                                    theme.muted_foreground.opacity(0.42)
                                };
                                window.paint_quad(
                                    fill(sb.visual_bounds, thumb_color)
                                        .corner_radii(Corners::all(theme.radius_full())),
                                );

                                window.set_cursor_style(CursorStyle::Arrow, &sb.track_hitbox);
                                window
                                    .set_cursor_style(CursorStyle::PointingHand, &sb.thumb_hitbox);
                                if is_dragging_thumb {
                                    window.set_window_cursor_style(CursorStyle::PointingHand);
                                }

                                let s_down = state_paint.clone();
                                let track_hb_down = sb.track_hitbox;
                                let thumb_hb_down = sb.thumb_hitbox;
                                let thumb_bounds = sb.thumb_bounds;
                                let thumb_h = sb.thumb_h;
                                let scrollable_track_h = sb.scrollable_track_h;
                                let max_offset_y = sb.max_offset_y;

                                window.on_mouse_event(
                                    move |event: &MouseDownEvent, phase, window, cx| {
                                        if phase == DispatchPhase::Bubble
                                            && event.button == MouseButton::Left
                                            && (thumb_hb_down.is_hovered(window)
                                                || track_hb_down.is_hovered(window))
                                        {
                                            window.prevent_default();
                                            cx.stop_propagation();
                                            let mouse_y = f32::from(event.position.y);
                                            if thumb_bounds.contains(&event.position) {
                                                window.capture_pointer(thumb_hb_down.id);
                                                s_down.update(cx, |s, cx| {
                                                    s.is_dragging_thumb = true;
                                                    s.is_animating = false;
                                                    s.drag_start_mouse_y = mouse_y;
                                                    s.drag_start_scroll_y = s.current_y;
                                                    cx.notify();
                                                });
                                                window.refresh();
                                            } else {
                                                let track_top = f32::from(track_bounds.top());
                                                let click_rel =
                                                    (mouse_y - track_top - thumb_h * 0.5)
                                                        / scrollable_track_h;
                                                s_down.update(cx, |s, cx| {
                                                    let now = Instant::now();
                                                    let max_y = s.max_offset_y();
                                                    s.start_y = s.current_y;
                                                    s.target_y = (click_rel.clamp(0.0, 1.0)
                                                        * max_y)
                                                        .clamp(0.0, max_y);
                                                    s.user_scrolled_up =
                                                        (max_y - s.target_y) > 20.0;
                                                    s.anim_start = Some(now);
                                                    s.anim_duration_ms = 140.0;
                                                    s.start_glide_loop(window, cx);
                                                });
                                            }
                                        }
                                    },
                                );

                                let s_move = state_paint.clone();
                                window.on_mouse_event(
                                    move |event: &MouseMoveEvent, phase, window, cx| {
                                        if phase == DispatchPhase::Capture
                                            && s_move.read(cx).is_dragging_thumb
                                        {
                                            if event.dragging() {
                                                let dy_mouse = f32::from(event.position.y)
                                                    - s_move.read(cx).drag_start_mouse_y;
                                                let scroll_delta = (dy_mouse / scrollable_track_h)
                                                    * max_offset_y;
                                                s_move.update(cx, |s, cx| {
                                                    let max_y = s.max_offset_y();
                                                    let next = (s.drag_start_scroll_y
                                                        + scroll_delta)
                                                        .clamp(0.0, max_y);
                                                    s.user_scrolled_up = (max_y - next) > 20.0;
                                                    s.current_y = next;
                                                    s.target_y = next;
                                                    s.start_y = next;
                                                    s.is_animating = false;
                                                    s.anim_start = None;
                                                    s.apply_offset();
                                                    cx.notify();
                                                });
                                                window.refresh();
                                                cx.stop_propagation();
                                            } else {
                                                s_move.update(cx, |s, cx| {
                                                    s.is_dragging_thumb = false;
                                                    cx.notify();
                                                });
                                                window.release_pointer();
                                            }
                                        }
                                    },
                                );

                                let s_up = state_paint.clone();
                                window.on_mouse_event(
                                    move |event: &MouseUpEvent, _phase, window, cx| {
                                        if event.button == MouseButton::Left
                                            && s_up.read(cx).is_dragging_thumb
                                        {
                                            s_up.update(cx, |s, cx| {
                                                s.is_dragging_thumb = false;
                                                cx.notify();
                                            });
                                            window.release_pointer();
                                            window.refresh();
                                        }
                                    },
                                );
                            },
                        )
                        .size_full(),
                    ),
            );
        refine_style(el, &self.style)
    }
}

#[inline]
fn scroll_handle_clone(handle: &gpui::ScrollHandle) -> gpui::ScrollHandle {
    handle.clone()
}
