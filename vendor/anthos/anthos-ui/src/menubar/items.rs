use std::sync::Arc;

use anthos_core::{refine_style, ActiveTheme, Disableable, StyledExt};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{slot_id, Controllable};
use gpui::{
    div, prelude::*, px, App, ElementId, IntoElement, RenderOnce, SharedString, StyleRefinement,
    Styled, Window,
};

#[derive(IntoElement)]
pub struct MenubarItem {
    id: ElementId,
    label: SharedString,
    icon: Option<Lucide>,
    shortcut: Option<SharedString>,
    inset: bool,
    disabled: bool,
    style: StyleRefinement,
    pub(super) close_menu: Option<Arc<dyn Fn(&mut Window, &mut App) + 'static>>,
    on_click: Option<Box<dyn Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static>>,
}

impl MenubarItem {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            shortcut: None,
            inset: false,
            disabled: false,
            style: StyleRefinement::default(),
            close_menu: None,
            on_click: None,
        }
    }

    pub fn icon(mut self, icon: Lucide) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn shortcut(mut self, shortcut: impl Into<SharedString>) -> Self {
        self.shortcut = Some(shortcut.into());
        self
    }

    pub fn inset(mut self, inset: bool) -> Self {
        self.inset = inset;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for MenubarItem {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let close_menu = self.close_menu;
        let on_click = self.on_click;

        let mut row = div()
            .id(self.id)
            .flex()
            .items_center()
            .justify_between()
            .w_full()
            .when(self.inset, |d| d.pl_8().pr_2())
            .when(!self.inset, |d| d.px_2())
            .py_1p5()
            .rounded(theme.radius_sm())
            .text_sm();

        if self.disabled {
            row = row.disabled_style(true).cursor_not_allowed();
        } else {
            row = row
                .hover(|s| s.bg(theme.accent).text_color(theme.accent_foreground))
                .on_click(move |e, window, cx| {
                    if let Some(ref handler) = on_click {
                        handler(e, window, cx);
                    }
                    if let Some(ref close) = close_menu {
                        close(window, cx);
                    }
                });
        }

        let mut left = div().flex_1().min_w_0().flex().items_center().gap_2();
        if let Some(icon) = self.icon {
            left = left.child(
                div()
                    .flex_shrink_0()
                    .text_color(theme.muted_foreground)
                    .child(Icon::new(icon).size(px(14.0))),
            );
        }
        left = left.child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .whitespace_nowrap()
                .child(self.label),
        );
        row = row.gap_2().child(left);

        if let Some(sc) = self.shortcut {
            row = row.child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(sc),
            );
        }

        refine_style(row, &self.style)
    }
}

impl Disableable for MenubarItem {
    fn with_disabled(self, disabled: bool) -> Self {
        MenubarItem::disabled(self, disabled)
    }
}

impl Styled for MenubarItem {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

#[derive(IntoElement)]
pub struct MenubarCheckboxItem {
    id: ElementId,
    label: SharedString,
    checked: Option<bool>,
    default_checked: bool,
    style: StyleRefinement,
    pub(super) close_menu: Option<Arc<dyn Fn(&mut Window, &mut App) + 'static>>,
    on_checked_change: Option<Arc<dyn Fn(bool, &mut Window, &mut App) + 'static>>,
}

impl MenubarCheckboxItem {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            checked: None,
            default_checked: false,
            style: StyleRefinement::default(),
            close_menu: None,
            on_checked_change: None,
        }
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = Some(checked);
        self
    }

    pub fn default_checked(mut self, checked: bool) -> Self {
        self.default_checked = checked;
        self
    }

    pub fn on_checked_change(
        mut self,
        handler: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_checked_change = Some(Arc::new(handler));
        self
    }
}

impl Styled for MenubarCheckboxItem {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for MenubarCheckboxItem {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let ctrl = Controllable::new(
            slot_id(&self.id, "checked"),
            self.checked,
            self.default_checked,
            window,
            cx,
        );
        let is_checked = ctrl.get();
        let emit = ctrl.emitter(self.on_checked_change);
        let close_menu = self.close_menu;

        let root = div()
            .id(self.id)
            .flex()
            .items_center()
            .gap_2()
            .w_full()
            .px_2()
            .py_1p5()
            .rounded(theme.radius_sm())
            .text_sm()
            .hover(|s| s.bg(theme.accent).text_color(theme.accent_foreground))
            .on_click(move |_, win, app| {
                emit(!is_checked, win, app);
                if let Some(ref close) = close_menu {
                    close(win, app);
                }
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(15.0))
                    .when(is_checked, |d| {
                        d.child(Icon::new(Lucide::Check).size(px(14.0)))
                    }),
            )
            .child(self.label);

        refine_style(root, &self.style)
    }
}

#[derive(IntoElement)]
pub struct MenubarRadioItem {
    id: ElementId,
    label: SharedString,
    selected: bool,
    style: StyleRefinement,
    pub(super) close_menu: Option<Arc<dyn Fn(&mut Window, &mut App) + 'static>>,
    on_select: Option<Arc<dyn Fn(&mut Window, &mut App) + 'static>>,
}

impl MenubarRadioItem {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, selected: bool) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            selected,
            style: StyleRefinement::default(),
            close_menu: None,
            on_select: None,
        }
    }

    pub fn on_select(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Arc::new(handler));
        self
    }
}

impl Styled for MenubarRadioItem {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for MenubarRadioItem {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let on_select = self.on_select;
        let close_menu = self.close_menu;

        let root = div()
            .id(self.id)
            .flex()
            .items_center()
            .gap_2()
            .w_full()
            .px_2()
            .py_1p5()
            .rounded(theme.radius_sm())
            .text_sm()
            .hover(|s| s.bg(theme.accent).text_color(theme.accent_foreground))
            .on_click(move |_, win, app| {
                if let Some(ref cb) = on_select {
                    cb(win, app);
                }
                if let Some(ref close) = close_menu {
                    close(win, app);
                }
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(15.0))
                    .when(self.selected, |d| {
                        d.child(
                            div()
                                .size(px(7.0))
                                .rounded(theme.radius_full())
                                .bg(theme.foreground),
                        )
                    }),
            )
            .child(self.label);

        refine_style(root, &self.style)
    }
}

#[derive(IntoElement, Default)]
pub struct MenubarSeparator {
    style: StyleRefinement,
}

impl MenubarSeparator {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Styled for MenubarSeparator {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for MenubarSeparator {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        refine_style(div().h_px().my_1().bg(theme.border), &self.style)
    }
}
