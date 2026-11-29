//! Desktop shell chrome: [`TitleBar`], [`StatusBar`], and [`StatusBarItem`] (`shadcn/ui` v4).

use std::sync::Arc;

use anthos_core::{refine_style, ActiveTheme};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{child_id, slot_id};
use gpui::{
    div, prelude::*, px, AnyElement, App, ClickEvent, ElementId, FontWeight, IntoElement, Pixels,
    RenderOnce, SharedString, StyleRefinement, Styled, Window,
};

/// Desktop window header bar (`38px`) with app identity, branch badge, centered command trigger, and window controls.
#[derive(IntoElement)]
pub struct TitleBar {
    id: ElementId,
    style: StyleRefinement,
    title: SharedString,
    app_icon: Lucide,
    branch: Option<SharedString>,
    command_placeholder: SharedString,
    on_open_command: Option<Arc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>>,
    trailing: Vec<AnyElement>,
    window_controls: bool,
    traffic_lights: bool,
    corner_radius: Pixels,
}

impl TitleBar {
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            title: title.into(),
            app_icon: Lucide::Sparkles,
            branch: None,
            command_placeholder: SharedString::new_static("Search or run command..."),
            on_open_command: None,
            trailing: Vec::new(),
            window_controls: true,
            traffic_lights: false,
            corner_radius: px(0.0),
        }
    }

    pub fn app_icon(mut self, icon: Lucide) -> Self { self.app_icon = icon; self }
    pub fn branch(mut self, branch: impl Into<SharedString>) -> Self { self.branch = Some(branch.into()); self }
    pub fn command_placeholder(mut self, text: impl Into<SharedString>) -> Self { self.command_placeholder = text.into(); self }
    pub fn on_open_command(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_open_command = Some(Arc::new(handler));
        self
    }
    pub fn trailing(mut self, el: impl IntoElement) -> Self { self.trailing.push(el.into_any_element()); self }
    pub fn window_controls(mut self, show: bool) -> Self { self.window_controls = show; self }
    pub fn traffic_lights(mut self, macos_style: bool) -> Self { self.traffic_lights = macos_style; self }
    pub fn corner_radius(mut self, radius: impl Into<Pixels>) -> Self { self.corner_radius = radius.into(); self }
}

impl Styled for TitleBar {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for TitleBar {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let left = div().flex().items_center().gap_2().min_w_0()
            .child(Icon::new(self.app_icon).size(px(15.0)).color(theme.primary))
            .child(div().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(theme.sidebar_foreground).child(self.title))
            .when_some(self.branch, |d, br| {
                d.child(div().flex().items_center().gap_1().px_1p5().py_0p5().rounded(theme.radius_xs())
                    .bg(theme.muted).border_1().border_color(theme.border).text_xs().text_color(theme.muted_foreground)
                    .child(Icon::new(Lucide::GitBranch).size(px(11.0)).color(theme.muted_foreground)).child(br))
            });

        let mut cmd_pill = div()
            .id(slot_id(&self.id, "cmd_trigger"))
            .h(px(26.0))
            .w(px(264.0))
            .max_w_full()
            .pl_2p5()
            .pr(px(5.0))
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .rounded(theme.radius_sm())
            .bg(theme.background.opacity(0.75))
            .border_1()
            .border_color(theme.border)
            .hover(|s| s.bg(theme.accent.opacity(0.6)).border_color(theme.ring.opacity(0.5)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(
                        Icon::new(Lucide::Search)
                            .size(px(12.0))
                            .color(theme.muted_foreground),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(self.command_placeholder),
                    ),
            )
            .child(crate::kbd::Kbd::xs("Ctrl+K"));
        if let Some(cb) = self.on_open_command {
            cmd_pill = cmd_pill.on_click(move |ev, win, app| cb(ev, win, app));
        }

        let win_ctrls = self.window_controls.then(|| {
            if self.traffic_lights {
                let colors = [theme.destructive, theme.chart[3], theme.chart[1]];
                div().flex().items_center().gap_1p5().pl_1().children((0..3).map(|i| {
                    div().id(child_id(&self.id, "dot", i)).size(px(10.0)).rounded(theme.radius_full()).bg(colors[i].opacity(0.85))
                }))
            } else {
                let icons = [Lucide::Minus, Lucide::Square, Lucide::X];
                div().flex().items_center().gap_0p5().pl_1().children((0..3).map(|i| {
                    let hover_bg = if i == 2 { theme.destructive.opacity(0.18) } else { theme.ghost_hover() };
                    div().id(child_id(&self.id, "win_btn", i)).size(px(24.0)).rounded(theme.radius_xs())
                        .flex().items_center().justify_center().hover(move |s| s.bg(hover_bg))
                        .child(Icon::new(icons[i]).size(px(12.0)).color(theme.muted_foreground))
                }))
            }
        });

        let cr = self.corner_radius;
        let root = div().id(self.id).w_full().min_w_0().h(px(38.0)).px_3().flex().items_center().justify_between().gap_3()
            .when(cr > px(0.0), |d| d.rounded_t(cr))
            .bg(theme.sidebar).border_b_1().border_color(theme.border)
            .child(left).child(cmd_pill)
            .child(div().flex().items_center().gap_1p5().flex_shrink_0().children(self.trailing).when_some(win_ctrls, |d, wc| d.child(wc)));

        refine_style(root, &self.style)
    }
}

/// Semantic accent tone for [`StatusBarItem`] segments.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum StatusBarTone {
    Default,
    #[default]
    Muted,
    Primary,
    Success,
    Warning,
    Destructive,
}

/// Interactive or read-only telemetry segment inside a [`StatusBar`].
#[derive(IntoElement)]
pub struct StatusBarItem {
    id: ElementId,
    style: StyleRefinement,
    has_custom_id: bool,
    label: SharedString,
    icon: Option<Lucide>,
    tone: StatusBarTone,
    on_click: Option<Arc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>>,
}

impl StatusBarItem {
    #[track_caller]
    pub fn new(label: impl Into<SharedString>) -> Self {
        let loc = core::panic::Location::caller();
        let auto_id = SharedString::from(format!("sb-item:{}:{}:{}", loc.file(), loc.line(), loc.column()));
        Self { id: ElementId::Name(auto_id), style: StyleRefinement::default(), has_custom_id: false, label: label.into(), icon: None, tone: StatusBarTone::Muted, on_click: None }
    }
    pub fn id(mut self, id: impl Into<ElementId>) -> Self { self.id = id.into(); self.has_custom_id = true; self }
    pub fn icon(mut self, icon: Lucide) -> Self { self.icon = Some(icon); self }
    pub fn tone(mut self, tone: StatusBarTone) -> Self { self.tone = tone; self }
    pub fn on_click(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Arc::new(handler));
        self
    }
}

impl Styled for StatusBarItem {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for StatusBarItem {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let fg = match self.tone {
            StatusBarTone::Default => theme.foreground,
            StatusBarTone::Muted => theme.muted_foreground,
            StatusBarTone::Primary => theme.primary,
            StatusBarTone::Success => theme.status_success(),
            StatusBarTone::Warning => theme.status_warning(),
            StatusBarTone::Destructive => theme.destructive,
        };
        let mut el = div().id(self.id).h(px(20.0)).px_1p5().rounded(theme.radius_xs()).flex().items_center().gap_1()
            .text_xs().text_color(fg)
            .when_some(self.icon, |d, ic| d.child(Icon::new(ic).size(px(12.0)).color(fg)))
            .child(self.label);
        if let Some(cb) = self.on_click {
            el = el.hover(|s| s.bg(theme.ghost_hover()).text_color(theme.foreground)).on_click(move |ev, win, app| cb(ev, win, app));
        }
        refine_style(el, &self.style)
    }
}

/// Compact `26px` bottom desktop IDE/suite telemetry bar.
#[derive(IntoElement)]
pub struct StatusBar {
    id: ElementId,
    style: StyleRefinement,
    left: Vec<StatusBarItem>,
    right: Vec<StatusBarItem>,
    corner_radius: Pixels,
}

impl StatusBar {
    pub fn new(id: impl Into<ElementId>) -> Self { Self { id: id.into(), style: StyleRefinement::default(), left: Vec::new(), right: Vec::new(), corner_radius: px(0.0) } }
    pub fn left(mut self, item: StatusBarItem) -> Self { self.left.push(item); self }
    pub fn right(mut self, item: StatusBarItem) -> Self { self.right.push(item); self }
    pub fn corner_radius(mut self, radius: impl Into<Pixels>) -> Self { self.corner_radius = radius.into(); self }
}

impl Styled for StatusBar {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for StatusBar {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let parent_id = self.id.clone();
        let cr = self.corner_radius;
        let left_els = self.left.into_iter().enumerate().map(|(i, mut it)| {
            if !it.has_custom_id { it.id = child_id(&parent_id, "left", i); }
            it
        });
        let right_els = self.right.into_iter().enumerate().map(|(i, mut it)| {
            if !it.has_custom_id { it.id = child_id(&parent_id, "right", i); }
            it
        });
        let root = div().id(self.id).w_full().min_w_0().h(px(26.0)).px_2().flex().items_center().justify_between().gap_3()
            .when(cr > px(0.0), |d| d.rounded_b(cr))
            .bg(theme.card).border_t_1().border_color(theme.border)
            .child(div().flex().items_center().gap_1().min_w_0().overflow_hidden().children(left_els))
            .child(div().flex().items_center().gap_1().flex_shrink_0().children(right_els));
        refine_style(root, &self.style)
    }
}
