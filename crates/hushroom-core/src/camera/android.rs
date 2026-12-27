//! Camera2 capture bridged over JNI: the Android shell's `HushroomCamera`
//! streams `YUV_420_888` planes into [`deliver_frame`], which packs them as
//! I420 for the call sink. Each plane's own row stride and pixel stride
//! describe where its samples are, so planar, NV12 and NV21 layouts all
//! convert the same way.

use std::{
    collections::BTreeMap,
    sync::{
        Arc, Condvar, Mutex, OnceLock, Weak,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::{bail, Result};

use super::{Device, Size, Sink};
use crate::picture::I420;

/// What the Android shell does for the camera, installed once by
/// `hushroom-android`: list devices, and start/stop a capture session.
pub struct Driver {
    /// The cameras, as `Device`s with the Camera2 id as `id`.
    pub list: Box<dyn Fn() -> Vec<Device> + Send + Sync>,
    /// Starts streaming frames for `session` at `size`; frames and errors
    /// arrive through [`deliver_frame`] and [`deliver_error`].
    pub start: Box<dyn Fn(&str, Size, u64) -> Result<(), String> + Send + Sync>,
    /// Stops the session `session`.
    pub stop: Box<dyn Fn(u64) + Send + Sync>,
}

static DRIVER: OnceLock<Driver> = OnceLock::new();
static NEXT_SESSION: AtomicU64 = AtomicU64::new(1);
static SESSIONS: Mutex<BTreeMap<u64, Weak<SessionInner>>> = Mutex::new(BTreeMap::new());

/// How long [`Session::open`] waits for the camera's first frame or an
/// error, covering a slow open and the permission dialog.
const OPEN_TIMEOUT: Duration = Duration::from_secs(30);

struct Inner {
    sink: Sink,
    scratch: Scratch,
    ready: bool,
    error: Option<String>,
}

/// Tight I420 buffers a strided or interleaved frame is packed into.
#[derive(Default)]
struct Scratch {
    y: Vec<u8>,
    u: Vec<u8>,
    v: Vec<u8>,
}

struct SessionInner {
    shared: Mutex<Inner>,
    ready: Condvar,
}

/// Installs the shell's camera driver. Fails if one is already installed.
pub fn install_driver(driver: Driver) -> Result<(), Driver> {
    DRIVER.set(driver)
}

/// The cameras the driver reports, empty before it is installed.
pub fn list() -> Vec<Device> {
    DRIVER.get().map(|driver| (driver.list)()).unwrap_or_default()
}

fn sessions() -> std::sync::MutexGuard<'static, BTreeMap<u64, Weak<SessionInner>>> {
    SESSIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn session_inner(session: u64) -> Option<Arc<SessionInner>> {
    sessions().get(&session).and_then(Weak::upgrade)
}

/// A camera streaming until dropped: dropping stops the shell's session.
pub struct Session {
    id: u64,
    // Keeps the registry's weak reference alive while the session lives.
    _inner: Arc<SessionInner>,
}

impl Session {
    /// Starts the camera `id` (the Camera2 id; the first when unknown),
    /// resolving with the first picture delivered to `sink` or an error.
    pub fn open(id: &str, size: Size, sink: Sink) -> Result<Self> {
        let Some(driver) = DRIVER.get() else {
            bail!("Cameras are unavailable in this build.");
        };
        let id_session = NEXT_SESSION.fetch_add(1, Ordering::Relaxed);
        let inner = Arc::new(SessionInner {
            shared: Mutex::new(Inner {
                sink,
                scratch: Scratch::default(),
                ready: false,
                error: None,
            }),
            ready: Condvar::new(),
        });
        sessions().insert(id_session, Arc::downgrade(&inner));
        if let Err(error) = (driver.start)(id, size, id_session) {
            sessions().remove(&id_session);
            bail!("Could not start your camera. {error}");
        }
        let mut guard = inner
            .shared
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let deadline = Instant::now() + OPEN_TIMEOUT;
        loop {
            if guard.ready {
                drop(guard);
                return Ok(Self {
                    id: id_session,
                    _inner: inner,
                });
            }
            if let Some(error) = &guard.error {
                sessions().remove(&id_session);
                (driver.stop)(id_session);
                bail!("Could not start your camera. {error}");
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                sessions().remove(&id_session);
                (driver.stop)(id_session);
                bail!("Your camera took too long to start.");
            }
            let (next, _) = inner
                .ready
                .wait_timeout(guard, remaining)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard = next;
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        sessions().remove(&self.id);
        if let Some(driver) = DRIVER.get() {
            (driver.stop)(self.id);
        }
    }
}

/// One camera frame from the shell, its planes valid only for this call.
///
/// # Safety
/// Each plane pointer addresses at least `rows * row_stride` readable bytes,
/// where rows is `height` for `y` and `(height + 1) / 2` for `u` and `v`.
#[allow(clippy::too_many_arguments)]
pub unsafe fn deliver_frame(
    session: u64,
    y: *const u8,
    y_row_stride: i32,
    y_pix_stride: i32,
    u: *const u8,
    u_row_stride: i32,
    u_pix_stride: i32,
    v: *const u8,
    v_row_stride: i32,
    v_pix_stride: i32,
    width: i32,
    height: i32,
) {
    let Some(session) = session_inner(session) else {
        return;
    };
    if width <= 0 || height <= 0 || y.is_null() || u.is_null() || v.is_null() {
        return;
    }
    let (width, height) = (width as u32, height as u32);
    let (cw, ch) = ((width + 1) / 2, (height + 1) / 2);
    let mut guard = session
        .shared
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if guard.error.is_some() {
        return;
    }
    // SAFETY: the caller guarantees each plane's rows at its stride for the
    // call's duration; the slices below never outlive it.
    let (y_rs, u_rs, v_rs) = (
        y_row_stride.max(0) as usize,
        u_row_stride.max(0) as usize,
        v_row_stride.max(0) as usize,
    );
    let (y_ps, u_ps, v_ps) = (
        y_pix_stride.max(1) as usize,
        u_pix_stride.max(1) as usize,
        v_pix_stride.max(1) as usize,
    );
    if y_rs == 0 || u_rs == 0 || v_rs == 0 {
        return;
    }
    // One deref so `scratch` and `sink` borrow as disjoint fields below.
    let state = &mut *guard;
    let tight = y_rs == width as usize
        && u_rs == cw as usize
        && v_rs == cw as usize
        && y_ps == 1
        && u_ps == 1
        && v_ps == 1;
    let picture = if tight {
        // SAFETY: tight strides mean each plane is contiguous rows of its
        // samples; the lengths cover every row the strides address.
        unsafe {
            I420 {
                width,
                height,
                y: std::slice::from_raw_parts(y, height as usize * y_rs),
                u: std::slice::from_raw_parts(u, ch as usize * u_rs),
                v: std::slice::from_raw_parts(v, ch as usize * v_rs),
                strides: [y_rs as u32, u_rs as u32, v_rs as u32],
            }
        }
    } else {
        let scratch = &mut state.scratch;
        scratch.y.clear();
        scratch.u.clear();
        scratch.v.clear();
        scratch.y.reserve(width as usize * height as usize);
        scratch.u.reserve(cw as usize * ch as usize);
        scratch.v.reserve(cw as usize * ch as usize);
        // SAFETY: each row's `cols` samples sit `pix_stride` apart within the
        // plane's `row_stride`, per the caller's contract.
        unsafe {
            copy_plane(y, y_rs, y_ps, height as usize, width as usize, &mut scratch.y);
            copy_plane(u, u_rs, u_ps, ch as usize, cw as usize, &mut scratch.u);
            copy_plane(v, v_rs, v_ps, ch as usize, cw as usize, &mut scratch.v);
        }
        I420 {
            width,
            height,
            y: &scratch.y,
            u: &scratch.u,
            v: &scratch.v,
            strides: [width, cw, cw],
        }
    };
    (state.sink)(&picture);
    if !state.ready {
        state.ready = true;
    }
    drop(guard);
    session.ready.notify_one();
}

/// The shell reporting the session failed; the first error wins.
pub fn deliver_error(session: u64, message: &str) {
    let Some(session) = session_inner(session) else {
        return;
    };
    let mut guard = session
        .shared
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if guard.error.is_none() {
        guard.error = Some(message.to_owned());
    }
    drop(guard);
    session.ready.notify_one();
}

/// Copies `rows` lines of `cols` samples, `pix_stride` apart, out of a plane
/// whose lines are `row_stride` bytes apart.
///
/// # Safety
/// `src` addresses `rows` lines of `row_stride` bytes, each holding `cols`
/// samples `pix_stride` apart; `dst` has room for `rows * cols` bytes.
unsafe fn copy_plane(
    src: *const u8,
    row_stride: usize,
    pix_stride: usize,
    rows: usize,
    cols: usize,
    dst: &mut Vec<u8>,
) {
    dst.resize(rows * cols, 0);
    for row in 0..rows {
        // SAFETY: `row < rows`, so the line starts inside the plane's rows.
        let line = unsafe { src.add(row * row_stride) };
        let out = &mut dst[row * cols..(row + 1) * cols];
        for (x, sample) in out.iter_mut().enumerate() {
            // SAFETY: `x * pix_stride` stays inside the row's `cols` samples.
            *sample = unsafe { *line.add(x * pix_stride) };
        }
    }
}
