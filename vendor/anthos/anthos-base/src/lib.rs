//! # anthos-base
//!
//! Headless multiplatform UI foundation for Anthos Kit, cleanly separated from
//! application/workstation state:
//! - [`Root`] & `R1`-isolated [`OverlayHost`] (`open_root_window`)
//! - [`StateStyle`], [`h_flex`], [`v_flex`]
//! - [`ActiveDirection`], [`set_direction`], [`LogicalStyledExt`] (`LTR` / `RTL`)
//! - [`ViewportClass`], [`TouchDensity`], [`FormFactorPreset`], [`FramePresentation`], [`resolve_viewport`]
//! - [`NavStackState`] route stack
//! - [`PaneTree`] split/tab algebra & [`pack_responsive_bento`] grid compaction
//! - Re-exports headless primitives (`anthos-primitives`) and inertial scroll (`anthos-scroll`).

pub mod direction;
pub mod dock_tree;
pub mod grid_algebra;
pub mod motion_value;
pub mod nav_stack;
pub mod platform_profile;
pub mod program;
pub mod root;
pub mod scrollable_mask;
pub mod state_style;
pub mod viewport;

pub use anthos_primitives::*;
pub use anthos_scroll::*;
pub use direction::{set_direction, ActiveDirection, GlobalDirection, LogicalStyledExt};
pub use dock_tree::{NodeId, PaneLeafRect, PaneNode, PaneRect, PaneTree, PanelId, SplitAxis};
pub use grid_algebra::{cells_overlap, pack_responsive_bento, GridItemSpec, PlacedGridCell};
pub use motion_value::{spring, transition, SpringConfig};
pub use nav_stack::{NavStackState, NavTransition};
pub use platform_profile::{
    dispatch_back_action, host_window_insets, predictive_back, set_back_action, set_haptic_sink,
    set_host_window_insets, set_predictive_back, trigger_haptic, GlobalBackHandler,
    GlobalHapticSink, GlobalHostInsets, GlobalPredictiveBack, HapticKind, HostWindowInsets,
    InputModality, PlatformFlavor, PredictiveBackState,
};
pub use program::{open_program_window, AppConfig, Command, ComponentView, Scope};
pub use root::{open_root_window, OverlayEntry, OverlayHost, Root};
pub use scrollable_mask::{RoundedFrameCover, ScrollableMask};
pub use state_style::{h_flex, refine_element_style, v_flex, StateStyle};
pub use viewport::{
    is_mobile, resolve_viewport, set_viewport_simulator, viewport_simulator, FormFactorPreset,
    FramePresentation, SafeAreaInsets, TouchDensity, ViewportClass, ViewportMetrics,
    ViewportSimulatorConfig,
};

/// Initializes `anthos-core` globals and focus traversal keybindings (`anthos-primitives`).
pub fn init(cx: &mut gpui::App) {
    anthos_core::init(cx);
    anthos_primitives::ensure_focus_keybindings(cx);
}
