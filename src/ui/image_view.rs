//! Where a picture sits in the image viewer: how far it is zoomed, and how
//! far it has been moved from the middle.
//!
//! At 100% the picture is the largest that fits the viewer's area whole. A
//! picture zoomed past the area can be moved until its edge meets the area's
//! edge, and no further, so it never leaves an empty band on one side while
//! part of it is cut off on the other.

use std::{
    cell::Cell,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{
    AnyElement, Bounds, Corners, CursorStyle, DevicePixels, Entity, ObjectFit, Pixels, Point,
    RenderImage, ScrollDelta, SharedString, Size, canvas, div, img, point, prelude::*, px,
    relative, size,
};
use kit::primitives::{DragAxis, PointerDrag};

use super::store::HushroomStore;

pub const MIN_ZOOM: f32 = 50.0;
pub const MAX_ZOOM: f32 = 300.0;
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
}

impl Default for ImageView {
    fn default() -> Self {
        Self {
            of: None,
            zoom: 100.0,
            pan: Point::default(),
            drag_from: Point::default(),
            last_press: None,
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

    /// A press at `at`. True when it is the second of a double click.
    pub fn pressed(&mut self, at: Point<Pixels>, now: Instant) -> bool {
        self.drag_from = self.pan;
        let near = |a: Pixels, b: Pixels| (f32::from(a) - f32::from(b)).abs() <= DOUBLE_CLICK_REACH;
        let double = self.last_press.is_some_and(|(then, was)| {
            now.duration_since(then) <= DOUBLE_CLICK && near(at.x, was.x) && near(at.y, was.y)
        });
        self.last_press = (!double).then_some((now, at));
        double
    }

    /// The pointer is `by` from where it was pressed.
    pub fn dragged(&mut self, by: Point<Pixels>, picture: Size<u32>, area: Option<Bounds<Pixels>>) {
        self.pan = self.drag_from + by;
        self.keep_in(picture, area);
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
    let (width, height) = (picture.width.max(1) as f32, picture.height.max(1) as f32);
    let fit = (across / width).min(down / height) * zoom / 100.0;
    (
        ((width * fit - across) / 2.0).max(0.0),
        ((height * fit - down) / 2.0).max(0.0),
    )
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

/// One picture in the viewer: what [`stage`] needs to draw it.
#[derive(Clone)]
pub struct Staged {
    pub item: String,
    pub index: usize,
    pub image: Arc<RenderImage>,
    /// The picture's own size, in its pixels.
    pub picture: Size<u32>,
    pub zoom: f32,
    pub pan: Point<Pixels>,
    /// Where the viewer's area is kept once it has been drawn.
    pub area: Rc<Cell<Option<Bounds<Pixels>>>>,
}

/// The picture in the viewer's area, where its zoom and place put it. A drag
/// moves it, a trackpad scroll moves it, a pinch, a mouse wheel or a scroll
/// with Ctrl or Cmd held zooms on the pointer, and a double click goes close
/// up and back.
pub fn stage(store: &Entity<HushroomStore>, staged: Staged) -> AnyElement {
    let Staged {
        item,
        index,
        image,
        picture,
        zoom,
        pan,
        area,
    } = staged;
    let scale = zoom / 100.0;
    let inset = (1.0 - scale) / 2.0;
    let (across, down) = reach(zoom, picture, area.get());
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

    let image_id = SharedString::from(format!("image-view-img-{item}-{index}"));
    let view = div()
        .size_full()
        .relative()
        .overflow_hidden()
        .child(
            canvas(move |bounds, _, _| area.set(Some(bounds)), |_, _, _, _| {})
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
        )
        .child(
            // Moved as a whole by the pan; the picture's box inside it is the
            // area's size times the zoom, about the middle.
            div().absolute().left(pan.x).top(pan.y).size_full().child(
                div()
                    .absolute()
                    .left(relative(inset))
                    .top(relative(inset))
                    .w(relative(scale))
                    .h(relative(scale))
                    .child(
                        img(image)
                            .id(image_id)
                            .size_full()
                            .object_fit(ObjectFit::Contain),
                    ),
            ),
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
                let double = view.pressed(at, Instant::now());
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
        .into_any_element()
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

    fn at(view: &ImageView) -> (f32, f32) {
        (f32::from(view.pan.x), f32::from(view.pan.y))
    }

    #[test]
    fn a_picture_that_fits_cannot_be_moved() {
        let mut view = ImageView::default();
        view.pressed(point(px(0.0), px(0.0)), Instant::now());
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

        view.pressed(point(px(400.0), px(200.0)), Instant::now());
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
            (10.0, MIN_ZOOM),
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
        assert!(!view.pressed(spot, start));
        assert!(view.pressed(spot, start + Duration::from_millis(200)));
        view.toggled(spot, PICTURE, area());
        assert_eq!((view.zoom(), at(&view)), (200.0, (-150.0, -50.0)));
        // A third press straight after is the first of a new pair.
        assert!(!view.pressed(spot, start + Duration::from_millis(300)));
        assert!(view.pressed(spot, start + Duration::from_millis(400)));
        view.toggled(spot, PICTURE, area());
        assert_eq!((view.zoom(), at(&view)), (100.0, (0.0, 0.0)));

        // Too late, or somewhere else, is two single presses.
        let later = start + Duration::from_secs(5);
        assert!(!view.pressed(spot, later));
        assert!(!view.pressed(spot, later + Duration::from_secs(1)));
        let later = later + Duration::from_secs(5);
        assert!(!view.pressed(spot, later));
        assert!(!view.pressed(
            point(px(300.0), px(250.0)),
            later + Duration::from_millis(100)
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
