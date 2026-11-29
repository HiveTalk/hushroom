//! Interactive `SidebarRail`, `SidebarBrandHeader`, `SidebarSeparator`, and `SidebarMenuSkeleton`.

use std::cell::Cell;
use std::sync::Arc;

use anthos_core::{refine_style, ActiveTheme};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{slot_id, DragAxis, DragFrame, PointerDrag};
use gpui::{
    div, prelude::*, px, AnyElement, App, ClickEvent, CursorStyle, ElementId, FontWeight,
    IntoElement, RenderOnce, Role, SharedString, StyleRefinement, Styled, Window,
};

/// Subtle vertical edge strip matching shadcn/ui `SidebarRail`:
/// - Hovering highlights a vertical guide line along the sidebar boundary.
/// - Clicking (< 4px pointer travel) toggles expand/collapse.
/// - Dragging horizontally (`>= 4px`) resizes `SidebarState::width_px` live 1:1 when `on_resize` is set.
#[derive(IntoElement)]
pub struct SidebarRail {
    id: ElementId,
    style: StyleRefinement,
    on_toggle: Option<Arc<dyn Fn(&mut Window, &mut App) + 'static>>,
    on_resize: Option<Arc<dyn Fn(f32, &mut Window, &mut App) + 'static>>,
    on_drag_state: Option<Arc<dyn Fn(bool, &mut Window, &mut App) + 'static>>,
}

impl SidebarRail {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            on_toggle: None,
            on_resize: None,
            on_drag_state: None,
        }
    }

    pub fn on_toggle(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Arc::new(handler));
        self
    }

    pub fn on_resize(mut self, handler: impl Fn(f32, &mut Window, &mut App) + 'static) -> Self {
        self.on_resize = Some(Arc::new(handler));
        self
    }

    pub fn on_drag_state(mut self, handler: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_drag_state = Some(Arc::new(handler));
        self
    }
}

impl Styled for SidebarRail {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for SidebarRail {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let on_toggle = self.on_toggle;
        let on_resize = self.on_resize;
        let on_drag_state = self.on_drag_state;
        let can_resize = on_resize.is_some();

        let strip = div()
            .id(slot_id(&self.id, "strip"))
            .role(Role::Button)
            .aria_label("Toggle or Resize Sidebar")
            .w(px(5.0))
            .h_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .when(can_resize, |d| d.cursor(CursorStyle::ResizeLeftRight))
            .hover(|s| s.bg(theme.primary.opacity(0.22)));

        if !can_resize {
            let mut clickable = strip;
            if let Some(cb) = on_toggle {
                clickable = clickable.on_click(move |_, win, app| cb(win, app));
            }
            return refine_style(clickable, &self.style).into_any_element();
        }

        let moved = window.use_keyed_state(slot_id(&self.id, "moved"), cx, |_, _| Cell::new(0.0f32));
        let moved_start = moved.clone();
        let moved_move = moved.clone();
        let moved_end = moved;
        let ds_start = on_drag_state.clone();
        let ds_end = on_drag_state;

        let drag = PointerDrag::new(self.id, refine_style(strip, &self.style))
            .axis(DragAxis::Horizontal)
            .on_drag_start(move |_, win, app| {
                moved_start.read(app).set(0.0);
                if let Some(ref cb) = ds_start {
                    cb(true, win, app);
                }
            })
            .on_drag_move(move |frame: DragFrame, win, app| {
                let dx = f32::from(frame.delta.x);
                if dx.abs() < 0.01 {
                    return;
                }
                let total = moved_move.read(app).get() + dx.abs();
                moved_move.read(app).set(total);
                if total >= 4.0
                    && let Some(ref cb) = on_resize
                {
                    cb(dx, win, app);
                }
            })
            .on_drag_end(move |win, app| {
                let total = moved_end.read(app).get();
                if let Some(ref cb) = ds_end {
                    cb(false, win, app);
                }
                if total < 4.0
                    && let Some(ref cb) = on_toggle
                {
                    cb(win, app);
                }
            });

        drag.into_any_element()
    }
}

/// Brand / workspace switcher header matching shadcn/ui `sidebar-07` & `sidebar-08` `TeamSwitcher`.
#[derive(IntoElement)]
pub struct SidebarBrandHeader {
    id: ElementId,
    style: StyleRefinement,
    icon: Lucide,
    title: SharedString,
    subtitle: Option<SharedString>,
    icon_collapsed: bool,
    trailing: Option<AnyElement>,
    on_click: Option<Arc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>>,
}

impl SidebarBrandHeader {
    pub fn new(
        id: impl Into<ElementId>,
        icon: Lucide,
        title: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            icon,
            title: title.into(),
            subtitle: None,
            icon_collapsed: false,
            trailing: None,
            on_click: None,
        }
    }

    pub fn subtitle(mut self, subtitle: impl Into<SharedString>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    pub fn icon_collapsed(mut self, collapsed: bool) -> Self {
        self.icon_collapsed = collapsed;
        self
    }

    pub fn trailing(mut self, el: impl IntoElement) -> Self {
        self.trailing = Some(el.into_any_element());
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Arc::new(handler));
        self
    }
}

impl Styled for SidebarBrandHeader {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for SidebarBrandHeader {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let badge = div()
            .size(px(28.0))
            .flex_shrink_0()
            .rounded(theme.radius_md())
            .bg(theme.primary)
            .text_color(theme.primary_foreground)
            .flex()
            .items_center()
            .justify_center()
            .child(Icon::new(self.icon).size(px(14.0)).color(theme.primary_foreground));

        let mut row = div()
            .id(self.id)
            .w_full()
            .min_w_0()
            .rounded(theme.radius_md())
            .flex()
            .items_center()
            .when(self.icon_collapsed, |d| d.justify_center().py_1())
            .when(!self.icon_collapsed, |d| d.px_2().py_1p5().gap_2p5())
            .when(self.on_click.is_some(), |d| {
                d.hover(|s| s.bg(theme.sidebar_accent.opacity(0.65)))
            })
            .child(badge);

        if !self.icon_collapsed {
            let mut text_col = div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.sidebar_foreground)
                        .child(self.title),
                );
            if let Some(sub) = self.subtitle {
                text_col = text_col.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(sub),
                );
            }
            row = row.child(text_col);
            if let Some(tr) = self.trailing {
                row = row.child(div().flex_shrink_0().child(tr));
            }
        }

        if let Some(cb) = self.on_click {
            row = row.on_click(move |ev, win, app| cb(ev, win, app));
        }

        refine_style(row, &self.style)
    }
}

/// Hairline horizontal divider scoped to the sidebar chrome (`SidebarSeparator`).
#[derive(IntoElement)]
pub struct SidebarSeparator {
    style: StyleRefinement,
}

impl Default for SidebarSeparator {
    fn default() -> Self {
        Self::new()
    }
}

impl SidebarSeparator {
    pub fn new() -> Self {
        Self {
            style: StyleRefinement::default(),
        }
    }
}

impl Styled for SidebarSeparator {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for SidebarSeparator {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        refine_style(
            div().mx_2().my_1().h_px().bg(theme.sidebar_border),
            &self.style,
        )
    }
}

/// Calm loading placeholder row matching shadcn/ui `SidebarMenuSkeleton`.
#[derive(IntoElement)]
pub struct SidebarMenuSkeleton {
    style: StyleRefinement,
    show_icon: bool,
    width_ratio: f32,
}

impl SidebarMenuSkeleton {
    pub fn new() -> Self {
        Self {
            style: StyleRefinement::default(),
            show_icon: true,
            width_ratio: 0.72,
        }
    }

    pub fn show_icon(mut self, show: bool) -> Self {
        self.show_icon = show;
        self
    }

    pub fn width_ratio(mut self, ratio: f32) -> Self {
        self.width_ratio = ratio.clamp(0.35, 0.95);
        self
    }
}

impl Default for SidebarMenuSkeleton {
    fn default() -> Self {
        Self::new()
    }
}

impl Styled for SidebarMenuSkeleton {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for SidebarMenuSkeleton {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        refine_style(
            div()
                .w_full()
                .h(px(28.0))
                .px_2()
                .flex()
                .items_center()
                .gap_2()
                .when(self.show_icon, |d| {
                    d.child(
                        div()
                            .size(px(14.0))
                            .flex_shrink_0()
                            .rounded(theme.radius_xs())
                            .bg(theme.sidebar_accent.opacity(0.65)),
                    )
                })
                .child(
                    div().flex_1().min_w_0().child(
                        div()
                            .h(px(10.0))
                            .w(gpui::relative(self.width_ratio))
                            .rounded(theme.radius_xs())
                            .bg(theme.sidebar_accent.opacity(0.55)),
                    ),
                ),
            &self.style,
        )
    }
}
