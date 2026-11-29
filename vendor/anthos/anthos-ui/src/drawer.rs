//! Bottom slide-up Drawer matching `shadcn/ui` v4 (`registry/new-york-v4/ui/drawer.tsx`).

use std::sync::Arc;
use std::time::Duration;

use anthos_base::{spring, SpringConfig};
use anthos_core::{refine_style, ActiveTheme, StyledExt as _};
use anthos_primitives::{
    slot_id, Controllable, DragAxis, DragFrame, ModalLayout, ModalPortal, PointerDrag, Side,
};
use gpui::{
    div, point, prelude::*, px, AnyElement, App, CursorStyle, ElementId, IntoElement, RenderOnce,
    SharedString, StyleRefinement, Styled, Window,
};

struct DrawerDragState {
    dragging: bool,
    target_y: f32,
    was_open: bool,
}

#[derive(IntoElement)]
pub struct Drawer {
    id: ElementId,
    style: StyleRefinement,
    is_open: Option<bool>,
    title: Option<SharedString>,
    description: Option<SharedString>,
    children: Vec<AnyElement>,
    footer: Option<AnyElement>,
    on_close: Option<Arc<dyn Fn(&mut Window, &mut App) + 'static>>,
    on_open_change: Option<Arc<dyn Fn(bool, &mut Window, &mut App) + 'static>>,
}

impl Drawer {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            is_open: None,
            title: None,
            description: None,
            children: Vec::new(),
            footer: None,
            on_close: None,
            on_open_change: None,
        }
    }

    pub fn open(mut self, is_open: bool) -> Self {
        self.is_open = Some(is_open);
        self
    }

    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn description(mut self, desc: impl Into<SharedString>) -> Self {
        self.description = Some(desc.into());
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }

    pub fn footer(mut self, footer: impl IntoElement) -> Self {
        self.footer = Some(footer.into_any_element());
        self
    }

    pub fn on_close(
        mut self,
        handler: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_close = Some(Arc::new(handler));
        self
    }

    pub fn on_open_change(
        mut self,
        handler: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open_change = Some(Arc::new(handler));
        self
    }
}

impl Styled for Drawer {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Drawer {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let state = Controllable::new(
            slot_id(&self.id, "open"),
            self.is_open,
            false,
            window,
            cx,
        );
        let is_open = state.get();
        let setter = state.setter();

        let on_close = self.on_close;
        let on_open_ext = self.on_open_change;
        let emit_open: Arc<dyn Fn(bool, &mut Window, &mut App) + 'static> = Arc::new(
            move |next: bool, win: &mut Window, app: &mut App| {
                setter(next, app);
                if !next {
                    if let Some(ref c) = on_close {
                        c(win, app);
                    }
                }
                if let Some(ref cb) = on_open_ext {
                    cb(next, win, app);
                }
            },
        );

        let drag_state =
            window.use_keyed_state(slot_id(&self.id, "drag_state"), cx, |_, _| {
                DrawerDragState {
                    dragging: false,
                    target_y: 0.0,
                    was_open: is_open,
                }
            });

        let (dragging, target_y) = drag_state.update(cx, |ds, _| {
            if is_open && !ds.was_open {
                ds.dragging = false;
                ds.target_y = 0.0;
            }
            ds.was_open = is_open;
            (ds.dragging, ds.target_y)
        });

        let drag_y = spring(
            slot_id(&self.id, "snap_spring"),
            target_y,
            SpringConfig::new(Duration::from_millis(220))
                .with_damping(0.86)
                .with_travel(!dragging),
            window,
            cx,
        );

        let drawer_id = self.id.clone();
        let style = self.style;
        let title = self.title;
        let description = self.description;
        let children = self.children;
        let footer = self.footer;
        let close_drag = emit_open.clone();

        let down_drag_y = drag_y.max(0.0);
        let up_stretch_px = (-drag_y).max(0.0);

        ModalPortal::new(self.id)
            .open(is_open)
            .layout(ModalLayout::Edge(Side::Bottom))
            .drag_offset(point(px(0.0), px(down_drag_y)))
            .priority(85)
            .on_open_change_arc(Some(emit_open))
            .content(move |_win, _app| {
                let ds_start = drag_state.clone();
                let ds_move = drag_state.clone();
                let ds_end = drag_state.clone();
                let dismiss_cb = close_drag.clone();

                let mut top_handle_zone = div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .pt_4()
                    .pb_2()
                    .px_6()
                    .child(
                        div()
                            .w(px(100.0))
                            .h(px(6.0))
                            .mb_3()
                            .rounded(theme.radius_full())
                            .bg(theme.muted),
                    );

                if title.is_some() || description.is_some() {
                    let mut header = div()
                        .w_full()
                        .min_w_0()
                        .max_w(px(440.0))
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .mb_2();
                    if let Some(t) = title {
                        header = header.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_base()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme.foreground)
                                .child(t),
                        );
                    }
                    if let Some(d) = description {
                        header = header.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child(d),
                        );
                    }
                    top_handle_zone = top_handle_zone.child(header);
                }

                let draggable_top =
                    PointerDrag::new(slot_id(&drawer_id, "drag_handle"), top_handle_zone)
                        .axis(DragAxis::Vertical)
                        .cursor(CursorStyle::OpenHand)
                        .on_drag_start(move |_pos, _win, app| {
                            ds_start.update(app, |ds, _| {
                                ds.dragging = true;
                            });
                        })
                        .on_drag_move(move |frame: DragFrame, _win, app| {
                            let raw_dy = f32::from(frame.position.y - frame.start_position.y);
                            let damped = if raw_dy >= 0.0 {
                                raw_dy
                            } else {
                                (raw_dy * 0.14).max(-22.0)
                            };
                            ds_move.update(app, |ds, app| {
                                ds.dragging = true;
                                ds.target_y = damped;
                                app.notify();
                            });
                        })
                        .on_drag_end(move |win, app| {
                            let cur = ds_end.read(app).target_y;
                            if cur > 80.0 {
                                ds_end.update(app, |ds, _| {
                                    ds.dragging = false;
                                    ds.target_y = 0.0;
                                });
                                dismiss_cb(false, win, app);
                            } else {
                                ds_end.update(app, |ds, app| {
                                    ds.dragging = false;
                                    ds.target_y = 0.0;
                                    app.notify();
                                });
                            }
                        });

                let mut inner = div()
                    .w_full()
                    .min_w_0()
                    .max_w(px(440.0))
                    .px_6()
                    .pb(px(24.0 + up_stretch_px))
                    .pt_2()
                    .flex()
                    .flex_col();

                inner = inner.child(
                    div()
                        .id(slot_id(&drawer_id, "body"))
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_4()
                        .overflow_y_scroll()
                        .on_scroll(|_, _, cx| cx.stop_propagation())
                        .children(children),
                );

                if let Some(f) = footer {
                    inner = inner.child(div().w_full().min_w_0().mt_6().child(f));
                }

                let card = div()
                    .w_full()
                    .min_w_0()
                    .max_h(px(540.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .bg(theme.background)
                    .text_color(theme.foreground)
                    .rounded_t(theme.radius_lg())
                    .border_t_1()
                    .border_color(theme.border)
                    .elevation_lg()
                    .child(draggable_top)
                    .child(inner);
                refine_style(card, &style)
            })
    }
}
