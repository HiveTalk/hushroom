//! Pure-Rust Lossless Concrete Syntax Tree (`Red-Green` CST, `anthos_syntax::cst`).
//!
//! Zero-C-dependency, `rowan` + `tree-sitter`-inspired lossless syntax tree where:
//! - Every byte of source code (whitespace, comments, punctuation, identifiers, and broken tokens)
//!   is preserved in `Arc`-shared [`GreenNode`] / [`GreenToken`] nodes (`tree.byte_len() == src.len()`).
//! - Unmatched or unclosed delimiters produce [`CstKind::ErrorNode`] subtrees without dropping
//!   downstream functions, structs, or sections.
//! - Localized edits reuse unchanged top-level `Arc<GreenNode>` items in `O(1)` via [`EditDelta`].

mod expr_parser;
mod incremental;
pub mod injections;
mod parser;
mod parser_items;
pub mod queries;
pub mod structural_search;
#[cfg(test)]
mod tests;

use std::ops::Range;
use std::sync::Arc;

use crate::{SyntaxLang, TokenKind};

pub use injections::{
    extract_injections, tokenize_with_injections, LanguageInjection,
};
pub use queries::{
    cst_error_ranges, enclosing_nodes_at_offset, expand_selection_range, shrink_selection_range,
};
pub use structural_search::{
    find_structural_matches, replace_structural_matches, select_text_object, StructuralMatch,
    TextObjectKind,
};

/// Node and token kinds inside a lossless [`SyntaxTree`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CstKind {
    // Composite CST nodes
    SourceFile,
    ModuleItem,
    StructItem,
    EnumItem,
    TraitItem,
    ImplItem,
    FnItem,
    MethodItem,
    ClassItem,
    InterfaceItem,
    TypeAliasItem,
    ConstItem,
    HeadingSection,
    TomlTable,
    CodeFenceBlock,
    Block,
    ParenList,
    BracketList,
    AttributeItem,
    CallExpr,
    MacroInvokeExpr,
    MatchExpr,
    MatchArm,
    ClosureExpr,
    TypeAnnotation,
    LetBinding,
    StatementOrItem,
    ErrorNode,
    // Leaf CST tokens
    Trivia,
    Identifier,
    Punctuation,
    LexToken(TokenKind),
}

impl CstKind {
    pub fn is_item_kind(self) -> bool {
        matches!(
            self,
            Self::ModuleItem
                | Self::StructItem
                | Self::EnumItem
                | Self::TraitItem
                | Self::ImplItem
                | Self::FnItem
                | Self::MethodItem
                | Self::ClassItem
                | Self::InterfaceItem
                | Self::TypeAliasItem
                | Self::ConstItem
                | Self::HeadingSection
                | Self::TomlTable
                | Self::CodeFenceBlock
        )
    }
}

/// Immutable leaf token storing exact source text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GreenToken {
    pub kind: CstKind,
    pub text: Arc<str>,
}

impl GreenToken {
    pub fn new(kind: CstKind, text: &str) -> Self {
        Self {
            kind,
            text: Arc::from(text),
        }
    }

    pub fn byte_len(&self) -> usize {
        self.text.len()
    }
}

/// Child element of a [`GreenNode`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GreenElement {
    Node(Arc<GreenNode>),
    Token(GreenToken),
}

impl GreenElement {
    pub fn byte_len(&self) -> usize {
        match self {
            Self::Node(n) => n.byte_len,
            Self::Token(t) => t.byte_len(),
        }
    }

    pub fn has_error(&self) -> bool {
        match self {
            Self::Node(n) => n.has_error || n.kind == CstKind::ErrorNode,
            Self::Token(t) => t.kind == CstKind::ErrorNode,
        }
    }

    pub fn kind(&self) -> CstKind {
        match self {
            Self::Node(n) => n.kind,
            Self::Token(t) => t.kind,
        }
    }
}

/// Immutable, position-independent (`Red-Green`) interior CST node shared via `Arc`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GreenNode {
    pub kind: CstKind,
    pub byte_len: usize,
    pub has_error: bool,
    pub label: Option<Arc<str>>,
    pub children: Vec<GreenElement>,
}

impl GreenNode {
    pub fn new(
        kind: CstKind,
        label: Option<Arc<str>>,
        children: Vec<GreenElement>,
    ) -> Arc<Self> {
        let byte_len = children.iter().map(GreenElement::byte_len).sum();
        let has_error = kind == CstKind::ErrorNode || children.iter().any(GreenElement::has_error);
        Arc::new(Self {
            kind,
            byte_len,
            has_error,
            label,
            children,
        })
    }

    pub fn write_text(&self, out: &mut String) {
        for child in &self.children {
            match child {
                GreenElement::Node(n) => n.write_text(out),
                GreenElement::Token(t) => out.push_str(&t.text),
            }
        }
    }
}

/// Byte-level edit description passed to [`SyntaxTree::reparse_incremental`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EditDelta {
    pub start_byte: usize,
    pub old_end_byte: usize,
    pub new_end_byte: usize,
}

/// Positioned (`Red`) projection of a [`GreenNode`] at an absolute byte span.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyntaxNodeSpan {
    pub kind: CstKind,
    pub byte_range: Range<usize>,
    pub label: Option<String>,
    pub has_error: bool,
    pub depth: usize,
}

/// Lossless, `Arc`-shared Concrete Syntax Tree for a source document.
#[derive(Clone, Debug)]
pub struct SyntaxTree {
    lang: SyntaxLang,
    root: Arc<GreenNode>,
}

impl SyntaxTree {
    /// Parses `source` into a lossless [`SyntaxTree`] for `lang`.
    pub fn parse(source: &str, lang: SyntaxLang) -> Self {
        let root = parser::parse_source_lossless(source, lang);
        Self { lang, root }
    }

    /// Incrementally updates this tree for `new_source` given `delta`, reusing unchanged
    /// top-level `Arc<GreenNode>` subtrees outside `delta` in `O(1)`.
    pub fn reparse_incremental(&self, new_source: &str, delta: EditDelta) -> Self {
        incremental::reparse_tree_incremental(self, new_source, delta)
    }

    pub fn lang(&self) -> SyntaxLang {
        self.lang
    }

    pub fn root(&self) -> &Arc<GreenNode> {
        &self.root
    }

    pub fn byte_len(&self) -> usize {
        self.root.byte_len
    }

    pub fn has_errors(&self) -> bool {
        self.root.has_error
    }

    /// Reconstructs the exact original source string by concatenating all leaf tokens.
    pub fn reconstruct_source(&self) -> String {
        let mut out = String::with_capacity(self.root.byte_len);
        self.root.write_text(&mut out);
        out
    }

    /// Returns top-level non-trivia `Arc<GreenNode>` children with their absolute byte ranges.
    pub fn top_level_nodes(&self) -> Vec<(Range<usize>, Arc<GreenNode>)> {
        let mut out = Vec::new();
        let mut cursor = 0usize;
        for child in &self.root.children {
            let len = child.byte_len();
            if let GreenElement::Node(n) = child {
                out.push((cursor..cursor + len, n.clone()));
            }
            cursor += len;
        }
        out
    }
}
