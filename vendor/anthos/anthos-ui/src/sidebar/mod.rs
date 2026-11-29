//! Stateful desktop application sidebar system modeled on shadcn/ui v4:
//! [`SidebarState`], [`SidebarVariant`] (`Sidebar` | `Floating` | `Inset`),
//! [`SidebarCollapsible`] (`Offcanvas` | `Icon` | `None`), [`SidebarRail`],
//! [`SidebarMenuSub`], [`SidebarMenuAction`], and responsive [`SidebarShell`].

mod group;
mod menu;
mod rail;
mod shell;
mod shell_render;
mod state;
mod sub;

pub use group::{SidebarGroup, SidebarTrigger};
pub use menu::{SidebarMenuButton, SidebarMenuButtonVariant};
pub use rail::{SidebarBrandHeader, SidebarMenuSkeleton, SidebarRail, SidebarSeparator};
pub use shell::SidebarShell;
pub use state::{SidebarCollapsible, SidebarSide, SidebarState, SidebarVariant};
pub use sub::{SidebarGroupAction, SidebarMenuAction, SidebarMenuBadge, SidebarMenuSub, SidebarMenuSubButton};

use anthos_core::{refine_style, ActiveTheme, StyledExt as _};
use anthos_primitives::ControlSize;
use anthos_text::InputState;
use gpui::{
    div, prelude::*, px, AnyElement, App, ElementId, Entity, IntoElement, ParentElement, Pixels,
    RenderOnce, SharedString, StyleRefinement, Styled, Window,
};

use crate::search_input::SearchInput;

/// Compact sidebar-scoped search input matching shadcn/ui `SidebarInput`.
pub fn sidebar_input(
    id: impl Into<ElementId>,
    state: &Entity<InputState>,
    value: impl Into<SharedString>,
    placeholder: impl Into<SharedString>,
) -> SearchInput {
    use anthos_primitives::Sizable as _;
    SearchInput::new(id)
        .with_control_size(ControlSize::Sm)
        .state(state)
        .value(value)
        .placeholder(placeholder)
}

/// A desktop application sidebar navigation container supporting `Sidebar`, `Floating`, and `Inset`
/// variants plus `Offcanvas` / `Icon` collapse modes.
#[derive(IntoElement)]
pub struct Sidebar {
    id: ElementId,
    style: StyleRefinement,
    collapsed: bool,
    flush: bool,
    variant: SidebarVariant,
    side: SidebarSide,
    width_px: f32,
    icon_width_px: f32,
    corner_radius: Pixels,
    header: Option<AnyElement>,
    content: Vec<AnyElement>,
    footer: Option<AnyElement>,
}

impl Sidebar {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            collapsed: false,
            flush: false,
            variant: SidebarVariant::Sidebar,
            side: SidebarSide::Left,
            width_px: 256.0,
            icon_width_px: 52.0,
            corner_radius: px(0.0),
            header: None,
            content: Vec::new(),
            footer: None,
        }
    }

    pub fn from_state(id: impl Into<ElementId>, state: &SidebarState, is_compact: bool) -> Self {
        Self::new(id)
            .variant(state.variant)
            .side(state.side)
            .width(state.width_px)
            .icon_width(state.icon_width_px)
            .collapsed(state.is_icon_collapsed(is_compact))
            .flush(true)
    }

    pub fn variant(mut self, variant: SidebarVariant) -> Self {
        self.variant = variant;
        self
    }

    pub fn side(mut self, side: SidebarSide) -> Self {
        self.side = side;
        self
    }

    pub fn corner_radius(mut self, radius: impl Into<Pixels>) -> Self {
        self.corner_radius = radius.into();
        self
    }

    pub fn collapsed(mut self, collapsed: bool) -> Self {
        self.collapsed = collapsed;
        self
    }

    pub fn flush(mut self, flush: bool) -> Self {
        self.flush = flush;
        self
    }

    pub fn width(mut self, width_px: f32) -> Self {
        self.width_px = width_px.clamp(160.0, 420.0);
        self
    }

    pub fn icon_width(mut self, icon_width_px: f32) -> Self {
        self.icon_width_px = icon_width_px.clamp(44.0, 68.0);
        self
    }

    pub fn header(mut self, header: impl IntoElement) -> Self {
        self.header = Some(header.into_any_element());
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.content.push(child.into_any_element());
        self
    }

    pub fn footer(mut self, footer: impl IntoElement) -> Self {
        self.footer = Some(footer.into_any_element());
        self
    }
}

impl Styled for Sidebar {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for Sidebar {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.content.extend(elements);
    }
}

impl RenderOnce for Sidebar {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let width = if self.collapsed {
            px(self.icon_width_px)
        } else {
            px(self.width_px)
        };

        let cr = self.corner_radius;
        let is_floating = self.variant == SidebarVariant::Floating;
        let is_inset = self.variant == SidebarVariant::Inset;

        let mut inner = div()
            .id(self.id)
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .flex_shrink_0()
            .flex()
            .flex_col()
            .w(width)
            .h_full()
            .bg(theme.sidebar)
            .text_color(theme.sidebar_foreground)
            .when(cr > px(0.0) && !is_floating, |d| {
                d.rounded_tl(cr).rounded_bl(cr)
            })
            .when(is_floating, |d| {
                d.rounded(theme.radius_lg())
                    .border_1()
                    .border_color(theme.sidebar_border)
                    .elevation_sm()
            })
            .when(!is_floating && !is_inset && self.side == SidebarSide::Left, |d| {
                d.border_r_1().border_color(theme.sidebar_border)
            })
            .when(!is_floating && !is_inset && self.side == SidebarSide::Right, |d| {
                d.border_l_1().border_color(theme.sidebar_border)
            })
            .when(!self.flush, |d| d.p_2().gap_2());

        if let Some(header) = self.header {
            inner = inner.child(header);
        }

        let body = div()
            .flex_1()
            .w_full()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .when(!self.flush, |d| d.gap_3())
            .overflow_hidden()
            .children(self.content);

        inner = inner.child(body);

        if let Some(footer) = self.footer {
            inner = inner.child(footer);
        }

        if is_floating {
            refine_style(div().h_full().p_2().flex_shrink_0().child(inner), &self.style)
                .into_any_element()
        } else {
            refine_style(inner, &self.style).into_any_element()
        }
    }
}
