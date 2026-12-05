//! Moving pictures shown in the window, such as a camera in a call: each is
//! made at the size it's shown, straight into memory the UI shows without a
//! copy, in a few buffers [`Feed`] reuses frame after frame.

#[cfg(feature = "voice")]
use std::ffi::{c_int, c_uchar};
use std::{
    any::Any,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

/// A picture's planes as native code lays them out; see `native/picture.c`.
#[cfg(feature = "voice")]
#[repr(C)]
pub(crate) struct RawPicture {
    pub width: c_int,
    pub height: c_int,
    pub y: *const c_uchar,
    pub u: *const c_uchar,
    pub v: *const c_uchar,
    pub y_stride: c_int,
    pub u_stride: c_int,
    pub v_stride: c_int,
}

#[cfg(feature = "voice")]
unsafe extern "C" {
    fn hushroom_i420_to_rgba(
        picture: *const RawPicture,
        scratch: *mut c_uchar,
        rgba: *mut c_uchar,
        stride: c_int,
        width: c_int,
        height: c_int,
    );

    fn hushroom_bgra_to_rgba(
        bgra: *const c_uchar,
        bgra_stride: c_int,
        src_width: c_int,
        src_height: c_int,
        scratch: *mut c_uchar,
        rgba: *mut c_uchar,
        dst_stride: c_int,
        dst_width: c_int,
        dst_height: c_int,
    );
}

/// An I420 picture's planes, borrowed from whoever made it.
#[derive(Clone, Copy)]
pub struct I420<'a> {
    pub width: u32,
    pub height: u32,
    pub y: &'a [u8],
    pub u: &'a [u8],
    pub v: &'a [u8],
    /// Bytes a row of luma, then of each chroma plane.
    pub strides: [u32; 3],
}

impl<'a> I420<'a> {
    /// The planes `raw` points at, or none for an empty picture.
    ///
    /// # Safety
    /// `raw`'s planes must hold its height in rows of luma and half as many
    /// of each chroma plane, at its strides, for `'a`.
    #[cfg(all(feature = "voice", any(target_os = "linux", windows)))]
    pub(crate) unsafe fn from_raw(raw: &RawPicture) -> Option<Self> {
        if raw.width <= 0
            || raw.height <= 0
            || raw.y_stride <= 0
            || raw.u_stride <= 0
            || raw.v_stride <= 0
        {
            return None;
        }
        let (width, height) = (raw.width as u32, raw.height as u32);
        let chroma = height.div_ceil(2) as usize;
        // SAFETY: as the caller promised.
        let plane = |data: *const c_uchar, stride: c_int, rows: usize| unsafe {
            std::slice::from_raw_parts(data, stride as usize * rows)
        };
        Some(Self {
            width,
            height,
            y: plane(raw.y, raw.y_stride, height as usize),
            u: plane(raw.u, raw.u_stride, chroma),
            v: plane(raw.v, raw.v_stride, chroma),
            strides: [
                raw.y_stride as u32,
                raw.u_stride as u32,
                raw.v_stride as u32,
            ],
        })
    }

    #[cfg(feature = "voice")]
    pub(crate) fn raw(&self) -> RawPicture {
        RawPicture {
            width: self.width as c_int,
            height: self.height as c_int,
            y: self.y.as_ptr(),
            u: self.u.as_ptr(),
            v: self.v.as_ptr(),
            y_stride: self.strides[0] as c_int,
            u_stride: self.strides[1] as c_int,
            v_stride: self.strides[2] as c_int,
        }
    }

    /// Writes the picture scaled to `width` by `height` as RGBA into `rgba`,
    /// `width * 4` bytes a row, scaling through `scratch`, which it sizes
    /// once and keeps for the next picture.
    pub fn to_rgba(&self, scratch: &mut Vec<u8>, rgba: &mut [u8], width: u32, height: u32) {
        assert!(rgba.len() >= width as usize * height as usize * 4);
        // libyuv reads each plane at its stride, trusting it to be there.
        let (w, h) = (self.width as usize, self.height as usize);
        let rows = [h, h.div_ceil(2), h.div_ceil(2)];
        let widths = [w, w.div_ceil(2), w.div_ceil(2)];
        for (index, plane) in [self.y, self.u, self.v].into_iter().enumerate() {
            let stride = self.strides[index] as usize;
            assert!(stride >= widths[index] && plane.len() >= stride * rows[index]);
        }
        #[cfg(feature = "voice")]
        {
            if (width, height) != (self.width, self.height) {
                let chroma = width.div_ceil(2) as usize * height.div_ceil(2) as usize;
                scratch.resize(width as usize * height as usize + 2 * chroma, 0);
            }
            let raw = self.raw();
            // SAFETY: the planes outlive the call, `scratch` holds an I420
            // picture of the target size when it's needed, and `rgba` its RGBA.
            unsafe {
                hushroom_i420_to_rgba(
                    &raw,
                    scratch.as_mut_ptr(),
                    rgba.as_mut_ptr(),
                    (width * 4) as c_int,
                    width as c_int,
                    height as c_int,
                );
            }
        }
        #[cfg(not(feature = "voice"))]
        {
            let target_len = width as usize * height as usize * 4;
            let need_scale = (width, height) != (self.width, self.height);
            let out: &mut [u8] = if need_scale {
                scratch.resize(w * h * 4, 0);
                scratch.as_mut_slice()
            } else {
                &mut rgba[..target_len]
            };
            let [ys, us, vs] = [
                self.strides[0] as usize,
                self.strides[1] as usize,
                self.strides[2] as usize,
            ];
            for row in 0..h {
                let chroma_row = row / 2;
                for col in 0..w {
                    let y = i32::from(self.y[row * ys + col]);
                    let u = i32::from(self.u[chroma_row * us + col / 2]);
                    let v = i32::from(self.v[chroma_row * vs + col / 2]);
                    let c = y - 16;
                    let d = u - 128;
                    let e = v - 128;
                    let off = (row * w + col) * 4;
                    out[off] = ((298 * c + 409 * e + 128) >> 8).clamp(0, 255) as u8;
                    out[off + 1] = ((298 * c - 100 * d - 208 * e + 128) >> 8).clamp(0, 255) as u8;
                    out[off + 2] = ((298 * c + 516 * d + 128) >> 8).clamp(0, 255) as u8;
                    out[off + 3] = 255;
                }
            }
            if need_scale {
                let src = image::RgbaImage::from_raw(self.width, self.height, scratch[..w * h * 4].to_vec())
                    .expect("I420 converted RGBA dimensions match");
                let scaled = image::imageops::resize(
                    &src,
                    width,
                    height,
                    image::imageops::FilterType::Triangle,
                );
                rgba[..target_len].copy_from_slice(scaled.as_raw());
            }
        }
    }
}

/// The size a `width` by `height` picture takes to fit inside `bounds`,
/// keeping its shape, never larger than it is, at even sizes.
pub fn fit(width: u32, height: u32, (max_width, max_height): (u32, u32)) -> (u32, u32) {
    let scale = f64::min(
        1.0,
        f64::min(
            f64::from(max_width) / f64::from(width.max(1)),
            f64::from(max_height) / f64::from(height.max(1)),
        ),
    );
    let even = |value: f64| ((value as u32) & !1).max(2);
    (
        even(f64::from(width) * scale),
        even(f64::from(height) * scale),
    )
}

/// How a picture turns to stand upright: quarter turns clockwise, then a
/// flip left to right, as a phone's camera says of each frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Turn {
    /// Quarter turns clockwise, 0 to 3.
    pub turns: u8,
    pub flip: bool,
}

impl Turn {
    /// The upright size of a `width` by `height` picture.
    pub fn upright(self, width: u32, height: u32) -> (u32, u32) {
        if self.turns % 2 == 1 {
            (height, width)
        } else {
            (width, height)
        }
    }
}

/// Turns `width` by `height` RGBA pixels a quarter clockwise (`turns` 1) or
/// three quarters (3) into `upright`, `height` by `width`.
fn turn_quarter(pixels: &[u8], width: u32, height: u32, turns: u8, upright: &mut [u8]) {
    let (width, height) = (width as usize, height as usize);
    let from = pixels.as_chunks::<4>().0;
    let to = &mut upright.as_chunks_mut::<4>().0[..width * height];
    // The upright picture is `height` wide: its row y is the source's
    // column y, read bottom up for a clockwise turn, top down otherwise.
    for (y, row) in to.chunks_exact_mut(height).enumerate() {
        for (x, pixel) in row.iter_mut().enumerate() {
            let (column, line) = if turns == 1 {
                (y, height - 1 - x)
            } else {
                (width - 1 - y, x)
            };
            *pixel = from[line * width + column];
        }
    }
}

/// Memory a frame's RGBA pixels are made in, which the UI shows as it is.
pub trait FrameBuffer: Any + Send {
    fn size(&self) -> (u32, u32);
    /// The pixels as written, `width * 4` bytes a row.
    fn pixels(&self) -> &[u8];
    /// The pixels to write, `width * 4` bytes a row.
    fn pixels_mut(&mut self) -> &mut [u8];
}

/// A frame buffer without a UI: a plain vector.
struct Plain {
    size: (u32, u32),
    pixels: Vec<u8>,
}

impl FrameBuffer for Plain {
    fn size(&self) -> (u32, u32) {
        self.size
    }

    fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    fn pixels_mut(&mut self) -> &mut [u8] {
        &mut self.pixels
    }
}

/// Makes a buffer for a `width` by `height` frame.
pub type MakeFrame = fn(u32, u32) -> Box<dyn FrameBuffer>;

static MAKE_FRAME: OnceLock<MakeFrame> = OnceLock::new();

/// Makes every frame buffer with `make` from now on: the UI's own kind, so
/// it shows them without a copy.
pub fn set_frame_buffers(make: MakeFrame) {
    let _ = MAKE_FRAME.set(make);
}

fn make_frame(width: u32, height: u32) -> Box<dyn FrameBuffer> {
    match MAKE_FRAME.get() {
        Some(make) => make(width, height),
        None => Box::new(Plain {
            size: (width, height),
            pixels: vec![0; width as usize * height as usize * 4],
        }),
    }
}

/// The most buffers a feed keeps: one being written, one waiting for the
/// UI, the one on screen, and the one before it, which the renderer may
/// still hold until it draws the new one.
const BUFFERS: usize = 4;

/// One place on screen a moving picture shows, such as someone's tile in a
/// call: the size the UI shows it at, and its newest frame. Whoever makes
/// the pictures writes frames at that size; the UI takes the newest when it
/// draws. Neither waits on the other for longer than a swap.
#[derive(Clone, Default)]
pub struct Feed(Arc<Shared>);

#[derive(Default)]
struct Shared {
    /// The size shown, in pixels, as width and height in a word; zero while
    /// it isn't on screen.
    shown_at: AtomicU64,
    /// Whether it shows large, as the call's focused tile.
    large: AtomicBool,
    buffers: Mutex<Buffers>,
    /// Told whenever the size shown changes, or whether it's large, for a
    /// sender to match.
    shown: Option<Arc<tokio::sync::Notify>>,
}

#[derive(Default)]
struct Buffers {
    /// Written and not taken yet.
    fresh: Option<Box<dyn FrameBuffer>>,
    /// On screen, and the one before it.
    shown: Option<Box<dyn FrameBuffer>>,
    retired: Option<Box<dyn FrameBuffer>>,
    spare: Vec<Box<dyn FrameBuffer>>,
    /// Buffers made, including the one being written.
    made: usize,
}

impl Buffers {
    fn give_back(&mut self, buffer: Box<dyn FrameBuffer>) {
        self.spare.push(buffer);
    }
}

impl std::fmt::Debug for Feed {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Feed")
            .field("shown_at", &self.shown_at())
            .finish_non_exhaustive()
    }
}

impl PartialEq for Feed {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Feed {}

impl Feed {
    pub fn new() -> Self {
        Self::default()
    }

    /// A feed that tells `shown` whenever the size it shows at changes, or
    /// whether it shows large, so whoever sends its pictures can send them
    /// to match, or stop.
    pub fn watched(shown: Arc<tokio::sync::Notify>) -> Self {
        Self(Arc::new(Shared {
            shown: Some(shown),
            ..Shared::default()
        }))
    }

    /// The UI shows the feed at `width` by `height` pixels, or nowhere.
    pub fn show_at(&self, size: Option<(u32, u32)>) {
        let word = size.map_or(0, |(width, height)| {
            u64::from(width) << 32 | u64::from(height)
        });
        if self.0.shown_at.swap(word, Ordering::Relaxed) != word {
            if size.is_none() {
                self.release();
            }
            if let Some(shown) = &self.0.shown {
                shown.notify_one();
            }
        }
    }

    /// The UI shows the feed large, as the tile in focus, or not.
    pub fn show_large(&self, large: bool) {
        if self.0.large.swap(large, Ordering::Relaxed) != large
            && let Some(shown) = &self.0.shown
        {
            shown.notify_one();
        }
    }

    /// Whether the UI shows the feed large.
    pub fn shown_large(&self) -> bool {
        self.0.large.load(Ordering::Relaxed)
    }

    /// The size the UI shows the feed at, in pixels, while it's on screen.
    pub fn shown_at(&self) -> Option<(u32, u32)> {
        let word = self.0.shown_at.load(Ordering::Relaxed);
        (word != 0).then_some(((word >> 32) as u32, word as u32))
    }

    /// The size a `width` by `height` picture is made at for this feed:
    /// fitted inside where it shows. None while it isn't on screen.
    pub fn size_for(&self, width: u32, height: u32) -> Option<(u32, u32)> {
        self.shown_at().map(|bounds| fit(width, height, bounds))
    }

    /// Makes the next frame, `width` by `height` RGBA pixels, with `fill`.
    pub fn write(&self, width: u32, height: u32, fill: impl FnOnce(&mut [u8])) {
        let reuse = {
            let mut buffers = self.lock();
            // A frame the UI hasn't taken was never on screen, so it's free.
            let reused = buffers.fresh.take().or_else(|| buffers.spare.pop());
            match reused {
                Some(buffer) if buffer.size() == (width, height) => Some(buffer),
                // The size changed: that buffer goes, and a new one comes.
                Some(_) => None,
                None if buffers.made >= BUFFERS => {
                    // Every buffer is on screen or about to be; drop this frame.
                    return;
                }
                None => {
                    buffers.made += 1;
                    None
                }
            }
        };
        let mut buffer = reuse.unwrap_or_else(|| make_frame(width, height));
        fill(buffer.pixels_mut());
        let mut buffers = self.lock();
        // Released while this one was written: it counts again.
        buffers.made = buffers.made.max(1);
        if let Some(older) = buffers.fresh.replace(buffer) {
            buffers.give_back(older);
        }
    }

    /// Writes each picture it's given into this feed, at the size it shows.
    /// Off screen, pictures go nowhere.
    pub fn sink(&self) -> impl FnMut(&I420<'_>) + Send + 'static {
        let mut sink = self.turning_sink(false);
        move |picture| sink(picture, Turn::default())
    }

    /// As [`Self::sink`], mirrored, as people see themselves: a camera
    /// filming its own person shows them as a mirror would.
    pub fn mirrored_sink(&self) -> impl FnMut(&I420<'_>) + Send + 'static {
        let mut sink = self.turning_sink(true);
        move |picture| sink(picture, Turn::default())
    }

    /// Writes crisp 4:4:4 BGRA frames (e.g., native desktop/window captures) directly
    /// into this feed using high-quality box downscaling without passing through 4:2:0
    /// chroma subsampling. Off screen, frames go nowhere.
    pub fn bgra_sink(&self) -> impl FnMut(&[u8], u32, u32, u32) + Send + 'static {
        let feed = self.clone();
        let mut scratch: Vec<u8> = Vec::new();
        move |bgra, stride, src_width, src_height| {
            if src_width == 0
                || src_height == 0
                || stride < src_width.saturating_mul(4)
                || bgra.len() < (stride as usize).saturating_mul(src_height as usize)
            {
                return;
            }
            let Some((width, height)) = feed.size_for(src_width, src_height) else {
                return;
            };
            feed.write(width, height, |rgba| {
                let dst_len = width as usize * height as usize * 4;
                let dst = &mut rgba[..dst_len];
                #[cfg(feature = "voice")]
                {
                    if (width, height) != (src_width, src_height) {
                        scratch.resize(dst_len, 0);
                    }
                    // SAFETY: `bgra` has `src_height * stride` bytes, `scratch` is sized for
                    // `width * height * 4` when scaling, and `dst` is `width * height * 4` bytes.
                    unsafe {
                        hushroom_bgra_to_rgba(
                            bgra.as_ptr(),
                            stride as c_int,
                            src_width as c_int,
                            src_height as c_int,
                            scratch.as_mut_ptr(),
                            dst.as_mut_ptr(),
                            (width * 4) as c_int,
                            width as c_int,
                            height as c_int,
                        );
                    }
                }
                #[cfg(not(feature = "voice"))]
                {
                    let _ = &mut scratch;
                    let src_stride = stride as usize;
                    let sw = src_width as usize;
                    let sh = src_height as usize;
                    let mut rgba_src = vec![0u8; sw * sh * 4];
                    for y in 0..sh {
                        let row = &bgra[y * src_stride..y * src_stride + sw * 4];
                        let out_row = &mut rgba_src[y * sw * 4..(y + 1) * sw * 4];
                        for (src_px, dst_px) in row.chunks_exact(4).zip(out_row.chunks_exact_mut(4)) {
                            dst_px[0] = src_px[2];
                            dst_px[1] = src_px[1];
                            dst_px[2] = src_px[0];
                            dst_px[3] = src_px[3];
                        }
                    }
                    if (width, height) == (src_width, src_height) {
                        dst.copy_from_slice(&rgba_src);
                    } else {
                        let img = image::RgbaImage::from_raw(src_width, src_height, rgba_src)
                            .expect("BGRA converted RGBA dimensions match");
                        let scaled = image::imageops::resize(
                            &img,
                            width,
                            height,
                            image::imageops::FilterType::Triangle,
                        );
                        dst.copy_from_slice(scaled.as_raw());
                    }
                }
            });
        }
    }

    /// As [`Self::sink`], each picture turned upright as it says first, as
    /// a phone's camera sends them, and made at the size the upright
    /// picture fits where it shows. An upright picture costs nothing more;
    /// one turned a quarter is scaled into a buffer of the shown size, kept
    /// while pictures come turned, and turned from there into the frame.
    pub fn turning_sink(&self, mirror: bool) -> impl FnMut(&I420<'_>, Turn) + Send + 'static {
        let feed = self.clone();
        let (mut scratch, mut turned) = (vec![], vec![]);
        move |picture, turn| {
            let quarter = turn.turns % 2 == 1;
            let (upright_width, upright_height) = turn.upright(picture.width, picture.height);
            let Some((width, height)) = feed.size_for(upright_width, upright_height) else {
                return;
            };
            if !quarter {
                // Not needed while upright or upside down.
                turned = vec![];
            }
            feed.write(width, height, |rgba| {
                let rgba = &mut rgba[..width as usize * height as usize * 4];
                if quarter {
                    // Scaled as it came, on its side, then turned.
                    turned.resize(rgba.len(), 0);
                    picture.to_rgba(&mut scratch, &mut turned, height, width);
                    turn_quarter(&turned, height, width, turn.turns, rgba);
                } else {
                    picture.to_rgba(&mut scratch, rgba, width, height);
                    if turn.turns == 2 {
                        rgba.as_chunks_mut::<4>().0.reverse();
                    }
                }
                if mirror != turn.flip {
                    for row in rgba.chunks_exact_mut(width as usize * 4) {
                        row.as_chunks_mut::<4>().0.reverse();
                    }
                }
            });
        }
    }

    /// Calls `show` with the newest frame, if one came since the last call.
    /// The UI shows it until the next frame it takes.
    pub fn take<T>(&self, show: impl FnOnce(&dyn FrameBuffer) -> T) -> Option<T> {
        let mut buffers = self.lock();
        let fresh = buffers.fresh.take()?;
        let shown = show(fresh.as_ref());
        // The one before last can't be on screen any more.
        let retired = buffers.shown.replace(fresh);
        if let Some(gone) = std::mem::replace(&mut buffers.retired, retired) {
            buffers.give_back(gone);
        }
        Some(shown)
    }

    /// Lets go of every buffer, as when the picture leaves the screen. The
    /// UI keeps its own handle on what it shows.
    pub fn release(&self) {
        *self.lock() = Buffers::default();
    }

    /// True if a newly decoded frame is waiting to be taken by the UI.
    pub fn has_fresh(&self) -> bool {
        self.lock().fresh.is_some()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Buffers> {
        self.0
            .buffers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first(buffer: &dyn FrameBuffer) -> u8 {
        (buffer as &dyn Any)
            .downcast_ref::<Plain>()
            .map_or(0, |plain| plain.pixels[0])
    }

    #[test]
    fn the_newest_frame_shows_and_buffers_come_round_again() {
        let feed = Feed::new();
        assert_eq!(feed.size_for(1280, 720), None, "not on screen");
        feed.show_at(Some((320, 240)));
        assert_eq!(feed.size_for(1280, 720), Some((320, 180)));
        assert!(feed.take(first).is_none());
        feed.write(2, 2, |pixels| pixels.fill(1));
        feed.write(2, 2, |pixels| pixels.fill(2));
        assert_eq!(feed.take(first), Some(2), "only the newest");
        assert!(feed.take(first).is_none(), "taken once");
        for value in 3..20 {
            feed.write(2, 2, |pixels| pixels.fill(value));
            assert_eq!(feed.take(first), Some(value));
        }
        assert!(feed.lock().made <= BUFFERS, "{} buffers", feed.lock().made);
        // Off screen, the buffers go.
        feed.show_at(None);
        assert_eq!(feed.lock().made, 0);
        assert!(feed.lock().shown.is_none());
    }

    #[test]
    fn a_watched_feed_says_when_its_size_changes() {
        let shown = Arc::new(tokio::sync::Notify::new());
        let feed = Feed::watched(shown.clone());
        let told = || futures_util::FutureExt::now_or_never(shown.notified()).is_some();
        feed.show_at(None);
        assert!(!told(), "nothing changed");
        feed.show_at(Some((320, 180)));
        assert!(told());
        feed.show_at(Some((320, 180)));
        assert!(!told(), "the same size");
        feed.show_at(None);
        assert!(told(), "scrolled away");
        feed.show_large(true);
        assert!(told(), "in focus");
        feed.show_large(true);
        assert!(!told(), "still in focus");
    }

    #[test]
    fn a_new_size_replaces_the_buffers() {
        let feed = Feed::new();
        feed.write(2, 2, |pixels| pixels.fill(1));
        feed.write(4, 2, |pixels| {
            assert_eq!(pixels.len(), 32);
            pixels.fill(5);
        });
        assert_eq!(feed.take(|buffer| buffer.size()), Some((4, 2)));
    }

    #[test]
    fn converts_and_scales_to_rgba() {
        // A 4 by 2 mid-grey picture, shown at 2 by 2.
        let (y, u, v) = ([126u8; 8], [128u8; 2], [128u8; 2]);
        let picture = I420 {
            width: 4,
            height: 2,
            y: &y,
            u: &u,
            v: &v,
            strides: [4, 2, 2],
        };
        let (mut scratch, mut rgba) = (vec![], vec![0; 16]);
        picture.to_rgba(&mut scratch, &mut rgba, 2, 2);
        assert!(
            rgba.chunks(4)
                .all(|pixel| pixel[0].abs_diff(128) < 4 && pixel[3] == 255),
            "{rgba:?}"
        );
        assert_eq!(fit(1920, 1080, (640, 640)), (640, 360));
    }

    #[test]
    fn turns_pictures_upright() {
        // 3 by 2, pixels numbered across then down:
        //   0 1 2
        //   3 4 5
        let pixels: Vec<u8> = (0..6u8).flat_map(|n| [n, 0, 0, 255]).collect();
        let turned = |turns| {
            let mut upright = vec![0; 24];
            turn_quarter(&pixels, 3, 2, turns, &mut upright);
            upright.chunks(4).map(|pixel| pixel[0]).collect::<Vec<_>>()
        };
        // A quarter clockwise, 2 by 3:  3 0 / 4 1 / 5 2.
        assert_eq!(turned(1), [3, 0, 4, 1, 5, 2]);
        // Three quarters:  2 5 / 1 4 / 0 3.
        assert_eq!(turned(3), [2, 5, 1, 4, 0, 3]);
        assert_eq!(
            Turn {
                turns: 1,
                flip: false
            }
            .upright(1280, 720),
            (720, 1280)
        );
        assert_eq!(
            Turn {
                turns: 2,
                flip: true
            }
            .upright(1280, 720),
            (1280, 720)
        );
    }

    /// A picture sent on its side shows upright, at the size the upright
    /// picture fits the tile, and upside down or flipped as it says.
    #[test]
    fn a_turning_sink_shows_pictures_upright() {
        // 4 by 2, the left half dark and the right light.
        let y = [16, 16, 235, 235, 16, 16, 235, 235];
        let (u, v) = ([128u8; 2], [128u8; 2]);
        let picture = I420 {
            width: 4,
            height: 2,
            y: &y,
            u: &u,
            v: &v,
            strides: [4, 2, 2],
        };
        let shown = |turn: Turn| {
            let feed = Feed::new();
            feed.show_at(Some((40, 40)));
            feed.turning_sink(false)(&picture, turn);
            feed.take(|buffer| {
                let plain = (buffer as &dyn Any).downcast_ref::<Plain>().unwrap();
                let (width, _) = plain.size;
                let light = |x: u32, y: u32| plain.pixels[((y * width + x) * 4) as usize] > 128;
                (plain.size, light(0, 0), light(width - 1, plain.size.1 - 1))
            })
            .unwrap()
        };
        let turns = |turns| Turn { turns, flip: false };
        assert_eq!(shown(turns(0)), ((4, 2), false, true), "as it came");
        // Clockwise, the left goes on top.
        assert_eq!(shown(turns(1)), ((2, 4), false, true), "a quarter");
        assert_eq!(shown(turns(2)), ((4, 2), true, false), "upside down");
        assert_eq!(shown(turns(3)), ((2, 4), true, false), "three quarters");
        assert_eq!(
            shown(Turn {
                turns: 0,
                flip: true
            }),
            ((4, 2), true, false),
            "flipped"
        );
    }

    #[test]
    fn bgra_sink_scales_and_swaps_to_rgba() {
        let feed = Feed::new();
        feed.show_at(Some((4, 4)));
        // 4x2 solid pure-blue-in-memory BGRA = [B=10, G=120, R=230, A=255]
        let mut bgra = Vec::with_capacity(4 * 2 * 4);
        for _ in 0..8 {
            bgra.extend_from_slice(&[10, 120, 230, 255]);
        }
        feed.bgra_sink()(&bgra, 16, 4, 2);
        let rgba = feed
            .take(|buffer| {
                let plain = (buffer as &dyn Any).downcast_ref::<Plain>().unwrap();
                (plain.size, plain.pixels[..4].to_vec())
            })
            .unwrap();
        assert_eq!(rgba.0, (4, 2));
        assert_eq!(rgba.1, vec![230, 120, 10, 255]);

        // Downscale 8x4 -> 4x2 inside bounded feed
        feed.show_at(Some((4, 4)));
        let mut big = Vec::with_capacity(8 * 4 * 4);
        for _ in 0..32 {
            big.extend_from_slice(&[20, 140, 240, 255]);
        }
        feed.bgra_sink()(&big, 32, 8, 4);
        let scaled = feed
            .take(|buffer| {
                let plain = (buffer as &dyn Any).downcast_ref::<Plain>().unwrap();
                (plain.size, plain.pixels[..4].to_vec())
            })
            .unwrap();
        assert_eq!(scaled.0, (4, 2));
        assert_eq!(scaled.1, vec![240, 140, 20, 255]);
    }
}
