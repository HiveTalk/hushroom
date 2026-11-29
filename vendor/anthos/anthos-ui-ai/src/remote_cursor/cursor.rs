use anthos_core::{ActiveTheme, StyledExt, Theme};
use anthos_icons::{Icon, Lucide};
use gpui::{
    canvas, div, point, prelude::*, px, App, Bounds, ElementId, FontWeight, Hsla, IntoElement,
    PathBuilder, Pixels, RenderOnce, SharedString, Window,
};

use super::model::RemotePeerCursor;

pub(super) fn paint_pointer_arrow(
    window: &mut Window,
    tip_x: f32,
    tip_y: f32,
    fill_color: Hsla,
    halo: Hsla,
) {
    // Crisp 15x18 multiplayer pointer dart polygon
    let pts = [
        point(px(tip_x), px(tip_y)),
        point(px(tip_x), px(tip_y + 16.5)),
        point(px(tip_x + 4.4), px(tip_y + 12.6)),
        point(px(tip_x + 7.6), px(tip_y + 18.0)),
        point(px(tip_x + 9.9), px(tip_y + 16.8)),
        point(px(tip_x + 6.8), px(tip_y + 11.4)),
        point(px(tip_x + 12.4), px(tip_y + 11.4)),
    ];

    let mut fill_builder = PathBuilder::fill();
    fill_builder.move_to(pts[0]);
    for &p in &pts[1..] {
        fill_builder.line_to(p);
    }
    fill_builder.line_to(pts[0]);
    if let Ok(path) = fill_builder.build() {
        window.paint_path(path, fill_color);
    }

    let mut stroke_builder = PathBuilder::stroke(px(1.25));
    stroke_builder.move_to(pts[0]);
    for &p in &pts[1..] {
        stroke_builder.line_to(p);
    }
    stroke_builder.line_to(pts[0]);
    if let Ok(path) = stroke_builder.build() {
        window.paint_path(path, halo);
    }
}

/// Standalone floating peer cursor badge + vector pointer preview (`RemoteCursor`).
#[derive(IntoElement)]
pub struct RemoteCursor {
    id: ElementId,
    peer: RemotePeerCursor,
}

impl RemoteCursor {
    pub fn new(id: impl Into<ElementId>, peer: RemotePeerCursor) -> Self {
        Self {
            id: id.into(),
            peer,
        }
    }
}

impl RenderOnce for RemoteCursor {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let accent = self.peer.resolve_accent(&theme);
        let halo = theme.card;

        let arrow_canvas = canvas(
            move |bounds: Bounds<Pixels>, _window, _cx| bounds,
            move |bounds: Bounds<Pixels>, _, window: &mut Window, _cx: &mut App| {
                let x = f32::from(bounds.origin.x) + 1.5;
                let y = f32::from(bounds.origin.y) + 1.0;
                paint_pointer_arrow(window, x, y, accent, halo);
            },
        )
        .w(px(16.0))
        .h(px(20.0))
        .flex_shrink_0();

        div()
            .id(self.id)
            .flex()
            .items_start()
            .gap_1()
            .child(arrow_canvas)
            .child(render_peer_pill(&self.peer, accent, &theme))
    }
}

pub(super) fn render_peer_pill(peer: &RemotePeerCursor, accent: Hsla, theme: &Theme) -> gpui::Div {
    let pill_bg = if peer.kind.is_agent() {
        theme.card
    } else {
        accent
    };
    let pill_fg = if peer.kind.is_agent() {
        theme.foreground
    } else {
        theme.background
    };
    let role_fg = if peer.kind.is_agent() {
        theme.muted_foreground
    } else {
        theme.background.opacity(0.82)
    };

    let mut badge = div()
        .max_w(px(210.0))
        .rounded(theme.radius_md())
        .border_1()
        .border_color(if peer.kind.is_agent() {
            accent.opacity(0.65)
        } else {
            accent
        })
        .bg(pill_bg)
        .shadow_sm()
        .px_2()
        .py_1()
        .flex()
        .flex_col()
        .gap_0p5()
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .min_w_0()
                .child(
                    Icon::new(if peer.kind.is_agent() {
                        Lucide::Sparkles
                    } else {
                        Lucide::User
                    })
                    .size(px(11.5))
                    .color(if peer.kind.is_agent() {
                        accent
                    } else {
                        pill_fg
                    }),
                )
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pill_fg)
                        .truncate()
                        .child(peer.name.clone()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(role_fg)
                        .truncate()
                        .child(SharedString::from(format!("· {}", peer.role_or_model))),
                ),
        );

    if let Some(status) = &peer.status_text {
        badge = badge.child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    Icon::new(if peer.kind.is_agent() {
                        Lucide::Bot
                    } else {
                        Lucide::Activity
                    })
                    .size(px(10.5))
                    .color(if peer.kind.is_agent() {
                        accent
                    } else {
                        role_fg
                    }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_family(theme.font_mono.clone())
                        .text_xs()
                        .text_color(role_fg)
                        .truncate()
                        .child(status.clone()),
                ),
        );
    }

    badge
}

pub(super) fn render_default_backdrop(theme: &Theme) -> gpui::AnyElement {
    let mut lines = div()
        .w_full()
        .min_w_0()
        .p_4()
        .flex()
        .flex_col()
        .gap_2();
    let mock_rows: [(&str, &str); 6] = [
        ("01", "pub async fn coordinate_swarm_turn(cx: &mut AgentContext) -> Result<TurnReceipt> {"),
        ("02", "    let plan = cx.planner().decompose_wave(WavePolicy::BoundedParallel).await?;"),
        ("03", "    let quorum = cx.verify_tool_scopes(&plan.requested_capabilities)?;"),
        ("04", "    for worker in plan.spawn_peers(quorum) {"),
        ("05", "        worker.stream_telemetry(cx.telemetry_sink()).await?;"),
        ("06", "    }"),
    ];
    for (ln, code) in mock_rows {
        lines = lines.child(
            div()
                .flex_row_bounded()
                .gap_3()
                .font_family(theme.font_mono.clone())
                .text_xs()
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(theme.muted_foreground.opacity(0.55))
                        .child(ln),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(theme.muted_foreground.opacity(0.85))
                        .truncate()
                        .child(code),
                ),
        );
    }
    lines.into_any_element()
}
