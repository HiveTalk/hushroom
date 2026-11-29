use gpui::{px, SharedString};

use super::{
    curated::curated_spec, hex, white, Appearance, BaseColor, StyleProfile, SyntaxTheme, Theme,
};

impl Theme {
    pub fn new(base: BaseColor, appearance: Appearance) -> Self {
        let chart = base.chart_palette(appearance);
        let syntax = SyntaxTheme::for_palette(base, appearance);
        let font_sans: SharedString = "Inter".into();
        let font_mono: SharedString = "JetBrains Mono".into();
        let is_dark = matches!(appearance, Appearance::Dark);
        let profile = StyleProfile::default();

        if let Some(cs) = curated_spec(base, appearance) {
            return Self {
                is_dark,
                base,
                profile,
                background: hex(cs.bg),
                foreground: hex(cs.fg),
                card: hex(cs.card),
                card_foreground: hex(cs.fg),
                popover: hex(cs.card),
                popover_foreground: hex(cs.fg),
                primary: hex(cs.primary),
                primary_foreground: hex(cs.primary_fg),
                secondary: hex(cs.secondary),
                secondary_foreground: hex(cs.fg),
                muted: hex(cs.secondary),
                muted_foreground: hex(cs.muted_fg),
                accent: hex(cs.accent),
                accent_foreground: hex(cs.fg),
                destructive: hex(cs.destructive),
                destructive_foreground: hex(0xffffff),
                border: hex(cs.border),
                input: hex(cs.input),
                ring: hex(cs.ring),
                chart,
                syntax,
                sidebar: hex(cs.sidebar),
                sidebar_foreground: hex(cs.fg),
                sidebar_primary: hex(cs.primary),
                sidebar_primary_foreground: hex(cs.primary_fg),
                sidebar_accent: hex(cs.accent),
                sidebar_accent_foreground: hex(cs.fg),
                sidebar_border: hex(cs.border),
                sidebar_ring: hex(cs.ring),
                radius: px(10.0),
                font_sans,
                font_mono,
            };
        }

        let p = base.shadcn_ramp();
        let s = |i: usize| hex(p[i]);
        let (c50, c100, c200, c400, c500, c800, c900, c950) =
            (s(0), s(1), s(2), s(4), s(5), s(8), s(9), s(10));

        match appearance {
            Appearance::Light => Self {
                is_dark: false,
                base,
                profile,
                background: hex(0xffffff),
                foreground: c950,
                card: hex(0xffffff),
                card_foreground: c950,
                popover: hex(0xffffff),
                popover_foreground: c950,
                primary: c900,
                primary_foreground: c50,
                secondary: c100,
                secondary_foreground: c900,
                muted: c100,
                muted_foreground: c500,
                accent: c100,
                accent_foreground: c900,
                destructive: hex(0xe7000b),
                destructive_foreground: hex(0xffffff),
                border: c200,
                input: c200,
                ring: c400,
                chart,
                syntax,
                sidebar: c50,
                sidebar_foreground: c950,
                sidebar_primary: c900,
                sidebar_primary_foreground: c50,
                sidebar_accent: c100,
                sidebar_accent_foreground: c900,
                sidebar_border: c200,
                sidebar_ring: c400,
                radius: px(10.0),
                font_sans,
                font_mono,
            },
            Appearance::Dark => Self {
                is_dark: true,
                base,
                profile,
                background: c950,
                foreground: c50,
                card: c900,
                card_foreground: c50,
                popover: c900,
                popover_foreground: c50,
                primary: c200,
                primary_foreground: c900,
                secondary: c800,
                secondary_foreground: c50,
                muted: c800,
                muted_foreground: c400,
                accent: c800,
                accent_foreground: c50,
                destructive: hex(0xff6467),
                destructive_foreground: hex(0xffffff),
                border: white(0.10),
                input: white(0.15),
                ring: c500,
                chart,
                syntax,
                sidebar: c900,
                sidebar_foreground: c50,
                sidebar_primary: chart[0],
                sidebar_primary_foreground: c950,
                sidebar_accent: c800,
                sidebar_accent_foreground: c50,
                sidebar_border: white(0.10),
                sidebar_ring: c500,
                radius: px(10.0),
                font_sans,
                font_mono,
            },
        }
    }

    pub fn dark() -> Self {
        Self::new(BaseColor::Zinc, Appearance::Dark)
    }

    pub fn light() -> Self {
        Self::new(BaseColor::Zinc, Appearance::Light)
    }

    /// Generates a cohesive, WCAG AA (>= 4.5:1 text contrast) [`Theme`] from arbitrary
    /// `primary_hex` and `neutral_hex` seed colors (e.g. `"#3b82f6"`, `"#71717a"`).
    pub fn from_seed(primary_hex: &str, neutral_hex: &str, appearance: Appearance) -> Self {
        let primary_seed = parse_hex_color(primary_hex).unwrap_or_else(|| hex(0x2563eb));
        let neutral_seed = parse_hex_color(neutral_hex).unwrap_or_else(|| hex(0x71717a));
        let is_dark = matches!(appearance, Appearance::Dark);
        let neutral_s = neutral_seed.s.clamp(0.0, 0.14);
        let neutral_h = neutral_seed.h;

        let hsla = |h: f32, s: f32, l: f32, a: f32| gpui::Hsla {
            h: h.rem_euclid(1.0),
            s: s.clamp(0.0, 1.0),
            l: l.clamp(0.0, 1.0),
            a: a.clamp(0.0, 1.0),
        };

        let (background, card, popover, secondary, muted, accent, sidebar, border, input) =
            if is_dark {
                (
                    hsla(neutral_h, neutral_s, 0.075, 1.0),
                    hsla(neutral_h, neutral_s, 0.105, 1.0),
                    hsla(neutral_h, neutral_s, 0.115, 1.0),
                    hsla(neutral_h, neutral_s, 0.17, 1.0),
                    hsla(neutral_h, neutral_s, 0.16, 1.0),
                    hsla(neutral_h, (neutral_s + 0.03).min(0.18), 0.18, 1.0),
                    hsla(neutral_h, neutral_s, 0.095, 1.0),
                    hsla(neutral_h, neutral_s, 1.0, 0.12),
                    hsla(neutral_h, neutral_s, 1.0, 0.16),
                )
            } else {
                (
                    hsla(neutral_h, neutral_s * 0.5, 0.985, 1.0),
                    hsla(neutral_h, neutral_s * 0.35, 0.995, 1.0),
                    hsla(neutral_h, neutral_s * 0.35, 0.995, 1.0),
                    hsla(neutral_h, neutral_s, 0.935, 1.0),
                    hsla(neutral_h, neutral_s, 0.94, 1.0),
                    hsla(neutral_h, (neutral_s + 0.02).min(0.16), 0.925, 1.0),
                    hsla(neutral_h, neutral_s * 0.7, 0.965, 1.0),
                    hsla(neutral_h, neutral_s, 0.85, 1.0),
                    hsla(neutral_h, neutral_s, 0.83, 1.0),
                )
            };

        let raw_fg = if is_dark {
            hsla(neutral_h, neutral_s * 0.5, 0.955, 1.0)
        } else {
            hsla(neutral_h, neutral_s, 0.11, 1.0)
        };
        let foreground = ensure_contrast(raw_fg, background, 7.0);
        let card_foreground = ensure_contrast(raw_fg, card, 7.0);
        let popover_foreground = ensure_contrast(raw_fg, popover, 7.0);
        let secondary_foreground = ensure_contrast(raw_fg, secondary, 4.6);
        let accent_foreground = ensure_contrast(raw_fg, accent, 4.6);
        let sidebar_foreground = ensure_contrast(raw_fg, sidebar, 4.6);
        let sidebar_accent_foreground = ensure_contrast(raw_fg, accent, 4.6);

        let raw_muted_fg = if is_dark {
            hsla(neutral_h, neutral_s, 0.68, 1.0)
        } else {
            hsla(neutral_h, neutral_s, 0.42, 1.0)
        };
        // Guarantee >= 4.5:1 against background, card, and muted surfaces simultaneously.
        let muted_fg_bg = ensure_contrast(raw_muted_fg, background, 4.6);
        let muted_fg_card = ensure_contrast(muted_fg_bg, card, 4.6);
        let muted_foreground = ensure_contrast(muted_fg_card, muted, 4.6);

        let seed_primary = hsla(
            primary_seed.h,
            primary_seed.s.max(0.15),
            if is_dark {
                primary_seed.l.clamp(0.45, 0.72)
            } else {
                primary_seed.l.clamp(0.32, 0.55)
            },
            1.0,
        );
        let light_ink = hsla(neutral_h, 0.04, 0.985, 1.0);
        let dark_ink = hsla(neutral_h, 0.08, 0.08, 1.0);
        let (primary, primary_foreground) = pick_accessible_pair(seed_primary, light_ink, dark_ink, 4.6);

        let raw_destructive = if is_dark {
            hsla(0.99, 0.85, 0.62, 1.0)
        } else {
            hsla(0.99, 0.88, 0.45, 1.0)
        };
        let (destructive, destructive_foreground) =
            pick_accessible_pair(raw_destructive, light_ink, dark_ink, 4.6);

        let ring = primary;
        let chart = [
            primary,
            hsla(primary.h + 0.14, primary.s.clamp(0.45, 0.85), if is_dark { 0.62 } else { 0.46 }, 1.0),
            hsla(primary.h + 0.30, primary.s.clamp(0.45, 0.85), if is_dark { 0.65 } else { 0.48 }, 1.0),
            hsla(primary.h + 0.52, primary.s.clamp(0.45, 0.85), if is_dark { 0.64 } else { 0.45 }, 1.0),
            hsla(primary.h + 0.72, primary.s.clamp(0.45, 0.85), if is_dark { 0.60 } else { 0.42 }, 1.0),
        ];

        Self {
            is_dark,
            base: BaseColor::Zinc,
            profile: StyleProfile::default(),
            background,
            foreground,
            card,
            card_foreground,
            popover,
            popover_foreground,
            primary,
            primary_foreground,
            secondary,
            secondary_foreground,
            muted,
            muted_foreground,
            accent,
            accent_foreground,
            destructive,
            destructive_foreground,
            border,
            input,
            ring,
            chart,
            syntax: SyntaxTheme::for_palette(BaseColor::Zinc, appearance),
            sidebar,
            sidebar_foreground,
            sidebar_primary: primary,
            sidebar_primary_foreground: primary_foreground,
            sidebar_accent: accent,
            sidebar_accent_foreground,
            sidebar_border: border,
            sidebar_ring: ring,
            radius: px(10.0),
            font_sans: "Inter".into(),
            font_mono: "JetBrains Mono".into(),
        }
    }
}

/// Parses `#RRGGBB`, `RRGGBB`, `#RRGGBBAA`, or `#RGB` into [`gpui::Hsla`].
pub fn parse_hex_color(raw: &str) -> Option<gpui::Hsla> {
    let s = raw.trim().strip_prefix('#').unwrap_or(raw.trim());
    let rgb_u32 = match s.len() {
        3 => {
            let mut full = String::with_capacity(6);
            for ch in s.chars() {
                full.push(ch);
                full.push(ch);
            }
            u32::from_str_radix(&full, 16).ok()?
        }
        6 => u32::from_str_radix(s, 16).ok()?,
        8 => {
            let v = u32::from_str_radix(s, 16).ok()?;
            v >> 8
        }
        _ => return None,
    };
    Some(hex(rgb_u32))
}

/// WCAG 2.1 relative luminance (`0.0..=1.0`) for an [`gpui::Hsla`] color.
pub fn relative_luminance(color: gpui::Hsla) -> f32 {
    let rgba = gpui::Rgba::from(color);
    let lin = |c: f32| {
        let c = c.clamp(0.0, 1.0);
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(rgba.r) + 0.7152 * lin(rgba.g) + 0.0722 * lin(rgba.b)
}

/// WCAG 2.1 contrast ratio (`1.0..=21.0`) between foreground `fg` (composited over `bg`) and `bg`.
pub fn wcag_contrast(fg: gpui::Hsla, bg: gpui::Hsla) -> f32 {
    let bg_rgb = gpui::Rgba::from(bg);
    let fg_rgb = gpui::Rgba::from(fg);
    let a = fg.a.clamp(0.0, 1.0);
    let comp = gpui::Rgba {
        r: fg_rgb.r * a + bg_rgb.r * (1.0 - a),
        g: fg_rgb.g * a + bg_rgb.g * (1.0 - a),
        b: fg_rgb.b * a + bg_rgb.b * (1.0 - a),
        a: 1.0,
    };
    let l1 = relative_luminance(comp.into());
    let l2 = relative_luminance(bg);
    (l1.max(l2) + 0.05) / (l1.min(l2) + 0.05)
}

fn ensure_contrast(fg: gpui::Hsla, bg: gpui::Hsla, min_ratio: f32) -> gpui::Hsla {
    if wcag_contrast(fg, bg) >= min_ratio {
        return fg;
    }
    let bg_is_light = relative_luminance(bg) > 0.179;
    let mut lo = if bg_is_light { 0.0 } else { fg.l };
    let mut hi = if bg_is_light { fg.l } else { 1.0 };
    let mut best = if bg_is_light {
        gpui::Hsla { l: 0.0, ..fg }
    } else {
        gpui::Hsla { l: 1.0, ..fg }
    };
    for _ in 0..24 {
        let mid = (lo + hi) * 0.5;
        let cand = gpui::Hsla { l: mid, ..fg };
        if wcag_contrast(cand, bg) >= min_ratio {
            best = cand;
            if bg_is_light {
                lo = mid;
            } else {
                hi = mid;
            }
        } else if bg_is_light {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    if wcag_contrast(best, bg) >= min_ratio {
        best
    } else if bg_is_light {
        gpui::Hsla { h: 0.0, s: 0.0, l: 0.0, a: 1.0 }
    } else {
        gpui::Hsla { h: 0.0, s: 0.0, l: 1.0, a: 1.0 }
    }
}

fn pick_accessible_pair(
    fill: gpui::Hsla,
    light_fg: gpui::Hsla,
    dark_fg: gpui::Hsla,
    min_ratio: f32,
) -> (gpui::Hsla, gpui::Hsla) {
    let c_light = wcag_contrast(light_fg, fill);
    let c_dark = wcag_contrast(dark_fg, fill);
    let (fg, darken_fill) = if c_light >= c_dark {
        (light_fg, true)
    } else {
        (dark_fg, false)
    };
    if wcag_contrast(fg, fill) >= min_ratio {
        return (fill, fg);
    }
    // Nudge fill lightness just enough to hit `min_ratio` against the chosen ink.
    let mut lo = if darken_fill { 0.0 } else { fill.l };
    let mut hi = if darken_fill { fill.l } else { 1.0 };
    let mut best = fill;
    for _ in 0..24 {
        let mid = (lo + hi) * 0.5;
        let cand = gpui::Hsla { l: mid, ..fill };
        if wcag_contrast(fg, cand) >= min_ratio {
            best = cand;
            if darken_fill {
                lo = mid;
            } else {
                hi = mid;
            }
        } else if darken_fill {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    if wcag_contrast(fg, best) >= min_ratio {
        (best, fg)
    } else {
        let fallback_fg = ensure_contrast(fg, fill, min_ratio);
        (fill, fallback_fg)
    }
}
