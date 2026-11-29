use anthos_core::{StyledExt, Theme};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::child_id;
use anthos_ui::{Badge, BadgeVariant};
use gpui::{div, prelude::*, px, ElementId, FontWeight, Pixels, SharedString};

use super::model::McpServerEntry;

pub(super) fn render_summary_bar(
    online_servers: usize,
    total_servers: usize,
    active_tools: usize,
    theme: &Theme,
) -> gpui::Div {
    div()
        .w_full()
        .min_w_0()
        .px_3p5()
        .py_2()
        .rounded(theme.radius_lg())
        .border_1()
        .border_color(theme.border)
        .bg(theme.muted.opacity(0.28))
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .min_w_0()
                .child(
                    div().flex_shrink_0().child(
                        Icon::new(Lucide::Server)
                            .size(px(14.0))
                            .color(theme.muted_foreground),
                    ),
                )
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.foreground)
                        .truncate()
                        .child("MCP Registry"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .truncate()
                        .child(SharedString::from(format!(
                            "· {online_servers}/{total_servers} active"
                        ))),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap_1p5()
                .child(
                    Badge::new(format!("{active_tools} active tools"))
                        .variant(if active_tools > 0 {
                            BadgeVariant::Success
                        } else {
                            BadgeVariant::Outline
                        })
                        .dot(active_tools > 0),
                ),
        )
}

pub(super) fn render_empty_state(outer_r: Pixels, theme: &Theme) -> gpui::AnyElement {
    div()
        .w_full()
        .min_w_0()
        .p_6()
        .rounded(outer_r)
        .border_1()
        .border_color(theme.border)
        .bg(theme.card)
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_1p5()
        .child(
            Icon::new(Lucide::SearchX)
                .size(px(20.0))
                .color(theme.muted_foreground),
        )
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.foreground)
                .child("No matching MCP servers"),
        )
        .child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("Adjust the status filter to view registered endpoints."),
        )
        .into_any_element()
}

pub(super) fn render_tool_drawer(
    list_id: &ElementId,
    orig_idx: usize,
    srv: &McpServerEntry,
    outer_r: Pixels,
    theme: &Theme,
) -> gpui::Div {
    let ro_len = srv.read_only_tool_count();
    let wr_len = srv.write_tool_count();

    let tool_rows: Vec<gpui::AnyElement> = srv
        .tools
        .iter()
        .enumerate()
        .map(|(t_idx, tool)| {
            div()
                .id(child_id(
                    list_id,
                    "mcp_tool",
                    orig_idx.saturating_mul(256).saturating_add(t_idx),
                ))
                .w_full()
                .min_w_0()
                .px_3()
                .py_2()
                .rounded(theme.radius_md())
                .border_1()
                .border_color(theme.border.opacity(0.8))
                .bg(theme.card)
                .flex()
                .items_start()
                .justify_between()
                .gap_3()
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
                                .text_xs()
                                .font_family(theme.font_mono.clone())
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.foreground)
                                .truncate()
                                .child(tool.name.clone()),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_xs()
                                .line_height(px(17.0))
                                .text_color(theme.muted_foreground)
                                .child(tool.description.clone()),
                        ),
                )
                .child(
                    div().flex_shrink_0().child(if tool.read_only {
                        Badge::new("read-only").variant(BadgeVariant::Success)
                    } else {
                        Badge::new("write").variant(BadgeVariant::Warning)
                    }),
                )
                .into_any_element()
        })
        .collect();

    div()
        .w_full()
        .min_w_0()
        .rounded_b_inner(outer_r)
        .border_t_1()
        .border_color(theme.border)
        .bg(theme.muted.opacity(0.26))
        .p_3()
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
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.muted_foreground)
                        .truncate()
                        .child(SharedString::from(format!(
                            "Tool Catalog · {ro_len} read-only, {wr_len} write"
                        ))),
                )
                .child(
                    div().flex_shrink_0().child(Badge::mono(if srv.is_active() {
                        "callable"
                    } else {
                        "inactive"
                    })),
                ),
        )
        .children(tool_rows)
}
