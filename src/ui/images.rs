//! Converts decoded RGBA8 [`hushroom_core::chat::Picture`] buffers into GPUI
//! BGRA8 [`gpui::RenderImage`] textures and caches them keyed by address and pointer.
//!
//! Uses interior mutability (`RefCell`) so view render passes can look up or queue
//! images via read-only `store.read(cx).images` without mutating `HushroomStore` mid-frame.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::Path,
    sync::{Arc, Weak},
};

use gpui::RenderImage;
use smallvec::smallvec;
use hushroom_core::chat::Picture;

/// The most decoded pixel data one animation upload may hold. GPUI animates
/// a [`RenderImage`] from frames held together, so a long one keeps every
/// nth frame and stretches their delays: the motion and duration stay
/// recognizable without hundreds of megabytes here and in the sprite atlas.
const MOST_ANIMATION_BYTES: usize = 8 * 1024 * 1024;

fn bgra_frame(
    width: u32,
    height: u32,
    rgba: &[u8],
    delay_ms: u32,
) -> Option<image::Frame> {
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
    Some(image::Frame::from_parts(
        frame_buf,
        0,
        0,
        image::Delay::from_numer_denom_ms(delay_ms.max(1), 1),
    ))
}

/// Converts an RGBA8 [`Picture`] into a GPU-ready BGRA8 [`RenderImage`].
///
/// GPUI's DirectX / Metal / Vulkan atlases upload `image::RgbaImage` bytes as
/// raw B-G-R-A pixels, so swapping the red and blue channels here keeps decoded
/// avatars, attachments, and thumbnails accurate without color inversion.
pub fn picture_to_render_image(picture: &Picture) -> Option<Arc<RenderImage>> {
    let expected = (picture.width as usize)
        .checked_mul(picture.height as usize)?
        .checked_mul(4)?;
    let animation = picture.animation.as_ref().and_then(|animation| {
        let count = animation.delays.len();
        if count <= 1 || expected == 0 || expected > MOST_ANIMATION_BYTES / 2 {
            return None;
        }
        let most_frames = (MOST_ANIMATION_BYTES / expected).min(count).max(2);
        let stride = count.div_ceil(most_frames);
        let delays: Vec<u32> = (0..count)
            .step_by(stride)
            .map(|start| {
                let end = (start + stride).min(count);
                animation.delays[start..end]
                    .iter()
                    .fold(0u32, |sum, delay| sum.saturating_add(*delay))
            })
            .collect();
        (stride <= count).then_some((stride, delays))
    });
    let first_delay = animation
        .as_ref()
        .and_then(|(_, delays)| delays.first().copied())
        .or_else(|| {
            picture
                .animation
                .as_ref()
                .and_then(|animation| animation.delays.first().copied())
        })
        .unwrap_or(100);
    let first = bgra_frame(picture.width, picture.height, &picture.rgba, first_delay)?;
    let mut frames = smallvec![first];
    if let Some((stride, delays)) = animation {
        for (index, rgba) in picture.frames().enumerate().skip(1) {
            if index % stride != 0 {
                continue;
            }
            let Some(delay_ms) = delays.get(index / stride).copied() else {
                break;
            };
            let Some(frame) = bgra_frame(picture.width, picture.height, &rgba, delay_ms) else {
                break;
            };
            frames.push(frame);
        }
    }
    Some(Arc::new(RenderImage::new(frames)))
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
pub(crate) const CACHED_URL_IMAGES: usize = 512;
/// The most direct attachment/expression conversions held at once.
pub(crate) const CACHED_PTR_IMAGES: usize = 256;
/// Approximate decoded byte ceilings for the two conversion caches. Counts
/// alone are not a memory bound once one entry can hold an animation's frames.
pub(crate) const CACHED_URL_IMAGE_BYTES: usize = 64 * 1024 * 1024;
pub(crate) const CACHED_PTR_IMAGE_BYTES: usize = 96 * 1024 * 1024;

fn render_image_bytes(image: &RenderImage) -> usize {
    (0..image.frame_count())
        .map(|index| image.as_bytes(index).map_or(0, <[u8]>::len))
        .sum()
}

/// A URL-keyed cache entry: the source `Arc<Picture>` address so updates
/// invalidate automatically, and the last-used tick so the least recently
/// shown are evicted first.
struct UrlImage {
    ptr: usize,
    tick: u64,
    bytes: usize,
    image: Arc<RenderImage>,
}

/// A direct-picture cache entry. The weak source picture tells a live key
/// from an address the allocator reused after the source was dropped.
struct PtrImage {
    picture: Weak<Picture>,
    tick: u64,
    bytes: usize,
    image: Arc<RenderImage>,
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
    /// Monotonic clock for least-recently-used ordering of `by_url` and `by_ptr`.
    lru_tick: u64,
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
            .map(|(url, entry)| (entry.tick, url.clone()))
            .collect();
        oldest.sort_unstable_by_key(|(tick, _)| *tick);
        for (_, url) in oldest {
            if self.by_url.len() <= 1
                || (self.by_url.len() <= keep_count && self.url_bytes <= keep_bytes)
            {
                break;
            }
            if let Some(entry) = self.by_url.remove(&url) {
                self.url_bytes = self.url_bytes.saturating_sub(entry.bytes);
                self.stale_images.push(entry.image);
            }
        }
    }

    /// Evicts the least recently shown direct pictures down to three quarters
    /// of their count and byte budgets.
    fn evict_stale_ptrs(&mut self) {
        if self.by_ptr.len() <= CACHED_PTR_IMAGES && self.ptr_bytes <= CACHED_PTR_IMAGE_BYTES {
            return;
        }
        let keep_count = CACHED_PTR_IMAGES * 3 / 4;
        let keep_bytes = CACHED_PTR_IMAGE_BYTES * 3 / 4;
        let mut oldest: Vec<(u64, usize)> = self
            .by_ptr
            .iter()
            .map(|(ptr, entry)| (entry.tick, *ptr))
            .collect();
        oldest.sort_unstable_by_key(|(tick, _)| *tick);
        for (_, ptr) in oldest {
            if self.by_ptr.len() <= 1
                || (self.by_ptr.len() <= keep_count && self.ptr_bytes <= keep_bytes)
            {
                break;
            }
            if let Some(entry) = self.by_ptr.remove(&ptr) {
                self.ptr_bytes = self.ptr_bytes.saturating_sub(entry.bytes);
                self.stale_images.push(entry.image);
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
        let mut inner = self.inner.borrow_mut();
        if let Some(pic) = pictures.get(url) {
            let ptr = Arc::as_ptr(pic) as usize;
            let tick = inner.tick();
            if let Some(entry) = inner.by_url.get_mut(url)
                && entry.ptr == ptr
            {
                entry.tick = tick;
                return Some(entry.image.clone());
            }
            if let Some(render) = picture_to_render_image(pic) {
                if let Some(old) = inner.by_url.remove(url) {
                    inner.url_bytes = inner.url_bytes.saturating_sub(old.bytes);
                    inner.stale_images.push(old.image);
                }
                let bytes = render_image_bytes(&render);
                inner.by_url.insert(
                    url.to_owned(),
                    UrlImage {
                        ptr,
                        tick,
                        bytes,
                        image: render.clone(),
                    },
                );
                inner.url_bytes = inner.url_bytes.saturating_add(bytes);
                inner.evict_stale_urls();
                return Some(render);
            }
            return None;
        }
        if inner.requested.insert(url.to_owned()) {
            inner.pending_fetch.push(url.to_owned());
        }
        None
    }

    /// Converts and caches an inline `Arc<Picture>` (such as a decoded attachment preview).
    pub fn get_picture(&self, pic: &Arc<Picture>) -> Option<Arc<RenderImage>> {
        let ptr = Arc::as_ptr(pic) as usize;
        let mut inner = self.inner.borrow_mut();
        let tick = inner.tick();
        let stale_key = match inner.by_ptr.get_mut(&ptr) {
            Some(cached) if cached.picture.upgrade().is_some() => {
                cached.tick = tick;
                return Some(cached.image.clone());
            }
            Some(_) => true,
            None => false,
        };
        if stale_key && let Some(cached) = inner.by_ptr.remove(&ptr) {
            inner.ptr_bytes = inner.ptr_bytes.saturating_sub(cached.bytes);
            inner.stale_images.push(cached.image);
        }
        let render = picture_to_render_image(pic)?;
        let bytes = render_image_bytes(&render);
        inner.by_ptr.insert(
            ptr,
            PtrImage {
                picture: Arc::downgrade(pic),
                tick,
                bytes,
                image: render.clone(),
            },
        );
        inner.ptr_bytes = inner.ptr_bytes.saturating_add(bytes);
        inner.evict_stale_ptrs();
        Some(render)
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

    /// Drains newly requested picture URLs so the store can dispatch `Action::LoadPictures`.
    pub fn take_pending(&self) -> Vec<String> {
        std::mem::take(&mut self.inner.borrow_mut().pending_fetch)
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

    /// Drops retired `RenderImage` handles from the GPUI DirectX/Metal sprite atlas so
    /// replaced video frames never leak GPU or commit memory.
    pub fn drain_dropped_images(&self, window: &mut gpui::Window) {
        let dropped = {
            let mut inner = self.inner.borrow_mut();
            if inner.stale_images.is_empty() {
                return;
            }
            std::mem::take(&mut inner.stale_images)
        };
        for img in dropped {
            let _ = window.drop_image(img);
        }
    }
}
