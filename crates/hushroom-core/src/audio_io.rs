//! Hushroom's own sound on this machine, outside LiveKit's calls: Discord voice,
//! the input meter, ringing, Hushroom's sounds, and a stream's or a video's sound.
//! A device is named by its id from [`crate::voice::State`], as LiveKit lists
//! it, and `None` is the system's default. Streams block on the caller's own
//! thread: [`Input::read`] waits for the microphone, and [`Output::write`] for
//! room in the speakers' queue. Samples go to the system as they are, with no
//! copy of their own.
//!
//! Linux goes through PulseAudio, or PipeWire's PulseAudio server,
//! Windows through WASAPI, macOS through Core Audio, and Android through
//! AAudio. Other systems have no sound here yet.

use std::{marker::PhantomData, sync::atomic::AtomicBool, time::Duration};

use anyhow::Result;

#[cfg(target_os = "linux")]
mod pulse;
#[cfg(target_os = "linux")]
use pulse as platform;

#[cfg(target_os = "windows")]
mod wasapi;
#[cfg(target_os = "windows")]
use wasapi as platform;

#[cfg(any(target_os = "macos", target_os = "ios"))]
mod coreaudio;
#[cfg(any(target_os = "macos", target_os = "ios"))]
use coreaudio as platform;

#[cfg(target_os = "android")]
mod aaudio;
#[cfg(target_os = "android")]
use aaudio as platform;

#[cfg(not(any(
    target_os = "linux",
    target_os = "windows",
    target_os = "macos",
    target_os = "ios",
    target_os = "android"
)))]
mod unsupported;
#[cfg(not(any(
    target_os = "linux",
    target_os = "windows",
    target_os = "macos",
    target_os = "ios",
    target_os = "android"
)))]
use unsupported as platform;

/// Raises the calling thread to the priority audio threads run at, so a
/// busy machine, such as one running a game, doesn't hold up what plays:
/// MMCSS's "Pro Audio" task on Windows, which Discord's and browsers' audio
/// threads take, and real-time scheduling on Linux where the user's limits
/// allow it. Otherwise the thread carries on as it was. It lasts until the
/// thread ends.
///
/// `thread` names it for the log, which says at info level whether it was
/// raised, and for [`NO_PRIORITY`], which leaves it at normal priority.
#[allow(dead_code)]
pub fn raise_thread_priority(thread: &str) {
    raise(thread, Priority::Playback);
}

#[allow(dead_code)]
fn raise(thread: &str, priority: Priority) {
    let asked = std::env::var(NO_PRIORITY).or_else(|_| std::env::var(NO_PRIORITY_BEFORE));
    if priority_off(asked.ok().as_deref(), thread) {
        tracing::info!(
            thread,
            "an audio thread stays at normal priority, as {NO_PRIORITY} says"
        );
        return;
    }
    match platform::raise_priority(priority) {
        Ok(how) => tracing::info!(thread, how, "an audio thread raised its priority"),
        Err(error) => tracing::info!(thread, %error, "an audio thread stays at normal priority"),
    }
}

/// Which audio threads a thread joins in priority.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)]
enum Priority {
    /// Threads that play: a call's and the speakers'.
    Playback,
    /// A microphone's.
    Capture,
}

/// Leaves audio threads at normal priority, to tell whether raising them is
/// what goes wrong on a machine: `1` or `all` for every one, or a list of
/// them, such as `call,speakers,microphone`.
#[allow(dead_code)]
pub const NO_PRIORITY: &str = "HUSHROOM_VOICE_NO_PRIORITY";

/// The name [`NO_PRIORITY`] had before; still read when that one is unset.
#[allow(dead_code)]
const NO_PRIORITY_BEFORE: &str = "YAPFAST_VOICE_NO_PRIORITY";

/// Whether [`NO_PRIORITY`]'s value leaves `thread` at normal priority.
#[allow(dead_code)]
fn priority_off(value: Option<&str>, thread: &str) -> bool {
    match value.map(str::trim) {
        None | Some("" | "0") => false,
        Some("1" | "all") => true,
        Some(list) => list.split(',').any(|name| name.trim() == thread),
    }
}

static WINDOWS_EFFECTS: AtomicBool = AtomicBool::new(false);

/// iOS only: while a Cordn call holds the LiveKit platform ADM, its
/// `AVAudioSession` must stay `PlayAndRecord`/`VoiceChat` for WebRTC's
/// voice-processing unit. Every output-only RemoteIO unit this module opens
/// for UI sounds makes the system renegotiate the session down to
/// `SoloAmbient`, which then fails capture and playout, so extra sound stays
/// silent for the call's duration. Held by a [`CallAudioActive`] guard for
/// exactly the span a `PlatformAudio` is alive.
#[cfg(target_os = "ios")]
static CALL_AUDIO_ACTIVE: AtomicBool = AtomicBool::new(false);

#[cfg(target_os = "ios")]
pub(crate) fn call_audio_active() -> bool {
    CALL_AUDIO_ACTIVE.load(std::sync::atomic::Ordering::Relaxed)
}

/// Marks call audio as owning the iOS audio session until dropped.
#[cfg(target_os = "ios")]
pub(crate) struct CallAudioActive;

#[cfg(target_os = "ios")]
impl CallAudioActive {
    pub(crate) fn new() -> Self {
        CALL_AUDIO_ACTIVE.store(true, std::sync::atomic::Ordering::Relaxed);
        Self
    }
}

#[cfg(target_os = "ios")]
impl Drop for CallAudioActive {
    fn drop(&mut self) {
        CALL_AUDIO_ACTIVE.store(false, std::sync::atomic::Ordering::Relaxed);
    }
}

#[cfg(any(target_os = "android", target_os = "ios"))]
static MIC_PERMISSION_HOOK: std::sync::OnceLock<Box<dyn Fn() -> bool + Send + Sync>> =
    std::sync::OnceLock::new();

/// Registers the mobile shell's runtime microphone permission check/prompt
/// (`RECORD_AUDIO` on Android, `AVAudioSession` record permission on iOS).
#[cfg(any(target_os = "android", target_os = "ios"))]
pub fn install_mic_permission_hook(hook: Box<dyn Fn() -> bool + Send + Sync>) {
    let _ = MIC_PERMISSION_HOOK.set(hook);
}

/// Ensures microphone permission is granted before opening a capture stream.
/// Blocking: only call from background/audio threads, never the GPUI UI thread.
#[cfg(any(target_os = "android", target_os = "ios"))]
pub(crate) fn ensure_mic_permission() -> bool {
    MIC_PERMISSION_HOOK.get().is_none_or(|hook| hook())
}

/// Lets Windows run its microphone effects, a driver's noise suppression or
/// beamforming, on microphones that open from now on, and on a call's within
/// a couple of seconds. Off, microphones open in raw mode, which skips them,
/// where the device offers it. Elsewhere it changes nothing.
pub fn set_windows_effects(on: bool) {
    WINDOWS_EFFECTS.store(on, std::sync::atomic::Ordering::Relaxed);
}

#[cfg(windows)]
fn windows_effects() -> bool {
    WINDOWS_EFFECTS.load(std::sync::atomic::Ordering::Relaxed)
}

/// Whether this system has sound here.
pub const AVAILABLE: bool = cfg!(any(
    target_os = "linux",
    target_os = "windows",
    target_os = "macos",
    target_os = "ios",
    target_os = "android"
));

/// The rate every stream runs at, unless it asks for another.
pub const RATE: u32 = 48_000;

/// A sample a stream carries: 16-bit integers or 32-bit floats, in the
/// machine's own byte order.
pub trait Sample: Copy + Default + Send + 'static {
    #[doc(hidden)]
    const FLOAT: bool;
}

impl Sample for i16 {
    const FLOAT: bool = false;
}

impl Sample for f32 {
    const FLOAT: bool = true;
}

/// What a stream carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Format {
    pub rate: u32,
    pub channels: u16,
    pub float: bool,
}

impl Format {
    fn of<S: Sample>(rate: u32, channels: u16) -> Self {
        Self {
            rate,
            channels,
            float: S::FLOAT,
        }
    }

    pub fn frame_bytes(self) -> usize {
        usize::from(self.channels) * if self.float { 4 } else { 2 }
    }

    /// The bytes `duration` of this takes. The PulseAudio and WASAPI
    /// backends size their buffers with it; CoreAudio and AAudio don't.
    #[cfg_attr(
        any(target_os = "macos", target_os = "ios", target_os = "android"),
        allow(dead_code)
    )]
    pub fn bytes(self, duration: Duration) -> usize {
        (u128::from(self.rate) * duration.as_micros() / 1_000_000) as usize * self.frame_bytes()
    }
}

/// Samples as the bytes they're made of.
fn bytes<S: Sample>(samples: &[S]) -> &[u8] {
    // SAFETY: i16 and f32 have no padding and any alignment suits u8.
    unsafe { std::slice::from_raw_parts(samples.as_ptr().cast(), size_of_val(samples)) }
}

fn bytes_mut<S: Sample>(samples: &mut [S]) -> &mut [u8] {
    // SAFETY: as above, and every bit pattern is a valid i16 or f32.
    unsafe { std::slice::from_raw_parts_mut(samples.as_mut_ptr().cast(), size_of_val(samples)) }
}

/// Speakers Hushroom plays to, until dropped.
pub struct Output<S: Sample> {
    stream: platform::Output,
    _samples: PhantomData<S>,
}

impl<S: Sample> Output<S> {
    /// Opens `speaker` for `channels` at `rate`. The system lists the stream
    /// as `name`. Writing waits once about `queue` is waiting to play, or
    /// what the system chooses for none.
    pub fn open(
        speaker: Option<&str>,
        name: &'static str,
        rate: u32,
        channels: u16,
        queue: Option<Duration>,
    ) -> Result<Self> {
        let stream = platform::Output::open(speaker, name, Format::of::<S>(rate, channels), queue)?;
        Ok(Self {
            stream,
            _samples: PhantomData,
        })
    }

    /// As [`Output::open`], but speakers that are gone or won't open give way
    /// to the default ones.
    pub fn open_or_default(
        speaker: Option<&str>,
        name: &'static str,
        rate: u32,
        channels: u16,
        queue: Option<Duration>,
    ) -> Result<Self> {
        match Self::open(speaker, name, rate, channels, queue) {
            Err(error) if speaker.is_some() => {
                tracing::warn!(
                    error = format!("{error:#}"),
                    stream = name,
                    "playing on the default speakers"
                );
                Self::open(None, name, rate, channels, queue)
            }
            opened => opened,
        }
    }

    /// Queues interleaved samples to play, waiting while the queue is full.
    pub fn write(&mut self, samples: &[S]) -> Result<()> {
        self.stream.write(bytes(samples))
    }

    /// Waits until everything queued has played.
    pub fn drain(&mut self) -> Result<()> {
        self.stream.drain()
    }

    /// Drops everything queued and not yet played.
    #[allow(dead_code)]
    pub fn flush(&mut self) {
        self.stream.flush();
    }

    /// How long until what's written now is heard.
    #[allow(dead_code)]
    pub fn latency(&self) -> Duration {
        self.stream.latency()
    }
}

/// A microphone Hushroom records, until dropped.
pub struct Input<S: Sample> {
    stream: platform::Input,
    _samples: PhantomData<S>,
}

impl<S: Sample> Input<S> {
    /// Opens `microphone` for `channels` at `rate`, delivering about
    /// `fragment` at a time. The system lists the stream as `name`.
    pub fn open(
        microphone: Option<&str>,
        name: &'static str,
        rate: u32,
        channels: u16,
        fragment: Duration,
    ) -> Result<Self> {
        let stream =
            platform::Input::open(microphone, name, Format::of::<S>(rate, channels), fragment)?;
        Ok(Self {
            stream,
            _samples: PhantomData,
        })
    }

    /// Fills `samples` with what the microphone hears next, interleaved,
    /// waiting for it.
    pub fn read(&mut self, samples: &mut [S]) -> Result<()> {
        self.stream.read(bytes_mut(samples))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_priority_switch_names_threads() {
        for unset in [None, Some(""), Some("0")] {
            assert!(!priority_off(unset, "call"));
        }
        assert!(priority_off(Some("1"), "speakers"));
        assert!(priority_off(Some("all"), "call"));
        assert!(priority_off(Some("call"), "call"));
        assert!(!priority_off(Some("call"), "speakers"));
        assert!(priority_off(Some("call, speakers"), "speakers"));
    }

    /// Plays a tone on the default speakers and hears it on the default
    /// microphone, which must be what the speakers play, as on a private
    /// PulseAudio whose only devices are null sinks.
    #[test]
    #[ignore = "needs a sound server whose default input hears its default output"]
    fn hears_what_it_plays() {
        let block = RATE as usize / 100;
        let mut input =
            Input::<i16>::open(None, "Test input", RATE, 1, Duration::from_millis(10)).unwrap();
        // Hearing first, so the tone's start isn't lost to the input starting.
        let mut heard = vec![0i16; RATE as usize * 2];
        for chunk in heard[..RATE as usize * 3 / 10].chunks_mut(block) {
            input.read(chunk).unwrap();
        }
        let playing = std::thread::spawn(play_tone);
        for chunk in heard.chunks_mut(block) {
            input.read(chunk).unwrap();
        }
        playing.join().unwrap();
        let peak = heard
            .iter()
            .map(|sample| sample.unsigned_abs())
            .max()
            .unwrap();
        // A second of a 440 Hz tone crosses zero 880 times; silence doesn't.
        let crossings = heard
            .windows(2)
            .filter(|pair| (pair[0] < 0) != (pair[1] < 0))
            .count();
        let loud = |sample: &i16| sample.unsigned_abs() > 1000;
        let at = |index: Option<usize>| index.map(|index| index as f32 / RATE as f32);
        let (first, last) = (heard.iter().position(loud), heard.iter().rposition(loud));
        eprintln!(
            "peak {peak}, {crossings} zero crossings, heard from {:?} s to {:?} s",
            at(first),
            at(last)
        );
        assert!(peak > 6000, "heard too little: peak {peak}");
        assert!(
            (800..960).contains(&crossings),
            "not all of the tone: {crossings} crossings"
        );
    }

    /// Opens every microphone and speaker LiveKit lists by its id, and
    /// reads and writes a little on each.
    #[test]
    #[ignore = "needs sound devices"]
    fn opens_every_listed_device() {
        let crate::voice::Devices {
            microphones,
            speakers,
            ..
        } = crate::voice::list_devices().unwrap();
        assert!(
            !microphones.is_empty() && !speakers.is_empty(),
            "no devices"
        );
        for microphone in &microphones {
            eprintln!("microphone {:?}: {}", microphone.name, microphone.id);
            let mut input = Input::<i16>::open(
                Some(&microphone.id),
                "Test input",
                RATE,
                1,
                Duration::from_millis(10),
            )
            .unwrap();
            input.read(&mut [0; RATE as usize / 100]).unwrap();
        }
        for speaker in &speakers {
            eprintln!("speakers {:?}: {}", speaker.name, speaker.id);
            let mut output = Output::<i16>::open(
                Some(&speaker.id),
                "Test silence",
                RATE,
                2,
                Some(Duration::from_millis(60)),
            )
            .unwrap();
            output.write(&[0; RATE as usize / 10 * 2]).unwrap();
            output.drain().unwrap();
        }
        let gone = if cfg!(windows) {
            "{0.0.0.00000000}.{00000000-0000-0000-0000-000000000000}"
        } else {
            "name:Unplugged speakers"
        };
        assert!(Output::<i16>::open(Some(gone), "Test", RATE, 2, None).is_err());
    }

    fn tone(at: usize) -> f32 {
        0.25 * (at as f32 * 440.0 * std::f32::consts::TAU / RATE as f32).sin()
    }

    /// Plays a second of a 440 Hz tone on the default speakers.
    fn play_tone() {
        let mut output =
            Output::<f32>::open(None, "Test tone", RATE, 2, Some(Duration::from_millis(60)))
                .unwrap();
        let mut frame = [0f32; RATE as usize / 50 * 2];
        for start in (0..RATE as usize).step_by(frame.len() / 2) {
            for (at, pair) in frame.chunks_exact_mut(2).enumerate() {
                pair.fill(tone(start + at));
            }
            output.write(&frame).unwrap();
        }
        output.drain().unwrap();
    }

    /// [`plays_a_tone`] in the other sample format: UI sounds play i16.
    #[test]
    #[ignore = "plays a tone"]
    fn plays_an_i16_tone() {
        let mut output =
            Output::<i16>::open(None, "Test tone", RATE, 2, Some(Duration::from_millis(60)))
                .unwrap();
        let mut frame = [0i16; RATE as usize / 50 * 2];
        for start in (0..RATE as usize).step_by(frame.len() / 2) {
            for (at, pair) in frame.chunks_exact_mut(2).enumerate() {
                let v = (tone(start + at) * f32::from(i16::MAX)) as i16;
                pair.fill(v);
            }
            output.write(&frame).unwrap();
        }
        output.drain().unwrap();
    }

    /// For [`hears_other_applications`], from another process.
    #[test]
    #[ignore = "plays a tone"]
    fn plays_a_tone() {
        play_tone();
    }

    #[test]
    fn samples_are_their_bytes() {
        let samples = [1i16, -2];
        assert_eq!(
            bytes(&samples),
            [1i16.to_ne_bytes(), (-2i16).to_ne_bytes()].concat()
        );
        let mut floats = [0f32; 2];
        bytes_mut(&mut floats)[..4].copy_from_slice(&0.5f32.to_ne_bytes());
        assert_eq!(floats, [0.5, 0.0]);
    }
}
