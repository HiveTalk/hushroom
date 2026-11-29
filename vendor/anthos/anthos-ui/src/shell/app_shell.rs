//! Adaptive application shell (`AppShell`) with macOS traffic-light safe inset and
//! `ViewportClass` (`Expanded` / `Medium` / `Compact`) responsive collapse.

use anthos_base::{resolve_viewport, ViewportClass};
use anthos_core::{refine_style, ActiveTheme, Space};
use anthos_primitives::slot_id;
use gpui::{
    div, prelude::*, px, AnyElement, App, ElementId, IntoElement, ParentElement, RenderOnce, Role,
    SharedString, StyleRefinement, Styled, Window,
};

use crate::typography::Text;

/// Adaptive top-level application shell that collapses sidebars and inspectors cleanly across
/// [`ViewportClass::Expanded`], [`ViewportClass::Medium`], and [`ViewportClass::Compact`],
/// and reserves leading macOS traffic-light clearance when active.
#[derive(IntoElement)]
pub struct AppShell {
    id: ElementId,
    style: StyleRefinement,
    title: Option<SharedString>,
    top_bar: Option<AnyElement>,
    rail: Option<AnyElement>,
    sidebar: Option<AnyElement>,
    inspector: Option<AnyElement>,
    bottom_bar: Option<AnyElement>,
    center: Vec<AnyElement>,
    macos_traffic_lights_inset: bool,
}

impl AppShell {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            title: None,
            top_bar: None,
            rail: None,
            sidebar: None,
            inspector: None,
            bottom_bar: None,
            center: Vec::new(),
            macos_traffic_lights_inset: cfg!(target_os = "macos"),
        }
    }

    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn top_bar(mut self, top_bar: impl IntoElement) -> Self {
        self.top_bar = Some(top_bar.into_any_element());
        self
    }

    pub fn rail(mut self, rail: impl IntoElement) -> Self {
        self.rail = Some(rail.into_any_element());
        self
    }

    pub fn sidebar(mut self, sidebar: impl IntoElement) -> Self {
        self.sidebar = Some(sidebar.into_any_element());
        self
    }

    pub fn inspector(mut self, inspector: impl IntoElement) -> Self {
        self.inspector = Some(inspector.into_any_element());
        self
    }

    pub fn bottom_bar(mut self, bottom_bar: impl IntoElement) -> Self {
        self.bottom_bar = Some(bottom_bar.into_any_element());
        self
    }

    pub fn center(mut self, center: impl IntoElement) -> Self {
        self.center.push(center.into_any_element());
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.center.push(child.into_any_element());
        self
    }

    /// Explicitly enable or disable the `76px` leading macOS traffic-light safe inset.
    pub fn macos_traffic_lights_inset(mut self, enabled: bool) -> Self {
        self.macos_traffic_lights_inset = enabled;
        self
    }
}

impl Styled for AppShell {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for AppShell {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.center.extend(elements);
    }
}

impl RenderOnce for AppShell {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let vp = resolve_viewport(window, cx);
        let border = theme.effective_border();
        let inset_left = if self.macos_traffic_lights_inset {
            px(76.0)
        } else {
            px(0.0)
        };

        let show_rail = !matches!(vp.class, ViewportClass::Compact);
        let show_sidebar = !matches!(vp.class, ViewportClass::Compact);
        let show_inspector = matches!(vp.class, ViewportClass::Expanded);

        let top_chrome = self.top_bar.or_else(|| {
            self.title.map(|title| {
                div()
                    .id(slot_id(&self.id, "top_bar"))
                    .w_full()
                    .min_w_0()
                    .h(px(40.0))
                    .flex_shrink_0()
                    .pl(inset_left + theme.space(Space::Md))
                    .pr(theme.space(Space::Md))
                    .bg(theme.sidebar)
                    .border_b_1()
                    .border_color(border)
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(Text::label(title).truncate())
                    .into_any_element()
            })
        });

        let has_top_chrome = top_chrome.is_some();

        let body_row = div()
            .id(slot_id(&self.id, "body"))
            .flex_1()
            .w_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .flex()
            .when(show_rail, |d| {
                d.when_some(self.rail, |row, rail| {
                    row.child(
                        div()
                            .id(slot_id(&self.id, "rail"))
                            .role(Role::Navigation)
                            .h_full()
                            .flex_shrink_0()
                            .when(!has_top_chrome && inset_left > px(0.0), |el| el.pt(px(28.0)))
                            .border_r_1()
                            .border_color(border)
                            .child(rail),
                    )
                })
            })
            .when(show_sidebar, |d| {
                d.when_some(self.sidebar, |row, sb| {
                    row.child(
                        div()
                            .id(slot_id(&self.id, "sidebar"))
                            .role(Role::Navigation)
                            .h_full()
                            .flex_shrink_0()
                            .border_r_1()
                            .border_color(border)
                            .child(sb),
                    )
                })
            })
            .child(
                div()
                    .id(slot_id(&self.id, "main"))
                    .role(Role::Main)
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .h_full()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .children(self.center),
            )
            .when(show_inspector, |d| {
                d.when_some(self.inspector, |row, insp| {
                    row.child(
                        div()
                            .id(slot_id(&self.id, "inspector"))
                            .h_full()
                            .flex_shrink_0()
                            .border_l_1()
                            .border_color(border)
                            .child(insp),
                    )
                })
            });

        let root = div()
            .id(self.id)
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .flex()
            .flex_col()
            .bg(theme.background)
            .text_color(theme.foreground)
            .when(vp.safe_area.top > 0.0 && !has_top_chrome, |d| {
                d.pt(px(vp.safe_area.top))
            })
            .when_some(top_chrome, |d, bar| {
                d.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex_shrink_0()
                        .when(self.macos_traffic_lights_inset, |b| b.pl(inset_left))
                        .child(bar),
                )
            })
            .child(body_row)
            .when_some(self.bottom_bar, |d, bar| {
                d.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex_shrink_0()
                        .border_t_1()
                        .border_color(border)
                        .when(vp.safe_area.bottom > 0.0, |b| b.pb(px(vp.safe_area.bottom)))
                        .child(bar),
                )
            });

        refine_style(root, &self.style)
    }
}
