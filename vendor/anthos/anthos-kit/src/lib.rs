//! # anthos-kit
//!
//! Clean, multiplatform pure-Rust GPU UI framework umbrella built on GPUI:
//! `gpui` -> `anthos-core` -> `anthos-base` -> `anthos-icons` + `anthos-ui` + optional studio kits.
//!
//! Zero workstation, agent, graph-store, issue-tracker, or persistent state-supervisor coupling.
//!
//! ```ignore
//! use anthos_kit::prelude::*;
//!
//! gpui_platform::application().run(|cx| {
//!     anthos_kit::init(cx);
//!     // anthos_kit::open_window(...)
//! });
//! ```

pub use anthos_base as base;
pub use anthos_core as core;
pub use anthos_icons as icons;
pub use anthos_primitives as primitives;
pub use anthos_scroll as scroll;
pub use anthos_ui as ui;

#[cfg(feature = "charts")]
pub use anthos_charts as charts;
#[cfg(feature = "syntax")]
pub use anthos_syntax as syntax;
#[cfg(feature = "text")]
pub use anthos_text as text;
#[cfg(feature = "ui-ai")]
pub use anthos_ui_ai as ui_ai;

pub use anthos_base::{
    cells_overlap, dispatch_back_action, h_flex, host_window_insets, is_mobile, open_program_window,
    open_root_window as open_window, pack_responsive_bento, predictive_back, refine_element_style,
    resolve_viewport, set_back_action, set_direction, set_haptic_sink, set_host_window_insets,
    set_predictive_back, set_viewport_simulator, spring, transition, trigger_haptic, v_flex,
    viewport_simulator, ActiveDirection, AppConfig, Command, ComponentView, FormFactorPreset,
    FramePresentation, GlobalBackHandler, GlobalDirection, GlobalHapticSink, GlobalHostInsets,
    GlobalPredictiveBack, GridItemSpec, HapticKind, HostWindowInsets, InputModality,
    LogicalStyledExt, NavStackState, NavTransition, NodeId, OverlayEntry, OverlayHost,
    PaneLeafRect, PaneNode, PaneRect, PaneTree, PanelId, PlacedGridCell, PlatformFlavor,
    PredictiveBackState, Root, RoundedFrameCover, SafeAreaInsets, Scope, ScrollableMask, SplitAxis,
    SpringConfig, StateStyle, TouchDensity, ViewportClass, ViewportMetrics, ViewportSimulatorConfig,
};
pub use anthos_core::brand;
pub use anthos_core::{
    chain_assets, concentric_radius, inner_radius, is_focus_visible, modal_shadow, parse_hex_color,
    popover_shadow, raised_shadow, refine_style, relative_luminance, set_global_settings_observer,
    set_locale, shadow_xs, tr, verify_text_system, wcag_contrast, ActiveAppSettings, ActiveTheme,
    Appearance, AssetSourceExt, BaseColor, ChainedAssets, ColorVisionMode, ControlSize,
    DensityTier, Direction, Disableable, GlobalAppSettings, GlobalSettingsObserver, I18n,
    InteractionState, Locale, RadiusPreset, Selectable, Sizable, Space, SpacingTokens,
    StyleProfile, StyledExt, SyntaxTheme, TextRole, TextSpec, Theme, ThemeMode, UiScale,
    WidgetStatus,
};
pub use anthos_icons::{Icon, IconAssetSource, Lucide};
pub use anthos_primitives::{
    child_id, compute_overlay_priority, current_overlay_depth, ensure_focus_keybindings,
    focus_scope, raise, reorder_vec, search_filter_weights, slot_id, use_form, Align, Animatable,
    Collapse, ContainerMetrics, ContainerQuery, ContainerTier, Controllable, DockCorner, DragAxis,
    FocusNextPane, FocusPaneEntry, FocusPaneRegistry, FocusPrevPane, FocusScope, FormSchema,
    FormState, Layer, ModalLayout, ModalPortal, PointPortal, PointerDrag, Popper, Presence, RaisedOverlay, Rule,
    Side, SortableList, SubgridRowSpec, TransitionElement, TransitionExt, ViewportDock,
};
pub use anthos_scroll::{
    compute_intelligent_turn_scroll_y, scroll_sync_probe, SmoothScrollState, SmoothScrollViewport,
    ScrollSyncGroup, ScrollSyncMode, ScrollSyncProbe,
};
#[allow(ambiguous_glob_reexports)]
pub use anthos_ui::*;

#[cfg(feature = "syntax")]
pub use anthos_syntax::{
    cst_error_ranges, enclosing_nodes_at_offset, expand_selection_range, extract_injections,
    extract_symbol_outline, format_symbol_outline, highlight_ranges, shrink_selection_range,
    styled_code, tokenize, tokenize_with_injections, CstKind, EditDelta, LanguageInjection,
    OutlineSymbol, OutlineSymbolKind, SyntaxLang, SyntaxMap, SyntaxNodeSpan, SyntaxTree,
    TokenKind,
};

#[cfg(feature = "text")]
pub use anthos_text::{
    read_snapshot_numbered_lines, BufferDiff, BufferDiffHunk, CodeBuffer, CodeEditorState,
    DisplayMap, DisplayPoint, DisplayRowItem, DisplaySnapshot, EditMatchError, FoldMap, FoldRange,
    GutterDiffKind, InlayHintSpec, InlayKind, InlayMap, Input, InputState, LineEnding,
    SelectionsCollection, SnippetSession, SnippetTabstop, TabMap, TextObjectResolver, VimEffect,
    VimMode, VimOperator, VimState, VimTextObject, WrapMap,
};

#[cfg(feature = "ui-ai")]
pub use anthos_ui_ai::*;

/// Intentional GPUI escape hatches for custom paint, canvas, and raw layout primitives.
pub mod raw {
    pub use gpui::*;
}

/// Everything a multiplatform UI application needs.
pub mod prelude {
    pub use crate::*;
}

/// Strict framework prelude excluding raw `gpui::div` so application code composes over
/// `anthos-kit` primitives (`VStack`, `HStack`, `Surface`, `Text`, `Pressable`, `ModalShell`, `AppShell`).
pub mod prelude_strict {
    pub use crate::core::brand;
    pub use crate::{
        chain_assets, concentric_radius, h_flex, inner_radius, is_focus_visible, modal_shadow,
        parse_hex_color, popover_shadow, raised_shadow, refine_style, relative_luminance,
        resolve_viewport, set_global_settings_observer, set_locale, shadow_xs, spring, tr,
        transition, v_flex, verify_text_system, wcag_contrast, ActiveAppSettings, ActiveTheme,
        AppConfig, AppShell, Appearance, AssetSourceExt, BaseColor, Button, ButtonSize,
        ButtonVariant, Card, CardDensity, ChainedAssets, Checkbox, ColorVisionMode, Command,
        ComponentView, ControlSize, DensityTier, Dialog, Direction, Disableable, GlobalAppSettings,
        GlobalSettingsObserver, HStack, Heading, I18n, Icon, InteractionState, Lead, Locale,
        Lucide, ModalLayout, ModalPortal, ModalShell, Muted, Page, PageHeader, Paragraph, Popover,
        Pressable, RadiusPreset, ResponsiveGrid, Root, SafeAreaInsets, Scope, ScrollArea, Section,
        SegmentedControl, Select, Selectable, Separator, Sizable, Space, SpacingTokens, SplitView,
        StateStyle, StyleProfile, StyledExt, Surface, SurfaceTone, Switch, SyntaxTheme, TabsContent,
        TabsList, Text, TextRole, TextSpec, Theme, ThemeMode, Toaster, Tooltip, UiScale, VStack,
        ViewportClass, ViewportMetrics, WidgetStatus,
    };
    pub use gpui::{
        prelude::*, px, AnyElement, App, ClickEvent, Context, ElementId, Entity, IntoElement,
        KeyDownEvent, ParentElement, Pixels, Render, RenderOnce, SharedString, StyleRefinement,
        Styled, Window,
    };
}

/// Initializes Anthos Kit theme globals, focus traversal keybindings, and text editing keymaps.
pub fn init(cx: &mut gpui::App) {
    anthos_base::init(cx);
    #[cfg(feature = "text")]
    anthos_text::ensure_input_keybindings(cx);
}

/// Zero-ceremony launcher for standalone Anthos Kit desktop/mobile applications.
///
/// Automatically installs icons, themes, keybindings, an `R1`-isolated [`OverlayHost`],
/// global [`Toaster`], and responsive `320x420` minimum sizing around a pure
/// `State` + `Msg` + `update` + `view` loop.
#[cfg(not(target_family = "wasm"))]
pub fn run<S, M, V>(
    config: impl Into<AppConfig>,
    boot: impl FnOnce(&mut gpui::Window, &mut gpui::App) -> (S, Command<M>) + 'static,
    update: impl Fn(&mut S, M, &mut gpui::Window, &mut gpui::App) -> Command<M> + 'static,
    view: impl Fn(&S, &Scope<M>, &mut gpui::Window, &mut gpui::App) -> V + 'static,
) where
    S: 'static,
    M: 'static,
    V: gpui::IntoElement,
{
    use gpui::{div, prelude::*};

    let cfg = config.into();
    gpui_platform::application()
        .with_assets(IconAssetSource)
        .run(move |cx: &mut gpui::App| {
            init(cx);
            open_program_window(
                cfg,
                cx,
                boot,
                update,
                move |state, scope, win, app| {
                    div()
                        .id("anthos-program-shell")
                        .size_full()
                        .min_w_0()
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .child(view(state, scope, win, app))
                        .child(anthos_ui::Toaster::new())
                        .into_any_element()
                },
            )
            .expect("failed to open Anthos Kit application window");
        });
}
