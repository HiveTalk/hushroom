//! # anthos-primitives
//!
//! Headless behavior shared by Anthos components, the pure-Rust equivalent of
//! Radix UI + Floating UI in the `shadcn/ui` stack:
//!
//! - [`Controllable`]: controlled or uncontrolled state with one unified API
//! - [`ControlSize`], [`Sizable`], [`Disableable`], [`Selectable`]: shared capability traits & density scale
//! - [`Popper`]: measured trigger/surface placement, collision flipping, exit presence & dismissal
//! - [`ModalPortal`], [`PointPortal`], [`ViewportDock`]: viewport, cursor, and corner portals
//! - [`raise`] / [`RaisedOverlay`]: nesting-aware hierarchical z-order stacking
//! - [`FocusScope`] / [`FocusPaneRegistry`]: named workspace panes with `F6` / `Shift+F6` cycling
//! - [`Presence`]: keep content mounted through enter/exit animations
//! - [`Layer`] / [`LayerStack`]: Escape / outside-click dismissal, focus restoration
//! - [`HoverIntent`]: open/close intent timers and pointer hover bridge
//! - [`PointerDrag`]: W3C `setPointerCapture`-style 1D/2D drag element
//! - [`LongPress`]: touch long-press wrapper that claims the gesture
//! - [`roving`]: arrow-key navigation, disabled skipping, typeahead
//! - [`id`]: parent-scoped deterministic child `ElementId`s

pub mod anim;
pub mod capabilities;
pub mod collapse;
pub mod container;
pub mod controllable;
pub mod drag;
pub mod focus_scope;
pub mod form;
pub mod hover_intent;
pub mod id;
pub mod layer;
pub mod long_press;
pub mod popper;
pub mod portal;
pub mod presence;
pub mod raise;
pub mod roving;
pub mod sortable;

pub use anim::{Animatable, TransitionElement, TransitionExt};
pub use capabilities::*;
pub use collapse::Collapse;
pub use container::{
    search_filter_weights, ContainerMetrics, ContainerQuery, ContainerTier, SubgridRowSpec,
};
pub use controllable::Controllable;
pub use drag::{DragAxis, DragFrame, PointerDrag};
pub use focus_scope::*;
pub use form::{use_form, FormSchema, FormState, Rule};
pub use hover_intent::HoverIntent;
pub use id::{child_id, slot_id};
pub use layer::{Layer, LayerStack};
pub use long_press::LongPress;
pub use popper::{Align, Popper, Side, WINDOW_MARGIN};
pub use portal::{DockCorner, ModalLayout, ModalPortal, PointPortal, ViewportDock};
pub use presence::Presence;
pub use raise::*;
pub use roving::{move_index, nav_key, typeahead, NavKey, Orientation};
pub use sortable::{compute_drop_index, reorder_vec, SortableList};

/// Standard entrance/exit animation for floating content
/// (`fade-in-0 zoom-in-95 slide-in-from-<side>-2`): returns
/// `(opacity, offset_px)` for a visibility factor `t`.
pub fn float_in(t: f32) -> (f32, f32) {
    (t, (1.0 - t) * 4.0)
}
