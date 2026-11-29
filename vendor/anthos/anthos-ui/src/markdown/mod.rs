//! Pure-Rust GPU Markdown Engine (`anthos_ui::markdown`).
//!
//! Renders CommonMark + GitHub-Flavored Markdown directly into GPUI's layout and text shaping
//! pipeline (`StyledText::with_highlights` + `anthos_syntax` `CodeBlock`) with zero external
//! parser crates and streaming-safe resilience for unclosed code fences.
//!
//! Supported constructs:
//! - Inline spans: `**bold**`, `__bold__`, `*italic*`, `***bold italic***`, `` `inline code` ``,
//!   `~~strikethrough~~`, and `[label](url)` links.
//! - Block elements: `#`..`####` headings, multi-line paragraphs, bullet/ordered/task lists
//!   (`- [ ]` / `- [x]`), `> [!NOTE|TIP|IMPORTANT|WARNING|CAUTION]` GFM callouts, blockquotes,
//!   GFM tables (`| col | col |`), `---` dividers, and syntax-highlighted fenced `CodeBlock`s.

mod blocks;
mod inline;
mod parser;

pub use inline::{parse_inline_markdown_spans, styled_inline_markdown, InlineMarkdownPalette};
pub use parser::{parse_markdown_document, MarkdownBlock, MarkdownListKind};

use anthos_core::{refine_style, ActiveTheme};
use gpui::{
    div, prelude::*, px, AnyElement, App, ElementId, IntoElement, RenderOnce, SharedString,
    StyleRefinement, Styled, Window,
};

use crate::separator::Separator;

use blocks::{
    render_callout_block, render_code_block, render_heading_block, render_list_block,
    render_table_block,
};

/// Native 240Hz GPU Markdown component for Chat turns, `<think>` disclosures, Stage briefs, and Docs.
#[derive(IntoElement)]
pub struct MarkdownView {
    id: ElementId,
    markdown: SharedString,
    compact: bool,
    muted: bool,
    style: StyleRefinement,
}

impl MarkdownView {
    pub fn new(id: impl Into<ElementId>, markdown: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            markdown: markdown.into(),
            compact: false,
            muted: false,
            style: StyleRefinement::default(),
        }
    }

    /// Render with tighter `text_xs` / `gap_1p5` density for Stage cards and reasoning traces.
    pub fn compact(mut self, compact: bool) -> Self {
        self.compact = compact;
        self
    }

    /// Render base prose in `theme.muted_foreground` while keeping bold/code spans crisp.
    pub fn muted(mut self, muted: bool) -> Self {
        self.muted = muted;
        self
    }
}

impl Styled for MarkdownView {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for MarkdownView {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let parsed = parse_markdown_document(self.markdown.as_ref());
        let base_fg = if self.muted {
            theme.muted_foreground
        } else {
            theme.foreground
        };

        let mut children: Vec<AnyElement> = Vec::with_capacity(parsed.len());
        let mut code_idx = 0usize;

        for block in parsed {
            match block {
                MarkdownBlock::Heading { level, text } => {
                    children.push(render_heading_block(level, &text, self.compact, &theme));
                }

                MarkdownBlock::Paragraph(text) => {
                    let mut p = div()
                        .w_full()
                        .min_w_0()
                        .text_color(base_fg)
                        .child(styled_inline_markdown(&text, &theme, self.muted));
                    p = if self.compact {
                        p.text_xs().line_height(px(18.0))
                    } else {
                        p.text_sm().line_height(px(21.0))
                    };
                    children.push(p.into_any_element());
                }

                MarkdownBlock::Callout { kind, body } => {
                    children.push(render_callout_block(kind, &body, &theme));
                }

                MarkdownBlock::Blockquote(text) => {
                    let mut bq_text = div()
                        .flex_1()
                        .min_w_0()
                        .text_color(theme.muted_foreground)
                        .child(styled_inline_markdown(&text, &theme, true));
                    bq_text = if self.compact {
                        bq_text.text_xs().line_height(px(18.0))
                    } else {
                        bq_text.text_sm().line_height(px(20.0))
                    };
                    let bq = div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .items_stretch()
                        .gap_3()
                        .py_0p5()
                        .child(
                            div()
                                .w(px(3.0))
                                .flex_shrink_0()
                                .rounded(theme.radius_full())
                                .bg(theme.primary.opacity(0.55)),
                        )
                        .child(bq_text);
                    children.push(bq.into_any_element());
                }

                MarkdownBlock::Code { lang, source } => {
                    children.push(render_code_block(&self.id, &mut code_idx, &lang, &source));
                }

                MarkdownBlock::Table { headers, rows } => {
                    children.push(render_table_block(&headers, &rows, &theme));
                }

                MarkdownBlock::List(items) => {
                    children.push(render_list_block(
                        items,
                        self.compact,
                        self.muted,
                        base_fg,
                        &theme,
                    ));
                }

                MarkdownBlock::Rule => {
                    children.push(Separator::horizontal().into_any_element());
                }
            }
        }

        let root = div()
            .id(self.id)
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(if self.compact { px(6.0) } else { px(8.0) })
            .children(children);

        refine_style(root, &self.style)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_palette() -> InlineMarkdownPalette {
        let c = gpui::transparent_black();
        InlineMarkdownPalette {
            strong_fg: c,
            code_fg: c,
            code_bg: c,
            link_fg: c,
            muted_fg: c,
        }
    }

    #[test]
    fn parses_bold_italic_code_links_and_strikethrough() {
        let (plain, spans) = parse_inline_markdown_spans(
            "Ready! **Whiteboards**, **Code**, *KPI Strip*, `SurfaceDocument`, ~~Legacy~~, and [Docs](https://anthos.local).",
            test_palette(),
        );
        assert_eq!(
            plain,
            "Ready! Whiteboards, Code, KPI Strip, SurfaceDocument, Legacy, and Docs."
        );
        assert_eq!(spans.len(), 6);
        assert_eq!(&plain[spans[0].0.clone()], "Whiteboards");
        assert_eq!(&plain[spans[1].0.clone()], "Code");
        assert_eq!(&plain[spans[2].0.clone()], "KPI Strip");
        assert_eq!(&plain[spans[3].0.clone()], "SurfaceDocument");
        assert_eq!(&plain[spans[4].0.clone()], "Legacy");
        assert_eq!(&plain[spans[5].0.clone()], "Docs");
    }

    #[test]
    fn parses_blocks_tables_callouts_tasks_and_streaming_fences() {
        let md = concat!(
            "# Anthos Engine\n\n",
            "> [!IMPORTANT]\n",
            "> Keep **pure-Rust** boundaries.\n\n",
            "- [x] Stage A complete\n",
            "- [ ] Stage C in flight\n\n",
            "| Crate | Layer |\n",
            "| --- | --- |\n",
            "| `anthos-ui` | L3 |\n\n",
            "```rust\nfn main() {}\n"
        );
        let blocks = parse_markdown_document(md);
        assert_eq!(blocks.len(), 5);
        assert!(matches!(&blocks[0], MarkdownBlock::Heading { level: 1, .. }));
        assert!(matches!(&blocks[1], MarkdownBlock::Callout { kind, .. } if kind == "IMPORTANT"));
        assert!(matches!(&blocks[2], MarkdownBlock::List(items) if items.len() == 2));
        assert!(matches!(&blocks[3], MarkdownBlock::Table { headers, rows } if headers.len() == 2 && rows.len() == 1));
        assert!(matches!(&blocks[4], MarkdownBlock::Code { lang, .. } if lang == "rust"));
    }
}
