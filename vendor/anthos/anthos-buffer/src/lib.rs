//! GPU-free CRDT `SumTree`/`Rope` [`CodeBuffer`], ambiguity-safe fuzzy [`fuzzy_edit`],
//! composable [`display_map`], multi-caret [`multi_cursor`], live 3-way [`buffer_diff`],
//! and multi-actor [`BufferStore`].
//!
//! Shared between `anthos-text` (`CodeEditorState` / `Studio` tabs) and `anthos-agent`
//! (`read`, `write`, `edit`, `save_skill` tools) so UI editors and background agent turns
//! operate over one lossless `LF`/`CRLF` + `FsMTime` buffer substrate without linking `gpui`
//! into headless/background crates.

pub mod buffer_diff;
pub mod code_buffer;
pub mod display_map;
pub mod fuzzy_edit;
pub mod multi_buffer;
pub mod multi_cursor;
pub mod store;
mod store_ops;
mod store_paths;
pub mod snippet;
pub mod streaming_edit;
pub mod vim;
mod vim_motions;

pub use buffer_diff::{BufferDiff, BufferDiffHunk, GutterDiffKind};
pub use code_buffer::{
    read_snapshot_numbered_lines, Anchor, Bias, BufferId, BufferSnapshot, CharOperation,
    CodeBuffer, EditMatchError, LineDiff, LineEnding, LineOperation, OffsetRangeExt, OffsetUtf16,
    Patch, Point, PointUtf16, RawTextBuffer, ReplicaId, Rope, Selection, StreamingDiff, SumTree,
    TextSummary, ToOffset, ToPoint, TransactionId,
};
pub use display_map::{
    BlockPlacement, CustomBlockKind, CustomBlockSpec, DisplayMap, DisplayPoint, DisplayRowItem,
    DisplaySnapshot, FoldMap, FoldRange, InlayHintSpec, InlayKind, InlayMap, TabMap, WrapMap,
};
pub use fuzzy_edit::{
    apply_fuzzy_edit, compute_indent_delta, find_exact_matches, reindent_replacement,
    FuzzyEditOutcome, IndentDelta, LineIndent,
};
pub use multi_buffer::{ExcerptId, ExcerptMeta, ExcerptRangeSpec, MultiBuffer, MultiBufferRow};
pub use multi_cursor::{AnchorSelection, SelectionsCollection};
pub use snippet::{SnippetSession, SnippetTabstop};
pub use store::{BufferEditSpec, BufferMutationOp, BufferMutationResult, BufferStore};
pub use streaming_edit::{
    parse_partial_edit_json, PartialEditState, StreamingEditParser, StreamingEditPreview,
    StreamingEditSession,
};
pub use vim::{VimEffect, VimMode, VimOperator, VimState, VimTextObject};
