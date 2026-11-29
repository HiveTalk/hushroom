//! Syntax-highlighted code & diff block matching `shadcn/ui` v4 (`registry/bases/radix/ui/code-block.tsx`).

mod render;

use anthos_core::{ControlSize, Sizable};
use anthos_syntax::SyntaxLang;
use gpui::{ElementId, IntoElement, SharedString, StyleRefinement, Styled};

/// Per-line diff / emphasis state inside a [`CodeBlock`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CodeLineDiff {
    #[default]
    Context,
    Added,
    Removed,
    Highlighted,
}

#[derive(IntoElement)]
pub struct CodeBlock {
    pub(super) id: ElementId,
    pub(super) source: SharedString,
    pub(super) lang: Option<SyntaxLang>,
    pub(super) filename: Option<SharedString>,
    pub(super) show_line_numbers: bool,
    pub(super) parse_unified_diff: bool,
    pub(super) highlighted_lines: Vec<usize>,
    pub(super) compact: bool,
    pub(super) size: ControlSize,
    pub(super) style: StyleRefinement,
}

impl CodeBlock {
    pub fn new(id: impl Into<ElementId>, source: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            source: source.into(),
            lang: None,
            filename: None,
            show_line_numbers: true,
            parse_unified_diff: false,
            highlighted_lines: Vec::new(),
            compact: false,
            size: ControlSize::default(),
            style: StyleRefinement::default(),
        }
    }

    pub fn lang(mut self, lang: SyntaxLang) -> Self {
        self.lang = Some(lang);
        self
    }

    pub fn filename(mut self, filename: impl Into<SharedString>) -> Self {
        self.filename = Some(filename.into());
        self
    }

    pub fn line_numbers(mut self, show: bool) -> Self {
        self.show_line_numbers = show;
        self
    }

    /// Parse leading `+ ` and `- ` unified diff prefixes into green/red tinted diff rows
    /// while highlighting the underlying Rust / TOML / Shell tokens cleanly.
    pub fn unified_diff(mut self, enabled: bool) -> Self {
        self.parse_unified_diff = enabled;
        self
    }

    /// Highlight 1-based line numbers (`1, 2, ...`).
    pub fn highlight_lines(mut self, lines: impl IntoIterator<Item = usize>) -> Self {
        self.highlighted_lines = lines.into_iter().collect();
        self
    }

    pub fn compact(mut self, compact: bool) -> Self {
        self.compact = compact;
        self
    }
}

impl Sizable for CodeBlock {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
}

impl Styled for CodeBlock {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}
