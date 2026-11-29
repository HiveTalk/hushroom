//! Full-viewport modal, cursor-point, and viewport-corner portal primitives.
//!
//! Centralizes all `gpui::deferred` + `gpui::anchored` usage inside `anthos-primitives`
//! so `anthos-ui` never touches raw window coordinates, backdrop scrims, or exit timers.

mod modal;
mod slide;

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use anthos_core::motion;
use gpui::{
    anchored, deferred, div, point, prelude::*, px, Anchor, AnyElement, App, Bounds, ElementId,
    IntoElement, KeyDownEvent, MouseDownEvent, Pixels, Point, RenderOnce, Size, Window,
};

use crate::id::slot_id;
use crate::layer::{is_primary, Layer, LayerStack};
use crate::popper::{PopperSurfaceElement, Side, WINDOW_MARGIN};
use crate::presence::Presence;

pub use modal::{ModalLayout, ModalPortal};

/// Cursor-point anchored floating portal (`ContextMenu`), automatically collision-flipped
/// and clamped inside window margins via [`crate::popper::place`].
#[derive(IntoElement)]
pub struct PointPortal {
    id: ElementId,
    open: bool,
    origin: Point<Pixels>,
    priority: usize,
    content: Option<Box<dyn FnOnce(&mut Window, &mut App) -> AnyElement>>,
    on_open_change: Option<Arc<dyn Fn(bool, &mut Window, &mut App) + 'static>>,
}

impl PointPortal {
    pub fn new(id: impl Into<ElementId>, origin: Point<Pixels>) -> Self {
        Self {
            id: id.into(),
            open: false,
            origin,
            priority: 75,
            content: None,
            on_open_change: None,
        }
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    pub fn priority(mut self, priority: usize) -> Self {
        self.priority = priority;
        self
    }

    pub fn content<E: IntoElement>(
        mut self,
        builder: impl FnOnce(&mut Window, &mut App) -> E + 'static,
    ) -> Self {
        self.content = Some(Box::new(move |w, cx| builder(w, cx).into_any_element()));
        self
    }

    pub fn on_open_change_arc(
        mut self,
        handler: Option<Arc<dyn Fn(bool, &mut Window, &mut App) + 'static>>,
    ) -> Self {
        self.on_open_change = handler;
        self
    }
}

impl RenderOnce for PointPortal {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let last_origin_state = window.use_keyed_state(
            slot_id(&self.id, "last_origin"),
            cx,
            |_, _| Cell::new(self.origin),
        );
        let effective_origin = {
            let cell = last_origin_state.read(cx);
            if self.open {
                cell.set(self.origin);
                self.origin
            } else {
                cell.get()
            }
        };

        let presence = Presence::new(
            format!("{}::point_portal", self.id),
            self.open,
            motion::normal(),
            window,
            cx,
        );
        let layer = Layer::new(format!("point_portal:{}", self.id), self.open, window, cx);

        if !presence.is_mounted() {
            return div().absolute().size_0().into_any_element();
        }
        let Some(build_content) = self.content else {
            return div().absolute().size_0().into_any_element();
        };

        let anchor_bounds = Rc::new(Cell::new(Bounds::new(effective_origin, Size::default())));
        let progress = Rc::new(Cell::new(if self.open { 1.0 } else { 0.0 }));
        let is_open = self.open;
        let on_esc = self.on_open_change.clone();
        let on_out = self.on_open_change.clone();
        let layer_name = layer.name.clone();

        let surface = div()
            .id(slot_id(&self.id, "point_surface"))
            .occlude()
            .track_focus(&layer.focus)
            .on_key_down(move |ev: &KeyDownEvent, win, app| {
                if is_open && ev.keystroke.key == "escape" {
                    app.stop_propagation();
                    if let Some(cb) = on_esc.as_ref() {
                        cb(false, win, app);
                    }
                }
            })
            .when(is_open, |d| {
                d.on_mouse_down_out(move |ev: &MouseDownEvent, win, app| {
                    if is_primary(ev) && LayerStack::is_topmost(&layer_name, app) {
                        if let Some(cb) = on_out.as_ref() {
                            cb(false, win, app);
                        }
                    }
                })
            })
            .child(build_content(window, cx));

        let progress_anim = progress.clone();
        let animated = presence.animate(surface, motion::ease_out_cubic, move |el, t| {
            progress_anim.set(t);
            el.opacity(t)
        });

        div()
            .absolute()
            .size_0()
            .child(crate::raise(
                self.priority,
                PopperSurfaceElement {
                    anchor_bounds,
                    progress,
                    side: Side::Bottom,
                    align: crate::popper::Align::Start,
                    side_offset: px(2.0),
                    margin: WINDOW_MARGIN,
                    child: animated,
                },
            ))
            .into_any_element()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum DockCorner {
    TopLeft,
    TopRight,
    BottomLeft,
    #[default]
    BottomRight,
}

/// Viewport corner dock portal (`Toaster` / `Sonner`).
#[derive(IntoElement)]
pub struct ViewportDock {
    corner: DockCorner,
    inset: Pixels,
    priority: usize,
    child: AnyElement,
}

impl ViewportDock {
    pub fn new(corner: DockCorner, child: impl IntoElement) -> Self {
        Self {
            corner,
            inset: px(16.0),
            priority: 140,
            child: child.into_any_element(),
        }
    }

    pub fn inset(mut self, inset: Pixels) -> Self {
        self.inset = inset;
        self
    }

    pub fn priority(mut self, priority: usize) -> Self {
        self.priority = priority;
        self
    }
}

impl RenderOnce for ViewportDock {
    fn render(self, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let vp = window.viewport_size();
        let m = self.inset;
        let (anchor, pos) = match self.corner {
            DockCorner::TopLeft => (Anchor::TopLeft, point(m, m)),
            DockCorner::TopRight => (Anchor::TopRight, point(vp.width - m, m)),
            DockCorner::BottomLeft => (Anchor::BottomLeft, point(m, vp.height - m)),
            DockCorner::BottomRight => (Anchor::BottomRight, point(vp.width - m, vp.height - m)),
        };

        div().absolute().size_0().child(
            deferred(
                anchored()
                    .anchor(anchor)
                    .position(pos)
                    .snap_to_window_with_margin(m)
                    .child(self.child),
            )
            .with_priority(self.priority),
        )
    }
}
