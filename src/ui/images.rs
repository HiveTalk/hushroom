//! Converts decoded RGBA8 [`hushroom_core::chat::Picture`] buffers into GPUI
//! BGRA8 [`gpui::RenderImage`] textures and caches them keyed by address and pointer.
//!
//! Uses interior mutability (`RefCell`) so view render passes can look up or queue
//! images via read-only `store.read(cx).images` without mutating `HushroomStore` mid-frame.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    future::Future,
    path::Path,
    pin::Pin,
    rc::Rc,
    sync::{Arc, Weak},
    task::{Context, Poll, Waker},
    time::{Duration, Instant},
};

use gpui::RenderImage;
use smallvec::smallvec;
use hushroom_core::chat::Picture;

/// One RGBA8 frame as a single-frame BGRA8 [`RenderImage`].
fn bgra_render_image(width: u32, height: u32, rgba: &[u8]) -> Option<Arc<RenderImage>> {
    let expected = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)?;
    if rgba.len() < expected || width == 0 || height == 0 {
        return None;
    }
    let mut bgra = rgba[..expected].to_vec();
    for px in bgra.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    let frame_buf = image::RgbaImage::from_raw(width, height, bgra)?;
    Some(Arc::new(RenderImage::new(smallvec![image::Frame::new(
        frame_buf
    )])))
}

/// Converts an RGBA8 [`Picture`] into a GPU-ready BGRA8 [`RenderImage`]:
/// the picture, or an animation's first frame. [`ImageCache`] plays an
/// animation from there a frame at a time, so only the frame on screen is
/// ever held converted, here and in the sprite atlas.
///
/// GPUI's DirectX / Metal / Vulkan atlases upload `image::RgbaImage` bytes as
/// raw B-G-R-A pixels, so swapping the red and blue channels here keeps decoded
/// avatars, attachments, and thumbnails accurate without color inversion.
pub fn picture_to_render_image(picture: &Picture) -> Option<Arc<RenderImage>> {
    bgra_render_image(picture.width, picture.height, &picture.rgba)
}

/// A picture's pixels made into a [`RenderImage`] on the thread that
/// decoded it: the viewer's larger copy of a zoomed photo. Its bytes are
/// BGRA, and the window draws them with no copy of its own.
pub struct ShownImage(Arc<RenderImage>);

impl hushroom_core::chat::PixelBuffer for ShownImage {
    fn bytes(&self) -> &[u8] {
        self.0.as_bytes(0).unwrap_or_default()
    }
}

/// Makes a picture decoded only to be shown ([`hushroom_core::chat::set_shown_pixels`])
/// a [`ShownImage`], swapping its channels in place.
pub fn make_shown_pixels(
    width: u32,
    height: u32,
    mut rgba: Vec<u8>,
) -> Box<dyn hushroom_core::chat::PixelBuffer> {
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|pixels| pixels.checked_mul(4));
    if width == 0 || height == 0 || expected != Some(rgba.len()) {
        return Box::new(rgba);
    }
    for px in rgba.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    match image::RgbaImage::from_raw(width, height, rgba) {
        Some(frame) => Box::new(ShownImage(Arc::new(RenderImage::new(smallvec![
            image::Frame::new(frame)
        ])))),
        None => Box::new(Vec::<u8>::new()),
    }
}

/// The image a picture's pixels were made into, when they were made as a
/// [`ShownImage`].
pub fn shown_image(picture: &Picture) -> Option<Arc<RenderImage>> {
    picture
        .rgba
        .buffer::<ShownImage>()
        .map(|shown| shown.0.clone())
}

/// Converts a raw decoded `image::DynamicImage` (e.g. a local staged image file)
/// into a cached thumbnail [`RenderImage`] sized within `max_dim`.
pub fn path_to_thumbnail(path: &Path, max_dim: u32) -> Option<Arc<RenderImage>> {
    let img = image::open(path).ok()?;
    let thumb = if img.width() > max_dim || img.height() > max_dim {
        img.thumbnail(max_dim, max_dim)
    } else {
        img
    };
    let mut rgba = thumb.to_rgba8();
    let (w, h) = (rgba.width(), rgba.height());
    for px in rgba.as_mut().chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    let bgra = image::RgbaImage::from_raw(w, h, rgba.into_raw())?;
    Some(Arc::new(RenderImage::new(smallvec![image::Frame::new(bgra)])))
}

/// The most URL-keyed images held converted at once. Entries still on screen
/// are asked for every frame, so they stay recent; past this many, the least
/// recently shown go to `stale_images` for GPU atlas eviction. Sized with the
/// backing store's own horizon (hushroom-core's `KEPT_PICTURES` of 400) plus room
/// for the hundreds of small pictures the emoji picker shows.
pub(crate) const CACHED_URL_IMAGES: usize = 128;
/// The most direct attachment/expression conversions held at once.
pub(crate) const CACHED_PTR_IMAGES: usize = 64;
/// Approximate byte ceilings for the two conversion caches. Each image is
/// counted twice: once here, and once in the GPU sprite atlas it's drawn
/// from, which on Apple silicon is the same memory.
pub(crate) const CACHED_URL_IMAGE_BYTES: usize = 16 * 1024 * 1024;
pub(crate) const CACHED_PTR_IMAGE_BYTES: usize = 64 * 1024 * 1024;
/// An animation not shown for this long lets go of its decoder and its
/// file, and starts again from its first frame when it shows again.
const IDLE_ANIMATION: Duration = Duration::from_secs(1);

/// What `image` takes in memory, here and in the sprite atlas.
fn render_image_bytes(image: &RenderImage) -> usize {
    (0..image.frame_count())
        .map(|index| image.as_bytes(index).map_or(0, <[u8]>::len))
        .sum::<usize>()
        .saturating_mul(2)
}

/// How long a frame shows. Delays come normalized from hushroom-core; this
/// only keeps a zero from asking for a redraw every frame.
fn frame_delay(ms: u32) -> Duration {
    Duration::from_millis(u64::from(ms.max(20)))
}

#[derive(Default)]
struct ClockState {
    due: Option<Instant>,
    waker: Option<Waker>,
}

/// When the next frame of an animation on screen is due: the window's
/// redraw task waits on it, and showing an animation sets it. Nothing is
/// redrawn for an animation that isn't on screen, and nothing at all while
/// none is.
#[derive(Clone, Default)]
pub struct AnimationClock(Rc<RefCell<ClockState>>);

impl AnimationClock {
    fn due_at(&self, at: Instant) {
        let waker = {
            let mut state = self.0.borrow_mut();
            state.due = Some(state.due.map_or(at, |due| due.min(at)));
            state.waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    /// Waits until an animation on screen has a frame due, and says when.
    pub fn next_due(&self) -> NextDue {
        NextDue(self.clone())
    }
}

/// [`AnimationClock::next_due`].
pub struct NextDue(AnimationClock);

impl Future for NextDue {
    type Output = Instant;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Instant> {
        let mut state = self.0.0.borrow_mut();
        match state.due.take() {
            Some(due) => Poll::Ready(due),
            None => {
                state.waker = Some(cx.waker().clone());
                Poll::Pending
            }
        }
    }
}

/// An animation playing a frame at a time: its next frame is decoded from
/// its file when it's due, and the one before it retired.
struct Player {
    /// The frames after the one shown, decoded as they're taken; none
    /// while the animation is off screen or done.
    frames: Option<Box<dyn Iterator<Item = Vec<u8>>>>,
    /// The frame shown.
    index: usize,
    /// How many times it played through.
    plays: u32,
    /// When the next frame is due.
    due: Instant,
    /// When it last showed.
    shown: Instant,
    /// It played as many times as its file says, and holds its last frame.
    done: bool,
}

/// A converted picture: the frame on screen, and an animation's place.
struct Shown {
    tick: u64,
    bytes: usize,
    image: Arc<RenderImage>,
    player: Option<Player>,
}

impl Shown {
    fn new(picture: &Picture, tick: u64, now: Instant) -> Option<Self> {
        let image = picture_to_render_image(picture)?;
        let player = picture
            .animation
            .as_ref()
            .filter(|animation| animation.delays.len() > 1)
            .map(|animation| Player {
                frames: None,
                index: 0,
                plays: 0,
                due: now + frame_delay(animation.delays[0]),
                shown: now,
                done: false,
            });
        Some(Self {
            tick,
            bytes: render_image_bytes(&image),
            image,
            player,
        })
    }

    /// Shows an animation's next frame when it's due, retiring the one
    /// before, and tells `clock` when the one after is due.
    fn play(
        &mut self,
        picture: &Picture,
        now: Instant,
        animate: bool,
        stale: &mut Vec<Arc<RenderImage>>,
        clock: &AnimationClock,
    ) {
        let Self { image, player, .. } = self;
        let (Some(player), Some(animation)) = (player.as_mut(), picture.animation.as_ref()) else {
            return;
        };
        player.shown = now;
        if player.done || !animate {
            return;
        }
        if now >= player.due {
            let frames = player.frames.get_or_insert_with(|| {
                // Off screen it let go of its decoder; it starts over.
                player.index = 0;
                Box::new(picture.frames().skip(1))
            });
            let next = match frames.next() {
                Some(rgba) => {
                    player.index += 1;
                    Some(rgba)
                }
                None => {
                    player.plays += 1;
                    if animation.plays != 0 && player.plays >= animation.plays {
                        player.done = true;
                        player.frames = None;
                        return;
                    }
                    player.frames = Some(Box::new(picture.frames().skip(1)));
                    player.index = 0;
                    None
                }
            };
            let rgba = next.as_deref().unwrap_or(&picture.rgba[..]);
            let Some(frame) = bgra_render_image(picture.width, picture.height, rgba) else {
                player.done = true;
                player.frames = None;
                return;
            };
            stale.push(std::mem::replace(image, frame));
            let delay = frame_delay(animation.delays.get(player.index).copied().unwrap_or(100));
            // Keep the animation's own pace, unless it fell a whole frame behind.
            player.due = if now.saturating_duration_since(player.due) < delay {
                player.due + delay
            } else {
                now + delay
            };
        }
        clock.due_at(player.due);
    }
}

/// A URL-keyed cache entry: the source `Arc<Picture>` address so updates
/// invalidate automatically.
struct UrlImage {
    ptr: usize,
    shown: Shown,
}

/// A direct-picture cache entry. The weak source picture tells a live key
/// from an address the allocator reused after the source was dropped.
struct PtrImage {
    picture: Weak<Picture>,
    shown: Shown,
}

#[derive(Default)]
struct ImageCacheInner {
    /// Cached by URL / cache-key, evicting the least recently shown past [`CACHED_URL_IMAGES`].
    by_url: HashMap<String, UrlImage>,
    url_bytes: usize,
    /// Cached direct-picture uploads (message attachments with decoded `Picture` without a separate URL).
    by_ptr: HashMap<usize, PtrImage>,
    ptr_bytes: usize,
    /// Cached local staged thumbnails by path string.
    staged_thumbs: HashMap<String, Option<Arc<RenderImage>>>,
    /// Latest live video/camera frame per feed key.
    feed_frames: HashMap<String, Arc<RenderImage>>,
    /// Latest playback timestamp in milliseconds per video feed key.
    feed_frame_times: HashMap<String, u64>,
    /// Retired `RenderImage` handles waiting for `window.drop_image(...)` to free GPU atlas memory.
    stale_images: Vec<Arc<RenderImage>>,
    /// Pending URLs queued during UI render to fetch asynchronously on the next store tick.
    requested: HashSet<String>,
    pending_fetch: Vec<String>,
    /// Custom emoji and GIF shortcodes shown without a picture yet, asked
    /// for once each on the next store tick: none is fetched before it shows.
    expressions_requested: HashSet<String>,
    pending_expressions: Vec<String>,
    /// Monotonic clock for least-recently-used ordering of `by_url` and `by_ptr`.
    lru_tick: u64,
    /// `lru_tick` when the frame being drawn began: what was shown since is
    /// on screen, and never evicted, which would only convert it again.
    frame_tick: u64,
    /// `frame_tick` from the previous frame, so rows lower in the viewport
    /// that have not yet run `get_picture` in the current frame keep their
    /// conversion when an insertion higher up triggers eviction.
    prev_frame_tick: u64,
    /// Animations advance: the window is active and motion isn't reduced.
    animate: bool,
    clock: AnimationClock,
}

impl ImageCacheInner {
    /// The next least-recently-used tick.
    fn tick(&mut self) -> u64 {
        self.lru_tick += 1;
        self.lru_tick
    }

    /// Evicts the least recently shown URL images down to three quarters of
    /// their count and byte budgets, retiring them for GPU atlas eviction.
    /// Runs only past capacity, so its scan is amortized across many inserts.
    fn evict_stale_urls(&mut self) {
        if self.by_url.len() <= CACHED_URL_IMAGES && self.url_bytes <= CACHED_URL_IMAGE_BYTES {
            return;
        }
        let keep_count = CACHED_URL_IMAGES * 3 / 4;
        let keep_bytes = CACHED_URL_IMAGE_BYTES * 3 / 4;
        let mut oldest: Vec<(u64, String)> = self
            .by_url
            .iter()
            .map(|(url, entry)| (entry.shown.tick, url.clone()))
            .collect();
        oldest.sort_unstable_by_key(|(tick, _)| *tick);
        for (tick, url) in oldest {
            if tick > self.prev_frame_tick
                || self.by_url.len() <= 1
                || (self.by_url.len() <= keep_count && self.url_bytes <= keep_bytes)
            {
                break;
            }
            if let Some(entry) = self.by_url.remove(&url) {
                self.url_bytes = self.url_bytes.saturating_sub(entry.shown.bytes);
                self.stale_images.push(entry.shown.image);
            }
        }
    }

    /// Evicts the least recently shown direct pictures down to three quarters
    /// of their count and byte budgets, sweeping dropped source `Arc<Picture>`
    /// entries first.
    fn evict_stale_ptrs(&mut self) {
        if self.by_ptr.len() <= CACHED_PTR_IMAGES && self.ptr_bytes <= CACHED_PTR_IMAGE_BYTES {
            return;
        }
        let dead: Vec<usize> = self
            .by_ptr
            .iter()
            .filter_map(|(ptr, entry)| entry.picture.upgrade().is_none().then_some(*ptr))
            .collect();
        for ptr in dead {
            if let Some(entry) = self.by_ptr.remove(&ptr) {
                self.ptr_bytes = self.ptr_bytes.saturating_sub(entry.shown.bytes);
                self.stale_images.push(entry.shown.image);
            }
        }
        if self.by_ptr.len() <= CACHED_PTR_IMAGES && self.ptr_bytes <= CACHED_PTR_IMAGE_BYTES {
            return;
        }
        let keep_count = CACHED_PTR_IMAGES * 3 / 4;
        let keep_bytes = CACHED_PTR_IMAGE_BYTES * 3 / 4;
        let mut oldest: Vec<(u64, usize)> = self
            .by_ptr
            .iter()
            .map(|(ptr, entry)| (entry.shown.tick, *ptr))
            .collect();
        oldest.sort_unstable_by_key(|(tick, _)| *tick);
        for (tick, ptr) in oldest {
            if tick > self.prev_frame_tick
                || self.by_ptr.len() <= 1
                || (self.by_ptr.len() <= keep_count && self.ptr_bytes <= keep_bytes)
            {
                break;
            }
            if let Some(entry) = self.by_ptr.remove(&ptr) {
                self.ptr_bytes = self.ptr_bytes.saturating_sub(entry.shown.bytes);
                self.stale_images.push(entry.shown.image);
            }
        }
    }
}

/// Caches converted [`RenderImage`] handles and tracks uncached URLs to request
/// from the backend outside render passes.
#[derive(Default)]
pub struct ImageCache {
    inner: RefCell<ImageCacheInner>,
}

impl ImageCache {
    /// Looks up a URL in `pictures`, converting RGBA->BGRA once per `Arc<Picture>` revision.
    /// If not yet present in `pictures`, queues the URL for async download.
    pub fn get_or_queue(
        &self,
        url: &str,
        pictures: &HashMap<String, Arc<Picture>>,
    ) -> Option<Arc<RenderImage>> {
        if url.is_empty() {
            return None;
        }
        let now = Instant::now();
        let mut guard = self.inner.borrow_mut();
        let inner = &mut *guard;
        if let Some(pic) = pictures.get(url) {
            let ptr = Arc::as_ptr(pic) as usize;
            let tick = inner.tick();
            if let Some(entry) = inner.by_url.get_mut(url)
                && entry.ptr == ptr
            {
                entry.shown.tick = tick;
                entry
                    .shown
                    .play(pic, now, inner.animate, &mut inner.stale_images, &inner.clock);
                return Some(entry.shown.image.clone());
            }
            let mut shown = Shown::new(pic, tick, now)?;
            if let Some(old) = inner.by_url.remove(url) {
                inner.url_bytes = inner.url_bytes.saturating_sub(old.shown.bytes);
                inner.stale_images.push(old.shown.image);
            }
            shown.play(pic, now, inner.animate, &mut inner.stale_images, &inner.clock);
            let render = shown.image.clone();
            inner.url_bytes = inner.url_bytes.saturating_add(shown.bytes);
            inner.by_url.insert(url.to_owned(), UrlImage { ptr, shown });
            inner.evict_stale_urls();
            return Some(render);
        }
        if inner.requested.insert(url.to_owned()) {
            inner.pending_fetch.push(url.to_owned());
        }
        None
    }

    /// Hands `image`, drawn from outside the cache, to the next frame to
    /// take out of the GPU atlas.
    pub fn retire(&self, image: Arc<RenderImage>) {
        self.inner.borrow_mut().stale_images.push(image);
    }

    /// Converts and caches an inline `Arc<Picture>` (such as a decoded attachment preview).
    pub fn get_picture(&self, pic: &Arc<Picture>) -> Option<Arc<RenderImage>> {
        let ptr = Arc::as_ptr(pic) as usize;
        let now = Instant::now();
        let mut guard = self.inner.borrow_mut();
        let inner = &mut *guard;
        let tick = inner.tick();
        let stale_key = match inner.by_ptr.get_mut(&ptr) {
            Some(cached) if cached.picture.upgrade().is_some() => {
                cached.shown.tick = tick;
                cached
                    .shown
                    .play(pic, now, inner.animate, &mut inner.stale_images, &inner.clock);
                return Some(cached.shown.image.clone());
            }
            Some(_) => true,
            None => false,
        };
        if stale_key && let Some(cached) = inner.by_ptr.remove(&ptr) {
            inner.ptr_bytes = inner.ptr_bytes.saturating_sub(cached.shown.bytes);
            inner.stale_images.push(cached.shown.image);
        }
        let mut shown = Shown::new(pic, tick, now)?;
        shown.play(pic, now, inner.animate, &mut inner.stale_images, &inner.clock);
        let render = shown.image.clone();
        inner.ptr_bytes = inner.ptr_bytes.saturating_add(shown.bytes);
        inner.by_ptr.insert(
            ptr,
            PtrImage {
                picture: Arc::downgrade(pic),
                shown,
            },
        );
        inner.evict_stale_ptrs();
        Some(render)
    }

    /// The clock the window's redraw task waits on for animation frames.
    pub fn clock(&self) -> AnimationClock {
        self.inner.borrow().clock.clone()
    }

    /// Starts a frame: what's shown from here on is on screen and kept, and
    /// animations advance only when `animate`. An animation that wasn't
    /// shown for a while lets go of its decoder and file.
    pub(crate) fn mark_frame(&self, animate: bool) {
        let now = Instant::now();
        let mut guard = self.inner.borrow_mut();
        let inner = &mut *guard;
        inner.animate = animate;
        inner.prev_frame_tick = inner.frame_tick;
        inner.frame_tick = inner.lru_tick;
        let shown = inner
            .by_url
            .values_mut()
            .map(|entry| &mut entry.shown)
            .chain(inner.by_ptr.values_mut().map(|entry| &mut entry.shown));
        for shown in shown {
            if let Some(player) = &mut shown.player
                && player.frames.is_some()
                && now.saturating_duration_since(player.shown) > IDLE_ANIMATION
            {
                player.frames = None;
            }
        }
    }

    /// Returns a cached local image thumbnail for a staged file, decoding on demand.
    pub fn staged_thumbnail(&self, path: &Path) -> Option<Arc<RenderImage>> {
        let key = path.to_string_lossy().into_owned();
        let mut inner = self.inner.borrow_mut();
        if let Some(cached) = inner.staged_thumbs.get(&key) {
            return cached.clone();
        }
        let thumb = path_to_thumbnail(path, 240);
        inner.staged_thumbs.insert(key, thumb.clone());
        thumb
    }

    /// Forgets which pictures were asked for, so those that show are asked
    /// for again, as when avatars are turned back on.
    pub fn forget_requested_pictures(&self) {
        self.inner.borrow_mut().requested.clear();
    }

    /// Drains newly requested picture URLs so the store can dispatch `Action::LoadPictures`.
    pub fn take_pending(&self) -> Vec<String> {
        std::mem::take(&mut self.inner.borrow_mut().pending_fetch)
    }

    /// Notes a custom emoji or GIF shown without its picture, to ask for it.
    pub fn want_expression(&self, shortcode: &str) {
        let mut inner = self.inner.borrow_mut();
        if inner.expressions_requested.insert(shortcode.to_owned()) {
            inner.pending_expressions.push(shortcode.to_owned());
        }
    }

    /// Drains the shortcodes to dispatch `Action::LoadExpressions` for.
    pub fn take_pending_expressions(&self) -> Vec<String> {
        std::mem::take(&mut self.inner.borrow_mut().pending_expressions)
    }

    /// Announces the display size `(width, height)` to a live camera/video [`hushroom_core::picture::Feed`],
    /// takes any newly decoded frame (converting RGBA8 to BGRA8 [`RenderImage`]), and returns the
    /// latest frame for `feed_key`.
    pub fn get_feed_frame(
        &self,
        feed_key: &str,
        feed: &hushroom_core::picture::Feed,
        width: u32,
        height: u32,
    ) -> Option<Arc<RenderImage>> {
        feed.show_at(Some((width, height)));
        let fresh = feed.take(|buf| {
            let (w, h) = buf.size();
            let expected = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
            let src = buf.pixels();
            if src.len() < expected || w == 0 || h == 0 {
                return None;
            }
            let mut bgra = src[..expected].to_vec();
            for px in bgra.chunks_exact_mut(4) {
                px.swap(0, 2);
            }
            let frame_buf = image::RgbaImage::from_raw(w, h, bgra)?;
            Some(Arc::new(RenderImage::new(smallvec![image::Frame::new(
                frame_buf
            )])))
        });
        let mut inner = self.inner.borrow_mut();
        if let Some(Some(img)) = fresh {
            if let Some(prev) = inner.feed_frames.insert(feed_key.to_owned(), img.clone()) {
                inner.stale_images.push(prev);
            }
            return Some(img);
        }
        inner.feed_frames.get(feed_key).cloned()
    }

    /// Takes the newest frame of a playing video file ([`hushroom_core::frames::Frames`]),
    /// caching it under `feed_key` like a live feed frame and returning both the
    /// image and its playback position in milliseconds. Returns the cached frame
    /// and timestamp when none arrived since the last call.
    pub fn get_video_file_frame_timed(
        &self,
        feed_key: &str,
        frames: &hushroom_core::frames::Frames,
    ) -> (Option<Arc<RenderImage>>, u64) {
        let fresh = frames.take_timed(|w, h, src| {
            let expected = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
            if src.len() < expected || w == 0 || h == 0 {
                return None;
            }
            let mut bgra = src[..expected].to_vec();
            for px in bgra.chunks_exact_mut(4) {
                px.swap(0, 2);
            }
            let frame_buf = image::RgbaImage::from_raw(w, h, bgra)?;
            Some(Arc::new(RenderImage::new(smallvec![image::Frame::new(
                frame_buf
            )])))
        });
        let mut inner = self.inner.borrow_mut();
        if let Some((Some(img), time_ms)) = fresh {
            if let Some(prev) = inner.feed_frames.insert(feed_key.to_owned(), img.clone()) {
                inner.stale_images.push(prev);
            }
            inner.feed_frame_times.insert(feed_key.to_owned(), time_ms);
            return (Some(img), time_ms);
        }
        let img = inner.feed_frames.get(feed_key).cloned();
        let time_ms = inner.feed_frame_times.get(feed_key).copied().unwrap_or(0);
        (img, time_ms)
    }

    /// Updates the displayed playback timestamp for `feed_key` (e.g. immediately
    /// on user scrub before the seeked frame finishes decoding).
    pub fn set_feed_frame_time(&self, feed_key: &str, time_ms: u64) {
        self.inner
            .borrow_mut()
            .feed_frame_times
            .insert(feed_key.to_owned(), time_ms);
    }

    /// Retires the cached live frame for `feed_key` so its GPU atlas slot is released.
    pub fn release_feed_frame(&self, feed_key: &str) {
        let mut inner = self.inner.borrow_mut();
        if let Some(prev) = inner.feed_frames.remove(feed_key) {
            inner.stale_images.push(prev);
        }
        inner.feed_frame_times.remove(feed_key);
    }

    /// Lets go of everything converted for the account that just signed
    /// out or was parked, parking the images for the next frame to drop
    /// from the GPU atlas. The animation clock stays: the window's redraw
    /// task waits on the one it was given when the view was made.
    pub fn clear_account(&self) {
        let mut inner = self.inner.borrow_mut();
        let old = std::mem::take(&mut *inner);
        inner.stale_images = old.stale_images;
        inner
            .stale_images
            .extend(old.by_url.into_values().map(|img| img.shown.image));
        inner
            .stale_images
            .extend(old.by_ptr.into_values().map(|img| img.shown.image));
        inner
            .stale_images
            .extend(old.staged_thumbs.into_values().flatten());
        inner.stale_images.extend(old.feed_frames.into_values());
        inner.clock = old.clock;
    }

    /// Retires all cached live video/camera/screen-share frames when leaving a call.
    pub fn release_all_feed_frames(&self) {
        let mut inner = self.inner.borrow_mut();
        let drained: Vec<_> = inner.feed_frames.drain().map(|(_, v)| v).collect();
        inner.stale_images.extend(drained);
        inner.feed_frame_times.clear();
    }

    /// Returns how many retired `RenderImage` handles are queued for GPU atlas eviction.
    #[cfg(test)]
    pub fn pending_drop_count(&self) -> usize {
        self.inner.borrow().stale_images.len()
    }

    /// Starts drawing a frame ([`Self::mark_frame`]) and drops the
    /// `RenderImage` handles retired since the last from the GPUI
    /// DirectX/Metal sprite atlas, so replaced frames never leak GPU or
    /// commit memory.
    pub fn begin_frame(&self, window: &mut gpui::Window, animate: bool) {
        self.mark_frame(animate);
        let dropped = std::mem::take(&mut self.inner.borrow_mut().stale_images);
        for img in dropped {
            let _ = window.drop_image(img);
        }
    }
}
