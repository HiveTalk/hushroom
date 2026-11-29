//! First-principles application layout primitives: [`WorkspaceShell`], [`HeaderBar`],
//! [`PageHeader`], [`SegmentedControl`], and [`TabStrip`].

mod app_shell;
mod segmented;
mod tab_strip;
mod workspace;

pub use app_shell::AppShell;
pub use segmented::{SegmentItem, SegmentedControl};
pub use tab_strip::{TabStrip, TabStripClickHandler, TabStripItem};
pub use workspace::WorkspaceShell;

use anthos_core::{refine_style, ActiveTheme};
use anthos_icons::{Icon, Lucide};
use gpui::{
    div, prelude::*, px, AnyElement, App, ElementId, FontWeight, IntoElement, RenderOnce,
    SharedString, StyleRefinement, Styled, Window,
};

/// Surface tone preset for [`HeaderBar`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum HeaderSurface {
    #[default]
    Background,
    Sidebar,
    CardMuted,
}

/// Standardized `42px` horizontal header chrome bar shared across Handbook and Anthos apps.
#[derive(IntoElement)]
pub struct HeaderBar {
    id: ElementId,
    style: StyleRefinement,
    height_px: f32,
    surface: HeaderSurface,
    leading: Vec<AnyElement>,
    center: Option<AnyElement>,
    trailing: Vec<AnyElement>,
    sub_bar: Option<AnyElement>,
}

impl HeaderBar {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            height_px: 42.0,
            surface: HeaderSurface::Background,
            leading: Vec::new(),
            center: None,
            trailing: Vec::new(),
            sub_bar: None,
        }
    }

    pub fn height(mut self, height_px: f32) -> Self {
        self.height_px = height_px.clamp(32.0, 64.0);
        self
    }

    pub fn surface(mut self, surface: HeaderSurface) -> Self {
        self.surface = surface;
        self
    }

    pub fn leading(mut self, el: impl IntoElement) -> Self {
        self.leading.push(el.into_any_element());
        self
    }

    pub fn center(mut self, el: impl IntoElement) -> Self {
        self.center = Some(el.into_any_element());
        self
    }

    pub fn trailing(mut self, el: impl IntoElement) -> Self {
        self.trailing.push(el.into_any_element());
        self
    }

    /// Optional secondary strip rendered beneath the primary bar (used on compact/phone widths).
    pub fn sub_bar(mut self, el: impl IntoElement) -> Self {
        self.sub_bar = Some(el.into_any_element());
        self
    }
}

impl Styled for HeaderBar {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for HeaderBar {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let bg = match self.surface {
            HeaderSurface::Background => theme.background,
            HeaderSurface::Sidebar => theme.sidebar,
            HeaderSurface::CardMuted => theme.card.opacity(0.65),
        };
        let has_sub = self.sub_bar.is_some();

        let primary_row = div()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .h(px(self.height_px))
            .flex_shrink_0()
            .px_3()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .gap_2()
                    .children(self.leading),
            )
            .when_some(self.center, |d, mid| {
                d.child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .flex()
                        .items_center()
                        .child(mid),
                )
            })
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_1()
                    .children(self.trailing),
            );

        let root = if let Some(sub) = self.sub_bar {
            div()
                .id(self.id)
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .border_b_1()
                .border_color(theme.border)
                .bg(bg)
                .flex()
                .flex_col()
                .child(primary_row)
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .px_2p5()
                        .py_1()
                        .border_t_1()
                        .border_color(theme.border.opacity(0.55))
                        .flex()
                        .items_center()
                        .child(sub),
                )
        } else {
            let _ = has_sub;
            primary_row
                .id(self.id)
                .border_b_1()
                .border_color(theme.border)
                .bg(bg)
        };

        refine_style(root, &self.style)
    }
}

/// Content page title + eyebrow/badge + description + right-aligned action bar.
#[derive(IntoElement)]
pub struct PageHeader {
    style: StyleRefinement,
    eyebrow: Option<SharedString>,
    badge: Option<AnyElement>,
    icon: Option<Lucide>,
    title: SharedString,
    description: Option<SharedString>,
    actions: Vec<AnyElement>,
    compact: bool,
}

impl PageHeader {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            style: StyleRefinement::default(),
            eyebrow: None,
            badge: None,
            icon: None,
            title: title.into(),
            description: None,
            actions: Vec::new(),
            compact: false,
        }
    }

    pub fn eyebrow(mut self, eyebrow: impl Into<SharedString>) -> Self {
        self.eyebrow = Some(eyebrow.into());
        self
    }

    pub fn badge(mut self, badge: impl IntoElement) -> Self {
        self.badge = Some(badge.into_any_element());
        self
    }

    pub fn icon(mut self, icon: Lucide) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.actions.push(action.into_any_element());
        self
    }

    pub fn compact(mut self, compact: bool) -> Self {
        self.compact = compact;
        self
    }
}

impl Styled for PageHeader {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for PageHeader {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let has_eyebrow = self.eyebrow.is_some() || self.badge.is_some();

        let left = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_1()
            .when(has_eyebrow, |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .when_some(self.eyebrow, |r, eb| {
                            r.child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.muted_foreground)
                                    .child(eb),
                            )
                        })
                        .children(self.badge),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .when_some(self.icon, |r, ic| {
                        r.child(Icon::new(ic).size(px(if self.compact { 16.0 } else { 20.0 })).color(theme.primary))
                    })
                    .child(
                        div()
                            .min_w_0()
                            .when(self.compact, |t| t.text_xl())
                            .when(!self.compact, |t| t.text_3xl())
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme.foreground)
                            .child(self.title),
                    ),
            )
            .when_some(self.description, |d, desc| {
                d.child(
                    div()
                        .min_w_0()
                        .when(self.compact, |t| t.text_sm())
                        .when(!self.compact, |t| t.text_base())
                        .text_color(theme.muted_foreground)
                        .child(desc),
                )
            });

        let root = div()
            .w_full()
            .min_w_0()
            .pb(if self.compact { px(16.0) } else { px(24.0) })
            .flex()
            .flex_wrap()
            .items_end()
            .justify_between()
            .gap_3()
            .child(left)
            .when(!self.actions.is_empty(), |d| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap_2()
                        .children(self.actions),
                )
            });

        refine_style(root, &self.style)
    }
}
