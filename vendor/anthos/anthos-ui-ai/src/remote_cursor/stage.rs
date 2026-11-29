use std::time::Instant;

use anthos_core::{ActiveTheme, StyledExt};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{child_id, slot_id};
use gpui::{
    canvas, div, fill, point, prelude::*, px, relative, size, App, Bounds, Corners, FontWeight,
    Hsla, IntoElement, MouseButton, MouseDownEvent, PathBuilder, Pixels, RenderOnce, SharedString,
    Window,
};

use super::cursor::{paint_pointer_arrow, render_default_backdrop, render_peer_pill};
use super::model::{
    clamp_norm_point, clamp_norm_rect, CursorTween, RemoteCursorStage, POS_EPSILON,
};

impl RenderOnce for RemoteCursorStage {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let now = Instant::now();

        let tweens_state = window.use_keyed_state(
            slot_id(&self.id, "cursor-tweens"),
            cx,
            |_, _| Vec::<(SharedString, CursorTween)>::new(),
        );
        let stage_bounds_state = window.use_keyed_state(
            slot_id(&self.id, "stage-bounds"),
            cx,
            |_, _| None::<Bounds<Pixels>>,
        );

        let peers_snapshot = self.peers;
        let (sampled_positions, any_animating) = tweens_state.update(cx, |entries, _| {
            let mut out = Vec::with_capacity(peers_snapshot.len());
            let mut animating = false;

            for peer in &peers_snapshot {
                let target = clamp_norm_point(peer.position_norm);
                if let Some((_, tw)) = entries.iter_mut().find(|(id, _)| *id == peer.id) {
                    let (cur_pos, _) = tw.sample(now);
                    if (tw.to.0 - target.0).abs() > POS_EPSILON
                        || (tw.to.1 - target.1).abs() > POS_EPSILON
                    {
                        tw.from = cur_pos;
                        tw.to = target;
                        tw.started_at = now;
                    }
                    let (pos, active) = tw.sample(now);
                    animating |= active;
                    out.push(pos);
                } else {
                    entries.push((peer.id.clone(), CursorTween::settled(target, now)));
                    out.push(target);
                }
            }

            entries.retain(|(id, _)| peers_snapshot.iter().any(|p| p.id == *id));
            (out, animating)
        });

        if any_animating {
            window.request_animation_frame();
        }

        #[derive(Clone)]
        struct PaintPeer {
            pos: (f32, f32),
            selection: Option<(f32, f32, f32, f32)>,
            accent: Hsla,
        }

        let paint_peers: Vec<PaintPeer> = peers_snapshot
            .iter()
            .zip(sampled_positions.iter().copied())
            .map(|(peer, pos)| PaintPeer {
                pos,
                selection: peer.selection_norm.map(clamp_norm_rect),
                accent: peer.resolve_accent(&theme),
            })
            .collect();

        let bounds_writer = stage_bounds_state.clone();
        let halo_color = theme.card;
        let grid_dot_color = theme.border.opacity(if theme.is_dark { 0.45 } else { 0.65 });

        let vector_overlay = canvas(
            move |bounds: Bounds<Pixels>, _window, cx: &mut App| {
                bounds_writer.update(cx, |slot, _| {
                    *slot = Some(bounds);
                });
                bounds
            },
            move |bounds: Bounds<Pixels>, _, window: &mut Window, _cx: &mut App| {
                let bw = f32::from(bounds.size.width);
                let bh = f32::from(bounds.size.height);
                if bw <= 4.0 || bh <= 4.0 {
                    return;
                }
                let ox = f32::from(bounds.origin.x);
                let oy = f32::from(bounds.origin.y);

                // Subtle 28px architectural dot matrix across the stage
                let step = 28.0f32;
                let cols = ((bw / step).floor() as usize).min(64);
                let rows = ((bh / step).floor() as usize).min(32);
                let dot_sz = px(2.0);
                let dot_r = (dot_sz * 0.5).max(px(0.0));
                for r in 1..=rows {
                    let dy = oy + r as f32 * step;
                    if dy >= oy + bh - 4.0 {
                        break;
                    }
                    for c in 1..=cols {
                        let dx = ox + c as f32 * step;
                        if dx >= ox + bw - 4.0 {
                            break;
                        }
                        window.paint_quad(
                            fill(
                                gpui::bounds(point(px(dx), px(dy)), size(dot_sz, dot_sz)),
                                grid_dot_color,
                            )
                            .corner_radii(Corners::all(dot_r)),
                        );
                    }
                }

                // 1) Selection highlight boxes
                for p in &paint_peers {
                    if let Some((sx, sy, sw, sh)) = p.selection {
                        let rx = ox + sx * bw;
                        let ry = oy + sy * bh;
                        let rw = (sw * bw).max(2.0);
                        let rh = (sh * bh).max(2.0);
                        let sel_w = px(rw);
                        let sel_h = px(rh);
                        let sel_r = (sel_w.min(sel_h) * 0.5).min(px(4.0)).max(px(0.0));
                        let sel_bounds = Bounds::new(point(px(rx), px(ry)), size(sel_w, sel_h));

                        window.paint_quad(
                            fill(sel_bounds, p.accent.opacity(0.14))
                                .corner_radii(Corners::all(sel_r)),
                        );

                        let mut border = PathBuilder::stroke(px(1.0));
                        border.move_to(point(px(rx), px(ry)));
                        border.line_to(point(px(rx + rw), px(ry)));
                        border.line_to(point(px(rx + rw), px(ry + rh)));
                        border.line_to(point(px(rx), px(ry + rh)));
                        border.line_to(point(px(rx), px(ry)));
                        if let Ok(path) = border.build() {
                            window.paint_path(path, p.accent.opacity(0.55));
                        }
                    }
                }

                // 2) Crisp vector pointer arrows
                for p in &paint_peers {
                    let tip_x = ox + p.pos.0 * bw;
                    let tip_y = oy + p.pos.1 * bh;
                    paint_pointer_arrow(window, tip_x, tip_y, p.accent, halo_color);
                }
            },
        )
        .size_full();

        let floating_pills: Vec<gpui::AnyElement> = peers_snapshot
            .iter()
            .enumerate()
            .zip(sampled_positions.iter().copied())
            .map(|((idx, peer), (nx, ny))| {
                let accent = peer.resolve_accent(&theme);
                // Keep pill comfortably inside stage right/bottom edges
                let pill_left = (nx + 0.022).clamp(0.02, 0.66);
                let pill_top = if ny > 0.78 {
                    (ny - 0.14).max(0.03)
                } else {
                    (ny + 0.055).min(0.84)
                };

                div()
                    .id(child_id(&self.id, "peer_cursor", idx))
                    .absolute()
                    .left(relative(pill_left))
                    .top(relative(pill_top))
                    .child(render_peer_pill(peer, accent, &theme))
                    .into_any_element()
            })
            .collect();

        let card_radius = theme.radius_xl();
        let has_header = self.title.is_some() || self.subtitle.is_some();

        let mut stage_box = div()
            .id(slot_id(&self.id, "viewport"))
            .relative()
            .overflow_hidden()
            .w_full()
            .h(self.height)
            .bg(theme.surface_sunken());

        if has_header {
            stage_box = stage_box.rounded_b_inner(card_radius);
        } else {
            stage_box = stage_box.rounded_inner(card_radius);
        }

        if let Some(click_cb) = self.on_stage_click {
            let bounds_reader = stage_bounds_state;
            stage_box = stage_box.cursor_crosshair().on_mouse_down(
                MouseButton::Left,
                move |ev: &MouseDownEvent, window, app| {
                    if let Some(b) = *bounds_reader.read(app) {
                        let w = f32::from(b.size.width);
                        let h = f32::from(b.size.height);
                        if w > 1.0 && h > 1.0 {
                            let nx = (f32::from(ev.position.x - b.origin.x)) / w;
                            let ny = (f32::from(ev.position.y - b.origin.y)) / h;
                            click_cb(clamp_norm_point((nx, ny)), window, app);
                        }
                    }
                },
            );
        }

        let backdrop_el = self
            .backdrop
            .unwrap_or_else(|| render_default_backdrop(&theme));

        stage_box = stage_box
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .child(backdrop_el),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .child(vector_overlay),
            )
            .children(floating_pills);

        let mut root = div()
            .id(self.id)
            .w_full()
            .min_w_0()
            .surface_card(&theme)
            .flex()
            .flex_col();

        if has_header {
            let title_text = self
                .title
                .unwrap_or_else(|| SharedString::new_static("Shared Workspace"));
            let peer_count = peers_snapshot.len();
            let agent_count = peers_snapshot.iter().filter(|p| p.kind.is_agent()).count();

            let right_meta = self.subtitle.unwrap_or_else(|| {
                SharedString::from(format!("{peer_count} peers · {agent_count} agents"))
            });

            root = root.child(
                div()
                    .flex_row_bounded()
                    .justify_between()
                    .gap_2()
                    .px_3p5()
                    .py_2()
                    .rounded_t_inner(card_radius)
                    .bg(theme.card)
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                Icon::new(Lucide::MousePointer2)
                                    .size(px(13.5))
                                    .color(theme.primary),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.foreground)
                                    .truncate()
                                    .child(title_text),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(right_meta),
                    ),
            );
        }

        root.child(stage_box)
    }
}
