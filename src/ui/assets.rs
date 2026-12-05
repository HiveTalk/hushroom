//! Bundled font registration and composite GPUI `AssetSource` serving Anthos
//! Lucide icons alongside Hushroom's embedded brand & channel SVGs.

use std::borrow::Cow;

use kit::core::AssetSourceExt;
use kit::icons::IconAssetSource;
use gpui::{App, AssetSource, SharedString};

/// Bundled variable-weight DM Sans font faces shipped in `ui/fonts/`.
const DM_SANS_REGULAR: &[u8] = include_bytes!("../../ui/fonts/DMSans[opsz,wght].ttf");
const DM_SANS_ITALIC: &[u8] = include_bytes!("../../ui/fonts/DMSans-Italic[opsz,wght].ttf");

/// Registers Hushroom's bundled DM Sans typefaces with GPUI's text system.
pub fn register_fonts(cx: &App) {
    let fonts = vec![
        Cow::Borrowed(DM_SANS_REGULAR),
        Cow::Borrowed(DM_SANS_ITALIC),
    ];
    if let Err(error) = cx.text_system().add_fonts(fonts) {
        tracing::warn!(%error, "could not register bundled DM Sans fonts");
    }
}

/// Hushroom's own embedded SVG assets, under `"hushroom/<name>.svg"`.
#[derive(Clone, Copy, Debug, Default)]
pub struct HushroomIcons;

const HUSHROOM_SVGS: &[(&str, &[u8])] = &[
    ("hushroom/logo.svg", include_bytes!("../../ui/icons/logo.svg")),
    ("hushroom/discord.svg", include_bytes!("../../ui/icons/discord.svg")),
    ("hushroom/hash.svg", include_bytes!("../../ui/icons/hash.svg")),
    (
        "hushroom/hash-lock.svg",
        include_bytes!("../../ui/icons/hash-lock.svg"),
    ),
    (
        "hushroom/soundboard.svg",
        include_bytes!("../../ui/icons/soundboard.svg"),
    ),
    (
        "hushroom/eye-plus.svg",
        include_bytes!("../../ui/icons/eye-plus.svg"),
    ),
];

impl AssetSource for HushroomIcons {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        let trimmed = path.trim_start_matches('/');
        Ok(HUSHROOM_SVGS
            .iter()
            .find(|(key, _)| *key == trimmed)
            .map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        let prefix = path.trim_start_matches('/');
        Ok(HUSHROOM_SVGS
            .iter()
            .filter(|(key, _)| key.starts_with(prefix))
            .map(|(key, _)| SharedString::from(*key))
            .collect())
    }
}

/// Returns the combined `AssetSource` used by `gpui_platform::application().with_assets(...)`.
pub fn asset_source() -> impl AssetSource {
    IconAssetSource.before(HushroomIcons)
}
