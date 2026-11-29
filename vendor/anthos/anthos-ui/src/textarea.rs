use std::sync::Arc;
use anthos_core::{refine_style, ActiveTheme, ControlSize, Disableable, Sizable, StyledExt};
use anthos_text::InputState;
use gpui::{
    div, prelude::*, px, App, CursorStyle, ElementId, Entity, IntoElement, MouseButton,
    RenderOnce, Role, SharedString, StyleRefinement, Styled, Window,
};

fn floor_char_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

/// Multi-line text field component built on `InputState`.
///
/// Features exact shadcn v4 styling:
/// `min-h-16 w-full rounded-md border border-input bg-transparent px-3 py-2 text-sm shadow-xs dark:bg-input/30 focus-visible:ring-[3px] focus-visible:ring-ring/50`
#[derive(IntoElement)]
pub struct Textarea {
    id: ElementId,
    style: StyleRefinement,
    state: Option<Entity<InputState>>,
    value: Option<SharedString>,
    placeholder: SharedString,
    rows: u32,
    size: ControlSize,
    disabled: bool,
    read_only: bool,
    error: bool,
    on_change: Option<Arc<dyn Fn(String, &mut Window, &mut App) + 'static>>,
}

impl Textarea {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            state: None,
            value: None,
            placeholder: "".into(),
            rows: 3,
            size: ControlSize::Md,
            disabled: false,
            read_only: false,
            error: false,
            on_change: None,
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

    pub fn rows(mut self, rows: u32) -> Self {
        self.rows = rows.max(2);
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

    pub fn on_change(mut self, handler: impl Fn(String, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Arc::new(handler));
        self
    }
}

impl Styled for Textarea {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Sizable for Textarea {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
}

impl Disableable for Textarea {
    fn with_disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl RenderOnce for Textarea {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let placeholder = self.placeholder.clone();
        let on_change = self.on_change.clone();
        let initial_val = self.value.clone().unwrap_or_default();

        let rows = self.rows;
        let state_entity = self.state.unwrap_or_else(|| {
            window.use_keyed_state(
                (self.id.clone(), "textarea_internal_state"),
                cx,
                |_, cx| {
                    let mut s = InputState::new(cx);
                    s.content = initial_val;
                    s.placeholder = placeholder;
                    s.multiline = true;
                    s.min_rows = rows;
                    s.on_change = on_change;
                    s
                },
            )
        });

        state_entity.update(cx, |s, cx| {
            s.multiline = true;
            s.min_rows = rows;
            s.disabled = self.disabled;
            s.read_only = self.read_only;
            s.placeholder = self.placeholder.clone();
            if let Some(on_change) = self.on_change {
                s.on_change = Some(on_change);
            }
            if let Some(val) = self.value {
                if s.marked_range.is_none() && s.content != val {
                    let was_empty = s.content.is_empty();
                    let was_focused = s.focus_handle.is_focused(window);
                    s.content = val;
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

        let is_focused = state_entity.read(cx).focus_handle.is_focused(window);

        let border_color = if self.error {
            theme.destructive
        } else if is_focused {
            theme.ring
        } else {
            theme.input
        };

        let bg_color = if theme.is_dark {
            theme.input.opacity(0.30)
        } else {
            gpui::transparent_black()
        };

        let font_px = px(self.size.font_px());
        let min_height = px(64.0).max(px(20.0 * (self.rows as f32) + 16.0));

        let root = div()
            .id(self.id)
            .role(Role::TextInput)
            .flex()
            .flex_col()
            .min_h(min_height)
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .px_3()
            .py_2()
            .rounded(theme.radius_md())
            .border_1()
            .border_color(border_color)
            .bg(bg_color)
            .text_size(font_px)
            .elevation_xs()
            .focus_ring(&theme, is_focused && !self.error)
            .invalid_ring(&theme, self.error)
            .cursor(if self.disabled {
                CursorStyle::OperationNotAllowed
            } else {
                CursorStyle::IBeam
            })
            .when(!self.disabled, |this| {
                let state = state_entity.clone();
                this.when(!is_focused && !self.error, |d| {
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
            .child(state_entity);

        refine_style(root, &self.style)
    }
}
