use std::cell::Cell;

use anthos_base::{NodeId, PaneNode, PaneTree, PanelId, SplitAxis};
use anthos_core::ActiveTheme;
use anthos_icons::Lucide;
use anthos_primitives::{child_id, slot_id, ControlSize, DragAxis, DragFrame, PointerDrag, Sizable};
use gpui::{
    canvas, div, prelude::*, px, size, AnyElement, App, ElementId, Entity, IntoElement, SharedString,
    Size, Window,
};

use super::{DockArea, DockPanelInfoFn, DockRenderPanelFn};
use crate::button::{Button, ButtonSize, ButtonVariant};
use crate::shell::{TabStrip, TabStripItem};
use crate::tooltip::Tooltip;

struct DockCtx<'a> {
    root_id: &'a ElementId,
    tree_ent: &'a Entity<PaneTree>,
    panel_info: &'a DockPanelInfoFn,
    render_panel: &'a DockRenderPanelFn,
    always_show_tabs: bool,
    allow_split_controls: bool,
    allow_close: bool,
}

pub(super) fn render_dock_root(
    area: DockArea,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let theme = cx.theme().clone();
    let root_opt = area.tree.read(cx).root.clone();
    let Some(root_node) = root_opt else {
        return div()
            .id(area.id)
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(area.empty_label)
            .into_any_element();
    };

    let ctx = DockCtx {
        root_id: &area.id,
        tree_ent: &area.tree,
        panel_info: &area.panel_info,
        render_panel: &area.render_panel,
        always_show_tabs: area.always_show_tabs,
        allow_split_controls: area.allow_split_controls,
        allow_close: area.allow_close,
    };
    let single_leaf = matches!(root_node, PaneNode::Tabs { .. });
    div()
        .id(area.id.clone())
        .size_full()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .child(render_node(&root_node, single_leaf, &ctx, window, cx))
        .into_any_element()
}

fn render_node(
    node: &PaneNode,
    single_leaf: bool,
    ctx: &DockCtx<'_>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    match node {
        PaneNode::Tabs { id, panels, active } => render_leaf(*id, panels, *active, single_leaf, ctx, window, cx),
        PaneNode::Split {
            id,
            axis,
            ratios,
            children,
        } => render_split(*id, *axis, ratios, children, ctx, window, cx),
    }
}

fn render_leaf(
    leaf_id: NodeId,
    panels: &[PanelId],
    active: usize,
    single_leaf: bool,
    ctx: &DockCtx<'_>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let theme = cx.theme().clone();
    let act_idx = active.min(panels.len().saturating_sub(1));
    let active_panel = panels.get(act_idx).cloned();
    let show_header = ctx.always_show_tabs || !single_leaf || panels.len() > 1;

    let header = show_header.then(|| {
        let strip_id = child_id(ctx.root_id, "leaf", leaf_id.0 as usize);
        let tab_items: Vec<TabStripItem> = panels
            .iter()
            .enumerate()
            .map(|(t_idx, pid)| {
                let info = (ctx.panel_info)(pid);
                let tr_sel = ctx.tree_ent.clone();
                let mut item = TabStripItem::new(
                    SharedString::from(format!("dock-tab-{}-{}", leaf_id.0, pid.0)),
                    info.title,
                )
                .active(t_idx == act_idx)
                .modified(info.modified)
                .on_select(move |_, _, app| {
                    tr_sel.update(app, |t, cx| {
                        t.set_active_tab(leaf_id, t_idx);
                        cx.notify();
                    });
                });
                if let Some(ic) = info.icon {
                    item = item.icon(ic);
                }
                if ctx.allow_close && info.closable {
                    let tr_cls = ctx.tree_ent.clone();
                    let pid_cls = pid.0.clone();
                    item = item.on_close(move |_, _, app| {
                        tr_cls.update(app, |t, cx| {
                            t.close_panel(&pid_cls);
                            cx.notify();
                        });
                    });
                }
                item
            })
            .collect();

        let split_trailing = (ctx.allow_split_controls && panels.len() >= 2).then(|| {
            let pid_h = active_panel.as_ref().map(|p| p.0.clone()).unwrap_or_default();
            let pid_v = pid_h.clone();
            let tr_h = ctx.tree_ent.clone();
            let tr_v = ctx.tree_ent.clone();
            div()
                .flex()
                .items_center()
                .gap_0p5()
                .child(
                    Tooltip::new(
                        SharedString::from(format!("dock-sh-tip-{}", leaf_id.0)),
                        "Split Right",
                    )
                    .trigger(
                        Button::new(SharedString::from(format!("dock-sh-{}", leaf_id.0)), "")
                            .size(ButtonSize::Xs)
                            .variant(ButtonVariant::Ghost)
                            .icon(Lucide::Columns)
                            .on_click(move |_, _, app| {
                                let p = pid_h.clone();
                                tr_h.update(app, |t, cx| {
                                    split_out_active_tab(t, leaf_id, &p, SplitAxis::Horizontal);
                                    cx.notify();
                                });
                            }),
                    ),
                )
                .child(
                    Tooltip::new(
                        SharedString::from(format!("dock-sv-tip-{}", leaf_id.0)),
                        "Split Down",
                    )
                    .trigger(
                        Button::new(SharedString::from(format!("dock-sv-{}", leaf_id.0)), "")
                            .size(ButtonSize::Xs)
                            .variant(ButtonVariant::Ghost)
                            .icon(Lucide::Rows2)
                            .on_click(move |_, _, app| {
                                let p = pid_v.clone();
                                tr_v.update(app, |t, cx| {
                                    split_out_active_tab(t, leaf_id, &p, SplitAxis::Vertical);
                                    cx.notify();
                                });
                            }),
                    ),
                )
        });

        let mut strip = TabStrip::new(strip_id)
            .with_control_size(ControlSize::Sm)
            .tabs(tab_items);
        if let Some(tr) = split_trailing {
            strip = strip.trailing(tr);
        }
        strip
    });

    let body = match active_panel {
        Some(ref pid) => (ctx.render_panel)(pid, window, cx),
        None => div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .text_xs()
            .text_color(theme.muted_foreground)
            .child("Empty pane")
            .into_any_element(),
    };

    div()
        .id(child_id(ctx.root_id, "pane", leaf_id.0 as usize))
        .size_full()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .flex()
        .flex_col()
        .bg(theme.background)
        .children(header)
        .child(
            div()
                .flex_1()
                .w_full()
                .min_w_0()
                .min_h_0()
                .overflow_hidden()
                .flex()
                .flex_col()
                .child(body),
        )
        .into_any_element()
}

fn split_out_active_tab(tree: &mut PaneTree, leaf_id: NodeId, panel_id: &str, axis: SplitAxis) {
    if panel_id.is_empty() {
        return;
    }
    let tmp_panel = format!("__split_tmp_{panel_id}");
    if tree.close_panel(panel_id) {
        let new_leaf = tree.split_pane(leaf_id, axis, panel_id, false, 0.5);
        if new_leaf.is_none() {
            tree.ensure_panel(panel_id);
        }
    } else {
        let _ = tmp_panel;
    }
}

fn render_split(
    split_id: NodeId,
    axis: SplitAxis,
    ratios: &[f32],
    children: &[PaneNode],
    ctx: &DockCtx<'_>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let theme = cx.theme().clone();
    let split_key = child_id(ctx.root_id, "split", split_id.0 as usize);
    let size_state = window.use_keyed_state(slot_id(&split_key, "size"), cx, |_, _| {
        Cell::new(size(px(800.0), px(500.0)))
    });
    let size_probe = {
        let st = size_state.clone();
        canvas(
            move |bounds, _win, cx| {
                if bounds.size.width > px(1.0) && bounds.size.height > px(1.0) {
                    st.read(cx).set(bounds.size);
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
        .size_full()
    };

    let n = children.len().max(1);
    let mut row_items: Vec<AnyElement> = Vec::with_capacity(children.len() * 2);
    for (idx, child) in children.iter().enumerate() {
        let ratio = ratios.get(idx).copied().unwrap_or(1.0 / n as f32).max(0.05);
        let mut cell = div()
            .id(child_id(&split_key, "cell", idx))
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex_basis(px(0.0))
            .overflow_hidden();
        cell.style().flex_grow = Some(ratio);
        cell.style().flex_shrink = Some(1.0);
        cell = match axis {
            SplitAxis::Horizontal => cell.h_full(),
            SplitAxis::Vertical => cell.w_full(),
        };
        row_items.push(cell.child(render_node(child, false, ctx, window, cx)).into_any_element());

        if idx + 1 < children.len() {
            let drag_axis = match axis {
                SplitAxis::Horizontal => DragAxis::Horizontal,
                SplitAxis::Vertical => DragAxis::Vertical,
            };
            let handle_id = child_id(&split_key, "sep", idx);
            let bar = match axis {
                SplitAxis::Horizontal => div()
                    .w(px(5.0))
                    .h_full()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(|s| s.bg(theme.ring.opacity(0.20)))
                    .child(div().w_px().h_full().bg(theme.border)),
                SplitAxis::Vertical => div()
                    .h(px(5.0))
                    .w_full()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(|s| s.bg(theme.ring.opacity(0.20)))
                    .child(div().h_px().w_full().bg(theme.border)),
            };
            let tr_drag = ctx.tree_ent.clone();
            let sz_ref = size_state.clone();
            let drag_el = PointerDrag::new(handle_id, bar)
                .axis(drag_axis)
                .on_drag_move(move |frame: DragFrame, _win, app| {
                    let s: Size<gpui::Pixels> = sz_ref.read(app).get();
                    let span = match axis {
                        SplitAxis::Horizontal => f32::from(s.width).max(1.0),
                        SplitAxis::Vertical => f32::from(s.height).max(1.0),
                    };
                    let delta = match axis {
                        SplitAxis::Horizontal => f32::from(frame.delta.x),
                        SplitAxis::Vertical => f32::from(frame.delta.y),
                    } / span;
                    if delta.abs() >= 0.0005 {
                        tr_drag.update(app, |t, cx| {
                            t.set_split_ratio(split_id, idx, delta);
                            cx.notify();
                        });
                    }
                });
            row_items.push(drag_el.into_any_element());
        }
    }

    let mut container = div()
        .id(split_key)
        .relative()
        .size_full()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .flex();
    if axis == SplitAxis::Vertical {
        container = container.flex_col();
    }
    container.child(size_probe).children(row_items).into_any_element()
}
