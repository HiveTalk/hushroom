use std::sync::Arc;

use anthos_core::{
    refine_style, ActiveTheme, ControlSize, Disableable, Sizable, StyledExt as _,
};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::slot_id;
use anthos_text::{Input, InputState};
use gpui::{
    div, prelude::*, px, App, CursorStyle, ElementId, Entity, IntoElement, MouseButton,
    RenderOnce, Role, SharedString, StyleRefinement, Styled, Window,
};

/// Single-line search bar with leading search icon, optional working `X` clear button,
/// and opt-in keyboard shortcut badge (`None` by default).
#[derive(IntoElement)]
pub struct SearchInput {
    id: ElementId,
    style: StyleRefinement,
    state: Option<Entity<InputState>>,
    value: Option<SharedString>,
    placeholder: SharedString,
    shortcut: Option<SharedString>,
    size: ControlSize,
    clearable: bool,
    disabled: bool,
    on_change: Option<Arc<dyn Fn(String, &mut Window, &mut App) + 'static>>,
    on_submit: Option<Arc<dyn Fn(String, &mut Window, &mut App) + 'static>>,
    on_clear: Option<Arc<dyn Fn(&mut Window, &mut App) + 'static>>,
}

impl SearchInput {
    /// Creates a new search input anchored to `id` with no forced shortcut badge.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            state: None,
            value: None,
            placeholder: SharedString::from("Search..."),
            shortcut: None,
            size: ControlSize::Md,
            clearable: true,
            disabled: false,
            on_change: None,
            on_submit: None,
            on_clear: None,
        }
    }

    /// Returns the currently configured opt-in shortcut badge (`None` by default).
    pub fn configured_shortcut(&self) -> Option<&SharedString> {
        self.shortcut.as_ref()
    }

    /// Binds an external [`InputState`] entity.
    pub fn state(mut self, state: &Entity<InputState>) -> Self {
        self.state = Some(state.clone());
        self
    }

    /// Sets the displayed value when controlled externally.
    pub fn value(mut self, value: impl Into<SharedString>) -> Self {
        self.value = Some(value.into());
        self
    }

    /// Sets placeholder copy shown when empty.
    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    /// Displays an optional desktop shortcut keycap (e.g. `"⌘K"`). Hidden unless explicitly set.
    pub fn shortcut(mut self, shortcut: impl Into<SharedString>) -> Self {
        self.shortcut = Some(shortcut.into());
        self
    }

    /// Enables or disables the inline `X` clear button when non-empty (default `true`).
    pub fn clearable(mut self, clearable: bool) -> Self {
        self.clearable = clearable;
        self
    }

    /// Disables editing and clearing.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Fires whenever text changes (including when cleared via the `X` button).
    pub fn on_change(
        mut self,
        handler: impl Fn(String, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Arc::new(handler));
        self
    }

    /// Fires when the user presses Enter.
    pub fn on_submit(
        mut self,
        handler: impl Fn(String, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_submit = Some(Arc::new(handler));
        self
    }

    /// Optional callback fired after the clear `X` button resets the query.
    pub fn on_clear(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_clear = Some(Arc::new(handler));
        self
    }
}

impl Styled for SearchInput {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Sizable for SearchInput {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
}

impl Disableable for SearchInput {
    fn with_disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl RenderOnce for SearchInput {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let seed_val = self.value.clone().unwrap_or_default();
        let state_entity = self.state.unwrap_or_else(|| {
            window.use_keyed_state(slot_id(&self.id, "state"), cx, |_, cx| {
                let mut s = InputState::new(cx);
                s.content = seed_val;
                s
            })
        });

        let current_text = self
            .value
            .clone()
            .unwrap_or_else(|| state_entity.read(cx).content.clone());
        let has_text = !current_text.is_empty();
        let is_focused = state_entity.read(cx).focus_handle.is_focused(window);

        let (h_px, pad_x, icon_px, clear_px) = match self.size {
            ControlSize::Xs => (px(26.0), px(8.0), px(12.5), px(18.0)),
            ControlSize::Sm => (px(32.0), px(10.0), px(14.0), px(20.0)),
            ControlSize::Md => (px(36.0), px(10.0), px(15.0), px(22.0)),
            ControlSize::Lg => (px(40.0), px(12.0), px(16.0), px(24.0)),
        };

        let clear_id = slot_id(&self.id, "clear");
        let input_id = slot_id(&self.id, "input");

        let mut inner_input = Input::new(input_id)
            .state(&state_entity)
            .with_control_size(self.size)
            .chromeless(true)
            .clearable(false)
            .placeholder(self.placeholder)
            .disabled(self.disabled);

        if let Some(val) = self.value {
            inner_input = inner_input.value(val);
        }
        if let Some(ref on_ch) = self.on_change {
            let cb = on_ch.clone();
            inner_input = inner_input.on_change(move |v, win, cx| cb(v, win, cx));
        }
        if let Some(ref on_sub) = self.on_submit {
            let cb = on_sub.clone();
            inner_input = inner_input.on_submit(move |v, win, cx| cb(v, win, cx));
        }

        let clear_state = state_entity.clone();
        let on_change_clear = self.on_change;
        let on_clear_cb = self.on_clear;
        let focus_on_click = state_entity;
        let disabled = self.disabled;

        let root = div()
            .id(self.id)
            .role(Role::TextInput)
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .h(h_px)
            .px(pad_x)
            .gap_2()
            .rounded(theme.radius_md())
            .border_1()
            .border_color(if is_focused {
                theme.ring
            } else {
                theme.input_border()
            })
            .bg(theme.input_surface())
            .elevation_xs()
            .focus_ring(&theme, is_focused)
            .disabled_style(disabled)
            .flex()
            .items_center()
            .when(!disabled, |d| {
                d.cursor(CursorStyle::IBeam)
                    .when(!is_focused, |s| s.hover(|h| h.border_color(theme.muted_foreground)))
                    .on_mouse_down(MouseButton::Left, move |_, win, cx| {
                        win.prevent_default();
                        cx.stop_propagation();
                        focus_on_click.update(cx, |s, cx| win.focus(&s.focus_handle, cx));
                    })
            })
            .when(disabled, |d| d.cursor(CursorStyle::OperationNotAllowed))
            .child(
                div().flex_shrink_0().child(
                    Icon::new(Lucide::Search)
                        .size(icon_px)
                        .color(theme.muted_foreground),
                ),
            )
            .child(div().flex_1().min_w_0().child(inner_input))
            .when(self.clearable && has_text && !disabled, |d| {
                d.child(
                    div()
                        .id(clear_id)
                        .size(clear_px)
                        .flex_shrink_0()
                        .rounded(theme.radius_full())
                        .flex()
                        .items_center()
                        .justify_center()
                        .hover(|s| s.bg(theme.accent))
                        .on_mouse_down(MouseButton::Left, |_, win, cx| {
                            win.prevent_default();
                            cx.stop_propagation();
                        })
                        .on_click(move |_, win, app| {
                            app.stop_propagation();
                            clear_state.update(app, |s, cx| {
                                s.set_content("", cx);
                                win.focus(&s.focus_handle, cx);
                                cx.notify();
                            });
                            if let Some(ref cb) = on_change_clear {
                                cb(String::new(), win, app);
                            }
                            if let Some(ref cb) = on_clear_cb {
                                cb(win, app);
                            }
                        })
                        .child(
                            Icon::new(Lucide::X)
                                .size(px(12.0))
                                .color(theme.muted_foreground),
                        ),
                )
            })
            .when_some(self.shortcut.filter(|_| !has_text), |d, sc| {
                d.child(crate::kbd::Kbd::xs(sc))
            });

        refine_style(root, &self.style)
    }
}
