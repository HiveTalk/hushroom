//! Camera2 capture bridged over JNI: the Android shell's `HushroomCamera`
//! streams `YUV_420_888` planes into [`deliver_frame`], which validates each
//! direct buffer's capacity, rotates by sensor/display orientation, and packs
//! them as I420 for the call sink.

use std::{
    collections::BTreeMap,
    sync::{
        Arc, Condvar, Mutex, OnceLock, Weak,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::{Result, bail};

use super::{Device, Sink, Size};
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

/// Tight I420 buffers a strided, interleaved, or rotated frame is packed into.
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
    DRIVER
        .get()
        .map(|driver| (driver.list)())
        .unwrap_or_default()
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

/// Checks that a direct buffer of `cap` bytes holds `rows` lines of `cols`
/// samples at `row_stride` and `pix_stride` without overflowing `usize`.
fn plane_fits(cap: usize, row_stride: usize, pix_stride: usize, rows: usize, cols: usize) -> bool {
    if rows == 0 || cols == 0 || row_stride == 0 || pix_stride == 0 {
        return false;
    }
    rows.checked_sub(1)
        .and_then(|r| r.checked_mul(row_stride))
        .and_then(|base| {
            cols.checked_sub(1)?
                .checked_mul(pix_stride)?
                .checked_add(base)?
                .checked_add(1)
        })
        .is_some_and(|need| need <= cap)
}

/// One camera frame from the shell, its planes valid only for this call.
///
/// # Safety
/// `y`, `u`, and `v` must be valid for reads of `y_cap`, `u_cap`, and `v_cap`
/// bytes respectively for the duration of this call.
#[allow(clippy::too_many_arguments)]
pub unsafe fn deliver_frame(
    session: u64,
    y: *const u8,
    y_cap: usize,
    y_row_stride: i32,
    y_pix_stride: i32,
    u: *const u8,
    u_cap: usize,
    u_row_stride: i32,
    u_pix_stride: i32,
    v: *const u8,
    v_cap: usize,
    v_row_stride: i32,
    v_pix_stride: i32,
    width: i32,
    height: i32,
    rotation: i32,
) {
    let Some(session) = session_inner(session) else {
        return;
    };
    if width <= 0 || height <= 0 || width > 8192 || height > 8192 {
        return;
    }
    if y.is_null() || u.is_null() || v.is_null() {
        return;
    }
    let (Ok(y_rs), Ok(u_rs), Ok(v_rs)) = (
        usize::try_from(y_row_stride),
        usize::try_from(u_row_stride),
        usize::try_from(v_row_stride),
    ) else {
        return;
    };
    let (Ok(y_ps), Ok(u_ps), Ok(v_ps)) = (
        usize::try_from(y_pix_stride),
        usize::try_from(u_pix_stride),
        usize::try_from(v_pix_stride),
    ) else {
        return;
    };
    let (width, height) = (width as u32, height as u32);
    let (cw, ch) = ((width + 1) / 2, (height + 1) / 2);
    if !plane_fits(y_cap, y_rs, y_ps, height as usize, width as usize)
        || !plane_fits(u_cap, u_rs, u_ps, ch as usize, cw as usize)
        || !plane_fits(v_cap, v_rs, v_ps, ch as usize, cw as usize)
    {
        return;
    }
    let rot = match rotation.rem_euclid(360) {
        90 => 90,
        180 => 180,
        270 => 270,
        _ => 0,
    };

    let mut guard = session
        .shared
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if guard.error.is_some() {
        return;
    }
    // One deref so `scratch` and `sink` borrow as disjoint fields below.
    let state = &mut *guard;
    let tight_upright = rot == 0
        && y_rs == width as usize
        && u_rs == cw as usize
        && v_rs == cw as usize
        && y_ps == 1
        && u_ps == 1
        && v_ps == 1;
    let picture = if tight_upright {
        // SAFETY: `plane_fits` verified `height * y_rs <= y_cap` and
        // `ch * u_rs <= u_cap`, `ch * v_rs <= v_cap` for unit strides.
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
        let (out_w, out_h, out_cw) = if rot == 90 || rot == 270 {
            (height, width, ch)
        } else {
            (width, height, cw)
        };
        let scratch = &mut state.scratch;
        // SAFETY: `plane_fits` verified every `(row, col)` offset stays inside
        // each plane's `*_cap` direct buffer.
        unsafe {
            copy_plane_rotated(
                y,
                y_rs,
                y_ps,
                height as usize,
                width as usize,
                rot,
                &mut scratch.y,
            );
            copy_plane_rotated(u, u_rs, u_ps, ch as usize, cw as usize, rot, &mut scratch.u);
            copy_plane_rotated(v, v_rs, v_ps, ch as usize, cw as usize, rot, &mut scratch.v);
        }
        I420 {
            width: out_w,
            height: out_h,
            y: &scratch.y,
            u: &scratch.u,
            v: &scratch.v,
            strides: [out_w, out_cw, out_cw],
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

/// Unpacks `rows` lines of `cols` samples (`pix_stride` apart, lines
/// `row_stride` bytes apart) and rotates clockwise by `rot` (`0`, `90`, `180`,
/// or `270`) into `dst`.
///
/// # Safety
/// `src` must be valid up to `(rows - 1) * row_stride + (cols - 1) * pix_stride + 1`
/// bytes (verified by [`plane_fits`]).
unsafe fn copy_plane_rotated(
    src: *const u8,
    row_stride: usize,
    pix_stride: usize,
    rows: usize,
    cols: usize,
    rot: i32,
    dst: &mut Vec<u8>,
) {
    dst.resize(rows * cols, 0);
    match rot {
        90 => {
            // Destination is `rows` wide by `cols` tall.
            for dy in 0..cols {
                let out_row = &mut dst[dy * rows..(dy + 1) * rows];
                let col_off = dy * pix_stride;
                for (dx, sample) in out_row.iter_mut().enumerate() {
                    let src_row = rows - 1 - dx;
                    *sample = unsafe { *src.add(src_row * row_stride + col_off) };
                }
            }
        }
        180 => {
            for dy in 0..rows {
                let line = unsafe { src.add((rows - 1 - dy) * row_stride) };
                let out_row = &mut dst[dy * cols..(dy + 1) * cols];
                for (dx, sample) in out_row.iter_mut().enumerate() {
                    *sample = unsafe { *line.add((cols - 1 - dx) * pix_stride) };
                }
            }
        }
        270 => {
            // Destination is `rows` wide by `cols` tall.
            for dy in 0..cols {
                let out_row = &mut dst[dy * rows..(dy + 1) * rows];
                let col_off = (cols - 1 - dy) * pix_stride;
                for (dx, sample) in out_row.iter_mut().enumerate() {
                    *sample = unsafe { *src.add(dx * row_stride + col_off) };
                }
            }
        }
        _ => {
            for row in 0..rows {
                let line = unsafe { src.add(row * row_stride) };
                let out_row = &mut dst[row * cols..(row + 1) * cols];
                for (x, sample) in out_row.iter_mut().enumerate() {
                    *sample = unsafe { *line.add(x * pix_stride) };
                }
            }
        }
    }
}
