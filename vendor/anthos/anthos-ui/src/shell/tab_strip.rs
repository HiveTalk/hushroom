//! Reusable header tab strip ([`TabStrip`], [`TabStripItem`]) shared across Stage, Code, Git, and DockArea leaves.

use std::sync::Arc;

use anthos_core::{refine_style, ActiveTheme};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{slot_id, ControlSize, Sizable};
use gpui::{
    div, prelude::*, px, AnyElement, App, ClickEvent, ElementId, FontWeight, IntoElement,
    RenderOnce, SharedString, StyleRefinement, Styled, Window,
};

pub type TabStripClickHandler = Arc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

#[derive(Clone)]
pub struct TabStripItem {
    pub id: SharedString,
    pub icon: Option<Lucide>,
    pub title: SharedString,
    pub active: bool,
    pub modified: bool,
    pub badge: Option<SharedString>,
    pub on_select: Option<TabStripClickHandler>,
    pub on_close: Option<TabStripClickHandler>,
}

impl TabStripItem {
    pub fn new(id: impl Into<SharedString>, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            icon: None,
            title: title.into(),
            active: false,
            modified: false,
            badge: None,
            on_select: None,
            on_close: None,
        }
    }

    pub fn icon(mut self, icon: Lucide) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    pub fn modified(mut self, modified: bool) -> Self {
        self.modified = modified;
        self
    }

    pub fn badge(mut self, badge: impl Into<SharedString>) -> Self {
        self.badge = Some(badge.into());
        self
    }

    pub fn on_select(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some(Arc::new(handler));
        self
    }

    pub fn on_close(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_close = Some(Arc::new(handler));
        self
    }
}

#[derive(IntoElement)]
pub struct TabStrip {
    id: ElementId,
    style: StyleRefinement,
    size: ControlSize,
    leading: Option<AnyElement>,
    tabs: Vec<TabStripItem>,
    trailing: Option<AnyElement>,
}

impl TabStrip {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            size: ControlSize::Md,
            leading: None,
            tabs: Vec::new(),
            trailing: None,
        }
    }

    pub fn leading(mut self, el: impl IntoElement) -> Self {
        self.leading = Some(el.into_any_element());
        self
    }

    pub fn tabs(mut self, tabs: impl IntoIterator<Item = TabStripItem>) -> Self {
        self.tabs.extend(tabs);
        self
    }

    pub fn trailing(mut self, el: impl IntoElement) -> Self {
        self.trailing = Some(el.into_any_element());
        self
    }
}

impl Styled for TabStrip {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Sizable for TabStrip {
    fn with_control_size(self, size: ControlSize) -> Self {
        Self { size, ..self }
    }
}

impl RenderOnce for TabStrip {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (bar_h, pill_h) = match self.size {
            ControlSize::Xs | ControlSize::Sm => (px(34.0), px(24.0)),
            ControlSize::Md | ControlSize::Lg => (px(42.0), px(28.0)),
        };

        let mut tabs_row = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap_1()
            .overflow_x_hidden();

        for tab in self.tabs {
            let active = tab.active;
            let has_close = tab.on_close.is_some();
            let tab_eid = ElementId::Name(tab.id.clone());
            let sel_id = slot_id(&tab_eid, "select");
            let cls_id = slot_id(&tab_eid, "close");

            let mut select_area = div()
                .id(sel_id)
                .h_full()
                .min_w_0()
                .pl_2p5()
                .when(has_close, |d| d.pr_1())
                .when(!has_close, |d| d.pr_2p5())
                .flex()
                .items_center()
                .gap_1p5()
                .when_some(tab.icon, |d, ic| {
                    d.child(Icon::new(ic).size(px(12.5)).color(if active {
                        theme.primary
                    } else {
                        theme.muted_foreground
                    }))
                })
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .font_weight(if active {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(if active {
                            theme.foreground
                        } else {
                            theme.muted_foreground
                        })
                        .child(tab.title),
                )
                .when_some(tab.badge, |d, b| {
                    d.child(
                        div()
                            .px_1()
                            .rounded(theme.radius_xs())
                            .bg(theme.secondary)
                            .text_size(px(10.0))
                            .font_family(theme.font_mono.clone())
                            .text_color(theme.secondary_foreground)
                            .child(b),
                    )
                })
                .when(tab.modified, |d| {
                    d.child(
                        div()
                            .size(px(6.0))
                            .flex_shrink_0()
                            .rounded(theme.radius_full())
                            .bg(theme.chart[1]),
                    )
                });

            if let Some(on_sel) = tab.on_select {
                select_area = select_area
                    .on_click(move |ev, win, app| on_sel(ev, win, app));
            }

            let hover_bg = if active {
                theme.card
            } else {
                theme.card.opacity(0.7)
            };

            let mut pill = div()
                .id(tab_eid)
                .max_w(px(216.0))
                .min_w_0()
                .h(pill_h)
                .when(has_close, |d| d.pr_1p5())
                .rounded(theme.radius_md())
                .border_1()
                .border_color(if active {
                    theme.border
                } else {
                    gpui::transparent_black()
                })
                .bg(if active {
                    theme.card
                } else {
                    gpui::transparent_black()
                })
                .hover(move |s| s.bg(hover_bg))
                .flex()
                .items_center()
                .child(select_area);

            if let Some(on_cls) = tab.on_close {
                pill = pill.child(
                    div()
                        .id(cls_id)
                        .size(px(16.0))
                        .flex_shrink_0()
                        .rounded(theme.radius_xs())
                        .hover(|s| s.bg(theme.secondary))
                        .on_click(move |ev, win, app| {
                            win.prevent_default();
                            app.stop_propagation();
                            on_cls(ev, win, app);
                        })
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(Icon::new(Lucide::X).size(px(10.5)).color(theme.muted_foreground)),
                );
            }

            tabs_row = tabs_row.child(pill);
        }

        let root = div()
            .id(self.id)
            .w_full()
            .min_w_0()
            .h(bar_h)
            .flex_shrink_0()
            .px_3()
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.sidebar.opacity(0.6))
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .when_some(self.leading, |d, prefix| {
                d.child(div().flex_shrink_0().flex().items_center().gap_1p5().child(prefix))
            })
            .child(tabs_row)
            .when_some(self.trailing, |d, actions| {
                d.child(div().flex_shrink_0().flex().items_center().gap_1().child(actions))
            });

        refine_style(root, &self.style)
    }
}
