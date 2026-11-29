//! Item component for lists, activity feeds, and navigation rows.

use std::sync::Arc;

use anthos_core::{
    refine_style, ActiveTheme, ControlSize, Disableable, Selectable, Sizable, StyledExt as _,
};
use anthos_icons::{Icon, Lucide};
use gpui::{
    div, prelude::*, px, AnyElement, App, ElementId, IntoElement, RenderOnce, SharedString,
    StyleRefinement, Styled, Window,
};

#[derive(IntoElement)]
pub struct Item {
    id: ElementId,
    title: SharedString,
    description: Option<SharedString>,
    leading_icon: Option<Lucide>,
    leading: Option<AnyElement>,
    trailing: Option<AnyElement>,
    size: ControlSize,
    selected: bool,
    disabled: bool,
    style: StyleRefinement,
    on_click: Option<Arc<dyn Fn(&mut Window, &mut App) + 'static>>,
}

impl Item {
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            description: None,
            leading_icon: None,
            leading: None,
            trailing: None,
            size: ControlSize::default(),
            selected: false,
            disabled: false,
            style: StyleRefinement::default(),
            on_click: None,
        }
    }

    pub fn description(mut self, desc: impl Into<SharedString>) -> Self {
        self.description = Some(desc.into());
        self
    }

    pub fn icon(mut self, icon: Lucide) -> Self {
        self.leading_icon = Some(icon);
        self
    }

    pub fn leading(mut self, leading: impl IntoElement) -> Self {
        self.leading = Some(leading.into_any_element());
        self
    }

    pub fn trailing(mut self, trailing: impl IntoElement) -> Self {
        self.trailing = Some(trailing.into_any_element());
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_click(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Arc::new(handler));
        self
    }
}

impl Sizable for Item {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
}

impl Selectable for Item {
    fn with_selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }
}

impl Disableable for Item {
    fn with_disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl Styled for Item {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Item {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let click_fn = self.on_click;
        let (pad, box_px, icon_px) = match self.size {
            ControlSize::Xs => (px(6.0), px(24.0), px(12.0)),
            ControlSize::Sm => (px(8.0), px(28.0), px(14.0)),
            ControlSize::Md => (px(12.0), px(32.0), px(16.0)),
            ControlSize::Lg => (px(16.0), px(36.0), px(18.0)),
        };

        let leading_el = if let Some(el) = self.leading {
            Some(div().flex_shrink_0().child(el).into_any_element())
        } else if let Some(ic) = self.leading_icon {
            Some(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(box_px)
                    .rounded(theme.radius_md())
                    .bg(theme.muted)
                    .child(Icon::new(ic).size(icon_px).color(theme.muted_foreground))
                    .into_any_element(),
            )
        } else {
            None
        };

        let root = div()
            .id(self.id)
            .flex()
            .items_center()
            .justify_between()
            .w_full()
            .min_w_0()
            .p(pad)
            .rounded(theme.radius_lg())
            .border_1()
            .border_color(if self.selected {
                theme.ring
            } else {
                theme.border
            })
            .bg(if self.selected {
                theme.accent
            } else {
                theme.card
            })
            .gap_3()
            .disabled_style(self.disabled)
            .when(!self.disabled && click_fn.is_some(), |d| {
                d.hover(|s| s.bg(theme.accent))
            })
            .when(self.disabled, |d| d.cursor_not_allowed())
            .when(!self.disabled, |d| {
                d.when_some(click_fn, |this, cb| {
                    this.on_click(move |_ev, win, app| cb(win, app))
                })
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_3()
                    .children(leading_el)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme.foreground)
                                    .child(self.title),
                            )
                            .children(self.description.map(|desc| {
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .truncate()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(desc)
                            })),
                    ),
            )
            .when_some(self.trailing, |d, t| d.child(div().flex_shrink_0().child(t)));

        refine_style(root, &self.style)
    }
}
