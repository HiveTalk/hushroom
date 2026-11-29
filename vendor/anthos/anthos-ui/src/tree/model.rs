use std::collections::HashSet;

use anthos_icons::Lucide;
use gpui::SharedString;

#[derive(Clone, Debug)]
pub struct TreeNode {
    pub id: SharedString,
    pub label: SharedString,
    pub icon: Option<Lucide>,
    pub badge: Option<SharedString>,
    pub children: Vec<TreeNode>,
}

impl TreeNode {
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            badge: None,
            children: Vec::new(),
        }
    }

    pub fn icon(mut self, icon: Lucide) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn badge(mut self, badge: impl Into<SharedString>) -> Self {
        self.badge = Some(badge.into());
        self
    }

    pub fn child(mut self, child: TreeNode) -> Self {
        self.children.push(child);
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = TreeNode>) -> Self {
        self.children.extend(children);
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlatTreeItem {
    pub id: SharedString,
    pub label: SharedString,
    pub depth: usize,
    pub has_children: bool,
    pub is_expanded: bool,
    pub icon: Option<Lucide>,
    pub badge: Option<SharedString>,
}

pub fn flatten_tree(roots: &[TreeNode], expanded: &HashSet<SharedString>) -> Vec<FlatTreeItem> {
    fn walk(
        nodes: &[TreeNode],
        expanded: &HashSet<SharedString>,
        depth: usize,
        out: &mut Vec<FlatTreeItem>,
    ) {
        for node in nodes {
            let has_children = !node.children.is_empty();
            let is_expanded = has_children && expanded.contains(&node.id);
            out.push(FlatTreeItem {
                id: node.id.clone(),
                label: node.label.clone(),
                depth,
                has_children,
                is_expanded,
                icon: node.icon,
                badge: node.badge.clone(),
            });
            if is_expanded {
                walk(&node.children, expanded, depth + 1, out);
            }
        }
    }

    let mut out = Vec::new();
    walk(roots, expanded, 0, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_workspace_tree() -> Vec<TreeNode> {
        vec![
            TreeNode::new("crates", "crates")
                .child(
                    TreeNode::new("crates/anthos-ui", "anthos-ui")
                        .badge("3 new")
                        .child(TreeNode::new("crates/anthos-ui/src/tree.rs", "tree.rs"))
                        .child(TreeNode::new(
                            "crates/anthos-ui/src/timeline.rs",
                            "timeline.rs",
                        )),
                )
                .child(TreeNode::new("crates/anthos-core", "anthos-core")),
            TreeNode::new("Cargo.toml", "Cargo.toml").icon(Lucide::FileText),
        ]
    }

    #[test]
    fn flatten_tree_collapsed_returns_top_level_roots() {
        let roots = sample_workspace_tree();
        let expanded = HashSet::new();
        let flat = flatten_tree(&roots, &expanded);

        assert_eq!(flat.len(), 2);
        assert_eq!(flat[0].id.as_ref(), "crates");
        assert_eq!(flat[0].depth, 0);
        assert!(flat[0].has_children);
        assert!(!flat[0].is_expanded);
        assert_eq!(flat[1].id.as_ref(), "Cargo.toml");
        assert_eq!(flat[1].depth, 0);
        assert!(!flat[1].has_children);
    }

    #[test]
    fn flatten_tree_expands_and_collapses_nested_depths() {
        let roots = sample_workspace_tree();
        let mut expanded = HashSet::new();
        expanded.insert(SharedString::new_static("crates"));
        expanded.insert(SharedString::new_static("crates/anthos-ui"));

        let flat = flatten_tree(&roots, &expanded);
        assert_eq!(flat.len(), 6);
        assert_eq!(flat[0].depth, 0);
        assert!(flat[0].is_expanded);
        assert_eq!(flat[1].id.as_ref(), "crates/anthos-ui");
        assert_eq!(flat[1].depth, 1);
        assert!(flat[1].is_expanded);
        assert_eq!(flat[2].id.as_ref(), "crates/anthos-ui/src/tree.rs");
        assert_eq!(flat[2].depth, 2);
        assert_eq!(flat[3].id.as_ref(), "crates/anthos-ui/src/timeline.rs");
        assert_eq!(flat[3].depth, 2);
        assert_eq!(flat[4].id.as_ref(), "crates/anthos-core");
        assert_eq!(flat[4].depth, 1);

        // Collapsing parent `crates` hides nested `anthos-ui` children even if `crates/anthos-ui` stays in `expanded`.
        expanded.remove(&SharedString::new_static("crates"));
        let collapsed = flatten_tree(&roots, &expanded);
        assert_eq!(collapsed.len(), 2);
    }
}
