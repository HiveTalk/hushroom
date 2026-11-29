//! Animated responsive [`SidebarShell`] builder wrapping primary and optional secondary
//! right [`super::Sidebar`] panes with smooth GPU width transitions and drag-resizable rail.

use std::sync::Arc;

use gpui::{AnyElement, App, ElementId, Entity, IntoElement, StyleRefinement, Styled, Window};

use super::state::{SidebarCollapsible, SidebarSide, SidebarState, SidebarVariant};

/// Responsive layout shell wrapping a stateful [`super::Sidebar`], primary content pane,
/// and optional secondary right [`super::Sidebar`] (`sidebar-15`).
///
/// Supports shadcn/ui v4 `SidebarVariant::{Sidebar, Floating, Inset}`,
/// `SidebarCollapsible::{Offcanvas, Icon, None}`, smooth GPU-driven width transitions
/// (`anthos_base::transition`), clickable + drag-resizable [`super::SidebarRail`],
/// and an animated compact slide-over sheet below `breakpoint_px`.
#[derive(IntoElement)]
pub struct SidebarShell {
    pub(super) id: ElementId,
    pub(super) style: StyleRefinement,
    pub(super) sidebar: Option<AnyElement>,
    pub(super) right_sidebar: Option<AnyElement>,
    pub(super) content: AnyElement,
    pub(super) variant: SidebarVariant,
    pub(super) collapsible: SidebarCollapsible,
    pub(super) side: SidebarSide,
    pub(super) width_px: f32,
    pub(super) icon_width_px: f32,
    pub(super) desktop_open: bool,
    pub(super) mobile_open: bool,
    pub(super) is_resizing: bool,
    pub(super) show_rail: bool,
    pub(super) rail_resizable: bool,
    pub(super) breakpoint_px: f32,
    pub(super) right_open: bool,
    pub(super) right_width_px: f32,
    pub(super) right_collapsible: SidebarCollapsible,
    pub(super) on_desktop_toggle: Option<Arc<dyn Fn(&mut Window, &mut App) + 'static>>,
    pub(super) on_desktop_resize: Option<Arc<dyn Fn(f32, &mut Window, &mut App) + 'static>>,
    pub(super) on_desktop_drag_state: Option<Arc<dyn Fn(bool, &mut Window, &mut App) + 'static>>,
    pub(super) on_mobile_close: Option<Arc<dyn Fn(&mut Window, &mut App) + 'static>>,
}

impl SidebarShell {
    pub fn new(id: impl Into<ElementId>, content: impl IntoElement) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            sidebar: None,
            right_sidebar: None,
            content: content.into_any_element(),
            variant: SidebarVariant::Sidebar,
            collapsible: SidebarCollapsible::Offcanvas,
            side: SidebarSide::Left,
            width_px: 256.0,
            icon_width_px: 52.0,
            desktop_open: true,
            mobile_open: false,
            is_resizing: false,
            show_rail: false,
            rail_resizable: false,
            breakpoint_px: 840.0,
            right_open: true,
            right_width_px: 224.0,
            right_collapsible: SidebarCollapsible::Offcanvas,
            on_desktop_toggle: None,
            on_desktop_resize: None,
            on_desktop_drag_state: None,
            on_mobile_close: None,
        }
    }

    /// Binds layout variant, collapse mode, side, widths, animated toggle, drag-to-resize,
    /// and mobile backdrop close directly to an [`Entity<SidebarState>`].
    pub fn with_state(mut self, state_ent: &Entity<SidebarState>, cx: &App) -> Self {
        let snap = state_ent.read(cx);
        self.variant = snap.variant;
        self.collapsible = snap.collapsible;
        self.side = snap.side;
        self.width_px = snap.width_px;
        self.icon_width_px = snap.icon_width_px;
        self.desktop_open = snap.open;
        self.mobile_open = snap.open_mobile;
        self.is_resizing = snap.is_resizing;
        self.breakpoint_px = snap.breakpoint_px;
        self.rail_resizable = snap.collapsible != SidebarCollapsible::None;

        let ent_close = state_ent.clone();
        self.on_mobile_close = Some(Arc::new(move |_, app| {
            ent_close.update(app, |s, cx| {
                s.open_mobile = false;
                cx.notify();
            });
        }));
        let ent_toggle = state_ent.clone();
        self.on_desktop_toggle = Some(Arc::new(move |_, app| {
            ent_toggle.update(app, |s, cx| {
                s.toggle(false);
                cx.notify();
            });
        }));
        let ent_resize = state_ent.clone();
        self.on_desktop_resize = Some(Arc::new(move |dx, _, app| {
            ent_resize.update(app, |s, cx| {
                s.resize_by(dx);
                cx.notify();
            });
        }));
        let ent_drag = state_ent.clone();
        self.on_desktop_drag_state = Some(Arc::new(move |dragging, _, app| {
            ent_drag.update(app, |s, cx| {
                s.is_resizing = dragging;
                cx.notify();
            });
        }));
        self
    }

    /// Binds an optional secondary right sidebar (`sidebar-15`) to its own [`Entity<SidebarState>`].
    pub fn with_right_state(mut self, state_ent: &Entity<SidebarState>, cx: &App) -> Self {
        let snap = state_ent.read(cx);
        self.right_open = snap.open;
        self.right_width_px = snap.width_px;
        self.right_collapsible = snap.collapsible;
        self
    }

    pub fn sidebar(mut self, sidebar: impl IntoElement) -> Self {
        self.sidebar = Some(sidebar.into_any_element());
        self
    }

    /// Optional secondary right-hand sidebar (`sidebar-15` dual-rail layout).
    pub fn right_sidebar(mut self, sidebar: impl IntoElement) -> Self {
        self.right_sidebar = Some(sidebar.into_any_element());
        self
    }

    pub fn variant(mut self, variant: SidebarVariant) -> Self {
        self.variant = variant;
        self
    }

    pub fn collapsible(mut self, collapsible: SidebarCollapsible) -> Self {
        self.collapsible = collapsible;
        self
    }

    pub fn side(mut self, side: SidebarSide) -> Self {
        self.side = side;
        self
    }

    pub fn width(mut self, width_px: f32) -> Self {
        self.width_px = width_px.clamp(180.0, 400.0);
        self
    }

    pub fn icon_width(mut self, icon_width_px: f32) -> Self {
        self.icon_width_px = icon_width_px.clamp(44.0, 68.0);
        self
    }

    pub fn desktop_open(mut self, open: bool) -> Self {
        self.desktop_open = open;
        self
    }

    pub fn mobile_open(mut self, open: bool) -> Self {
        self.mobile_open = open;
        self
    }

    pub fn rail(mut self, show: bool) -> Self {
        self.show_rail = show;
        self
    }

    pub fn rail_resizable(mut self, resizable: bool) -> Self {
        self.rail_resizable = resizable;
        self
    }

    pub fn breakpoint(mut self, width_px: f32) -> Self {
        self.breakpoint_px = width_px.max(320.0);
        self
    }

    pub fn on_desktop_toggle(
        mut self,
        handler: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_desktop_toggle = Some(Arc::new(handler));
        self
    }

    pub fn on_mobile_close(
        mut self,
        handler: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_mobile_close = Some(Arc::new(handler));
        self
    }
}

impl Styled for SidebarShell {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}
