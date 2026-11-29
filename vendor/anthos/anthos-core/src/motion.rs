//! Motion tokens shared by every animated component.
//!
//! Rule: animations must only re-run prepaint/paint (`with_animation`,
//! `request_animation_frame` inside an element). Never notify a view per frame.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

static REDUCED_MOTION: AtomicBool = AtomicBool::new(false);

/// Globally collapse animation durations to zero (accessibility setting).
pub fn set_reduced_motion(reduced: bool) {
    REDUCED_MOTION.store(reduced, Ordering::Relaxed);
}

pub fn reduced_motion() -> bool {
    REDUCED_MOTION.load(Ordering::Relaxed)
}

fn scaled(ms: u64) -> Duration {
    if reduced_motion() { Duration::from_millis(1) } else { Duration::from_millis(ms) }
}

/// Hover / color transitions.
pub fn fast() -> Duration {
    scaled(100)
}
/// `animate-in fade-in-0 zoom-in-95` (popover, select, menus, tooltip).
pub fn normal() -> Duration {
    scaled(150)
}
/// Switch thumb + track glide (`shadcn/ui` v4 `transition-all` ~175ms).
pub fn switch_toggle() -> Duration {
    scaled(175)
}
/// Dialog / sheet `duration-200`.
pub fn dialog() -> Duration {
    scaled(200)
}
/// Accordion / collapsible height.
pub fn collapse() -> Duration {
    scaled(200)
}
/// Sheet / drawer slide (`duration-300` open).
pub fn slide() -> Duration {
    scaled(300)
}

/// Cubic ease-out, `1 - (1 - t)^3`.
pub fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

/// Smooth cubic ease-in-out matching Tailwind `cubic-bezier(0.4, 0, 0.2, 1)` feel.
pub fn ease_in_out_cubic(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    if x < 0.5 {
        4.0 * x * x * x
    } else {
        let inv = -2.0 * x + 2.0;
        1.0 - (inv * inv * inv) * 0.5
    }
}

/// Linear interpolation helper.
pub fn lerp(from: f32, to: f32, t: f32) -> f32 {
    from + (to - from) * t
}

/// Interpolate two [`gpui::Hsla`] colors in RGBA space so neutral-to-chromatic transitions
/// never sweep across unrelated rainbow hues.
pub fn lerp_color(from: gpui::Hsla, to: gpui::Hsla, t: f32) -> gpui::Hsla {
    let k = t.clamp(0.0, 1.0);
    let a = gpui::Rgba::from(from);
    let b = gpui::Rgba::from(to);
    gpui::Rgba {
        r: lerp(a.r, b.r, k),
        g: lerp(a.g, b.g, k),
        b: lerp(a.b, b.b, k),
        a: lerp(a.a, b.a, k),
    }
    .into()
}
