use anthos_core::{ActiveTheme, StyledExt};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{child_id, slot_id};
use anthos_ui::{Badge, BadgeVariant};
use gpui::{
    div, prelude::*, px, relative, App, ElementId, FontWeight, IntoElement, RenderOnce,
    SharedString, Window,
};

use super::model::{format_compact_tokens, format_token_count, format_token_usd, TokenUsage};
use super::sections::{render_breakdown_table, render_telemetry_footer};

/// Stacked token distribution & USD cost telemetry card.
#[derive(IntoElement)]
pub struct TokenCostBreakdown {
    id: ElementId,
    model_name: SharedString,
    provider_label: Option<SharedString>,
    usage: TokenUsage,
}

impl TokenCostBreakdown {
    pub fn new(
        id: impl Into<ElementId>,
        model_name: impl Into<SharedString>,
        usage: TokenUsage,
    ) -> Self {
        Self {
            id: id.into(),
            model_name: model_name.into(),
            provider_label: None,
            usage,
        }
    }

    /// Optional provider or quantization chip (`"Anthropic"`, `"Local FP8"`).
    pub fn provider_label(mut self, label: impl Into<SharedString>) -> Self {
        self.provider_label = Some(label.into());
        self
    }
}

impl RenderOnce for TokenCostBreakdown {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let outer_r = theme.radius_xl();
        let track_r = theme.radius_md();

        let u = self.usage;
        let total_tokens = u.total_tokens();
        let ctx_ratio = u.context_utilization();
        let ctx_pct = ctx_ratio * 100.0;
        let total_usd = u.total_cost_usd();
        let cache_hit_pct = u.cache_hit_rate() * 100.0;
        let ratios = u.segment_ratios();

        let ctx_badge_variant = if ctx_pct >= 92.0 {
            BadgeVariant::Destructive
        } else if ctx_pct >= 75.0 {
            BadgeVariant::Warning
        } else {
            BadgeVariant::Mono
        };

        // 1. Flush top header with model badge, context utilization %, and formatted USD total
        let header = div()
            .w_full()
            .min_w_0()
            .rounded_t_inner(outer_r)
            .px_4()
            .py_3()
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.muted.opacity(0.26))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div().flex_shrink_0().child(
                            Icon::new(Lucide::Sparkles)
                                .size(px(14.0))
                                .color(theme.primary),
                        ),
                    )
                    .child(
                        div().flex_shrink_0().child(
                            Badge::new(self.model_name)
                                .variant(BadgeVariant::Secondary),
                        ),
                    )
                    .children(self.provider_label.map(|prov| {
                        div()
                            .flex_shrink_0()
                            .child(Badge::new(prov).variant(BadgeVariant::Outline))
                    }))
                    .child(
                        div().flex_shrink_0().child(
                            Badge::new(if u.context_limit > 0 {
                                format!(
                                    "{ctx_pct:.1}% of {}",
                                    format_compact_tokens(u.context_limit)
                                )
                            } else {
                                "Unbounded ctx".to_string()
                            })
                            .variant(ctx_badge_variant),
                        ),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .font_family(theme.font_mono.clone())
                    .text_base()
                    .font_weight(FontWeight::BOLD)
                    .text_color(if total_usd < 0.000_05 {
                        theme.status_success()
                    } else {
                        theme.foreground
                    })
                    .child(SharedString::from(format_token_usd(total_usd))),
            );

        // 2. Multi-segment proportional horizontal bar with concentric inner corner radii
        let nonzero_indices: Vec<usize> = ratios
            .iter()
            .enumerate()
            .filter_map(|(i, &r)| (r > 0.0).then_some(i))
            .collect();

        let first_nz = nonzero_indices.first().copied();
        let last_nz = nonzero_indices.last().copied();

        let bar_segments: Vec<gpui::AnyElement> = nonzero_indices
            .iter()
            .map(|&idx| {
                let ratio = ratios[idx];
                let mut seg = div()
                    .id(child_id(&self.id, "tc_seg", idx))
                    .h_full()
                    .w(relative(ratio))
                    .bg(theme.chart[idx]);
                if first_nz == Some(idx) && last_nz == Some(idx) {
                    seg = seg.rounded_inner(track_r);
                } else if first_nz == Some(idx) {
                    seg = seg.rounded_l_inner(track_r);
                } else if last_nz == Some(idx) {
                    seg = seg.rounded_r_inner(track_r);
                }
                seg.into_any_element()
            })
            .collect();

        let stacked_bar = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_1p5()
            .child(
                div()
                    .flex_row_bounded()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.muted_foreground)
                            .truncate()
                            .child("Token Distribution"),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_xs()
                            .font_family(theme.font_mono.clone())
                            .text_color(theme.foreground)
                            .child(SharedString::from(if u.context_limit > 0 {
                                format!(
                                    "{} / {} tok",
                                    format_token_count(total_tokens),
                                    format_token_count(u.context_limit)
                                )
                            } else {
                                format!("{} tok", format_token_count(total_tokens))
                            })),
                    ),
            )
            .child(
                div()
                    .id(slot_id(&self.id, "bar_track"))
                    .w_full()
                    .min_w_0()
                    .h(px(12.0))
                    .p(px(1.0))
                    .rounded(track_r)
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.surface_sunken())
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .gap_0p5()
                    .children(bar_segments),
            );

        // 3. 4-row tabular breakdown (Input, Cache Read, Reasoning, Output)
        let breakdown_table = render_breakdown_table(&self.id, &u, &ratios, &theme);

        // 4. Compact telemetry footer (`TTFT`, `tok/s`, `Cache Hit %`) with concentric bottom radius
        let footer = render_telemetry_footer(&u, cache_hit_pct, &theme);

        div()
            .id(self.id)
            .w_full()
            .min_w_0()
            .rounded(outer_r)
            .border_1()
            .border_color(theme.border)
            .bg(theme.card)
            .text_color(theme.card_foreground)
            .shadow_xs()
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(header)
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3p5()
                    .child(stacked_bar)
                    .child(breakdown_table),
            )
            .child(footer)
    }
}
