use gpui::Hsla;

/// 12 curated Tailwind / `shadcn/ui` v4 preset swatches (`(name, #RRGGBB)`).
pub const COLOR_PRESETS: [(&str, &str); 12] = [
    ("Zinc", "#71717A"),
    ("Red", "#EF4444"),
    ("Orange", "#F97316"),
    ("Amber", "#F59E0B"),
    ("Emerald", "#10B981"),
    ("Teal", "#14B8A6"),
    ("Cyan", "#06B6D4"),
    ("Sky", "#0EA5E9"),
    ("Blue", "#3B82F6"),
    ("Indigo", "#6366F1"),
    ("Violet", "#8B5CF6"),
    ("Rose", "#F43F5E"),
];

/// Normalized HSLA color value (`h`, `s`, `l`, `a` in `0.0..=1.0`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorValue {
    pub h: f32,
    pub s: f32,
    pub l: f32,
    pub a: f32,
}

impl Default for ColorValue {
    fn default() -> Self {
        Self::from_hex("#3B82F6").unwrap_or(Self {
            h: 0.60,
            s: 0.91,
            l: 0.60,
            a: 1.0,
        })
    }
}

impl From<ColorValue> for Hsla {
    fn from(value: ColorValue) -> Self {
        Hsla {
            h: value.h.clamp(0.0, 1.0),
            s: value.s.clamp(0.0, 1.0),
            l: value.l.clamp(0.0, 1.0),
            a: value.a.clamp(0.0, 1.0),
        }
    }
}

impl ColorValue {
    pub const fn new(h: f32, s: f32, l: f32, a: f32) -> Self {
        Self { h, s, l, a }
    }

    /// Convert to `gpui::Hsla` using normalized struct channels.
    pub fn to_hsla (self) -> Hsla {
        Hsla {
            h: self.h,
            s: self.s,
            l: self.l,
            a: self.a,
        }
    }

    /// Parse `#RGB`, `#RRGGBB`, or `#RRGGBBAA` (with or without leading `#`).
    pub fn from_hex(hex: &str) -> Option<Self> {
        let raw = hex.trim().strip_prefix('#').unwrap_or(hex.trim());
        let (r, g, b, a) = match raw.len() {
            3 => {
                let r = u8::from_str_radix(&raw[0..1], 16).ok()? * 17;
                let g = u8::from_str_radix(&raw[1..2], 16).ok()? * 17;
                let b = u8::from_str_radix(&raw[2..3], 16).ok()? * 17;
                (r, g, b, 255_u8)
            }
            6 => {
                let r = u8::from_str_radix(&raw[0..2], 16).ok()?;
                let g = u8::from_str_radix(&raw[2..4], 16).ok()?;
                let b = u8::from_str_radix(&raw[4..6], 16).ok()?;
                (r, g, b, 255_u8)
            }
            8 => {
                let r = u8::from_str_radix(&raw[0..2], 16).ok()?;
                let g = u8::from_str_radix(&raw[2..4], 16).ok()?;
                let b = u8::from_str_radix(&raw[4..6], 16).ok()?;
                let a = u8::from_str_radix(&raw[6..8], 16).ok()?;
                (r, g, b, a)
            }
            _ => return None,
        };

        let rf = f32::from(r) / 255.0;
        let gf = f32::from(g) / 255.0;
        let bf = f32::from(b) / 255.0;
        let max_c = rf.max(gf).max(bf);
        let min_c = rf.min(gf).min(bf);
        let delta = max_c - min_c;
        let l = (max_c + min_c) * 0.5;

        let (h, s) = if delta <= 1e-6 {
            (0.0, 0.0)
        } else {
            let s = (delta / (1.0 - (2.0 * l - 1.0).abs())).clamp(0.0, 1.0);
            let h6 = if (max_c - rf).abs() <= 1e-6 {
                ((gf - bf) / delta).rem_euclid(6.0)
            } else if (max_c - gf).abs() <= 1e-6 {
                ((bf - rf) / delta) + 2.0
            } else {
                ((rf - gf) / delta) + 4.0
            };
            ((h6 / 6.0).clamp(0.0, 1.0), s)
        };

        Some(Self {
            h,
            s,
            l,
            a: (f32::from(a) / 255.0).clamp(0.0, 1.0),
        })
    }

    /// Format as uppercase `#RRGGBB`.
    pub fn to_hex(self) -> String {
        let s = self.s.clamp(0.0, 1.0);
        let l = self.l.clamp(0.0, 1.0);
        let h = if self.h >= 1.0 {
            0.0
        } else {
            self.h.rem_euclid(1.0)
        };
        let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
        let h6 = h * 6.0;
        let x = c * (1.0 - (h6.rem_euclid(2.0) - 1.0).abs());
        let m = l - c * 0.5;

        let (r1, g1, b1) = if h6 < 1.0 {
            (c, x, 0.0)
        } else if h6 < 2.0 {
            (x, c, 0.0)
        } else if h6 < 3.0 {
            (0.0, c, x)
        } else if h6 < 4.0 {
            (0.0, x, c)
        } else if h6 < 5.0 {
            (x, 0.0, c)
        } else {
            (c, 0.0, x)
        };

        let r = ((r1 + m).clamp(0.0, 1.0) * 255.0).round() as u8;
        let g = ((g1 + m).clamp(0.0, 1.0) * 255.0).round() as u8;
        let b = ((b1 + m).clamp(0.0, 1.0) * 255.0).round() as u8;
        format!("#{r:02X}{g:02X}{b:02X}")
    }

    /// Return the 12 curated Tailwind/shadcn preset swatches.
    pub fn presets() -> Vec<(&'static str, ColorValue)> {
        COLOR_PRESETS
            .iter()
            .filter_map(|(name, hex)| Self::from_hex(hex).map(|c| (*name, c)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_roundtrip_across_presets_and_extremes() {
        for (_name, hex) in COLOR_PRESETS {
            let parsed = ColorValue::from_hex(hex).expect("valid preset hex");
            assert_eq!(parsed.to_hex(), hex);
        }
        for sample in ["#000000", "#FFFFFF", "#FF0055", "#38BDF8", "#1E293B"] {
            let parsed = ColorValue::from_hex(sample).expect("valid hex");
            assert_eq!(parsed.to_hex(), sample);
        }
        let short = ColorValue::from_hex("#F80").expect("3-digit hex");
        assert_eq!(short.to_hex(), "#FF8800");
        assert!(ColorValue::from_hex("not-a-hex").is_none());

        let with_alpha = ColorValue::from_hex("#3B82F680").expect("8-digit hex");
        let converted = with_alpha.to_hsla ();
        assert!((converted.a - (128.0 / 255.0)).abs() < 1e-3);
    }
}
