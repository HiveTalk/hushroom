use std::sync::Arc;

use gpui::{App, ElementId, FocusHandle, IntoElement, SharedString, Window};

/// Metadata describing a single sibling completion branch at a conversation fork point.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConversationBranch {
    pub id: SharedString,
    pub label: SharedString,
    pub model: SharedString,
    pub timestamp: SharedString,
    pub preview: SharedString,
    pub is_pinned: bool,
}

impl ConversationBranch {
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            model: "".into(),
            timestamp: "".into(),
            preview: "".into(),
            is_pinned: false,
        }
    }

    pub fn model(mut self, model: impl Into<SharedString>) -> Self {
        self.model = model.into();
        self
    }

    pub fn timestamp(mut self, timestamp: impl Into<SharedString>) -> Self {
        self.timestamp = timestamp.into();
        self
    }

    pub fn preview(mut self, preview: impl Into<SharedString>) -> Self {
        self.preview = preview.into();
        self
    }

    pub fn pinned(mut self, is_pinned: bool) -> Self {
        self.is_pinned = is_pinned;
        self
    }
}

/// Visual presentation density for [`BranchNavigator`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum BranchNavigatorVariant {
    /// Inline `< 2 / 4 >` stepper pill + sibling chips designed to sit beneath a chat bubble.
    #[default]
    Compact,
    /// Bordered card with tree lineage header and expandable sibling branch comparison strip.
    FullCard,
}

/// Clamp `index` into valid sibling bounds `0..total` (returns `0` when `total == 0`).
#[inline]
pub fn clamp_branch_index(index: usize, total: usize) -> usize {
    if total == 0 {
        0
    } else {
        index.min(total - 1)
    }
}

/// Advance or rewind a sibling branch index by `delta` with optional modulo wrap-around.
#[inline]
pub fn step_branch_index(current: usize, total: usize, delta: isize, wrap: bool) -> usize {
    if total <= 1 {
        return 0;
    }
    let clamped = clamp_branch_index(current, total) as isize;
    let len = total as isize;
    if wrap {
        (clamped + delta).rem_euclid(len) as usize
    } else {
        (clamped + delta).clamp(0, len - 1) as usize
    }
}

/// Format a 1-based `< active / total >` sibling counter readout (e.g. `"2 / 4"`).
pub fn format_branch_counter(active_index: usize, total: usize) -> String {
    if total == 0 {
        "0 / 0".to_string()
    } else {
        let idx = clamp_branch_index(active_index, total) + 1;
        format!("{idx} / {total}")
    }
}

/// Format a conversation tree lineage breadcrumb label for a fork depth and active branch.
pub fn format_branch_tree_label(
    tree_depth: usize,
    active_index: usize,
    total: usize,
    branch_label: &str,
) -> String {
    let prefix = if tree_depth == 0 {
        "root".to_string()
    } else {
        format!("fork-L{tree_depth}")
    };
    let counter = if total == 0 {
        "0/0".to_string()
    } else {
        format!("{}/{}", clamp_branch_index(active_index, total) + 1, total)
    };
    let clean_label = branch_label.trim();
    if clean_label.is_empty() {
        format!("{prefix} / {counter}")
    } else {
        format!("{prefix} / {counter} · {clean_label}")
    }
}

/// Conversation tree fork switcher (`< 2 / 4 >`) and expandable sibling lineage strip.
#[derive(IntoElement)]
pub struct BranchNavigator {
    pub(super) id: ElementId,
    pub(super) branches: Vec<ConversationBranch>,
    pub(super) active_index: Option<usize>,
    pub(super) default_index: usize,
    pub(super) variant: BranchNavigatorVariant,
    pub(super) tree_depth: usize,
    pub(super) wrap_around: bool,
    pub(super) show_fork_button: bool,
    pub(super) fork_label: SharedString,
    pub(super) expanded: Option<bool>,
    pub(super) default_expanded: bool,
    pub(super) disabled: bool,
    pub(super) focus_handle: Option<FocusHandle>,
    pub(super) on_select: Option<Arc<dyn Fn(usize, &mut Window, &mut App) + 'static>>,
    pub(super) on_fork: Option<Arc<dyn Fn(&mut Window, &mut App) + 'static>>,
}

impl BranchNavigator {
    pub fn new(id: impl Into<ElementId>, branches: Vec<ConversationBranch>) -> Self {
        Self {
            id: id.into(),
            branches,
            active_index: None,
            default_index: 0,
            variant: BranchNavigatorVariant::Compact,
            tree_depth: 1,
            wrap_around: false,
            show_fork_button: true,
            fork_label: "Fork from here".into(),
            expanded: None,
            default_expanded: true,
            disabled: false,
            focus_handle: None,
            on_select: None,
            on_fork: None,
        }
    }

    pub fn variant(mut self, variant: BranchNavigatorVariant) -> Self {
        self.variant = variant;
        self
    }

    pub fn active_index(mut self, index: usize) -> Self {
        self.active_index = Some(index);
        self
    }

    pub fn default_index(mut self, index: usize) -> Self {
        self.default_index = index;
        self
    }

    pub fn tree_depth(mut self, depth: usize) -> Self {
        self.tree_depth = depth;
        self
    }

    pub fn wrap_around(mut self, wrap: bool) -> Self {
        self.wrap_around = wrap;
        self
    }

    pub fn show_fork_button(mut self, show: bool) -> Self {
        self.show_fork_button = show;
        self
    }

    pub fn fork_label(mut self, label: impl Into<SharedString>) -> Self {
        self.fork_label = label.into();
        self
    }

    pub fn expanded(mut self, expanded: bool) -> Self {
        self.expanded = Some(expanded);
        self
    }

    pub fn default_expanded(mut self, expanded: bool) -> Self {
        self.default_expanded = expanded;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn track_focus(mut self, handle: &FocusHandle) -> Self {
        self.focus_handle = Some(handle.clone());
        self
    }

    pub fn on_select(
        mut self,
        handler: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some(Arc::new(handler));
        self
    }

    pub fn on_fork(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_fork = Some(Arc::new(handler));
        self
    }
}
