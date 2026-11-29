//! Full-viewport media & architecture diagram inspection modal matching `shadcn/ui` v4
//! (`registry/new-york-v4/ui/lightbox.tsx` / media viewer dialog).
//!
//! Upstream class spec:
//! - Modal frame: `relative flex w-full max-w-3xl flex-col overflow-hidden rounded-xl border border-border bg-background shadow-lg`
//! - Toolbar: `flex items-center justify-between border-b border-border bg-card/60 px-4 py-2.5`
//! - Stage: `relative flex min-h-[340px] w-full items-center justify-center overflow-hidden bg-muted/40`
//! - Caption bar: `flex items-center justify-between border-t border-border bg-card px-4 py-3 text-sm`

mod render;
mod slide;

pub use slide::{
    clamp_zoom_percent, LightboxSlide, MAX_ZOOM_PERCENT, MIN_ZOOM_PERCENT, ZOOM_STEP_PERCENT,
};

use std::sync::Arc;

use gpui::{App, ElementId, IntoElement, StyleRefinement, Styled, Window};

#[derive(IntoElement)]
pub struct Lightbox {
    pub(super) id: ElementId,
    pub(super) slides: Vec<LightboxSlide>,
    pub(super) open: Option<bool>,
    pub(super) default_open: bool,
    pub(super) active_index: Option<usize>,
    pub(super) default_index: usize,
    pub(super) zoom_percent: Option<u32>,
    pub(super) default_zoom_percent: u32,
    pub(super) style: StyleRefinement,
    pub(super) on_open_change: Option<Arc<dyn Fn(bool, &mut Window, &mut App) + 'static>>,
    pub(super) on_navigate: Option<Arc<dyn Fn(usize, &mut Window, &mut App) + 'static>>,
    pub(super) on_zoom_change: Option<Arc<dyn Fn(u32, &mut Window, &mut App) + 'static>>,
}

impl Lightbox {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            slides: Vec::new(),
            open: None,
            default_open: false,
            active_index: None,
            default_index: 0,
            zoom_percent: None,
            default_zoom_percent: 100,
            style: StyleRefinement::default(),
            on_open_change: None,
            on_navigate: None,
            on_zoom_change: None,
        }
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = Some(open);
        self
    }

    pub fn default_open(mut self, default_open: bool) -> Self {
        self.default_open = default_open;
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

    pub fn zoom_percent(mut self, zoom_percent: u32) -> Self {
        self.zoom_percent = Some(clamp_zoom_percent(zoom_percent));
        self
    }

    pub fn default_zoom_percent(mut self, zoom_percent: u32) -> Self {
        self.default_zoom_percent = clamp_zoom_percent(zoom_percent);
        self
    }

    pub fn slide(mut self, slide: LightboxSlide) -> Self {
        self.slides.push(slide);
        self
    }

    pub fn slides(mut self, slides: impl IntoIterator<Item = LightboxSlide>) -> Self {
        self.slides.extend(slides);
        self
    }

    pub fn on_open_change(
        mut self,
        handler: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open_change = Some(Arc::new(handler));
        self
    }

    pub fn on_navigate(
        mut self,
        handler: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_navigate = Some(Arc::new(handler));
        self
    }

    pub fn on_zoom_change(
        mut self,
        handler: impl Fn(u32, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_zoom_change = Some(Arc::new(handler));
        self
    }
}

impl Styled for Lightbox {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}
