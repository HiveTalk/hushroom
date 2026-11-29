//! Sheet matching `shadcn/ui` v4 (`registry/new-york-v4/ui/sheet.tsx`).
//!
//! Powered by [`anthos_primitives::ModalPortal`] (`ModalLayout::Edge(side)`), giving
//! smooth GPU-translated slide-in and slide-out transitions from any window edge.

use std::sync::Arc;

use anthos_core::{refine_style, ActiveTheme, StyledExt as _};
use anthos_icons::{Icon, Lucide};
pub use anthos_primitives::Side;
use anthos_primitives::{slot_id, Controllable, ModalLayout, ModalPortal};
use gpui::{
    div, prelude::*, px, AnyElement, App, ElementId, IntoElement, Pixels, RenderOnce,
    SharedString, StyleRefinement, Styled, Window,
};

#[derive(IntoElement)]
pub struct Sheet {
    id: ElementId,
    style: StyleRefinement,
    side: Side,
    open: Option<bool>,
    title: Option<SharedString>,
    description: Option<SharedString>,
    content: Option<AnyElement>,
    footer: Option<AnyElement>,
    size: Pixels,
    on_open_change: Option<Arc<dyn Fn(bool, &mut Window, &mut App) + 'static>>,
}

impl Sheet {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            side: Side::Right,
            open: None,
            title: None,
            description: None,
            content: None,
            footer: None,
            size: px(384.0), // sm:max-w-sm
            on_open_change: None,
        }
    }

    pub fn side(mut self, side: Side) -> Self {
        self.side = side;
        self
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = Some(open);
        self
    }

    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn description(mut self, desc: impl Into<SharedString>) -> Self {
        self.description = Some(desc.into());
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.content = Some(child.into_any_element());
        self
    }

    pub fn footer(mut self, footer: impl IntoElement) -> Self {
        self.footer = Some(footer.into_any_element());
        self
    }

    pub fn size(mut self, size: Pixels) -> Self {
        self.size = size;
        self
    }

    pub fn on_open_change(
        mut self,
        handler: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open_change = Some(Arc::new(handler));
        self
    }
}

impl Styled for Sheet {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Sheet {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let state = Controllable::new(
            slot_id(&self.id, "open"),
            self.open,
            false,
            window,
            cx,
        );
        let is_open = state.get();
        let emit_open = state.emitter(self.on_open_change);

        let sheet_id = self.id.clone();
        let style = self.style;
        let side = self.side;
        let panel_size = self.size;
        let title = self.title;
        let description = self.description;
        let content = self.content;
        let footer = self.footer;
        let close_x = emit_open.clone();

        ModalPortal::new(self.id)
            .open(is_open)
            .layout(ModalLayout::Edge(side))
            .priority(85)
            .on_open_change_arc(Some(emit_open))
            .content(move |_win, _app| {
                let close_icon_btn = div()
                    .id(slot_id(&sheet_id, "close_btn"))
                    .flex_shrink_0()
                    .p_1()
                    .rounded(theme.radius_xs())
                    .opacity(0.7)
                    .hover(|s| s.opacity(1.0).bg(theme.accent))
                    .on_click(move |_ev, win, app| close_x(false, win, app))
                    .child(
                        Icon::new(Lucide::X)
                            .size(px(16.0))
                            .color(theme.muted_foreground),
                    );

                let mut panel = div()
                    .w(panel_size)
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .bg(theme.background)
                    .text_color(theme.foreground)
                    .border_color(theme.border)
                    .elevation_lg()
                    .p_6()
                    .gap_4();

                match side {
                    Side::Right => {
                        panel = panel.h_full().w(panel_size).max_w_full().border_l_1();
                    }
                    Side::Left => {
                        panel = panel.h_full().w(panel_size).max_w_full().border_r_1();
                    }
                    Side::Top => {
                        panel = panel.w_full().h(panel_size).max_h_full().border_b_1();
                    }
                    Side::Bottom => {
                        panel = panel.w_full().h(panel_size).max_h_full().border_t_1();
                    }
                }

                let header = div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_start()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap_1p5()
                            .children(title.map(|t| {
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .text_base()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme.foreground)
                                    .child(t)
                            }))
                            .children(description.map(|d| {
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child(d)
                            })),
                    )
                    .child(close_icon_btn);

                let built = panel
                    .child(header)
                    .child(
                        div()
                            .id(slot_id(&sheet_id, "body"))
                            .w_full()
                            .min_w_0()
                            .flex_1()
                            .overflow_x_hidden()
                            .overflow_y_scroll()
                            .on_scroll(|_, _, cx| cx.stop_propagation())
                            .children(content),
                    )
                    .children(footer.map(|f| div().w_full().min_w_0().flex_shrink_0().child(f)));
                refine_style(built, &style)
            })
    }
}
