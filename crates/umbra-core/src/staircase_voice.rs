//! Staircase / Cordn E2EE Voice & Video Calls over Hushwire + LiveKit (`docs/calls.md`).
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
        native::yuv_helper,
        peer_connection_factory::native::PeerConnectionFactoryExt,
        video_frame::{I420Buffer, VideoBuffer, VideoFrame, VideoRotation},
        video_source::{RtcVideoSource, VideoResolution, native::NativeVideoSource},
        video_stream::native::NativeVideoStream,
    },
};
use tokio::{
    sync::{Notify, mpsc, watch},
    task::JoinHandle,
    time::Instant,
};
use umbra_staircase::{
    calls::{
        CallAnnouncement, CallKeys, DEFAULT_CALL_SERVICE, FAILURE_TOLERANCE, KEY_RING_SLOTS,
        RATCHET_WINDOW_SIZE, request_hushwire_token,
    },
    nostr::{bech32::encode_npub, relay::now_unix_secs},
    runtime::{AccountRuntime, RuntimeEvent},
};

use crate::{
    camera::{self, Camera, Opening},
    picture::{Feed, I420},
    staircase_chat::parse_room,
    voice::{
        CameraPhase, Chosen, Command, Link, LinkStats, Participant, Phase, Quality, Resolution,
        ShareSource, State, StreamCodec, StreamQuality, StreamStats, Watching as WatchedStream,
        audio, collect_devices, device_id,
    },
};

type Source = cxx::SharedPtr<webrtc_sys::video_track::ffi::VideoTrackSource>;

/// Local camera filming state for a Staircase LiveKit call.
struct Filming {
    pub feed: Feed,
    source: Source,
    track: LocalVideoTrack,
    camera: Option<Camera>,
    published: bool,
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
            LocalVideoTrack::create_video_track("Umbra camera", RtcVideoSource::Native(video));
        Ok(Self {
            feed: Feed::new(),
            source,
            track,
            camera: None,
            published: false,
            started: Instant::now(),
        })
    }

    fn open(&mut self, id: Option<&str>) -> impl Future<Output = Result<Camera>> + use<> {
        Camera::start(self.camera.take(), id.map(str::to_owned), self.sink())
    }

    async fn opened(&mut self, room: &Room, key_index: i32, camera: Camera) -> Result<()> {
        self.camera = Some(camera);
        if self.published {
            self.track.unmute();
            return Ok(());
        }
        room.local_participant()
            .publish_track(
                LocalTrack::Video(self.track.clone()),
                TrackPublishOptions {
                    source: TrackSource::Camera,
                    simulcast: true,
                    ..Default::default()
                },
            )
            .await
            .context("Could not publish your camera video. Check your connection and retry.")?;
        self.published = true;
        reassert_key_index(room, key_index);
        Ok(())
    }

    fn pause(&mut self) {
        self.track.mute();
        self.camera = None;
        self.feed.release();
        self.source.release_buffers();
    }

    fn sink(&self) -> camera::Sink {
        let mut view = self.feed.mirrored_sink();
        let (source, started) = (self.source.clone(), self.started);
        Box::new(move |picture: &I420<'_>| {
            view(picture);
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
    fn subscribed(&mut self, identity: String, is_screen: bool, track: &RemoteVideoTrack) {
        let feed = Feed::watched(self.shown.clone());
        let mut sink = feed.sink();
        let mut frames = NativeVideoStream::new(track.rtc_track());
        let receiving = tokio::spawn(async move {
            while let Some(frame) = frames.next().await {
                let buffer = frame.buffer.to_i420();
                let (y, u, v) = buffer.data();
                let (stride_y, stride_u, stride_v) = buffer.strides();
                sink(&I420 {
                    width: buffer.width(),
                    height: buffer.height(),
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
            LocalVideoTrack::create_video_track("Umbra screen", RtcVideoSource::Native(video_source.clone()));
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
                    simulcast: !quality.high_quality,
                    ..Default::default()
                },
            )
            .await
            .context("Could not publish screen share track to LiveKit.")?;
        reassert_key_index(room, key_index);
        tracing::info!(
            ?quality.resolution,
            fps,
            codec = codec_label,
            target_kbps,
            high_quality = quality.high_quality,
            "started Umbra LiveKit screen share"
        );

        let feed = Feed::new();
        let feed_cb = feed.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = stop.clone();
        let permanent_err = Arc::new(AtomicBool::new(false));
        let permanent_err_cb = permanent_err.clone();

        let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Result<()>>(1);
        let thread = std::thread::Builder::new()
            .name("umbra-screenshare".into())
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
                let picked_idx = match quality.source {
                    // Display ids are not stable across sessions (they shift
                    // with display renegotiation and reboots), so a persisted
                    // screen id often misses the current enumeration. With no
                    // exact match, fall back to the first display rather than
                    // failing the share outright.
                    Some(ShareSource::Screen(id)) => listed
                        .iter()
                        .position(|s| s.id() == id)
                        .or_else(|| (!listed.is_empty()).then_some(0)),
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

                let _ = ready_tx.send(Ok(()));
                let started = std::time::Instant::now();
                let mut feed_sink = feed_cb.bgra_sink();
                let link_for_cb = link_state.clone();
                let vid_for_cb = video_source.clone();

                capturer.start_capture(Some(capture_source), move |result| {
                    let frame = match result {
                        Ok(frame) => frame,
                        Err(CaptureError::Permanent) => {
                            permanent_err_cb.store(true, Ordering::Release);
                            return;
                        }
                        Err(CaptureError::Temporary) => return,
                    };
                    let src_w = frame.width().max(2) as u32;
                    let src_h = frame.height().max(2) as u32;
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
                    if let Ok(mut ls) = link_for_cb.write() {
                        ls.stream = Some(StreamStats {
                            engine: "WebRTC".to_owned(),
                            codec: format!("{codec_label} / OpenMLS E2EE"),
                            width: w,
                            height: h,
                            fps,
                            target_kbps,
                            sent_kbps: 0,
                            keyframe_requests: 0,
                            resent: 0,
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
                while !stop_thread.load(Ordering::Relaxed) {
                    if permanent_err.load(Ordering::Acquire) {
                        tracing::warn!("screen share capture ended: selected screen or window closed");
                        break;
                    }
                    capturer.capture_frame();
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
        tracing::info!("stopping Umbra LiveKit screen share");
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

/// Runs a Staircase E2EE voice & video call in `room_id` (`staircase:<gid>`).
pub(crate) async fn call(
    runtime: &Arc<AccountRuntime>,
    room_id: String,
    state: &mut State,
    commands: &mut mpsc::UnboundedReceiver<Command>,
    snapshots: &watch::Sender<State>,
    remembered: Option<&Path>,
) -> Result<()> {
    let gid = parse_room(&room_id)
        .ok_or_else(|| anyhow::anyhow!("Invalid Staircase room ID for voice/video call."))?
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
    let room_title = if group_rec.member_count == 2
        && let Some(ref other) = group_rec.other_member
    {
        member_display_name(other, &profiles)
    } else {
        group_rec
            .metadata
            .as_ref()
            .map(|m| m.name.trim().to_owned())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "Voice & Video Channel".to_owned())
    };
    state.name = room_title.clone();
    snapshots.send_replace(state.clone());

    let audio = audio()?;
    collect_devices(&audio, state);
    state.cameras = crate::camera::list();

    // Check if there is already an open call announcement in the group's timeline.
    let stored_msgs = runtime.store_messages(&gid).unwrap_or_default();
    let (existing_live, _) = CallAnnouncement::active_in_messages(&stored_msgs);
    let (announcement, started_by_us) = match existing_live {
        Some(ann) => (ann, false),
        None => {
            let service = std::env::var("YAPFAST_CALL_RELAY")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| DEFAULT_CALL_SERVICE.to_owned());
            let ann =
                CallAnnouncement::new_open(Some(&service), Some(room_title.clone()), now_unix_secs());
            runtime
                .send_call_announcement(&gid, &ann)
                .await
                .map_err(|e| anyhow::anyhow!("Could not announce call in MLS group: {e}"))?;
            (ann, true)
        }
    };

    let identity_secret = announcement
        .identity_secret
        .clone()
        .ok_or_else(|| anyhow::anyhow!("Call announcement is missing identity-secret."))?;

    let (mut current_epoch, exporter, mut member_pks) = runtime
        .group_call_material(&gid)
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

    let grant = match request_hushwire_token(
        &announcement.service,
        &announcement.call_id,
        &own_identity,
        &ephemeral_signer,
    )
    .await
    {
        Ok(grant) => grant,
        Err(err) => {
            if started_by_us {
                let _ = runtime
                    .send_call_announcement(&gid, &announcement.ended(now_unix_secs()))
                    .await;
            }
            bail!("{err}");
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

    let mut room_opts = RoomOptions::default();
    room_opts.encryption = Some(E2eeOptions {
        encryption_type: EncryptionType::Gcm,
        key_provider: key_provider.clone(),
    });
    room_opts.auto_subscribe = true;
    room_opts.dynacast = true;
    room_opts.single_peer_connection = true;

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

    if let Some(id) = &state.microphone
        && let Err(error) = use_microphone(&audio, id)
    {
        tracing::warn!(%error, "using default microphone for Staircase call");
    }
    if let Some(id) = &state.speaker
        && let Err(error) = use_speakers(&audio, id)
    {
        tracing::warn!(%error, "using default speakers for Staircase call");
    }
    Chosen::write(remembered, state);

    let mut microphone: Option<LocalAudioTrack> = None;
    let mut filming: Option<Filming> = None;
    let mut screen_sharing: Option<ScreenSharing> = None;
    let mut opening: Opening = None;
    let mut watching = Watching::default();
    let mut speaking_identities: HashSet<String> = HashSet::new();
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
                speaking: speaking_identities.contains(&own_identity)
                    || (!state.muted && crate::push_to_talk::sending()),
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
                let (user_name, person_key, avatar, problem) = match member_pk {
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
                    speaking: speaking_identities.contains(&id_str),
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
                    Some(RoomEvent::TrackSubscribed { track: RemoteTrack::Audio(track), .. }) => {
                        if state.deafened {
                            track.disable();
                        }
                    }
                    Some(RoomEvent::TrackSubscribed { track: RemoteTrack::Video(track), publication, participant }) => {
                        match publication.source() {
                            TrackSource::Camera => {
                                watching.subscribed(participant.identity().to_string(), false, &track);
                            }
                            TrackSource::Screenshare => {
                                watching.subscribed(participant.identity().to_string(), true, &track);
                            }
                            _ => {}
                        }
                    }
                    Some(RoomEvent::TrackUnsubscribed { publication, participant, .. }) => {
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
                    Some(RoomEvent::ActiveSpeakersChanged { speakers }) => {
                        speaking_identities = speakers.into_iter().map(|p| p.identity().to_string()).collect();
                    }
                    Some(RoomEvent::Reconnecting) => {
                        state.phase = Phase::Reconnecting;
                        reconnect_deadline.get_or_insert(Instant::now() + Duration::from_secs(30));
                    }
                    Some(RoomEvent::Reconnected) => {
                        state.phase = Phase::Connected;
                        reconnect_deadline = None;
                        reassert_key_index(&lk_room, current_key_index);
                    }
                    Some(RoomEvent::LocalTrackRepublished { .. }) => {
                        reassert_key_index(&lk_room, current_key_index);
                    }
                    Some(RoomEvent::Disconnected { .. }) | None => {
                        bail!("Call disconnected from LiveKit SFU.");
                    }
                    _ => {}
                },

                rt_ev = rt_events.recv() => match rt_ev {
                    Ok(RuntimeEvent::GroupUpdated { gid: ev_gid }) if ev_gid == gid => {
                        match runtime.group_call_material(&gid) {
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
                    Ok(RuntimeEvent::MessagesAdded { gid: ev_gid, .. }) if ev_gid == gid => {
                        if let Ok(msgs) = runtime.store_messages(&gid) {
                            let (_, by_id) = CallAnnouncement::active_in_messages(&msgs);
                            if by_id
                                .get(&announcement.call_id)
                                .is_some_and(|a| a.status != umbra_staircase::calls::CallStatus::Live)
                            {
                                closed_remotely = true;
                                break;
                            }
                        }
                    }
                    _ => {}
                },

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
                LocalAudioTrack::create_audio_track("Umbra microphone", audio.rtc_source());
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
    profiles: &HashMap<String, umbra_staircase::store::ProfileRecord>,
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
