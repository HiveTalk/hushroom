use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use anthos_core::{motion, ActiveTheme};
use gpui::{
    anchored, div, point, prelude::*, px, AnyElement, App, ElementId, IntoElement, KeyDownEvent,
    MouseButton, Pixels, Point, RenderOnce, Window,
};

use crate::id::slot_id;
use crate::layer::{Layer, LayerStack};
use crate::popper::Side;
use crate::presence::Presence;

use super::slide::ModalSlideElement;

/// Layout mode for [`ModalPortal`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ModalLayout {
    /// Centered dialog (`Dialog`, `AlertDialog`, `CommandDialog`).
    #[default]
    Centered,
    /// Edge-docked sliding panel (`Sheet`, `Drawer`).
    Edge(Side),
}

/// Full-viewport modal overlay portal (`Dialog`, `AlertDialog`, `Sheet`, `Drawer`, `CommandDialog`).
#[derive(IntoElement)]
pub struct ModalPortal {
    id: ElementId,
    open: bool,
    layout: ModalLayout,
    priority: usize,
    drag_offset: Point<Pixels>,
    dismiss_on_backdrop: bool,
    dismiss_on_escape: bool,
    content: Option<Box<dyn FnOnce(&mut Window, &mut App) -> AnyElement>>,
    on_open_change: Option<Arc<dyn Fn(bool, &mut Window, &mut App) + 'static>>,
}

impl ModalPortal {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            open: false,
            layout: ModalLayout::Centered,
            priority: 90,
            drag_offset: Point::default(),
            dismiss_on_backdrop: true,
            dismiss_on_escape: true,
            content: None,
            on_open_change: None,
        }
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    pub fn layout(mut self, layout: ModalLayout) -> Self {
        self.layout = layout;
        self
    }

    pub fn priority(mut self, priority: usize) -> Self {
        self.priority = priority;
        self
    }

    /// Interactive pointer-drag offset applied to the sliding panel (e.g. `Drawer` scrub).
    pub fn drag_offset(mut self, offset: Point<Pixels>) -> Self {
        self.drag_offset = offset;
        self
    }

    pub fn dismiss_on_backdrop(mut self, dismiss: bool) -> Self {
        self.dismiss_on_backdrop = dismiss;
        self
    }

    pub fn dismiss_on_escape(mut self, dismiss: bool) -> Self {
        self.dismiss_on_escape = dismiss;
        self
    }

    pub fn content<E: IntoElement>(
        mut self,
        builder: impl FnOnce(&mut Window, &mut App) -> E + 'static,
    ) -> Self {
        self.content = Some(Box::new(move |w, cx| builder(w, cx).into_any_element()));
        self
    }

    pub fn content_element(mut self, element: impl IntoElement + 'static) -> Self {
        self.content = Some(Box::new(move |_, _| element.into_any_element()));
        self
    }

    pub fn on_open_change(
        mut self,
        handler: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open_change = Some(Arc::new(handler));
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

impl RenderOnce for ModalPortal {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let duration = match self.layout {
            ModalLayout::Centered => motion::dialog(),
            ModalLayout::Edge(_) => motion::slide(),
        };
        let presence = Presence::new(
            format!("{}::modal", self.id),
            self.open,
            duration,
            window,
            cx,
        );
        let layer = Layer::new(format!("modal:{}", self.id), self.open, window, cx);

        if !presence.is_mounted() {
            return div().absolute().size_0().into_any_element();
        }

        let Some(build_content) = self.content else {
            return div().absolute().size_0().into_any_element();
        };

        let theme = cx.theme().clone();
        let viewport = window.viewport_size();
        let progress = Rc::new(Cell::new(if self.open { 1.0 } else { 0.0 }));
        let is_open = self.open;
        let on_change = self.on_open_change.clone();
        let drag_offset = self.drag_offset;

        let panel_inner = build_content(window, cx);
        let avail_w = (viewport.width - px(32.0)).max(px(0.0));
        let is_centered = matches!(self.layout, ModalLayout::Centered);
        let trap_focus = layer.focus.clone();
        let dismiss_on_escape = self.dismiss_on_escape;
        let on_esc = on_change.clone();

        let panel_wrap = div()
            .id(slot_id(&self.id, "modal_panel"))
            .occlude()
            .track_focus(&layer.focus)
            .tab_group()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .flex()
            .when(is_centered, |d| d.max_w(avail_w))
            .on_key_down(move |ev: &KeyDownEvent, win, app| {
                if !is_open {
                    return;
                }
                if ev.keystroke.key == "tab"
                    && !ev.keystroke.modifiers.control
                    && !ev.keystroke.modifiers.platform
                    && !ev.keystroke.modifiers.alt
                {
                    app.stop_propagation();
                    win.prevent_default();
                    let shift = ev.keystroke.modifiers.shift;
                    if shift {
                        win.focus_prev(app);
                    } else {
                        win.focus_next(app);
                    }
                    if !trap_focus.contains_focused(win, app) && !trap_focus.is_focused(win) {
                        win.focus(&trap_focus, app);
                        if shift {
                            let mut last_inside = None;
                            for _ in 0..64 {
                                win.focus_next(app);
                                if trap_focus.contains_focused(win, app) {
                                    if let Some(cur) = win.focused(app) {
                                        if last_inside.as_ref() == Some(&cur) {
                                            break;
                                        }
                                        last_inside = Some(cur);
                                    }
                                } else {
                                    break;
                                }
                            }
                            if let Some(last) = last_inside {
                                win.focus(&last, app);
                            } else {
                                win.focus(&trap_focus, app);
                            }
                        } else {
                            win.focus_next(app);
                            if !trap_focus.contains_focused(win, app) {
                                win.focus(&trap_focus, app);
                            }
                        }
                    }
                    return;
                }
                if dismiss_on_escape && ev.keystroke.key == "escape" {
                    app.stop_propagation();
                    if let Some(cb) = on_esc.as_ref() {
                        cb(false, win, app);
                    }
                }
            })
            .child(panel_inner);

        let panel_slide = ModalSlideElement {
            layout: self.layout,
            progress: progress.clone(),
            drag_offset,
            fade_content: is_centered,
            child: Some(match self.layout {
                ModalLayout::Centered => panel_wrap.into_any_element(),
                ModalLayout::Edge(_) => panel_wrap.size_full().into_any_element(),
            }),
        };

        let mut backdrop = div()
            .id(slot_id(&self.id, "modal_backdrop"))
            .occlude()
            .relative()
            .w(viewport.width)
            .h(viewport.height)
            .bg(theme.scrim())
            .when(is_centered, |d| {
                d.flex().items_center().justify_center().px_4()
            })
            .child(panel_slide);

        if is_open && self.dismiss_on_backdrop {
            let on_backdrop = on_change;
            let layer_name = layer.name.clone();
            backdrop = backdrop.on_mouse_down(MouseButton::Left, move |_ev, win, app| {
                if LayerStack::is_topmost(&layer_name, app) {
                    app.stop_propagation();
                    if let Some(cb) = on_backdrop.as_ref() {
                        cb(false, win, app);
                    }
                }
            });
        }

        let scrim_base = theme.scrim();
        let drag_dist = f32::from(drag_offset.y).max(0.0) + f32::from(drag_offset.x).abs();
        let drag_dim = 1.0 - (drag_dist / 320.0).clamp(0.0, 0.75);
        let animated_backdrop = presence.animate(
            backdrop,
            motion::ease_out_cubic,
            move |el, t| {
                progress.set(t);
                el.bg(scrim_base.opacity(scrim_base.a * t * drag_dim))
            },
        );

        div()
            .absolute()
            .size_0()
            .child(crate::raise(
                self.priority,
                anchored()
                    .position(point(px(0.0), px(0.0)))
                    .child(animated_backdrop),
            ))
            .into_any_element()
    }
}
