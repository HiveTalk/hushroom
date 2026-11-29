//! Dismissable layers, a global layer stack and focus restoration
//! (Radix `DismissableLayer` + `FocusScope`).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui::{
    App, ElementId, FocusHandle, Global, InteractiveElement, KeyDownEvent, MouseButton,
    MouseDownEvent, SharedString, Window,
};

/// Ordered stack of open layers. Only the topmost layer reacts to outside
/// clicks; Escape is naturally routed to the focused (topmost) layer.
#[derive(Default)]
pub struct LayerStack {
    layers: Vec<SharedString>,
}

impl Global for LayerStack {}

impl LayerStack {
    fn ensure(cx: &mut App) {
        if !cx.has_global::<LayerStack>() {
            cx.set_global(LayerStack::default());
        }
    }

    pub fn push(name: SharedString, cx: &mut App) {
        Self::ensure(cx);
        let stack = cx.global_mut::<LayerStack>();
        stack.layers.retain(|l| *l != name);
        stack.layers.push(name);
    }

    pub fn remove(name: &SharedString, cx: &mut App) {
        Self::ensure(cx);
        cx.global_mut::<LayerStack>().layers.retain(|l| l != name);
    }

    pub fn is_topmost(name: &SharedString, cx: &App) -> bool {
        cx.try_global::<LayerStack>()
            .and_then(|s| s.layers.last())
            .is_none_or(|top| top == name)
    }

    /// Whether any layer marked modal (name prefixed `modal:`) is open.
    pub fn has_modal(cx: &App) -> bool {
        cx.try_global::<LayerStack>()
            .is_some_and(|s| s.layers.iter().any(|l| l.starts_with("modal:")))
    }

    pub fn depth(cx: &App) -> usize {
        cx.try_global::<LayerStack>().map_or(0, |s| s.layers.len())
    }
}

struct LayerCell {
    was_open: Cell<bool>,
    previous_focus: RefCell<Option<FocusHandle>>,
    focus: FocusHandle,
}

/// Per-frame handle to an open layer.
#[derive(Clone)]
pub struct Layer {
    pub name: SharedString,
    pub focus: FocusHandle,
}

impl Layer {
    /// Track a layer named `name`. On the open transition the layer is pushed
    /// onto the [`LayerStack`], the previously focused element is remembered and
    /// focus moves into the layer. On the close transition focus is restored.
    pub fn new(name: impl Into<SharedString>, open: bool, window: &mut Window, cx: &mut App) -> Self {
        let name: SharedString = name.into();
        let key = ElementId::Name(format!("{name}::layer").into());
        let cell = window.use_keyed_state(key, cx, |_, cx| LayerCell {
            was_open: Cell::new(false),
            previous_focus: RefCell::new(None),
            focus: cx.focus_handle(),
        });
        let (was_open, focus) = {
            let c = cell.read(cx);
            (c.was_open.get(), c.focus.clone())
        };

        if open && !was_open {
            let previous = window.focused(cx);
            {
                let c = cell.read(cx);
                c.was_open.set(true);
                *c.previous_focus.borrow_mut() = previous;
            }
            LayerStack::push(name.clone(), cx);
            let focus = focus.clone();
            window.defer(cx, move |window, cx| window.focus(&focus, cx));
        } else if !open && was_open {
            let previous = {
                let c = cell.read(cx);
                c.was_open.set(false);
                c.previous_focus.borrow_mut().take()
            };
            LayerStack::remove(&name, cx);
            if focus.is_focused(window)
                || focus.contains_focused(window, cx)
                || window.focused(cx).is_none()
            {
                if let Some(previous) = previous {
                    window.defer(cx, move |window, cx| window.focus(&previous, cx));
                }
            }
        }

        Self { name, focus }
    }

    /// Attach focus tracking, Escape-to-dismiss and outside-click-to-dismiss to
    /// the layer's content element.
    pub fn dismissable<E: InteractiveElement>(
        &self,
        content: E,
        dismiss_on_outside: bool,
        on_dismiss: Rc<dyn Fn(&mut Window, &mut App)>,
    ) -> E {
        let on_escape = on_dismiss.clone();
        let name = self.name.clone();
        let content = content
            .track_focus(&self.focus)
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    on_escape(window, cx);
                }
            });
        if dismiss_on_outside {
            content.on_mouse_down_out(move |_: &MouseDownEvent, window, cx| {
                if LayerStack::is_topmost(&name, cx) {
                    on_dismiss(window, cx);
                }
            })
        } else {
            content
        }
    }
}

/// Convenience: an outside click listener that ignores non-primary buttons.
pub fn is_primary(event: &MouseDownEvent) -> bool {
    event.button == MouseButton::Left
}
