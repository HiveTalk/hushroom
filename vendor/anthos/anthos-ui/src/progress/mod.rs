//! Smoothly animated Progress bar and ring primitives matching `shadcn/ui` v4.

mod circle;

pub use circle::ProgressCircle;

use std::time::Duration;

use anthos_core::{motion, refine_style, ActiveTheme, ControlSize, Instant, Sizable};
use anthos_primitives::slot_id;
use gpui::{
    div, prelude::*, px, Animation, AnimationExt as _, App, DefiniteLength, ElementId, Hsla,
    IntoElement, Pixels, RenderOnce, SharedString, StyleRefinement, Styled, Window,
};

struct ProgressAnimState {
    from_val: f32,
    to_val: f32,
    started_at: Instant,
}

impl ProgressAnimState {
    const DURATION: Duration = Duration::from_millis(360);

    fn sample(&self, now: Instant) -> (f32, bool) {
        let elapsed = now.saturating_duration_since(self.started_at);
        if elapsed >= Self::DURATION || (self.to_val - self.from_val).abs() < 0.05 {
            (self.to_val, false)
        } else {
            let t = motion::ease_out_cubic(elapsed.as_secs_f32() / Self::DURATION.as_secs_f32());
            (self.from_val + (self.to_val - self.from_val) * t, true)
        }
    }
}

#[derive(IntoElement)]
pub struct Progress {
    id: ElementId,
    value: f32,
    size: ControlSize,
    height: Option<Pixels>,
    color: Option<Hsla>,
    indeterminate: bool,
    style: StyleRefinement,
}

impl Progress {
    #[track_caller]
    pub fn new(value: f32) -> Self {
        let loc = core::panic::Location::caller();
        let auto_id = SharedString::from(format!(
            "progress:{}:{}:{}",
            loc.file(),
            loc.line(),
            loc.column()
        ));
        Self {
            id: ElementId::Name(auto_id),
            value: value.clamp(0.0, 100.0),
            size: ControlSize::default(),
            height: None,
            color: None,
            indeterminate: false,
            style: StyleRefinement::default(),
        }
    }

    /// Create a continuously animated indeterminate activity bar.
    pub fn indeterminate(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            value: 0.0,
            size: ControlSize::default(),
            height: None,
            color: None,
            indeterminate: true,
            style: StyleRefinement::default(),
        }
    }

    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = id.into();
        self
    }

    pub fn height(mut self, height: impl Into<Pixels>) -> Self {
        self.height = Some(height.into());
        self
    }

    pub fn color(mut self, color: impl Into<Hsla>) -> Self {
        self.color = Some(color.into());
        self
    }

    pub fn set_indeterminate(mut self, indeterminate: bool) -> Self {
        self.indeterminate = indeterminate;
        self
    }
}

impl Sizable for Progress {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
}

impl Styled for Progress {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Progress {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let fill_color = self.color.unwrap_or(theme.primary);
        let track_color = fill_color.opacity(0.18);
        let height = self.height.unwrap_or(match self.size {
            ControlSize::Xs => px(4.0),
            ControlSize::Sm => px(6.0),
            ControlSize::Md => px(8.0),
            ControlSize::Lg => px(12.0),
        });
        let reduced = motion::reduced_motion();

        if self.indeterminate {
            let shuttle_id = slot_id(&self.id, "indeterminate");
            let shuttle = div()
                .h_full()
                .w(DefiniteLength::Fraction(0.36))
                .rounded(theme.radius_full())
                .bg(fill_color);

            let shuttle_el = if reduced {
                shuttle
                    .ml(DefiniteLength::Fraction(0.32))
                    .into_any_element()
            } else {
                shuttle
                    .with_animation(
                        shuttle_id,
                        Animation::new(Duration::from_millis(1250))
                            .repeat()
                            .with_easing(motion::ease_in_out_cubic),
                        |el, delta| {
                            // Ping-pong smoothly across 0%..64% left inset so the 36% shuttle sweeps edge-to-edge.
                            let wave = if delta < 0.5 {
                                delta * 2.0
                            } else {
                                (1.0 - delta) * 2.0
                            };
                            el.ml(DefiniteLength::Fraction(wave * 0.64))
                        },
                    )
                    .into_any_element()
            };

            let track = div()
                .id(self.id)
                .relative()
                .w_full()
                .h(height)
                .bg(track_color)
                .rounded(theme.radius_full())
                .overflow_hidden()
                .child(shuttle_el);

            return refine_style(track, &self.style).into_any_element();
        }

        let target = self.value;
        let current_val = if reduced {
            target
        } else {
            let now = Instant::now();
            let anim_state = window.use_keyed_state(slot_id(&self.id, "tween"), cx, |_, _| {
                ProgressAnimState {
                    from_val: target,
                    to_val: target,
                    started_at: now.checked_sub(ProgressAnimState::DURATION).unwrap_or(now),
                }
            });

            let (val, animating) = anim_state.update(cx, |s, _| {
                let (cur, _) = s.sample(now);
                if (s.to_val - target).abs() > 0.05 {
                    s.from_val = cur;
                    s.to_val = target;
                    s.started_at = now;
                }
                s.sample(now)
            });

            if animating {
                window.request_animation_frame();
            }
            val
        };

        let track = div()
            .id(self.id)
            .relative()
            .w_full()
            .h(height)
            .bg(track_color)
            .rounded(theme.radius_full())
            .overflow_hidden()
            .child(
                div()
                    .h_full()
                    .rounded(theme.radius_full())
                    .bg(fill_color)
                    .w(DefiniteLength::Fraction((current_val / 100.0).clamp(0.0, 1.0))),
            );

        refine_style(track, &self.style).into_any_element()
    }
}
