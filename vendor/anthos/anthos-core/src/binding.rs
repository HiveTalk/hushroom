//! State-driven model observation and typed field binding helpers (`anthos-core`).
//!
//! Eliminates repetitive `model.update(cx, |m, cx| { ...; cx.notify(); })` closures
//! and forgotten `cx.observe(&model, ...)` subscriptions across Anthos applications.

use std::sync::Arc;

use gpui::{App, Context, Entity, Window};

/// Subscribe `V` to repaint whenever `model` notifies.
#[inline]
pub fn observe_model<V: 'static, M: 'static>(model: &Entity<M>, cx: &mut Context<V>) {
    cx.observe(model, |_, _, cx| cx.notify()).detach();
}

/// Lightweight cloneable binding handle to a GPUI `Entity<M>` model with optional
/// post-mutation commit hook (e.g. persistence).
pub struct ModelBinding<M: 'static> {
    entity: Entity<M>,
    on_commit: Option<Arc<dyn Fn(&mut M, &mut App) + 'static>>,
}

impl<M: 'static> Clone for ModelBinding<M> {
    fn clone(&self) -> Self {
        Self {
            entity: self.entity.clone(),
            on_commit: self.on_commit.clone(),
        }
    }
}

impl<M: 'static> ModelBinding<M> {
    /// Wrap an existing GPUI `Entity<M>`.
    pub fn new(entity: &Entity<M>) -> Self {
        Self {
            entity: entity.clone(),
            on_commit: None,
        }
    }

    /// Attach a commit hook invoked inside `update` / `setter` before `cx.notify()`.
    pub fn with_commit(mut self, f: impl Fn(&mut M, &mut App) + 'static) -> Self {
        self.on_commit = Some(Arc::new(f));
        self
    }

    /// Borrow the underlying GPUI `Entity<M>`.
    pub fn entity(&self) -> &Entity<M> {
        &self.entity
    }

    /// Read the immutable model snapshot.
    pub fn read<'a>(&self, cx: &'a App) -> &'a M {
        self.entity.read(cx)
    }

    /// Mutate the model, run the optional commit hook, and notify observers.
    pub fn update<R>(&self, cx: &mut App, f: impl FnOnce(&mut M, &mut Context<M>) -> R) -> R {
        let on_commit = self.on_commit.clone();
        self.entity.update(cx, move |m, cx| {
            let out = f(m, cx);
            if let Some(commit) = on_commit {
                commit(m, cx);
            }
            cx.notify();
            out
        })
    }

    /// Build a `(T, &mut Window, &mut App)` callback directly compatible with
    /// `Switch`, `Checkbox`, `Slider`, `Select`, `Input`, `Textarea`, and `ColorPicker`.
    pub fn setter<T: 'static>(
        &self,
        mutator: impl Fn(&mut M, T) + 'static,
    ) -> impl Fn(T, &mut Window, &mut App) + Clone + 'static {
        let entity = self.entity.clone();
        let on_commit = self.on_commit.clone();
        let mutator = Arc::new(mutator);
        move |value: T, _window: &mut Window, cx: &mut App| {
            let commit = on_commit.clone();
            let mutator = mutator.clone();
            entity.update(cx, move |m, cx| {
                mutator(m, value);
                if let Some(c) = commit {
                    c(m, cx);
                }
                cx.notify();
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct SampleState {
        count: i32,
    }

    #[test]
    fn model_binding_types_and_callbacks_compile() {
        fn _assert_clone<T: Clone>() {}
        _assert_clone::<ModelBinding<SampleState>>();
        let _check_sig = |binding: ModelBinding<SampleState>| {
            let _cb = binding.setter(|s, v: i32| s.count = v);
        };
    }
}
