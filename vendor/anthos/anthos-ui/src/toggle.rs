//! Two-state Toggle button matching `shadcn/ui` v4 (`registry/new-york-v4/ui/toggle.tsx`).
//!
//! Upstream class spec:
//! `inline-flex items-center justify-center gap-2 rounded-md text-sm font-medium hover:bg-muted hover:text-muted-foreground disabled:pointer-events-none disabled:opacity-50 data-[state=on]:bg-accent data-[state=on]:text-accent-foreground focus-visible:border-ring focus-visible:ring-ring/50 focus-visible:ring-[3px]`

use std::sync::Arc;

use anthos_core::{is_focus_visible, motion, refine_style, ActiveTheme, StyledExt};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{
    slot_id, ControlSize, Controllable, Disableable, Selectable, Sizable, TransitionExt,
};
use gpui::{
    div, prelude::*, px, App, ClickEvent, ElementId, FocusHandle, IntoElement, KeyDownEvent,
    RenderOnce, Role, SharedString, StyleRefinement, Styled, Window,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ToggleVariant {
    #[default]
    Default,
    Outline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ToggleSize {
    Sm,
    #[default]
    Default,
    Lg,
}

#[derive(IntoElement)]
pub struct Toggle {
    id: ElementId,
    style: StyleRefinement,
    pressed: Option<bool>,
    default_pressed: bool,
    disabled: bool,
    variant: ToggleVariant,
    size: ToggleSize,
    label: Option<SharedString>,
    icon: Option<Lucide>,
    fill_icon_when_pressed: bool,
    focus_handle: Option<FocusHandle>,
    on_click: Option<Arc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>>,
    on_pressed_change: Option<Arc<dyn Fn(bool, &mut Window, &mut App) + 'static>>,
}

impl Toggle {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            pressed: None,
            default_pressed: false,
            disabled: false,
            variant: ToggleVariant::Default,
            size: ToggleSize::Default,
            label: None,
            icon: None,
            fill_icon_when_pressed: false,
            focus_handle: None,
            on_click: None,
            on_pressed_change: None,
        }
    }

    pub fn pressed(mut self, pressed: bool) -> Self {
        self.pressed = Some(pressed);
        self
    }

    pub fn default_pressed(mut self, default_pressed: bool) -> Self {
        self.default_pressed = default_pressed;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn variant(mut self, variant: ToggleVariant) -> Self {
        self.variant = variant;
        self
    }

    pub fn size(mut self, size: ToggleSize) -> Self {
        self.size = size;
        self
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn icon(mut self, icon: Lucide) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Fill the Lucide icon interior when pressed (matches `group-aria-pressed/toggle:fill-foreground`).
    pub fn fill_icon_when_pressed(mut self, fill: bool) -> Self {
        self.fill_icon_when_pressed = fill;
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

    pub fn on_pressed_change(
        mut self,
        handler: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_pressed_change = Some(Arc::new(handler));
        self
    }

    /// Unified alias for [`Toggle::on_pressed_change`].
    pub fn on_change(self, handler: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_pressed_change(handler)
    }
}

impl Styled for Toggle {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Sizable for Toggle {
    fn with_control_size(self, size: ControlSize) -> Self {
        match size {
            ControlSize::Xs | ControlSize::Sm => self.size(ToggleSize::Sm),
            ControlSize::Md => self.size(ToggleSize::Default),
            ControlSize::Lg => self.size(ToggleSize::Lg),
        }
    }
}

impl Disableable for Toggle {
    fn with_disabled(self, disabled: bool) -> Self {
        self.disabled(disabled)
    }
}

impl Selectable for Toggle {
    fn with_selected(self, selected: bool) -> Self {
        self.pressed(selected)
    }
}

impl RenderOnce for Toggle {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let state = Controllable::new(
            self.id.clone(),
            self.pressed,
            self.default_pressed,
            window,
            cx,
        );
        let is_pressed = state.get();
        let emit = state.emitter(self.on_pressed_change);

        let focus = self.focus_handle.unwrap_or_else(|| {
            window
                .use_keyed_state(slot_id(&self.id, "focus"), cx, |_, cx| cx.focus_handle())
                .read(cx)
                .clone()
        });
        let is_focused = is_focus_visible(&focus, window);

        let (height, padding, font_size) = match self.size {
            ToggleSize::Sm => (px(32.0), px(8.0), gpui::rems(0.8125)),
            ToggleSize::Default => (px(36.0), px(12.0), gpui::rems(0.875)),
            ToggleSize::Lg => (px(40.0), px(16.0), gpui::rems(1.0)),
        };

        let transparent = gpui::transparent_black();
        let (bg, fg, border, has_shadow) = if is_pressed {
            (
                theme.accent,
                theme.accent_foreground,
                if self.variant == ToggleVariant::Outline {
                    theme.input
                } else {
                    transparent
                },
                self.variant == ToggleVariant::Outline,
            )
        } else {
            match self.variant {
                ToggleVariant::Default => (transparent, theme.foreground, transparent, false),
                ToggleVariant::Outline => (transparent, theme.foreground, theme.input, true),
            }
        };

        let is_icon_only = self.label.is_none() && self.icon.is_some();
        let next_pressed = !is_pressed;
        let toggle_anim_id = slot_id(&self.id, "color_anim");

        let caller_sized = self.style.size.width.is_some() || self.style.flex_grow.is_some();
        let mut el = div()
            .id(self.id)
            .role(Role::Button)
            .aria_selected(is_pressed)
            .flex()
            .flex_shrink_0()
            .max_w_full()
            .overflow_hidden()
            .whitespace_nowrap()
            .items_center()
            .justify_center()
            .gap_2()
            .h(height)
            .when(is_icon_only, |this| this.w(height))
            .when(!is_icon_only, |this| this.px(padding))
            .rounded(theme.radius_md())
            .border_1()
            .text_size(font_size)
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(fg)
            .when(has_shadow, |d| d.elevation_xs())
            .focus_ring(&theme, is_focused)
            .disabled_style(self.disabled);

        if self.disabled {
            el = el.cursor_not_allowed();
        } else {
            let click_fn = self.on_click.clone();
            let emit_click = emit.clone();
            let key_click = self.on_click;
            el = el
                .track_focus(&focus)
                .hover(|s| {
                    if is_pressed {
                        s.bg(theme.accent).text_color(theme.accent_foreground)
                    } else {
                        s.bg(theme.muted).text_color(theme.muted_foreground)
                    }
                })
                .on_click(move |ev, win, app| {
                    emit_click(next_pressed, win, app);
                    if let Some(ref click) = click_fn {
                        click(ev, win, app);
                    }
                })
                .on_key_down(move |ev: &KeyDownEvent, win, app| {
                    let k = ev.keystroke.key.as_str();
                    if k == "space" || k == "enter" {
                        app.stop_propagation();
                        emit(next_pressed, win, app);
                        if let Some(ref click) = key_click {
                            click(&ClickEvent::default(), win, app);
                        }
                    }
                });
        }

        let fill_active = self.fill_icon_when_pressed && is_pressed;
        let icon_sz = match self.size {
            ToggleSize::Sm => px(14.0),
            ToggleSize::Default | ToggleSize::Lg => px(16.0),
        };
        let built = el
            .children(
                self.icon.map(|icon| {
                    div()
                        .flex_shrink_0()
                        .child(Icon::new(icon).size(icon_sz).color(fg).filled(fill_active))
                }),
            )
            .children(self.label.map(|label| div().min_w_0().truncate().child(label)));

        let styled = refine_style(built, &self.style).with_transition(
            toggle_anim_id,
            (bg, border),
            motion::fast(),
            |d, (b, bd)| d.bg(b).border_color(bd),
        );
        if caller_sized {
            styled.into_any_element()
        } else {
            div()
                .flex()
                .items_center()
                .flex_shrink_0()
                .max_w_full()
                .child(styled)
                .into_any_element()
        }
    }
}
