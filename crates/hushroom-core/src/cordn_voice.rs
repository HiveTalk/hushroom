//! Cordn E2EE Voice & Video Calls over Hushwire + LiveKit (`docs/calls.md`).
//!
//! Supports both VOIP audio and camera video in the same call:
//! - Discovers or announces a `kind 30312` call inside the MLS group
//! - Derives the MLS `e2ee-call` exporter, HKDF `frame_key` (64 lowercase hex), `key_index = epoch mod 16`,
//!   HMAC-SHA256 participant pseudonyms, and throwaway NIP-98 (`kind 27235`) signer
//! - Exchanges a NIP-98 signed request with Hushwire (`POST {service}/api/get-token`) for a LiveKit JWT + URL
//! - Connects `livekit::Room` with `KeyProvider::with_shared_key` (PBKDF2, `ratchet_window_size = 0`,
//!   `failure_tolerance = -1`, `key_ring_size = 16`), re-keying automatically across MLS epoch commits
//! - Publishes and receives encrypted microphone audio (`LocalAudioTrack`) and camera video (`LocalVideoTrack` / `RemoteVideoTrack`).

use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::{
        Arc, RwLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use futures_util::StreamExt;
use livekit::{
    PlatformAudio, Room, RoomEvent, RoomOptions,
    e2ee::{
        E2eeOptions, EncryptionType,
        key_provider::{KeyDerivationAlgorithm, KeyProvider, KeyProviderOptions},
    },
    options::{TrackPublishOptions, VideoCodec, VideoEncoding},
    prelude::{
        LocalAudioTrack, LocalTrack, LocalVideoTrack, RemoteTrack, RemoteVideoTrack, TrackSid,
        TrackSource,
    },
    rtc_engine::lk_runtime::LkRuntime,
    webrtc::{
        native::{frame_cryptor::EncryptionState, yuv_helper},
        peer_connection_factory::native::PeerConnectionFactoryExt,
        stats::RtcStats,
        video_frame::{I420Buffer, VideoBuffer, VideoFrame, VideoRotation},
        video_source::{RtcVideoSource, VideoResolution, native::NativeVideoSource},
        video_stream::native::NativeVideoStream,
    },
};
use tokio::{
    sync::{Notify, mpsc, watch},
    task::JoinHandle,
    time::{Instant, MissedTickBehavior},
};
use hushroom_cordn::{
    calls::{
        AudioCounters, CallAnnouncement, CallKeys, DecryptWatch,
        FAILURE_TOLERANCE, KEY_RING_SLOTS, RATCHET_WINDOW_SIZE, VideoCounters,
        request_hushwire_token,
    },
    nostr::{bech32::encode_npub, relay::now_unix_secs},
    runtime::{AccountRuntime, RuntimeEvent},
};

use crate::{
    camera::{self, Camera, Opening},
    picture::{Feed, I420},
    cordn_chat::parse_room,
    voice::{
        CameraPhase, Chosen, Command, Link, LinkStats, Participant, Phase, Quality, Resolution,
        ShareSource, State, StreamCodec, StreamQuality, StreamStats, Watching as WatchedStream,
        audio, collect_devices, device_id,
    },
};

type Source = cxx::SharedPtr<webrtc_sys::video_track::ffi::VideoTrackSource>;

fn short_id(value: &str) -> &str {
    let end = value
        .char_indices()
        .nth(8)
        .map_or(value.len(), |(idx, _)| idx);
    &value[..end]
}

fn call_relay_override() -> Option<String> {
    std::env::var("HUSHROOM_CALL_RELAY")
        .or_else(|_| std::env::var("YAPFAST_CALL_RELAY"))
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

#[cfg(windows)]
mod win32_msg {
    use core::ffi::c_void;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    struct Msg {
        hwnd: *mut c_void,
        message: u32,
        w_param: usize,
        l_param: isize,
        time: u32,
        pt: Point,
        l_private: u32,
    }

    const PM_REMOVE: u32 = 0x0001;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn PeekMessageW(
            lp_msg: *mut Msg,
            hwnd: *mut c_void,
            w_msg_filter_min: u32,
            w_msg_filter_max: u32,
            w_remove_msg: u32,
        ) -> i32;
        fn TranslateMessage(lp_msg: *const Msg) -> i32;
        fn DispatchMessageW(lp_msg: *const Msg) -> isize;
    }

    /// Drains any pending thread window/COM messages so WGC/DXGI callbacks on
    /// the dedicated screen-capture thread cannot stall waiting on a message pump.
    pub fn pump_pending() {
        let mut msg = Msg {
            hwnd: core::ptr::null_mut(),
            message: 0,
            w_param: 0,
            l_param: 0,
            time: 0,
            pt: Point { x: 0, y: 0 },
            l_private: 0,
        };
        // SAFETY: thread-local queue message structs are initialized and dispatched in-thread.
        unsafe {
            while PeekMessageW(&mut msg, core::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

/// Local camera filming state for a Cordn LiveKit call.
struct Filming {
    pub feed: Feed,
    source: Source,
    track: LocalVideoTrack,
    camera: Option<Camera>,
    published: bool,
    armed: Arc<AtomicBool>,
    started: Instant,
}

impl Filming {
    fn new() -> Result<Self> {
        let video = NativeVideoSource::new(
            VideoResolution {
                width: camera::WIDTH,
                height: camera::HEIGHT,
            },
            false,
        );
        video.capture_frame(&VideoFrame {
            rotation: VideoRotation::VideoRotation0,
            timestamp_us: 0,
            frame_metadata: None,
            buffer: I420Buffer::new(2, 2),
        });
        let source = webrtc_sys::video_track::ffi::last_video_track_source();
        ensure!(!source.is_null(), "Could not start your camera's video.");
        let track =
            LocalVideoTrack::create_video_track("Hushroom camera", RtcVideoSource::Native(video));
        Ok(Self {
            feed: Feed::new(),
            source,
            track,
            camera: None,
            published: false,
            armed: Arc::new(AtomicBool::new(false)),
            started: Instant::now(),
        })
    }

    fn open(&mut self, id: Option<&str>) -> impl Future<Output = Result<Camera>> + use<> {
        Camera::start(self.camera.take(), id.map(str::to_owned), self.sink())
    }

    async fn opened(&mut self, room: &Room, key_index: i32, camera: Camera) -> Result<()> {
        self.camera = Some(camera);
        if self.published {
            reassert_key_index(room, key_index);
            self.track.unmute();
            self.armed.store(true, Ordering::Release);
            tracing::info!(key_index, "resumed published LiveKit camera track");
            return Ok(());
        }
        let publication = room
            .local_participant()
            .publish_track(
                LocalTrack::Video(self.track.clone()),
                TrackPublishOptions {
                    source: TrackSource::Camera,
                    simulcast: false,
                    ..Default::default()
                },
            )
            .await
            .context("Could not publish your camera video. Check your connection and retry.")?;
        self.published = true;
        reassert_key_index(room, key_index);
        self.armed.store(true, Ordering::Release);
        tracing::info!(
            sid = %publication.sid(),
            key_index,
            "published local LiveKit camera track"
        );
        Ok(())
    }

    fn pause(&mut self) {
        self.armed.store(false, Ordering::Release);
        self.track.mute();
        self.camera = None;
        self.feed.release();
        self.source.release_buffers();
    }

    fn sink(&self) -> camera::Sink {
        let mut view = self.feed.mirrored_sink();
        let (source, armed, started) =
            (self.source.clone(), self.armed.clone(), self.started);
        Box::new(move |picture: &I420<'_>| {
            view(picture);
            if !armed.load(Ordering::Acquire) {
                return;
            }
            let [stride_y, stride_u, stride_v] = picture.strides.map(|stride| stride as i32);
            // SAFETY: the planes hold the picture's rows at these strides, and the source copies them before returning.
            unsafe {
                source.capture_i420(
                    picture.y.as_ptr(),
                    stride_y,
                    picture.u.as_ptr(),
                    stride_u,
                    picture.v.as_ptr(),
                    stride_v,
                    picture.width as i32,
                    picture.height as i32,
                    started.elapsed().as_micros() as i64,
                );
            }
        })
    }
}

/// Remote camera and screen-share feeds subscribed in the call, keyed by `(identity, is_screenshare)`.
#[derive(Default)]
struct Watching {
    feeds: HashMap<(String, bool), (Feed, JoinHandle<()>)>,
    pub shown: Arc<Notify>,
}

impl Watching {
    fn subscribed(
        &mut self,
        identity: String,
        is_screen: bool,
        track_sid: &TrackSid,
        track: &RemoteVideoTrack,
    ) {
        let feed = Feed::watched(self.shown.clone());
        let mut sink = feed.sink();
        let mut frames = NativeVideoStream::new(track.rtc_track());
        let peer_log = short_id(&identity).to_owned();
        let sid_log = track_sid.to_string();
        tracing::info!(
            peer = %peer_log,
            is_screen,
            sid = %sid_log,
            "subscribed to remote LiveKit video track"
        );
        let receiving = tokio::spawn(async move {
            let started = Instant::now();
            let mut last_dims: Option<(u32, u32)> = None;
            let mut warned_stall = false;
            loop {
                let maybe_frame = if last_dims.is_none() && !warned_stall {
                    let deadline = tokio::time::sleep(Duration::from_secs(5));
                    tokio::pin!(deadline);
                    tokio::select! {
                        frame = frames.next() => Some(frame),
                        _ = &mut deadline => {
                            warned_stall = true;
                            tracing::warn!(
                                peer = %peer_log,
                                is_screen,
                                sid = %sid_log,
                                elapsed_ms = started.elapsed().as_millis(),
                                "no decoded video frames arrived within 5s of TrackSubscribed (check E2EE key/slot or sender)"
                            );
                            None
                        }
                    }
                } else {
                    Some(frames.next().await)
                };
                let Some(next) = maybe_frame else {
                    continue;
                };
                let Some(frame) = next else {
                    break;
                };
                let buffer = frame.buffer.to_i420();
                let dims = (buffer.width(), buffer.height());
                if last_dims != Some(dims) {
                    if last_dims.is_none() {
                        tracing::info!(
                            peer = %peer_log,
                            is_screen,
                            sid = %sid_log,
                            width = dims.0,
                            height = dims.1,
                            elapsed_ms = started.elapsed().as_millis(),
                            "decoded first remote video frame"
                        );
                    } else {
                        tracing::debug!(
                            peer = %peer_log,
                            is_screen,
                            sid = %sid_log,
                            width = dims.0,
                            height = dims.1,
                            "remote video resolution changed"
                        );
                    }
                    last_dims = Some(dims);
                }
                let (y, u, v) = buffer.data();
                let (stride_y, stride_u, stride_v) = buffer.strides();
                sink(&I420 {
                    width: dims.0,
                    height: dims.1,
                    y,
                    u,
                    v,
                    strides: [stride_y, stride_u, stride_v],
                });
            }
        });
        if let Some((_, old)) = self.feeds.insert((identity, is_screen), (feed, receiving)) {
            old.abort();
        }
    }

    fn unsubscribed(&mut self, identity: &str, is_screen: bool) {
        if let Some((feed, receiving)) = self.feeds.remove(&(identity.to_owned(), is_screen)) {
            receiving.abort();
            feed.release();
        }
    }

    fn feed(&self, identity: &str, is_screen: bool) -> Option<&Feed> {
        self.feeds
            .get(&(identity.to_owned(), is_screen))
            .map(|(feed, _)| feed)
    }
}

impl Drop for Watching {
    fn drop(&mut self) {
        for (_, receiving) in self.feeds.values() {
            receiving.abort();
        }
    }
}

/// Active native desktop/window screen share published to LiveKit.
struct ScreenSharing {
    pub feed: Feed,
    pub track_sid: TrackSid,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl ScreenSharing {
    #[cfg(any(target_os = "linux", windows, target_os = "macos"))]
    async fn start(
        room: &Room,
        quality: StreamQuality,
        key_index: i32,
        link_state: Arc<RwLock<LinkStats>>,
    ) -> Result<Self> {
        use livekit::webrtc::desktop_capturer::{
            CaptureError, DesktopCaptureSourceType, DesktopCapturer, DesktopCapturerOptions,
        };

        let (max_w, max_h) = match quality.resolution {
            Resolution::P720 => (1280u32, 720u32),
            Resolution::P1080 => (1920u32, 1080u32),
            Resolution::Source => (3840u32, 2160u32),
        };
        let fps = quality.fps.clamp(15, 60);
        let (lk_codec, codec_label) = match quality.codec {
            StreamCodec::Vp8 => (VideoCodec::VP8, "VP8"),
            StreamCodec::H264 => (VideoCodec::H264, "H264"),
            StreamCodec::Vp9 => (VideoCodec::VP9, "VP9"),
        };
        let target_kbps = if quality.max_bitrate_kbps > 0 {
            quality.max_bitrate_kbps
        } else {
            15_000
        };

        let video_source = NativeVideoSource::new(
            VideoResolution {
                width: max_w,
                height: max_h,
            },
            true,
        );
        let track =
            LocalVideoTrack::create_video_track("Hushroom screen", RtcVideoSource::Native(video_source.clone()));
        let publication = room
            .local_participant()
            .publish_track(
                LocalTrack::Video(track),
                TrackPublishOptions {
                    source: TrackSource::Screenshare,
                    video_codec: lk_codec,
                    video_encoding: Some(VideoEncoding {
                        max_bitrate: u64::from(target_kbps) * 1_000,
                        max_framerate: f64::from(fps),
                    }),
                    simulcast: false,
                    ..Default::default()
                },
            )
            .await
            .context("Could not publish screen share track to LiveKit.")?;
        reassert_key_index(room, key_index);
        tracing::info!(
            sid = %publication.sid(),
            key_index,
            ?quality.resolution,
            fps,
            codec = codec_label,
            target_kbps,
            high_quality = quality.high_quality,
            "started Hushroom LiveKit screen share"
        );

        let feed = Feed::new();
        let feed_cb = feed.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = stop.clone();
        let permanent_err = Arc::new(AtomicBool::new(false));
        let permanent_err_cb = permanent_err.clone();

        let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Result<()>>(1);
        let thread = std::thread::Builder::new()
            .name("hushroom-screenshare".into())
            .spawn(move || {
                #[cfg(windows)]
                struct ComGuard(bool);
                #[cfg(windows)]
                impl Drop for ComGuard {
                    fn drop(&mut self) {
                        if self.0 {
                            // SAFETY: matches this thread's CoInitializeEx below.
                            unsafe { windows::Win32::System::Com::CoUninitialize() };
                        }
                    }
                }
                #[cfg(windows)]
                let _com_guard = ComGuard(
                    // SAFETY: initializing MTA on this dedicated capture worker thread.
                    unsafe {
                        windows::Win32::System::Com::CoInitializeEx(
                            None,
                            windows::Win32::System::Com::COINIT_MULTITHREADED,
                        )
                    }
                    .is_ok(),
                );

                let kind = match quality.source {
                    Some(ShareSource::Window(_)) => DesktopCaptureSourceType::Window,
                    _ => DesktopCaptureSourceType::Screen,
                };
                let mut opts = DesktopCapturerOptions::new(kind);
                opts.set_include_cursor(quality.include_cursor);
                let Some(mut capturer) = DesktopCapturer::new(opts) else {
                    let _ = ready_tx.send(Err(anyhow::anyhow!(
                        "Screen capture is unavailable on this desktop session."
                    )));
                    return;
                };
                let listed = capturer.get_source_list();
                let mut fell_back_to_primary = false;
                let picked_idx = match quality.source {
                    // Display ids are not stable across sessions (they shift
                    // with display renegotiation and reboots), so a persisted
                    // screen id often misses the current enumeration. With no
                    // exact match, fall back to the first display rather than
                    // failing the share outright.
                    Some(ShareSource::Screen(id)) => listed.iter().position(|s| s.id() == id).or_else(|| {
                        if listed.is_empty() {
                            None
                        } else {
                            fell_back_to_primary = true;
                            Some(0)
                        }
                    }),
                    Some(ShareSource::Window(id)) => listed.iter().position(|s| s.id() == id),
                    None => (!listed.is_empty()).then_some(0),
                };
                let Some(capture_source) = picked_idx.and_then(|idx| listed.into_iter().nth(idx))
                else {
                    let _ = ready_tx.send(Err(anyhow::anyhow!(
                        "Selected screen or window is no longer available."
                    )));
                    return;
                };
                if fell_back_to_primary {
                    tracing::info!(
                        selected_id = capture_source.id(),
                        ?kind,
                        "persisted screen id shifted; falling back to primary display"
                    );
                } else {
                    tracing::debug!(
                        selected_id = capture_source.id(),
                        ?kind,
                        "opened screen share capture source"
                    );
                }

                let _ = ready_tx.send(Ok(()));
                let started = std::time::Instant::now();
                let mut feed_sink = feed_cb.bgra_sink();
                let link_for_cb = link_state.clone();
                let vid_for_cb = video_source.clone();
                let frame_count = Arc::new(std::sync::atomic::AtomicU64::new(0));
                let temp_errors = Arc::new(std::sync::atomic::AtomicU64::new(0));
                let frame_count_cb = frame_count.clone();
                let temp_errors_cb = temp_errors.clone();

                capturer.start_capture(Some(capture_source), move |result| {
                    let frame = match result {
                        Ok(frame) => frame,
                        Err(CaptureError::Permanent) => {
                            permanent_err_cb.store(true, Ordering::Release);
                            return;
                        }
                        Err(CaptureError::Temporary) => {
                            temp_errors_cb.fetch_add(1, Ordering::Relaxed);
                            return;
                        }
                    };
                    let raw_w = frame.width().max(2) as u32;
                    let raw_h = frame.height().max(2) as u32;
                    // WebRTC I420 chroma planes and hardware/VP8 encoders require even frame dimensions.
                    let src_w = (raw_w & !1).max(2);
                    let src_h = (raw_h & !1).max(2);
                    let stride = frame.stride();
                    let min_stride = src_w.saturating_mul(4);
                    let data = frame.data();
                    if stride < min_stride
                        || data.len() < (stride as usize).saturating_mul(src_h as usize)
                    {
                        return;
                    }
                    // Render crisp 4:4:4 box-filtered local preview directly from raw capture BGRA.
                    feed_sink(data, stride, src_w, src_h);

                    let (out_w, out_h) = crate::picture::fit(src_w, src_h, (max_w, max_h));
                    let mut i420 = I420Buffer::new(src_w, src_h);
                    let (y_s, u_s, v_s) = i420.strides();
                    let (y_d, u_d, v_d) = i420.data_mut();
                    yuv_helper::argb_to_i420(
                        data,
                        stride,
                        y_d,
                        y_s,
                        u_d,
                        u_s,
                        v_d,
                        v_s,
                        src_w as i32,
                        src_h as i32,
                    );
                    let scaled = if (out_w, out_h) != (src_w, src_h) {
                        i420.scale(out_w as i32, out_h as i32)
                    } else {
                        i420
                    };
                    let (w, h) = (scaled.width(), scaled.height());
                    if frame_count_cb.fetch_add(1, Ordering::Relaxed) == 0 {
                        tracing::info!(
                            src_w,
                            src_h,
                            out_w = w,
                            out_h = h,
                            codec = codec_label,
                            fps,
                            elapsed_ms = started.elapsed().as_millis(),
                            "captured first screen share frame"
                        );
                    }
                    if let Ok(mut ls) = link_for_cb.write() {
                        let prev = ls.stream.as_ref();
                        ls.stream = Some(StreamStats {
                            engine: "WebRTC".to_owned(),
                            codec: format!("{codec_label} / MLS E2EE"),
                            width: w,
                            height: h,
                            fps,
                            target_kbps,
                            sent_kbps: prev.map_or(0, |s| s.sent_kbps),
                            keyframe_requests: prev.map_or(0, |s| s.keyframe_requests),
                            resent: prev.map_or(0, |s| s.resent),
                        });
                    }
                    vid_for_cb.capture_frame(&VideoFrame {
                        rotation: VideoRotation::VideoRotation0,
                        timestamp_us: started.elapsed().as_micros() as i64,
                        frame_metadata: None,
                        buffer: scaled,
                    });
                });

                let interval = Duration::from_millis((1000 / fps.max(1)).into());
                let mut warned_no_frames = false;
                while !stop_thread.load(Ordering::Relaxed) {
                    if permanent_err.load(Ordering::Acquire) {
                        tracing::warn!("screen share capture ended: selected screen or window closed");
                        break;
                    }
                    #[cfg(windows)]
                    win32_msg::pump_pending();
                    capturer.capture_frame();
                    if !warned_no_frames
                        && started.elapsed() >= Duration::from_secs(3)
                        && frame_count.load(Ordering::Relaxed) == 0
                    {
                        warned_no_frames = true;
                        tracing::warn!(
                            temp_errors = temp_errors.load(Ordering::Relaxed),
                            elapsed_ms = started.elapsed().as_millis(),
                            "screen share produced 0 captured frames after 3s"
                        );
                    }
                    std::thread::sleep(interval);
                }
            })
            .context("Could not spawn screen share worker thread.")?;

        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                feed,
                track_sid: publication.sid(),
                stop,
                thread: Some(thread),
            }),
            Ok(Err(err)) => {
                stop.store(true, Ordering::Release);
                let _ = thread.join();
                let _ = room.local_participant().unpublish_track(&publication.sid()).await;
                Err(err)
            }
            Err(_) => {
                stop.store(true, Ordering::Release);
                let _ = thread.join();
                let _ = room.local_participant().unpublish_track(&publication.sid()).await;
                bail!("Screen sharing initialization aborted unexpectedly.");
            }
        }
    }

    #[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
    async fn start(
        _room: &Room,
        _quality: StreamQuality,
        _key_index: i32,
        _link_state: Arc<RwLock<LinkStats>>,
    ) -> Result<Self> {
        bail!("Screen sharing is not supported on this platform.");
    }

    async fn stop(mut self, room: &Room, link_state: &Arc<RwLock<LinkStats>>) {
        tracing::info!("stopping Hushroom LiveKit screen share");
        self.stop.store(true, Ordering::Release);
        if let Some(th) = self.thread.take() {
            let _ = th.join();
        }
        self.feed.release();
        let _ = room.local_participant().unpublish_track(&self.track_sid).await;
        if let Ok(mut ls) = link_state.write() {
            ls.stream = None;
        }
    }
}

impl Drop for ScreenSharing {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(th) = self.thread.take() {
            let _ = th.join();
        }
        self.feed.release();
    }
}

/// Sets every active frame cryptor's key index to `key_index` (`epoch mod 16`).
fn reassert_key_index(room: &Room, key_index: i32) {
    for cryptor in room.e2ee_manager().frame_cryptors().values() {
        cryptor.set_key_index(key_index);
    }
}

/// Runs a Cordn E2EE voice & video call in `room_id` (`staircase:<gid>`).
pub(crate) async fn call(
    runtime: &Arc<AccountRuntime>,
    room_id: String,
    state: &mut State,
    commands: &mut mpsc::UnboundedReceiver<Command>,
    snapshots: &watch::Sender<State>,
    remembered: Option<&Path>,
) -> Result<()> {
    let gid = parse_room(&room_id)
        .ok_or_else(|| anyhow::anyhow!("Invalid Cordn room ID for voice/video call."))?
        .to_owned();

    let group_rec = runtime
        .store_group(&gid)
        .map_err(|e| anyhow::anyhow!("{e}"))?
        .ok_or_else(|| anyhow::anyhow!("Group not found in local store."))?;
    ensure!(
        group_rec.status == "active",
        "This group is no longer active."
    );
    ensure!(
        group_rec.branch.as_deref() != Some("stale")
            && group_rec.branch.as_deref() != Some("stranded"),
        "Group MLS state is out of sync; reconcile the coordinator before joining a call."
    );

    let profiles = runtime.store_profiles().unwrap_or_default();
    let own_pk = runtime.pubkey_hex().to_ascii_lowercase();
    let own_name = group_rec
        .metadata
        .as_ref()
        .and_then(|m| crate::cordn_chat::own_group_name(&m.name));
    let room_title = if let Some(own) = own_name {
        own
    } else if group_rec.member_count == 2
        && let Some(ref other) = group_rec.other_member
    {
        member_display_name(other, &profiles)
    } else {
        "Voice & Video Channel".to_owned()
    };
    state.name = room_title.clone();
    snapshots.send_replace(state.clone());

    // iOS: keep UI/video RemoteIO units from renegotiating the call's
    // AVAudioSession while the platform ADM is alive. Declared before `audio`
    // so it drops after it and covers the ADM's whole lifetime.
    #[cfg(target_os = "ios")]
    let _call_audio = crate::audio_io::CallAudioActive::new();
    let audio = audio()?;
    collect_devices(&audio, state);
    state.cameras = crate::camera::list();

    // Check if there is already an open call announcement in the group's timeline.
    let stored_msgs = runtime.store_messages(&gid).unwrap_or_default();
    let (existing_live, _) = CallAnnouncement::active_in_messages(
        stored_msgs.iter().map(|m| (m.kind, m.tags.as_slice())),
    );
    // When starting, the announcement is only sent after a token probe
    // succeeds: the winning Hushwire instance is written into the `service`
    // tag joiners follow, so probing must precede publishing.
    let (mut announcement, started_by_us) = match existing_live {
        Some(ann) => (ann, false),
        None => {
            let service = call_relay_override().unwrap_or_else(|| {
                runtime
                    .store_call_service_active()
                    .unwrap_or_else(|_| hushroom_cordn::instance::active().call_service.to_owned())
            });
            let ann =
                CallAnnouncement::new_open(&service, Some(room_title.clone()), now_unix_secs());
            (ann, true)
        }
    };

    let identity_secret = announcement
        .identity_secret
        .clone()
        .ok_or_else(|| anyhow::anyhow!("Call announcement is missing identity-secret."))?;

    let keying_gid = announcement
        .strand
        .as_deref()
        .unwrap_or(&gid)
        .to_owned();
    if keying_gid != gid {
        let valid_strand = runtime
            .store_group(&keying_gid)
            .map_err(|e| anyhow::anyhow!("{e}"))?
            .is_some_and(|g| g.status == "active");
        if !valid_strand {
            tracing::warn!(
                chat_gid = short_id(&gid),
                strand_gid = short_id(&keying_gid),
                "call announcement names an unknown or inactive coordinator strand"
            );
            bail!("This call is keyed to another coordinator strand that this client has not joined yet.");
        }
        tracing::info!(
            chat_gid = short_id(&gid),
            keying_gid = short_id(&keying_gid),
            "using multi-coordinator strand exporter for call"
        );
    }

    let (mut current_epoch, exporter, mut member_pks) = runtime
        .group_call_material(&keying_gid)
        .map_err(|e| anyhow::anyhow!("Could not read MLS call key exporter: {e}"))?;

    let frame_key = CallKeys::frame_key(&exporter, &announcement.call_id)
        .ok_or_else(|| anyhow::anyhow!("Could not derive call frame key."))?;
    let mut current_key_index = CallKeys::key_index(current_epoch);
    let own_pseudonym = CallKeys::pseudonym(&identity_secret, &own_pk)
        .ok_or_else(|| anyhow::anyhow!("Could not derive call participant pseudonym."))?;
    let device_tag = CallKeys::new_device_tag();
    let own_identity = CallKeys::identity(&own_pseudonym, &device_tag);
    let mut pseudonym_map = CallKeys::pseudonym_map(&identity_secret, &member_pks);
    let ephemeral_signer = CallKeys::ephemeral_keys(&exporter, &announcement.call_id, &own_pk)
        .ok_or_else(|| anyhow::anyhow!("Could not derive ephemeral call signer."))?;

    // Token acquisition. Joining is strict: the room physically exists on
    // the media server behind the announced instance, and a token from any
    // other instance would land in an empty room on foreign infrastructure.
    // Starting probes the configured list in order (active first); the first
    // instance to grant a token hosts the call and is written into the
    // announcement, so joiners converge on working infrastructure.
    let grant = if started_by_us {
        let mut candidates: Vec<String> = Vec::new();
        let mut push_unique = |svc: String| {
            let key = svc.trim_end_matches('/').to_owned();
            if !key.is_empty()
                && !candidates.iter().any(|c| c.trim_end_matches('/') == key)
            {
                candidates.push(key);
            }
        };
        push_unique(announcement.service.clone());
        if call_relay_override().is_none() {
            for svc in runtime.store_call_servers().unwrap_or_default() {
                push_unique(svc);
            }
        }
        let tried = candidates.len();
        let mut winner = None;
        let mut last_err = String::new();
        for svc in &candidates {
            match request_hushwire_token(
                svc,
                &announcement.call_id,
                &own_identity,
                &ephemeral_signer,
            )
            .await
            {
                Ok(grant) => {
                    winner = Some((svc.clone(), grant));
                    break;
                }
                Err(err) => {
                    tracing::warn!(service = %svc, "Hushwire token probe failed, trying next");
                    last_err = err;
                }
            }
        }
        match winner {
            Some((svc, grant)) => {
                announcement.service = svc;
                if let Err(e) = runtime.send_call_announcement(&gid, &announcement).await {
                    bail!("Could not announce call in MLS group: {e}");
                }
                grant
            }
            None => {
                bail!(
                    "No Hushwire call server is reachable — tried {tried} configured server(s). Last error: {last_err}"
                );
            }
        }
    } else {
        match request_hushwire_token(
            &announcement.service,
            &announcement.call_id,
            &own_identity,
            &ephemeral_signer,
        )
        .await
        {
            Ok(grant) => grant,
            Err(err) => {
                bail!("{err}");
            }
        }
    };

    // Configure LiveKit shared-key E2EE provider matching Staircase (`docs/calls.md` Section 8).
    let kp_opts = KeyProviderOptions {
        ratchet_window_size: RATCHET_WINDOW_SIZE,
        failure_tolerance: FAILURE_TOLERANCE,
        key_ring_size: KEY_RING_SLOTS as i32,
        key_derivation_algorithm: KeyDerivationAlgorithm::PBKDF2,
        ..KeyProviderOptions::default()
    };
    let key_provider = KeyProvider::with_shared_key(kp_opts, frame_key.as_bytes().to_vec());
    key_provider.set_shared_key(frame_key.as_bytes().to_vec(), current_key_index);

    // Match Staircase Android/Web (`adaptiveStream = false`, `dynacast = false`, dual PC)
    // so livekit-rs never drops remote video tracks on single-PC MID races or stalls dynacast layers.
    let mut room_opts = RoomOptions::default();
    room_opts.encryption = Some(E2eeOptions {
        encryption_type: EncryptionType::Gcm,
        key_provider: key_provider.clone(),
    });
    room_opts.auto_subscribe = true;
    room_opts.adaptive_stream = false;
    room_opts.dynacast = false;
    room_opts.single_peer_connection = false;

    tracing::info!(
        chat_gid = short_id(&gid),
        keying_gid = short_id(&keying_gid),
        sfu_url = %grant.url,
        epoch = current_epoch,
        key_index = current_key_index,
        started_by_us,
        members = member_pks.len(),
        "connecting to LiveKit SFU for Cordn call"
    );

    let (lk_room, mut lk_events) = match Room::connect(&grant.url, &grant.token, room_opts).await {
        Ok(pair) => pair,
        Err(err) => {
            if started_by_us {
                let _ = runtime
                    .send_call_announcement(&gid, &announcement.ended(now_unix_secs()))
                    .await;
            }
            bail!("Could not connect to LiveKit SFU ({}): {err}", grant.url);
        }
    };

    reassert_key_index(&lk_room, current_key_index);
    tracing::info!(
        remote_participants = lk_room.remote_participants().len(),
        single_pc_active = lk_room.is_single_peer_connection_active(),
        key_index = current_key_index,
        "connected to LiveKit SFU"
    );

    if let Some(id) = &state.microphone
        && let Err(error) = use_microphone(&audio, id)
    {
        tracing::warn!(%error, "using default microphone for Cordn call");
    }
    if let Some(id) = &state.speaker
        && let Err(error) = use_speakers(&audio, id)
    {
        tracing::warn!(%error, "using default speakers for Cordn call");
    }
    Chosen::write(remembered, state);

    let mut microphone: Option<LocalAudioTrack> = None;
    let mut filming: Option<Filming> = None;
    let mut screen_sharing: Option<ScreenSharing> = None;
    let mut opening: Opening = None;
    let mut watching = Watching::default();
    let mut volumes = crate::volume::changes();
    let mut talk = crate::push_to_talk::changes();
    let mut volumes_set: HashMap<String, f32> = HashMap::new();
    let mut rt_events = runtime.subscribe();
    let mut reconnect_deadline: Option<Instant> = None;

    let link_state = Arc::new(RwLock::new(LinkStats {
        pings: vec![24],
        loss: Some(0.0),
        privacy_code: Some(CallKeys::privacy_code(
            &exporter,
            &announcement.call_id,
            current_epoch,
        )),
        stream: None,
    }));
    state.link = Some(Link::new({
        let ls = link_state.clone();
        move || ls.read().map(|g| g.clone()).unwrap_or_default()
    }));
    state.link_quality = Quality::Fine;

    state.can_film = cfg!(any(target_os = "linux", windows));
    state.phase = Phase::Connected;
    state.end_to_end = true;
    state.muted = false;

    // Auto-unmute microphone on join if a recording device is available so VOIP works immediately.
    if audio.recording_devices().next().is_some()
        && set_muted(
            &lk_room,
            &audio,
            &mut microphone,
            false,
            current_key_index,
        )
        .await
        .is_err()
    {
        state.muted = true;
    }

    let mut closed_remotely = false;
    let call_clock = Instant::now();
    let mut decrypt_watch = DecryptWatch::default();
    let mut undecryptable_peers: HashSet<String> = HashSet::new();
    let mut last_outbound_video_bytes: Option<(u64, Instant)> = None;
    let mut health_tick = tokio::time::interval(Duration::from_secs(3));
    health_tick.set_missed_tick_behavior(MissedTickBehavior::Skip);

    let loop_result: Result<()> = async {
        loop {
            if let Some(track) = &microphone
                && !state.muted
            {
                let sending = crate::push_to_talk::sending();
                if track.rtc_track().enabled() != sending {
                    track.rtc_track().set_enabled(sending);
                }
            }

            let profiles = runtime.store_profiles().unwrap_or_default();
            let own_display = member_display_name(&own_pk, &profiles);
            let own_avatar = profiles
                .get(&own_pk)
                .and_then(|p| p.details.picture.clone())
                .filter(|s| !s.is_empty());

            let local_video = filming
                .as_ref()
                .filter(|_| state.camera_phase != CameraPhase::Off)
                .map(|f| f.feed.clone());
            let local_stream = screen_sharing.as_ref().map(|s| s.feed.clone());
            state.local_stream_feed = local_stream.clone();

            let mut participants = vec![Participant {
                id: own_identity.clone(),
                user: own_display,
                person: own_pk.clone(),
                local: true,
                muted: state.muted,
                deafened: state.deafened,
                server_muted: false,
                server_deafened: false,
                speaking: own_speaking(
                    state.muted,
                    crate::push_to_talk::on(),
                    crate::push_to_talk::sending(),
                    lk_room.local_participant().is_speaking(),
                ),
                connected: true,
                problem: None,
                streaming: local_stream.is_some(),
                video: local_video,
                stream_video: local_stream,
                avatar: own_avatar,
            }];

            let mut users_by_identity: HashMap<String, String> = HashMap::new();
            for (lk_id, remote) in lk_room.remote_participants() {
                let id_str = lk_id.to_string();
                let pseudo = CallKeys::pseudonym_of(&id_str);
                let member_pk = pseudonym_map.get(pseudo).cloned();
                let (user_name, person_key, avatar, mut problem) = match member_pk {
                    Some(pk) => {
                        let name = member_display_name(&pk, &profiles);
                        let av = profiles
                            .get(&pk)
                            .and_then(|p| p.details.picture.clone())
                            .filter(|s| !s.is_empty());
                        users_by_identity.insert(id_str.clone(), pk.clone());
                        (name, pk, av, None)
                    }
                    None => (
                        "Unknown participant".to_owned(),
                        id_str.clone(),
                        None,
                        Some("Pseudonym does not match any known group member.".to_owned()),
                    ),
                };
                if problem.is_none() && undecryptable_peers.contains(&id_str) {
                    problem = Some("Cannot decrypt media from this participant (epoch or frame key mismatch).".to_owned());
                }

                let mut mic_muted = true;
                let mut cam_active = false;
                let mut screen_active = false;
                for pub_track in remote.track_publications().values() {
                    match pub_track.source() {
                        TrackSource::Microphone => {
                            if !pub_track.is_muted() {
                                mic_muted = false;
                            }
                        }
                        TrackSource::Camera => {
                            if !pub_track.is_muted() {
                                cam_active = true;
                            }
                        }
                        TrackSource::Screenshare => {
                            if !pub_track.is_muted() {
                                screen_active = true;
                            }
                        }
                        _ => {}
                    }
                }
                let video = watching
                    .feed(&id_str, false)
                    .filter(|_| cam_active)
                    .cloned();
                let stream_video = watching
                    .feed(&id_str, true)
                    .filter(|_| screen_active)
                    .cloned();

                participants.push(Participant {
                    id: id_str.clone(),
                    user: user_name,
                    person: person_key,
                    local: false,
                    muted: mic_muted,
                    deafened: false,
                    server_muted: false,
                    server_deafened: false,
                    speaking: remote.is_speaking(),
                    connected: true,
                    problem,
                    streaming: screen_active,
                    video,
                    stream_video,
                    avatar,
                });
            }

            participants.sort_by(|a, b| {
                b.local
                    .cmp(&a.local)
                    .then_with(|| a.user.cmp(&b.user))
                    .then_with(|| a.id.cmp(&b.id))
            });
            state.participants = participants;
            set_volumes(&lk_room, &users_by_identity, &mut volumes_set);
            snapshots.send_replace(state.clone());

            tokio::select! {
                command = commands.recv() => match command {
                    None | Some(Command::Leave) => break,
                    Some(Command::Join(_)) => {
                        state.error = Some("Leave your current voice/video call before joining another.".into());
                    }
                    Some(Command::Mute(muted)) => {
                        if !muted && state.deafened {
                            set_hearing(&lk_room, true);
                            state.deafened = false;
                        }
                        match set_muted(&lk_room, &audio, &mut microphone, muted, current_key_index).await {
                            Ok(()) => {
                                state.muted = muted;
                                state.error = None;
                            }
                            Err(err) => {
                                state.muted = true;
                                state.error = Some(err.to_string());
                            }
                        }
                    }
                    Some(Command::Deafen(deafened)) => {
                        if deafened {
                            let _ = set_muted(&lk_room, &audio, &mut microphone, true, current_key_index).await;
                            state.muted = true;
                        }
                        state.deafened = deafened;
                        set_hearing(&lk_room, !deafened);
                    }
                    Some(Command::Devices) => {
                        collect_devices(&audio, state);
                        state.cameras = crate::camera::list();
                    }
                    Some(Command::Microphone(id)) => {
                        match use_microphone(&audio, &id) {
                            Ok(()) => {
                                state.microphone = Some(id);
                                state.error = None;
                                Chosen::write(remembered, state);
                            }
                            Err(_) => {
                                let _ = set_muted(&lk_room, &audio, &mut microphone, true, current_key_index).await;
                                state.muted = true;
                                state.error = Some("Could not switch microphone. Refresh devices and choose another.".into());
                            }
                        }
                    }
                    Some(Command::Speaker(id)) => {
                        match use_speakers(&audio, &id) {
                            Ok(()) => {
                                state.speaker = Some(id);
                                state.error = None;
                                Chosen::write(remembered, state);
                            }
                            Err(_) => {
                                state.error = Some("Could not switch speakers. Refresh devices and choose another.".into());
                            }
                        }
                    }
                    Some(Command::Camera(id)) => {
                        if state.camera_phase != CameraPhase::Off
                            && let Some(filming) = &mut filming
                        {
                            opening = Some(Box::pin(filming.open(Some(&id))));
                        }
                        state.camera = Some(id);
                        Chosen::write(remembered, state);
                    }
                    Some(Command::Video(true)) => {
                        if state.camera_phase == CameraPhase::Off {
                            let made = match &mut filming {
                                Some(filming) => Ok(filming),
                                None => Filming::new().map(|made| filming.insert(made)),
                            };
                            match made {
                                Ok(filming) => {
                                    opening = Some(Box::pin(filming.open(state.camera.as_deref())));
                                    state.camera_phase = CameraPhase::Starting;
                                    state.error = None;
                                }
                                Err(error) => state.error = Some(error.to_string()),
                            }
                        }
                    }
                    Some(Command::Video(false)) => {
                        opening = None;
                        if let Some(filming) = &mut filming {
                            filming.pause();
                            crate::voice::trim_after_call();
                        }
                        state.camera_phase = CameraPhase::Off;
                    }
                    Some(Command::GoLive(quality)) => {
                        if let Some(prev) = screen_sharing.take() {
                            prev.stop(&lk_room, &link_state).await;
                        }
                        state.quality = quality;
                        Chosen::write(remembered, state);
                        match ScreenSharing::start(
                            &lk_room,
                            quality,
                            current_key_index,
                            link_state.clone(),
                        )
                        .await
                        {
                            Ok(sharing) => {
                                state.local_stream_feed = Some(sharing.feed.clone());
                                screen_sharing = Some(sharing);
                                state.error = None;
                            }
                            Err(error) => {
                                state.local_stream_feed = None;
                                state.error = Some(error.to_string());
                            }
                        }
                    }
                    Some(Command::StopLive) => {
                        if let Some(prev) = screen_sharing.take() {
                            prev.stop(&lk_room, &link_state).await;
                        }
                        state.local_stream_feed = None;
                    }
                    Some(Command::Watch(user_id)) => {
                        let name = state
                            .participants
                            .iter()
                            .find(|p| p.id == user_id || p.person == user_id)
                            .map(|p| p.user.clone())
                            .unwrap_or_else(|| "Stream".to_owned());
                        let target_id = state
                            .participants
                            .iter()
                            .find(|p| p.id == user_id || p.person == user_id)
                            .map(|p| p.id.clone())
                            .unwrap_or(user_id);
                        state.watching = Some(Box::new(WatchedStream {
                            user: target_id,
                            name,
                            opening: false,
                            frames: None,
                            viewers: Vec::new(),
                        }));
                    }
                    Some(Command::StopWatching) => {
                        state.watching = None;
                    }
                    Some(_) => {}
                },

                result = camera::opened(&mut opening) => {
                    opening = None;
                    let result = match (result, filming.as_mut()) {
                        (Ok(camera), Some(filming)) => filming.opened(&lk_room, current_key_index, camera).await,
                        (result, _) => result.map(drop),
                    };
                    match result {
                        Ok(()) => state.camera_phase = CameraPhase::On,
                        Err(error) => {
                            if let Some(filming) = &mut filming {
                                filming.pause();
                            }
                            state.camera_phase = CameraPhase::Off;
                            state.error = Some(error.to_string());
                        }
                    }
                }

                ev = lk_events.recv() => match ev {
                    Some(RoomEvent::ParticipantConnected(participant)) => {
                        tracing::info!(
                            peer = short_id(participant.identity().as_str()),
                            "remote participant joined LiveKit room"
                        );
                    }
                    Some(RoomEvent::ParticipantDisconnected(participant)) => {
                        tracing::info!(
                            peer = short_id(participant.identity().as_str()),
                            "remote participant left LiveKit room"
                        );
                    }
                    Some(RoomEvent::TrackPublished { publication, participant }) => {
                        tracing::info!(
                            peer = short_id(participant.identity().as_str()),
                            sid = %publication.sid(),
                            source = ?publication.source(),
                            kind = ?publication.kind(),
                            muted = publication.is_muted(),
                            encrypted = ?publication.encryption_type(),
                            "remote track published"
                        );
                    }
                    Some(RoomEvent::TrackSubscribed { track: RemoteTrack::Audio(track), publication, participant }) => {
                        tracing::info!(
                            peer = short_id(participant.identity().as_str()),
                            sid = %publication.sid(),
                            encrypted = ?publication.encryption_type(),
                            "subscribed to remote LiveKit audio track"
                        );
                        if state.deafened {
                            track.disable();
                        }
                    }
                    Some(RoomEvent::TrackSubscribed { track: RemoteTrack::Video(track), publication, participant }) => {
                        let sid = publication.sid();
                        match publication.source() {
                            TrackSource::Camera => {
                                watching.subscribed(participant.identity().to_string(), false, &sid, &track);
                            }
                            TrackSource::Screenshare => {
                                watching.subscribed(participant.identity().to_string(), true, &sid, &track);
                            }
                            other => {
                                tracing::debug!(
                                    peer = short_id(participant.identity().as_str()),
                                    sid = %sid,
                                    ?other,
                                    "ignoring video track with unhandled source"
                                );
                            }
                        }
                    }
                    Some(RoomEvent::TrackUnsubscribed { publication, participant, .. }) => {
                        tracing::info!(
                            peer = short_id(participant.identity().as_str()),
                            sid = %publication.sid(),
                            source = ?publication.source(),
                            "unsubscribed from remote LiveKit track"
                        );
                        match publication.source() {
                            TrackSource::Camera => {
                                watching.unsubscribed(participant.identity().as_str(), false);
                            }
                            TrackSource::Screenshare => {
                                watching.unsubscribed(participant.identity().as_str(), true);
                                if state.watching.as_ref().is_some_and(|w| w.user == participant.identity().as_str()) {
                                    state.watching = None;
                                }
                            }
                            _ => {}
                        }
                    }
                    Some(RoomEvent::TrackSubscriptionFailed { participant, track_sid, error }) => {
                        tracing::warn!(
                            peer = short_id(participant.identity().as_str()),
                            sid = %track_sid,
                            %error,
                            "LiveKit track subscription failed"
                        );
                    }
                    Some(RoomEvent::TrackMuted { participant, publication }) => {
                        tracing::debug!(
                            peer = short_id(participant.identity().as_str()),
                            sid = %publication.sid(),
                            source = ?publication.source(),
                            "LiveKit track muted"
                        );
                    }
                    Some(RoomEvent::TrackUnmuted { participant, publication }) => {
                        tracing::debug!(
                            peer = short_id(participant.identity().as_str()),
                            sid = %publication.sid(),
                            source = ?publication.source(),
                            "LiveKit track unmuted"
                        );
                    }
                    Some(RoomEvent::E2eeStateChanged { participant, state: e2ee_state }) => {
                        let id_str = participant.identity().to_string();
                        tracing::info!(
                            peer = short_id(&id_str),
                            ?e2ee_state,
                            "LiveKit E2EE frame cryptor state changed"
                        );
                        if !matches!(
                            e2ee_state,
                            EncryptionState::Ok | EncryptionState::New | EncryptionState::KeyRatcheted
                        ) && id_str != own_identity
                        {
                            decrypt_watch.failed(&id_str, call_clock.elapsed().as_millis() as u64);
                        }
                    }
                    // The event lists only those who began speaking in this
                    // change; each participant keeps whether it speaks, and
                    // the next pass reads that.
                    Some(RoomEvent::ActiveSpeakersChanged { .. }) => {}
                    Some(RoomEvent::Reconnecting) => {
                        tracing::warn!("LiveKit room reconnecting");
                        state.phase = Phase::Reconnecting;
                        reconnect_deadline.get_or_insert(Instant::now() + Duration::from_secs(30));
                    }
                    Some(RoomEvent::Reconnected) => {
                        tracing::info!(key_index = current_key_index, "LiveKit room reconnected");
                        state.phase = Phase::Connected;
                        reconnect_deadline = None;
                        reassert_key_index(&lk_room, current_key_index);
                    }
                    Some(RoomEvent::LocalTrackPublished { publication, .. }) => {
                        reassert_key_index(&lk_room, current_key_index);
                        tracing::info!(
                            sid = %publication.sid(),
                            source = ?publication.source(),
                            key_index = current_key_index,
                            "local LiveKit track published; asserted E2EE key index"
                        );
                    }
                    Some(RoomEvent::LocalTrackRepublished { publication, .. }) => {
                        reassert_key_index(&lk_room, current_key_index);
                        tracing::info!(
                            sid = %publication.sid(),
                            source = ?publication.source(),
                            key_index = current_key_index,
                            "local LiveKit track republished; asserted E2EE key index"
                        );
                    }
                    Some(RoomEvent::Disconnected { reason }) => {
                        tracing::warn!(?reason, "LiveKit room disconnected");
                        bail!("Call disconnected from LiveKit SFU ({reason:?}).");
                    }
                    None => {
                        tracing::warn!("LiveKit room event stream closed");
                        bail!("Call disconnected from LiveKit SFU.");
                    }
                    _ => {}
                },

                rt_ev = rt_events.recv() => match rt_ev {
                    Ok(RuntimeEvent::GroupUpdated { gid: ev_gid }) if ev_gid == keying_gid || ev_gid == gid => {
                        if ev_gid == keying_gid {
                            match runtime.group_call_material(&keying_gid) {
                                Ok((new_epoch, new_exporter, new_members)) => {
                                    let added_members = new_members.len() > member_pks.len();
                                    for (k, v) in CallKeys::pseudonym_map(&identity_secret, &new_members) {
                                        pseudonym_map.insert(k, v);
                                    }
                                    member_pks = new_members;
                                    if new_epoch != current_epoch {
                                        current_epoch = new_epoch;
                                        if let Some(new_fk) = CallKeys::frame_key(&new_exporter, &announcement.call_id) {
                                            current_key_index = CallKeys::key_index(new_epoch);
                                            key_provider.set_shared_key(new_fk.as_bytes().to_vec(), current_key_index);
                                            reassert_key_index(&lk_room, current_key_index);
                                            tracing::info!(
                                                epoch = current_epoch,
                                                key_index = current_key_index,
                                                "rotated Cordn LiveKit E2EE frame key on MLS commit"
                                            );
                                        }
                                        if let Ok(mut ls) = link_state.write() {
                                            ls.privacy_code = Some(CallKeys::privacy_code(
                                                &new_exporter,
                                                &announcement.call_id,
                                                new_epoch,
                                            ));
                                        }
                                    }
                                    // Per `docs/calls.md` Section 7: starter re-announces open call when members are added mid-call.
                                    if started_by_us && added_members {
                                        let _ = runtime.send_call_announcement(&gid, &announcement).await;
                                    }
                                }
                                Err(_) => {
                                    bail!("Left call because group membership is no longer active.");
                                }
                            }
                        }
                    }
                    Ok(RuntimeEvent::MessagesAdded { gid: ev_gid, .. }) if ev_gid == gid => {
                        if let Ok(msgs) = runtime.store_messages(&gid) {
                            let (_, by_id) = CallAnnouncement::active_in_messages(
                                msgs.iter().map(|m| (m.kind, m.tags.as_slice())),
                            );
                            if by_id
                                .get(&announcement.call_id)
                                .is_some_and(|a| a.status != hushroom_cordn::calls::CallStatus::Live)
                            {
                                closed_remotely = true;
                                break;
                            }
                        }
                    }
                    _ => {}
                },

                _ = health_tick.tick() => {
                    let now_ms = call_clock.elapsed().as_millis() as u64;
                    sample_call_health(
                        &lk_room,
                        current_epoch,
                        current_key_index,
                        now_ms,
                        &mut decrypt_watch,
                        &mut undecryptable_peers,
                        &mut last_outbound_video_bytes,
                        &link_state,
                        &mut state.link_quality,
                    )
                    .await;
                }

                () = crate::push_to_talk::changed(&mut talk) => {}
                Ok(()) = volumes.changed() => {}
                _ = reconnect_timeout(reconnect_deadline) => {
                    bail!("Call could not reconnect within 30 seconds.");
                }
            }
        }
        Ok(())
    }
    .await;

    drop(opening);
    if let Some(prev) = screen_sharing.take() {
        prev.stop(&lk_room, &link_state).await;
    }
    state.local_stream_feed = None;
    drop(filming);
    drop(watching);
    if let Some(track) = microphone.take() {
        track.mute();
        if audio.is_recording_initialized() {
            let _ = audio.stop_recording();
        }
    }

    state.phase = Phase::Leaving;
    snapshots.send_replace(state.clone());

    // Per `docs/calls.md` Section 7 ("End"): the last member out emits the `closed` announcement.
    if !closed_remotely {
        let other_members_present = lk_room
            .remote_participants()
            .keys()
            .any(|id| CallKeys::pseudonym_of(id.as_str()) != own_pseudonym);
        if !other_members_present {
            let _ = runtime
                .send_call_announcement(&gid, &announcement.ended(now_unix_secs()))
                .await;
        }
    }

    let _ = tokio::time::timeout(Duration::from_secs(6), lk_room.close()).await;
    loop_result
}

async fn reconnect_timeout(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

#[allow(clippy::too_many_arguments)]
async fn sample_call_health(
    room: &Room,
    epoch: u64,
    key_index: i32,
    now_ms: u64,
    decrypt_watch: &mut DecryptWatch,
    undecryptable_peers: &mut HashSet<String>,
    last_outbound_video_bytes: &mut Option<(u64, Instant)>,
    link_state: &Arc<RwLock<LinkStats>>,
    link_quality: &mut Quality,
) {
    let mut audio_readings = Vec::new();
    let mut video_readings = Vec::new();
    let mut present = HashSet::new();

    for (lk_id, remote) in room.remote_participants() {
        let id_str = lk_id.to_string();
        present.insert(id_str.clone());
        for pub_track in remote.track_publications().values() {
            let Some(track) = pub_track.track() else {
                continue;
            };
            let Ok(stats) = track.get_stats().await else {
                continue;
            };
            for stat in stats {
                let RtcStats::InboundRtp(inbound) = stat else {
                    continue;
                };
                match inbound.stream.kind.as_str() {
                    "audio" => audio_readings.push(AudioCounters {
                        participant: id_str.clone(),
                        track: pub_track.sid().to_string(),
                        packets: inbound.received.packets_received,
                        emitted: inbound.inbound.jitter_buffer_emitted_count,
                    }),
                    "video" => {
                        if inbound.received.packets_received > 20
                            && inbound.inbound.frames_decoded == 0
                        {
                            tracing::warn!(
                                peer = short_id(&id_str),
                                sid = %pub_track.sid(),
                                packets_received = inbound.received.packets_received,
                                frames_received = inbound.inbound.frames_received,
                                frames_decoded = inbound.inbound.frames_decoded,
                                frames_dropped = inbound.inbound.frames_dropped,
                                pli_count = inbound.inbound.pli_count,
                                epoch,
                                key_index,
                                "remote video receiving encrypted packets with 0 decoded frames"
                            );
                        }
                        video_readings.push(VideoCounters {
                            participant: id_str.clone(),
                            track: pub_track.sid().to_string(),
                            packets: inbound.received.packets_received,
                            frames_decoded: u64::from(inbound.inbound.frames_decoded),
                        });
                    }
                    _ => {}
                }
            }
        }
    }

    decrypt_watch.retain(&present);
    decrypt_watch.audio(&audio_readings, now_ms);
    decrypt_watch.video(&video_readings, now_ms);
    let next_undecryptable = decrypt_watch.undecryptable(now_ms);
    if next_undecryptable != *undecryptable_peers {
        let summary: Vec<&str> = next_undecryptable.iter().map(|s| short_id(s)).collect();
        tracing::warn!(
            peers = ?summary,
            epoch,
            key_index,
            "LiveKit E2EE undecryptable peer set changed"
        );
        *undecryptable_peers = next_undecryptable;
    }

    let mut total_screen_bytes = 0u64;
    let mut total_screen_kfr = 0u64;
    let mut total_screen_resent = 0u64;
    let mut screen_frames_sent = 0u64;
    let mut rtt_ms: Option<u16> = None;
    let mut frac_loss: Option<f32> = None;

    for pub_track in room.local_participant().track_publications().values() {
        let Some(track) = pub_track.track() else {
            continue;
        };
        let Ok(stats) = track.get_stats().await else {
            continue;
        };
        let is_screen = pub_track.source() == TrackSource::Screenshare;
        for stat in stats {
            match stat {
                RtcStats::OutboundRtp(out) if is_screen => {
                    total_screen_bytes = total_screen_bytes.saturating_add(out.sent.bytes_sent);
                    total_screen_kfr = total_screen_kfr
                        .saturating_add(u64::from(out.outbound.pli_count))
                        .saturating_add(u64::from(out.outbound.fir_count));
                    total_screen_resent =
                        total_screen_resent.saturating_add(out.outbound.retransmitted_packets_sent);
                    screen_frames_sent =
                        screen_frames_sent.saturating_add(u64::from(out.outbound.frames_sent));
                }
                RtcStats::RemoteInboundRtp(rin) => {
                    if rin.remote_inbound.round_trip_time > 0.0 {
                        rtt_ms = Some((rin.remote_inbound.round_trip_time * 1000.0).round() as u16);
                    }
                    if rin.remote_inbound.fraction_lost >= 0.0 {
                        frac_loss = Some((rin.remote_inbound.fraction_lost * 100.0) as f32);
                    }
                }
                _ => {}
            }
        }
    }

    let now = Instant::now();
    let sent_kbps = if total_screen_bytes > 0 {
        let kbps = if let Some((prev_bytes, prev_at)) = *last_outbound_video_bytes {
            let dt = now.saturating_duration_since(prev_at).as_secs_f64();
            if dt > 0.25 && total_screen_bytes >= prev_bytes {
                (((total_screen_bytes - prev_bytes) as f64 * 8.0) / (dt * 1000.0)).round() as u32
            } else {
                0
            }
        } else {
            0
        };
        *last_outbound_video_bytes = Some((total_screen_bytes, now));
        Some(kbps)
    } else {
        *last_outbound_video_bytes = None;
        None
    };

    if let Ok(mut ls) = link_state.write() {
        if let Some(rtt) = rtt_ms {
            ls.pings.push(rtt);
            if ls.pings.len() > 40 {
                let excess = ls.pings.len() - 40;
                ls.pings.drain(..excess);
            }
        }
        if let Some(loss) = frac_loss {
            ls.loss = Some(loss);
        }
        if let Some(stream) = ls.stream.as_mut() {
            if let Some(kbps) = sent_kbps {
                stream.sent_kbps = kbps;
            }
            stream.keyframe_requests = total_screen_kfr;
            stream.resent = total_screen_resent;
        }
    }
    let ping = rtt_ms.or_else(|| link_state.read().ok().and_then(|ls| ls.pings.last().copied()));
    let loss = frac_loss.or_else(|| link_state.read().ok().and_then(|ls| ls.loss));
    let q = Quality::of(ping, loss);
    if q != Quality::Unknown {
        *link_quality = q;
    }
    if sent_kbps.is_some() || !video_readings.is_empty() {
        tracing::debug!(
            epoch,
            key_index,
            screen_frames_sent,
            sent_kbps = sent_kbps.unwrap_or(0),
            keyframe_requests = total_screen_kfr,
            resent = total_screen_resent,
            remote_video_tracks = video_readings.len(),
            remote_audio_tracks = audio_readings.len(),
            rtt_ms,
            "LiveKit call media health sample"
        );
    }
}

fn use_microphone(audio: &PlatformAudio, id: &str) -> Result<()> {
    let index = audio
        .recording_devices()
        .find(|device| device_id(device.id.as_str(), &device.name) == id)
        .and_then(|device| u16::try_from(device.index).ok())
        .context("Selected microphone is unavailable. Choose another device.")?;
    let runtime = LkRuntime::instance();
    let factory = runtime.pc_factory();
    let running = factory.recording_is_initialized();
    ensure!(
        (!running || factory.stop_recording())
            && factory.set_recording_device(index)
            && (!running || (factory.init_recording() && factory.start_recording())),
        "Could not switch microphone. Refresh devices and choose another."
    );
    Ok(())
}

fn use_speakers(audio: &PlatformAudio, id: &str) -> Result<()> {
    let index = audio
        .playout_devices()
        .find(|device| device_id(device.id.as_str(), &device.name) == id)
        .and_then(|device| u16::try_from(device.index).ok())
        .context("Selected speakers are unavailable. Choose another device.")?;
    let runtime = LkRuntime::instance();
    let factory = runtime.pc_factory();
    let running = factory.playout_is_initialized();
    ensure!(
        (!running || factory.stop_playout())
            && factory.set_playout_device(index)
            && (!running || (factory.init_playout() && factory.start_playout())),
        "Could not switch speakers. Refresh devices and choose another."
    );
    Ok(())
}

fn set_hearing(room: &Room, hearing: bool) {
    for person in room.remote_participants().values() {
        for publication in person.track_publications().values() {
            if let Some(RemoteTrack::Audio(track)) = publication.track() {
                if hearing {
                    track.enable();
                } else {
                    track.disable();
                }
            }
        }
    }
}

fn set_volumes(room: &Room, users: &HashMap<String, String>, set: &mut HashMap<String, f32>) {
    let mut open = HashSet::new();
    for (identity, participant) in room.remote_participants() {
        let Some(user) = users.get(identity.as_str()) else {
            continue;
        };
        let volume = crate::volume::heard(crate::volume::Kind::Voice, user);
        for publication in participant.track_publications().values() {
            if let Some(RemoteTrack::Audio(track)) = publication.track() {
                let id = track.rtc_track().id();
                if set.get(&id) != Some(&volume)
                    && webrtc_sys::audio_track::ffi::set_audio_track_volume(&id, f64::from(volume))
                {
                    set.insert(id.clone(), volume);
                }
                open.insert(id);
            }
        }
    }
    set.retain(|id, _| open.contains(id));
}

async fn set_muted(
    room: &Room,
    audio: &PlatformAudio,
    microphone: &mut Option<LocalAudioTrack>,
    muted: bool,
    key_index: i32,
) -> Result<()> {
    if muted {
        if let Some(track) = microphone.as_ref() {
            track.mute();
            if audio.is_recording_initialized() {
                audio.stop_recording().context(
                    "Could not stop microphone capture. Leave voice to release the device.",
                )?;
            }
        }
    } else {
        #[cfg(any(target_os = "android", target_os = "ios"))]
        {
            let granted = tokio::task::spawn_blocking(crate::audio_io::ensure_mic_permission)
                .await
                .unwrap_or(false);
            ensure!(
                granted,
                "Microphone permission was not granted. Enable microphone access for Hushroom in system Settings."
            );
        }
        ensure!(
            audio.recording_devices().next().is_some(),
            "No microphone found. Connect a microphone and refresh devices."
        );
        if let Some(track) = microphone.as_ref() {
            audio.start_recording().context(
                "Could not start your microphone. Check permissions or choose another device.",
            )?;
            track.unmute();
        } else {
            let track =
                LocalAudioTrack::create_audio_track("Hushroom microphone", audio.rtc_source());
            let result = tokio::time::timeout(
                Duration::from_secs(10),
                room.local_participant().publish_track(
                    LocalTrack::Audio(track.clone()),
                    TrackPublishOptions {
                        source: TrackSource::Microphone,
                        ..Default::default()
                    },
                ),
            )
            .await;
            match result {
                Ok(Ok(_)) => {
                    reassert_key_index(room, key_index);
                    *microphone = Some(track);
                    if audio.start_recording().is_err() {
                        if let Some(track) = microphone.as_ref() {
                            track.mute();
                        }
                        let _ = audio.stop_recording();
                        bail!(
                            "Could not start your microphone. Check permissions or choose another device."
                        );
                    }
                }
                _ => {
                    track.mute();
                    let _ = audio.stop_recording();
                    bail!(
                        "Could not publish your microphone. Check permissions and connection, then retry."
                    );
                }
            }
        }
    }
    Ok(())
}

fn member_display_name(
    pubkey: &str,
    profiles: &HashMap<String, hushroom_cordn::store::ProfileRecord>,
) -> String {
    if let Some(p) = profiles.get(pubkey) {
        if let Some(dn) = p.details.display_name.as_deref().filter(|s| !s.is_empty()) {
            return dn.to_owned();
        }
        if let Some(n) = p.details.name.as_deref().filter(|s| !s.is_empty()) {
            return n.to_owned();
        }
    }
    let npub = encode_npub(pubkey).unwrap_or_else(|| pubkey.to_owned());
    if npub.len() <= 16 {
        npub
    } else {
        format!("{}…{}", &npub[..10], &npub[npub.len() - 6..])
    }
}

/// Whether this account's own tile shows it speaking. In push-to-talk that
/// is while the key sends the microphone. In voice activation the microphone
/// always sends unless a push-to-mute key is held, so it is while the call
/// hears speech from it, as it is for everyone else.
fn own_speaking(muted: bool, push_to_talk: bool, sending: bool, heard: bool) -> bool {
    !muted && sending && (push_to_talk || heard)
}

#[cfg(test)]
mod tests {
    use super::short_id;
    use webrtc_sys::rtc_error::ffi::{RtcError, RtcErrorDetailType, RtcErrorType};

    #[test]
    fn the_own_tile_speaks_when_heard_or_while_the_talk_key_sends() {
        use super::own_speaking;
        // Voice activation: unmuted and quiet is not speaking.
        assert!(!own_speaking(false, false, true, false));
        assert!(own_speaking(false, false, true, true));
        // A push-to-mute key held, or the microphone muted, is not speaking.
        assert!(!own_speaking(false, false, false, true));
        assert!(!own_speaking(true, false, true, true));
        // Push-to-talk: the key decides.
        assert!(own_speaking(false, true, true, false));
        assert!(!own_speaking(false, true, false, true));
        assert!(!own_speaking(true, true, true, true));
    }

    #[test]
    fn webrtc_rtc_error_plain_text_never_panics() {
        for raw in ["SetRemoteDescription failed", "not-hex-0123456789abcdef", ""] {
            // SAFETY: testing our non-panicking fallback when WebRTC throws plain text.
            let err = unsafe { RtcError::from(raw) };
            assert_eq!(err.error_type, RtcErrorType::InternalError);
            assert_eq!(err.error_detail, RtcErrorDetailType::None);
            assert!(!err.has_sctp_cause_code);
            assert_eq!(err.sctp_cause_code, 0);
            assert_eq!(err.message, raw);
        }
    }

    #[test]
    fn short_id_caps_log_identifiers() {
        assert_eq!(short_id("0123456789abcdef"), "01234567");
        assert_eq!(short_id("abc"), "abc");
    }
}
