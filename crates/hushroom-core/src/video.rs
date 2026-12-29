//! Video files, through native/video.c: MP4, MOV and WebM, with H264, VP8,
//! VP9 or AV1 pictures and AAC, Opus, MP3, Vorbis or FLAC sound. Tenor and
//! Giphy GIFs reach Discord as MP4s, which Hushroom decodes into an animation as
//! it does a GIF's frames; [`crate::video_player`] plays the rest.

#[cfg(all(feature = "cordn", feature = "voice", not(any(target_os = "android", target_os = "ios"))))]
use std::ffi::{c_int, c_uchar, c_uint, c_void};
#[cfg(all(target_os = "android", feature = "cordn", feature = "voice"))]
use std::ffi::{c_char, c_int, c_uchar};
#[cfg(all(target_os = "ios", feature = "cordn", feature = "voice"))]
use std::ffi::{c_int, c_uchar};
use std::io::{Read, Seek};
#[cfg(all(feature = "cordn", feature = "voice", not(any(target_os = "android", target_os = "ios"))))]
use std::io::SeekFrom;

use anyhow::Result;
#[cfg(all(feature = "cordn", feature = "voice"))]
use anyhow::bail;

pub use crate::chat::fit;

#[cfg(all(feature = "cordn", feature = "voice", not(any(target_os = "android", target_os = "ios"))))]
#[repr(C)]
struct Raw {
    _private: [u8; 0],
}

#[cfg(all(feature = "cordn", feature = "voice"))]
#[repr(C)]
#[derive(Default)]
struct Info {
    width: c_int,
    height: c_int,
    duration_ms: i64,
    sample_rate: c_int,
    channels: c_int,
}

#[cfg(all(feature = "cordn", feature = "voice", not(any(target_os = "android", target_os = "ios"))))]
type ReadFn = unsafe extern "C" fn(*mut c_void, *mut u8, c_int) -> c_int;
#[cfg(all(feature = "cordn", feature = "voice", not(any(target_os = "android", target_os = "ios"))))]
type SeekFn = unsafe extern "C" fn(*mut c_void, i64, c_int) -> i64;

#[cfg(all(feature = "cordn", feature = "voice", not(any(target_os = "android", target_os = "ios"))))]
unsafe extern "C" {
    fn hushroom_video_open(
        source: *mut c_void,
        read: ReadFn,
        seek: SeekFn,
        threads: c_uint,
        sound: c_int,
        info: *mut Info,
    ) -> *mut Raw;
    fn hushroom_video_next(video: *mut Raw, time_ms: *mut i64, pictures: c_int) -> c_int;
    fn hushroom_video_picture(
        video: *mut Raw,
        rgba: *mut c_uchar,
        width: c_int,
        height: c_int,
    ) -> c_int;
    fn hushroom_video_sound(
        video: *const Raw,
        frames: *mut c_int,
        rate: *mut c_int,
        channels: *mut c_int,
    ) -> *const f32;
    fn hushroom_video_seek(video: *mut Raw, time_ms: i64) -> c_int;
    fn hushroom_video_free(video: *mut Raw);
}

#[cfg(all(any(target_os = "macos", target_os = "ios"), feature = "cordn", feature = "voice"))]
#[repr(C)]
struct MacOsRaw {
    _private: [u8; 0],
}

#[cfg(all(any(target_os = "macos", target_os = "ios"), feature = "cordn", feature = "voice"))]
unsafe extern "C" {
    fn hushroom_macos_video_open(
        path: *const std::ffi::c_char,
        sound: c_int,
        info: *mut Info,
    ) -> *mut MacOsRaw;
    fn hushroom_macos_video_next(video: *mut MacOsRaw, time_ms: *mut i64, pictures: c_int) -> c_int;
    fn hushroom_macos_video_picture(
        video: *mut MacOsRaw,
        rgba: *mut c_uchar,
        width: c_int,
        height: c_int,
    ) -> c_int;
    fn hushroom_macos_video_sound(
        video: *const MacOsRaw,
        frames: *mut c_int,
        rate: *mut c_int,
        channels: *mut c_int,
    ) -> *const f32;
    fn hushroom_macos_video_seek(video: *mut MacOsRaw, time_ms: i64) -> c_int;
    fn hushroom_macos_video_free(video: *mut MacOsRaw);
}

#[cfg(all(target_os = "android", feature = "cordn", feature = "voice"))]
#[repr(C)]
struct AndroidRaw {
    _private: [u8; 0],
}

#[cfg(all(target_os = "android", feature = "cordn", feature = "voice"))]
unsafe extern "C" {
    fn hushroom_video_android_open(
        path: *const c_char,
        sound: c_int,
        info: *mut Info,
    ) -> *mut AndroidRaw;
    fn hushroom_video_android_next(video: *mut AndroidRaw, time_ms: *mut i64, pictures: c_int)
        -> c_int;
    fn hushroom_video_android_picture(
        video: *mut AndroidRaw,
        rgba: *mut c_uchar,
        width: c_int,
        height: c_int,
    ) -> c_int;
    fn hushroom_video_android_sound(
        video: *const AndroidRaw,
        frames: *mut c_int,
        rate: *mut c_int,
        channels: *mut c_int,
    ) -> *const f32;
    fn hushroom_video_android_seek(video: *mut AndroidRaw, time_ms: i64) -> c_int;
    fn hushroom_video_android_free(video: *mut AndroidRaw);
}

/// FFmpeg's `AVSEEK_SIZE`: asks for the file's size rather than moving.
#[cfg(all(feature = "cordn", feature = "voice", not(any(target_os = "android", target_os = "ios"))))]
const SEEK_SIZE: c_int = 0x10000;

/// video.c's `SOUND_ONLY`: a file's sound, without pictures.
#[cfg(all(feature = "cordn", feature = "voice", not(any(target_os = "android", target_os = "ios"))))]
const SOUND_ONLY: c_int = 2;

/// Whether the bytes start as a video file does: an MP4 or MOV's `ftyp`
/// box, or WebM's EBML header.
pub fn is_video(data: &[u8]) -> bool {
    data.get(4..8) == Some(b"ftyp") || data.starts_with(&[0x1a, 0x45, 0xdf, 0xa3])
}

/// Where a video file is read from: memory, or a file still downloading.
pub trait Source: Read + Seek + Send {
    /// The file's whole size, once it's known.
    fn size(&mut self) -> Option<u64>;
}

impl<T: AsRef<[u8]> + Send> Source for std::io::Cursor<T> {
    fn size(&mut self) -> Option<u64> {
        Some(self.get_ref().as_ref().len() as u64)
    }
}

#[cfg(all(feature = "cordn", feature = "voice", not(any(target_os = "android", target_os = "ios"))))]
unsafe extern "C" fn read_source(source: *mut c_void, buffer: *mut u8, size: c_int) -> c_int {
    // SAFETY: the source is the Video's, alive while FFmpeg reads; the
    // buffer holds `size` bytes.
    let (source, buffer) = unsafe {
        (
            &mut *source.cast::<Box<dyn Source + '_>>(),
            std::slice::from_raw_parts_mut(buffer, size.max(0) as usize),
        )
    };
    match source.read(buffer) {
        Ok(read) => read as c_int,
        Err(error) => {
            tracing::debug!(%error, "stopped reading a video");
            -1
        }
    }
}

#[cfg(all(feature = "cordn", feature = "voice", not(any(target_os = "android", target_os = "ios"))))]
unsafe extern "C" fn seek_source(source: *mut c_void, offset: i64, whence: c_int) -> i64 {
    // SAFETY: as in read_source.
    let source = unsafe { &mut *source.cast::<Box<dyn Source + '_>>() };
    let to = match whence {
        SEEK_SIZE => return source.size().map_or(-1, |size| size as i64),
        0 => SeekFrom::Start(offset.max(0) as u64),
        1 => SeekFrom::Current(offset),
        2 => match source.size() {
            Some(size) => SeekFrom::Start((size as i64 + offset).max(0) as u64),
            None => return -1,
        },
        _ => return -1,
    };
    source.seek(to).map_or(-1, |at| at as i64)
}

/// Decoded sound: interleaved samples, one a channel.
pub struct Sound<'a> {
    pub rate: u32,
    pub channels: usize,
    pub samples: &'a [f32],
}

/// What [`Video::decode`] decoded.
#[derive(Debug, PartialEq, Eq)]
pub enum Next {
    /// A picture, which [`Video::picture`] writes out, showing at this time
    /// in milliseconds, when the file says.
    Picture(Option<u64>),
    /// Sound, which [`Video::sound`] gives, starting at this time.
    Sound(Option<u64>),
    End,
}

enum Backend<'a> {
    #[cfg(all(feature = "cordn", feature = "voice", not(any(target_os = "android", target_os = "ios"))))]
    Ffmpeg {
        raw: *mut Raw,
        /// Boxed twice so FFmpeg holds a thin pointer that stays put.
        _source: Box<Box<dyn Source + 'a>>,
    },
    #[cfg(all(any(target_os = "macos", target_os = "ios"), feature = "cordn", feature = "voice"))]
    MacOs(
        *mut MacOsRaw,
        std::marker::PhantomData<&'a ()>,
    ),
    #[cfg(all(target_os = "android", feature = "cordn", feature = "voice"))]
    Android(
        *mut AndroidRaw,
        std::marker::PhantomData<&'a ()>,
    ),
    #[cfg(not(all(feature = "cordn", feature = "voice")))]
    #[allow(dead_code)]
    Unsupported(std::convert::Infallible, std::marker::PhantomData<&'a ()>),
}

/// A video file being decoded.
pub struct Video<'a> {
    backend: Backend<'a>,
    pub width: u32,
    pub height: u32,
    /// How long it plays, when the file says.
    pub duration_ms: Option<u64>,
    /// Its sound's sample rate and channels, when it has sound and Hushroom was
    /// asked for it.
    pub sound: Option<(u32, usize)>,
}

// SAFETY: the decoders keep no thread-local state; one thread uses a video at
// a time, and its source is Send.
unsafe impl Send for Video<'_> {}

impl<'a> Video<'a> {
    /// Opens the file's first video, when it has one Hushroom can decode, and
    /// with `sound`, its sound.
    pub fn open(source: impl Source + 'a, sound: bool) -> Option<Self> {
        #[cfg(all(feature = "cordn", feature = "voice", not(any(target_os = "android", target_os = "ios"))))]
        {
            let threads = std::thread::available_parallelism().map_or(1, |cores| cores.get().min(4));
            Self::open_with(source, sound, threads)
        }
        #[cfg(not(all(feature = "cordn", feature = "voice", not(any(target_os = "android", target_os = "ios")))))]
        {
            let _ = (source, sound);
            None
        }
    }

    /// Opens a local video file via the platform's decoders (macOS
    /// AVFoundation, Android MediaCodec) when the streaming source path can't:
    /// codecs libwebrtc's open-source FFmpeg lacks, or no streaming decoder at
    /// all.
    #[cfg(any(target_os = "macos", target_os = "android", target_os = "ios"))]
    pub fn open_path(path: &std::path::Path, sound: bool) -> Option<Self> {
        #[cfg(all(feature = "cordn", feature = "voice"))]
        {
            #[cfg(any(target_os = "macos", target_os = "ios"))]
            {
                use std::os::unix::ffi::OsStrExt;
                let c_path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
                let mut info = Info::default();
                // SAFETY: c_path is NUL-terminated and info is valid for writes.
                let raw = unsafe {
                    hushroom_macos_video_open(c_path.as_ptr(), c_int::from(sound), &mut info)
                };
                if raw.is_null() {
                    return None;
                }
                Some(Self {
                    backend: Backend::MacOs(raw, std::marker::PhantomData),
                    width: u32::try_from(info.width).unwrap_or(0),
                    height: u32::try_from(info.height).unwrap_or(0),
                    duration_ms: u64::try_from(info.duration_ms).ok(),
                    sound: (info.sample_rate > 0 && info.channels > 0)
                        .then_some((info.sample_rate as u32, info.channels as usize)),
                })
            }
            #[cfg(target_os = "android")]
            {
                use std::os::unix::ffi::OsStrExt;
                let c_path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
                let mut info = Info::default();
                // SAFETY: c_path is NUL-terminated and info is valid for writes.
                let raw = unsafe {
                    hushroom_video_android_open(c_path.as_ptr(), c_int::from(sound), &mut info)
                };
                if raw.is_null() {
                    return None;
                }
                Some(Self {
                    backend: Backend::Android(raw, std::marker::PhantomData),
                    width: u32::try_from(info.width).unwrap_or(0),
                    height: u32::try_from(info.height).unwrap_or(0),
                    duration_ms: u64::try_from(info.duration_ms).ok(),
                    sound: (info.sample_rate > 0 && info.channels > 0)
                        .then_some((info.sample_rate as u32, info.channels as usize)),
                })
            }
        }
        #[cfg(not(all(feature = "cordn", feature = "voice")))]
        {
            let _ = (path, sound);
            None
        }
    }

    /// Opens only the sound of a file, which needn't have pictures, such as
    /// an MP3 or an Ogg file; [`Self::decode_sound`] decodes it.
    pub fn open_sound(source: impl Source + 'a) -> Option<Self> {
        #[cfg(all(feature = "cordn", feature = "voice", not(any(target_os = "android", target_os = "ios"))))]
        {
            Self::open_as(source, SOUND_ONLY, 1)
        }
        #[cfg(not(all(feature = "cordn", feature = "voice", not(any(target_os = "android", target_os = "ios")))))]
        {
            let _ = source;
            None
        }
    }

    /// As [`Self::open`], decoding on up to `threads` threads.
    #[cfg(all(feature = "cordn", feature = "voice", not(any(target_os = "android", target_os = "ios"))))]
    fn open_with(source: impl Source + 'a, sound: bool, threads: usize) -> Option<Self> {
        Self::open_as(source, c_int::from(sound), threads)
    }

    /// Opens what `sound` asks for, as video.c's `hushroom_video_open` takes it.
    #[cfg(all(feature = "cordn", feature = "voice", not(any(target_os = "android", target_os = "ios"))))]
    fn open_as(source: impl Source + 'a, sound: c_int, threads: usize) -> Option<Self> {
        let mut source: Box<Box<dyn Source + 'a>> = Box::new(Box::new(source));
        let mut info = Info::default();
        // SAFETY: the source stays boxed in the video for as long as FFmpeg reads it.
        let raw = unsafe {
            hushroom_video_open(
                (&mut *source as *mut Box<dyn Source + 'a>).cast(),
                read_source,
                seek_source,
                threads as c_uint,
                sound,
                &mut info,
            )
        };
        if raw.is_null() {
            return None;
        }
        Some(Self {
            backend: Backend::Ffmpeg {
                raw,
                _source: source,
            },
            width: info.width as u32,
            height: info.height as u32,
            duration_ms: u64::try_from(info.duration_ms).ok(),
            sound: (info.sample_rate > 0 && info.channels > 0)
                .then_some((info.sample_rate as u32, info.channels as usize)),
        })
    }

    /// Decodes up to the next picture or sound, in the order the file has them.
    /// A file opened for its sound alone gives only its sound, then the end.
    pub fn decode(&mut self) -> Result<Next> {
        self.next(true).map(|next| next.unwrap_or(Next::End))
    }

    /// Decodes up to the next sound, reading past pictures and keeping them
    /// for [`Self::decode`]: in a file, sound can trail the pictures it plays
    /// with by a second. None at the end of the sound, or when no more
    /// pictures can be kept.
    pub fn decode_sound(&mut self) -> Result<Option<Option<u64>>> {
        Ok(self.next(false)?.map(|next| match next {
            Next::Sound(time) => time,
            _ => unreachable!("only sound comes"),
        }))
    }

    fn next(&mut self, pictures: bool) -> Result<Option<Next>> {
        #[cfg(all(feature = "cordn", feature = "voice"))]
        {
            let mut time_ms = -1;
            // SAFETY: the backend pointer is live for the lifetime of self.
            let got = match self.backend {
                #[cfg(not(any(target_os = "android", target_os = "ios")))]
                Backend::Ffmpeg { raw, .. } => unsafe {
                    hushroom_video_next(raw, &mut time_ms, c_int::from(pictures))
                },
                #[cfg(any(target_os = "macos", target_os = "ios"))]
                Backend::MacOs(raw, ..) => unsafe {
                    hushroom_macos_video_next(raw, &mut time_ms, c_int::from(pictures))
                },
                #[cfg(target_os = "android")]
                Backend::Android(raw, ..) => unsafe {
                    hushroom_video_android_next(raw, &mut time_ms, c_int::from(pictures))
                },
            };
            let time = u64::try_from(time_ms).ok();
            match got {
                1 => Ok(Some(Next::Picture(time))),
                2 => Ok(Some(Next::Sound(time))),
                0 => Ok(Some(Next::End)),
                3 => Ok(None),
                -2 => bail!("the video's pictures are in a format Hushroom doesn't show"),
                _ => bail!("could not decode the video ({got})"),
            }
        }
        #[cfg(not(all(feature = "cordn", feature = "voice")))]
        {
            let _ = pictures;
            match self.backend {
                Backend::Unsupported(never, _) => match never {},
            }
        }
    }

    /// Writes the picture [`Self::decode`] gave last into `rgba` at `width` by
    /// `height`.
    pub fn picture(&mut self, rgba: &mut [u8], width: u32, height: u32) -> Result<()> {
        #[cfg(all(feature = "cordn", feature = "voice"))]
        {
            if rgba.len() < width as usize * height as usize * 4 || width == 0 || height == 0 {
                bail!(
                    "a {width}×{height} picture doesn't fit {} bytes",
                    rgba.len()
                );
            }
            // SAFETY: rgba holds `height` rows of `width * 4` bytes.
            let done = match self.backend {
                #[cfg(not(any(target_os = "android", target_os = "ios")))]
                Backend::Ffmpeg { raw, .. } => unsafe {
                    hushroom_video_picture(raw, rgba.as_mut_ptr(), width as c_int, height as c_int)
                },
                #[cfg(any(target_os = "macos", target_os = "ios"))]
                Backend::MacOs(raw, ..) => unsafe {
                    hushroom_macos_video_picture(raw, rgba.as_mut_ptr(), width as c_int, height as c_int)
                },
                #[cfg(target_os = "android")]
                Backend::Android(raw, ..) => unsafe {
                    hushroom_video_android_picture(
                        raw,
                        rgba.as_mut_ptr(),
                        width as c_int,
                        height as c_int,
                    )
                },
            };
            if done < 0 {
                bail!("could not convert the video's picture");
            }
            Ok(())
        }
        #[cfg(not(all(feature = "cordn", feature = "voice")))]
        {
            let _ = (rgba, width, height);
            match self.backend {
                Backend::Unsupported(never, _) => match never {},
            }
        }
    }

    /// The sound [`Self::decode`] gave last. Its rate and channels can
    /// differ from what the file said when it opened.
    pub fn sound(&self) -> Sound<'_> {
        #[cfg(all(feature = "cordn", feature = "voice"))]
        {
            let (mut frames, mut rate, mut channels) = (0, 0, 0);
            // SAFETY: the samples stay in the video until the next call on it,
            // which borrowing self forbids meanwhile, and hold `frames` of
            // `channels` each.
            unsafe {
                let samples = match self.backend {
                    #[cfg(not(any(target_os = "android", target_os = "ios")))]
                    Backend::Ffmpeg { raw, .. } => {
                        hushroom_video_sound(raw, &mut frames, &mut rate, &mut channels)
                    }
                    #[cfg(any(target_os = "macos", target_os = "ios"))]
                    Backend::MacOs(raw, ..) => {
                        hushroom_macos_video_sound(raw, &mut frames, &mut rate, &mut channels)
                    }
                    #[cfg(target_os = "android")]
                    Backend::Android(raw, ..) => {
                        hushroom_video_android_sound(raw, &mut frames, &mut rate, &mut channels)
                    }
                };
                if samples.is_null() || frames <= 0 || rate <= 0 || channels <= 0 {
                    return Sound {
                        rate: 0,
                        channels: 0,
                        samples: &[],
                    };
                }
                Sound {
                    rate: rate as u32,
                    channels: channels as usize,
                    samples: std::slice::from_raw_parts(samples, frames as usize * channels as usize),
                }
            }
        }
        #[cfg(not(all(feature = "cordn", feature = "voice")))]
        match self.backend {
            Backend::Unsupported(never, _) => match never {},
        }
    }

    /// Moves to the last keyframe at or before `time_ms`; what comes before
    /// that time is for the caller to skip.
    pub fn seek(&mut self, time_ms: u64) -> Result<()> {
        #[cfg(all(feature = "cordn", feature = "voice"))]
        {
            // SAFETY: the backend pointer is live for the lifetime of self.
            let rc = match self.backend {
                #[cfg(not(any(target_os = "android", target_os = "ios")))]
                Backend::Ffmpeg { raw, .. } => unsafe { hushroom_video_seek(raw, time_ms as i64) },
                #[cfg(any(target_os = "macos", target_os = "ios"))]
                Backend::MacOs(raw, ..) => unsafe { hushroom_macos_video_seek(raw, time_ms as i64) },
                #[cfg(target_os = "android")]
                Backend::Android(raw, ..) => unsafe {
                    hushroom_video_android_seek(raw, time_ms as i64)
                },
            };
            if rc < 0 {
                bail!("could not move to {time_ms} ms in the video");
            }
            Ok(())
        }
        #[cfg(not(all(feature = "cordn", feature = "voice")))]
        {
            let _ = time_ms;
            match self.backend {
                Backend::Unsupported(never, _) => match never {},
            }
        }
    }
}

impl Drop for Video<'_> {
    fn drop(&mut self) {
        // SAFETY: each backend pointer is freed once, before its source.
        match self.backend {
            #[cfg(all(feature = "cordn", feature = "voice", not(any(target_os = "android", target_os = "ios"))))]
            Backend::Ffmpeg { raw, .. } => unsafe { hushroom_video_free(raw) },
            #[cfg(all(any(target_os = "macos", target_os = "ios"), feature = "cordn", feature = "voice"))]
            Backend::MacOs(raw, ..) => unsafe { hushroom_macos_video_free(raw) },
            #[cfg(all(target_os = "android", feature = "cordn", feature = "voice"))]
            Backend::Android(raw, ..) => unsafe { hushroom_video_android_free(raw) },
            #[cfg(not(all(feature = "cordn", feature = "voice")))]
            Backend::Unsupported(never, _) => match never {},
        }
    }
}

#[cfg(all(test, any(target_os = "macos", target_os = "ios"), feature = "cordn", feature = "voice"))]
mod macos_tests {
    use super::*;

    #[test]
    fn avfoundation_decodes_h264_aac_mp4_with_rgba_order_and_seek() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("red-h264-aac.mp4");
        let status = std::process::Command::new("ffmpeg")
            .args([
                "-y",
                "-f",
                "lavfi",
                "-i",
                "color=c=red:s=64x64:d=1:r=25",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=1",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                "-shortest",
            ])
            .arg(&path)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        let Ok(status) = status else {
            return;
        };
        assert!(status.success(), "ffmpeg failed to create test mp4");

        let mut video = Video::open_path(&path, true).expect("AVFoundation should open H.264 MP4");
        assert_eq!((video.width, video.height), (64, 64));
        assert!(video.duration_ms.is_some_and(|ms| (800..=1200).contains(&ms)));
        assert_eq!(video.sound, Some((48_000, 2)));

        let (mut pictures, mut audio_frames) = (0usize, 0usize);
        let mut checked_pixels = false;
        loop {
            match video.decode().unwrap() {
                Next::Picture(_) => {
                    pictures += 1;
                    if !checked_pixels {
                        // Native size RGBA check: pure red must have R high, G/B low, A=255.
                        let mut rgba = vec![0u8; 64 * 64 * 4];
                        video.picture(&mut rgba, 64, 64).unwrap();
                        let center = (32 * 64 + 32) * 4;
                        assert!(rgba[center] > 200, "R={}", rgba[center]);
                        assert!(rgba[center + 1] < 40, "G={}", rgba[center + 1]);
                        assert!(rgba[center + 2] < 40, "B={}", rgba[center + 2]);
                        assert_eq!(rgba[center + 3], 255, "A={}", rgba[center + 3]);

                        // Scaled down RGBA check.
                        let mut small = vec![0u8; 32 * 32 * 4];
                        video.picture(&mut small, 32, 32).unwrap();
                        let sc = (16 * 32 + 16) * 4;
                        assert!(small[sc] > 200 && small[sc + 2] < 40 && small[sc + 3] == 255);
                        checked_pixels = true;
                    }
                }
                Next::Sound(_) => {
                    let s = video.sound();
                    assert_eq!((s.rate, s.channels), (48_000, 2));
                    audio_frames += s.samples.len() / s.channels;
                }
                Next::End => break,
            }
        }
        assert!(pictures >= 20, "decoded {pictures} pictures");
        assert!(audio_frames >= 40_000, "decoded {audio_frames} audio frames");

        // Seek back to start and decode again.
        video.seek(0).unwrap();
        let mut again = 0usize;
        while let Ok(next) = video.decode() {
            match next {
                Next::Picture(_) => again += 1,
                Next::Sound(_) => {}
                Next::End => break,
            }
        }
        assert_eq!(again, pictures);
    }
}
