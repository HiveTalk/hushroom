//! Lucide icons (ISC licensed) rendered as GPU vector paths, with individual
//! dead-strippable SVG constants and an optional [`gpui::AssetSource`] adapter.

mod asset_source;
mod icon;
pub mod icons_data;

pub use asset_source::IconAssetSource;
pub use icon::{Icon, Lucide};
