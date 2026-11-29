//! Composable [`gpui::AssetSource`] chaining and text-system health diagnostics.

use std::borrow::Cow;
use std::collections::HashSet;

use gpui::{AssetSource, SharedString, Window};

/// Composite [`AssetSource`] that queries `primary` first and delegates to `fallback`
/// whenever `primary.load(path)` returns `Ok(None)`.
#[derive(Clone, Copy, Debug, Default)]
pub struct ChainedAssets<A, B> {
    pub primary: A,
    pub fallback: B,
}

impl<A: AssetSource, B: AssetSource> AssetSource for ChainedAssets<A, B> {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        match self.primary.load(path)? {
            Some(bytes) => Ok(Some(bytes)),
            None => self.fallback.load(path),
        }
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        let mut merged = self.primary.list(path)?;
        let mut seen: HashSet<SharedString> = merged.iter().cloned().collect();
        for entry in self.fallback.list(path)? {
            if seen.insert(entry.clone()) {
                merged.push(entry);
            }
        }
        Ok(merged)
    }
}

/// Chain two [`AssetSource`] providers so `primary` resolves before `fallback`.
pub fn chain_assets<A: AssetSource, B: AssetSource>(
    primary: A,
    fallback: B,
) -> ChainedAssets<A, B> {
    ChainedAssets { primary, fallback }
}

/// Ergonomic fluent adapter for chaining [`AssetSource`] implementations.
pub trait AssetSourceExt: AssetSource + Sized {
    /// Serve assets from `self` first, falling back to `fallback` when `self.load(path)` returns `Ok(None)`.
    fn before<B: AssetSource>(self, fallback: B) -> ChainedAssets<Self, B> {
        chain_assets(self, fallback)
    }
}

impl<T: AssetSource> AssetSourceExt for T {}

/// Verify that GPUI's [`Window`] text system has discovered at least one font family.
///
/// Returns `Ok(family_count)` when healthy, or an actionable static error message if
/// the platform text system registered zero fonts.
pub fn verify_text_system(window: &Window) -> Result<usize, &'static str> {
    let fonts = window.text_system().all_font_names();
    if fonts.is_empty() {
        Err("GPUI text system reported zero font families; enable gpui_platform font features.")
    } else {
        Ok(fonts.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MemSource(&'static [(&'static str, &'static [u8])]);

    impl AssetSource for MemSource {
        fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
            Ok(self
                .0
                .iter()
                .find(|(k, _)| *k == path)
                .map(|(_, v)| Cow::Borrowed(*v)))
        }

        fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
            Ok(self
                .0
                .iter()
                .filter(|(k, _)| k.starts_with(path))
                .map(|(k, _)| SharedString::new_static(k))
                .collect())
        }
    }

    #[test]
    fn chained_assets_prefers_primary_and_deduplicates_list() {
        let primary = MemSource(&[("icons/check.svg", b"primary"), ("icons/star.svg", b"star")]);
        let fallback = MemSource(&[("icons/check.svg", b"fallback"), ("fonts/ui.ttf", b"ttf")]);
        let chained = primary.before(fallback);

        assert_eq!(
            &*chained.load("icons/check.svg").unwrap().unwrap(),
            b"primary"
        );
        assert_eq!(&*chained.load("fonts/ui.ttf").unwrap().unwrap(), b"ttf");
        assert!(chained.load("missing.svg").unwrap().is_none());

        let all = chained.list("").unwrap();
        assert_eq!(all.len(), 3);
    }
}
