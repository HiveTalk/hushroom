//! Carousel matching `shadcn/ui` v4 (`registry/new-york-v4/ui/carousel.tsx` / Embla).
//!
//! Features a smooth `ease_out_cubic` sliding GPU track with mid-flight reversal,
//! [`Controllable`](anthos_primitives::Controllable) uncontrolled/controlled active index, 1-up and multi-card
//! (`items_per_view`) layouts, horizontal & vertical orientations, clickable pagination
//! dots, and keyboard arrow navigation.

mod render;

use std::sync::Arc;
use std::time::Duration;

use anthos_core::{motion, refine_style, ActiveTheme, Instant, StyledExt};
use gpui::{
    div, prelude::*, AnyElement, App, ElementId, FocusHandle, IntoElement, RenderOnce,
    StyleRefinement, Styled, Window,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CarouselOrientation {
    #[default]
    Horizontal,
    Vertical,
}

pub(super) struct CarouselAnimCell {
    pub(super) from_pos: f32,
    pub(super) to_idx: usize,
    pub(super) started_at: Instant,
}

impl CarouselAnimCell {
    pub(super) const DURATION: Duration = Duration::from_millis(260);

    pub(super) fn pos_at(&self, now: Instant) -> (f32, bool) {
        let t = (now.saturating_duration_since(self.started_at).as_secs_f32()
            / Self::DURATION.as_secs_f32())
        .clamp(0.0, 1.0);
        let eased = motion::ease_out_cubic(t);
        let target = self.to_idx as f32;
        (self.from_pos + (target - self.from_pos) * eased, t < 1.0)
    }
}

#[derive(IntoElement)]
pub struct Carousel {
    pub(super) id: ElementId,
    pub(super) active_index: Option<usize>,
    pub(super) default_index: usize,
    pub(super) items_per_view: usize,
    pub(super) slide_width: f32,
    pub(super) slide_height: f32,
    pub(super) loop_slides: bool,
    pub(super) orientation: CarouselOrientation,
    pub(super) focus_handle: Option<FocusHandle>,
    pub(super) slides: Vec<AnyElement>,
    pub(super) style: StyleRefinement,
    pub(super) on_index_change: Option<Arc<dyn Fn(usize, &mut Window, &mut App) + 'static>>,
    pub(super) on_prev: Option<Arc<dyn Fn(&mut Window, &mut App) + 'static>>,
    pub(super) on_next: Option<Arc<dyn Fn(&mut Window, &mut App) + 'static>>,
}

impl Carousel {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            active_index: None,
            default_index: 0,
            items_per_view: 1,
            slide_width: 280.0,
            slide_height: 180.0,
            loop_slides: false,
            orientation: CarouselOrientation::Horizontal,
            focus_handle: None,
            slides: Vec::new(),
            style: StyleRefinement::default(),
            on_index_change: None,
            on_prev: None,
            on_next: None,
        }
    }

    pub fn active_index(mut self, index: usize) -> Self {
        self.active_index = Some(index);
        self
    }

    pub fn default_index(mut self, index: usize) -> Self {
        self.default_index = index;
        self
    }

    pub fn items_per_view(mut self, count: usize) -> Self {
        self.items_per_view = count.max(1);
        self
    }

    pub fn slide_size(mut self, width: f32, height: f32) -> Self {
        self.slide_width = width.max(40.0);
        self.slide_height = height.max(40.0);
        self
    }

    pub fn loop_slides(mut self, enabled: bool) -> Self {
        self.loop_slides = enabled;
        self
    }

    pub fn orientation(mut self, orientation: CarouselOrientation) -> Self {
        self.orientation = orientation;
        self
    }

    pub fn track_focus(mut self, handle: &FocusHandle) -> Self {
        self.focus_handle = Some(handle.clone());
        self
    }

    pub fn slide(mut self, slide: impl IntoElement) -> Self {
        self.slides.push(slide.into_any_element());
        self
    }

    pub fn on_index_change(
        mut self,
        handler: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_index_change = Some(Arc::new(handler));
        self
    }

    pub fn on_prev(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_prev = Some(Arc::new(handler));
        self
    }

    pub fn on_next(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_next = Some(Arc::new(handler));
        self
    }
}

impl Styled for Carousel {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

#[derive(IntoElement, Default)]
pub struct CarouselItem {
    children: Vec<AnyElement>,
    style: StyleRefinement,
}

impl CarouselItem {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }
}

impl ParentElement for CarouselItem {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl Styled for CarouselItem {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for CarouselItem {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();

        let root = div()
            .flex()
            .items_center()
            .justify_center()
            .size_full()
            .surface_card(&theme)
            .p_6()
            .children(self.children);

        refine_style(root, &self.style)
    }
}
