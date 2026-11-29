use std::sync::Arc;

use anthos_icons::{Icon, Lucide};
use anthos_primitives::child_id;
use gpui::{div, prelude::*, px, AnyElement, App, ElementId, FontWeight, IntoElement, SharedString, Window};

use super::model::FlatTreeItem;

pub(super) fn render_tree_row(
    tree_id: &ElementId,
    idx: usize,
    item: &FlatTreeItem,
    is_selected: bool,
    theme: &anthos_core::Theme,
    on_toggle: Arc<dyn Fn(SharedString, &mut Window, &mut App)>,
    on_select: Arc<dyn Fn(SharedString, &mut Window, &mut App)>,
) -> AnyElement {
    let row_id = child_id(tree_id, "tree_row", idx);
    let chev_id = child_id(tree_id, "tree_chev", idx);
    let guide_color = theme.border.opacity(0.65);
    let chev_hover = theme.muted.opacity(0.8);
    let row_hover = theme.muted.opacity(0.55);

    let guides = (0..item.depth).map(|_| {
        div()
            .w(px(16.0))
            .h_full()
            .flex_shrink_0()
            .flex()
            .justify_center()
            .child(div().w(px(1.0)).h_full().bg(guide_color))
    });

    let toggle_slot: AnyElement = if item.has_children {
        let id_c = item.id.clone();
        let toggle_c = on_toggle.clone();
        let chev_icon = if item.is_expanded {
            Lucide::ChevronDown
        } else {
            Lucide::ChevronRight
        };
        div()
            .id(chev_id)
            .size(px(16.0))
            .rounded(theme.radius_xs())
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .hover(move |s| s.bg(chev_hover))
            .on_click(move |_, win, app| {
                app.stop_propagation();
                toggle_c(id_c.clone(), win, app);
            })
            .child(
                Icon::new(chev_icon)
                    .size(px(13.0))
                    .color(theme.muted_foreground),
            )
            .into_any_element()
    } else {
        div().size(px(16.0)).flex_shrink_0().into_any_element()
    };

    let resolved_icon = item.icon.unwrap_or(if item.has_children {
        if item.is_expanded {
            Lucide::FolderOpen
        } else {
            Lucide::Folder
        }
    } else {
        Lucide::FileCode
    });
    let icon_color = if item.has_children {
        theme.chart[0]
    } else if is_selected {
        theme.accent_foreground
    } else {
        theme.muted_foreground
    };
    let text_color = if is_selected {
        theme.accent_foreground
    } else {
        theme.foreground
    };
    let weight = if is_selected {
        FontWeight::MEDIUM
    } else {
        FontWeight::NORMAL
    };

    let id_row = item.id.clone();
    let has_kids = item.has_children;

    div()
        .id(row_id)
        .w_full()
        .h(px(30.0))
        .px_2()
        .rounded(theme.radius_sm())
        .flex()
        .items_center()
        .gap_1()
        .when(is_selected, |d| d.bg(theme.accent))
        .when(!is_selected, |d| d.hover(move |s| s.bg(row_hover)))
        .on_click(move |_, win, app| {
            on_select(id_row.clone(), win, app);
            if has_kids {
                on_toggle(id_row.clone(), win, app);
            }
        })
        .children(guides)
        .child(toggle_slot)
        .child(
            div()
                .flex_shrink_0()
                .mr_1()
                .child(Icon::new(resolved_icon).size(px(14.0)).color(icon_color)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_sm()
                .font_weight(weight)
                .text_color(text_color)
                .child(item.label.clone()),
        )
        .children(item.badge.clone().map(|b| {
            div()
                .flex_shrink_0()
                .px(px(6.0))
                .py(px(1.0))
                .rounded(theme.radius_xs())
                .bg(theme.surface_sunken())
                .border_1()
                .border_color(theme.border)
                .text_xs()
                .font_family(theme.font_mono.clone())
                .text_color(theme.muted_foreground)
                .child(b)
        }))
        .into_any_element()
}
