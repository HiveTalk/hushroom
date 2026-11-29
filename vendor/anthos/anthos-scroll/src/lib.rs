//! Smooth scrolling and synchronized multi-pane scroll groups for Anthos.

mod scroll;
mod sync;

pub use scroll::{
    compute_intelligent_turn_scroll_y, SmoothScrollState, SmoothScrollViewport,
};
pub use sync::{scroll_sync_probe, ScrollSyncGroup, ScrollSyncMode, ScrollSyncProbe};
