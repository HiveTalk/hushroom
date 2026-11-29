//! Semantic typographic role scale (`TextRole` / `TextSpec`) driven by [`Theme`].

use std::sync::Arc;

use gpui::{px, FontFeatures, FontWeight, Pixels, SharedString};

use crate::Theme;

/// Semantic typographic hierarchy roles shared across `anthos-ui` and apps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum TextRole {
    Display,
    H1,
    H2,
    H3,
    Title,
    #[default]
    Body,
    BodySm,
    Label,
    Caption,
    Code,
    Metric,
}

impl TextRole {
    pub const ALL: [Self; 11] = [
        Self::Display,
        Self::H1,
        Self::H2,
        Self::H3,
        Self::Title,
        Self::Body,
        Self::BodySm,
        Self::Label,
        Self::Caption,
        Self::Code,
        Self::Metric,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Display => "Display",
            Self::H1 => "H1",
            Self::H2 => "H2",
            Self::H3 => "H3",
            Self::Title => "Title",
            Self::Body => "Body",
            Self::BodySm => "BodySm",
            Self::Label => "Label",
            Self::Caption => "Caption",
            Self::Code => "Code",
            Self::Metric => "Metric",
        }
    }
}

/// Concrete resolved typographic tokens for a [`TextRole`] under a given [`Theme`].
#[derive(Clone, Debug, PartialEq)]
pub struct TextSpec {
    pub role: TextRole,
    pub size: Pixels,
    pub line_height: Pixels,
    pub weight: FontWeight,
    pub font_family: SharedString,
    pub tabular_nums: bool,
}

impl TextSpec {
    /// OpenType feature list enabling tabular numerals (`tnum`) when `tabular_nums` is set.
    pub fn font_features(&self) -> FontFeatures {
        if self.tabular_nums {
            FontFeatures(Arc::new(vec![("tnum".to_string(), 1)]))
        } else {
            FontFeatures::default()
        }
    }
}

impl Theme {
    /// Resolves size, leading, weight, font family, and OpenType tabular numeral settings for `role`.
    pub fn text_spec(&self, role: TextRole) -> TextSpec {
        let lead_scale = self.profile.body_leading_scale();
        match role {
            TextRole::Display => TextSpec {
                role,
                size: px(36.0),
                line_height: px(42.0),
                weight: FontWeight::EXTRA_BOLD,
                font_family: self.font_sans.clone(),
                tabular_nums: false,
            },
            TextRole::H1 => TextSpec {
                role,
                size: px(30.0),
                line_height: px(36.0),
                weight: FontWeight::EXTRA_BOLD,
                font_family: self.font_sans.clone(),
                tabular_nums: false,
            },
            TextRole::H2 => TextSpec {
                role,
                size: px(24.0),
                line_height: px(30.0),
                weight: FontWeight::SEMIBOLD,
                font_family: self.font_sans.clone(),
                tabular_nums: false,
            },
            TextRole::H3 => TextSpec {
                role,
                size: px(20.0),
                line_height: px(26.0),
                weight: FontWeight::SEMIBOLD,
                font_family: self.font_sans.clone(),
                tabular_nums: false,
            },
            TextRole::Title => TextSpec {
                role,
                size: px(16.0),
                line_height: px(22.0),
                weight: FontWeight::SEMIBOLD,
                font_family: self.font_sans.clone(),
                tabular_nums: false,
            },
            TextRole::Body => TextSpec {
                role,
                size: px(15.0),
                line_height: px((22.0 * lead_scale).round()),
                weight: FontWeight::NORMAL,
                font_family: self.font_sans.clone(),
                tabular_nums: false,
            },
            TextRole::BodySm => TextSpec {
                role,
                size: px(13.5),
                line_height: px((19.0 * lead_scale).round()),
                weight: FontWeight::NORMAL,
                font_family: self.font_sans.clone(),
                tabular_nums: false,
            },
            TextRole::Label => TextSpec {
                role,
                size: px(13.0),
                line_height: px(18.0),
                weight: FontWeight::MEDIUM,
                font_family: self.font_sans.clone(),
                tabular_nums: false,
            },
            TextRole::Caption => TextSpec {
                role,
                size: px(12.0),
                line_height: px(16.0),
                weight: FontWeight::NORMAL,
                font_family: self.font_sans.clone(),
                tabular_nums: false,
            },
            TextRole::Code => TextSpec {
                role,
                size: px(12.5),
                line_height: px(18.0),
                weight: FontWeight::SEMIBOLD,
                font_family: self.font_mono.clone(),
                tabular_nums: true,
            },
            TextRole::Metric => TextSpec {
                role,
                size: px(24.0),
                line_height: px(28.0),
                weight: FontWeight::BOLD,
                font_family: self.font_sans.clone(),
                tabular_nums: true,
            },
        }
    }
}
