use std::ops::Range;

use anthos_core::Theme;
use gpui::{
    px, FontStyle, FontWeight, HighlightStyle, Hsla, SharedString, StrikethroughStyle, StyledText,
    UnderlineStyle,
};

/// Theme-resolved inline highlight colors passed to [`parse_inline_markdown_spans`].
#[derive(Clone, Copy, Debug)]
pub struct InlineMarkdownPalette {
    pub strong_fg: Hsla,
    pub code_fg: Hsla,
    pub code_bg: Hsla,
    pub link_fg: Hsla,
    pub muted_fg: Hsla,
}

impl InlineMarkdownPalette {
    pub fn from_theme(theme: &Theme, muted: bool) -> Self {
        Self {
            strong_fg: theme.foreground,
            code_fg: theme.foreground,
            code_bg: if muted {
                theme.secondary.opacity(0.75)
            } else {
                theme.muted.opacity(0.9)
            },
            link_fg: theme.primary,
            muted_fg: theme.muted_foreground,
        }
    }
}

/// Parses inline Markdown markers into clean display text and non-overlapping GPUI [`HighlightStyle`] byte ranges.
pub fn parse_inline_markdown_spans(
    input: &str,
    palette: InlineMarkdownPalette,
) -> (String, Vec<(Range<usize>, HighlightStyle)>) {
    let mut out = String::with_capacity(input.len());
    let mut spans: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
    let mut i = 0usize;

    while i < input.len() {
        let rest = &input[i..];

        // 1. Inline code: `...`
        if let Some(after_tick) = rest.strip_prefix('`')
            && let Some(close) = after_tick.find('`')
        {
            let inner = &after_tick[..close];
            if !inner.is_empty() && !inner.contains('\n') {
                let start = out.len();
                out.push_str(inner);
                let end = out.len();
                spans.push((
                    start..end,
                    HighlightStyle {
                        color: Some(palette.code_fg),
                        background_color: Some(palette.code_bg),
                        font_weight: Some(FontWeight::MEDIUM),
                        ..Default::default()
                    },
                ));
                i += 1 + close + 1;
                continue;
            }
        }

        // 2. Bold + Italic: ***...***
        if let Some(after_bi) = rest.strip_prefix("***")
            && let Some(close) = after_bi.find("***")
        {
            let inner = &after_bi[..close];
            if !inner.is_empty() {
                let start = out.len();
                out.push_str(inner);
                let end = out.len();
                spans.push((
                    start..end,
                    HighlightStyle {
                        color: Some(palette.strong_fg),
                        font_weight: Some(FontWeight::SEMIBOLD),
                        font_style: Some(FontStyle::Italic),
                        ..Default::default()
                    },
                ));
                i += 3 + close + 3;
                continue;
            }
        }

        // 3. Bold: **...** or __...__
        if let Some((delim_len, after_bold)) = rest
            .strip_prefix("**")
            .map(|s| (2usize, s))
            .or_else(|| rest.strip_prefix("__").map(|s| (2usize, s)))
        {
            let marker = &rest[..delim_len];
            if let Some(close) = after_bold.find(marker) {
                let inner = &after_bold[..close];
                if !inner.is_empty() {
                    let start = out.len();
                    out.push_str(inner);
                    let end = out.len();
                    spans.push((
                        start..end,
                        HighlightStyle {
                            color: Some(palette.strong_fg),
                            font_weight: Some(FontWeight::SEMIBOLD),
                            ..Default::default()
                        },
                    ));
                    i += delim_len + close + delim_len;
                    continue;
                }
            }
        }

        // 4. Strikethrough: ~~...~~
        if let Some(after_strike) = rest.strip_prefix("~~")
            && let Some(close) = after_strike.find("~~")
        {
            let inner = &after_strike[..close];
            if !inner.is_empty() {
                let start = out.len();
                out.push_str(inner);
                let end = out.len();
                spans.push((
                    start..end,
                    HighlightStyle {
                        color: Some(palette.muted_fg),
                        strikethrough: Some(StrikethroughStyle {
                            thickness: px(1.0),
                            color: Some(palette.muted_fg),
                        }),
                        ..Default::default()
                    },
                ));
                i += 2 + close + 2;
                continue;
            }
        }

        // 5. Markdown Links: [label](url)
        if let Some(after_br) = rest.strip_prefix('[')
            && let Some(close_br) = after_br.find("](")
        {
            let label = &after_br[..close_br];
            let after_paren = &after_br[close_br + 2..];
            if let Some(close_paren) = after_paren.find(')')
                && !label.is_empty()
                && !label.contains('\n')
            {
                let start = out.len();
                let (clean_lbl, _) = parse_inline_markdown_spans(label, palette);
                out.push_str(&clean_lbl);
                let end = out.len();
                if end > start {
                    spans.push((
                        start..end,
                        HighlightStyle {
                            color: Some(palette.link_fg),
                            font_weight: Some(FontWeight::MEDIUM),
                            underline: Some(UnderlineStyle {
                                thickness: px(1.0),
                                color: Some(palette.link_fg),
                                wavy: false,
                            }),
                            ..Default::default()
                        },
                    ));
                }
                i += 1 + close_br + 2 + close_paren + 1;
                continue;
            }
        }

        // 6. Single-asterisk Italic: *...* (must flank non-whitespace on same line)
        if let Some(after_star) = rest.strip_prefix('*')
            && !after_star.starts_with('*')
            && after_star.chars().next().is_some_and(|c| !c.is_whitespace())
            && let Some(close) = after_star.find('*')
        {
            let inner = &after_star[..close];
            if !inner.is_empty()
                && !inner.contains('\n')
                && inner.chars().last().is_some_and(|c| !c.is_whitespace())
            {
                let start = out.len();
                out.push_str(inner);
                let end = out.len();
                spans.push((
                    start..end,
                    HighlightStyle {
                        font_style: Some(FontStyle::Italic),
                        ..Default::default()
                    },
                ));
                i += 1 + close + 1;
                continue;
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

/// Builds a GPUI [`StyledText`] element from inline Markdown text using semantic theme tokens.
pub fn styled_inline_markdown(raw_text: &str, theme: &Theme, muted: bool) -> StyledText {
    let (plain, highlights) =
        parse_inline_markdown_spans(raw_text, InlineMarkdownPalette::from_theme(theme, muted));
    let shared = SharedString::from(plain);
    if highlights.is_empty() {
        StyledText::new(shared)
    } else {
        StyledText::new(shared).with_highlights(highlights)
    }
}
