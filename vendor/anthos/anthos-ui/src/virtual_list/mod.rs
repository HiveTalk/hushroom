//! Virtualized uniform-height list & 100k-row sticky-header table (`gpui::uniform_list`).

mod table;

pub use table::{VirtualTable, VirtualTableColumn};

use std::ops::Range;

use anthos_core::{refine_style, ActiveTheme};
use anthos_primitives::slot_id;
use gpui::{
    div, prelude::*, px, uniform_list, AnyElement, App, ElementId, IntoElement, Pixels, RenderOnce,
    SharedString, StyleRefinement, Styled, UniformListScrollHandle, Window,
};

#[derive(IntoElement)]
pub struct VirtualList {
    id: ElementId,
    item_count: usize,
    height: Pixels,
    scroll_handle: Option<UniformListScrollHandle>,
    header: Option<AnyElement>,
    footer: Option<AnyElement>,
    empty_message: Option<SharedString>,
    bordered: bool,
    style: StyleRefinement,
    render_range: Box<dyn Fn(Range<usize>, &mut Window, &mut App) -> Vec<AnyElement> + 'static>,
}

impl VirtualList {
    pub fn new<R: IntoElement>(
        id: impl Into<ElementId>,
        item_count: usize,
        render_range: impl 'static + Fn(Range<usize>, &mut Window, &mut App) -> Vec<R>,
    ) -> Self {
        Self {
            id: id.into(),
            item_count,
            height: px(360.0),
            scroll_handle: None,
            header: None,
            footer: None,
            empty_message: None,
            bordered: true,
            style: StyleRefinement::default(),
            render_range: Box::new(move |range, window, cx| {
                render_range(range, window, cx)
                    .into_iter()
                    .map(|el| el.into_any_element())
                    .collect()
            }),
        }
    }

    pub fn height(mut self, height: Pixels) -> Self {
        self.height = height;
        self
    }

    pub fn track_scroll(mut self, handle: &UniformListScrollHandle) -> Self {
        self.scroll_handle = Some(handle.clone());
        self
    }

    pub fn header(mut self, header: impl IntoElement) -> Self {
        self.header = Some(header.into_any_element());
        self
    }

    pub fn footer(mut self, footer: impl IntoElement) -> Self {
        self.footer = Some(footer.into_any_element());
        self
    }

    pub fn empty_message(mut self, message: impl Into<SharedString>) -> Self {
        self.empty_message = Some(message.into());
        self
    }

    pub fn bordered(mut self, bordered: bool) -> Self {
        self.bordered = bordered;
        self
    }
}

impl Styled for VirtualList {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for VirtualList {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let viewport_id = slot_id(&self.id, "viewport");
        let render_fn = self.render_range;

        let viewport: AnyElement = if self.item_count == 0 {
            let msg = self
                .empty_message
                .unwrap_or_else(|| SharedString::new_static("No matching rows."));
            div()
                .w_full()
                .h(self.height)
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(msg)
                .into_any_element()
        } else {
            let mut list = uniform_list(viewport_id, self.item_count, move |range, win, app| {
                (render_fn)(range, win, app)
            })
            .size_full();
            if let Some(ref handle) = self.scroll_handle {
                list = list.track_scroll(handle);
            }
            div()
                .w_full()
                .h(self.height)
                .overflow_hidden()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .child(list)
                .into_any_element()
        };

        let root = div()
            .id(self.id)
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .when(self.bordered, |d| {
                d.bg(theme.card)
                    .border_1()
                    .border_color(theme.border)
                    .rounded(theme.radius_lg())
            })
            .children(self.header)
            .child(viewport)
            .children(self.footer);

        refine_style(root, &self.style)
    }
}
