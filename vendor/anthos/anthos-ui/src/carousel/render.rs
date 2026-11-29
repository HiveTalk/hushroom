use anthos_core::{is_focus_visible, motion, refine_style, ActiveTheme, Instant, StyledExt};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{child_id, slot_id, Controllable};
use gpui::{div, prelude::*, px, App, IntoElement, KeyDownEvent, RenderOnce, Window};

use super::{Carousel, CarouselAnimCell, CarouselOrientation};

impl RenderOnce for Carousel {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let num_slides = self.slides.len();
        let visible = self.items_per_view.min(num_slides.max(1));
        let max_idx = num_slides.saturating_sub(visible);

        let idx_ctrl = Controllable::new(
            slot_id(&self.id, "index"),
            self.active_index,
            self.default_index,
            window,
            cx,
        );
        let active = idx_ctrl.get().min(max_idx);
        let emit_idx = idx_ctrl.emitter(self.on_index_change);

        let focus = self.focus_handle.unwrap_or_else(|| {
            window
                .use_keyed_state(slot_id(&self.id, "focus"), cx, |_, cx| cx.focus_handle())
                .read(cx)
                .clone()
        });
        let is_focused = is_focus_visible(&focus, window);

        let pos = if motion::reduced_motion() {
            active as f32
        } else {
            let now = Instant::now();
            let anim_state = window.use_keyed_state(slot_id(&self.id, "anim"), cx, |_, _| {
                CarouselAnimCell {
                    from_pos: active as f32,
                    to_idx: active,
                    started_at: now.checked_sub(CarouselAnimCell::DURATION).unwrap_or(now),
                }
            });

            let (p, animating) = anim_state.update(cx, |cell, _| {
                let (cur, _) = cell.pos_at(now);
                if cell.to_idx != active {
                    cell.from_pos = cur;
                    cell.to_idx = active;
                    cell.started_at = now;
                }
                cell.pos_at(now)
            });

            if animating {
                window.request_animation_frame();
            }
            p
        };

        let can_prev = self.loop_slides || active > 0;
        let can_next = self.loop_slides || active < max_idx;

        let prev_target = if active > 0 {
            active - 1
        } else if self.loop_slides {
            max_idx
        } else {
            0
        };
        let next_target = if active < max_idx {
            active + 1
        } else if self.loop_slides {
            0
        } else {
            max_idx
        };

        let is_vert = self.orientation == CarouselOrientation::Vertical;
        let prev_icon = if is_vert {
            Lucide::ArrowUp
        } else {
            Lucide::ArrowLeft
        };
        let next_icon = if is_vert {
            Lucide::ArrowDown
        } else {
            Lucide::ArrowRight
        };

        let emit_prev = emit_idx.clone();
        let legacy_prev = self.on_prev;
        let mut prev_btn = div()
            .id(slot_id(&self.id, "prev"))
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .size_8()
            .rounded(theme.radius_full())
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .text_color(theme.foreground)
            .elevation_xs()
            .disabled_style(!can_prev)
            .child(Icon::new(prev_icon).size(px(14.0)));

        if can_prev && num_slides > 0 {
            prev_btn = prev_btn
                .hover(|s| s.bg(theme.accent).text_color(theme.accent_foreground))
                .on_click(move |_, win, app| {
                    emit_prev(prev_target, win, app);
                    if let Some(ref cb) = legacy_prev {
                        cb(win, app);
                    }
                });
        } else {
            prev_btn = prev_btn.cursor_not_allowed();
        }

        let emit_next = emit_idx.clone();
        let legacy_next = self.on_next;
        let mut next_btn = div()
            .id(slot_id(&self.id, "next"))
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .size_8()
            .rounded(theme.radius_full())
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .text_color(theme.foreground)
            .elevation_xs()
            .disabled_style(!can_next)
            .child(Icon::new(next_icon).size(px(14.0)));

        if can_next && num_slides > 0 {
            next_btn = next_btn
                .hover(|s| s.bg(theme.accent).text_color(theme.accent_foreground))
                .on_click(move |_, win, app| {
                    emit_next(next_target, win, app);
                    if let Some(ref cb) = legacy_next {
                        cb(win, app);
                    }
                });
        } else {
            next_btn = next_btn.cursor_not_allowed();
        }

        let gap_px = 12.0f32;
        let sw = self.slide_width;
        let sh = self.slide_height;

        let (viewport_w, viewport_h, shift_px) = if is_vert {
            (
                sw,
                visible as f32 * sh + (visible.saturating_sub(1) as f32) * gap_px,
                -pos * (sh + gap_px),
            )
        } else {
            (
                visible as f32 * sw + (visible.saturating_sub(1) as f32) * gap_px,
                sh,
                -pos * (sw + gap_px),
            )
        };

        let mut track = div()
            .flex()
            .when(is_vert, |d| d.flex_col().mt(px(shift_px)))
            .when(!is_vert, |d| d.ml(px(shift_px)))
            .gap(px(gap_px));

        for slide in self.slides {
            track = track.child(
                div()
                    .w(px(sw))
                    .h(px(sh))
                    .flex_shrink_0()
                    .child(slide),
            );
        }

        let clip_viewport = div()
            .w(px(viewport_w))
            .h(px(viewport_h))
            .overflow_hidden()
            .rounded(theme.radius_lg())
            .focus_ring(&theme, is_focused)
            .child(track);

        let main_row = div()
            .flex()
            .when(is_vert, |d| d.flex_col())
            .items_center()
            .justify_center()
            .gap_3()
            .child(prev_btn)
            .child(clip_viewport)
            .child(next_btn);

        let dot_count = max_idx + 1;
        let mut dots_row = div().flex().items_center().gap_1p5().mt_3();
        if num_slides > visible {
            for i in 0..dot_count {
                let is_cur = i == active;
                let emit_dot = emit_idx.clone();
                let dot_id = child_id(&self.id, "dot", i);
                dots_row = dots_row.child(
                    div()
                        .id(dot_id)
                        .h(px(6.0))
                        .w(if is_cur { px(18.0) } else { px(6.0) })
                        .rounded(theme.radius_full())
                        .bg(if is_cur {
                            theme.primary
                        } else {
                            theme.muted_foreground.opacity(0.35)
                        })
                        .hover(|s| s.bg(theme.primary.opacity(0.75)))
                        .on_click(move |_, win, app| {
                            emit_dot(i, win, app);
                        }),
                );
            }
        }

        let emit_key = emit_idx;
        let root = div()
            .id(self.id)
            .relative()
            .flex()
            .flex_col()
            .items_center()
            .track_focus(&focus)
            .on_key_down(move |ev: &KeyDownEvent, win, app| {
                let k = ev.keystroke.key.as_str();
                let go_prev = (!is_vert && k == "left") || (is_vert && k == "up");
                let go_next = (!is_vert && k == "right") || (is_vert && k == "down");
                if go_prev && can_prev {
                    app.stop_propagation();
                    emit_key(prev_target, win, app);
                } else if go_next && can_next {
                    app.stop_propagation();
                    emit_key(next_target, win, app);
                }
            })
            .child(main_row)
            .child(dots_row);

        refine_style(root, &self.style)
    }
}
