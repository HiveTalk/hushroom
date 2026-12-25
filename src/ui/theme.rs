//! Hushroom's 14 built-in color palettes, JSON custom themes (`layout.json` compatible),
//! full 12-palette Anthos Handbook `BaseColor` integration (Light & Dark), and GPUI
//! `Theme` + `GlobalAppSettings` + `HushroomPalette` global synchronization.

use kit::core::{
    Appearance, BaseColor, GlobalAppSettings, RadiusPreset, StyleProfile, Theme as AnthosTheme,
    ThemeMode,
};
use gpui::{
    AbsoluteLength, App, DefiniteLength, Global, Hsla, SharedString, px, rems, rgb, rgba,
};

use super::hushroom_theme::{self, HUSHROOM, HUSHROOM_LIGHT};
use super::layout_prefs::{AnthosBaseChoice, Layout};

/// All color tokens defining Hushroom's 4-tier layered surface architecture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HushroomPalette {
    pub dark: bool,
    pub rail: Hsla,
    pub sidebar: Hsla,
    pub panel: Hsla,
    pub chat: Hsla,
    pub stage: Hsla,
    pub raised: Hsla,
    pub field: Hsla,
    pub sunken: Hsla,
    pub hover: Hsla,
    pub active: Hsla,
    pub row_hover: Hsla,
    pub line: Hsla,
    pub outline: Hsla,
    pub outline_chat: Hsla,
    pub outline_field: Hsla,
    pub edge: Hsla,
    pub text: Hsla,
    pub secondary: Hsla,
    pub muted: Hsla,
    pub faint: Hsla,
    pub accent: Hsla,
    pub accent_hover: Hsla,
    pub on_accent: Hsla,
    pub accent_soft: Hsla,
    pub danger: Hsla,
    pub danger_hover: Hsla,
    pub on_danger: Hsla,
    pub live: Hsla,
    pub loud: Hsla,
    pub link: Hsla,
    pub button_default: Hsla,
    pub button_default_hover: Hsla,
    pub overlay: Hsla,
    pub shimmer: Hsla,
    pub reply_spine: Hsla,
    pub tooltip: Hsla,
    pub avatar: Hsla,
    /// The active [`StyleProfile`], baked in by [`Self::with_style_profile`] so
    /// views can scale radii and leading without carrying the theme around.
    /// Not a color token — `palette_tokens!` does not list it and themes do
    /// not persist it.
    pub style_profile: StyleProfile,
}

impl Global for HushroomPalette {}

/// Multiplies a length by a profile factor, keeping `Rems` as `Rems` so
/// window zoom (`rem_size`) still applies and `Fraction` passes through.
fn scale_definite(length: DefiniteLength, factor: f32) -> DefiniteLength {
    match length {
        DefiniteLength::Absolute(AbsoluteLength::Pixels(p)) => px(f32::from(p) * factor).into(),
        DefiniteLength::Absolute(AbsoluteLength::Rems(r)) => rems(r.0 * factor).into(),
        fraction @ DefiniteLength::Fraction(_) => fraction,
    }
}

/// Names every color of a [`HushroomPalette`] by its field name, so a saved
/// custom theme keeps all of them and not only the six the editor shows.
macro_rules! palette_tokens {
    ($($field:ident),* $(,)?) => {
        impl HushroomPalette {
            pub const TOKEN_NAMES: &'static [&'static str] = &[$(stringify!($field)),*];

            pub fn token(&self, name: &str) -> Option<Hsla> {
                match name {
                    $(stringify!($field) => Some(self.$field),)*
                    _ => None,
                }
            }

            pub fn token_mut(&mut self, name: &str) -> Option<&mut Hsla> {
                match name {
                    $(stringify!($field) => Some(&mut self.$field),)*
                    _ => None,
                }
            }
        }
    };
}

palette_tokens!(
    rail, sidebar, panel, chat, stage, raised, field, sunken, hover, active, row_hover, line,
    outline, outline_chat, outline_field, edge, text, secondary, muted, faint, accent,
    accent_hover, on_accent, accent_soft, danger, danger_hover, on_danger, live, loud, link,
    button_default, button_default_hover, overlay, shimmer, reply_spine, tooltip, avatar,
);

impl Default for HushroomPalette {
    fn default() -> Self {
        DEFAULT.palette
    }
}

/// Active client chrome & message presentation style.
/// - `Hushroom`: Full-width stream rows (Cozy or Compact) with hover action toolbar.
/// - `Classic`: Anthos Handbook `Message` + `Bubble` card layout with aligned peer/self bubbles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ClientStyle {
    /// Saved as `yapfast`, the name `layout.json` has always used for it.
    #[default]
    #[serde(rename = "yapfast")]
    Hushroom,
    Classic,
}

#[derive(Clone, Copy, Debug)]
pub struct BuiltInTheme {
    pub id: &'static str,
    pub name: &'static str,
    pub palette: HushroomPalette,
}

pub(crate) const fn hex_rgb(v: u32) -> Hsla {
    let r = ((v >> 16) & 0xff) as f32 / 255.0;
    let g = ((v >> 8) & 0xff) as f32 / 255.0;
    let b = (v & 0xff) as f32 / 255.0;
    rgba_f32_to_hsla(r, g, b, 1.0)
}

pub(crate) const fn hex_rgba(v: u32) -> Hsla {
    let r = ((v >> 24) & 0xff) as f32 / 255.0;
    let g = ((v >> 16) & 0xff) as f32 / 255.0;
    let b = ((v >> 8) & 0xff) as f32 / 255.0;
    let a = (v & 0xff) as f32 / 255.0;
    rgba_f32_to_hsla(r, g, b, a)
}

const fn rgba_f32_to_hsla(r: f32, g: f32, b: f32, a: f32) -> Hsla {
    let max = if r > g {
        if r > b { r } else { b }
    } else if g > b {
        g
    } else {
        b
    };
    let min = if r < g {
        if r < b { r } else { b }
    } else if g < b {
        g
    } else {
        b
    };
    let l = (max + min) * 0.5;
    let d = max - min;
    if d == 0.0 {
        return Hsla { h: 0.0, s: 0.0, l, a };
    }
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let mut h = if max == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h /= 6.0;
    Hsla { h, s, l, a }
}

pub fn hsla_to_hex(color: Hsla) -> String {
    let rgba: gpui::Rgba = color.into();
    let r = (rgba.r.clamp(0.0, 1.0) * 255.0).round() as u8;
    let g = (rgba.g.clamp(0.0, 1.0) * 255.0).round() as u8;
    let b = (rgba.b.clamp(0.0, 1.0) * 255.0).round() as u8;
    let a = (rgba.a.clamp(0.0, 1.0) * 255.0).round() as u8;
    if a == 0xff {
        format!("#{r:02x}{g:02x}{b:02x}")
    } else {
        format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
    }
}

pub fn parse_hex(text: &str) -> Option<Hsla> {
    let digits = text.trim().strip_prefix('#')?;
    if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let val = u32::from_str_radix(digits, 16).ok()?;
    match digits.len() {
        3 => {
            let n = |s: u32| ((val >> s) & 0xf) * 0x11;
            Some(rgb((n(8) << 16) | (n(4) << 8) | n(0)).into())
        }
        6 => Some(rgb(val).into()),
        8 => Some(rgba(val).into()),
        _ => None,
    }
}

pub const YAP: BuiltInTheme = BuiltInTheme {
    id: "yap",
    name: "Yap",
    palette: HushroomPalette {
    style_profile: StyleProfile::Crisp,
        dark: true,
        rail: hex_rgb(0x111215),
        sidebar: hex_rgb(0x17181c),
        panel: hex_rgb(0x121316),
        chat: hex_rgb(0x1e1f24),
        stage: hex_rgb(0x1e1f24),
        raised: hex_rgb(0x26272e),
        field: hex_rgb(0x2a2b32),
        sunken: hex_rgb(0x0e0f12),
        hover: hex_rgb(0x222329),
        active: hex_rgb(0x2c2d35),
        row_hover: hex_rgb(0x1a1b20),
        line: hex_rgb(0x2c2d34),
        outline: hex_rgb(0x2c2d34),
        outline_chat: hex_rgb(0x2c2d34),
        outline_field: hex_rgb(0x2c2d34),
        edge: hex_rgb(0x0c0d0f),
        text: hex_rgb(0xeef0f4),
        secondary: hex_rgb(0xb5b8c1),
        muted: hex_rgb(0x8d919c),
        faint: hex_rgb(0x5c606a),
        accent: hex_rgb(0xffbf47),
        accent_hover: hex_rgb(0xffcd70),
        on_accent: hex_rgb(0x1d1607),
        accent_soft: hex_rgba(0xffbf4726),
        danger: hex_rgb(0xf0545e),
        danger_hover: hex_rgb(0xf46f77),
        on_danger: hex_rgb(0xffffff),
        live: hex_rgb(0x3ecf7e),
        loud: hex_rgb(0xff8c42),
        link: hex_rgb(0x64adf6),
        button_default: hex_rgb(0x33343c),
        button_default_hover: hex_rgb(0x3c3d46),
        overlay: hex_rgb(0xffffff),
        shimmer: hex_rgba(0xffffff10),
        reply_spine: hex_rgb(0x4a4c56),
        tooltip: hex_rgb(0x0b0c0e),
        avatar: hex_rgb(0x6b7280),
    },
};

pub const BONFIRE: BuiltInTheme = BuiltInTheme {
    id: "bonfire",
    name: "Bonfire",
    palette: HushroomPalette {
    style_profile: StyleProfile::Crisp,
        dark: true,
        rail: hex_rgb(0x121214),
        sidebar: hex_rgb(0x121214),
        panel: hex_rgb(0x202024),
        chat: hex_rgb(0x1a1a1e),
        stage: hex_rgb(0x1a1a1e),
        raised: hex_rgb(0x242429),
        field: hex_rgb(0x202024),
        sunken: hex_rgb(0x121214),
        hover: hex_rgb(0x222225),
        active: hex_rgb(0x2d2d30),
        row_hover: hex_rgb(0x242428),
        line: hex_rgb(0x38383f),
        outline: hex_rgb(0x222225),
        outline_chat: hex_rgb(0x29292d),
        outline_field: hex_rgb(0x27282b),
        edge: hex_rgb(0x303036),
        text: hex_rgb(0xefeff1),
        secondary: hex_rgb(0xabacb2),
        muted: hex_rgb(0x96979e),
        faint: hex_rgb(0x6c6f7c),
        accent: hex_rgb(0x5865f2),
        accent_hover: hex_rgb(0x4452bb),
        on_accent: hex_rgb(0xffffff),
        accent_soft: hex_rgba(0x5865f226),
        danger: hex_rgb(0xd22d39),
        danger_hover: hex_rgb(0xa9232e),
        on_danger: hex_rgb(0xffffff),
        live: hex_rgb(0x23a55a),
        loud: hex_rgb(0xf0b232),
        link: hex_rgb(0x4d96ee),
        button_default: hex_rgb(0x323237),
        button_default_hover: hex_rgb(0x36363c),
        overlay: hex_rgb(0xffffff),
        shimmer: hex_rgba(0xffffff10),
        reply_spine: hex_rgb(0x474851),
        tooltip: hex_rgb(0x242429),
        avatar: hex_rgb(0x5c5e66),
    },
};

pub const CATPPUCCIN_MOCHA: BuiltInTheme = BuiltInTheme {
    id: "catppuccin-mocha",
    name: "Catppuccin Mocha",
    palette: HushroomPalette {
    style_profile: StyleProfile::Crisp,
        dark: true,
        rail: hex_rgb(0x11111b),
        sidebar: hex_rgb(0x181825),
        panel: hex_rgb(0x11111b),
        chat: hex_rgb(0x1e1e2e),
        stage: hex_rgb(0x1e1e2e),
        raised: hex_rgb(0x313244),
        field: hex_rgb(0x313244),
        sunken: hex_rgb(0x11111b),
        hover: hex_rgb(0x282839),
        active: hex_rgb(0x45475a),
        row_hover: hex_rgb(0x1a1a29),
        line: hex_rgb(0x313244),
        outline: hex_rgb(0x313244),
        outline_chat: hex_rgb(0x313244),
        outline_field: hex_rgb(0x313244),
        edge: hex_rgb(0x11111b),
        text: hex_rgb(0xcdd6f4),
        secondary: hex_rgb(0xbac2de),
        muted: hex_rgb(0x9399b2),
        faint: hex_rgb(0x6c7086),
        accent: hex_rgb(0xcba6f7),
        accent_hover: hex_rgb(0xccb4f6),
        on_accent: hex_rgb(0x11111b),
        accent_soft: hex_rgba(0xcba6f726),
        danger: hex_rgb(0xf38ba8),
        danger_hover: hex_rgb(0xeba0ac),
        on_danger: hex_rgb(0x11111b),
        live: hex_rgb(0xa6e3a1),
        loud: hex_rgb(0xfab387),
        link: hex_rgb(0x89b4fa),
        button_default: hex_rgb(0x45475a),
        button_default_hover: hex_rgb(0x585b70),
        overlay: hex_rgb(0xffffff),
        shimmer: hex_rgba(0xffffff10),
        reply_spine: hex_rgb(0x585b70),
        tooltip: hex_rgb(0x11111b),
        avatar: hex_rgb(0x6c7086),
    },
};

pub const DRACULA: BuiltInTheme = BuiltInTheme {
    id: "dracula",
    name: "Dracula",
    palette: HushroomPalette {
    style_profile: StyleProfile::Crisp,
        dark: true,
        rail: hex_rgb(0x191a21),
        sidebar: hex_rgb(0x21222c),
        panel: hex_rgb(0x191a21),
        chat: hex_rgb(0x282a36),
        stage: hex_rgb(0x282a36),
        raised: hex_rgb(0x343746),
        field: hex_rgb(0x343746),
        sunken: hex_rgb(0x191a21),
        hover: hex_rgb(0x2e303e),
        active: hex_rgb(0x44475a),
        row_hover: hex_rgb(0x242631),
        line: hex_rgb(0x343746),
        outline: hex_rgb(0x343746),
        outline_chat: hex_rgb(0x343746),
        outline_field: hex_rgb(0x343746),
        edge: hex_rgb(0x191a21),
        text: hex_rgb(0xf8f8f2),
        secondary: hex_rgb(0xcbd0db),
        muted: hex_rgb(0x9ea8c3),
        faint: hex_rgb(0x6272a4),
        accent: hex_rgb(0xbd93f9),
        accent_hover: hex_rgb(0xccacf7),
        on_accent: hex_rgb(0x191a21),
        accent_soft: hex_rgba(0xbd93f926),
        danger: hex_rgb(0xff5555),
        danger_hover: hex_rgb(0xfe7674),
        on_danger: hex_rgb(0x191a21),
        live: hex_rgb(0x50fa7b),
        loud: hex_rgb(0xffb86c),
        link: hex_rgb(0x8be9fd),
        button_default: hex_rgb(0x44475a),
        button_default_hover: hex_rgb(0x4e5674),
        overlay: hex_rgb(0xffffff),
        shimmer: hex_rgba(0xffffff10),
        reply_spine: hex_rgb(0x44475a),
        tooltip: hex_rgb(0x191a21),
        avatar: hex_rgb(0x6272a4),
    },
};

pub const NORD: BuiltInTheme = BuiltInTheme {
    id: "nord",
    name: "Nord",
    palette: HushroomPalette {
    style_profile: StyleProfile::Crisp,
        dark: true,
        rail: hex_rgb(0x242932),
        sidebar: hex_rgb(0x292e39),
        panel: hex_rgb(0x242932),
        chat: hex_rgb(0x2e3440),
        stage: hex_rgb(0x2e3440),
        raised: hex_rgb(0x3b4252),
        field: hex_rgb(0x3b4252),
        sunken: hex_rgb(0x21252e),
        hover: hex_rgb(0x343b49),
        active: hex_rgb(0x434c5e),
        row_hover: hex_rgb(0x2b313c),
        line: hex_rgb(0x3b4252),
        outline: hex_rgb(0x3b4252),
        outline_chat: hex_rgb(0x3b4252),
        outline_field: hex_rgb(0x3b4252),
        edge: hex_rgb(0x1f232c),
        text: hex_rgb(0xeceff4),
        secondary: hex_rgb(0xd8dee9),
        muted: hex_rgb(0x99a1b0),
        faint: hex_rgb(0x616e88),
        accent: hex_rgb(0x88c0d0),
        accent_hover: hex_rgb(0xa6cedb),
        on_accent: hex_rgb(0x2e3440),
        accent_soft: hex_rgba(0x88c0d026),
        danger: hex_rgb(0xbf616a),
        danger_hover: hex_rgb(0xc6767f),
        on_danger: hex_rgb(0xeceff4),
        live: hex_rgb(0xa3be8c),
        loud: hex_rgb(0xd08770),
        link: hex_rgb(0x81a1c1),
        button_default: hex_rgb(0x434c5e),
        button_default_hover: hex_rgb(0x4c566a),
        overlay: hex_rgb(0xffffff),
        shimmer: hex_rgba(0xffffff10),
        reply_spine: hex_rgb(0x4c566a),
        tooltip: hex_rgb(0x1f232c),
        avatar: hex_rgb(0x616e88),
    },
};

pub const GRUVBOX_DARK: BuiltInTheme = BuiltInTheme {
    id: "gruvbox-dark",
    name: "Gruvbox Dark",
    palette: HushroomPalette {
    style_profile: StyleProfile::Crisp,
        dark: true,
        rail: hex_rgb(0x1d2021),
        sidebar: hex_rgb(0x222424),
        panel: hex_rgb(0x1d2021),
        chat: hex_rgb(0x282828),
        stage: hex_rgb(0x282828),
        raised: hex_rgb(0x3c3836),
        field: hex_rgb(0x32302f),
        sunken: hex_rgb(0x171a1a),
        hover: hex_rgb(0x32302f),
        active: hex_rgb(0x504945),
        row_hover: hex_rgb(0x222424),
        line: hex_rgb(0x3c3836),
        outline: hex_rgb(0x3c3836),
        outline_chat: hex_rgb(0x3c3836),
        outline_field: hex_rgb(0x3c3836),
        edge: hex_rgb(0x141617),
        text: hex_rgb(0xebdbb2),
        secondary: hex_rgb(0xd5c4a1),
        muted: hex_rgb(0xa89984),
        faint: hex_rgb(0x7c6f64),
        accent: hex_rgb(0xfe8019),
        accent_hover: hex_rgb(0xfc9822),
        on_accent: hex_rgb(0x1d2021),
        accent_soft: hex_rgba(0xfe801926),
        danger: hex_rgb(0xfb4934),
        danger_hover: hex_rgb(0xfb6b51),
        on_danger: hex_rgb(0x1d2021),
        live: hex_rgb(0xb8bb26),
        loud: hex_rgb(0xfabd2f),
        link: hex_rgb(0x83a598),
        button_default: hex_rgb(0x504945),
        button_default_hover: hex_rgb(0x665c54),
        overlay: hex_rgb(0xffffff),
        shimmer: hex_rgba(0xffffff10),
        reply_spine: hex_rgb(0x665c54),
        tooltip: hex_rgb(0x141617),
        avatar: hex_rgb(0x7c6f64),
    },
};

pub const TOKYO_NIGHT: BuiltInTheme = BuiltInTheme {
    id: "tokyo-night",
    name: "Tokyo Night",
    palette: HushroomPalette {
    style_profile: StyleProfile::Crisp,
        dark: true,
        rail: hex_rgb(0x13131a),
        sidebar: hex_rgb(0x16161e),
        panel: hex_rgb(0x13131a),
        chat: hex_rgb(0x1a1b26),
        stage: hex_rgb(0x1a1b26),
        raised: hex_rgb(0x1f2335),
        field: hex_rgb(0x1f2335),
        sunken: hex_rgb(0x121218),
        hover: hex_rgb(0x1c1f2e),
        active: hex_rgb(0x292e42),
        row_hover: hex_rgb(0x181822),
        line: hex_rgb(0x292e42),
        outline: hex_rgb(0x292e42),
        outline_chat: hex_rgb(0x292e42),
        outline_field: hex_rgb(0x292e42),
        edge: hex_rgb(0x0f0f15),
        text: hex_rgb(0xc0caf5),
        secondary: hex_rgb(0xa9b1d6),
        muted: hex_rgb(0x737aa2),
        faint: hex_rgb(0x545c7e),
        accent: hex_rgb(0x7aa2f7),
        accent_hover: hex_rgb(0x80bafa),
        on_accent: hex_rgb(0x16161e),
        accent_soft: hex_rgba(0x7aa2f726),
        danger: hex_rgb(0xf7768e),
        danger_hover: hex_rgb(0xec87a3),
        on_danger: hex_rgb(0x16161e),
        live: hex_rgb(0x9ece6a),
        loud: hex_rgb(0xff9e64),
        link: hex_rgb(0x7dcfff),
        button_default: hex_rgb(0x292e42),
        button_default_hover: hex_rgb(0x3b4261),
        overlay: hex_rgb(0xffffff),
        shimmer: hex_rgba(0xffffff10),
        reply_spine: hex_rgb(0x3b4261),
        tooltip: hex_rgb(0x0f0f15),
        avatar: hex_rgb(0x565f89),
    },
};

pub const NAVY: BuiltInTheme = BuiltInTheme {
    id: "navy",
    name: "Navy",
    palette: HushroomPalette {
    style_profile: StyleProfile::Crisp,
        dark: true,
        rail: hex_rgb(0x0d1422),
        sidebar: hex_rgb(0x101a2b),
        panel: hex_rgb(0x1a2745),
        chat: hex_rgb(0x101a2b),
        stage: hex_rgb(0x101a2b),
        raised: hex_rgb(0x16213a),
        field: hex_rgb(0x1d2a4a),
        sunken: hex_rgb(0x0a111c),
        hover: hex_rgb(0x1a2440),
        active: hex_rgb(0x22325a),
        row_hover: hex_rgba(0x1a24406b),
        line: hex_rgb(0x263456),
        outline: hex_rgb(0x263456),
        outline_chat: hex_rgb(0x263456),
        outline_field: hex_rgb(0x2c3c62),
        edge: hex_rgb(0x263456),
        text: hex_rgb(0xc3cede),
        secondary: hex_rgba(0xc3ceded6),
        muted: hex_rgb(0x8598b8),
        faint: hex_rgba(0x8598b8ad),
        accent: hex_rgb(0x8fb0dd),
        accent_hover: hex_rgba(0x8fb0dde6),
        on_accent: hex_rgb(0x0e1830),
        accent_soft: hex_rgba(0x8fb0dd29),
        danger: hex_rgb(0xe08585),
        danger_hover: hex_rgba(0xe08585e0),
        on_danger: hex_rgb(0x101a2b),
        live: hex_rgb(0x4cc38a),
        loud: hex_rgb(0xf59e5b),
        link: hex_rgb(0x8fb0dd),
        button_default: hex_rgb(0x1d2a4a),
        button_default_hover: hex_rgb(0x22325a),
        overlay: hex_rgb(0xffffff),
        shimmer: hex_rgba(0xffffff0f),
        reply_spine: hex_rgb(0x2c3c62),
        tooltip: hex_rgb(0x1a2745),
        avatar: hex_rgb(0x8598b8),
    },
};

pub const CATPPUCCIN_LATTE: BuiltInTheme = BuiltInTheme {
    id: "catppuccin-latte",
    name: "Catppuccin Latte",
    palette: HushroomPalette {
    style_profile: StyleProfile::Crisp,
        dark: false,
        rail: hex_rgb(0xdce0e8),
        sidebar: hex_rgb(0xe6e9ef),
        panel: hex_rgb(0xdce0e8),
        chat: hex_rgb(0xeff1f5),
        stage: hex_rgb(0xeff1f5),
        raised: hex_rgb(0xe6e9ef),
        field: hex_rgb(0xdce0e8),
        sunken: hex_rgb(0xdce0e8),
        hover: hex_rgb(0xe0e4eb),
        active: hex_rgb(0xccd0da),
        row_hover: hex_rgb(0xeaedf2),
        line: hex_rgb(0xccd0da),
        outline: hex_rgb(0xccd0da),
        outline_chat: hex_rgb(0xccd0da),
        outline_field: hex_rgb(0xccd0da),
        edge: hex_rgb(0xbcc0cc),
        text: hex_rgb(0x4c4f69),
        secondary: hex_rgb(0x5c5f77),
        muted: hex_rgb(0x7c7f93),
        faint: hex_rgb(0x8c8fa1),
        accent: hex_rgb(0x8839ef),
        accent_hover: hex_rgb(0x793ece),
        on_accent: hex_rgb(0xeff1f5),
        accent_soft: hex_rgba(0x8839ef26),
        danger: hex_rgb(0xd20f39),
        danger_hover: hex_rgb(0xb01f45),
        on_danger: hex_rgb(0xeff1f5),
        live: hex_rgb(0x40a02b),
        loud: hex_rgb(0xfe640b),
        link: hex_rgb(0x1e66f5),
        button_default: hex_rgb(0xccd0da),
        button_default_hover: hex_rgb(0xbcc0cc),
        overlay: hex_rgb(0x000000),
        shimmer: hex_rgba(0xffffff80),
        reply_spine: hex_rgb(0xacb0be),
        tooltip: hex_rgb(0xeff1f5),
        avatar: hex_rgb(0x7c7f93),
    },
};

pub const ROSE_PINE_DAWN: BuiltInTheme = BuiltInTheme {
    id: "rose-pine-dawn",
    name: "Rose Pine Dawn",
    palette: HushroomPalette {
    style_profile: StyleProfile::Crisp,
        dark: false,
        rail: hex_rgb(0xdfdad9),
        sidebar: hex_rgb(0xf2e9e1),
        panel: hex_rgb(0xdfdad9),
        chat: hex_rgb(0xfaf4ed),
        stage: hex_rgb(0xfaf4ed),
        raised: hex_rgb(0xfffaf3),
        field: hex_rgb(0xf2e9e1),
        sunken: hex_rgb(0xf4ede8),
        hover: hex_rgb(0xeae3de),
        active: hex_rgb(0xdfdad9),
        row_hover: hex_rgb(0xf4ede8),
        line: hex_rgb(0xdfdad9),
        outline: hex_rgb(0xdfdad9),
        outline_chat: hex_rgb(0xdfdad9),
        outline_field: hex_rgb(0xdfdad9),
        edge: hex_rgb(0xcecacd),
        text: hex_rgb(0x575279),
        secondary: hex_rgb(0x797593),
        muted: hex_rgb(0x87829b),
        faint: hex_rgb(0x9893a5),
        accent: hex_rgb(0xd7827e),
        accent_hover: hex_rgb(0xc9767c),
        on_accent: hex_rgb(0x39354f),
        accent_soft: hex_rgba(0xd7827e2e),
        danger: hex_rgb(0xb4637a),
        danger_hover: hex_rgb(0x9d5f7a),
        on_danger: hex_rgb(0xfffaf3),
        live: hex_rgb(0x56949f),
        loud: hex_rgb(0xea9d34),
        link: hex_rgb(0x286983),
        button_default: hex_rgb(0xdfdad9),
        button_default_hover: hex_rgb(0xcecacd),
        overlay: hex_rgb(0x575279),
        shimmer: hex_rgba(0xffffff99),
        reply_spine: hex_rgb(0xcecacd),
        tooltip: hex_rgb(0xfffaf3),
        avatar: hex_rgb(0x9893a5),
    },
};

pub const SAKURA: BuiltInTheme = BuiltInTheme {
    id: "sakura",
    name: "Sakura",
    palette: HushroomPalette {
    style_profile: StyleProfile::Crisp,
        dark: false,
        rail: hex_rgb(0xf6dbe5),
        sidebar: hex_rgb(0xfcecf2),
        panel: hex_rgb(0xf6dbe5),
        chat: hex_rgb(0xfff8fb),
        stage: hex_rgb(0xfff8fb),
        raised: hex_rgb(0xfbe9f0),
        field: hex_rgb(0xfbe5ee),
        sunken: hex_rgb(0xf8e1ea),
        hover: hex_rgb(0xf8e2eb),
        active: hex_rgb(0xf2d1de),
        row_hover: hex_rgb(0xfdf1f6),
        line: hex_rgb(0xf2d6e1),
        outline: hex_rgb(0xf2d6e1),
        outline_chat: hex_rgb(0xf2d6e1),
        outline_field: hex_rgb(0xf2d6e1),
        edge: hex_rgb(0xe9c6d3),
        text: hex_rgb(0x4a3541),
        secondary: hex_rgb(0x6d5361),
        muted: hex_rgb(0x957685),
        faint: hex_rgb(0xa8899a),
        accent: hex_rgb(0xd5588a),
        accent_hover: hex_rgb(0xc44a7b),
        on_accent: hex_rgb(0xffffff),
        accent_soft: hex_rgba(0xd5588a24),
        danger: hex_rgb(0xd2404f),
        danger_hover: hex_rgb(0xbd3242),
        on_danger: hex_rgb(0xffffff),
        live: hex_rgb(0x2f9e6e),
        loud: hex_rgb(0xee8a45),
        link: hex_rgb(0x6a5ad0),
        button_default: hex_rgb(0xf4d6e1),
        button_default_hover: hex_rgb(0xedc6d4),
        overlay: hex_rgb(0x6b2d4a),
        shimmer: hex_rgba(0xffffffa0),
        reply_spine: hex_rgb(0xe2bccb),
        tooltip: hex_rgb(0xffffff),
        avatar: hex_rgb(0xc08aa2),
    },
};

pub const NAVY_LIGHT: BuiltInTheme = BuiltInTheme {
    id: "navy-light",
    name: "Navy Light",
    palette: HushroomPalette {
    style_profile: StyleProfile::Crisp,
        dark: false,
        rail: hex_rgb(0xe1e8f4),
        sidebar: hex_rgb(0xeef2f9),
        panel: hex_rgb(0xfbfcfe),
        chat: hex_rgb(0xeef2f9),
        stage: hex_rgb(0xeef2f9),
        raised: hex_rgb(0xf7f9fd),
        field: hex_rgb(0xdfe7f4),
        sunken: hex_rgb(0xe3eaf5),
        hover: hex_rgb(0xe3eaf5),
        active: hex_rgb(0xd9e4f6),
        row_hover: hex_rgba(0xe3eaf58c),
        line: hex_rgb(0xd3ddef),
        outline: hex_rgb(0xd3ddef),
        outline_chat: hex_rgb(0xd3ddef),
        outline_field: hex_rgb(0xc8d5ea),
        edge: hex_rgb(0xd3ddef),
        text: hex_rgb(0x24304a),
        secondary: hex_rgba(0x24304ad6),
        muted: hex_rgb(0x5a6a88),
        faint: hex_rgba(0x5a6a88ad),
        accent: hex_rgb(0x1f3f7a),
        accent_hover: hex_rgba(0x1f3f7ae6),
        on_accent: hex_rgb(0xf0f5fd),
        accent_soft: hex_rgba(0x1f3f7a1f),
        danger: hex_rgb(0xb3362f),
        danger_hover: hex_rgba(0xb3362fe0),
        on_danger: hex_rgb(0xffffff),
        live: hex_rgb(0x2f8f5b),
        loud: hex_rgb(0xd9733a),
        link: hex_rgb(0x4a71b5),
        button_default: hex_rgb(0xdfe7f4),
        button_default_hover: hex_rgb(0xd9e4f6),
        overlay: hex_rgb(0x24304a),
        shimmer: hex_rgba(0xffffff80),
        reply_spine: hex_rgb(0xc8d5ea),
        tooltip: hex_rgb(0xfbfcfe),
        avatar: hex_rgb(0x5a6a88),
    },
};

/// The theme of a new install, and of a layout that names none.
pub const DEFAULT: BuiltInTheme = HUSHROOM;

/// The theme everyone had before [`DEFAULT`] was Hushroom's own, which an
/// earlier install that never picked one keeps.
pub const EARLIER_DEFAULT: BuiltInTheme = YAP;

pub const BUILT_IN: [BuiltInTheme; 14] = [
    HUSHROOM,
    YAP,
    BONFIRE,
    CATPPUCCIN_MOCHA,
    DRACULA,
    NORD,
    GRUVBOX_DARK,
    TOKYO_NIGHT,
    NAVY,
    HUSHROOM_LIGHT,
    CATPPUCCIN_LATTE,
    ROSE_PINE_DAWN,
    SAKURA,
    NAVY_LIGHT,
];

/// Saved user theme in `layout.json` compatible with historical Yapfast themes.
#[derive(Clone, Debug, PartialEq)]
pub struct CustomTheme {
    pub id: String,
    pub name: String,
    pub base: &'static str,
    pub palette: HushroomPalette,
    /// The same theme in the other color mode, when it has one (a theme
    /// imported from Cordn carries both). Switching between light and dark
    /// swaps it with `palette`.
    pub twin: Option<HushroomPalette>,
}

impl HushroomPalette {
    pub const SLOT_NAMES: [&'static str; 6] = [
        "rail",
        "sidebar",
        "chat",
        "text",
        "accent",
        "danger",
    ];

    pub fn slot(&self, index: usize) -> Option<Hsla> {
        match index {
            0 => Some(self.rail),
            1 => Some(self.sidebar),
            2 => Some(self.chat),
            3 => Some(self.text),
            4 => Some(self.accent),
            5 => Some(self.danger),
            _ => None,
        }
    }

    pub fn set_slot(&mut self, index: usize, color: Hsla) {
        match index {
            0 => self.rail = color,
            1 => {
                self.sidebar = color;
                self.panel = color;
            }
            2 => {
                self.chat = color;
                self.stage = color;
            }
            3 => self.text = color,
            4 => {
                self.accent = color;
                self.accent_hover = color;
                self.accent_soft = color.opacity(0.16);
            }
            5 => {
                self.danger = color;
                self.danger_hover = color;
            }
            _ => {}
        }
    }

    /// This palette as the given [`StyleProfile`] paints it: its border and
    /// edge tokens softened or reinforced, and under Glass its raised
    /// surfaces translucent, so the views painted straight from the palette
    /// show the profile too. Kit components scale the same factors off
    /// [`AnthosTheme`] at their own call sites — apply this to the palette
    /// handed to views, never to the one a theme is converted from, or the
    /// scale lands twice.
    pub fn with_style_profile(mut self, profile: StyleProfile) -> Self {
        self.style_profile = profile;
        let scale = |c: Hsla| c.opacity((c.a * profile.border_alpha_scale()).clamp(0.0, 1.0));
        self.line = scale(self.line);
        self.edge = scale(self.edge);
        self.outline = scale(self.outline);
        self.outline_chat = scale(self.outline_chat);
        self.outline_field = scale(self.outline_field);
        if profile == StyleProfile::Glass {
            self.raised = self.raised.opacity(if self.dark { 0.72 } else { 0.82 });
        }
        self
    }

    /// A corner radius under the profile's radius scale — `rems` stay `rems`
    /// so window zoom still applies. `rounded(p.scaled_radius(rems(0.5)))`.
    pub fn scaled_radius(&self, length: impl Into<AbsoluteLength>) -> AbsoluteLength {
        match length.into() {
            AbsoluteLength::Pixels(p) => {
                px(f32::from(p) * self.style_profile.radius_scale()).into()
            }
            AbsoluteLength::Rems(r) => rems(r.0 * self.style_profile.radius_scale()).into(),
        }
    }

    /// A line height under the profile's body leading scale.
    pub fn scaled_leading(&self, length: impl Into<DefiniteLength>) -> DefiniteLength {
        scale_definite(length.into(), self.style_profile.body_leading_scale())
    }

    /// Synthesizes a 4-tier [`HushroomPalette`] directly from an [`kit::core::Theme`]
    /// so every Anthos Handbook `BaseColor` palette (in both Light and Dark appearances)
    /// drives Hushroom's rail, sidebar, timeline, and composer with 100% token fidelity.
    pub fn from_anthos_theme(t: &AnthosTheme) -> Self {
        let dark = t.is_dark;
        let rail = if dark {
            Hsla {
                l: (t.sidebar.l - 0.025).max(0.03),
                ..t.sidebar
            }
        } else {
            Hsla {
                l: (t.sidebar.l - 0.035).max(0.75),
                ..t.sidebar
            }
        };
        let sunken = if dark {
            Hsla {
                l: (t.background.l - 0.025).max(0.02),
                ..t.background
            }
        } else {
            t.muted.opacity(0.65)
        };
        let row_hover = t.muted.opacity(if dark { 0.42 } else { 0.55 });
        Self {
            dark,
            style_profile: t.profile,
            rail,
            sidebar: t.sidebar,
            panel: t.popover,
            chat: t.background,
            stage: t.background,
            raised: t.card,
            field: t.input,
            sunken,
            hover: t.sidebar_accent,
            active: t.accent,
            row_hover,
            line: t.border,
            outline: t.border,
            outline_chat: t.border,
            outline_field: t.input_border(),
            edge: t.sidebar_border,
            text: t.foreground,
            secondary: t.foreground.opacity(0.84),
            muted: t.muted_foreground,
            faint: t.muted_foreground.opacity(0.68),
            accent: t.primary,
            accent_hover: t.primary.opacity(0.90),
            on_accent: t.primary_foreground,
            accent_soft: t.primary.opacity(if dark { 0.16 } else { 0.12 }),
            danger: t.destructive,
            danger_hover: t.destructive.opacity(0.88),
            on_danger: t.destructive_foreground,
            live: t.status_success(),
            loud: t.status_warning(),
            link: t.chart[0],
            button_default: t.secondary,
            button_default_hover: t.accent,
            overlay: t.foreground,
            shimmer: t.foreground.opacity(0.08),
            reply_spine: t.border,
            tooltip: t.popover,
            avatar: t.muted_foreground,
        }
    }
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct StoredCustomTheme {
    id: String,
    name: String,
    base: String,
    dark: Option<bool>,
    colours: std::collections::BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    twin_dark: Option<bool>,
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    twin_colours: std::collections::BTreeMap<String, String>,
}

/// Every color of `palette` by field name, as `#rrggbb` (or `#rrggbbaa`).
fn palette_to_colours(palette: &HushroomPalette) -> std::collections::BTreeMap<String, String> {
    HushroomPalette::TOKEN_NAMES
        .iter()
        .filter_map(|name| Some(((*name).to_owned(), hsla_to_hex(palette.token(name)?))))
        .collect()
}

/// Lays saved colors over `palette`. The six editor slots go first, through
/// `set_slot`, so a theme saved before every color was kept still fills the
/// colors each slot drives; then every color saved by name is put back as it
/// was, which a later theme has for all of them.
fn apply_colours(palette: &mut HushroomPalette, colours: &std::collections::BTreeMap<String, String>) {
    for (idx, name) in HushroomPalette::SLOT_NAMES.iter().enumerate() {
        if let Some(c) = colours.get(*name).and_then(|hex| parse_hex(hex)) {
            palette.set_slot(idx, c);
        }
    }
    for (name, hex) in colours {
        if let (Some(slot), Some(c)) = (palette.token_mut(name), parse_hex(hex)) {
            *slot = c;
        }
    }
}

impl From<StoredCustomTheme> for CustomTheme {
    fn from(stored: StoredCustomTheme) -> Self {
        let base = BUILT_IN
            .iter()
            .find(|t| t.id == stored.base)
            .unwrap_or(&YAP);
        let mut palette = base.palette;
        palette.dark = stored.dark.unwrap_or(palette.dark);
        apply_colours(&mut palette, &stored.colours);
        let twin = (!stored.twin_colours.is_empty()).then(|| {
            let mut twin = base.palette;
            twin.dark = stored.twin_dark.unwrap_or(!palette.dark);
            apply_colours(&mut twin, &stored.twin_colours);
            twin
        });
        Self {
            id: stored.id,
            name: stored.name,
            base: base.id,
            palette,
            twin,
        }
    }
}

impl From<&CustomTheme> for StoredCustomTheme {
    fn from(custom: &CustomTheme) -> Self {
        Self {
            id: custom.id.clone(),
            name: custom.name.clone(),
            base: custom.base.to_owned(),
            dark: Some(custom.palette.dark),
            colours: palette_to_colours(&custom.palette),
            twin_dark: custom.twin.map(|t| t.dark),
            twin_colours: custom.twin.as_ref().map(palette_to_colours).unwrap_or_default(),
        }
    }
}

impl serde::Serialize for CustomTheme {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        StoredCustomTheme::from(self).serialize(serializer)
    }
}

impl<'de> serde::Deserialize<'de> for CustomTheme {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        StoredCustomTheme::deserialize(deserializer).map(Self::from)
    }
}

pub fn lookup(id: Option<&str>, custom: &[CustomTheme]) -> (&'static str, HushroomPalette, String) {
    let Some(id) = id else {
        return (DEFAULT.id, DEFAULT.palette, DEFAULT.name.to_owned());
    };
    if let Some(b) = BUILT_IN.iter().find(|b| b.id == id) {
        return (b.id, b.palette, b.name.to_owned());
    }
    if let Some(c) = custom.iter().find(|c| c.id == id) {
        return (YAP.id, c.palette, c.name.clone());
    }
    // A name that is gone (a custom theme given a new id, say) comes from an
    // earlier install, which had Yap when nothing it named was found.
    (EARLIER_DEFAULT.id, EARLIER_DEFAULT.palette, EARLIER_DEFAULT.name.to_owned())
}

/// Where a color-mode switch moves a theme that has no twin of its own:
/// another built-in theme, or an Anthos base palette.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModeTarget {
    Theme(&'static str),
    Anthos(AnthosBaseChoice),
}

/// What flipping `id`'s color mode resolves to: the Hushroom pair first,
/// then the per-theme table, then the defaults every other theme falls
/// back to. Shared by the light/dark switch and by seeding a custom
/// theme's twin, so both always agree on what "the other mode" means.
pub fn other_mode_target(id: &str, want_dark: bool) -> ModeTarget {
    if let Some(twin) = hushroom_theme::twin(id) {
        return ModeTarget::Theme(twin);
    }
    match want_dark {
        true => match id {
            "catppuccin-latte" => ModeTarget::Theme("catppuccin-mocha"),
            "rose-pine-dawn" => ModeTarget::Anthos(AnthosBaseChoice::RosePine),
            "sakura" => ModeTarget::Theme("bonfire"),
            "navy-light" => ModeTarget::Theme("navy"),
            _ => ModeTarget::Theme("yap"),
        },
        false => match id {
            "catppuccin-mocha" => ModeTarget::Theme("catppuccin-latte"),
            "dracula" => ModeTarget::Anthos(AnthosBaseChoice::Dracula),
            "nord" => ModeTarget::Anthos(AnthosBaseChoice::Nord),
            "gruvbox-dark" => ModeTarget::Anthos(AnthosBaseChoice::Gruvbox),
            "tokyo-night" => ModeTarget::Anthos(AnthosBaseChoice::TokyoNight),
            "navy" => ModeTarget::Theme("navy-light"),
            _ => ModeTarget::Theme("catppuccin-latte"),
        },
    }
}

/// The palette `id`'s theme shows in the other color mode, resolved the
/// way the light/dark switch resolves it: a custom theme's own twin, a
/// built-in's paired theme or Anthos palette. `None` for custom themes
/// without a twin and for ids no built-in answers to — callers fall back
/// to [`invert_mode`].
pub fn other_mode_palette(id: Option<&str>, custom: &[CustomTheme]) -> Option<HushroomPalette> {
    let id = id?;
    if let Some(c) = custom.iter().find(|c| c.id == id) {
        return c.twin.clone().filter(|t| t.dark != c.palette.dark);
    }
    let cur_dark = BUILT_IN.iter().find(|b| b.id == id)?.palette.dark;
    let want_dark = !cur_dark;
    match other_mode_target(id, want_dark) {
        ModeTarget::Theme(twin_id) => Some(lookup(Some(twin_id), custom).1),
        ModeTarget::Anthos(choice) => {
            let theme = AnthosTheme::new(
                choice.into_base_color(),
                if want_dark {
                    Appearance::Dark
                } else {
                    Appearance::Light
                },
            );
            Some(HushroomPalette::from_anthos_theme(&theme))
        }
    }
}

/// `palette` flipped to the other color mode by inverting every token's
/// lightness: the seed a twin gets when nothing resolves a real
/// opposite-mode palette, and the backfill for themes saved before
/// twins existed.
pub fn invert_mode(palette: &HushroomPalette) -> HushroomPalette {
    let mut twin = *palette;
    twin.dark = !palette.dark;
    for name in HushroomPalette::TOKEN_NAMES {
        if let Some(color) = twin.token_mut(name) {
            color.l = 1.0 - color.l;
        }
    }
    twin
}

pub fn tidy_custom(custom: &mut [CustomTheme]) {
    let mut seen = std::collections::HashSet::new();
    let mut next_id = 1u32;
    for item in custom.iter_mut() {
        while seen.contains(&format!("custom:{next_id}")) {
            next_id += 1;
        }
        if !item.id.starts_with("custom:") || !seen.insert(item.id.clone()) {
            let assigned = format!("custom:{next_id}");
            next_id += 1;
            seen.insert(assigned.clone());
            item.id = assigned;
        }
        // A theme saved before twins existed gets one derived from its
        // own palette, so every custom theme can show both modes and be
        // exported as a Cordn theme.
        if item.twin.is_none() {
            item.twin = Some(invert_mode(&item.palette));
        }
    }
}

pub fn next_custom_id(custom: &[CustomTheme]) -> String {
    let max = custom
        .iter()
        .filter_map(|c| c.id.strip_prefix("custom:")?.parse::<u32>().ok())
        .max()
        .unwrap_or(0);
    format!("custom:{}", max + 1)
}

/// Converts a [`HushroomPalette`] into an [`kit::core::Theme`] so every Anthos
/// Handbook component automatically renders inside Hushroom's chosen color palette.
#[allow(dead_code)]
pub fn to_anthos_theme(
    p: &HushroomPalette,
    base: BaseColor,
    radius: RadiusPreset,
) -> AnthosTheme {
    to_anthos_theme_with_profile(p, base, radius, StyleProfile::Crisp)
}

/// Converts a [`HushroomPalette`] into an [`kit::core::Theme`] with an explicit [`StyleProfile`],
/// preserving Hushroom's custom dark input/surface tokens while honoring profile scales.
pub fn to_anthos_theme_with_profile(
    p: &HushroomPalette,
    base: BaseColor,
    radius: RadiusPreset,
    profile: StyleProfile,
) -> AnthosTheme {
    let appearance = if p.dark {
        Appearance::Dark
    } else {
        Appearance::Light
    };
    let mut t = AnthosTheme::new(base, appearance)
        .with_radius(radius.pixels())
        .with_profile(profile);
    t.is_dark = p.dark;
    t.background = p.chat;
    t.foreground = p.text;
    t.card = p.raised;
    t.card_foreground = p.text;
    t.popover = p.panel;
    t.popover_foreground = p.text;
    t.primary = p.accent;
    t.primary_foreground = p.on_accent;
    t.secondary = p.button_default;
    t.secondary_foreground = p.text;
    t.muted = p.hover;
    t.muted_foreground = p.muted;
    t.accent = p.active;
    t.accent_foreground = p.text;
    t.destructive = p.danger;
    t.destructive_foreground = p.on_danger;
    t.border = p.line;
    t.input = if p.dark {
        Hsla {
            h: 0.0,
            s: 0.0,
            l: 1.0,
            a: 0.16,
        }
    } else {
        p.outline_field
    };
    t.ring = p.accent;
    t.chart = [p.accent, p.live, p.link, p.loud, p.danger];
    t.sidebar = p.sidebar;
    t.sidebar_foreground = p.text;
    t.sidebar_primary = p.accent;
    t.sidebar_primary_foreground = p.on_accent;
    t.sidebar_accent = p.hover;
    t.sidebar_accent_foreground = p.text;
    t.sidebar_border = p.line;
    t.sidebar_ring = p.accent;
    t.radius = radius.pixels();
    t.font_sans = SharedString::from("DM Sans");
    t.font_mono = SharedString::from("Consolas");
    t
}

/// Resolves the active `(HushroomPalette, AnthosTheme, display_name)` from a [`Layout`].
pub fn resolve_layout_themes(layout: &Layout) -> (HushroomPalette, AnthosTheme, String) {
    let base = layout.anthos_base.into_base_color();
    let radius = layout.radius_preset.into_preset();
    let profile = layout.style_profile;
    if layout.use_anthos_palette {
        let appearance = if layout.anthos_is_dark() {
            Appearance::Dark
        } else {
            Appearance::Light
        };
        let mut anthos_theme = AnthosTheme::new(base, appearance)
            .with_radius(radius.pixels())
            .with_profile(profile);
        anthos_theme.font_sans = SharedString::from("DM Sans");
        anthos_theme.font_mono = SharedString::from("Consolas");
        let palette = HushroomPalette::from_anthos_theme(&anthos_theme).with_style_profile(profile);
        let name = base.variant_name(appearance).to_owned();
        (palette, anthos_theme, name)
    } else {
        let (_, raw_palette, name) = lookup(layout.theme.as_deref(), &layout.custom_themes);
        // The theme is converted from the palette as saved; the profile is
        // scaled onto the copy the views get, so it is not counted twice.
        let anthos_theme = to_anthos_theme_with_profile(&raw_palette, base, radius, profile);
        (raw_palette.with_style_profile(profile), anthos_theme, name)
    }
}

/// Applies the active Hushroom palette + Anthos theme globals directly from [`Layout`].
pub fn apply_layout_globals(layout: &Layout, cx: &mut App) {
    let (palette, anthos_theme, _) = resolve_layout_themes(layout);
    let mut global_cfg = GlobalAppSettings::default();
    global_cfg.palette = layout.anthos_base.into_base_color();
    global_cfg.radius = layout.radius_preset.into_preset();
    global_cfg.style_profile = layout.style_profile;
    global_cfg.theme_mode = if anthos_theme.is_dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    global_cfg.status_bar_visible = layout.show_status_bar();
    cx.set_global(global_cfg);
    cx.set_global(palette);
    cx.set_global(anthos_theme);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invert_mode_flips_polarity_and_lightness() {
        let dark = BUILT_IN.iter().find(|b| b.id == "dracula").unwrap().palette;
        assert!(dark.dark);
        let light = invert_mode(&dark);
        assert!(!light.dark);
        assert_eq!(light.text.l, 1.0 - dark.text.l);
        assert_eq!(light.accent.h, dark.accent.h);
        // Inverting twice returns the original token lightnesses.
        let back = invert_mode(&light);
        assert!((back.chat.l - dark.chat.l).abs() < f32::EPSILON);
    }

    #[test]
    fn other_mode_palette_resolves_pairs_and_anthos() {
        // A built-in pair resolves to the paired theme's palette.
        let mocha = other_mode_palette(Some("catppuccin-latte"), &[]).unwrap();
        assert!(mocha.dark);
        assert_eq!(
            mocha.chat.l,
            BUILT_IN
                .iter()
                .find(|b| b.id == "catppuccin-mocha")
                .unwrap()
                .palette
                .chat
                .l
        );
        // An Anthos-backed theme resolves to a palette in the wanted mode.
        let dracula_light = other_mode_palette(Some("dracula"), &[]).unwrap();
        assert!(!dracula_light.dark);
        // The Hushroom pair goes through hushroom_theme::twin.
        let hush_dark = other_mode_palette(Some("hushroom-light"), &[]).unwrap();
        assert!(hush_dark.dark);
    }

    #[test]
    fn other_mode_palette_prefers_a_custom_themes_own_twin() {
        let mut custom = CustomTheme {
            id: "custom:1".into(),
            name: "Mine".into(),
            base: "yap".into(),
            palette: BUILT_IN.iter().find(|b| b.id == "dracula").unwrap().palette,
            twin: Some(invert_mode(
                &BUILT_IN.iter().find(|b| b.id == "dracula").unwrap().palette,
            )),
        };
        custom.twin.as_mut().unwrap().accent = Hsla {
            h: 123.0,
            s: 0.5,
            l: 0.4,
            a: 1.0,
        };
        let twin = other_mode_palette(Some("custom:1"), std::slice::from_ref(&custom)).unwrap();
        assert_eq!(twin.accent.h, 123.0);
        // A custom theme without a twin, and an unknown id, resolve nothing.
        custom.twin = None;
        assert!(other_mode_palette(Some("custom:1"), std::slice::from_ref(&custom)).is_none());
        assert!(other_mode_palette(Some("custom:99"), &[]).is_none());
        assert!(other_mode_palette(None, &[]).is_none());
    }

    #[test]
    fn tidy_custom_backfills_a_missing_twin() {
        let palette = BUILT_IN.iter().find(|b| b.id == "nord").unwrap().palette;
        let mut customs = vec![CustomTheme {
            id: "custom:7".into(),
            name: "Old".into(),
            base: "yap".into(),
            palette,
            twin: None,
        }];
        tidy_custom(&mut customs);
        assert_eq!(customs[0].twin.as_ref().unwrap().dark, !palette.dark);
        let twin_lightness = customs[0].twin.as_ref().unwrap().text.l;
        assert_eq!(twin_lightness, 1.0 - palette.text.l);
        // A second tidy keeps the derived twin rather than re-inverting.
        tidy_custom(&mut customs);
        assert_eq!(customs[0].twin.as_ref().unwrap().text.l, twin_lightness);
    }
}
