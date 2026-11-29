mod element;

use std::sync::Arc;
use anthos_core::{ControlSize, Disableable, Sizable};
use anthos_primitives::Controllable;
use gpui::{
    App, ElementId, Entity, FocusHandle, Hitbox, Hsla, Pixels, StyleRefinement, Styled, Window,
};

/// High-precision native GPU Slider implementing W3C `setPointerCapture` semantics.
///
/// Unlike naive `div().on_mouse_move(...)` listeners (which drop drags the instant the
/// pointer drifts 1px outside the thin track hitbox) or zero-sized unstyled `canvas`
/// probes, `Slider` implements `gpui::Element` directly:
/// - Receives exact Taffy `Bounds<Pixels>` every frame in `prepaint` and `paint`.
/// - Persists active drag state across frames via `window.use_keyed_state`.
/// - Captures `MouseMoveEvent` in `DispatchPhase::Capture` across the entire window
///   until `MouseUpEvent`, allowing effortless scrubbing even when the cursor drifts
///   hundreds of pixels vertically or horizontally off the track.
pub struct Slider {
    pub(super) id: ElementId,
    pub(super) style: StyleRefinement,
    pub(super) value: f32,
    pub(super) min: f32,
    pub(super) max: f32,
    pub(super) step: f32,
    pub(super) disabled: bool,
    pub(super) scale: f32,
    pub(super) custom_height: Option<Pixels>,
    pub(super) accent_color: Option<Hsla>,
    pub(super) track_color: Option<Hsla>,
    pub(super) thumb_fill: Option<Hsla>,
    pub(super) on_change: Option<Arc<dyn Fn(f32, &mut Window, &mut App) + 'static>>,
}

pub struct SliderLayoutState {
    pub(super) val_ctrl: Controllable<f32>,
    pub(super) drag_state: Entity<bool>,
    pub(super) focus: FocusHandle,
}

pub struct SliderPrepaintState {
    pub(super) hitbox: Hitbox,
}

impl Slider {
    pub fn new(id: impl Into<ElementId>, value: f32) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            value,
            min: 0.0,
            max: 100.0,
            step: 0.0,
            disabled: false,
            scale: 1.0,
            custom_height: None,
            accent_color: None,
            track_color: None,
            thumb_fill: None,
            on_change: None,
        }
    }

    pub fn min(mut self, min: f32) -> Self {
        self.min = min;
        self
    }

    pub fn max(mut self, max: f32) -> Self {
        self.max = max;
        self
    }

    pub fn step(mut self, step: f32) -> Self {
        self.step = step.max(0.0);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Proportional visual zoom multiplier (e.g. `vp.zoom` when embedded inside a `FlowCanvas` node).
    pub fn scale(mut self, scale: f32) -> Self {
        self.scale = scale.clamp(0.15, 4.0);
        self
    }

    /// Optional explicit element height (scales proportionally if `.scale(...)` is also set).
    pub fn height(mut self, height: Pixels) -> Self {
        self.custom_height = Some(height);
        self
    }

    /// Override active range fill, thumb border, and focus halo tint.
    pub fn accent_color(mut self, color: impl Into<Hsla>) -> Self {
        self.accent_color = Some(color.into());
        self
    }

    /// Override background pill track fill.
    pub fn track_color(mut self, color: impl Into<Hsla>) -> Self {
        self.track_color = Some(color.into());
        self
    }

    /// Override circular thumb interior fill.
    pub fn thumb_fill(mut self, color: impl Into<Hsla>) -> Self {
        self.thumb_fill = Some(color.into());
        self
    }

    pub fn on_change(mut self, handler: impl Fn(f32, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Arc::new(handler));
        self
    }
}

impl Styled for Slider {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Sizable for Slider {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.scale = match size {
            ControlSize::Xs => 0.78,
            ControlSize::Sm => 0.88,
            ControlSize::Md => 1.0,
            ControlSize::Lg => 1.18,
        };
        self
    }
}

impl Disableable for Slider {
    fn with_disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}
