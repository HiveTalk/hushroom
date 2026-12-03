//! Converts decoded RGBA8 [`umbra_core::chat::Picture`] buffers into GPUI
//! BGRA8 [`gpui::RenderImage`] textures and caches them keyed by address and pointer.
//!
//! Uses interior mutability (`RefCell`) so view render passes can look up or queue
//! images via read-only `store.read(cx).images` without mutating `UmbraStore` mid-frame.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::Path,
    sync::Arc,
};

use gpui::RenderImage;
use smallvec::smallvec;
use umbra_core::chat::Picture;

/// Converts an RGBA8 [`Picture`] into a GPU-ready BGRA8 [`RenderImage`].
///
/// GPUI's DirectX / Metal / Vulkan atlases upload `image::RgbaImage` bytes as
/// raw B-G-R-A pixels, so swapping the red and blue channels here keeps decoded
/// avatars, attachments, and thumbnails accurate without color inversion.
pub fn picture_to_render_image(picture: &Picture) -> Option<Arc<RenderImage>> {
    let expected = (picture.width as usize)
        .checked_mul(picture.height as usize)?
        .checked_mul(4)?;
    if picture.rgba.len() < expected || picture.width == 0 || picture.height == 0 {
        return None;
    }
    let mut bgra = picture.rgba[..expected].to_vec();
    for px in bgra.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    let frame_buf = image::RgbaImage::from_raw(picture.width, picture.height, bgra)?;
    Some(Arc::new(RenderImage::new(smallvec![image::Frame::new(
        frame_buf
    )])))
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

#[derive(Default)]
struct ImageCacheInner {
    /// Cached by URL / cache-key along with source `Arc<Picture>` address so updates invalidate automatically.
    by_url: HashMap<String, (usize, Arc<RenderImage>)>,
    /// Cached direct-picture uploads (message attachments with decoded `Picture` without a separate URL).
    by_ptr: HashMap<usize, Arc<RenderImage>>,
    /// Cached local staged thumbnails by path string.
    staged_thumbs: HashMap<String, Option<Arc<RenderImage>>>,
    /// Latest live video/camera frame per feed key.
    feed_frames: HashMap<String, Arc<RenderImage>>,
    /// Retired `RenderImage` handles waiting for `window.drop_image(...)` to free GPU atlas memory.
    stale_images: Vec<Arc<RenderImage>>,
    /// Pending URLs queued during UI render to fetch asynchronously on the next store tick.
    requested: HashSet<String>,
    pending_fetch: Vec<String>,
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
            if let Some((cached_ptr, img)) = inner.by_url.get(url)
                && *cached_ptr == ptr
            {
                return Some(img.clone());
            }
            if let Some(render) = picture_to_render_image(pic) {
                if let Some((_, old_img)) = inner.by_url.insert(url.to_owned(), (ptr, render.clone())) {
                    inner.stale_images.push(old_img);
                }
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
        if let Some(cached) = inner.by_ptr.get(&ptr) {
            return Some(cached.clone());
        }
        let render = picture_to_render_image(pic)?;
        if inner.by_ptr.len() > 256 {
            let drained: Vec<_> = inner.by_ptr.drain().map(|(_, v)| v).collect();
            inner.stale_images.extend(drained);
        }
        inner.by_ptr.insert(ptr, render.clone());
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

    /// Announces the display size `(width, height)` to a live camera/video [`umbra_core::picture::Feed`],
    /// takes any newly decoded frame (converting RGBA8 to BGRA8 [`RenderImage`]), and returns the
    /// latest frame for `feed_key`.
    pub fn get_feed_frame(
        &self,
        feed_key: &str,
        feed: &umbra_core::picture::Feed,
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

    /// Takes the newest frame of a playing video file ([`umbra_core::frames::Frames`]),
    /// caching it under `feed_key` like a live feed frame. Returns the cached frame
    /// when none arrived since the last call.
    pub fn get_video_file_frame(
        &self,
        feed_key: &str,
        frames: &umbra_core::frames::Frames,
    ) -> Option<Arc<RenderImage>> {
        let fresh = frames.take(|w, h, src| {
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
        if let Some(Some(img)) = fresh {
            if let Some(prev) = inner.feed_frames.insert(feed_key.to_owned(), img.clone()) {
                inner.stale_images.push(prev);
            }
            return Some(img);
        }
        inner.feed_frames.get(feed_key).cloned()
    }

    /// Retires the cached live frame for `feed_key` so its GPU atlas slot is released.
    pub fn release_feed_frame(&self, feed_key: &str) {
        let mut inner = self.inner.borrow_mut();
        if let Some(prev) = inner.feed_frames.remove(feed_key) {
            inner.stale_images.push(prev);
        }
    }

    /// Retires all cached live video/camera/screen-share frames when leaving a call.
    pub fn release_all_feed_frames(&self) {
        let mut inner = self.inner.borrow_mut();
        let drained: Vec<_> = inner.feed_frames.drain().map(|(_, v)| v).collect();
        inner.stale_images.extend(drained);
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
