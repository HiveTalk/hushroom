//! R0 element-scoped property transitions (`TransitionExt::with_transition`)
//! with automatic mid-flight reversal and `reduced_motion()` support.
//!
//! Unlike keyed-entity motion hooks that trigger `cx.notify()` on views,
//! `TransitionElement` stores its live state in GPUI's `with_element_state` slot
//! during `request_layout` and schedules frames strictly while in flight.

use std::time::Duration;

use anthos_core::{motion, Instant};
use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, Hsla, InspectorElementId,
    IntoElement, LayoutId, Pixels, Window,
};

/// Types that can be smoothly interpolated across frames inside [`TransitionElement`].
pub trait Animatable: Copy + PartialEq + 'static {
    fn interpolate(from: Self, to: Self, t: f32) -> Self;
    fn is_settled(a: Self, b: Self) -> bool;
}

impl Animatable for f32 {
    #[inline]
    fn interpolate(from: Self, to: Self, t: f32) -> Self {
        motion::lerp(from, to, t)
    }

    #[inline]
    fn is_settled(a: Self, b: Self) -> bool {
        (a - b).abs() <= 0.001
    }
}

impl Animatable for Pixels {
    #[inline]
    fn interpolate(from: Self, to: Self, t: f32) -> Self {
        gpui::px(motion::lerp(f32::from(from), f32::from(to), t))
    }

    #[inline]
    fn is_settled(a: Self, b: Self) -> bool {
        (f32::from(a) - f32::from(b)).abs() <= 0.05
    }
}

impl Animatable for Hsla {
    #[inline]
    fn interpolate(from: Self, to: Self, t: f32) -> Self {
        motion::lerp_color(from, to, t)
    }

    #[inline]
    fn is_settled(a: Self, b: Self) -> bool {
        (a.h - b.h).abs() <= 0.002
            && (a.s - b.s).abs() <= 0.002
            && (a.l - b.l).abs() <= 0.002
            && (a.a - b.a).abs() <= 0.002
    }
}

impl<A: Animatable, B: Animatable> Animatable for (A, B) {
    #[inline]
    fn interpolate(from: Self, to: Self, t: f32) -> Self {
        (A::interpolate(from.0, to.0, t), B::interpolate(from.1, to.1, t))
    }

    #[inline]
    fn is_settled(a: Self, b: Self) -> bool {
        A::is_settled(a.0, b.0) && B::is_settled(a.1, b.1)
    }
}

#[derive(Clone, Copy, Debug)]
struct TransitionSlot<T: Animatable> {
    from: T,
    to: T,
    started_at: Instant,
    duration: Duration,
}

impl<T: Animatable> TransitionSlot<T> {
    fn new(initial: T, target: T, now: Instant, duration: Duration) -> Self {
        Self {
            from: initial,
            to: target,
            started_at: now,
            duration,
        }
    }

    fn sample(&self, now: Instant, easing: fn(f32) -> f32) -> (T, bool) {
        if motion::reduced_motion() || self.duration.is_zero() || T::is_settled(self.from, self.to) {
            return (self.to, false);
        }
        let elapsed = now.saturating_duration_since(self.started_at);
        if elapsed >= self.duration {
            (self.to, false)
        } else {
            let p = (elapsed.as_secs_f32() / self.duration.as_secs_f32()).clamp(0.0, 1.0);
            let k = easing(p);
            (T::interpolate(self.from, self.to, k), true)
        }
    }

    fn retarget(&mut self, next_target: T, now: Instant, duration: Duration, easing: fn(f32) -> f32) {
        if !T::is_settled(self.to, next_target) {
            let (cur, _) = self.sample(now, easing);
            self.from = cur;
            self.to = next_target;
            self.started_at = now;
            self.duration = duration;
        }
    }
}

/// Element wrapper driving smooth mid-flight reversible property interpolation in `request_layout`.
pub struct TransitionElement<E, T: Animatable> {
    id: ElementId,
    element: Option<E>,
    from: Option<T>,
    target: T,
    duration: Duration,
    easing: fn(f32) -> f32,
    animator: Option<Box<dyn FnOnce(E, T) -> E + 'static>>,
}

impl<E, T: Animatable> TransitionElement<E, T> {
    /// Seeds the initial value on mount when animating from an existing rect/value.
    pub fn from_opt(mut self, from: Option<T>) -> Self {
        self.from = from;
        self
    }

    /// Explicitly seeds the initial value on first mount.
    pub fn from(mut self, from: T) -> Self {
        self.from = Some(from);
        self
    }
}

impl<E: IntoElement + 'static, T: Animatable> Element for TransitionElement<E, T> {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let now = Instant::now();
        let target = self.target;
        let dur = self.duration;
        let easing = self.easing;
        let seed_from = self.from;
        let element = self.element.take().expect("TransitionElement consumed once");
        let animator = self.animator.take().expect("TransitionElement animator consumed once");

        let gid = global_id.expect("TransitionElement requires an ElementId");
        window.with_element_state(gid, |prev: Option<TransitionSlot<T>>, window| {
            let mut slot = prev.unwrap_or_else(|| {
                let init = seed_from.unwrap_or(target);
                TransitionSlot::new(init, target, now, dur)
            });

            if prev.is_some() {
                slot.retarget(target, now, dur, easing);
            }

            let (value, animating) = if cx.reduce_motion() || motion::reduced_motion() {
                slot.from = target;
                slot.to = target;
                (target, false)
            } else {
                slot.sample(now, easing)
            };

            if animating {
                window.request_animation_frame();
            }

            let mut built = animator(element, value).into_any_element();
            let layout_id = built.request_layout(window, cx);
            ((layout_id, built), slot)
        })
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        element: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        element.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        element: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        element.paint(window, cx);
    }
}

/// Extension trait adding `.with_transition(...)` to any GPUI element.
pub trait TransitionExt: IntoElement + Sized + 'static {
    fn with_transition<T: Animatable>(
        self,
        id: impl Into<ElementId>,
        target: T,
        duration: Duration,
        animator: impl FnOnce(Self, T) -> Self + 'static,
    ) -> TransitionElement<Self, T> {
        self.with_eased_transition(id, target, duration, motion::ease_out_cubic, animator)
    }

    fn with_eased_transition<T: Animatable>(
        self,
        id: impl Into<ElementId>,
        target: T,
        duration: Duration,
        easing: fn(f32) -> f32,
        animator: impl FnOnce(Self, T) -> Self + 'static,
    ) -> TransitionElement<Self, T> {
        TransitionElement {
            id: id.into(),
            element: Some(self),
            from: None,
            target,
            duration,
            easing,
            animator: Some(Box::new(animator)),
        }
    }
}

impl<E: IntoElement + Sized + 'static> TransitionExt for E {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transition_slot_reverses_mid_flight_without_snapping() {
        motion::set_reduced_motion(false);
        let t0 = Instant::now();
        let dur = Duration::from_millis(200);
        let mut slot = TransitionSlot::new(0.0f32, 1.0f32, t0, dur);

        let t1 = t0 + Duration::from_millis(100);
        let (mid, active1) = slot.sample(t1, motion::ease_out_cubic);
        assert!(active1);
        assert!(mid > 0.5 && mid < 1.0);

        slot.retarget(0.0f32, t1, dur, motion::ease_out_cubic);
        let t2 = t1 + Duration::from_millis(50);
        let (rev, active2) = slot.sample(t2, motion::ease_out_cubic);
        assert!(active2);
        assert!(rev < mid && rev > 0.0);

        let t_done = t1 + Duration::from_millis(250);
        let (end, active3) = slot.sample(t_done, motion::ease_out_cubic);
        assert!(!active3);
        assert_eq!(end, 0.0);
    }

    #[test]
    fn transition_slot_respects_reduced_motion() {
        let t0 = Instant::now();
        let slot = TransitionSlot::new(0.0f32, 1.0f32, t0, Duration::from_millis(200));
        motion::set_reduced_motion(true);
        let (val, active) = slot.sample(t0 + Duration::from_millis(20), motion::ease_out_cubic);
        motion::set_reduced_motion(false);
        assert!(!active);
        assert_eq!(val, 1.0);
    }
}
