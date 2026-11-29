use super::{NodeId, PaneLeafRect, PaneNode, PaneRect, PanelId, SplitAxis};

pub(super) fn set_tab_rec(node: &mut PaneNode, target: NodeId, next: usize) -> bool {
    match node {
        PaneNode::Tabs { id, panels, active } if *id == target && !panels.is_empty() => {
            *active = next.min(panels.len() - 1);
            true
        }
        PaneNode::Split { children, .. } => children.iter_mut().any(|c| set_tab_rec(c, target, next)),
        _ => false,
    }
}

pub(super) fn find_or_select_panel(node: &mut PaneNode, panel_id: &str) -> Option<NodeId> {
    match node {
        PaneNode::Tabs { id, panels, active } => {
            panels.iter().position(|p| p.0 == panel_id).map(|idx| {
                *active = idx;
                *id
            })
        }
        PaneNode::Split { children, .. } => {
            children.iter_mut().find_map(|c| find_or_select_panel(c, panel_id))
        }
    }
}

pub(super) fn append_to_first_leaf(node: &mut PaneNode, pid: PanelId) -> NodeId {
    match node {
        PaneNode::Tabs { id, panels, active } => {
            panels.push(pid);
            *active = panels.len() - 1;
            *id
        }
        PaneNode::Split { children, .. } => append_to_first_leaf(&mut children[0], pid),
    }
}

pub(super) fn collect_panels(node: &PaneNode, out: &mut Vec<PanelId>) {
    match node {
        PaneNode::Tabs { panels, .. } => out.extend(panels.iter().cloned()),
        PaneNode::Split { children, .. } => children.iter().for_each(|c| collect_panels(c, out)),
    }
}

fn normalize_ratios(ratios: &mut [f32]) {
    if ratios.is_empty() {
        return;
    }
    for r in ratios.iter_mut() {
        *r = if r.is_finite() { (*r).max(0.05) } else { 0.05 };
    }
    let sum: f32 = ratios.iter().sum();
    if sum > 0.0 {
        for r in ratios.iter_mut() {
            *r /= sum;
        }
    }
}

pub(super) fn normalize_node(node: PaneNode) -> Option<PaneNode> {
    match node {
        PaneNode::Tabs { id, panels, active } => {
            if panels.is_empty() {
                None
            } else {
                Some(PaneNode::Tabs {
                    id,
                    active: active.min(panels.len() - 1),
                    panels,
                })
            }
        }
        PaneNode::Split { id, axis, ratios, children } => {
            let mut flat_children = Vec::new();
            let mut flat_ratios = Vec::new();
            let len = children.len().max(1);
            for (idx, child) in children.into_iter().enumerate() {
                let raw_r = ratios.get(idx).copied().unwrap_or(1.0 / len as f32).max(0.05);
                let Some(norm_child) = normalize_node(child) else {
                    continue;
                };
                match norm_child {
                    PaneNode::Split { axis: c_axis, ratios: c_ratios, children: c_kids, .. }
                        if c_axis == axis =>
                    {
                        for (k, cr) in c_kids.into_iter().zip(c_ratios.into_iter()) {
                            flat_children.push(k);
                            flat_ratios.push((raw_r * cr).max(0.05));
                        }
                    }
                    other => {
                        flat_children.push(other);
                        flat_ratios.push(raw_r);
                    }
                }
            }
            if flat_children.is_empty() {
                None
            } else if flat_children.len() == 1 {
                flat_children.pop()
            } else {
                normalize_ratios(&mut flat_ratios);
                Some(PaneNode::Split { id, axis, ratios: flat_ratios, children: flat_children })
            }
        }
    }
}

pub(super) fn split_recursive(
    node: &mut PaneNode,
    target: NodeId,
    axis: SplitAxis,
    split_id: NodeId,
    sibling: &mut Option<PaneNode>,
    new_first: bool,
    ratio: f32,
) -> bool {
    match node {
        PaneNode::Tabs { id, .. } if *id == target => {
            let existing_id = *id;
            let Some(sib) = sibling.take() else { return false };
            let existing = std::mem::replace(
                node,
                PaneNode::Tabs { id: existing_id, panels: vec![], active: 0 },
            );
            let (children, ratios) = if new_first {
                (vec![sib, existing], vec![ratio, 1.0 - ratio])
            } else {
                (vec![existing, sib], vec![1.0 - ratio, ratio])
            };
            *node = PaneNode::Split { id: split_id, axis, ratios, children };
            true
        }
        PaneNode::Split { children, .. } => children
            .iter_mut()
            .any(|c| split_recursive(c, target, axis, split_id, sibling, new_first, ratio)),
        _ => false,
    }
}

pub(super) fn remove_panel_recursive(node: &mut PaneNode, panel_id: &str) -> bool {
    match node {
        PaneNode::Tabs { panels, .. } => {
            if let Some(pos) = panels.iter().position(|p| p.0 == panel_id) {
                panels.remove(pos);
                true
            } else {
                false
            }
        }
        PaneNode::Split { children, .. } => {
            children.iter_mut().any(|c| remove_panel_recursive(c, panel_id))
        }
    }
}

pub(super) fn resize_split_recursive(
    node: &mut PaneNode,
    target: NodeId,
    idx: usize,
    delta: f32,
) -> bool {
    match node {
        PaneNode::Split { id, ratios, .. } if *id == target && idx + 1 < ratios.len() => {
            let pair = ratios[idx] + ratios[idx + 1];
            let next_a = (ratios[idx] + delta).clamp(0.05, (pair - 0.05).max(0.05));
            ratios[idx] = next_a;
            ratios[idx + 1] = (pair - next_a).max(0.05);
            true
        }
        PaneNode::Split { children, .. } => {
            children.iter_mut().any(|c| resize_split_recursive(c, target, idx, delta))
        }
        _ => false,
    }
}

pub(super) fn collect_layout(
    node: &PaneNode,
    rect: PaneRect,
    gap: f32,
    out: &mut Vec<PaneLeafRect>,
) {
    match node {
        PaneNode::Tabs { id, panels, active } => out.push(PaneLeafRect {
            node_id: *id,
            panels: panels.clone(),
            active: *active,
            rect,
        }),
        PaneNode::Split { axis, ratios, children, .. } if !children.is_empty() => {
            let n = children.len();
            let total_gap = gap * (n.saturating_sub(1) as f32);
            let mut offset = 0.0;
            for (i, child) in children.iter().enumerate() {
                let r = ratios.get(i).copied().unwrap_or(1.0 / n as f32);
                let child_rect = match axis {
                    SplitAxis::Horizontal => {
                        let avail = (rect.w - total_gap).max(0.0);
                        let w = avail * r;
                        let out_rect = PaneRect { x: rect.x + offset, y: rect.y, w, h: rect.h };
                        offset += w + gap;
                        out_rect
                    }
                    SplitAxis::Vertical => {
                        let avail = (rect.h - total_gap).max(0.0);
                        let h = avail * r;
                        let out_rect = PaneRect { x: rect.x, y: rect.y + offset, w: rect.w, h };
                        offset += h + gap;
                        out_rect
                    }
                };
                collect_layout(child, child_rect, gap, out);
            }
        }
        PaneNode::Split { .. } => {}
    }
}
