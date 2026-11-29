use anthos_core::ActiveTheme;
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{child_id, slot_id, Align, Side};
use anthos_ui::{Badge, BadgeVariant, Popover, Tooltip};
use gpui::{
    div, prelude::*, px, App, FontWeight, IntoElement, RenderOnce, SharedString, Window,
};

use super::model::{partition_presence_peers, PresenceAvatarStack};

impl RenderOnce for PresenceAvatarStack {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (diam, overlap_px, dot_px, font_px) = self.size.metrics();
        let (visible, overflow) = partition_presence_peers(&self.peers, self.max_visible);
        let base_id = self.id.clone();

        let avatar_els = visible.iter().enumerate().map(|(idx, peer)| {
            let accent = theme.chart[peer.color_slot % theme.chart.len()];
            let status_col = peer.activity.indicator_color(&theme);
            let tip_label = match &peer.detail {
                Some(det) => format!("{} · {} ({})", peer.name, peer.activity.label(), det),
                None => format!("{} · {}", peer.name, peer.activity.label()),
            };

            let avatar_circle = div()
                .id(child_id(&base_id, "peer_av", idx))
                .relative()
                .flex_shrink_0()
                .size(diam)
                .when(idx > 0, |d| d.ml(-overlap_px))
                .rounded_full()
                .bg(accent.opacity(if theme.is_dark { 0.26 } else { 0.18 }))
                .border_2()
                .border_color(theme.background)
                .flex()
                .items_center()
                .justify_center()
                .child(if peer.is_agent {
                    Icon::new(Lucide::Bot)
                        .size(font_px + px(2.0))
                        .color(accent)
                        .into_any_element()
                } else {
                    div()
                        .text_size(font_px)
                        .line_height(font_px)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.foreground)
                        .child(peer.initials.clone())
                        .into_any_element()
                })
                .child(
                    div()
                        .absolute()
                        .right(px(-1.0))
                        .bottom(px(-1.0))
                        .size(dot_px)
                        .rounded_full()
                        .bg(status_col)
                        .border_1()
                        .border_color(theme.background),
                );

            Tooltip::new(child_id(&base_id, "peer_tip", idx), tip_label)
                .side(Side::Top)
                .trigger(avatar_circle)
                .into_any_element()
        });

        let overflow_pill = (overflow > 0).then(|| {
            div()
                .id(slot_id(&base_id, "overflow_chip"))
                .flex_shrink_0()
                .h(diam)
                .min_w(diam)
                .px_2()
                .ml(-overlap_px)
                .rounded_full()
                .bg(theme.muted)
                .border_2()
                .border_color(theme.background)
                .flex()
                .items_center()
                .justify_center()
                .hover(|s| s.bg(theme.accent))
                .text_size(font_px)
                .line_height(font_px)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.muted_foreground)
                .child(format!("+{overflow}"))
        });

        let stack_row = div()
            .id(slot_id(&base_id, "stack_trigger"))
            .flex()
            .items_center()
            .children(avatar_els)
            .when_some(overflow_pill, |d, chip| d.child(chip));

        if !self.show_roster_popover || self.peers.is_empty() {
            return div()
                .id(self.id)
                .flex()
                .items_center()
                .child(stack_row)
                .into_any_element();
        }

        let agent_count = self.peers.iter().filter(|p| p.is_agent).count();
        let human_count = self.peers.len().saturating_sub(agent_count);
        let on_pick = self.on_select_peer;
        let roster_rows = self.peers.into_iter().enumerate().map(|(idx, peer)| {
            let accent = theme.chart[peer.color_slot % theme.chart.len()];
            let status_col = peer.activity.indicator_color(&theme);
            let pick_cb = on_pick.clone();

            let mut row = div()
                .id(child_id(&base_id, "roster_row", idx))
                .w_full()
                .min_w_0()
                .px_2()
                .py_1p5()
                .rounded(theme.radius_sm())
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .hover(|s| s.bg(theme.accent.opacity(0.6)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .relative()
                                .flex_shrink_0()
                                .size(px(26.0))
                                .rounded_full()
                                .bg(accent.opacity(if theme.is_dark { 0.26 } else { 0.18 }))
                                .border_1()
                                .border_color(accent.opacity(0.45))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(if peer.is_agent {
                                    Icon::new(Lucide::Bot)
                                        .size(px(13.0))
                                        .color(accent)
                                        .into_any_element()
                                } else {
                                    div()
                                        .text_size(px(10.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme.foreground)
                                        .child(peer.initials)
                                        .into_any_element()
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .min_w_0()
                                                .truncate()
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(theme.foreground)
                                                .child(peer.name),
                                        )
                                        .when(peer.is_agent, |d| {
                                            d.child(
                                                div().flex_shrink_0().child(
                                                    Badge::new("AI")
                                                        .variant(BadgeVariant::Secondary),
                                                ),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .truncate()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(
                                            peer.detail.unwrap_or_else(|| {
                                                SharedString::new_static(peer.activity.label())
                                            }),
                                        ),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(div().size(px(7.0)).rounded_full().bg(status_col))
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(theme.muted_foreground)
                                .child(peer.activity.label()),
                        ),
                );

            if let Some(cb) = pick_cb {
                row = row.on_click(move |_, win, app| cb(idx, win, app));
            }
            row
        });

        let roster_panel = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .pb_2()
                    .border_b_1()
                    .border_color(theme.border)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child(self.roster_title),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!("{human_count} human · {agent_count} AI")),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .children(roster_rows),
            );

        div()
            .id(self.id)
            .flex()
            .items_center()
            .child(
                Popover::new(slot_id(&base_id, "roster_popover"))
                    .side(Side::Bottom)
                    .align(Align::End)
                    .width(px(312.0))
                    .trigger(stack_row)
                    .content(roster_panel),
            )
            .into_any_element()
    }
}
