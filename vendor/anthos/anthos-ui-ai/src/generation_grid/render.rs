use anthos_core::{ActiveTheme, StyledExt};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::child_id;
use anthos_ui::{AspectRatio, Badge, BadgeVariant, Button, ButtonSize, ButtonVariant, Progress};
use gpui::{
    canvas, div, fill, point, prelude::*, px, App, Bounds, Corners, FontWeight, IntoElement,
    PathBuilder, Pixels, RenderOnce, Size, Window,
};

use super::model::{chunk_grid_ranges, derive_seed_composition, GenerationGrid, GenerationStatus};

impl RenderOnce for GenerationGrid {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let cols = self.columns.max(1);
        let row_ranges = chunk_grid_ranges(self.candidates.len(), cols);
        let base_id = self.id.clone();
        let tile_outer_r = theme.radius_lg();
        let ratio = self.aspect_ratio;

        let rows = row_ranges.into_iter().enumerate().map(|(row_idx, (start, end))| {
            let slice = &self.candidates[start..end];
            let trailing_spacers = cols.saturating_sub(slice.len());

            let cards = slice.iter().enumerate().map(|(offset, cand)| {
                let idx = start + offset;
                let comp = derive_seed_composition(cand.seed);
                let c_primary = theme.chart[cand.palette_slot % theme.chart.len()];
                let c_secondary = theme.chart[(cand.palette_slot + 2) % theme.chart.len()];
                let c_bg = theme.surface_sunken();
                let status = cand.status;
                let reveal = match status {
                    GenerationStatus::Ready => 1.0,
                    GenerationStatus::Generating { .. } => 0.25 + status.progress_ratio() * 0.65,
                    GenerationStatus::Queued => 0.14,
                    GenerationStatus::Failed => 0.12,
                };

                let art_canvas = canvas(
                    |_, _, _| (),
                    move |bounds: Bounds<Pixels>, _, window, _cx| {
                        let w = f32::from(bounds.size.width);
                        let h = f32::from(bounds.size.height);
                        if w <= 2.0 || h <= 2.0 {
                            return;
                        }
                        let ox = f32::from(bounds.origin.x);
                        let oy = f32::from(bounds.origin.y);

                        window.paint_quad(fill(bounds, c_bg));
                        let sky_band = Bounds::new(
                            bounds.origin,
                            Size {
                                width: bounds.size.width,
                                height: px(h * comp.horizon_y),
                            },
                        );
                        window.paint_quad(fill(sky_band, c_primary.opacity(0.16 * reveal)));

                        // Celestial sun disc (half-size clamped corner radius)
                        let diam = (w.min(h) * comp.sun_r * 2.0).max(8.0);
                        let rad = px(diam * 0.5);
                        let sun_bounds = Bounds::new(
                            point(
                                px(ox + w * comp.sun_x - diam * 0.5),
                                px(oy + h * comp.sun_y - diam * 0.5),
                            ),
                            Size {
                                width: px(diam),
                                height: px(diam),
                            },
                        );
                        window.paint_quad(
                            fill(sun_bounds, c_secondary.opacity(0.65 * reveal))
                                .corner_radii(Corners::all(rad)),
                        );

                        // Layered ridge silhouette A
                        let mut ridge_a = PathBuilder::fill();
                        ridge_a.move_to(point(px(ox), px(oy + h)));
                        ridge_a.line_to(point(px(ox), px(oy + h * comp.horizon_y)));
                        ridge_a.line_to(point(px(ox + w * 0.34), px(oy + h * comp.peak_a)));
                        ridge_a.line_to(point(
                            px(ox + w * 0.68),
                            px(oy + h * (comp.horizon_y + 0.05)),
                        ));
                        ridge_a.line_to(point(px(ox + w), px(oy + h * comp.peak_b)));
                        ridge_a.line_to(point(px(ox + w), px(oy + h)));
                        ridge_a.close();
                        if let Ok(path) = ridge_a.build() {
                            window.paint_path(path, c_primary.opacity(0.36 * reveal));
                        }

                        // Foreground ridge B
                        let mut ridge_b = PathBuilder::fill();
                        ridge_b.move_to(point(px(ox), px(oy + h)));
                        ridge_b.line_to(point(px(ox), px(oy + h * 0.76)));
                        ridge_b.line_to(point(
                            px(ox + w * (0.52 + comp.orbit_tilt * 0.2)),
                            px(oy + h * 0.58),
                        ));
                        ridge_b.line_to(point(px(ox + w), px(oy + h * 0.74)));
                        ridge_b.line_to(point(px(ox + w), px(oy + h)));
                        ridge_b.close();
                        if let Ok(path) = ridge_b.build() {
                            window.paint_path(path, c_secondary.opacity(0.28 * reveal));
                        }
                    },
                )
                .size_full();

                let status_badge = match status {
                    GenerationStatus::Ready => {
                        Badge::new("Ready").variant(BadgeVariant::Success)
                    }
                    GenerationStatus::Generating { .. } => Badge::mono(status.status_label()),
                    GenerationStatus::Queued => {
                        Badge::new("Queued").variant(BadgeVariant::Secondary)
                    }
                    GenerationStatus::Failed => {
                        Badge::new("Failed").variant(BadgeVariant::Destructive)
                    }
                };

                let media_frame = div()
                    .w_full()
                    .min_w_0()
                    .rounded_t_inner(tile_outer_r)
                    .overflow_hidden()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        AspectRatio::new(ratio).child(
                            div()
                                .relative()
                                .size_full()
                                .child(art_canvas)
                                .child(
                                    div()
                                        .absolute()
                                        .top_2()
                                        .left_2()
                                        .right_2()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(Badge::mono(format!("#{}", cand.seed % 100_000)))
                                        .child(status_badge),
                                )
                                .when(
                                    matches!(status, GenerationStatus::Generating { .. }),
                                    |d| {
                                        d.child(
                                            div()
                                                .absolute()
                                                .left_2p5()
                                                .right_2p5()
                                                .bottom_2p5()
                                                .p_2()
                                                .rounded(theme.radius_sm())
                                                .bg(theme.card.opacity(0.88))
                                                .border_1()
                                                .border_color(theme.border)
                                                .child(
                                                    Progress::new(status.progress_ratio() * 100.0)
                                                        .height(px(5.0)),
                                                ),
                                        )
                                    },
                                ),
                        ),
                    );

                let sel_cb = self.on_select.clone();
                let up_cb = self.on_upscale.clone();
                let var_cb = self.on_variations.clone();

                let footer = div()
                    .w_full()
                    .min_w_0()
                    .rounded_b_inner(tile_outer_r)
                    .p_2p5()
                    .bg(theme.card)
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.foreground)
                                    .child(cand.title.clone()),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(10.5))
                                    .text_color(theme.muted_foreground)
                                    .child(format!("CFG {:.1}", cand.cfg_scale)),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap_1p5()
                            .child(
                                Button::new(
                                    child_id(&base_id, "gen_sel", idx),
                                    if cand.selected { "Selected" } else { "Select" },
                                )
                                .size(ButtonSize::Xs)
                                .variant(if cand.selected {
                                    ButtonVariant::Default
                                } else {
                                    ButtonVariant::Outline
                                })
                                .icon(Lucide::Check)
                                .on_click(move |_, win, app| {
                                    if let Some(ref cb) = sel_cb {
                                        cb(idx, win, app);
                                    }
                                }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        Button::new(child_id(&base_id, "gen_up", idx), "2x")
                                            .size(ButtonSize::Xs)
                                            .variant(ButtonVariant::Ghost)
                                            .icon(Lucide::Maximize2)
                                            .disabled(!matches!(status, GenerationStatus::Ready))
                                            .on_click(move |_, win, app| {
                                                if let Some(ref cb) = up_cb {
                                                    cb(idx, win, app);
                                                }
                                            }),
                                    )
                                    .child(
                                        Button::new(child_id(&base_id, "gen_var", idx), "Vary")
                                            .size(ButtonSize::Xs)
                                            .variant(ButtonVariant::Ghost)
                                            .icon(Lucide::WandSparkles)
                                            .disabled(!matches!(status, GenerationStatus::Ready))
                                            .on_click(move |_, win, app| {
                                                if let Some(ref cb) = var_cb {
                                                    cb(idx, win, app);
                                                }
                                            }),
                                    ),
                            ),
                    );

                div()
                    .id(child_id(&base_id, "gen_tile", idx))
                    .flex_1()
                    .min_w_0()
                    .rounded(tile_outer_r)
                    .border_1()
                    .border_color(if cand.selected {
                        theme.primary
                    } else {
                        theme.border
                    })
                    .bg(theme.card)
                    .flex()
                    .flex_col()
                    .child(media_frame)
                    .child(footer)
                    .into_any_element()
            });

            let spacers =
                (0..trailing_spacers).map(|_| div().flex_1().min_w_0().into_any_element());

            div()
                .id(child_id(&base_id, "gen_row", row_idx))
                .w_full()
                .min_w_0()
                .flex()
                .items_stretch()
                .gap_3()
                .children(cards)
                .children(spacers)
        });

        div()
            .id(self.id)
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_3()
            .when_some(self.prompt_caption, |d, cap| {
                d.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .px_3()
                        .py_2()
                        .rounded(theme.radius_md())
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.muted.opacity(0.45))
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            Icon::new(Lucide::Sparkles)
                                .size(px(13.0))
                                .color(theme.primary),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(cap),
                        ),
                )
            })
            .children(rows)
    }
}
