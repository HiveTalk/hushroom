//! Pure-data dock split/tab tree algebra (`PaneTree`) decoupled from GPUI entities.

mod ops;

use serde::{Deserialize, Serialize};

use ops::{
    append_to_first_leaf, collect_layout, collect_panels, find_or_select_panel, normalize_node,
    remove_panel_recursive, resize_split_recursive, set_tab_rec, split_recursive,
};

/// Stable node identifier inside a [`PaneTree`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct NodeId(pub u64);

/// Logical identifier for an application panel hosted inside a tab leaf.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PanelId(pub String);

impl From<&str> for PanelId {
    fn from(s: &str) -> Self {
        Self(s.to_owned())
    }
}

/// Split orientation inside [`PaneNode::Split`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SplitAxis {
    Horizontal,
    Vertical,
}

/// Computed logical layout rectangle for a leaf or panel.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PaneRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Recursive dock layout node (`Tabs` leaf or n-ary `Split`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum PaneNode {
    Tabs {
        id: NodeId,
        panels: Vec<PanelId>,
        active: usize,
    },
    Split {
        id: NodeId,
        axis: SplitAxis,
        ratios: Vec<f32>,
        children: Vec<PaneNode>,
    },
}

/// Leaf layout snapshot returned by [`PaneTree::layout_leaves`].
#[derive(Clone, Debug, PartialEq)]
pub struct PaneLeafRect {
    pub node_id: NodeId,
    pub panels: Vec<PanelId>,
    pub active: usize,
    pub rect: PaneRect,
}

/// Pure-data docking tree guaranteeing idempotent structural normalization.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PaneTree {
    pub root: Option<PaneNode>,
    next_node_id: u64,
}

impl Default for PaneTree {
    fn default() -> Self {
        Self { root: None, next_node_id: 1 }
    }
}

impl PaneTree {
    pub fn single(panels: impl IntoIterator<Item = impl Into<PanelId>>) -> Self {
        let mut tree = Self::default();
        let id = tree.allocate_id();
        tree.root = Some(PaneNode::Tabs {
            id,
            panels: panels.into_iter().map(Into::into).collect(),
            active: 0,
        });
        tree.normalize();
        tree
    }

    pub fn from_root(root: PaneNode, next_node_id: u64) -> Self {
        let mut tree = Self { root: Some(root), next_node_id: next_node_id.max(1) };
        tree.normalize();
        tree
    }

    pub fn allocate_id(&mut self) -> NodeId {
        let id = NodeId(self.next_node_id);
        self.next_node_id += 1;
        id
    }

    /// Idempotent structural normalization: removes empty tab groups, unwraps
    /// single-child splits, flattens same-axis nested splits, and normalizes ratios.
    pub fn normalize(&mut self) {
        self.root = self.root.take().and_then(normalize_node);
    }

    /// Splits the leaf identified by `target` along `axis`, creating a new sibling tab leaf.
    pub fn split_pane(
        &mut self,
        target: NodeId,
        axis: SplitAxis,
        new_panel: impl Into<PanelId>,
        new_first: bool,
        ratio: f32,
    ) -> Option<NodeId> {
        let new_id = self.allocate_id();
        let split_id = self.allocate_id();
        let sibling = PaneNode::Tabs { id: new_id, panels: vec![new_panel.into()], active: 0 };
        let mut sibling_opt = Some(sibling);
        let inserted = split_recursive(
            self.root.as_mut()?,
            target,
            axis,
            split_id,
            &mut sibling_opt,
            new_first,
            ratio.clamp(0.1, 0.9),
        );
        if inserted {
            self.normalize();
            Some(new_id)
        } else {
            None
        }
    }

    /// Closes the first panel matching `panel_id` and re-normalizes the tree.
    pub fn close_panel(&mut self, panel_id: &str) -> bool {
        let Some(root) = self.root.as_mut() else {
            return false;
        };
        let removed = remove_panel_recursive(root, panel_id);
        if removed {
            self.normalize();
        }
        removed
    }

    /// Adjusts `ratios[index]` / `ratios[index + 1]` inside `split_id`, keeping `>= 0.05` floor.
    pub fn set_split_ratio(&mut self, split_id: NodeId, index: usize, delta: f32) -> bool {
        let Some(root) = self.root.as_mut() else {
            return false;
        };
        if resize_split_recursive(root, split_id, index, delta) {
            self.normalize();
            true
        } else {
            false
        }
    }

    /// Computes exact [`PaneLeafRect`] boxes inside `root_rect` with inner `gap`.
    pub fn layout_leaves(&self, root_rect: PaneRect, gap: f32) -> Vec<PaneLeafRect> {
        let mut out = Vec::new();
        if let Some(ref node) = self.root {
            collect_layout(node, root_rect, gap.max(0.0), &mut out);
        }
        out
    }

    /// Sets the active tab index on the matching [`PaneNode::Tabs`] leaf.
    pub fn set_active_tab(&mut self, target: NodeId, active: usize) -> bool {
        self.root.as_mut().is_some_and(|r| set_tab_rec(r, target, active))
    }

    /// Activates the tab containing `panel_id`, returning `true` if found.
    pub fn select_panel(&mut self, panel_id: &str) -> bool {
        self.root.as_mut().is_some_and(|r| find_or_select_panel(r, panel_id).is_some())
    }

    /// Ensures `panel_id` exists in the tree and is active, returning its leaf [`NodeId`].
    pub fn ensure_panel(&mut self, panel_id: impl Into<PanelId>) -> NodeId {
        let pid = panel_id.into();
        if let Some(root) = self.root.as_mut()
            && let Some(id) = find_or_select_panel(root, &pid.0)
        {
            return id;
        }
        if self.root.is_none() {
            let id = self.allocate_id();
            self.root = Some(PaneNode::Tabs { id, panels: vec![pid], active: 0 });
            return id;
        }
        append_to_first_leaf(self.root.as_mut().expect("root checked"), pid)
    }

    /// Returns all [`PanelId`]s across leaves in left-to-right / top-to-bottom order.
    pub fn panel_ids(&self) -> Vec<PanelId> {
        let mut out = Vec::new();
        if let Some(ref r) = self.root {
            collect_panels(r, &mut out);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pane_tree_split_normalize_and_close_round_trip() {
        let mut tree = PaneTree::single(["editor"]);
        let root_id = NodeId(1);
        let side = tree.split_pane(root_id, SplitAxis::Horizontal, "preview", false, 0.3).unwrap();
        let _bottom = tree.split_pane(side, SplitAxis::Horizontal, "terminal", false, 0.5).unwrap();

        let once = tree.clone();
        tree.normalize();
        assert_eq!(tree, once, "normalize() must be idempotent");

        let leaves = tree.layout_leaves(PaneRect { x: 0.0, y: 0.0, w: 1000.0, h: 600.0 }, 0.0);
        assert_eq!(leaves.len(), 3);
        let total_area: f32 = leaves.iter().map(|l| l.rect.w * l.rect.h).sum();
        assert!((total_area - 600_000.0).abs() < 1.0);

        assert!(tree.close_panel("preview"));
        assert!(tree.close_panel("terminal"));
        assert!(matches!(tree.root, Some(PaneNode::Tabs { .. })));
    }

    #[test]
    fn pane_tree_tab_selection_and_ensure_panel() {
        let mut tree = PaneTree::single(["main", "logs"]);
        assert!(tree.set_active_tab(NodeId(1), 1));
        assert!(tree.select_panel("main"));
        let added_leaf = tree.ensure_panel("metrics");
        assert_eq!(added_leaf, NodeId(1));
        let ids: Vec<String> = tree.panel_ids().into_iter().map(|p| p.0).collect();
        assert_eq!(ids, vec!["main", "logs", "metrics"]);
    }
}
