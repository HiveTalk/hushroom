//! Mount/unmount animations (Radix `Presence`, tailwind `animate-in` / `animate-out`)
//! with smooth mid-flight reversal and `reduced_motion()` support.
//!
//! GPUI removes an element the moment it stops being rendered. `Presence` keeps
//! content mounted for the length of its exit animation and interpolates from the
//! live sampled value (`from_val -> target`) on every open/close reversal.

use std::cell::Cell;
use std::time::Duration;

use anthos_core::{motion, Instant};
use gpui::{
    Animation, AnimationExt, AnyElement, App, ElementId, IntoElement, SharedString, Window,
};

struct PresenceCell {
    open: Cell<bool>,
    from_val: Cell<f32>,
    changed_at: Cell<Option<Instant>>,
    generation: Cell<u64>,
}

fn sample_progress(from_val: f32, open: bool, elapsed: Option<Duration>, duration: Duration) -> (f32, bool) {
    let target = if open { 1.0 } else { 0.0 };
    if motion::reduced_motion() || duration.is_zero() {
        return (target, false);
    }
    let Some(el) = elapsed else {
        return (target, false);
    };
    if el >= duration {
        (target, false)
    } else {
        let p = (el.as_secs_f32() / duration.as_secs_f32()).clamp(0.0, 1.0);
        let eased = motion::ease_out_cubic(p);
        (motion::lerp(from_val, target, eased), true)
    }
}

/// The resolved presence of an animated element for the current frame.
#[derive(Clone)]
pub struct Presence {
    name: SharedString,
    open: bool,
    from_val: f32,
    mounted: bool,
    animating: bool,
    generation: u64,
    duration: Duration,
}

impl Presence {
    /// Track `open` for the element named `name`.
    pub fn new(
        name: impl Into<SharedString>,
        open: bool,
        duration: Duration,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let name: SharedString = name.into();
        let effective_dur = if motion::reduced_motion() {
            Duration::ZERO
        } else {
            duration
        };
        let key = ElementId::Name(format!("{name}::presence").into());
        let cell = window.use_keyed_state(key, cx, |_, _| PresenceCell {
            open: Cell::new(open),
            from_val: Cell::new(if open { 1.0 } else { 0.0 }),
            changed_at: Cell::new(None),
            generation: Cell::new(0),
        });
        let cell = cell.read(cx);
        if cell.open.get() != open {
            let (cur, _) = sample_progress(
                cell.from_val.get(),
                cell.open.get(),
                cell.changed_at.get().map(|t| t.elapsed()),
                effective_dur,
            );
            cell.from_val.set(cur);
            cell.open.set(open);
            cell.changed_at.set(Some(Instant::now()));
            cell.generation.set(cell.generation.get() + 1);
        }
        let elapsed = cell.changed_at.get().map(|t| t.elapsed());
        let (_val, animating) =
            sample_progress(cell.from_val.get(), open, elapsed, effective_dur);
        let mounted = open || animating;
        let generation = cell.generation.get();
        let from_val = cell.from_val.get();

        if mounted && !open {
            // Guarantee a follow-up frame so the element unmounts once the exit
            // animation has finished.
            window.request_animation_frame();
        }

        Self {
            name,
            open,
            from_val,
            mounted,
            animating,
            generation,
            duration: effective_dur,
        }
    }

    /// Whether the element should be rendered this frame.
    pub fn is_mounted(&self) -> bool {
        self.mounted
    }

    /// Whether the element is logically open (false while exiting).
    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn is_animating(&self) -> bool {
        self.animating
    }

    /// Wrap `element` in the enter/exit animation. `animator` receives the
    /// element and a visibility factor in `0.0..=1.0` (0 = hidden, 1 = shown),
    /// reversing smoothly from `from_val` if toggled mid-flight.
    pub fn animate<E>(
        &self,
        element: E,
        easing: impl Fn(f32) -> f32 + 'static,
        animator: impl Fn(E, f32) -> E + 'static,
    ) -> AnyElement
    where
        E: IntoElement + 'static,
    {
        let target = if self.open { 1.0 } else { 0.0 };
        if !self.animating || self.duration.is_zero() {
            return animator(element, target).into_any_element();
        }
        let start = self.from_val;
        let id = ElementId::NamedInteger(self.name.clone(), self.generation);
        element
            .with_animation(
                id,
                Animation::new(self.duration).with_easing(easing),
                move |el, delta| animator(el, start + (target - start) * delta),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presence_reverses_mid_flight_without_snapping() {
        let dur = Duration::from_millis(200);
        let (mid, active) = sample_progress(0.0, true, Some(Duration::from_millis(100)), dur);
        assert!(active);
        assert!(mid > 0.5 && mid < 1.0);

        // Reversing toward closed starts from `mid`, never jumping to 1.0.
        let (rev, active_rev) = sample_progress(mid, false, Some(Duration::from_millis(50)), dur);
        assert!(active_rev);
        assert!(rev < mid && rev > 0.0);

        let (done, active_done) = sample_progress(mid, false, Some(Duration::from_millis(250)), dur);
        assert!(!active_done);
        assert_eq!(done, 0.0);
    }
}
