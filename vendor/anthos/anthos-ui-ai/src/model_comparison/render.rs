use std::sync::Arc;

use anthos_core::{ActiveTheme, StyledExt};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{slot_id, Controllable};
use anthos_scroll::{ScrollSyncGroup, ScrollSyncMode, SmoothScrollState};
use anthos_ui::{Badge, BadgeVariant, Button, ButtonSize, ButtonVariant};
use gpui::{
    div, prelude::*, px, App, FontWeight, IntoElement, RenderOnce, SharedString, Window,
};

use super::model::{
    compare_arena_metrics, is_arena_identity_revealed, ArenaVote, ModelComparisonSplit,
};
use super::pane::render_candidate_pane;

impl RenderOnce for ModelComparisonSplit {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let outer_r = theme.radius_xl();
        let pane_r = theme.radius_lg();

        let left_scroll = self.left_scroll.unwrap_or_else(|| {
            window.use_keyed_state(slot_id(&self.id, "left_scroll"), cx, |_, _| {
                SmoothScrollState::new()
            })
        });
        let right_scroll = self.right_scroll.unwrap_or_else(|| {
            window.use_keyed_state(slot_id(&self.id, "right_scroll"), cx, |_, _| {
                SmoothScrollState::new()
            })
        });
        let sync_group = self.sync_group.unwrap_or_else(|| {
            window.use_keyed_state(slot_id(&self.id, "sync_group"), cx, |_, _| {
                ScrollSyncGroup::new(ScrollSyncMode::Pixel)
            })
        });

        if self.sync_scroll.is_some() || self.sync_mode.is_some() {
            sync_group.update(cx, |g, _| {
                if let Some(en) = self.sync_scroll {
                    g.set_enabled(en);
                }
                if let Some(m) = self.sync_mode {
                    g.set_mode(m);
                }
            });
        }

        let is_sync_enabled = sync_group.read(cx).is_enabled();

        let vote_cb = self.on_vote;
        let vote_state = Controllable::new(
            slot_id(&self.id, "vote"),
            self.controlled_vote,
            self.default_vote,
            window,
            cx,
        );
        let current_vote = vote_state.get();
        let wrapped_on_vote: Option<
            Arc<dyn Fn(Option<ArenaVote>, &mut Window, &mut App) + 'static>,
        > = vote_cb.map(|cb| {
            Arc::new(move |maybe_v: Option<ArenaVote>, win: &mut Window, app: &mut App| {
                if let Some(v) = maybe_v {
                    cb(v, win, app);
                }
            }) as Arc<dyn Fn(Option<ArenaVote>, &mut Window, &mut App) + 'static>
        });
        let emit_vote = vote_state.emitter(wrapped_on_vote);

        let revealed = is_arena_identity_revealed(self.blind_mode, current_vote);
        let cmp = compare_arena_metrics(&self.left, &self.right);

        // Top header bar (prompt + blind/sync status badges)
        let top_banner = div()
            .w_full()
            .min_w_0()
            .px_4()
            .py_2p5()
            .rounded_t_inner(outer_r)
            .bg(theme.surface_sunken())
            .border_b_1()
            .border_color(theme.border)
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
                    .items_center()
                    .gap_2()
                    .child(
                        div().flex_shrink_0().child(
                            Icon::new(Lucide::Columns2)
                                .size(px(14.0))
                                .color(theme.status_active()),
                        ),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child(
                                self.prompt
                                    .unwrap_or_else(|| SharedString::from("A/B Model Evaluation")),
                            ),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(if !self.blind_mode {
                        Badge::new("Named Mode").variant(BadgeVariant::Outline)
                    } else if revealed {
                        Badge::new("Identities Revealed")
                            .variant(BadgeVariant::Success)
                            .dot(true)
                    } else {
                        Badge::new("Blind Arena")
                            .variant(BadgeVariant::Warning)
                            .dot(true)
                    })
                    .child(Badge::mono(if is_sync_enabled {
                        "ScrollSync: ON"
                    } else {
                        "ScrollSync: OFF"
                    })),
            );

        let left_pane = render_candidate_pane(
            &self.id,
            true,
            &self.left,
            0,
            self.blind_mode,
            current_vote,
            cmp,
            self.viewport_height,
            &sync_group,
            &left_scroll,
            pane_r,
            &theme,
        );
        let right_pane = render_candidate_pane(
            &self.id,
            false,
            &self.right,
            1,
            self.blind_mode,
            current_vote,
            cmp,
            self.viewport_height,
            &sync_group,
            &right_scroll,
            pane_r,
            &theme,
        );

        // Bottom Arena voting bar
        let make_vote_btn = |v: ArenaVote, slot_name: &'static str, icon: Lucide| {
            let is_selected = current_vote == Some(v);
            let variant = if is_selected {
                match v {
                    ArenaVote::BothBad => ButtonVariant::Destructive,
                    ArenaVote::Tie => ButtonVariant::Secondary,
                    ArenaVote::LeftBetter | ArenaVote::RightBetter => ButtonVariant::Default,
                }
            } else {
                ButtonVariant::Outline
            };
            let emit = emit_vote.clone();
            Button::new(slot_id(&self.id, slot_name), v.label())
                .size(ButtonSize::Sm)
                .variant(variant)
                .icon(icon)
                .disabled(self.disabled)
                .on_click(move |_, win, app| emit(Some(v), win, app))
        };

        let status_hint = if let Some(v) = current_vote {
            SharedString::from(format!(
                "Recorded vote: {} — model identities unlocked.",
                v.label()
            ))
        } else if self.blind_mode {
            SharedString::from("Blind mode active — vote below to reveal Model A & Model B.")
        } else {
            SharedString::from("Compare both completions and select the stronger response.")
        };

        let voting_bar = div()
            .w_full()
            .min_w_0()
            .px_4()
            .py_3()
            .rounded_b_inner(outer_r)
            .bg(theme.surface_sunken())
            .border_t_1()
            .border_color(theme.border)
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2p5()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(
                        div().flex_shrink_0().child(
                            Icon::new(if current_vote.is_some() {
                                Lucide::CheckCircle2
                            } else if self.blind_mode {
                                Lucide::EyeOff
                            } else {
                                Lucide::Sparkles
                            })
                            .size(px(14.0))
                            .color(if current_vote.is_some() {
                                theme.status_success()
                            } else {
                                theme.muted_foreground
                            }),
                        ),
                    )
                    .child(div().min_w_0().truncate().child(status_hint)),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(make_vote_btn(
                        ArenaVote::LeftBetter,
                        "vote_left",
                        Lucide::ThumbsUp,
                    ))
                    .child(make_vote_btn(
                        ArenaVote::Tie,
                        "vote_tie",
                        Lucide::ChevronsLeftRight,
                    ))
                    .child(make_vote_btn(
                        ArenaVote::BothBad,
                        "vote_bad",
                        Lucide::ThumbsDown,
                    ))
                    .child(make_vote_btn(
                        ArenaVote::RightBetter,
                        "vote_right",
                        Lucide::ThumbsUp,
                    )),
            );

        div()
            .id(self.id)
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .rounded(outer_r)
            .border_1()
            .border_color(theme.border)
            .bg(theme.card)
            .shadow_sm()
            .disabled_style(self.disabled)
            .child(top_banner)
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .p_3()
                    .flex()
                    .gap_3()
                    .child(left_pane)
                    .child(right_pane),
            )
            .child(voting_bar)
    }
}
