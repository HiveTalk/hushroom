//! The Hushroom theme, in the colors of the app's logo: a neon mushroom with
//! a violet cap, magenta spots, a cyan glow and a golden door, on the
//! purple-black of `packaging/icon.svg` (the light twin stands on the pale
//! lilac of `packaging/icon-light.svg`).
//!
//! Violet is the accent (buttons, selection, links), cyan is `live` (online,
//! verified, calls), amber is `loud` (idle, warnings), a pink-red is
//! `danger` (mention badges, errors) and magenta fills a picture-less
//! avatar. Every text color reads at WCAG AA (4.5:1) on every surface it
//! sits on, and so does the text on the accent and danger colors; the tests
//! hold it to that.
//!
//! New installs start on the dark one; see [`Layout::read`].
//!
//! [`Layout::read`]: super::layout_prefs::Layout::read

use kit::core::StyleProfile;

use super::theme::{BuiltInTheme, HushroomPalette, hex_rgb, hex_rgba};

pub const HUSHROOM: BuiltInTheme = BuiltInTheme {
    id: "hushroom",
    name: "Hushroom",
    palette: HushroomPalette {
        style_profile: StyleProfile::Crisp,
        dark: true,
        rail: hex_rgb(0x100a1f),
        sidebar: hex_rgb(0x160f2b),
        panel: hex_rgb(0x130c26),
        // The logo's background.
        chat: hex_rgb(0x1c1433),
        stage: hex_rgb(0x1c1433),
        raised: hex_rgb(0x271c45),
        field: hex_rgb(0x2a1f4c),
        sunken: hex_rgb(0x0e0920),
        hover: hex_rgb(0x241a40),
        active: hex_rgb(0x30245a),
        row_hover: hex_rgb(0x1f1639),
        line: hex_rgb(0x33275c),
        outline: hex_rgb(0x2c2152),
        outline_chat: hex_rgb(0x2c2152),
        outline_field: hex_rgb(0x3a2d66),
        edge: hex_rgb(0x0b0717),
        text: hex_rgb(0xf3eeff),
        secondary: hex_rgb(0xcfc4ec),
        muted: hex_rgb(0xa597cf),
        faint: hex_rgb(0x7b6fa3),
        // The cap's lit violet, bright enough to read as text on the
        // background, with dark text on it: the cap's deeper violet can't
        // do both.
        accent: hex_rgb(0xb17cff),
        accent_hover: hex_rgb(0xc194ff),
        on_accent: hex_rgb(0x14082a),
        // The cap's deep violet, behind a selection or a mention.
        accent_soft: hex_rgba(0x8a2be04d),
        danger: hex_rgb(0xff5c7a),
        danger_hover: hex_rgb(0xff7a92),
        on_danger: hex_rgb(0x14082a),
        // The glow around the logo.
        live: hex_rgb(0x25e3f0),
        // The door.
        loud: hex_rgb(0xffc94a),
        link: hex_rgb(0xc3a2ff),
        button_default: hex_rgb(0x30245a),
        button_default_hover: hex_rgb(0x3b2d6b),
        overlay: hex_rgb(0xffffff),
        shimmer: hex_rgba(0xffffff10),
        reply_spine: hex_rgb(0x5a4690),
        tooltip: hex_rgb(0x0b0717),
        // The spots.
        avatar: hex_rgb(0xb536b4),
    },
};

pub const HUSHROOM_LIGHT: BuiltInTheme = BuiltInTheme {
    id: "hushroom-light",
    name: "Hushroom Light",
    palette: HushroomPalette {
        style_profile: StyleProfile::Crisp,
        dark: false,
        rail: hex_rgb(0xe8dffa),
        sidebar: hex_rgb(0xf0eafd),
        panel: hex_rgb(0xfbf9ff),
        // The light icon's background.
        chat: hex_rgb(0xf7f3ff),
        stage: hex_rgb(0xf7f3ff),
        raised: hex_rgb(0xfdfbff),
        field: hex_rgb(0xebe3fa),
        sunken: hex_rgb(0xece5fa),
        hover: hex_rgb(0xebe3fa),
        active: hex_rgb(0xdfd2f8),
        row_hover: hex_rgb(0xf1ebfd),
        line: hex_rgb(0xddd1f4),
        outline: hex_rgb(0xddd1f4),
        outline_chat: hex_rgb(0xddd1f4),
        outline_field: hex_rgb(0xcfbff0),
        edge: hex_rgb(0xd4c5ef),
        text: hex_rgb(0x22163d),
        secondary: hex_rgb(0x3e3060),
        muted: hex_rgb(0x5f5186),
        faint: hex_rgb(0x7a6fa1),
        accent: hex_rgb(0x7b2fd9),
        accent_hover: hex_rgb(0x6a22c4),
        on_accent: hex_rgb(0xffffff),
        accent_soft: hex_rgba(0x7b2fd91f),
        danger: hex_rgb(0xb3125c),
        danger_hover: hex_rgb(0x9c0d4f),
        on_danger: hex_rgb(0xffffff),
        // Cyan and amber darkened until they read as text on the light
        // ground.
        live: hex_rgb(0x006577),
        loud: hex_rgb(0x8a5000),
        link: hex_rgb(0x6526c4),
        button_default: hex_rgb(0xe5dbf9),
        button_default_hover: hex_rgb(0xdacdf6),
        overlay: hex_rgb(0x22163d),
        shimmer: hex_rgba(0xffffffa0),
        reply_spine: hex_rgb(0xc7b6ea),
        tooltip: hex_rgb(0xfbf9ff),
        avatar: hex_rgb(0xc43fc0),
    },
};

/// The other color mode of a Hushroom theme, which the light and dark
/// switch turns to.
pub fn twin(id: &str) -> Option<&'static str> {
    match id {
        "hushroom" => Some(HUSHROOM_LIGHT.id),
        "hushroom-light" => Some(HUSHROOM.id),
        _ => None,
    }
}
