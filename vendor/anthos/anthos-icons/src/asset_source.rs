//! GPUI [`AssetSource`] adapter exposing embedded [`Lucide`] SVGs at `"icons/<name>.svg"` and `"lucide/<name>.svg"`.

use std::borrow::Cow;

use gpui::{AssetSource, SharedString};

use crate::Lucide;

/// Zero-dependency [`AssetSource`] serving every embedded [`Lucide`] vector icon
/// under `"icons/<name>.svg"` or `"lucide/<name>.svg"`.
///
/// Compose with application font/image assets using [`anthos_core::AssetSourceExt::before`]:
/// ```ignore
/// use anthos_core::AssetSourceExt;
/// use anthos_icons::IconAssetSource;
///
/// let assets = IconAssetSource.before(my_app_assets);
/// ```
#[derive(Clone, Copy, Debug, Default)]
pub struct IconAssetSource;

impl AssetSource for IconAssetSource {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        let trimmed = path.trim_start_matches('/');
        let Some(rest) = trimmed
            .strip_prefix("icons/")
            .or_else(|| trimmed.strip_prefix("lucide/"))
        else {
            return Ok(None);
        };
        let Some(stem) = rest.strip_suffix(".svg") else {
            return Ok(None);
        };
        Ok(Lucide::from_name(stem).map(|icon| Cow::Borrowed(icon.svg_str().as_bytes())))
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        let prefix = path.trim_start_matches('/');
        let namespace = if prefix.starts_with("lucide") {
            "lucide"
        } else {
            "icons"
        };
        Ok(Lucide::ALL
            .iter()
            .map(|icon| SharedString::from(format!("{namespace}/{}.svg", icon.name())))
            .filter(|entry| entry.as_str().starts_with(prefix))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use gpui::AssetSource;

    use super::*;

    #[test]
    fn loads_and_lists_icons_and_lucide_namespaces() {
        let src = IconAssetSource;
        let search_bytes = src.load("icons/search.svg").unwrap().expect("icons/search.svg");
        assert_eq!(&*search_bytes, Lucide::Search.svg_str().as_bytes());

        let kebab_bytes = src
            .load("lucide/arrow-up-down.svg")
            .unwrap()
            .expect("lucide/arrow-up-down.svg");
        assert_eq!(&*kebab_bytes, Lucide::ArrowUpDown.svg_str().as_bytes());

        assert!(src.load("fonts/inter.ttf").unwrap().is_none());
        assert!(src.load("icons/does-not-exist.svg").unwrap().is_none());

        let icons_list = src.list("icons/").unwrap();
        assert_eq!(icons_list.len(), Lucide::ALL.len());

        let lucide_list = src.list("lucide/").unwrap();
        assert_eq!(lucide_list.len(), Lucide::ALL.len());

        assert!(src.list("fonts/").unwrap().is_empty());
    }
}
