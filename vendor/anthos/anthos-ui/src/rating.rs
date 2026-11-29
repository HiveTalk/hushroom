use std::sync::Arc;

use anthos_core::{
    is_focus_visible, refine_style, ActiveTheme, ControlSize, Disableable, Sizable,
    StyledExt as _,
};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{child_id, slot_id, Controllable};
use gpui::{
    div, prelude::*, px, App, CursorStyle, ElementId, FocusHandle, IntoElement, KeyDownEvent,
    MouseButton, RenderOnce, Role, StyleRefinement, Styled, Window,
};

/// Interactive star rating input supporting controlled or uncontrolled value, hover preview, and keyboard navigation.
#[derive(IntoElement)]
pub struct Rating {
    id: ElementId,
    style: StyleRefinement,
    value: Option<usize>,
    default_value: usize,
    max: usize,
    size: ControlSize,
    disabled: bool,
    read_only: bool,
    focus_handle: Option<FocusHandle>,
    on_change: Option<Arc<dyn Fn(usize, &mut Window, &mut App) + 'static>>,
}

impl Rating {
    /// Creates a 5-star interactive rating control anchored to `id`.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            value: None,
            default_value: 0,
            max: 5,
            size: ControlSize::Md,
            disabled: false,
            read_only: false,
            focus_handle: None,
            on_change: None,
        }
    }

    /// Sets a controlled value (clamped to `0..=max`).
    pub fn value(mut self, value: usize) -> Self {
        self.value = Some(value);
        self
    }

    /// Sets the initial value when uncontrolled.
    pub fn default_value(mut self, default_value: usize) -> Self {
        self.default_value = default_value;
        self
    }

    /// Sets the maximum number of stars (clamped `1..=10`).
    pub fn max(mut self, max: usize) -> Self {
        self.max = max.clamp(1, 10);
        self
    }

    /// Disables interaction and dims the control.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Makes the rating display-only without disabling appearance.
    pub fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    /// Supplies a custom focus handle for keyboard navigation.
    pub fn track_focus(mut self, handle: &FocusHandle) -> Self {
        self.focus_handle = Some(handle.clone());
        self
    }

    /// Registers a callback invoked when the selected rating changes.
    pub fn on_change(
        mut self,
        handler: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Arc::new(handler));
        self
    }
}

impl Styled for Rating {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Sizable for Rating {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
}

impl Disableable for Rating {
    fn with_disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl RenderOnce for Rating {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let max = self.max;
        let interactive = !self.disabled && !self.read_only;

        let val_ctrl = Controllable::new(
            slot_id(&self.id, "val"),
            self.value.map(|v| v.min(max)),
            self.default_value.min(max),
            window,
            cx,
        );
        let current = val_ctrl.get().min(max);
        let emit = val_ctrl.emitter(self.on_change);

        let hover_state = window.use_keyed_state(slot_id(&self.id, "hover"), cx, |_, _| None::<usize>);
        let hovered_idx = *hover_state.read(cx);
        let active_val = hovered_idx.unwrap_or(current);

        let focus = self.focus_handle.unwrap_or_else(|| {
            window
                .use_keyed_state(slot_id(&self.id, "focus"), cx, |_, cx| cx.focus_handle())
                .read(cx)
                .clone()
        });
        let focus_visible = interactive && is_focus_visible(&focus, window);

        let (star_px, gap_px) = match self.size {
            ControlSize::Xs => (px(13.0), px(2.0)),
            ControlSize::Sm => (px(15.0), px(3.0)),
            ControlSize::Md => (px(18.0), px(4.0)),
            ControlSize::Lg => (px(22.0), px(6.0)),
        };

        let active_color = theme.chart[3];
        let inactive_color = theme.border;

        let parent_id = self.id.clone();
        let hover_clear = hover_state.clone();
        let emit_key = emit.clone();

        let mut root = div()
            .id(self.id)
            .role(Role::Slider)
            .aria_numeric_value(current as f64)
            .flex()
            .items_center()
            .gap(gap_px)
            .px_1()
            .py_0p5()
            .rounded(theme.radius_sm())
            .focus_ring(&theme, focus_visible)
            .disabled_style(self.disabled);

        if interactive {
            root = root
                .track_focus(&focus)
                .on_hover(move |is_hovered, _win, app| {
                    if !is_hovered {
                        hover_clear.update(app, |h, cx| {
                            if h.take().is_some() {
                                cx.notify();
                            }
                        });
                    }
                })
                .on_key_down(move |ev: &KeyDownEvent, win, app| {
                    let next = match ev.keystroke.key.as_str() {
                        "left" | "down" => Some(current.saturating_sub(1)),
                        "right" | "up" => Some((current + 1).min(max)),
                        "home" => Some(0),
                        "end" => Some(max),
                        key if key.len() == 1 => key
                            .chars()
                            .next()
                            .and_then(|c| c.to_digit(10))
                            .map(|d| (d as usize).min(max)),
                        _ => None,
                    };
                    if let Some(v) = next {
                        app.stop_propagation();
                        emit_key(v, win, app);
                    }
                });
        } else if self.disabled {
            root = root.cursor(CursorStyle::OperationNotAllowed);
        }

        for idx in 1..=max {
            let filled = idx <= active_val;
            let emit_star = emit.clone();
            let hover_star = hover_state.clone();
            let focus_star = focus.clone();

            let star = div()
                .id(child_id(&parent_id, "star", idx))
                .flex_shrink_0()
                .p(px(1.5))
                .rounded(theme.radius_xs())
                .when(interactive, |d| {
                    d.on_hover(move |hovered, _win, app| {
                            hover_star.update(app, |h, cx| {
                                let next = hovered.then_some(idx);
                                if *h != next {
                                    *h = next;
                                    cx.notify();
                                }
                            });
                        })
                        .on_mouse_down(MouseButton::Left, move |_, win, app| {
                            app.stop_propagation();
                            win.focus(&focus_star, app);
                            let next = if current == idx { idx - 1 } else { idx };
                            emit_star(next, win, app);
                        })
                })
                .child(
                    Icon::new(Lucide::Star)
                        .size(star_px)
                        .filled(filled)
                        .color(if filled { active_color } else { inactive_color }),
                );
            root = root.child(star);
        }

        refine_style(root, &self.style)
    }
}
