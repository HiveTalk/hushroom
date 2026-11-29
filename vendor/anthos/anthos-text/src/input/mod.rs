//! Rich keyboard and mouse text editing engine for Anthos.
//!
//! Features:
//! - OS IME composition with preedit underline and candidate bounds
//! - 530ms caret blinking with pause-on-typing and resume
//! - Visible caret at selection head during selections
//! - Window-level pointer capture for drag selection outside bounding box
//! - Word-granularity drag selection (double-click + drag) and line selection (triple-click)
//! - Single-line horizontal auto-scroll and multi-line wrapped text layout
//! - Tab / Shift+Tab keyboard focus traversal for form inputs
//! - Signature shadcn dual-layer focus halo ring and invalid error ring
//! - Native right-click context menu (Undo, Redo, Cut, Copy, Paste, Select All)
//! - Coalesced undo/redo stack, uniform [`ControlSize`] scaling, and optional clear button

mod actions;
mod editing;
mod element;
mod ime;
mod navigation;
mod paint;
mod render_state;
mod shaping;
mod state;
#[cfg(test)]
mod tests;

pub(crate) fn floor_char_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

pub(crate) use actions::{
    Backspace, Copy, Cut, Delete, DeleteWordLeft, DeleteWordRight, Down, End, Enter, Home, Left,
    Paste, Redo, Right, SelectAll, SelectDown, SelectEnd, SelectHome, SelectLeft, SelectRight,
    SelectUp, SelectWordLeft, SelectWordRight, Undo, Up, WordLeft, WordRight,
};
pub use actions::ensure_input_keybindings;
pub(crate) use state::SelectionGranularity;
pub use state::{BufferHighlighter, InputState};

use std::sync::Arc;

use anthos_core::{
    is_focus_visible, refine_style, ActiveTheme, ControlSize, Disableable, Sizable, StyledExt,
};
use anthos_icons::{Icon, Lucide};
use gpui::{
    div, prelude::*, px, App, CursorStyle, ElementId, Entity, InteractiveElement, IntoElement,
    MouseButton, RenderOnce, Role, SharedString, StyleRefinement, Styled, Window,
};

/// Declarative `shadcn/ui` v4 `Input` component.
#[derive(IntoElement)]
pub struct Input {
    id: ElementId,
    state: Option<Entity<InputState>>,
    value: Option<SharedString>,
    placeholder: SharedString,
    type_password: bool,
    disabled: bool,
    read_only: bool,
    error: bool,
    chromeless: bool,
    clearable: bool,
    size: ControlSize,
    max_length: Option<usize>,
    style: StyleRefinement,
    on_change: Option<Arc<dyn Fn(String, &mut Window, &mut App) + 'static>>,
    on_submit: Option<Arc<dyn Fn(String, &mut Window, &mut App) + 'static>>,
}

impl Input {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            state: None,
            value: None,
            placeholder: "".into(),
            type_password: false,
            disabled: false,
            read_only: false,
            error: false,
            chromeless: false,
            clearable: false,
            size: ControlSize::Md,
            max_length: None,
            style: StyleRefinement::default(),
            on_change: None,
            on_submit: None,
        }
    }

    pub fn state(mut self, state: &Entity<InputState>) -> Self {
        self.state = Some(state.clone());
        self
    }

    pub fn value(mut self, value: impl Into<SharedString>) -> Self {
        self.value = Some(value.into());
        self
    }

    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    pub fn error(mut self, error: bool) -> Self {
        self.error = error;
        self
    }

    pub fn chromeless(mut self, chromeless: bool) -> Self {
        self.chromeless = chromeless;
        self
    }

    /// Show a trailing clear (`X`) trigger whenever non-empty, editable, and enabled.
    pub fn clearable(mut self, clearable: bool) -> Self {
        self.clearable = clearable;
        self
    }

    pub fn password(mut self, password: bool) -> Self {
        self.type_password = password;
        self
    }

    pub fn max_length(mut self, max: usize) -> Self {
        self.max_length = Some(max);
        self
    }

    pub fn on_change(mut self, handler: impl Fn(String, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Arc::new(handler));
        self
    }

    pub fn on_submit(mut self, handler: impl Fn(String, &mut Window, &mut App) + 'static) -> Self {
        self.on_submit = Some(Arc::new(handler));
        self
    }
}

impl Styled for Input {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Sizable for Input {
    fn with_control_size(self, size: ControlSize) -> Self {
        Self { size, ..self }
    }
}

impl Disableable for Input {
    fn with_disabled(self, disabled: bool) -> Self {
        self.disabled(disabled)
    }
}

impl RenderOnce for Input {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let placeholder = self.placeholder.clone();
        let masked = self.type_password;
        let on_change = self.on_change.clone();
        let on_submit = self.on_submit.clone();
        let initial_val = self.value.clone().unwrap_or_default();
        let max_length = self.max_length;
        let input_id = self.id.clone();

        let chromeless = self.chromeless;
        let state_entity = self.state.unwrap_or_else(|| {
            window.use_keyed_state((self.id.clone(), "input_internal_state"), cx, |_, cx| {
                let mut s = InputState::new(cx);
                s.content = initial_val;
                s.placeholder = placeholder;
                s.masked = masked;
                s.chromeless = chromeless;
                s.max_length = max_length;
                s.on_change = on_change;
                s.on_submit = on_submit;
                s
            })
        });

        // Sync properties into state without wiping pre-configured `InputState::placeholder`
        state_entity.update(cx, |s, cx| {
            s.masked = self.type_password;
            s.disabled = self.disabled;
            s.read_only = self.read_only;
            s.chromeless = self.chromeless;
            if !self.placeholder.is_empty() {
                s.placeholder = self.placeholder.clone();
            }
            if self.max_length.is_some() {
                s.max_length = self.max_length;
            }
            if let Some(ref on_change) = self.on_change {
                s.on_change = Some(on_change.clone());
            }
            if let Some(ref on_submit) = self.on_submit {
                s.on_submit = Some(on_submit.clone());
            }
            if let Some(val) = self.value {
                let normalized: SharedString = if s.multiline {
                    val
                } else {
                    val.replace("\r\n", " ")
                        .replace('\n', " ")
                        .replace('\r', " ")
                        .into()
                };
                if s.marked_range.is_none() && s.content != normalized {
                    let was_empty = s.content.is_empty();
                    let was_focused = s.focus_handle.is_focused(window);
                    s.content = normalized;
                    if was_empty || !was_focused {
                        let len = s.content.len();
                        s.selected_range = len..len;
                    } else {
                        let start = floor_char_boundary(&s.content, s.selected_range.start);
                        let end = floor_char_boundary(&s.content, s.selected_range.end);
                        s.selected_range = start.min(end)..start.max(end);
                    }
                    cx.notify();
                }
            }
        });

        let (is_focused, is_empty, clear_cb) = {
            let s = state_entity.read(cx);
            (
                s.focus_handle.is_focused(window),
                s.content.is_empty(),
                s.on_change.clone(),
            )
        };
        let focus_ring_active = is_focused && !self.error && !self.chromeless;

        let border_color = if self.error {
            theme.destructive
        } else if is_focused {
            theme.ring
        } else {
            theme.input_border()
        };

        let bg_color = theme.input_surface();
        let pad_x = px(self.size.pad_x_px().min(12.0));
        let outer_h = px(self.size.height_px());
        let font_px = px(self.size.font_px());
        let show_clear = self.clearable && !self.disabled && !self.read_only && !is_empty;

        let base = div()
            .id(self.id)
            .role(Role::TextInput)
            .when(!self.placeholder.is_empty(), |d| {
                d.aria_placeholder(self.placeholder.clone())
            })
            .flex()
            .items_center()
            .gap_1p5()
            .w_full()
            .min_w(px(0.0))
            .when(!self.chromeless, |d| d.text_size(font_px))
            .cursor(if self.disabled {
                CursorStyle::OperationNotAllowed
            } else {
                CursorStyle::IBeam
            });

        let styled = if self.chromeless {
            base.min_h(px(22.0)).overflow_hidden()
        } else {
            base.h(outer_h)
                .px(pad_x)
                .overflow_hidden()
                .rounded(theme.radius_md())
                .border_1()
                .border_color(border_color)
                .bg(bg_color)
                .elevation_xs()
                .focus_ring(&theme, focus_ring_active)
                .invalid_ring(&theme, self.error)
        };

        let mut row = styled
            .when(!self.disabled, |this| {
                let state = state_entity.clone();
                this.when(!is_focused && !self.error && !self.chromeless, |d| {
                    d.hover(|s| s.border_color(theme.muted_foreground))
                })
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    state.update(cx, |s, cx| {
                        window.focus(&s.focus_handle, cx);
                    });
                })
            })
            .when(self.disabled, |this| {
                this.opacity(0.5).cursor_not_allowed()
            })
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .when(!self.chromeless, |d| d.h_full())
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .child(state_entity.clone()),
            );

        if show_clear {
            let st_clear = state_entity;
            row = row.child(
                div()
                    .id((input_id, "clear_btn"))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(18.0))
                    .rounded(theme.radius_xs())
                    .text_color(theme.muted_foreground)
                    .hover(|s| s.bg(theme.accent).text_color(theme.foreground))
                    .on_mouse_down(MouseButton::Left, move |_, win, app| {
                        win.prevent_default();
                        app.stop_propagation();
                        st_clear.update(app, |s, cx| {
                            s.set_content("", cx);
                            win.focus(&s.focus_handle, cx);
                        });
                        if let Some(ref cb) = clear_cb {
                            cb(String::new(), win, app);
                        }
                    })
                    .child(
                        Icon::new(Lucide::X)
                            .size(px(12.0))
                            .color(theme.muted_foreground),
                    ),
            );
        }

        let _ = is_focus_visible;
        refine_style(row, &self.style)
    }
}
