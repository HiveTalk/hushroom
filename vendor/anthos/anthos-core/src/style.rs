//! Styling helpers that translate recurring shadcn/Tailwind class lists
//! with halved-sigma GPUI box-shadow calibration matching `gpui-kit`.

use gpui::{point, px, BoxShadow, FocusHandle, Hsla, Pixels, StyleRefinement, Styled, Window};
use refineable::Refineable as _;

use crate::Theme;

/// Applies a [`StyleRefinement`] suffix onto any [`Styled`] element after component defaults.
#[inline]
pub fn refine_style<E: Styled>(mut el: E, extra: &StyleRefinement) -> E {
    el.style().refine(extra);
    el
}

/// Compute the concentric inner corner radius for a flush child inside a `1px`-bordered
/// parent with outer radius `outer`: `max(outer - 1px, 0px)`.
pub fn inner_radius(outer: Pixels) -> Pixels {
    px((f32::from(outer) - 1.0).max(0.0))
}

/// True only when `focus` holds window focus AND the user's most recent interaction
/// was keyboard navigation (`Tab`, arrows, shortcuts), matching CSS `:focus-visible`.
pub fn is_focus_visible(focus: &FocusHandle, window: &Window) -> bool {
    focus.is_focused(window) && window.last_input_was_keyboard()
}

/// `shadow-xs`: calibrated for GPUI's gaussian shader (`sigma = CSS blur / 2`).
pub fn shadow_xs() -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: Hsla { h: 0.0, s: 0.0, l: 0.0, a: 0.05 },
        offset: point(px(0.0), px(1.0)),
        blur_radius: px(1.0),
        spread_radius: px(0.0),
        inset: false,
    }]
}

/// `shadow-sm`: calibrated two-layer elevation for raised cards & segmented pills.
pub fn raised_shadow() -> Vec<BoxShadow> {
    let ink = Hsla { h: 0.0, s: 0.0, l: 0.0, a: 0.10 };
    vec![
        BoxShadow {
            color: ink,
            offset: point(px(0.0), px(1.0)),
            blur_radius: px(1.5),
            spread_radius: px(0.0),
            inset: false,
        },
        BoxShadow {
            color: ink,
            offset: point(px(0.0), px(1.0)),
            blur_radius: px(1.0),
            spread_radius: px(-1.0),
            inset: false,
        },
    ]
}

/// `ring-1 + shadow-md`: shadcn/ui popup surface shadow with translucent 1px hairline ring
/// and halved-sigma Gaussian blur radii.
pub fn popover_shadow(ring: Hsla, strength: f32) -> Vec<BoxShadow> {
    let strength = strength.clamp(0.0, 1.0);
    let ink = Hsla {
        h: 0.0,
        s: 0.0,
        l: 0.0,
        a: 0.10 * strength,
    };
    vec![
        BoxShadow {
            color: ring.opacity(ring.a * strength),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(0.0),
            spread_radius: px(1.0),
            inset: false,
        },
        BoxShadow {
            color: ink,
            offset: point(px(0.0), px(4.0)),
            blur_radius: px(3.0),
            spread_radius: px(-1.0),
            inset: false,
        },
        BoxShadow {
            color: ink,
            offset: point(px(0.0), px(2.0)),
            blur_radius: px(2.0),
            spread_radius: px(-2.0),
            inset: false,
        },
    ]
}

/// `shadow-lg`: calibrated high elevation for dialogs, drawers, sheets, and toasts.
pub fn modal_shadow(strength: f32) -> Vec<BoxShadow> {
    let ink = Hsla {
        h: 0.0,
        s: 0.0,
        l: 0.0,
        a: 0.10 * strength.clamp(0.0, 1.0),
    };
    vec![
        BoxShadow {
            color: ink,
            offset: point(px(0.0), px(10.0)),
            blur_radius: px(7.5),
            spread_radius: px(-3.0),
            inset: false,
        },
        BoxShadow {
            color: ink,
            offset: point(px(0.0), px(4.0)),
            blur_radius: px(3.0),
            spread_radius: px(-4.0),
            inset: false,
        },
    ]
}

/// `ring-[3px] ring-<color>`: drawn as a zero-blur spread shadow (no layout cost).
pub fn ring_shadow(color: Hsla, width: f32) -> BoxShadow {
    BoxShadow {
        color,
        offset: point(px(0.0), px(0.0)),
        blur_radius: px(0.0),
        spread_radius: px(width),
        inset: false,
    }
}

pub trait StyledExt: Styled + Sized {
    /// `focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50`
    fn focus_ring(self, theme: &Theme, visible: bool) -> Self {
        if visible {
            self.border_color(theme.ring)
                .shadow(vec![ring_shadow(theme.ring.opacity(0.5), 3.0)])
        } else {
            self
        }
    }

    /// `focus-visible:ring-destructive/20 dark:focus-visible:ring-destructive/40`
    fn destructive_focus_ring(self, theme: &Theme, visible: bool) -> Self {
        if visible {
            let alpha = if theme.is_dark { 0.4 } else { 0.2 };
            self.border_color(theme.destructive)
                .shadow(vec![ring_shadow(theme.destructive.opacity(alpha), 3.0)])
        } else {
            self
        }
    }

    /// `aria-invalid:border-destructive aria-invalid:ring-destructive/20` (`/40` in dark)
    fn invalid_ring(self, theme: &Theme, invalid: bool) -> Self {
        if invalid {
            let alpha = if theme.is_dark { 0.4 } else { 0.2 };
            self.border_color(theme.destructive)
                .shadow(vec![ring_shadow(theme.destructive.opacity(alpha), 3.0)])
        } else {
            self
        }
    }

    /// Apply calibrated `shadow-xs` elevation.
    fn elevation_xs(self) -> Self {
        self.shadow(shadow_xs())
    }

    /// Apply calibrated `shadow-sm` elevation.
    fn elevation_sm(self) -> Self {
        self.shadow(raised_shadow())
    }

    /// Apply calibrated `ring-1 + shadow-md` popover elevation.
    fn elevation_md(self, theme: &Theme) -> Self {
        self.shadow(popover_shadow(theme.foreground.opacity(0.10), 1.0))
    }

    /// Apply calibrated `shadow-lg` modal/toast/sheet elevation.
    fn elevation_lg(self) -> Self {
        self.shadow(modal_shadow(1.0))
    }

    /// Round as a pill or circle unless `RadiusPreset::Sharp` (`radius == 0`) squares corners.
    fn rounded_pill(self, theme: &Theme) -> Self {
        self.rounded(theme.radius_full())
    }

    /// `bg-popover text-popover-foreground rounded-md` with translucent hairline ring & `shadow-md`.
    fn surface_popover(self, theme: &Theme) -> Self {
        self.bg(theme.popover)
            .text_color(theme.popover_foreground)
            .border_1()
            .border_color(theme.border)
            .rounded(theme.radius_md())
            .elevation_md(theme)
    }

    /// `bg-card text-card-foreground border rounded-xl` with calibrated `shadow-sm`.
    fn surface_card(self, theme: &Theme) -> Self {
        self.bg(theme.card)
            .text_color(theme.card_foreground)
            .border_1()
            .border_color(theme.border)
            .rounded(theme.radius_xl())
            .elevation_sm()
    }

    /// `disabled:opacity-50`
    fn disabled_style(self, disabled: bool) -> Self {
        if disabled { self.opacity(0.5) } else { self }
    }

    /// Concentric inner radius on all four corners (`max(outer - 1px, 0px)`).
    fn rounded_inner(self, outer_radius: Pixels) -> Self {
        self.rounded(inner_radius(outer_radius))
    }

    /// Concentric inner radius on top-left and top-right corners (`max(outer - 1px, 0px)`).
    fn rounded_t_inner(self, outer_radius: Pixels) -> Self {
        self.rounded_t(inner_radius(outer_radius))
    }

    /// Concentric inner radius on bottom-left and bottom-right corners (`max(outer - 1px, 0px)`).
    fn rounded_b_inner(self, outer_radius: Pixels) -> Self {
        self.rounded_b(inner_radius(outer_radius))
    }

    /// Concentric inner radius on top-left and bottom-left corners (`max(outer - 1px, 0px)`).
    fn rounded_l_inner(self, outer_radius: Pixels) -> Self {
        let r = inner_radius(outer_radius);
        self.rounded_tl(r).rounded_bl(r)
    }

    /// Concentric inner radius on top-right and bottom-right corners (`max(outer - 1px, 0px)`).
    fn rounded_r_inner(self, outer_radius: Pixels) -> Self {
        let r = inner_radius(outer_radius);
        self.rounded_tr(r).rounded_br(r)
    }

    /// Standard bounded horizontal flex container (`w-full min-w-0 flex items-center`).
    fn flex_row_bounded(self) -> Self {
        self.w_full().min_w_0().flex().items_center()
    }

    /// Standard bounded vertical flex child (`flex-1 min-w-0 flex flex-col`).
    fn flex_col_bounded(self) -> Self {
        self.flex_1().min_w_0().flex().flex_col()
    }
}

impl<T: Styled + Sized> StyledExt for T {}
