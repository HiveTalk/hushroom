//! Multi-chip `TagInput` matching `shadcn/ui` v4 pill & input conventions.

mod render;

use std::sync::Arc;

use anthos_core::{ControlSize, Disableable, Sizable};
use gpui::{App, ElementId, IntoElement, SharedString, StyleRefinement, Styled, Window};

/// Trim, deduplicate (ASCII case-insensitive), and append `raw` if under `max_tags`.
pub fn try_append_tag(
    existing: &[SharedString],
    raw: &str,
    max_tags: Option<usize>,
) -> Option<(SharedString, Vec<SharedString>)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if max_tags.is_some_and(|limit| existing.len() >= limit) {
        return None;
    }
    if existing
        .iter()
        .any(|t| t.as_ref().eq_ignore_ascii_case(trimmed))
    {
        return None;
    }
    let added = SharedString::from(trimmed.to_string());
    let mut next = existing.to_vec();
    next.push(added.clone());
    Some((added, next))
}

/// Remove the tag at `index`, returning `(removed_tag, updated_tags)`.
pub fn remove_tag_at(
    existing: &[SharedString],
    index: usize,
) -> Option<(SharedString, Vec<SharedString>)> {
    if index >= existing.len() {
        return None;
    }
    let mut next = existing.to_vec();
    let removed = next.remove(index);
    Some((removed, next))
}

/// `shadcn/ui` v4 multi-chip tag editor with inline `Input`, `+ Add` button, and suggestion pills.
#[derive(IntoElement)]
pub struct TagInput {
    pub(super) id: ElementId,
    pub(super) style: StyleRefinement,
    pub(super) size: ControlSize,
    pub(super) tags: Vec<SharedString>,
    pub(super) suggestions: Vec<SharedString>,
    pub(super) placeholder: SharedString,
    pub(super) max_tags: Option<usize>,
    pub(super) disabled: bool,
    pub(super) on_add: Option<Arc<dyn Fn(SharedString, &mut Window, &mut App) + 'static>>,
    pub(super) on_remove: Option<Arc<dyn Fn(SharedString, &mut Window, &mut App) + 'static>>,
    pub(super) on_change: Option<Arc<dyn Fn(Vec<SharedString>, &mut Window, &mut App) + 'static>>,
}

impl TagInput {
    pub fn new(
        id: impl Into<ElementId>,
        tags: impl IntoIterator<Item = impl Into<SharedString>>,
    ) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            size: ControlSize::Md,
            tags: tags.into_iter().map(Into::into).collect(),
            suggestions: Vec::new(),
            placeholder: "Add tag...".into(),
            max_tags: None,
            disabled: false,
            on_add: None,
            on_remove: None,
            on_change: None,
        }
    }

    pub fn empty(id: impl Into<ElementId>) -> Self {
        Self::new(id, std::iter::empty::<SharedString>())
    }

    pub fn tags(mut self, tags: impl IntoIterator<Item = impl Into<SharedString>>) -> Self {
        self.tags = tags.into_iter().map(Into::into).collect();
        self
    }

    pub fn suggestions(
        mut self,
        suggestions: impl IntoIterator<Item = impl Into<SharedString>>,
    ) -> Self {
        self.suggestions = suggestions.into_iter().map(Into::into).collect();
        self
    }

    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    pub fn max_tags(mut self, max: usize) -> Self {
        self.max_tags = Some(max);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_add(
        mut self,
        handler: impl Fn(SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_add = Some(Arc::new(handler));
        self
    }

    pub fn on_remove(
        mut self,
        handler: impl Fn(SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_remove = Some(Arc::new(handler));
        self
    }

    pub fn on_change(
        mut self,
        handler: impl Fn(Vec<SharedString>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Arc::new(handler));
        self
    }
}

impl Styled for TagInput {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Sizable for TagInput {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
}

impl Disableable for TagInput {
    fn with_disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deduplicates_trims_and_enforces_max_tags() {
        let base: Vec<SharedString> = vec!["vision".into(), "mcp".into()];
        assert!(try_append_tag(&base, "   ", None).is_none());
        assert!(try_append_tag(&base, "VISION", None).is_none());
        let (added, next) = try_append_tag(&base, "  tool-use ", Some(3)).unwrap();
        assert_eq!(added.as_ref(), "tool-use");
        assert_eq!(next.len(), 3);
        assert!(try_append_tag(&next, "rag", Some(3)).is_none());
        let (removed, after) = remove_tag_at(&next, 1).unwrap();
        assert_eq!(removed.as_ref(), "mcp");
        assert_eq!(after.len(), 2);
    }
}
