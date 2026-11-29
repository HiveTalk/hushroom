//! Stateful [`SidebarMenuButton`] supporting icon-collapsed tooltips, badges,
//! trailing actions, and collapsible tree chevrons.

use anthos_core::{is_focus_visible, refine_style, ActiveTheme, StyledExt as _};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{slot_id, ControlSize, Disableable, Selectable, Side, Sizable};
use gpui::{
    div, prelude::*, px, AnyElement, App, ClickEvent, CursorStyle, ElementId, FontWeight,
    IntoElement, RenderOnce, Role, SharedString, StyleRefinement, Styled, Window,
};

use crate::tooltip::Tooltip;

/// Visual variant for [`SidebarMenuButton`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SidebarMenuButtonVariant {
    #[default]
    Default,
    Outline,
}

/// A button row inside the sidebar menu (`28px` dense desktop cadence; `32px` icon button with
/// hover tooltip when `icon_collapsed` is true).
#[derive(IntoElement)]
pub struct SidebarMenuButton {
    id: ElementId,
    style: StyleRefinement,
    label: SharedString,
    icon: Option<Lucide>,
    active: bool,
    disabled: bool,
    icon_collapsed: bool,
    variant: SidebarMenuButtonVariant,
    size: ControlSize,
    badge: Option<SharedString>,
    tooltip: Option<SharedString>,
    trailing_chevron: Option<bool>,
    action: Option<AnyElement>,
    on_click: Option<Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>>,
}

impl SidebarMenuButton {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            label: label.into(),
            icon: None,
            active: false,
            disabled: false,
            icon_collapsed: false,
            variant: SidebarMenuButtonVariant::Default,
            size: ControlSize::Sm,
            badge: None,
            tooltip: None,
            trailing_chevron: None,
            action: None,
            on_click: None,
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

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn icon_collapsed(mut self, collapsed: bool) -> Self {
        self.icon_collapsed = collapsed;
        self
    }

    pub fn variant(mut self, variant: SidebarMenuButtonVariant) -> Self {
        self.variant = variant;
        self
    }

    pub fn badge(mut self, badge: impl Into<SharedString>) -> Self {
        self.badge = Some(badge.into());
        self
    }

    pub fn tooltip(mut self, tip: impl Into<SharedString>) -> Self {
        self.tooltip = Some(tip.into());
        self
    }

    /// Shows a trailing collapsible chevron (`Some(true)` = down, `Some(false)` = right).
    pub fn trailing_chevron(mut self, open: Option<bool>) -> Self {
        self.trailing_chevron = open;
        self
    }

    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.action = Some(action.into_any_element());
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

impl Styled for SidebarMenuButton {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Sizable for SidebarMenuButton {
    fn with_control_size(self, size: ControlSize) -> Self {
        Self { size, ..self }
    }
}

impl Selectable for SidebarMenuButton {
    fn with_selected(self, selected: bool) -> Self {
        self.active(selected)
    }
}

impl Disableable for SidebarMenuButton {
    fn with_disabled(self, disabled: bool) -> Self {
        self.disabled(disabled)
    }
}

impl RenderOnce for SidebarMenuButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let focus = window
            .use_keyed_state(slot_id(&self.id, "focus"), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        let is_focused = !self.disabled && is_focus_visible(&focus, window);

        let (h_px, text_px, icon_px) = match self.size {
            ControlSize::Xs => (px(24.0), px(11.5), px(13.0)),
            ControlSize::Sm => (px(28.0), px(12.0), px(14.0)),
            ControlSize::Md => (px(32.0), px(13.0), px(15.0)),
            ControlSize::Lg => (px(36.0), px(14.0), px(16.0)),
        };

        let tip_text = self.tooltip.clone().unwrap_or_else(|| self.label.clone());
        let tip_id = slot_id(&self.id, "tip");

        let mut row = div()
            .id(self.id)
            .role(Role::Button)
            .aria_label(self.label.clone())
            .aria_selected(self.active)
            .flex()
            .items_center()
            .rounded(theme.radius_sm())
            .text_size(text_px)
            .focus_ring(&theme, is_focused)
            .disabled_style(self.disabled);

        if self.icon_collapsed {
            row = row.size(px(32.0)).mx_auto().justify_center();
        } else {
            row = row
                .w_full()
                .min_w_0()
                .justify_between()
                .gap_2()
                .h(h_px)
                .px_2();
        }

        if self.variant == SidebarMenuButtonVariant::Outline {
            row = row.border_1().border_color(theme.sidebar_border).bg(theme.background);
        }

        if self.active {
            row = row
                .bg(theme.sidebar_accent)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.sidebar_accent_foreground);
        } else {
            row = row.text_color(theme.sidebar_foreground.opacity(0.84));
            if !self.disabled {
                row = row.hover(|s| {
                    s.bg(theme.sidebar_accent.opacity(0.65))
                        .text_color(theme.sidebar_accent_foreground)
                });
            }
        }

        if self.disabled {
            row = row.cursor(CursorStyle::OperationNotAllowed);
        } else {
            row = row.track_focus(&focus);
            if let Some(handler) = self.on_click {
                row = row.on_click(move |e, window, cx| handler(e, window, cx));
            }
        }

        let icon_color = if self.active {
            theme.sidebar_accent_foreground
        } else {
            theme.muted_foreground
        };

        if self.icon_collapsed {
            let ic = self.icon.unwrap_or(Lucide::Circle);
            row = row.child(Icon::new(ic).size(px(15.0)).color(icon_color));
            let styled = refine_style(row, &self.style);
            return Tooltip::new(tip_id, tip_text)
                .side(Side::Right)
                .trigger(styled)
                .into_any_element();
        }

        let mut left = div().flex_1().min_w_0().flex().items_center().gap_2();
        if let Some(icon) = self.icon {
            left = left.child(Icon::new(icon).size(icon_px).color(icon_color));
        }
        left = left.child(div().flex_1().min_w_0().truncate().child(self.label));
        row = row.child(left);

        if let Some(badge) = self.badge {
            row = row.child(
                div()
                    .flex_shrink_0()
                    .px_1p5()
                    .py_0p5()
                    .rounded(theme.radius_xs())
                    .bg(theme.secondary)
                    .font_family(theme.font_mono.clone())
                    .text_xs()
                    .text_color(theme.secondary_foreground)
                    .child(badge),
            );
        }
        if let Some(act) = self.action {
            row = row.child(act);
        }
        if let Some(is_open) = self.trailing_chevron {
            let chev = if is_open {
                Lucide::ChevronDown
            } else {
                Lucide::ChevronRight
            };
            row = row.child(Icon::new(chev).size(px(12.0)).color(theme.muted_foreground));
        }

        refine_style(row, &self.style).into_any_element()
    }
}
