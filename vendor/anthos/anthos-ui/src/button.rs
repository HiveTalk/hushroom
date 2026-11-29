//! Button matching `shadcn/ui` v4 (`registry/new-york-v4/ui/button.tsx`).
//!
//! Upstream class spec:
//! - Base: `inline-flex shrink-0 items-center justify-center gap-2 rounded-md text-sm font-medium focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50 disabled:pointer-events-none disabled:opacity-50`
//! - Default: `bg-primary text-primary-foreground hover:bg-primary/90`
//! - Destructive: `bg-destructive text-white hover:bg-destructive/90 dark:bg-destructive/60`
//! - Outline: `border bg-background shadow-xs hover:bg-accent hover:text-accent-foreground dark:border-input dark:bg-input/30 dark:hover:bg-input/50`
//! - Secondary: `bg-secondary text-secondary-foreground hover:bg-secondary/80`
//! - Ghost: `hover:bg-accent hover:text-accent-foreground dark:hover:bg-accent/50`
//! - Link: `text-primary underline-offset-4 hover:underline`

use std::sync::Arc;

use anthos_base::resolve_viewport;
use anthos_core::{
    is_focus_visible, shadow_xs, ActiveTheme, InteractionState, Space, StyledExt, WidgetStatus,
};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{slot_id, ControlSize, Disableable, Selectable, Sizable};
use gpui::{
    div, prelude::*, px, App, ClickEvent, ElementId, FocusHandle, IntoElement, KeyDownEvent,
    RenderOnce, Role, SharedString, StyleRefinement, Styled, Window,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ButtonVariant {
    #[default]
    Default,
    Secondary,
    Outline,
    Ghost,
    Destructive,
    Link,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ButtonSize {
    #[default]
    Default,
    Xs,
    Sm,
    Lg,
    Icon,
}

#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    label: SharedString,
    variant: ButtonVariant,
    size: ButtonSize,
    icon: Option<Lucide>,
    trailing_icon: Option<Lucide>,
    full_width: bool,
    disabled: bool,
    selected: bool,
    focus_handle: Option<FocusHandle>,
    style: StyleRefinement,
    on_click: Option<Arc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>>,
}

impl Button {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            variant: ButtonVariant::Default,
            size: ButtonSize::Default,
            icon: None,
            trailing_icon: None,
            full_width: false,
            disabled: false,
            selected: false,
            focus_handle: None,
            style: StyleRefinement::default(),
            on_click: None,
        }
    }

    pub fn full_width(mut self, full_width: bool) -> Self {
        self.full_width = full_width;
        self
    }

    pub fn variant(mut self, variant: ButtonVariant) -> Self {
        self.variant = variant;
        self
    }

    pub fn size(mut self, size: ButtonSize) -> Self {
        self.size = size;
        self
    }

    pub fn icon(mut self, icon: Lucide) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn trailing_icon(mut self, icon: Lucide) -> Self {
        self.trailing_icon = Some(icon);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Marks the button as toggled/active when used in toolbars or toggle bars.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Normalizes button styling for compact toolbar placement.
    pub fn prepare_for_toolbar(mut self) -> Self {
        if self.size == ButtonSize::Default {
            self.size = ButtonSize::Sm;
        }
        self
    }

    pub(crate) fn demote_default_to_outline(mut self) -> Self {
        if self.variant == ButtonVariant::Default {
            self.variant = ButtonVariant::Outline;
        }
        self
    }

    pub fn track_focus(mut self, handle: &FocusHandle) -> Self {
        self.focus_handle = Some(handle.clone());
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

impl Styled for Button {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Disableable for Button {
    fn with_disabled(self, disabled: bool) -> Self {
        self.disabled(disabled)
    }
}

impl Selectable for Button {
    fn with_selected(self, selected: bool) -> Self {
        self.selected(selected)
    }
}

impl Sizable for Button {
    fn with_control_size(self, size: ControlSize) -> Self {
        match size {
            ControlSize::Xs => self.size(ButtonSize::Xs),
            ControlSize::Sm => self.size(ButtonSize::Sm),
            ControlSize::Md => self.size(ButtonSize::Default),
            ControlSize::Lg => self.size(ButtonSize::Lg),
        }
    }
}

impl RenderOnce for Button {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let focus = self.focus_handle.unwrap_or_else(|| {
            window
                .use_keyed_state(slot_id(&self.id, "focus"), cx, |_, cx| cx.focus_handle())
                .read(cx)
                .clone()
        });
        let is_focused = is_focus_visible(&focus, window);

        let status = WidgetStatus::idle()
            .with_interaction(if self.disabled {
                InteractionState::Disabled
            } else {
                InteractionState::Idle
            })
            .selected(self.selected)
            .focused(is_focused);

        let transparent = gpui::transparent_black();
        let (bg, hover_bg, fg, hover_fg, border_color, has_shadow_xs) = match self.variant {
            ButtonVariant::Default => (
                theme.primary,
                theme.primary.opacity(0.90),
                theme.primary_foreground,
                theme.primary_foreground,
                transparent,
                false,
            ),
            ButtonVariant::Secondary => (
                theme.secondary,
                theme.secondary.opacity(0.80),
                theme.secondary_foreground,
                theme.secondary_foreground,
                transparent,
                false,
            ),
            ButtonVariant::Outline => (
                theme.input_surface(),
                theme.input_surface_hover(),
                theme.foreground,
                theme.accent_foreground,
                theme.effective_border(),
                true,
            ),
            ButtonVariant::Ghost => (
                transparent,
                theme.ghost_hover(),
                theme.foreground,
                theme.accent_foreground,
                transparent,
                false,
            ),
            ButtonVariant::Destructive => {
                let surface = theme.destructive_surface();
                (
                    surface,
                    surface.opacity(0.90),
                    theme.destructive_foreground,
                    theme.destructive_foreground,
                    transparent,
                    false,
                )
            }
            ButtonVariant::Link => (
                transparent,
                transparent,
                theme.primary,
                theme.primary.opacity(0.85),
                transparent,
                false,
            ),
        };

        let density = resolve_viewport(window, cx).touch_density;
        let (px_val, text_size, h, icon_size) = match self.size {
            ButtonSize::Xs => (theme.space(Space::Sm), px(12.0), px(density.control_height_px(ControlSize::Xs)), px(12.0)),
            ButtonSize::Sm => (theme.space(Space::Md), px(13.0), px(density.control_height_px(ControlSize::Sm)), px(14.0)),
            ButtonSize::Default => (theme.space(Space::Lg), px(14.0), px(density.control_height_px(ControlSize::Md)), px(16.0)),
            ButtonSize::Lg => (theme.space(Space::Xl), px(15.0), px(density.control_height_px(ControlSize::Lg)), px(16.0)),
            ButtonSize::Icon => (px(0.0), px(14.0), px(density.button_icon_height_px()), px(16.0)),
        };

        let content_gap = match self.size {
            ButtonSize::Xs | ButtonSize::Sm => theme.space(Space::Xs),
            _ => theme.space(Space::Sm),
        };
        let mut el = div()
            .id(self.id)
            .role(if self.variant == ButtonVariant::Link {
                Role::Link
            } else {
                Role::Button
            })
            .aria_selected(status.selected)
            .flex()
            .when(!self.full_width, |d| d.flex_shrink_0())
            .when(self.full_width, |d| d.w_full().min_w_0())
            .max_w_full()
            .overflow_hidden()
            .whitespace_nowrap()
            .items_center()
            .justify_center()
            .gap(content_gap)
            .h(h)
            .when(self.size == ButtonSize::Icon, |d| d.w(h))
            .when(self.size != ButtonSize::Icon, |d| d.px(px_val))
            .rounded(theme.control_radius(theme.radius_md()))
            .when(status.selected && matches!(self.variant, ButtonVariant::Outline | ButtonVariant::Ghost), |d| {
                d.bg(theme.accent)
            })
            .when(!(status.selected && matches!(self.variant, ButtonVariant::Outline | ButtonVariant::Ghost)), |d| {
                d.bg(bg)
            })
            .border_1()
            .border_color(border_color)
            .text_size(text_size)
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(fg)
            .when(has_shadow_xs && theme.profile.shadow_strength() > 0.0, |d| {
                d.shadow(shadow_xs())
            })
            .disabled_style(status.is_disabled());

        if self.variant == ButtonVariant::Destructive {
            el = el.destructive_focus_ring(&theme, status.focused);
        } else {
            el = el.focus_ring(&theme, status.focused);
        }

        if status.is_disabled() {
            el = el.cursor_not_allowed();
        } else {
            let on_click = self.on_click.clone();
            let on_key = self.on_click;
            el = el
                .track_focus(&focus)
                .when(self.variant == ButtonVariant::Link, |d| d.cursor_pointer())
                .hover(move |s| {
                    let s = s.bg(hover_bg).text_color(hover_fg);
                    if self.variant == ButtonVariant::Link {
                        s.underline()
                    } else {
                        s
                    }
                })
                .active(|s| s.opacity(0.92))
                .when_some(on_click, |d, handler| d.on_click(move |ev, w, cx| handler(ev, w, cx)))
                .when_some(on_key, |d, handler| {
                    d.on_key_down(move |ev: &KeyDownEvent, w, cx| {
                        let k = ev.keystroke.key.as_str();
                        if k == "enter" || k == "space" {
                            cx.stop_propagation();
                            handler(&ClickEvent::default(), w, cx);
                        }
                    })
                });
        }

        let mut out = el
            .when_some(self.icon, |d, ic| {
                d.child(div().flex_shrink_0().child(Icon::new(ic).size(icon_size).color(fg)))
            })
            .when(!self.label.is_empty(), |d| {
                d.child(div().min_w_0().truncate().child(self.label))
            })
            .when_some(self.trailing_icon, |d, ic| {
                d.child(div().flex_shrink_0().child(Icon::new(ic).size(icon_size).color(fg)))
            });
        out.style().refine(&self.style);
        out.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn button_supports_styled_disableable_and_sizable_traits() {
        let mut btn = Button::new("save", "Save")
            .with_control_size(ControlSize::Lg)
            .with_disabled(true)
            .mt_2();
        assert_eq!(btn.size, ButtonSize::Lg);
        assert!(btn.disabled);
        assert!(btn.style().margin.top.is_some());
    }
}
