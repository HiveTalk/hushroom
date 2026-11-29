use std::ops::Range;

use anthos_core::refine_style;
use gpui::{
    App, ElementId, FontWeight, HighlightStyle, IntoElement, RenderOnce, SharedString,
    StyleRefinement, Styled, Window,
};

/// Parses inline `**bold**` and `` `code` `` spans into plain text + [`HighlightStyle`] ranges.
pub fn parse_inline_markdown(
    input: &str,
    code_color: gpui::Hsla,
    code_bg: gpui::Hsla,
) -> (String, Vec<(Range<usize>, HighlightStyle)>) {
    let mut out = String::with_capacity(input.len());
    let mut spans: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
    let bytes = input.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        let rest = &input[i..];
        if let Some(after_tick) = rest.strip_prefix('`') {
            if let Some(close) = after_tick.find('`') {
                let inner = &after_tick[..close];
                if !inner.is_empty() {
                    let start = out.len();
                    out.push_str(inner);
                    let end = out.len();
                    spans.push((
                        start..end,
                        HighlightStyle {
                            color: Some(code_color),
                            background_color: Some(code_bg),
                            font_weight: Some(FontWeight::MEDIUM),
                            ..Default::default()
                        },
                    ));
                    i += 1 + close + 1;
                    continue;
                }
            }
        }
        if let Some(after_bold) = rest.strip_prefix("**") {
            if let Some(close) = after_bold.find("**") {
                let inner = &after_bold[..close];
                if !inner.is_empty() {
                    let start = out.len();
                    out.push_str(inner);
                    let end = out.len();
                    spans.push((
                        start..end,
                        HighlightStyle {
                            font_weight: Some(FontWeight::SEMIBOLD),
                            ..Default::default()
                        },
                    ));
                    i += 2 + close + 2;
                    continue;
                }
            }
        }
        if let Some(ch) = rest.chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }

    (out, spans)
}

/// Pure-Rust structured Markdown renderer designed for AI assistant & technical chat messages.
#[derive(IntoElement)]
pub struct ChatMarkdown {
    id: ElementId,
    markdown: SharedString,
    style: StyleRefinement,
}

impl ChatMarkdown {
    pub fn new(id: impl Into<ElementId>, markdown: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            markdown: markdown.into(),
            style: StyleRefinement::default(),
        }
    }
}

impl Styled for ChatMarkdown {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for ChatMarkdown {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        refine_style(crate::markdown::MarkdownView::new(self.id, self.markdown), &self.style)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_inline_bold_and_code_without_overlapping_ranges() {
        let c = gpui::transparent_black();
        let (plain, spans) = parse_inline_markdown(
            "Updated `SmoothScrollState` with **post-layout** glide.",
            c,
            c,
        );
        assert_eq!(plain, "Updated SmoothScrollState with post-layout glide.");
        assert_eq!(spans.len(), 2);
        assert_eq!(&plain[spans[0].0.clone()], "SmoothScrollState");
        assert_eq!(&plain[spans[1].0.clone()], "post-layout");
    }
}
