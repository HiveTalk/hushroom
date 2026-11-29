//! Hover-intent state machine (Radix `Tooltip` / `HoverCard`).
//!
//! Coordinates open delays, close grace bridges across trigger → floating surface
//! gaps, and clean dismissal when the pointer leaves both regions.

use std::sync::Arc;
use std::time::Duration;

use gpui::{App, ElementId, Entity, InteractiveElement, StatefulInteractiveElement, Window};

use crate::id::slot_id;

struct HoverIntentCell {
    open: bool,
    trigger_hovered: bool,
    surface_hovered: bool,
    generation: u64,
}

/// Resolved per-frame hover-intent controller for a trigger + floating surface pair.
#[derive(Clone)]
pub struct HoverIntent {
    state: Entity<HoverIntentCell>,
    open_delay: Duration,
    close_delay: Duration,
    controlled: Option<bool>,
    on_open_change: Option<Arc<dyn Fn(bool, &mut Window, &mut App) + 'static>>,
}

impl HoverIntent {
    pub fn new(
        id: &ElementId,
        controlled: Option<bool>,
        open_delay: Duration,
        close_delay: Duration,
        on_open_change: Option<Arc<dyn Fn(bool, &mut Window, &mut App) + 'static>>,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let key = slot_id(id, "hover_intent");
        let state = window.use_keyed_state(key, cx, |_, _| HoverIntentCell {
            open: false,
            trigger_hovered: false,
            surface_hovered: false,
            generation: 0,
        });
        Self { state, open_delay, close_delay, controlled, on_open_change }
    }

    pub fn is_open(&self, cx: &App) -> bool {
        self.controlled.unwrap_or_else(|| self.state.read(cx).open)
    }

    fn schedule_transition(
        state: Entity<HoverIntentCell>,
        target_open: bool,
        delay: Duration,
        on_change: Option<Arc<dyn Fn(bool, &mut Window, &mut App) + 'static>>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let expected_gen = state.update(cx, |s, _| {
            s.generation = s.generation.wrapping_add(1);
            s.generation
        });

        if delay.is_zero() {
            let changed = state.update(cx, |s, cx| {
                if s.open != target_open {
                    s.open = target_open;
                    cx.notify();
                    true
                } else {
                    false
                }
            });
            if changed {
                if let Some(cb) = on_change.as_ref() {
                    cb(target_open, window, cx);
                }
            }
            return;
        }

        window
            .spawn(cx, async move |cx| {
                cx.background_executor().timer(delay).await;
                let _ = cx.update(|window, cx| {
                    let should_apply = state.update(cx, |s, cx| {
                        if s.generation != expected_gen {
                            return false;
                        }
                        let any_hovered = s.trigger_hovered || s.surface_hovered;
                        if target_open && !any_hovered {
                            return false;
                        }
                        if !target_open && any_hovered {
                            return false;
                        }
                        if s.open != target_open {
                            s.open = target_open;
                            cx.notify();
                            true
                        } else {
                            false
                        }
                    });
                    if should_apply {
                        if let Some(cb) = on_change.as_ref() {
                            cb(target_open, window, cx);
                        }
                    }
                });
            })
            .detach();
    }

    /// Bind hover enter/leave tracking to the trigger element.
    pub fn bind_trigger<E: StatefulInteractiveElement + InteractiveElement>(
        &self,
        trigger: E,
    ) -> E {
        let state = self.state.clone();
        let open_delay = self.open_delay;
        let close_delay = self.close_delay;
        let on_change = self.on_open_change.clone();

        trigger.on_hover(move |hovered: &bool, window, cx| {
            let is_hovered = *hovered;
            state.update(cx, |s, _| {
                s.trigger_hovered = is_hovered;
            });
            if is_hovered {
                Self::schedule_transition(
                    state.clone(),
                    true,
                    open_delay,
                    on_change.clone(),
                    window,
                    cx,
                );
            } else {
                Self::schedule_transition(
                    state.clone(),
                    false,
                    close_delay,
                    on_change.clone(),
                    window,
                    cx,
                );
            }
        })
    }

    /// Bind hover enter/leave tracking to an interactive floating surface (e.g. `HoverCard`),
    /// keeping the surface open while the user interacts with its contents.
    pub fn bind_surface<E: StatefulInteractiveElement + InteractiveElement>(
        &self,
        surface: E,
    ) -> E {
        let state = self.state.clone();
        let close_delay = self.close_delay;
        let on_change = self.on_open_change.clone();

        surface.on_hover(move |hovered: &bool, window, cx| {
            let is_hovered = *hovered;
            state.update(cx, |s, _| {
                s.surface_hovered = is_hovered;
                if is_hovered {
                    s.generation = s.generation.wrapping_add(1);
                }
            });
            if !is_hovered {
                Self::schedule_transition(
                    state.clone(),
                    false,
                    close_delay,
                    on_change.clone(),
                    window,
                    cx,
                );
            }
        })
    }
}
