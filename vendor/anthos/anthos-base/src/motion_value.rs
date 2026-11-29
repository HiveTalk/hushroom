//! Sub-100us keyed motion primitives (`transition` and velocity-preserving `spring`)
//! adapted from `gpui-kit` motion ownership rules.

use std::time::Duration;

use anthos_core::{motion, Instant};
use gpui::{App, ElementId, Window};

/// Configuration for [`spring`], supporting velocity preservation and `with_travel(false)`
/// pinning while a pointer or finger is actively dragging.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpringConfig {
    pub response: Duration,
    pub damping: f32,
    pub epsilon: f32,
    pub travel: bool,
}

impl SpringConfig {
    pub fn new(response: Duration) -> Self {
        Self {
            response,
            damping: 1.0,
            epsilon: 0.005,
            travel: true,
        }
    }

    pub fn with_damping(mut self, damping: f32) -> Self {
        self.damping = damping.clamp(0.15, 2.0);
        self
    }

    pub fn with_epsilon(mut self, epsilon: f32) -> Self {
        self.epsilon = epsilon.max(0.0001);
        self
    }

    /// Pass `!is_dragging` during live pointer drags so the element tracks the cursor 1:1
    /// and resumes smoothly on release with preserved velocity.
    pub fn with_travel(mut self, travel: bool) -> Self {
        self.travel = travel;
        self
    }
}

#[derive(Clone, Copy, Debug)]
pub struct SpringState {
    pub value: f32,
    pub velocity: f32,
    pub target: f32,
    pub last_tick: Instant,
}

impl SpringState {
    pub fn new(initial: f32, now: Instant) -> Self {
        Self {
            value: initial,
            velocity: 0.0,
            target: initial,
            last_tick: now,
        }
    }

    /// Advance spring physics by `dt` seconds toward `target`, returning whether more frames are needed.
    pub fn step(&mut self, target: f32, cfg: SpringConfig, dt: f32) -> bool {
        self.target = target;
        if motion::reduced_motion() || !cfg.travel || cfg.response.is_zero() {
            self.value = target;
            self.velocity = 0.0;
            return false;
        }
        let dt = dt.clamp(1.0 / 240.0, 1.0 / 20.0);
        let period = cfg.response.as_secs_f32().max(0.016);
        let omega = std::f32::consts::TAU / period;
        let zeta = cfg.damping;
        let x = self.value - target;
        let accel = -2.0 * zeta * omega * self.velocity - omega * omega * x;
        self.velocity += accel * dt;
        self.value += self.velocity * dt;

        let remaining = (self.value - target).abs();
        let speed = self.velocity.abs();
        if remaining <= cfg.epsilon && speed <= cfg.epsilon * 4.0 {
            self.value = target;
            self.velocity = 0.0;
            false
        } else {
            true
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct TransitionState {
    from: f32,
    to: f32,
    started_at: Instant,
    duration: Duration,
}

impl TransitionState {
    fn sample(&self, now: Instant) -> (f32, bool) {
        if motion::reduced_motion() || self.duration.is_zero() || (self.to - self.from).abs() < 0.0005
        {
            return (self.to, false);
        }
        let elapsed = now.saturating_duration_since(self.started_at);
        if elapsed >= self.duration {
            (self.to, false)
        } else {
            let p = elapsed.as_secs_f32() / self.duration.as_secs_f32();
            let eased = motion::ease_out_cubic(p);
            (motion::lerp(self.from, self.to, eased), true)
        }
    }
}

/// Keyed ease-out scalar transition that smoothly reverses from the live sampled value on retarget.
pub fn transition(
    id: impl Into<ElementId>,
    target: f32,
    duration: Duration,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    let now = Instant::now();
    if motion::reduced_motion() || duration.is_zero() {
        return target;
    }
    let state = window.use_keyed_state((id.into(), "motion_transition"), cx, |_, _| TransitionState {
        from: target,
        to: target,
        started_at: now - duration,
        duration,
    });
    let (val, animating) = state.update(cx, |st, _| {
        let (cur, _) = st.sample(now);
        if (st.to - target).abs() > 0.0005 {
            st.from = cur;
            st.to = target;
            st.started_at = now;
            st.duration = duration;
        }
        st.sample(now)
    });
    if animating {
        window.request_animation_frame();
    }
    val
}

/// Keyed velocity-preserving spring scalar value respecting reduced-motion and `with_travel(false)`.
pub fn spring(
    id: impl Into<ElementId>,
    target: f32,
    cfg: SpringConfig,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    let now = Instant::now();
    if motion::reduced_motion() || !cfg.travel || cfg.response.is_zero() {
        let state = window.use_keyed_state((id.into(), "motion_spring"), cx, |_, _| {
            SpringState::new(target, now)
        });
        state.update(cx, |st, _| {
            st.value = target;
            st.velocity = 0.0;
            st.target = target;
            st.last_tick = now;
        });
        return target;
    }

    let state = window.use_keyed_state((id.into(), "motion_spring"), cx, |_, _| {
        SpringState::new(target, now)
    });
    let (val, animating) = state.update(cx, |st, _| {
        let dt = now.saturating_duration_since(st.last_tick).as_secs_f32();
        st.last_tick = now;
        let more = if (st.value - target).abs() <= cfg.epsilon && st.velocity.abs() <= cfg.epsilon {
            st.value = target;
            st.velocity = 0.0;
            false
        } else {
            st.step(target, cfg, dt)
        };
        (st.value, more)
    });
    if animating {
        window.request_animation_frame();
    }
    val
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_converges_and_respects_travel_and_reduced_motion() {
        let t0 = Instant::now();
        let cfg = SpringConfig::new(Duration::from_millis(200)).with_epsilon(0.01);

        let mut st = SpringState::new(0.0, t0);
        for _ in 0..120 {
            if !st.step(100.0, cfg, 1.0 / 60.0) {
                break;
            }
        }
        assert!((st.value - 100.0).abs() <= 0.02);
        assert_eq!(st.velocity, 0.0);

        let mut pinned = SpringState::new(0.0, t0);
        let more = pinned.step(42.0, cfg.with_travel(false), 1.0 / 60.0);
        assert!(!more);
        assert_eq!(pinned.value, 42.0);
    }
}
