//! Bundled font registration and composite GPUI `AssetSource` serving Anthos
//! Lucide icons alongside Yapfast's embedded brand & channel SVGs.

use std::borrow::Cow;

use anthos_core::AssetSourceExt;
use anthos_icons::IconAssetSource;
use gpui::{App, AssetSource, SharedString};

/// Bundled variable-weight DM Sans font faces shipped in `ui/fonts/`.
const DM_SANS_REGULAR: &[u8] = include_bytes!("../../ui/fonts/DMSans[opsz,wght].ttf");
const DM_SANS_ITALIC: &[u8] = include_bytes!("../../ui/fonts/DMSans-Italic[opsz,wght].ttf");

/// Registers Yapfast's bundled DM Sans typefaces with GPUI's text system.
pub fn register_fonts(cx: &App) {
    let fonts = vec![
        Cow::Borrowed(DM_SANS_REGULAR),
        Cow::Borrowed(DM_SANS_ITALIC),
    ];
    if let Err(error) = cx.text_system().add_fonts(fonts) {
        tracing::warn!(%error, "could not register bundled DM Sans fonts");
    }
}

/// Embedded Yapfast-specific SVG assets under `"yapfast/<name>.svg"`.
#[derive(Clone, Copy, Debug, Default)]
pub struct YapfastIcons;

const YAPFAST_SVGS: &[(&str, &[u8])] = &[
    ("yapfast/logo.svg", include_bytes!("../../ui/icons/logo.svg")),
    ("yapfast/discord.svg", include_bytes!("../../ui/icons/discord.svg")),
    ("yapfast/hash.svg", include_bytes!("../../ui/icons/hash.svg")),
    (
        "yapfast/hash-lock.svg",
        include_bytes!("../../ui/icons/hash-lock.svg"),
    ),
    (
        "yapfast/soundboard.svg",
        include_bytes!("../../ui/icons/soundboard.svg"),
    ),
    (
        "yapfast/eye-plus.svg",
        include_bytes!("../../ui/icons/eye-plus.svg"),
    ),
];

impl AssetSource for YapfastIcons {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        let trimmed = path.trim_start_matches('/');
        Ok(YAPFAST_SVGS
            .iter()
            .find(|(key, _)| *key == trimmed)
            .map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        let prefix = path.trim_start_matches('/');
        Ok(YAPFAST_SVGS
            .iter()
            .filter(|(key, _)| key.starts_with(prefix))
            .map(|(key, _)| SharedString::from(*key))
            .collect())
    }
}

/// Returns the combined `AssetSource` used by `gpui_platform::application().with_assets(...)`.
pub fn asset_source() -> impl AssetSource {
    IconAssetSource.before(YapfastIcons)
}
