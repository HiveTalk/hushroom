//! Sound through AAudio, Android's native audio API (API 26+, which is the
//! app's minSdk). Streams run in blocking mode: [`Output::write`] waits once
//! the queue is full, and [`Input::read`] waits for the microphone.
//!
//! Device ids from LiveKit's enumeration don't map to AAudio devices, so
//! `speaker`/`microphone` are accepted and ignored — the system default is
//! always used until per-device routing is wired.

use std::{
    ffi::c_void,
    ptr,
    sync::atomic::{AtomicI8, Ordering},
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, anyhow, ensure};

use super::Format;

// ── AAudio FFI ────────────────────────────────────────────────────────────────
// Stable C API since API 26; only the pieces Hushroom's blocking contract
// needs are declared.

type AAudioStreamBuilder = *mut c_void;
type AAudioStream = *mut c_void;
type AAudioResult = i32;

const AAUDIO_OK: AAudioResult = 0;
const AAUDIO_DIRECTION_OUTPUT: i32 = 0;
const AAUDIO_DIRECTION_INPUT: i32 = 1;
const AAUDIO_FORMAT_PCM_I16: i32 = 1;
const AAUDIO_FORMAT_PCM_FLOAT: i32 = 2;
const AAUDIO_SHARING_MODE_SHARED: i32 = 1;
const AAUDIO_PERFORMANCE_MODE_LOW_LATENCY: i32 = 12;
const AAUDIO_PERFORMANCE_MODE_NONE: i32 = 10;
const AAUDIO_STREAM_STATE_STARTED: i32 = 4;
const AAUDIO_STREAM_STATE_FLUSHED: i32 = 8;
const AAUDIO_STREAM_STATE_CLOSED: i32 = 11;
const AAUDIO_STREAM_STATE_DISCONNECTED: i32 = 12;
const AAUDIO_CLOCK_MONOTONIC: i32 = 1; // CLOCK_MONOTONIC in bionic
const AAUDIO_CLOCK_BOOTTIME: i32 = 7; // CLOCK_BOOTTIME in bionic

/// Per-call blocking budget for reads and writes; the loops below turn it
/// into "wait until done".
const CALL_TIMEOUT: Duration = Duration::from_millis(100);
/// A read that produces nothing for this long means the microphone died.
const READ_STALL: Duration = Duration::from_secs(30);

/// Whether this device's HAL reports presentation timestamps, probed once:
/// some (emulator) audio HALs never do, and polling forever would stall
/// `drain`. 0 unknown, 1 yes, -1 no.
static TIMESTAMPS: AtomicI8 = AtomicI8::new(0);
const TS_UNKNOWN: i8 = 0;
const TS_YES: i8 = 1;
const TS_NO: i8 = -1;

// Signatures checked against the NDK's aaudio/AAudio.h: the builder setters
// return void, the stream getters return their value, and read/write answer
// frames transferred (0 on timeout, negative on error).
#[link(name = "aaudio")]
unsafe extern "C" {
    fn AAudio_createStreamBuilder(builder: *mut AAudioStreamBuilder) -> AAudioResult;
    fn AAudioStreamBuilder_delete(builder: AAudioStreamBuilder) -> AAudioResult;
    fn AAudioStreamBuilder_setDirection(builder: AAudioStreamBuilder, direction: i32);
    fn AAudioStreamBuilder_setSharingMode(builder: AAudioStreamBuilder, mode: i32);
    fn AAudioStreamBuilder_setFormat(builder: AAudioStreamBuilder, format: i32);
    fn AAudioStreamBuilder_setSampleRate(builder: AAudioStreamBuilder, rate: i32);
    fn AAudioStreamBuilder_setChannelCount(builder: AAudioStreamBuilder, channels: i32);
    fn AAudioStreamBuilder_setPerformanceMode(builder: AAudioStreamBuilder, mode: i32);
    fn AAudioStreamBuilder_openStream(
        builder: AAudioStreamBuilder,
        stream: *mut AAudioStream,
    ) -> AAudioResult;
    fn AAudioStream_close(stream: AAudioStream) -> AAudioResult;
    fn AAudioStream_getFormat(stream: AAudioStream) -> i32;
    fn AAudioStream_getChannelCount(stream: AAudioStream) -> i32;
    fn AAudioStream_getSampleRate(stream: AAudioStream) -> i32;
    fn AAudioStream_getFramesPerBurst(stream: AAudioStream) -> i32;
    fn AAudioStream_getBufferSizeInFrames(stream: AAudioStream) -> i32;
    fn AAudioStream_setBufferSizeInFrames(stream: AAudioStream, frames: i32) -> AAudioResult;
    fn AAudioStream_getState(stream: AAudioStream) -> i32;
    fn AAudioStream_requestStart(stream: AAudioStream) -> AAudioResult;
    fn AAudioStream_write(
        stream: AAudioStream,
        audio_data: *const c_void,
        num_frames: i32,
        timeout_nanoseconds: i64,
    ) -> AAudioResult;
    fn AAudioStream_read(
        stream: AAudioStream,
        audio_data: *mut c_void,
        num_frames: i32,
        timeout_nanoseconds: i64,
    ) -> AAudioResult;
    fn AAudioStream_requestFlush(stream: AAudioStream) -> AAudioResult;
    fn AAudioStream_getFramesWritten(stream: AAudioStream) -> i64;
    fn AAudioStream_getTimestamp(
        stream: AAudioStream,
        clockid: i32,
        frame_position: *mut i64,
        time_nanoseconds: *mut i64,
    ) -> AAudioResult;
    fn AAudio_convertResultToText(result: AAudioResult) -> *const std::ffi::c_char;
}

fn aaudio_error(result: AAudioResult) -> anyhow::Error {
    // SAFETY: AAudio returns a pointer to a static string for every result.
    let text = unsafe { std::ffi::CStr::from_ptr(AAudio_convertResultToText(result)) };
    anyhow!("AAudio: {}", text.to_string_lossy())
}

fn check(result: AAudioResult) -> Result<()> {
    if result == AAUDIO_OK {
        Ok(())
    } else {
        Err(aaudio_error(result))
    }
}

/// Android's own audio threads run at `ANDROID_PRIORITY_AUDIO` (-19); app
/// threads may take it through the audio cgroup's RLIMIT_NICE. Best effort:
/// a refusal just means the thread stays at normal priority.
#[allow(dead_code)]
pub fn raise_priority(priority: super::Priority) -> Result<&'static str, String> {
    let _ = priority;
    // SAFETY: who=0 is the calling thread.
    let raised = unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, -19) };
    if raised == 0 {
        Ok("nice -19 (ANDROID_PRIORITY_AUDIO)")
    } else {
        Err(std::io::Error::last_os_error().to_string())
    }
}

struct Builder(AAudioStreamBuilder);

impl Builder {
    fn new() -> Result<Self> {
        let mut builder: AAudioStreamBuilder = ptr::null_mut();
        // SAFETY: `builder` is a valid out-pointer for the new handle.
        check(unsafe { AAudio_createStreamBuilder(&mut builder) })
            .context("AAudio could not create a stream builder")?;
        ensure!(!builder.is_null(), "AAudio returned a null stream builder");
        Ok(Self(builder))
    }
}

impl Drop for Builder {
    fn drop(&mut self) {
        // SAFETY: the builder is live until deleted here.
        let _ = unsafe { AAudioStreamBuilder_delete(self.0) };
    }
}

/// An open AAudio stream. `Send` is safe: each stream is used from the one
/// thread that opened it, as the PulseAudio and WASAPI backends assume.
pub struct Stream {
    stream: AAudioStream,
    /// The frame size the caller's samples make, for byte↔frame conversion.
    frame_bytes: usize,
    /// The rate the stream actually runs at (queried, not assumed).
    rate: u32,
    /// Frames the buffer holds before writes block; the most a timestamp-less
    /// HAL can leave unheard is this plus about one burst of pipeline.
    capacity_frames: i64,
    burst_frames: i64,
}

// SAFETY: an AAudioStream is safe to move between threads; callers keep it
// on the thread that opened it, matching the other backends.
unsafe impl Send for Stream {}

impl Stream {
    fn open(
        direction: i32,
        device: Option<&str>,
        format: Format,
        performance: i32,
        queue: Option<Duration>,
    ) -> Result<Self> {
        if device.is_some() {
            tracing::debug!("Android audio ignores per-device selection; using the default");
        }
        let wanted_format = if format.float {
            AAUDIO_FORMAT_PCM_FLOAT
        } else {
            AAUDIO_FORMAT_PCM_I16
        };
        let builder = Builder::new()?;
        // SAFETY: `builder.0` is a live builder; the setters return void and
        // cannot fail. `setUsage` is deliberately absent: it needs API 28 and
        // the app's minSdk is 26 — the default usage routes like media anyway.
        unsafe {
            AAudioStreamBuilder_setDirection(builder.0, direction);
            AAudioStreamBuilder_setSharingMode(builder.0, AAUDIO_SHARING_MODE_SHARED);
            AAudioStreamBuilder_setFormat(builder.0, wanted_format);
            AAudioStreamBuilder_setSampleRate(builder.0, format.rate as i32);
            AAudioStreamBuilder_setChannelCount(builder.0, i32::from(format.channels));
            AAudioStreamBuilder_setPerformanceMode(builder.0, performance);
        }

        let mut stream: AAudioStream = ptr::null_mut();
        // SAFETY: builder is live; stream is written on success.
        let result = unsafe { AAudioStreamBuilder_openStream(builder.0, &mut stream) };
        check(result).context("AAudio could not open a stream")?;
        ensure!(!stream.is_null(), "AAudio opened a null stream");

        // Wrap the handle before anything can fail, so a refused format or
        // buffer size still closes the stream through Drop.
        let mut opened = Self {
            stream,
            frame_bytes: format.frame_bytes(),
            rate: format.rate,
            capacity_frames: 0,
            burst_frames: 0,
        };
        // SAFETY: stream is live; the getters answer their value directly.
        let (actual_format, actual_channels, actual_rate, capacity, burst) = unsafe {
            (
                AAudioStream_getFormat(stream),
                AAudioStream_getChannelCount(stream),
                AAudioStream_getSampleRate(stream),
                AAudioStream_getBufferSizeInFrames(stream),
                AAudioStream_getFramesPerBurst(stream),
            )
        };
        opened.capacity_frames = i64::from(capacity.max(0));
        opened.burst_frames = i64::from(burst.max(0));
        // AAudio does not convert: a different answer would play or record at
        // the wrong speed, so refuse rather than resample badly.
        ensure!(
            actual_format == wanted_format
                && actual_channels == i32::from(format.channels)
                && actual_rate == format.rate as i32,
            "AAudio gave {actual_rate} Hz/{actual_channels} ch/fmt {actual_format}, \
             not the requested {} Hz/{}/fmt {wanted_format}",
            format.rate,
            format.channels,
        );
        if let Some(queue) = queue {
            // The buffer is the queue: AAudioStream_write blocks once it is
            // full, which is exactly the contract callers rely on. Sized
            // before start, as AAudio expects; never smaller than two
            // bursts, which the mixer needs to stay smooth.
            let asked = (f64::from(format.rate) * queue.as_secs_f64()) as i64;
            let burst = opened.frames_per_burst();
            let floor = if burst > 0 { burst * 2 } else { asked.max(1) };
            let frames = asked.max(floor).min(i32::MAX as i64) as i32;
            // SAFETY: stream is live. The call answers the size it settled
            // on (or a negative error), not AAUDIO_OK.
            let actual = unsafe { AAudioStream_setBufferSizeInFrames(opened.stream, frames) };
            ensure!(actual >= 0, "{}", aaudio_error(actual));
            opened.capacity_frames = i64::from(actual.max(0));
        }
        opened.start(direction == AAUDIO_DIRECTION_OUTPUT)?;
        Ok(opened)
    }

    /// Requests STARTED and waits for it; opening alone leaves the stream in
    /// OPEN, where reads time out and timestamps report INVALID_STATE. The
    /// wait keeps the stream busy — output is fed silence, input is drained —
    /// because an idle stream's track dies of underrun or never gets its
    /// start event, leaving the state stuck in STARTING forever.
    fn start(&self, output: bool) -> Result<()> {
        // SAFETY: stream is live.
        check(unsafe { AAudioStream_requestStart(self.stream) })
            .context("AAudio could not start the stream")?;
        // A small write per poll feeds the track without queueing much
        // extra — the silence it adds plays before the caller's first
        // sound, so keep it short. STARTED normally arrives immediately.
        let pump_frames = self.burst_frames.clamp(1, 256) as usize;
        let mut scratch = vec![0u8; self.frame_bytes * pump_frames];
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            // SAFETY: stream is live; the getter answers the state.
            let state = unsafe { AAudioStream_getState(self.stream) };
            if state == AAUDIO_STREAM_STATE_STARTED {
                return Ok(());
            }
            ensure!(
                state != AAUDIO_STREAM_STATE_CLOSED
                    && state != AAUDIO_STREAM_STATE_DISCONNECTED
                    && Instant::now() < deadline,
                "the audio stream stopped starting (state {state})"
            );
            // SAFETY: stream is live and `scratch` holds `pump_frames` whole
            // frames. The count is ignored — only a hard error matters here.
            let result = unsafe {
                if output {
                    AAudioStream_write(
                        self.stream,
                        scratch.as_ptr().cast(),
                        pump_frames as i32,
                        CALL_TIMEOUT.as_nanos() as i64,
                    )
                } else {
                    AAudioStream_read(
                        self.stream,
                        scratch.as_mut_ptr().cast(),
                        pump_frames as i32,
                        CALL_TIMEOUT.as_nanos() as i64,
                    )
                }
            };
            ensure!(result >= 0, "{}", aaudio_error(result));
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Tries `performance`, falling back to `AAUDIO_PERFORMANCE_MODE_NONE`
    /// when the device refuses low-latency mode.
    fn open_with_fallback(
        direction: i32,
        device: Option<&str>,
        format: Format,
        queue: Option<Duration>,
    ) -> Result<Self> {
        match Self::open(
            direction,
            device,
            format,
            AAUDIO_PERFORMANCE_MODE_LOW_LATENCY,
            queue,
        ) {
            Err(first) => {
                tracing::debug!(error = %first, "low-latency AAudio failed; retrying default");
                Self::open(
                    direction,
                    device,
                    format,
                    AAUDIO_PERFORMANCE_MODE_NONE,
                    queue,
                )
            }
            opened => opened,
        }
    }

    fn frames_per_burst(&self) -> i64 {
        // SAFETY: stream is live; the getter answers its value directly.
        i64::from(unsafe { AAudioStream_getFramesPerBurst(self.stream) }.max(0))
    }

    /// Frames the stream has taken in (written) or delivered (read).
    fn frames_written(&self) -> i64 {
        // SAFETY: stream is live; the getter answers its value directly.
        unsafe { AAudioStream_getFramesWritten(self.stream) }.max(0)
    }

    /// Frames presented so far, from the stream's own timestamp. `None` when
    /// the HAL keeps no timestamp — some emulators never report one.
    fn frames_presented(&self) -> Option<i64> {
        let mut position = 0i64;
        let mut nanos = 0i64;
        // SAFETY: stream is live; both out-params are written on success.
        // MONOTONIC first, then BOOTTIME — HALs differ on which they honor.
        for clock in [AAUDIO_CLOCK_MONOTONIC, AAUDIO_CLOCK_BOOTTIME] {
            let ok =
                unsafe { AAudioStream_getTimestamp(self.stream, clock, &mut position, &mut nanos) }
                    == AAUDIO_OK;
            if ok {
                return Some(position);
            }
        }
        None
    }

    /// The most frames that can be waiting unheard when no timestamp exists:
    /// everything the buffer holds plus about a burst of pipeline.
    fn queued_estimate_frames(&self) -> i64 {
        (self.capacity_frames + self.burst_frames).max(0)
    }

    /// Probes timestamp support once per process. A stream that has just
    /// started reports INVALID_STATE for a moment, so give it half a second.
    fn timestamps_state(&self) -> i8 {
        match TIMESTAMPS.load(Ordering::Relaxed) {
            TS_UNKNOWN => {
                let deadline = Instant::now() + Duration::from_millis(500);
                loop {
                    if self.frames_presented().is_some() {
                        TIMESTAMPS.store(TS_YES, Ordering::Relaxed);
                        return TS_YES;
                    }
                    if Instant::now() >= deadline {
                        TIMESTAMPS.store(TS_NO, Ordering::Relaxed);
                        return TS_NO;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
            state => state,
        }
    }

    /// Blocks until `bytes` worth of whole frames have been written. Callers
    /// always pass frame-aligned buffers; a trailing partial frame is dropped,
    /// as the WASAPI backend does.
    fn write_frames(&mut self, bytes: &[u8]) -> Result<()> {
        let mut written = 0usize;
        let mut stalled_since: Option<Instant> = None;
        while written + self.frame_bytes <= bytes.len() {
            let frames = ((bytes.len() - written) / self.frame_bytes) as i32;
            // SAFETY: `bytes[written..]` holds `frames` whole frames.
            let done = unsafe {
                AAudioStream_write(
                    self.stream,
                    bytes[written..].as_ptr().cast(),
                    frames,
                    CALL_TIMEOUT.as_nanos() as i64,
                )
            };
            if done < 0 {
                return Err(aaudio_error(done));
            }
            if done == 0 {
                // Timed out with the queue still full; the next call waits
                // again, unless the stream has been wedged for a while.
                let since = *stalled_since.get_or_insert_with(Instant::now);
                ensure!(
                    since.elapsed() < READ_STALL,
                    "the speakers stopped accepting audio"
                );
                continue;
            }
            stalled_since = None;
            written += done as usize * self.frame_bytes;
        }
        Ok(())
    }

    /// Blocks until `bytes` has been filled with recorded frames.
    fn read_frames(&mut self, bytes: &mut [u8]) -> Result<()> {
        let mut filled = 0usize;
        let mut stalled_since: Option<Instant> = None;
        while filled + self.frame_bytes <= bytes.len() {
            let frames = ((bytes.len() - filled) / self.frame_bytes) as i32;
            // SAFETY: `bytes[filled..]` has room for `frames` frames.
            let done = unsafe {
                AAudioStream_read(
                    self.stream,
                    bytes[filled..].as_mut_ptr().cast(),
                    frames,
                    CALL_TIMEOUT.as_nanos() as i64,
                )
            };
            if done < 0 {
                return Err(aaudio_error(done));
            }
            if done == 0 {
                let since = *stalled_since.get_or_insert_with(Instant::now);
                ensure!(
                    since.elapsed() < READ_STALL,
                    "the microphone stopped delivering audio"
                );
                continue;
            }
            stalled_since = None;
            filled += done as usize * self.frame_bytes;
        }
        Ok(())
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        // SAFETY: the stream is live and closed once here.
        unsafe { AAudioStream_close(self.stream) };
    }
}

pub struct Output {
    stream: Stream,
}

impl Output {
    pub fn open(
        speaker: Option<&str>,
        _name: &'static str,
        format: Format,
        queue: Option<Duration>,
    ) -> Result<Self> {
        let stream = Stream::open_with_fallback(AAUDIO_DIRECTION_OUTPUT, speaker, format, queue)?;
        Ok(Self { stream })
    }

    pub fn write(&mut self, bytes: &[u8]) -> Result<()> {
        self.stream.write_frames(bytes)
    }

    pub fn drain(&mut self) -> Result<()> {
        // Wait until the timestamp says everything written has played. A HAL
        // that keeps no timestamp gets the buffer-plus-pipeline estimate
        // once, which over-waits slightly rather than hang or cut sound.
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut missing_since: Option<Instant> = None;
        loop {
            let mut estimate = false;
            match self.stream.timestamps_state() {
                TS_YES => match self.stream.frames_presented() {
                    Some(presented) => {
                        missing_since = None;
                        if self.stream.frames_written() - presented <= 0 {
                            return Ok(());
                        }
                    }
                    // A YES device can still answer INVALID_STATE — right
                    // after start, or a HAL that only sometimes timestamps.
                    // Give it a moment, then fall back to the estimate.
                    None => {
                        let since = *missing_since.get_or_insert_with(Instant::now);
                        estimate = since.elapsed() >= Duration::from_millis(500);
                    }
                },
                _ => estimate = true,
            }
            if estimate {
                let frames = self.stream.queued_estimate_frames();
                std::thread::sleep(Duration::from_secs_f64(
                    frames as f64 / f64::from(self.stream.rate),
                ));
                return Ok(());
            }
            ensure!(Instant::now() < deadline, "the speakers stopped playing");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub fn flush(&mut self) {
        // SAFETY: stream is live; requestFlush is asynchronous, so wait for
        // the FLUSHED state before returning — the next write must not land
        // in a stream still discarding.
        unsafe {
            let _ = AAudioStream_requestFlush(self.stream.stream);
            let deadline = Instant::now() + Duration::from_secs(1);
            loop {
                // SAFETY: stream is live; the getter answers the state.
                if AAudioStream_getState(self.stream.stream) == AAUDIO_STREAM_STATE_FLUSHED
                    || Instant::now() >= deadline
                {
                    break;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    }

    pub fn latency(&self) -> Duration {
        // Non-blocking: precise when the HAL timestamps, the buffer-plus-
        // pipeline upper bound when it does not.
        let frames = match self.stream.frames_presented() {
            Some(presented) => (self.stream.frames_written() - presented).max(0),
            None => self
                .stream
                .queued_estimate_frames()
                .min(self.stream.frames_written()),
        };
        Duration::from_secs_f64(frames as f64 / f64::from(self.stream.rate))
    }
}

pub struct Input {
    stream: Stream,
}

impl Input {
    pub fn open(
        microphone: Option<&str>,
        _name: &'static str,
        format: Format,
        _fragment: Duration,
    ) -> Result<Self> {
        ensure!(
            super::ensure_mic_permission(),
            "Microphone permission was not granted."
        );
        let stream = Stream::open_with_fallback(AAUDIO_DIRECTION_INPUT, microphone, format, None)?;
        Ok(Self { stream })
    }

    pub fn read(&mut self, bytes: &mut [u8]) -> Result<()> {
        // Callers hand frame-aligned buffers (whole samples), so a read
        // fills them exactly; a partial tail would just stay stale, which
        // never happens in practice.
        self.stream.read_frames(bytes)
    }
}
