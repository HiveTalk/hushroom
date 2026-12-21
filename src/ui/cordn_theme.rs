//! Themes in the file format the Cordn site exports and imports: a JSON
//! object with `"format": "cordn-theme"`, `"version": 1`, a `name`, and a
//! `light` and a `dark` set of shadcn-style color tokens (`background`,
//! `primary`, `muted-foreground`, …) given as hex.
//!
//! Importing makes one custom theme holding both sets: the one matching the
//! current color mode is shown and the other is its twin, which the light and
//! dark switch swaps in. Hushroom has more colors than a Cordn theme names; the
//! rest are worked out here from the ones it does. A theme's `radius` is not
//! read: Hushroom's corner radius is its own setting.

use std::collections::BTreeMap;
use std::path::Path;

use gpui::{Context, Hsla, SharedString, rgb};
use kit::core::StyleProfile;
use kit::ui::{toast_error, toast_success};
use kit::wcag_contrast;

use super::store::HushroomStore;
use super::theme::{self, CustomTheme, HushroomPalette, hsla_to_hex, parse_hex};

pub const FORMAT: &str = "cordn-theme";
pub const VERSION: u64 = 1;

/// The most Import reads: a Cordn theme is about two kilobytes.
const MAX_FILE_BYTES: u64 = 256 * 1024;

/// Longest theme name kept from a file.
const MAX_NAME_CHARS: usize = 64;

/// A Cordn theme read from a file, as Hushroom palettes.
#[derive(Clone, Debug, PartialEq)]
pub struct CordnTheme {
    pub name: String,
    pub light: HushroomPalette,
    pub dark: HushroomPalette,
}

#[derive(serde::Deserialize)]
struct CordnFile {
    format: String,
    version: u64,
    #[serde(default)]
    name: String,
    light: BTreeMap<String, serde_json::Value>,
    dark: BTreeMap<String, serde_json::Value>,
}

/// Reads a Cordn theme file's text. The error says what is wrong in words a
/// person can act on, naming the token when one is missing or unreadable.
pub fn parse(text: &str) -> Result<CordnTheme, String> {
    let file: CordnFile =
        serde_json::from_str(text).map_err(|e| format!("This is not a Cordn theme file ({e})."))?;
    if file.format != FORMAT {
        return Err(format!(
            "The file's format is \"{}\", not \"{FORMAT}\".",
            file.format
        ));
    }
    if file.version != VERSION {
        return Err(format!(
            "The file is version {} of the Cordn theme format; Hushroom reads version {VERSION}.",
            file.version
        ));
    }
    let name: String = file.name.trim().chars().take(MAX_NAME_CHARS).collect();
    let name = if name.is_empty() {
        "Imported theme".to_owned()
    } else {
        name
    };
    let light = palette_from_tokens(&file.light, false).map_err(|e| format!("Light: {e}"))?;
    let dark = palette_from_tokens(&file.dark, true).map_err(|e| format!("Dark: {e}"))?;
    Ok(CordnTheme { name, light, dark })
}

fn token(tokens: &BTreeMap<String, serde_json::Value>, key: &str) -> Result<Option<Hsla>, String> {
    let Some(value) = tokens.get(key) else {
        return Ok(None);
    };
    let text = value
        .as_str()
        .ok_or_else(|| format!("\"{key}\" is not a color."))?;
    parse_hex(text)
        .map(Some)
        .ok_or_else(|| format!("\"{key}\" is \"{text}\", which is not a hex color."))
}

fn required(tokens: &BTreeMap<String, serde_json::Value>, key: &str) -> Result<Hsla, String> {
    token(tokens, key)?.ok_or_else(|| format!("\"{key}\" is missing."))
}

fn shade(color: Hsla, by: f32) -> Hsla {
    Hsla {
        l: (color.l + by).clamp(0.0, 1.0),
        ..color
    }
}

fn hex(value: u32) -> Hsla {
    rgb(value).into()
}

/// Builds every Hushroom color from one of a Cordn theme's two token sets.
pub fn palette_from_tokens(
    tokens: &BTreeMap<String, serde_json::Value>,
    dark: bool,
) -> Result<HushroomPalette, String> {
    let background = required(tokens, "background")?;
    let foreground = required(tokens, "foreground")?;
    let card = required(tokens, "card")?;
    let popover = required(tokens, "popover")?;
    let primary = required(tokens, "primary")?;
    let primary_foreground = required(tokens, "primary-foreground")?;
    let secondary = required(tokens, "secondary")?;
    let muted = required(tokens, "muted")?;
    let muted_foreground = required(tokens, "muted-foreground")?;
    let accent = required(tokens, "accent")?;
    let destructive = required(tokens, "destructive")?;
    let border = required(tokens, "border")?;
    let input = required(tokens, "input")?;
    let ring = token(tokens, "ring")?.unwrap_or(primary);
    let white = hex(0xffffff);
    // Cordn files leave out the text color on a destructive button: take
    // white or the background, whichever reads better on it.
    let on_danger = match token(tokens, "destructive-foreground")? {
        Some(color) => color,
        None if wcag_contrast(white, destructive) >= wcag_contrast(background, destructive) => {
            white
        }
        None => background,
    };
    // Nor do they name a color for "online" or for a warning.
    let (live, loud) = if dark {
        (hex(0x4cc38a), hex(0xf59e5b))
    } else {
        (hex(0x2f8f5b), hex(0xd9733a))
    };
    Ok(HushroomPalette {
        style_profile: StyleProfile::Crisp,
        dark,
        rail: shade(background, if dark { -0.025 } else { -0.035 }),
        sidebar: background,
        panel: popover,
        chat: background,
        stage: background,
        raised: card,
        field: secondary,
        sunken: if dark {
            shade(background, -0.04)
        } else {
            muted
        },
        hover: muted,
        active: accent,
        row_hover: muted.opacity(if dark { 0.42 } else { 0.55 }),
        line: border,
        outline: border,
        outline_chat: border,
        outline_field: input,
        edge: border,
        text: foreground,
        secondary: foreground.opacity(0.84),
        muted: muted_foreground,
        faint: muted_foreground.opacity(0.68),
        accent: primary,
        accent_hover: primary.opacity(0.90),
        on_accent: primary_foreground,
        accent_soft: primary.opacity(if dark { 0.16 } else { 0.12 }),
        danger: destructive,
        danger_hover: destructive.opacity(0.88),
        on_danger,
        live,
        loud,
        link: ring,
        button_default: secondary,
        button_default_hover: accent,
        overlay: if dark { white } else { foreground },
        shimmer: white.opacity(if dark { 0.06 } else { 0.5 }),
        reply_spine: input,
        tooltip: popover,
        avatar: muted_foreground,
    })
}

/// `color` laid over `under`, so a see-through color is written as the
/// solid color it shows as: a Cordn theme's colors are plain `#rrggbb`.
fn solid(color: Hsla, under: Hsla) -> Hsla {
    let top: gpui::Rgba = color.into();
    let bottom: gpui::Rgba = under.into();
    let mix = |a: f32, b: f32| a * top.a + b * (1.0 - top.a);
    gpui::Rgba {
        r: mix(top.r, bottom.r),
        g: mix(top.g, bottom.g),
        b: mix(top.b, bottom.b),
        a: 1.0,
    }
    .into()
}

fn tokens_of(p: &HushroomPalette, radius: &str) -> Vec<(&'static str, String)> {
    let c = |color: Hsla| hsla_to_hex(solid(color, p.chat));
    vec![
        ("background", c(p.chat)),
        ("foreground", c(p.text)),
        ("card", c(p.raised)),
        ("card-foreground", c(p.text)),
        ("popover", c(p.panel)),
        ("popover-foreground", c(p.text)),
        ("primary", c(p.accent)),
        ("primary-foreground", c(p.on_accent)),
        ("secondary", c(p.field)),
        ("secondary-foreground", c(p.text)),
        ("muted", c(p.hover)),
        ("muted-foreground", c(p.muted)),
        ("accent", c(p.active)),
        ("accent-foreground", c(p.text)),
        ("destructive", c(p.danger)),
        ("border", c(p.line)),
        ("input", c(p.outline_field)),
        ("ring", c(p.link)),
        ("radius", radius.to_owned()),
    ]
}

/// Writes a theme as a Cordn theme file, tokens in the order Cordn writes them.
pub fn export(
    name: &str,
    light: &HushroomPalette,
    dark: &HushroomPalette,
    radius_px: f32,
) -> String {
    let rem = (radius_px / 16.0 * 1000.0).round() / 1000.0;
    let radius = format!("{rem}rem");
    let quote = |text: &str| serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_owned());
    let block = |p: &HushroomPalette| {
        tokens_of(p, &radius)
            .iter()
            .map(|(key, value)| format!("\t\t{}: {}", quote(key), quote(value)))
            .collect::<Vec<_>>()
            .join(",\n")
    };
    format!(
        "{{\n\t\"format\": {},\n\t\"version\": {VERSION},\n\t\"name\": {},\n\t\"light\": {{\n{}\n\t}},\n\t\"dark\": {{\n{}\n\t}}\n}}\n",
        quote(FORMAT),
        quote(name),
        block(light),
        block(dark),
    )
}

/// A file name for an exported theme: its name in lower case, words joined
/// by hyphens.
pub fn file_name(name: &str) -> String {
    let slug = name
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if slug.is_empty() {
        "theme.json".to_owned()
    } else {
        format!("{slug}.json")
    }
}

impl HushroomStore {
    /// Adds the Cordn theme in the file at `path` as a custom theme and
    /// switches to it, in the color mode now showing.
    pub fn import_cordn_theme(&mut self, path: &Path, cx: &mut Context<Self>) {
        let read = std::fs::metadata(path)
            .map_err(|e| e.to_string())
            .and_then(|meta| {
                if meta.len() > MAX_FILE_BYTES {
                    Err("The file is too large to be a theme.".to_owned())
                } else {
                    std::fs::read_to_string(path).map_err(|e| e.to_string())
                }
            });
        let imported = match read.and_then(|text| parse(&text)) {
            Ok(imported) => imported,
            Err(reason) => {
                toast_error("Couldn't import the theme", Some(reason), cx);
                return;
            }
        };
        let want_dark = cx
            .try_global::<HushroomPalette>()
            .map(|p| p.dark)
            .unwrap_or(true);
        let (palette, twin) = if want_dark {
            (imported.dark, imported.light)
        } else {
            (imported.light, imported.dark)
        };
        let id = theme::next_custom_id(&self.layout.custom_themes);
        self.layout.custom_themes.push(CustomTheme {
            id: id.clone(),
            name: imported.name.clone(),
            base: theme::YAP.id,
            palette,
            twin: Some(twin),
        });
        self.layout.theme = Some(id);
        self.layout.use_anthos_palette = false;
        theme::apply_layout_globals(&self.layout, cx);
        self.schedule_save_layout(cx);
        toast_success(
            format!("Imported {}", imported.name),
            None::<SharedString>,
            cx,
        );
    }

    /// Writes the custom theme `id` to `path` as a Cordn theme file. Only a
    /// theme with both a light and a dark set can be written.
    pub fn export_cordn_theme(&mut self, id: &str, path: &Path, cx: &mut Context<Self>) {
        let Some(custom) = self.layout.custom_themes.iter().find(|c| c.id == id) else {
            return;
        };
        let Some(twin) = custom.twin else {
            toast_error(
                "Couldn't export the theme",
                Some("A Cordn theme has a light and a dark set, and this theme has only one."),
                cx,
            );
            return;
        };
        let (light, dark) = if custom.palette.dark {
            (twin, custom.palette)
        } else {
            (custom.palette, twin)
        };
        let radius = f32::from(self.layout.radius_preset.into_preset().pixels());
        let text = export(&custom.name, &light, &dark, radius);
        let name = custom.name.clone();
        match std::fs::write(path, text) {
            Ok(()) => toast_success(format!("Exported {name}"), None::<SharedString>, cx),
            Err(e) => toast_error("Couldn't export the theme", Some(e.to_string()), cx),
        };
    }
}
