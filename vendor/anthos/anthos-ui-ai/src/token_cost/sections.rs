use anthos_core::{StyledExt, Theme};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::child_id;
use gpui::{div, prelude::*, px, AnyElement, ElementId, FontWeight, IntoElement, SharedString};

use super::model::{format_token_count, format_token_usd, TokenUsage};

/// 4-row tabular breakdown (`Input`, `Cache Read`, `Reasoning`, `Output`).
pub(super) fn render_breakdown_table(
    id: &ElementId,
    u: &TokenUsage,
    ratios: &[f32; 4],
    theme: &Theme,
) -> AnyElement {
    let categories: [(&'static str, u64, f32, f64); 4] = [
        ("Input", u.input_tokens, ratios[0], u.input_cost_usd()),
        (
            "Cache Read",
            u.cached_tokens,
            ratios[1],
            u.cached_cost_usd(),
        ),
        (
            "Reasoning",
            u.reasoning_tokens,
            ratios[2],
            u.reasoning_cost_usd(),
        ),
        ("Output", u.output_tokens, ratios[3], u.output_cost_usd()),
    ];

    let table_header = div()
        .flex_row_bounded()
        .px_2p5()
        .pb_1()
        .border_b_1()
        .border_color(theme.border.opacity(0.75))
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.muted_foreground)
        .child(div().flex_1().min_w_0().truncate().child("Category"))
        .child(
            div()
                .w(px(86.0))
                .flex_shrink_0()
                .flex()
                .justify_end()
                .child("Tokens"),
        )
        .child(
            div()
                .w(px(64.0))
                .flex_shrink_0()
                .flex()
                .justify_end()
                .child("Share"),
        )
        .child(
            div()
                .w(px(76.0))
                .flex_shrink_0()
                .flex()
                .justify_end()
                .child("Cost"),
        );

    let table_rows: Vec<AnyElement> = categories
        .iter()
        .enumerate()
        .map(|(idx, &(label, count, share, cost))| {
            let is_last = idx + 1 == categories.len();
            div()
                .id(child_id(id, "tc_row", idx))
                .flex_row_bounded()
                .px_2p5()
                .py_1p5()
                .when(!is_last, |d| {
                    d.border_b_1().border_color(theme.border.opacity(0.45))
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .size(px(9.0))
                                .flex_shrink_0()
                                .rounded(px(2.5))
                                .bg(theme.chart[idx]),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.foreground)
                                .truncate()
                                .child(label),
                        ),
                )
                .child(
                    div()
                        .w(px(86.0))
                        .flex_shrink_0()
                        .flex()
                        .justify_end()
                        .text_xs()
                        .font_family(theme.font_mono.clone())
                        .text_color(theme.foreground)
                        .child(SharedString::from(format_token_count(count))),
                )
                .child(
                    div()
                        .w(px(64.0))
                        .flex_shrink_0()
                        .flex()
                        .justify_end()
                        .text_xs()
                        .font_family(theme.font_mono.clone())
                        .text_color(theme.muted_foreground)
                        .child(SharedString::from(format!("{:.1}%", share * 100.0))),
                )
                .child(
                    div()
                        .w(px(76.0))
                        .flex_shrink_0()
                        .flex()
                        .justify_end()
                        .text_xs()
                        .font_family(theme.font_mono.clone())
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.foreground)
                        .child(SharedString::from(format_token_usd(cost))),
                )
                .into_any_element()
        })
        .collect();

    div()
        .w_full()
        .min_w_0()
        .rounded(theme.radius_md())
        .border_1()
        .border_color(theme.border.opacity(0.8))
        .bg(theme.background.opacity(0.45))
        .pt_2()
        .pb_0p5()
        .flex()
        .flex_col()
        .child(table_header)
        .children(table_rows)
        .into_any_element()
}

/// Compact telemetry footer (`TTFT`, `tok/s`, `Cache Hit %`) with concentric bottom radius.
pub(super) fn render_telemetry_footer(
    u: &TokenUsage,
    cache_hit_pct: f32,
    theme: &Theme,
) -> AnyElement {
    let outer_r = theme.radius_xl();
    let ttft_text = if u.ttft_ms > 0 {
        format!("{}ms", u.ttft_ms)
    } else {
        "—".to_string()
    };
    let tps_text = if u.tokens_per_sec > 0.0 {
        format!("{:.1} tok/s", u.tokens_per_sec)
    } else {
        "— tok/s".to_string()
    };

    div()
        .w_full()
        .min_w_0()
        .rounded_b_inner(outer_r)
        .px_4()
        .py_2p5()
        .border_t_1()
        .border_color(theme.border)
        .bg(theme.muted.opacity(0.28))
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_4()
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            Icon::new(Lucide::Timer)
                                .size(px(12.0))
                                .color(theme.muted_foreground),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child("TTFT"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .font_family(theme.font_mono.clone())
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.foreground)
                                .child(SharedString::from(ttft_text)),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            Icon::new(Lucide::Zap)
                                .size(px(12.0))
                                .color(theme.muted_foreground),
                        )
                        .child(
                            div()
                                .text_xs()
                                .font_family(theme.font_mono.clone())
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.foreground)
                                .child(SharedString::from(tps_text)),
                        ),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap_1p5()
                .child(
                    Icon::new(Lucide::Database)
                        .size(px(12.0))
                        .color(if cache_hit_pct >= 50.0 {
                            theme.status_success()
                        } else {
                            theme.muted_foreground
                        }),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("Cache Hit"),
                )
                .child(
                    div()
                        .text_xs()
                        .font_family(theme.font_mono.clone())
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if cache_hit_pct >= 50.0 {
                            theme.status_success()
                        } else {
                            theme.foreground
                        })
                        .child(SharedString::from(format!("{cache_hit_pct:.1}%"))),
                ),
        )
        .into_any_element()
}
