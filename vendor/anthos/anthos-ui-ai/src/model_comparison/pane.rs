use anthos_core::{StyledExt, Theme};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::slot_id;
use anthos_scroll::{scroll_sync_probe, ScrollSyncGroup, SmoothScrollState, SmoothScrollViewport};
use anthos_ui::{Badge, BadgeVariant, ChatMarkdown};
use gpui::{div, prelude::*, px, ElementId, Entity, FontWeight, Pixels, SharedString};

use super::model::{
    resolve_arena_candidate_label, ArenaSideWinner, ArenaTelemetryComparison, ArenaVote,
    ModelCandidate,
};

#[allow(clippy::too_many_arguments)]
pub(super) fn render_candidate_pane(
    split_id: &ElementId,
    is_left: bool,
    candidate: &ModelCandidate,
    pane_index: usize,
    blind_mode: bool,
    current_vote: Option<ArenaVote>,
    cmp: ArenaTelemetryComparison,
    viewport_height: Pixels,
    sync_group: &Entity<ScrollSyncGroup>,
    scroll_state: &Entity<SmoothScrollState>,
    pane_r: Pixels,
    theme: &Theme,
) -> gpui::Div {
    let (disp_name, disp_provider) =
        resolve_arena_candidate_label(candidate, is_left, blind_mode, current_vote);
    let side = if is_left {
        ArenaSideWinner::Left
    } else {
        ArenaSideWinner::Right
    };
    let is_voted_winner = matches!(
        (is_left, current_vote),
        (true, Some(ArenaVote::LeftBetter)) | (false, Some(ArenaVote::RightBetter))
    );
    let is_tie = current_vote == Some(ArenaVote::Tie);
    let is_both_bad = current_vote == Some(ArenaVote::BothBad);

    let pane_border = if is_voted_winner {
        theme.status_success().opacity(0.65)
    } else if is_tie {
        theme.status_active().opacity(0.55)
    } else if is_both_bad {
        theme.destructive.opacity(0.45)
    } else {
        theme.border
    };

    let slot_tag = if is_left { "A" } else { "B" };
    let slot_color = if is_left {
        theme.chart[0]
    } else {
        theme.chart[2]
    };

    let ttft_win = cmp.faster_ttft == side;
    let tps_win = cmp.higher_throughput == side;
    let cost_win = cmp.lower_cost == side;

    let metric_item = |icon: Lucide, text: String, win: bool| {
        let fg = if win {
            theme.status_success()
        } else {
            theme.muted_foreground
        };
        div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_1()
            .font_family(theme.font_mono.clone())
            .text_xs()
            .font_weight(if win {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::NORMAL
            })
            .text_color(fg)
            .child(
                div()
                    .flex_shrink_0()
                    .child(Icon::new(icon).size(px(11.0)).color(fg)),
            )
            .child(SharedString::from(text))
    };

    let viewport_slot = if is_left {
        slot_id(split_id, "viewport_left")
    } else {
        slot_id(split_id, "viewport_right")
    };
    let md_slot = if is_left {
        slot_id(split_id, "md_left")
    } else {
        slot_id(split_id, "md_right")
    };

    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .rounded(pane_r)
        .border_1()
        .border_color(pane_border)
        .bg(theme.background.opacity(0.5))
        .child(
            div()
                .w_full()
                .min_w_0()
                .px_3p5()
                .py_2p5()
                .rounded_t_inner(pane_r)
                .bg(theme.surface_sunken())
                .border_b_1()
                .border_color(theme.border)
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_shrink_0()
                                .size(px(20.0))
                                .rounded(theme.radius_xs())
                                .bg(slot_color.opacity(0.18))
                                .border_1()
                                .border_color(slot_color.opacity(0.45))
                                .flex()
                                .items_center()
                                .justify_center()
                                .font_family(theme.font_mono.clone())
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(slot_color)
                                .child(slot_tag),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.foreground)
                                .child(SharedString::from(disp_name)),
                        )
                        .child(
                            Badge::new(SharedString::from(disp_provider))
                                .variant(BadgeVariant::Outline),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap_1()
                        .when(is_voted_winner, |d| {
                            d.child(
                                Badge::new("Winner")
                                    .variant(BadgeVariant::Success)
                                    .dot(true),
                            )
                        })
                        .when(is_tie, |d| {
                            d.child(Badge::new("Tie").variant(BadgeVariant::Active))
                        }),
                ),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .px_3p5()
                .py_1p5()
                .bg(theme.muted.opacity(0.22))
                .border_b_1()
                .border_color(theme.border)
                .flex()
                .flex_wrap()
                .items_center()
                .gap_3()
                .child(metric_item(
                    Lucide::Timer,
                    format!("{}ms", candidate.ttft_ms),
                    ttft_win,
                ))
                .child(metric_item(
                    Lucide::Zap,
                    format!("{:.1} tok/s", candidate.tokens_per_sec),
                    tps_win,
                ))
                .child(metric_item(
                    Lucide::Activity,
                    format!("{} tok", candidate.total_tokens),
                    false,
                ))
                .child(metric_item(
                    Lucide::DollarSign,
                    format!("${:.4}", candidate.cost_usd),
                    cost_win,
                )),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .h(viewport_height)
                .relative()
                .overflow_hidden()
                .child(scroll_sync_probe(sync_group, pane_index, scroll_state))
                .child(
                    SmoothScrollViewport::new(viewport_slot, scroll_state).child(
                        div()
                            .w_full()
                            .min_w_0()
                            .p_3p5()
                            .child(ChatMarkdown::new(
                                md_slot,
                                candidate.response_markdown.clone(),
                            )),
                    ),
                ),
        )
}
