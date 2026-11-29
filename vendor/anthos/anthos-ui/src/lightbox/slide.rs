use std::fmt;
use std::sync::Arc;

use anthos_core::Theme;
use gpui::{div, prelude::*, px, AnyElement, FontWeight, IntoElement, SharedString};

pub const MIN_ZOOM_PERCENT: u32 = 50;
pub const MAX_ZOOM_PERCENT: u32 = 300;
pub const ZOOM_STEP_PERCENT: u32 = 25;

pub fn clamp_zoom_percent(zoom: u32) -> u32 {
    zoom.clamp(MIN_ZOOM_PERCENT, MAX_ZOOM_PERCENT)
}

/// Metadata and vector/element preview specification for a single [`Lightbox`] slide.
#[derive(Clone)]
pub struct LightboxSlide {
    pub title: SharedString,
    pub caption: Option<SharedString>,
    pub dimensions_label: Option<SharedString>,
    pub preview_tone: usize,
    preview_fn: Option<Arc<dyn Fn(u32, &Theme) -> AnyElement + 'static>>,
}

impl fmt::Debug for LightboxSlide {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LightboxSlide")
            .field("title", &self.title)
            .field("caption", &self.caption)
            .field("dimensions_label", &self.dimensions_label)
            .field("preview_tone", &self.preview_tone)
            .finish()
    }
}

impl LightboxSlide {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            caption: None,
            dimensions_label: None,
            preview_tone: 0,
            preview_fn: None,
        }
    }

    pub fn caption(mut self, caption: impl Into<SharedString>) -> Self {
        self.caption = Some(caption.into());
        self
    }

    pub fn dimensions_label(mut self, label: impl Into<SharedString>) -> Self {
        self.dimensions_label = Some(label.into());
        self
    }

    pub fn preview_tone(mut self, tone: usize) -> Self {
        self.preview_tone = tone;
        self
    }

    pub fn custom_preview<E: IntoElement>(
        mut self,
        builder: impl Fn(u32, &Theme) -> E + 'static,
    ) -> Self {
        self.preview_fn = Some(Arc::new(move |zoom, theme| {
            builder(zoom, theme).into_any_element()
        }));
        self
    }

    /// Render the slide's custom element or a procedural GPU schematic scaled by `zoom_percent`.
    pub fn render_preview(&self, zoom_percent: u32, theme: &Theme) -> AnyElement {
        let clamped = clamp_zoom_percent(zoom_percent);
        if let Some(ref f) = self.preview_fn {
            return f(clamped, theme);
        }
        let scale = clamped as f32 / 100.0;
        let accent = theme.chart[self.preview_tone % 5];
        let secondary = theme.chart[(self.preview_tone + 2) % 5];
        let w = (380.0 * scale).round();
        let h = (216.0 * scale).round();
        let node_h = (52.0 * scale).max(26.0);

        div()
            .w(px(w))
            .h(px(h))
            .flex_shrink_0()
            .rounded(theme.radius_lg())
            .border_1()
            .border_color(accent.opacity(0.45))
            .bg(theme.card)
            .p_4()
            .overflow_hidden()
            .flex()
            .flex_col()
            .justify_between()
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .size(px(8.0))
                                    .flex_shrink_0()
                                    .rounded(theme.radius_full())
                                    .bg(accent),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.foreground)
                                    .child(self.title.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(SharedString::from(format!("{clamped}%"))),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .h(px(node_h))
                            .rounded(theme.radius_md())
                            .border_1()
                            .border_color(accent.opacity(0.40))
                            .bg(accent.opacity(0.14)),
                    )
                    .child(div().w(px(18.0)).h(px(2.0)).bg(accent.opacity(0.65)))
                    .child(
                        div()
                            .flex_1()
                            .h(px(node_h))
                            .rounded(theme.radius_md())
                            .border_1()
                            .border_color(secondary.opacity(0.40))
                            .bg(secondary.opacity(0.14)),
                    )
                    .child(div().w(px(18.0)).h(px(2.0)).bg(secondary.opacity(0.65)))
                    .child(
                        div()
                            .flex_1()
                            .h(px(node_h))
                            .rounded(theme.radius_md())
                            .border_1()
                            .border_color(theme.border)
                            .bg(theme.muted.opacity(0.65)),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .h(px(6.0))
                    .rounded(theme.radius_full())
                    .bg(theme.muted)
                    .overflow_hidden()
                    .child(
                        div()
                            .w(px((w * 0.58).max(24.0)))
                            .h_full()
                            .rounded(theme.radius_full())
                            .bg(accent.opacity(0.75)),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_clamps_within_supported_bounds() {
        assert_eq!(clamp_zoom_percent(10), 50);
        assert_eq!(clamp_zoom_percent(125), 125);
        assert_eq!(clamp_zoom_percent(480), 300);
    }
}
