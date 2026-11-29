//! Accessible interactive container primitive (`Pressable`) unifying [`WidgetStatus`],
//! [`StateStyle`], `:focus-visible` focus rings, keyboard `Enter`/`Space` activation, and
//! AccessKit [`Role`] semantics without web pointer-hand cursors.

use std::sync::Arc;

use anthos_base::StateStyle;
use anthos_core::{
    is_focus_visible, refine_style, ActiveTheme, Disableable, InteractionState, Selectable,
    StyledExt, WidgetStatus,
};
use anthos_primitives::slot_id;
use gpui::{
    div, prelude::*, AnyElement, App, ClickEvent, ElementId, FocusHandle, IntoElement,
    KeyDownEvent, ParentElement, RenderOnce, Role, SharedString, StyleRefinement, Styled, Window,
};

/// Accessible pressable container supporting hover/active/selected/disabled [`StateStyle`],
/// keyboard `Enter`/`Space` activation, and `:focus-visible` rings.
#[derive(IntoElement)]
pub struct Pressable {
    id: ElementId,
    style: StyleRefinement,
    role: Role,
    aria_label: Option<SharedString>,
    disabled: bool,
    selected: bool,
    open: bool,
    error: bool,
    focus_handle: Option<FocusHandle>,
    state_style: Option<StateStyle>,
    children: Vec<AnyElement>,
    on_click: Option<Arc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>>,
}

impl Pressable {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            role: Role::Button,
            aria_label: None,
            disabled: false,
            selected: false,
            open: false,
            error: false,
            focus_handle: None,
            state_style: None,
            children: Vec::new(),
            on_click: None,
        }
    }

    pub fn role(mut self, role: Role) -> Self {
        self.role = role;
        self
    }

    pub fn aria_label(mut self, label: impl Into<SharedString>) -> Self {
        self.aria_label = Some(label.into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    pub fn error(mut self, error: bool) -> Self {
        self.error = error;
        self
    }

    pub fn track_focus(mut self, handle: &FocusHandle) -> Self {
        self.focus_handle = Some(handle.clone());
        self
    }

    pub fn state_style(mut self, style: StateStyle) -> Self {
        self.state_style = Some(style);
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = impl IntoElement>) -> Self {
        self.children.extend(children.into_iter().map(|c| c.into_any_element()));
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

impl Styled for Pressable {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for Pressable {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl Disableable for Pressable {
    fn with_disabled(self, disabled: bool) -> Self {
        self.disabled(disabled)
    }
}

impl Selectable for Pressable {
    fn with_selected(self, selected: bool) -> Self {
        self.selected(selected)
    }
}

impl RenderOnce for Pressable {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let focus = self.focus_handle.unwrap_or_else(|| {
            window
                .use_keyed_state(slot_id(&self.id, "focus"), cx, |_, cx| cx.focus_handle())
                .read(cx)
                .clone()
        });
        let is_focused = !self.disabled && is_focus_visible(&focus, window);

        let status = WidgetStatus::idle()
            .with_interaction(if self.disabled {
                InteractionState::Disabled
            } else {
                InteractionState::Idle
            })
            .selected(self.selected)
            .open(self.open)
            .focused(is_focused)
            .error(self.error);

        let default_state_style = StateStyle::new()
            .selected(|s| s.bg(theme.accent).text_color(theme.accent_foreground))
            .open(|s| s.border_color(theme.ring))
            .disabled(|s| s.opacity(0.5));
        let state_style = self.state_style.unwrap_or(default_state_style);

        let mut el = div()
            .id(self.id)
            .role(self.role)
            .aria_selected(self.selected)
            .aria_expanded(self.open)
            .when_some(self.aria_label, |d, lbl| d.aria_label(lbl))
            .rounded(theme.control_radius(theme.radius_md()))
            .focus_ring(&theme, is_focused);

        el = state_style.apply_status(el, status);

        if self.disabled {
            el = el.cursor_not_allowed();
        } else {
            let on_click = self.on_click.clone();
            let on_key = self.on_click;
            el = el
                .track_focus(&focus)
                .hover(|s| s.bg(theme.ghost_hover()))
                .active(|s| s.opacity(0.92))
                .when_some(on_click, |d, handler| {
                    d.on_click(move |ev, win, app| handler(ev, win, app))
                })
                .when_some(on_key, |d, handler| {
                    d.on_key_down(move |ev: &KeyDownEvent, win, app| {
                        let k = ev.keystroke.key.as_str();
                        if k == "enter" || k == "space" {
                            app.stop_propagation();
                            handler(&ClickEvent::default(), win, app);
                        }
                    })
                });
        }

        refine_style(el.children(self.children), &self.style)
    }
}
