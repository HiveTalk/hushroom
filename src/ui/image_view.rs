//! The image viewer: a message's pictures over the whole window, as
//! cordn.net's lightbox shows them, and where a picture sits in it: how far
//! it is zoomed, and how far it has been moved from the middle.
//!
//! At 100% the picture is the largest that fits the viewer's area whole, and
//! no larger than its own pixels, one to a point, as a web page shows it: a
//! small picture is not blown up into a blur. Zooming costs no memory: the
//! picture already decoded for the viewer is drawn larger. A picture
//! zoomed past the area can be moved until its edge meets the area's edge,
//! and no further, so it never leaves an empty band on one side while part
//! of it is cut off on the other.

use std::{
    cell::Cell,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{
    AnyElement, App, Bounds, Corners, CursorStyle, DevicePixels, Entity, KeyDownEvent, ObjectFit,
    Pixels, Point, RenderImage, ScrollDelta, SharedString, Size, Window, black, canvas, div, point,
    prelude::*, px, size, white,
};
use hushroom_core::application::Action;
use kit::icons::{Icon, Lucide};
use kit::primitives::{DragAxis, ModalLayout, ModalPortal, PointerDrag};
use kit::ui::{ContextMenu, DropdownMenuItem};

use super::store::HushroomStore;
use super::views::common::{file_export_available, save_file_async};

pub const MIN_ZOOM: f32 = 10.0;
pub const MAX_ZOOM: f32 = 600.0;
/// What the toolbar's buttons zoom by.
const ZOOM_STEP: f32 = 50.0;
/// Between the viewer and the window's edge.
const MARGIN: f32 = 16.0;
/// What a double click zooms to from 100%.
const CLOSE_UP: f32 = 200.0;
/// Two presses this close in time and place are a double click.
const DOUBLE_CLICK: Duration = Duration::from_millis(350);
const DOUBLE_CLICK_REACH: f32 = 6.0;

/// The viewer's area before it has been drawn once.
fn undrawn() -> Size<Pixels> {
    size(px(640.0), px(340.0))
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImageView {
    /// The picture this is about: the message, and the attachment's place in
    /// it. Another picture starts from the middle at 100%.
    of: Option<(String, usize)>,
    zoom: f32,
    /// From the area's middle to the picture's middle.
    pan: Point<Pixels>,
    /// Where the picture was when the drag under way began.
    drag_from: Point<Pixels>,
    last_press: Option<(Instant, Point<Pixels>)>,
    /// The press under way began off the picture and has not moved: let go,
    /// it closes the viewer, as a click on cordn.net's backdrop does.
    closing: bool,
}

impl Default for ImageView {
    fn default() -> Self {
        Self {
            of: None,
            zoom: 100.0,
            pan: Point::default(),
            drag_from: Point::default(),
            last_press: None,
            closing: false,
        }
    }
}

impl ImageView {
    /// The zoom and the place of the picture `item`'s attachment `index`.
    pub fn shown(&self, item: &str, index: usize) -> (f32, Point<Pixels>) {
        match &self.of {
            Some((of, at)) if of == item && *at == index => (self.zoom, self.pan),
            _ => (100.0, Point::default()),
        }
    }

    /// This, to change, as it stands for that picture.
    pub fn of(&mut self, item: &str, index: usize) -> &mut Self {
        if !matches!(&self.of, Some((of, at)) if of == item && *at == index) {
            *self = Self {
                of: Some((item.to_owned(), index)),
                ..Self::default()
            };
        }
        self
    }

    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    /// A press at `at`, on the picture or off it. True when it is the second
    /// of a double click on the picture.
    pub fn pressed(&mut self, at: Point<Pixels>, now: Instant, on_picture: bool) -> bool {
        self.drag_from = self.pan;
        self.closing = !on_picture;
        if !on_picture {
            self.last_press = None;
            return false;
        }
        let near = |a: Pixels, b: Pixels| (f32::from(a) - f32::from(b)).abs() <= DOUBLE_CLICK_REACH;
        let double = self.last_press.is_some_and(|(then, was)| {
            now.duration_since(then) <= DOUBLE_CLICK && near(at.x, was.x) && near(at.y, was.y)
        });
        self.last_press = (!double).then_some((now, at));
        double
    }

    /// The pointer is `by` from where it was pressed.
    pub fn dragged(&mut self, by: Point<Pixels>, picture: Size<u32>, area: Option<Bounds<Pixels>>) {
        let far = |by: Pixels| f32::from(by).abs() > DOUBLE_CLICK_REACH;
        if far(by.x) || far(by.y) {
            self.closing = false;
        }
        self.pan = self.drag_from + by;
        self.keep_in(picture, area);
    }

    /// The press is let go. True when it began off the picture and did not
    /// move, which closes the viewer.
    pub fn released(&mut self) -> bool {
        std::mem::take(&mut self.closing)
    }

    /// Moves the picture by `by`.
    pub fn scrolled(
        &mut self,
        by: Point<Pixels>,
        picture: Size<u32>,
        area: Option<Bounds<Pixels>>,
    ) {
        self.pan = self.pan + by;
        self.keep_in(picture, area);
    }

    /// Zooms to `zoom` percent. What is under `about`, a place in the window,
    /// stays under it; with none, what is in the middle stays there.
    pub fn zoom_to(
        &mut self,
        zoom: f32,
        about: Option<Point<Pixels>>,
        picture: Size<u32>,
        area: Option<Bounds<Pixels>>,
    ) {
        let zoom = if zoom.is_finite() { zoom } else { 100.0 }.clamp(MIN_ZOOM, MAX_ZOOM);
        let anchor = match (about, area) {
            (Some(about), Some(area)) => about - area.center(),
            _ => Point::default(),
        };
        let ratio = zoom / self.zoom;
        self.pan = point(
            anchor.x - (anchor.x - self.pan.x) * ratio,
            anchor.y - (anchor.y - self.pan.y) * ratio,
        );
        self.zoom = zoom;
        self.keep_in(picture, area);
    }

    /// A double click: close up on what is under `about`, or back to the
    /// whole picture.
    pub fn toggled(
        &mut self,
        about: Point<Pixels>,
        picture: Size<u32>,
        area: Option<Bounds<Pixels>>,
    ) {
        if self.zoom > 100.0 {
            self.zoom_to(100.0, None, picture, area);
        } else {
            self.zoom_to(CLOSE_UP, Some(about), picture, area);
        }
    }

    fn keep_in(&mut self, picture: Size<u32>, area: Option<Bounds<Pixels>>) {
        let (reach_x, reach_y) = reach(self.zoom, picture, area);
        self.pan = point(
            px(f32::from(self.pan.x).clamp(-reach_x, reach_x)),
            px(f32::from(self.pan.y).clamp(-reach_y, reach_y)),
        );
    }
}

/// How far a picture at `zoom` percent can be moved each way, across and
/// down, before its edge would come inside the area's.
pub fn reach(zoom: f32, picture: Size<u32>, area: Option<Bounds<Pixels>>) -> (f32, f32) {
    let area = area.map_or_else(undrawn, |area| area.size);
    let (across, down) = (f32::from(area.width), f32::from(area.height));
    if across <= 0.0 || down <= 0.0 {
        return (0.0, 0.0);
    }
    let fit = fitted(picture, area);
    let scale = zoom / 100.0;
    (
        ((fit.width * scale - across) / 2.0).max(0.0),
        ((fit.height * scale - down) / 2.0).max(0.0),
    )
}

/// The size of `picture` at 100% in an area of `area`, in points: the
/// largest that fits whole, but no larger than its own pixels, one to a
/// point. A point is a pixel of a web page, so a picture is as large here as
/// cordn.net shows it, on any screen: on a Retina screen, where a point is
/// two of the screen's pixels each way, it is not drawn at half that size.
pub fn fitted(picture: Size<u32>, area: Size<Pixels>) -> Size<f32> {
    let (width, height) = (picture.width.max(1) as f32, picture.height.max(1) as f32);
    let (across, down) = (
        f32::from(area.width).max(0.0),
        f32::from(area.height).max(0.0),
    );
    let scale = (across / width).min(down / height).min(1.0);
    size(width * scale, height * scale)
}

/// The long side, in pixels, to decode the picture of `picture` pixels at
/// viewing size again at, when drawn at `zoom` percent in `area` on a screen
/// of `scale` pixels to a point it would be stretched: past 100% only, in
/// steps of 512, and no larger than the picture as sent or
/// [`hushroom_core::chat::SHARP_VIEW_MOST`]. `None` when the copy held or
/// asked for is near enough.
pub fn sharper_side(
    picture: Size<u32>,
    sharpen: Sharpen,
    area: Size<Pixels>,
    zoom: f32,
    scale: f32,
) -> Option<u32> {
    if !zoom.is_finite() || zoom <= 100.0 {
        return None;
    }
    let fit = fitted(picture, area);
    let drawn = fit.width.max(fit.height) * zoom / 100.0 * scale.max(1.0);
    let most = sharpen
        .original
        .unwrap_or(hushroom_core::chat::SHARP_VIEW_MOST)
        .min(hushroom_core::chat::SHARP_VIEW_MOST);
    let want = (((drawn / 512.0).ceil() as u32).saturating_mul(512)).min(most);
    let have = picture.width.max(picture.height).max(sharpen.asked);
    // A little short is not soft enough to see, and not worth a decode.
    (want as f32 > have as f32 * 1.1).then_some(want)
}

/// Where `picture` is drawn in `area` at `zoom` percent, moved `pan` from
/// the middle.
pub fn placed(
    area: Bounds<Pixels>,
    picture: Size<u32>,
    zoom: f32,
    pan: Point<Pixels>,
) -> Bounds<Pixels> {
    let fit = fitted(picture, area.size);
    let scale = zoom / 100.0;
    let (width, height) = (fit.width * scale, fit.height * scale);
    let middle = area.center() + pan;
    Bounds::new(
        point(middle.x - px(width / 2.0), middle.y - px(height / 2.0)),
        size(px(width), px(height)),
    )
}

/// The viewer's size in a window whose content is `viewport`: all of it but
/// a narrow margin, as cordn.net leaves.
pub fn frame(viewport: Size<Pixels>) -> Size<Pixels> {
    let less = |by: Pixels| (by - px(2.0 * MARGIN)).max(px(0.0));
    size(less(viewport.width), less(viewport.height))
}

/// Where a picture of `picture` pixels goes to be whole inside `area`, as
/// large as fits, in the middle, keeping its shape.
pub fn whole_within(area: Bounds<Pixels>, picture: Size<DevicePixels>) -> Bounds<Pixels> {
    ObjectFit::Contain.get_bounds(area, picture)
}

/// A picture drawn whole inside the box it is given, whatever the box's
/// shape. GPUI's `img` gives its box the picture's own shape where it can,
/// so a tall picture asked to fill a wide box came out taller than the box
/// and was cut off top and bottom; this draws into the box as it is. It
/// shows a moving picture's first frame, as an `img` without an id does.
pub fn contained(image: Arc<RenderImage>) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            if image.frame_count() == 0 {
                return;
            }
            let place = whole_within(bounds, image.size(0));
            let _ = window.paint_image(bounds, place, Corners::default(), image.clone(), 0, false);
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// What the picture in front could be decoded again at, for a zoom past its
/// viewing size: see [`sharper_side`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sharpen {
    /// The long side of the picture as it was sent, when that is larger
    /// than its viewing size; `None` when it isn't known.
    pub original: Option<u32>,
    /// The long side of the larger copy held or asked for, if any.
    pub asked: u32,
}

/// One picture in the viewer: what [`stage`] needs to draw it.
#[derive(Clone)]
pub struct Staged {
    pub item: String,
    pub index: usize,
    /// What is drawn: the picture at viewing size, or a larger copy of it.
    pub image: Arc<RenderImage>,
    /// The picture's size at viewing size, in its pixels, which places it
    /// whichever copy is drawn.
    pub picture: Size<u32>,
    /// Set for a still picture in front that can be decoded again larger.
    pub sharpen: Option<Sharpen>,
    pub zoom: f32,
    pub pan: Point<Pixels>,
    /// Where the viewer's area is kept once it has been drawn.
    pub area: Rc<Cell<Option<Bounds<Pixels>>>>,
}

/// The picture in the viewer's area, where its zoom and place put it. A drag
/// moves it, a trackpad scroll moves it, a pinch, a mouse wheel or a scroll
/// with Ctrl or Cmd held zooms on the pointer, a double click on it goes
/// close up and back, and a click off it closes the viewer.
pub fn stage(store: &Entity<HushroomStore>, staged: Staged) -> AnyElement {
    let Staged {
        item,
        index,
        image,
        picture,
        sharpen,
        zoom,
        pan,
        area,
    } = staged;
    let (across, down) = reach(zoom, picture, area.get());
    let st_sharpen = store.clone();
    let item_sharpen = item.clone();
    let movable = across > 0.0 || down > 0.0;

    // Each handler changes this picture's view in the store and redraws.
    let change = |store: &Entity<HushroomStore>, item: &str| {
        let (store, item) = (store.clone(), item.to_owned());
        move |cx: &mut gpui::App, then: &dyn Fn(&mut ImageView, Option<Bounds<Pixels>>) -> bool| {
            store.update(cx, |s, cx| {
                let area = s.image_area.get();
                if then(s.image_view.of(&item, index), area) {
                    cx.notify();
                }
            });
        }
    };
    let (on_scroll, on_pinch, on_press, on_drag) = (
        change(store, &item),
        change(store, &item),
        change(store, &item),
        change(store, &item),
    );
    let on_release = {
        let (store, item) = (store.clone(), item.clone());
        move |cx: &mut App| {
            store.update(cx, |s, cx| {
                if s.image_view.of(&item, index).released() {
                    s.dispatch(Action::CloseImage, cx);
                }
            });
        }
    };

    let view = div()
        .size_full()
        .relative()
        .overflow_hidden()
        .child(
            // Drawn where its zoom and place put it in the area as it is
            // now; the image cache swaps an animation's frames in.
            canvas(
                move |bounds, _, _| area.set(Some(bounds)),
                move |bounds, _, window, cx| {
                    if image.frame_count() == 0 {
                        return;
                    }
                    // Zoomed past what its copy holds for this screen: it
                    // is decoded again larger, off the window's thread.
                    if let Some(sharpen) = sharpen
                        && let Some(side) =
                            sharper_side(picture, sharpen, bounds.size, zoom, window.scale_factor())
                    {
                        let (store, item) = (st_sharpen.clone(), item_sharpen.clone());
                        cx.defer(move |cx| {
                            store.update(cx, |s, cx| {
                                s.dispatch(Action::SharpenImage { item, index, side }, cx)
                            });
                        });
                    }
                    let place = placed(bounds, picture, zoom, pan);
                    let _ = window.paint_image(
                        bounds,
                        place,
                        Corners::default(),
                        image.clone(),
                        0,
                        false,
                    );
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
        .on_scroll(move |event, _, cx| {
            cx.stop_propagation();
            let zooming = event.modifiers.platform || event.modifiers.control;
            let (delta, about) = (event.delta, event.position);
            on_scroll(cx, &|view, area| {
                match delta {
                    ScrollDelta::Lines(lines) => {
                        let lines = if lines.y != 0.0 { lines.y } else { lines.x };
                        let to = view.zoom() * 1.1f32.powf(lines.clamp(-4.0, 4.0));
                        view.zoom_to(to, Some(about), picture, area);
                    }
                    ScrollDelta::Pixels(by) if zooming => {
                        let to = view.zoom() * (f32::from(by.y) / 200.0).clamp(-0.5, 0.5).exp();
                        view.zoom_to(to, Some(about), picture, area);
                    }
                    ScrollDelta::Pixels(by) => view.scrolled(by, picture, area),
                }
                true
            });
        })
        .on_pinch(move |event, _, cx| {
            cx.stop_propagation();
            let (delta, about) = (event.delta, event.position);
            on_pinch(cx, &|view, area| {
                view.zoom_to(view.zoom() * (1.0 + delta), Some(about), picture, area);
                true
            });
        });

    let hand = |held: bool| match (movable, held) {
        (false, _) => CursorStyle::Arrow,
        (true, false) => CursorStyle::OpenHand,
        (true, true) => CursorStyle::ClosedHand,
    };
    PointerDrag::new(SharedString::from(format!("image-view-{index}")), view)
        .axis(DragAxis::Both)
        .cursor(hand(false))
        .active_cursor(hand(true))
        .on_drag_start(move |at, _, cx| {
            on_press(cx, &|view, area| {
                // Before the area is drawn there is nothing off the picture.
                let on_picture = area
                    .is_none_or(|area| placed(area, picture, view.zoom, view.pan).contains(&at));
                let double = view.pressed(at, Instant::now(), on_picture);
                if double {
                    view.toggled(at, picture, area);
                }
                double
            });
        })
        .on_drag_move(move |frame, _, cx| {
            let by = frame.position - frame.start_position;
            on_drag(cx, &|view, _| {
                view.dragged(by, picture, Some(frame.element_bounds));
                true
            });
        })
        .on_drag_end(move |_, cx| on_release(cx))
        .into_any_element()
}

/// One of a message's pictures, as the viewer has it.
pub struct Slide {
    /// The attachment's place in the message.
    pub index: usize,
    pub name: String,
    /// The picture, or what to say while it can't show: that it is still
    /// coming, or why it won't.
    pub picture: Result<Staged, &'static str>,
}

/// What the viewer shows: a message's pictures, one of them in front.
pub struct Shown {
    pub item: String,
    pub slides: Vec<Slide>,
    /// Which of `slides` is in front.
    pub active: usize,
    pub zoom: f32,
    pub pan: Point<Pixels>,
}

/// The viewer over the window while `shown` is something. It is drawn closed
/// as well, so that it gives focus back and leaves the stack of open layers
/// when it closes.
pub fn viewer(store: &Entity<HushroomStore>, shown: Option<Shown>) -> AnyElement {
    let st_close = store.clone();
    let portal = ModalPortal::new("image-viewer")
        .open(shown.is_some())
        .layout(ModalLayout::Centered)
        .priority(92)
        .on_open_change(move |open, _, cx| {
            if !open {
                st_close.update(cx, |s, cx| s.dispatch(Action::CloseImage, cx));
            }
        });
    match shown {
        Some(shown) => {
            let store = store.clone();
            portal
                .content(move |window, cx| shown_view(&store, shown, window, cx))
                .into_any_element()
        }
        None => portal.into_any_element(),
    }
}

/// A round button of the viewer's, light on the dark, as cordn.net's are.
fn tool(
    id: &'static str,
    icon: Lucide,
    enabled: bool,
    on: impl Fn(&mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .size(px(36.0))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded_lg()
        .bg(white().opacity(0.1))
        .when(enabled, |d| {
            d.cursor_pointer()
                .hover(|d| d.bg(white().opacity(0.2)))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    on(cx);
                })
        })
        .when(!enabled, |d| d.opacity(0.4))
        .child(Icon::new(icon).size(px(20.0)).color(white()))
}

fn shown_view(
    store: &Entity<HushroomStore>,
    shown: Shown,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let Shown {
        item,
        slides,
        active,
        zoom,
        pan,
    } = shown;
    let indices: Vec<usize> = slides.iter().map(|slide| slide.index).collect();
    let total = indices.len();
    let active = active.min(total.saturating_sub(1));
    let Some(slide) = slides.into_iter().nth(active) else {
        return div().into_any_element();
    };
    let (index, name) = (slide.index, slide.name);
    let save_name = name.clone();
    let picture = slide.picture.as_ref().ok().map(|staged| staged.picture);

    // Holds the keys while the viewer is open: the arrows step through the
    // message's pictures, and +, - and 0 zoom. Escape is the portal's.
    let keys = window
        .use_keyed_state("image-viewer-keys", cx, |_, cx| cx.focus_handle())
        .read(cx)
        .clone();
    if !keys.is_focused(window) {
        let keys = keys.clone();
        window.defer(cx, move |window, cx| window.focus(&keys, cx));
    }

    let close = {
        let store = store.clone();
        move |cx: &mut App| store.update(cx, |s, cx| s.dispatch(Action::CloseImage, cx))
    };
    let step: Rc<dyn Fn(isize, &mut App)> = {
        let (store, item, indices) = (store.clone(), item.clone(), indices.clone());
        Rc::new(move |by, cx| {
            if indices.len() < 2 {
                return;
            }
            let to = (active as isize + by).rem_euclid(indices.len() as isize) as usize;
            let (item, index) = (item.clone(), indices[to]);
            store.update(cx, |s, cx| {
                s.dispatch(Action::ViewImage { item, index }, cx)
            });
        })
    };
    // About the middle, as the toolbar's buttons zoom.
    let zoom_to: Rc<dyn Fn(f32, &mut App)> = {
        let (store, item) = (store.clone(), item.clone());
        Rc::new(move |to, cx| {
            let Some(picture) = picture else {
                return;
            };
            store.update(cx, |s, cx| {
                let area = s.image_area.get();
                s.image_view
                    .of(&item, index)
                    .zoom_to(to, None, picture, area);
                cx.notify();
            });
        })
    };
    let download = {
        let (store, item) = (store.clone(), item.clone());
        move |cx: &mut App| {
            let item = item.clone();
            save_file_async(
                "Save Attachment",
                name.clone(),
                &store,
                cx,
                move |path, s, cx| {
                    s.dispatch(Action::SaveAttachment { item, index, path }, cx);
                },
            );
        }
    };

    let loaded = picture.is_some();
    let whole = zoom == 100.0 && pan == Point::default();
    let (z_out, z_in, z_reset, z_key) = (
        zoom_to.clone(),
        zoom_to.clone(),
        zoom_to.clone(),
        zoom_to.clone(),
    );
    let toolbar = div()
        .absolute()
        .top_3()
        .right_3()
        .occlude()
        .flex()
        .items_center()
        .gap_1()
        .child(tool(
            "image-viewer-zoom-out",
            Lucide::ZoomOut,
            loaded && zoom > MIN_ZOOM,
            move |cx| z_out(zoom - ZOOM_STEP, cx),
        ))
        .child(
            div()
                .min_w(px(48.0))
                .text_center()
                .text_xs()
                .text_color(white().opacity(0.7))
                .child(format!("{}%", zoom.round() as u32)),
        )
        .child(tool(
            "image-viewer-zoom-in",
            Lucide::ZoomIn,
            loaded && zoom < MAX_ZOOM,
            move |cx| z_in(zoom + ZOOM_STEP, cx),
        ))
        .child(tool(
            "image-viewer-reset",
            Lucide::House,
            loaded && !whole,
            move |cx| z_reset(100.0, cx),
        ))
        .when(file_export_available(), |d| {
            d.child(tool(
                "image-viewer-download",
                Lucide::Download,
                true,
                download,
            ))
        })
        .child(tool("image-viewer-close", Lucide::X, true, close.clone()));

    let body = match slide.picture {
        Ok(staged) => div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .child(stage(store, staged))
            .into_any_element(),
        Err(note) => div()
            .id("image-viewer-note")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .text_sm()
            .text_color(white().opacity(0.7))
            .on_click(move |_, _, cx| close(cx))
            .child(note)
            .into_any_element(),
    };

    let (step_prev, step_next, step_key) = (step.clone(), step.clone(), step);
    let arrow = |id: &'static str, icon: Lucide, step: Rc<dyn Fn(isize, &mut App)>, by: isize| {
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .flex()
            .items_center()
            .child(
                div()
                    .occlude()
                    .child(tool(id, icon, true, move |cx| step(by, cx))),
            )
    };
    let surface = div()
        .id("image-viewer")
        .track_focus(&keys)
        .relative()
        .w(frame(window.viewport_size()).width)
        .h(frame(window.viewport_size()).height)
        .rounded_lg()
        .overflow_hidden()
        // Over the portal's scrim, as dark as cordn.net's backdrop.
        .bg(black().opacity(0.8))
        .on_key_down(move |event: &KeyDownEvent, _, cx| {
            let held = &event.keystroke.modifiers;
            if held.control || held.platform || held.alt {
                return;
            }
            match event.keystroke.key.as_str() {
                "left" => step_key(-1, cx),
                "right" => step_key(1, cx),
                "=" | "+" => z_key(zoom + ZOOM_STEP, cx),
                "-" => z_key(zoom - ZOOM_STEP, cx),
                "0" => z_key(100.0, cx),
                _ => return,
            }
            cx.stop_propagation();
        })
        .child(body)
        .when(total > 1, |d| {
            d.child(
                div()
                    .absolute()
                    .top_3()
                    .left_3()
                    // A click on it is not a click on the backdrop.
                    .occlude()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(white().opacity(0.1))
                    .text_xs()
                    .text_color(white().opacity(0.7))
                    .child(format!("{} / {total}", active + 1)),
            )
            .child(arrow("image-viewer-prev", Lucide::ChevronLeft, step_prev, -1).left_3())
            .child(arrow("image-viewer-next", Lucide::ChevronRight, step_next, 1).right_3())
        })
        .child(toolbar);

    // Right-click (or a touch long-press) on the picture copies it, the file
    // as it came; saving stays one menu item away from the toolbar's button.
    let copy_store = store.clone();
    let copy_item = item.clone();
    let mut menu = ContextMenu::new("image-viewer-ctx")
        .full_width(true)
        .trigger(surface)
        .item(
            DropdownMenuItem::new("Copy Image")
                .icon(Lucide::Copy)
                .disabled(!loaded)
                .on_click(move |_, cx| {
                    copy_store.update(cx, |s, cx| {
                        s.dispatch(
                            Action::CopyAttachment {
                                item: copy_item.clone(),
                                index,
                            },
                            cx,
                        )
                    });
                }),
        );
    if file_export_available() {
        let save_store = store.clone();
        let save_item = item.clone();
        menu = menu.item(
            DropdownMenuItem::new("Save Image…")
                .icon(Lucide::Download)
                .on_click(move |_, cx| {
                    let item = save_item.clone();
                    save_file_async(
                        "Save Attachment",
                        save_name.clone(),
                        &save_store,
                        cx,
                        move |path, s, cx| {
                            s.dispatch(Action::SaveAttachment { item, index, path }, cx);
                        },
                    );
                }),
        );
    }
    menu.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 600 by 300 area whose corner is at (100, 50) in the window.
    fn area() -> Option<Bounds<Pixels>> {
        Some(Bounds::new(
            point(px(100.0), px(50.0)),
            size(px(600.0), px(300.0)),
        ))
    }

    /// Twice as wide as tall, as the area is, so at 100% it fills it.
    const PICTURE: Size<u32> = size(1200, 600);

    /// A 1920 by 1200 copy of a larger photo, in a viewer of 1400 by 875
    /// points: zoomed in on a Retina screen it is decoded again larger,
    /// within what was sent and the cap; at 100%, or with a large enough
    /// copy held or asked for, it is not.
    #[test]
    fn a_picture_zoomed_past_its_copy_is_decoded_again_larger() {
        let picture = size(1920, 1200);
        let area = size(px(1400.0), px(875.0));
        let unknown = Sharpen {
            original: None,
            asked: 0,
        };
        let side = |sharpen, zoom, scale| sharper_side(picture, sharpen, area, zoom, scale);

        assert_eq!(side(unknown, 100.0, 2.0), None, "only when zoomed");
        // 1400 points at 150% on two pixels to a point: 4200 pixels, capped.
        assert_eq!(side(unknown, 150.0, 2.0), Some(4096));
        // On a screen of one pixel to a point: 2100, in a step of 512.
        assert_eq!(side(unknown, 150.0, 1.0), Some(2560));
        assert_eq!(side(unknown, 110.0, 1.0), None, "1540 is near enough");
        let sent = Sharpen {
            original: Some(3000),
            asked: 0,
        };
        assert_eq!(side(sent, 300.0, 2.0), Some(3000), "no larger than sent");
        let asked = Sharpen {
            original: None,
            asked: 4096,
        };
        assert_eq!(side(asked, 600.0, 2.0), None, "held or on its way");
        let whole = Sharpen {
            original: Some(1920),
            asked: 0,
        };
        assert_eq!(
            side(whole, 300.0, 2.0),
            None,
            "the copy is the whole picture"
        );
    }

    #[test]
    fn a_tall_picture_is_whole_inside_a_wide_area() {
        let area = area().unwrap();
        // A phone's video, 9 by 16, in the 600 by 300 area: as tall as the
        // area, and in the middle of its width.
        let tall = size(DevicePixels(1080), DevicePixels(1920));
        let place = whole_within(area, tall);
        assert_eq!(place.size.height, px(300.0));
        assert_eq!(place.size.width, px(168.75));
        assert_eq!(
            place.origin,
            point(px(100.0 + (600.0 - 168.75) / 2.0), px(50.0))
        );
        assert_eq!(area.intersect(&place), place, "none of it is outside");

        // And a wide one in the same area is as wide as the area.
        let wide = size(DevicePixels(1600), DevicePixels(400));
        let place = whole_within(area, wide);
        assert_eq!(place.size, size(px(600.0), px(150.0)));
        assert_eq!(place.origin, point(px(100.0), px(50.0 + 75.0)));
    }

    #[test]
    fn a_large_picture_fits_the_area_whole_and_a_small_one_keeps_its_size() {
        let area = size(px(1000.0), px(800.0));
        // A Retina screenshot, 2000 by 1000: as wide as the area.
        assert_eq!(fitted(size(2000, 1000), area), size(1000.0, 500.0));
        // Tall: as tall as the area.
        assert_eq!(fitted(size(1080, 1920), area), size(450.0, 800.0));
        // Smaller than the area each way: one pixel to a point, not blown up.
        assert_eq!(fitted(size(300, 200), area), size(300.0, 200.0));
        // No area, or no picture, is no trouble.
        assert_eq!(
            fitted(size(300, 200), size(px(0.0), px(0.0))),
            size(0.0, 0.0)
        );
        assert_eq!(fitted(size(0, 0), area), size(1.0, 1.0));
    }

    #[test]
    fn a_small_picture_moves_only_once_zoomed_past_the_area() {
        // 300 by 200 in the 600 by 300 area keeps its size: at 100% and
        // 150% it is inside; at 200% it is 600 by 400, taller by 100.
        let small = size(300, 200);
        assert_eq!(reach(100.0, small, area()), (0.0, 0.0));
        assert_eq!(reach(150.0, small, area()), (0.0, 0.0));
        assert_eq!(reach(200.0, small, area()), (0.0, 50.0));
    }

    #[test]
    fn the_picture_is_placed_in_the_middle_zoomed_about_it_and_moved_by_the_pan() {
        let area = area().unwrap();
        // The 600 by 300 area's middle is at (400, 200).
        let whole = placed(area, PICTURE, 100.0, Point::default());
        assert_eq!(whole, area);
        let small = placed(area, size(300, 200), 100.0, Point::default());
        assert_eq!(
            small,
            Bounds::new(point(px(250.0), px(100.0)), size(px(300.0), px(200.0)))
        );
        let close = placed(area, PICTURE, 200.0, point(px(-150.0), px(-50.0)));
        assert_eq!(
            close,
            Bounds::new(point(px(-350.0), px(-150.0)), size(px(1200.0), px(600.0)))
        );
    }

    #[test]
    fn the_viewer_takes_the_window_less_a_margin() {
        assert_eq!(
            frame(size(px(1440.0), px(900.0))),
            size(px(1408.0), px(868.0))
        );
        assert_eq!(frame(size(px(20.0), px(40.0))), size(px(0.0), px(8.0)));
    }

    #[test]
    fn a_click_off_the_picture_closes_and_a_drag_or_a_click_on_it_does_not() {
        let mut view = ImageView::default();
        let now = Instant::now();
        // Off the picture, let go where it was pressed.
        assert!(!view.pressed(point(px(10.0), px(10.0)), now, false));
        assert!(view.released());
        // Only once.
        assert!(!view.released());
        // Off it, then dragged: that is a pan, not a click.
        view.pressed(point(px(10.0), px(10.0)), now, false);
        view.dragged(point(px(30.0), px(0.0)), PICTURE, area());
        assert!(!view.released());
        // Off it, shaken a little: still a click.
        view.pressed(point(px(10.0), px(10.0)), now, false);
        view.dragged(point(px(3.0), px(-2.0)), PICTURE, area());
        assert!(view.released());
        // On it.
        view.pressed(point(px(400.0), px(200.0)), now, true);
        assert!(!view.released());
        // Two presses off it are not a double click.
        let spot = point(px(10.0), px(10.0));
        assert!(!view.pressed(spot, now, false));
        assert!(!view.pressed(spot, now + Duration::from_millis(100), false));
    }

    fn at(view: &ImageView) -> (f32, f32) {
        (f32::from(view.pan.x), f32::from(view.pan.y))
    }

    #[test]
    fn a_picture_that_fits_cannot_be_moved() {
        let mut view = ImageView::default();
        view.pressed(point(px(0.0), px(0.0)), Instant::now(), true);
        view.dragged(point(px(80.0), px(-40.0)), PICTURE, area());
        assert_eq!(at(&view), (0.0, 0.0));
        view.scrolled(point(px(15.0), px(15.0)), PICTURE, area());
        assert_eq!(at(&view), (0.0, 0.0));
    }

    #[test]
    fn a_zoomed_picture_moves_with_the_pointer_and_stops_at_its_edge() {
        let mut view = ImageView::default();
        view.zoom_to(200.0, None, PICTURE, area());
        // Twice the area's size: 300 to spare across, 150 down.
        assert_eq!(reach(200.0, PICTURE, area()), (300.0, 150.0));

        view.pressed(point(px(400.0), px(200.0)), Instant::now(), true);
        view.dragged(point(px(120.0), px(-60.0)), PICTURE, area());
        assert_eq!(at(&view), (120.0, -60.0));
        // The drag is measured from where it began, not added up.
        view.dragged(point(px(130.0), px(-70.0)), PICTURE, area());
        assert_eq!(at(&view), (130.0, -70.0));
        view.dragged(point(px(900.0), px(-900.0)), PICTURE, area());
        assert_eq!(at(&view), (300.0, -150.0));

        // A second drag starts from where the first left the picture.
        view.pressed(
            point(px(400.0), px(200.0)),
            Instant::now() + DOUBLE_CLICK * 4,
            true,
        );
        view.dragged(point(px(-50.0), px(20.0)), PICTURE, area());
        assert_eq!(at(&view), (250.0, -130.0));

        view.scrolled(point(px(-250.0), px(130.0)), PICTURE, area());
        assert_eq!(at(&view), (0.0, 0.0));
    }

    #[test]
    fn a_picture_narrower_than_the_area_moves_only_the_way_it_overflows() {
        // Square: 300 by 300 at 100% in the 600 by 300 area.
        let square = size(500, 500);
        assert_eq!(reach(100.0, square, area()), (0.0, 0.0));
        // 450 by 450 at 150%: still narrower than the area, taller by 150.
        assert_eq!(reach(150.0, square, area()), (0.0, 75.0));
        let mut view = ImageView::default();
        view.zoom_to(150.0, None, square, area());
        view.scrolled(point(px(40.0), px(40.0)), square, area());
        assert_eq!(at(&view), (0.0, 40.0));
    }

    #[test]
    fn zooming_keeps_what_is_under_the_pointer_there() {
        let mut view = ImageView::default();
        // 150 right of the middle and 50 below it.
        let pointer = point(px(550.0), px(250.0));
        view.zoom_to(200.0, Some(pointer), PICTURE, area());
        // That spot of the picture is now 300 right and 100 below the
        // picture's middle, so the picture moved 150 left and 50 up.
        assert_eq!(at(&view), (-150.0, -50.0));
        // And back out again to where it began.
        view.zoom_to(100.0, Some(pointer), PICTURE, area());
        assert_eq!(at(&view), (0.0, 0.0));
    }

    #[test]
    fn zooming_out_brings_a_moved_picture_back_inside() {
        let mut view = ImageView::default();
        view.zoom_to(300.0, None, PICTURE, area());
        view.scrolled(point(px(600.0), px(300.0)), PICTURE, area());
        assert_eq!(at(&view), (600.0, 300.0));
        view.zoom_to(200.0, None, PICTURE, area());
        assert_eq!(at(&view), (300.0, 150.0));
        view.zoom_to(100.0, None, PICTURE, area());
        assert_eq!(at(&view), (0.0, 0.0));
    }

    #[test]
    fn zoom_stays_between_its_ends_whatever_is_asked() {
        let mut view = ImageView::default();
        for (asked, got) in [
            (5.0, MIN_ZOOM),
            (9000.0, MAX_ZOOM),
            (f32::NAN, 100.0),
            (f32::INFINITY, 100.0),
        ] {
            view.zoom_to(asked, None, PICTURE, area());
            assert_eq!(view.zoom(), got);
        }
    }

    #[test]
    fn a_double_click_zooms_in_on_the_spot_and_the_next_one_shows_it_all() {
        let mut view = ImageView::default();
        let spot = point(px(550.0), px(250.0));
        let start = Instant::now();
        assert!(!view.pressed(spot, start, true));
        assert!(view.pressed(spot, start + Duration::from_millis(200), true));
        view.toggled(spot, PICTURE, area());
        assert_eq!((view.zoom(), at(&view)), (200.0, (-150.0, -50.0)));
        // A third press straight after is the first of a new pair.
        assert!(!view.pressed(spot, start + Duration::from_millis(300), true));
        assert!(view.pressed(spot, start + Duration::from_millis(400), true));
        view.toggled(spot, PICTURE, area());
        assert_eq!((view.zoom(), at(&view)), (100.0, (0.0, 0.0)));

        // Too late, or somewhere else, is two single presses.
        let later = start + Duration::from_secs(5);
        assert!(!view.pressed(spot, later, true));
        assert!(!view.pressed(spot, later + Duration::from_secs(1), true));
        let later = later + Duration::from_secs(5);
        assert!(!view.pressed(spot, later, true));
        assert!(!view.pressed(
            point(px(300.0), px(250.0)),
            later + Duration::from_millis(100),
            true
        ));
    }

    #[test]
    fn another_picture_starts_whole_and_in_the_middle() {
        let mut view = ImageView::default();
        view.of("message", 0).zoom_to(200.0, None, PICTURE, area());
        view.of("message", 0)
            .scrolled(point(px(40.0), px(0.0)), PICTURE, area());
        assert_eq!(view.shown("message", 0), (200.0, point(px(40.0), px(0.0))));
        // Read for another picture, it says nothing of this one.
        assert_eq!(view.shown("message", 1), (100.0, Point::default()));
        assert_eq!(view.shown("other", 0), (100.0, Point::default()));
        // Changed for another picture, it starts again.
        assert_eq!(view.of("message", 1).zoom(), 100.0);
        assert_eq!(view.shown("message", 0), (100.0, Point::default()));
    }

    #[test]
    fn an_area_not_yet_drawn_or_of_no_size_is_no_trouble() {
        let mut view = ImageView::default();
        view.zoom_to(200.0, Some(point(px(5.0), px(5.0))), PICTURE, None);
        view.scrolled(point(px(10.0), px(0.0)), PICTURE, None);
        assert_eq!(at(&view), (10.0, 0.0));
        let nothing = Some(Bounds::new(Point::default(), size(px(0.0), px(0.0))));
        view.scrolled(point(px(10.0), px(0.0)), size(0, 0), nothing);
        assert_eq!(at(&view), (0.0, 0.0));
    }
}
