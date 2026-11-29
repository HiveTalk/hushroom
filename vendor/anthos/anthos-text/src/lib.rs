//! The Anthos text editing & CRDT `SumTree`/`Rope` buffer engine.

pub use anthos_buffer::code_buffer;
pub mod editor;
mod input;

pub use anthos_buffer::{
    read_snapshot_numbered_lines, Anchor, AnchorSelection, Bias, BlockPlacement, BufferDiff,
    BufferDiffHunk, BufferId, BufferMutationOp, BufferMutationResult, BufferSnapshot, BufferStore,
    CodeBuffer, CustomBlockKind, CustomBlockSpec, DisplayMap, DisplayPoint, DisplayRowItem,
    DisplaySnapshot, EditMatchError, FoldMap, FoldRange, GutterDiffKind, InlayHintSpec, InlayKind,
    InlayMap, LineEnding, OffsetUtf16, Patch, Point, PointUtf16, ReplicaId, Rope, Selection,
    SelectionsCollection, SnippetSession, SnippetTabstop, TabMap, ToOffset, ToPoint,
    TransactionId, VimEffect, VimMode, VimOperator, VimState, VimTextObject, WrapMap,
};
pub use editor::{CodeEditorState, SliceHighlighter, TextObjectResolver};
pub use input::{ensure_input_keybindings, BufferHighlighter, Input, InputState};
