use std::sync::Arc;

use anthos_core::{StyledExt, Theme};
use anthos_icons::{Icon, Lucide};
use anthos_ui::{Badge, Kbd};
use gpui::{
    div, prelude::*, px, App, ClickEvent, ElementId, FontWeight, Hsla, Pixels, SharedString,
    Window,
};

use super::types::{PermissionDecision, PermissionRisk};

pub(super) fn infer_scope_icon(scope: &str) -> Lucide {
    let lower = scope.to_ascii_lowercase();
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("wss://")
        || lower.starts_with("host:")
    {
        Lucide::Globe
    } else if lower.contains("postgres")
        || lower.contains("sqlite")
        || lower.starts_with("tcp://")
        || lower.starts_with("db:")
    {
        Lucide::Database
    } else {
        Lucide::Folder
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ActionTone {
    Outline,
    Secondary,
    Primary,
    CriticalApprove,
}

pub(super) fn render_decision_button(
    id: ElementId,
    decision: PermissionDecision,
    tone: ActionTone,
    disabled: bool,
    theme: &Theme,
    on_pick: Arc<dyn Fn(PermissionDecision, &mut Window, &mut App) + 'static>,
) -> gpui::AnyElement {
    let transparent = gpui::transparent_black();
    let (bg, hover_bg, fg, border) = match tone {
        ActionTone::Outline => (
            theme.input_surface(),
            theme.input_surface_hover(),
            theme.foreground,
            theme.input_border(),
        ),
        ActionTone::Secondary => (
            theme.secondary,
            theme.secondary.opacity(0.82),
            theme.secondary_foreground,
            theme.border,
        ),
        ActionTone::Primary => (
            theme.primary,
            theme.primary.opacity(0.90),
            theme.primary_foreground,
            transparent,
        ),
        ActionTone::CriticalApprove => {
            let surface = theme.destructive_surface();
            (
                surface,
                surface.opacity(0.88),
                theme.destructive_foreground,
                transparent,
            )
        }
    };

    let mut btn = div()
        .id(id)
        .flex_shrink_0()
        .h(px(32.0))
        .px_3()
        .rounded(theme.radius_md())
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_color(fg)
        .flex()
        .items_center()
        .justify_center()
        .gap_2()
        .disabled_style(disabled);

    if disabled {
        btn = btn.cursor_not_allowed();
    } else {
        btn = btn
            .hover(move |s| s.bg(hover_bg))
            .active(|s| s.opacity(0.92))
            .on_click(move |_: &ClickEvent, win, app| {
                on_pick(decision, win, app);
            });
    }

    btn.child(
        div()
            .flex_shrink_0()
            .child(Icon::new(decision.icon()).size(px(13.0)).color(fg)),
    )
    .child(
        div()
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .whitespace_nowrap()
            .child(decision.action_label()),
    )
    .child(
        div()
            .flex_shrink_0()
            .child(Kbd::xs(decision.shortcut_hint())),
    )
    .into_any_element()
}

pub(super) fn render_header(
    tool_name: &SharedString,
    agent_name: &SharedString,
    risk: PermissionRisk,
    risk_tint_bg: Hsla,
    risk_fg: Hsla,
    outer_r: Pixels,
    theme: &Theme,
) -> gpui::Div {
    // 1. Flush top header with concentric inner top radius
    div()
        .w_full()
        .min_w_0()
        .rounded_t_inner(outer_r)
        .px_4()
        .py_3()
        .border_b_1()
        .border_color(theme.border)
        .bg(theme.muted.opacity(0.28))
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap_2p5()
                .child(
                    div()
                        .size(px(30.0))
                        .flex_shrink_0()
                        .rounded(theme.radius_md())
                        .border_1()
                        .border_color(risk_fg.opacity(0.32))
                        .bg(risk_tint_bg)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(Icon::new(risk.icon()).size(px(15.0)).color(risk_fg)),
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
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme.foreground)
                                        .truncate()
                                        .child("Permission Required"),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child("·"),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .text_xs()
                                        .font_family(theme.font_mono.clone())
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme.primary)
                                        .truncate()
                                        .child(tool_name.clone()),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    div().flex_shrink_0().child(
                                        Icon::new(Lucide::Bot)
                                            .size(px(12.0))
                                            .color(theme.muted_foreground),
                                    ),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .truncate()
                                        .child(SharedString::from(format!(
                                            "Requested by {}",
                                            agent_name
                                        ))),
                                ),
                        ),
                ),
        )
        .child(
            div().flex_shrink_0().child(
                Badge::new(risk.label())
                    .variant(risk.badge_variant())
                    .dot(true),
            ),
        )
}
