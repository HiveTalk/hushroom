//! Controlled / uncontrolled state with one API (Radix `useControllableState`).

use std::sync::Arc;

use gpui::{App, ElementId, Entity, Window};

use crate::id::slot_id;

/// State that is either owned by the parent (controlled) or by the component
/// itself through GPUI keyed element state (uncontrolled).
pub struct Controllable<T: Clone + 'static> {
    value: T,
    internal: Option<Entity<T>>,
}

impl<T: Clone + 'static> Controllable<T> {
    /// Resolve the current value. When `controlled` is `Some`, it wins; otherwise
    /// the value lives in keyed element state initialized with `default`.
    pub fn new(
        id: impl Into<ElementId>,
        controlled: Option<T>,
        default: T,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let base_id = id.into();
        match controlled {
            Some(value) => Self { value, internal: None },
            None => {
                let state_key = slot_id(&base_id, "controllable");
                let entity = window.use_keyed_state(state_key, cx, |_, _| default);
                let value = entity.read(cx).clone();
                Self { value, internal: Some(entity) }
            }
        }
    }

    pub fn get(&self) -> T {
        self.value.clone()
    }

    /// A setter usable from non-window callbacks. For controlled state this is a no-op.
    pub fn setter(&self) -> impl Fn(T, &mut App) + Clone + 'static {
        let internal = self.internal.clone();
        move |value: T, cx: &mut App| {
            if let Some(entity) = internal.as_ref() {
                entity.update(cx, |v, cx| {
                    *v = value;
                    cx.notify();
                });
            }
        }
    }

    /// Unified change emitter: updates internal keyed state when uncontrolled AND
    /// invokes the optional external `on_change` callback.
    pub fn emitter(
        &self,
        on_change: Option<Arc<dyn Fn(T, &mut Window, &mut App) + 'static>>,
    ) -> Arc<dyn Fn(T, &mut Window, &mut App) + 'static> {
        let internal = self.internal.clone();
        Arc::new(move |next: T, window: &mut Window, cx: &mut App| {
            if let Some(entity) = internal.as_ref() {
                let stored = next.clone();
                entity.update(cx, |v, cx| {
                    *v = stored;
                    cx.notify();
                });
            }
            if let Some(cb) = on_change.as_ref() {
                cb(next, window, cx);
            }
        })
    }

    pub fn is_controlled(&self) -> bool {
        self.internal.is_none()
    }
}
