//! Interactive GPUI dock workspace backed by [`anthos_base::PaneTree`].

mod split_render;

use std::sync::Arc;

use anthos_base::{PaneTree, PanelId};
use anthos_core::refine_style;
use gpui::{
    div, prelude::*, AnyElement, App, ElementId, Entity, IntoElement, RenderOnce, SharedString,
    StyleRefinement, Styled, Window,
};

#[derive(Clone, Debug)]
pub struct DockPanelInfo {
    pub title: SharedString,
    pub icon: Option<anthos_icons::Lucide>,
    pub closable: bool,
    pub modified: bool,
}

impl DockPanelInfo {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            icon: None,
            closable: false,
            modified: false,
        }
    }

    pub fn icon(mut self, icon: anthos_icons::Lucide) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn closable(mut self, closable: bool) -> Self {
        self.closable = closable;
        self
    }

    pub fn modified(mut self, modified: bool) -> Self {
        self.modified = modified;
        self
    }
}

pub type DockPanelInfoFn = Arc<dyn Fn(&PanelId) -> DockPanelInfo + 'static>;
pub type DockRenderPanelFn = Arc<dyn Fn(&PanelId, &mut Window, &mut App) -> AnyElement + 'static>;

/// Interactive split/tab docking container backed by [`Entity<PaneTree>`].
#[derive(IntoElement)]
pub struct DockArea {
    pub(super) id: ElementId,
    pub(super) style: StyleRefinement,
    pub(super) tree: Entity<PaneTree>,
    pub(super) panel_info: DockPanelInfoFn,
    pub(super) render_panel: DockRenderPanelFn,
    pub(super) always_show_tabs: bool,
    pub(super) allow_split_controls: bool,
    pub(super) allow_close: bool,
    pub(super) empty_label: SharedString,
}

impl DockArea {
    pub fn new(
        id: impl Into<ElementId>,
        tree: Entity<PaneTree>,
        panel_info: impl Fn(&PanelId) -> DockPanelInfo + 'static,
        render_panel: impl Fn(&PanelId, &mut Window, &mut App) -> AnyElement + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            tree,
            panel_info: Arc::new(panel_info),
            render_panel: Arc::new(render_panel),
            always_show_tabs: true,
            allow_split_controls: true,
            allow_close: false,
            empty_label: SharedString::new_static("No docked panels open."),
        }
    }

    pub fn always_show_tabs(mut self, show: bool) -> Self {
        self.always_show_tabs = show;
        self
    }

    pub fn allow_split_controls(mut self, allow: bool) -> Self {
        self.allow_split_controls = allow;
        self
    }

    pub fn allow_close(mut self, allow: bool) -> Self {
        self.allow_close = allow;
        self
    }

    pub fn empty_label(mut self, label: impl Into<SharedString>) -> Self {
        self.empty_label = label.into();
        self
    }
}

impl Styled for DockArea {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for DockArea {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = std::mem::take(&mut self.style);
        let root = div()
            .size_full()
            .min_w_0()
            .min_h_0()
            .child(split_render::render_dock_root(self, window, cx));
        refine_style(root, &style)
    }
}
