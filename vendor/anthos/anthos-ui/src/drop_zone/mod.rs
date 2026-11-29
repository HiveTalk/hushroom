//! Dashed file upload & ingestion dropzone matching `shadcn/ui` v4 (`registry/new-york-v4/ui/drop-zone.tsx`).
//!
//! Upstream class spec:
//! - Drop area: `group relative flex w-full flex-col items-center justify-center gap-3 rounded-xl border border-dashed border-border bg-card p-8 text-center transition-colors hover:border-primary hover:bg-primary/5 data-[active=true]:border-primary data-[active=true]:bg-primary/8`
//! - Icon badge: `flex size-12 items-center justify-center rounded-full bg-muted text-muted-foreground group-hover:bg-primary/15 group-hover:text-primary`
//! - Queue item: `flex flex-col gap-2 rounded-lg border border-border bg-card p-3`

mod render;

use std::sync::Arc;

use anthos_core::Disableable;
use gpui::{App, ClickEvent, ElementId, IntoElement, SharedString, StyleRefinement, Styled, Window};

/// A single queued or completed file artifact inside [`DropZone`].
#[derive(Clone, Debug)]
pub struct DropZoneItem {
    pub name: SharedString,
    pub size_label: SharedString,
    pub progress: Option<f32>,
    pub done: bool,
}

impl DropZoneItem {
    pub fn new(name: impl Into<SharedString>, size_label: impl Into<SharedString>) -> Self {
        Self {
            name: name.into(),
            size_label: size_label.into(),
            progress: None,
            done: false,
        }
    }

    /// Set normalized upload progress (`0.0..=1.0`).
    pub fn progress(mut self, progress: f32) -> Self {
        self.progress = Some(progress.clamp(0.0, 1.0));
        self
    }

    pub fn done(mut self, done: bool) -> Self {
        self.done = done;
        self
    }
}

#[derive(IntoElement)]
pub struct DropZone {
    pub(super) id: ElementId,
    pub(super) style: StyleRefinement,
    pub(super) title: SharedString,
    pub(super) subtitle: Option<SharedString>,
    pub(super) accept_hint: Option<SharedString>,
    pub(super) browse_label: SharedString,
    pub(super) active: bool,
    pub(super) disabled: bool,
    pub(super) items: Vec<DropZoneItem>,
    pub(super) on_browse: Option<Arc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>>,
    pub(super) on_remove_item: Option<Arc<dyn Fn(usize, &mut Window, &mut App) + 'static>>,
}

impl DropZone {
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            title: title.into(),
            subtitle: None,
            accept_hint: None,
            browse_label: "Browse Files".into(),
            active: false,
            disabled: false,
            items: Vec::new(),
            on_browse: None,
            on_remove_item: None,
        }
    }

    pub fn subtitle(mut self, subtitle: impl Into<SharedString>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    pub fn accept_hint(mut self, hint: impl Into<SharedString>) -> Self {
        self.accept_hint = Some(hint.into());
        self
    }

    pub fn browse_label(mut self, label: impl Into<SharedString>) -> Self {
        self.browse_label = label.into();
        self
    }

    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn item(mut self, item: DropZoneItem) -> Self {
        self.items.push(item);
        self
    }

    pub fn items(mut self, items: impl IntoIterator<Item = DropZoneItem>) -> Self {
        self.items.extend(items);
        self
    }

    pub fn on_browse(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_browse = Some(Arc::new(handler));
        self
    }

    pub fn on_remove_item(
        mut self,
        handler: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_remove_item = Some(Arc::new(handler));
        self
    }
}

impl Styled for DropZone {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Disableable for DropZone {
    fn with_disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drop_zone_item_clamps_progress_to_unit_interval() {
        let low = DropZoneItem::new("a.md", "4 KB").progress(-0.5);
        let high = DropZoneItem::new("b.pdf", "8 MB").progress(2.4).done(true);
        assert_eq!(low.progress, Some(0.0));
        assert_eq!(high.progress, Some(1.0));
        assert!(high.done);
    }
}
