//! Video in a room: the one that plays in the open room, decrypted and decoded
//! in this process.

use super::*;

impl Cordn {
    /// Plays an attachment's video in place of its poster, in place of any
    /// other. Cordn media is encrypted as one blob, so the whole video
    /// downloads and decrypts before its first frame, then plays from the
    /// plaintext cache; the fetch answers the worker's range reads from it.
    pub(super) fn play_video(
        &mut self,
        room: String,
        item: String,
        index: usize,
        frame: (u32, u32),
        speakers: Option<String>,
        events: &UnboundedSender<Event>,
    ) {
        self.video = None;
        let mut video = Video {
            room: room.clone(),
            item: item.clone(),
            index,
            frames: None,
            duration_ms: None,
            size: None,
            loading: true,
            playing: true,
            ended: false,
            sound: false,
            muted: self.video_sound.1,
            volume: self.video_sound.0,
            error: None,
        };
        let found = self.attachment_ref(&room, &item, index);
        let Some((_, mref, Some(media_key))) = found.filter(|(_, mref, key)| {
            key.is_some() && (mref.is_video() || mref.mime.is_empty())
        }) else {
            video.loading = false;
            video.error = Some("This video is no longer available.".into());
            let _ = events.send(Event::Video(Some(video)));
            return;
        };
        // Allocate up to 1080p so popping the video out to a larger viewer can
        // step up decode resolution via `VideoCommand::Size` without reopening.
        let frames = match crate::frames::Frames::create(1920, 1080) {
            Ok(frames) => Arc::new(frames),
            Err(error) => {
                tracing::warn!(error = format!("{error:#}"), "could not map video frames");
                video.loading = false;
                video.error = Some("Hushroom couldn't play this video.".into());
                let _ = events.send(Event::Video(Some(video)));
                return;
            }
        };
        video.frames = Some(frames.clone());
        let playback = CordnVideo::start(
            video,
            frames,
            frame.0.max(2),
            frame.1.max(2),
            self.runtime.clone(),
            mref,
            media_key,
            speakers,
        );
        let _ = events.send(Event::Video(Some(playback.video.clone())));
        self.video = Some(playback);
    }

    /// Plays a voice message from an attachment.
    pub(super) fn play_voice_message(
        &mut self,
        room: String,
        item: String,
        speakers: Option<String>,
        tuning: crate::chat::VoiceTuning,
        events: &UnboundedSender<Event>,
    ) {
        if let Some(playback) = &mut self.voice_audio
            && let Some(vp) = &mut self.voice_playback
            && vp.item == item
        {
            playback.command(VideoCommand::Play);
            playback.command(VideoCommand::Volume(if tuning.muted { 0.0 } else { tuning.volume }));
            vp.playing = true;
            let _ = events.send(Event::VoiceMessage(self.voice_playback.clone()));
            return;
        }

        self.voice_audio = None;
        let vp = VoicePlayback {
            room: room.clone(),
            item: item.clone(),
            loading: true,
            playing: true,
            position_ms: 0,
            error: None,
        };
        self.voice_playback = Some(vp.clone());
        let _ = events.send(Event::VoiceMessage(Some(vp.clone())));

        let found = self
            .voice_attachment_index(&room, &item)
            .and_then(|index| self.attachment_ref(&room, &item, index));
        let Some((_, mref, Some(media_key))) = found else {
            if let Some(vp) = &mut self.voice_playback {
                vp.loading = false;
                vp.playing = false;
                vp.error = Some("This voice message is no longer available.".into());
                let _ = events.send(Event::VoiceMessage(self.voice_playback.clone()));
            }
            return;
        };

        let frames = match crate::frames::Frames::create(2, 2) {
            Ok(frames) => Arc::new(frames),
            Err(error) => {
                tracing::warn!(error = format!("{error:#}"), "could not map voice frames");
                if let Some(vp) = &mut self.voice_playback {
                    vp.loading = false;
                    vp.playing = false;
                    vp.error = Some("Hushroom couldn't play this audio.".into());
                    let _ = events.send(Event::VoiceMessage(self.voice_playback.clone()));
                }
                return;
            }
        };

        let video = Video {
            room: room.clone(),
            item: item.clone(),
            index: 0,
            frames: Some(frames.clone()),
            duration_ms: None,
            size: None,
            loading: true,
            playing: true,
            ended: false,
            sound: true,
            muted: tuning.muted,
            volume: tuning.volume,
            error: None,
        };

        let playback = CordnVideo::start(
            video,
            frames,
            2,
            2,
            self.runtime.clone(),
            mref,
            media_key,
            speakers,
        );
        self.voice_audio = Some(playback);
    }

    /// Pauses any playing voice message.
    pub(super) fn pause_voice_message(&mut self, events: &UnboundedSender<Event>) {
        if let Some(playback) = &mut self.voice_audio {
            playback.command(VideoCommand::Pause);
        }
        if let Some(vp) = &mut self.voice_playback {
            vp.playing = false;
            let _ = events.send(Event::VoiceMessage(self.voice_playback.clone()));
        }
    }
}

/// What a playing video tells the actor: the player's reports, and the end
/// of its thread or a download failure.
pub(crate) enum VideoNote {
    Report(crate::video_player::Report),
    Ended(Option<String>),
}

/// A video playing in process on [`crate::video_player`]'s threads. Cordn
/// media decrypts as one blob, so the file is complete before decoding starts
/// and the player's download tracking is satisfied once, at the start. Where
/// Discord isolates decoding in a worker process, a chat video's decode here
/// is bounded by the player's small picture and sound queues.
pub(crate) struct CordnVideo {
    pub video: Video,
    pub(super) controls: std::sync::mpsc::Sender<crate::video_player::Control>,
    pub(super) notes: Option<tokio::sync::mpsc::UnboundedReceiver<VideoNote>>,
    pub(super) stop: Arc<std::sync::atomic::AtomicBool>,
    pub(super) task: tokio::task::JoinHandle<()>,
}

impl CordnVideo {
    pub(super) fn start(
        video: Video,
        frames: Arc<crate::frames::Frames>,
        width: u32,
        height: u32,
        runtime: Arc<AccountRuntime>,
        mref: MediaReference,
        media_key: MediaKey,
        speakers: Option<String>,
    ) -> Self {
        let (controls, control_rx) = std::sync::mpsc::channel();
        let (notes_tx, notes) = tokio::sync::mpsc::unbounded_channel();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let volume = video_gain(&video);
        let worker_stop = stop.clone();
        let worker_controls = controls.clone();
        let task = tokio::spawn(async move {
            let bytes = match media_key.fetch(&runtime, &mref).await {
                Ok(bytes) => bytes,
                Err(error) => {
                    let _ = notes_tx.send(VideoNote::Ended(Some(format!(
                        "Hushroom couldn't download and decrypt this video: {error}"
                    ))));
                    return;
                }
            };
            if worker_stop.load(std::sync::atomic::Ordering::Relaxed) {
                return;
            }
            let size = bytes.len() as u64;
            // Decoding blocks its thread for the video's length.
            let _ = tokio::task::spawn_blocking(move || {
                if worker_stop.load(std::sync::atomic::Ordering::Relaxed) {
                    return;
                }
                let lower_name = mref.filename.to_ascii_lowercase();
                let lower_mime = mref.mime.to_ascii_lowercase();
                let suffix = if lower_name.ends_with(".mov") {
                    ".mov"
                } else if lower_name.ends_with(".ogg") || lower_mime.contains("ogg") {
                    ".ogg"
                } else if lower_name.ends_with(".opus") || lower_mime.contains("opus") {
                    ".opus"
                } else if lower_name.ends_with(".mp3")
                    || lower_mime.contains("mpeg")
                    || lower_mime.contains("mp3")
                {
                    ".mp3"
                } else if lower_name.ends_with(".wav") || lower_mime.contains("wav") {
                    ".wav"
                } else if lower_name.ends_with(".m4a") || lower_name.ends_with(".aac") {
                    ".m4a"
                } else if lower_name.ends_with(".webm") || lower_mime.contains("webm") {
                    ".webm"
                } else {
                    ".mp4"
                };
                let mut file = match tempfile::Builder::new()
                    .prefix("hushroom-media-")
                    .suffix(suffix)
                    .tempfile()
                {
                    Ok(file) => file,
                    Err(error) => {
                        let _ = notes_tx.send(VideoNote::Ended(Some(format!(
                            "Hushroom couldn't keep the video: {error}"
                        ))));
                        return;
                    }
                };
                use std::io::Write as _;
                if let Err(error) = file.write_all(&bytes).and_then(|()| file.flush()) {
                    let _ = notes_tx.send(VideoNote::Ended(Some(format!(
                        "Hushroom couldn't keep the video: {error}"
                    ))));
                    return;
                }
                drop(bytes);
                let Some(frames_path) = frames.path() else {
                    let _ = notes_tx.send(VideoNote::Ended(Some(
                        "Hushroom couldn't play this video.".into(),
                    )));
                    return;
                };
                let writer = match crate::frames::Writer::open(&frames_path) {
                    Ok(writer) => writer,
                    Err(error) => {
                        let _ = notes_tx.send(VideoNote::Ended(Some(format!(
                            "Hushroom couldn't play this video: {error:#}"
                        ))));
                        return;
                    }
                };
                frames.unlink();
                // The file is complete, so the player's reads never wait.
                let _ = worker_controls
                    .send(crate::video_player::Control::Downloaded { size: Some(size) });
                let report_notes = notes_tx.clone();
                let play_result = crate::video_player::play(
                    crate::video_player::Playing {
                        path: file.path().to_path_buf(),
                        size: Some(size),
                        width,
                        height,
                        sound: true,
                        speakers,
                        volume,
                    },
                    writer,
                    control_rx,
                    &worker_stop,
                    &mut |report| {
                        let _ = report_notes.send(VideoNote::Report(report));
                    },
                );
                let error = play_result.err().map(|error| format!("{error:#}"));
                let _ = notes_tx.send(VideoNote::Ended(error));
            })
            .await;
        });
        Self {
            video,
            controls,
            notes: Some(notes),
            stop,
            task,
        }
    }

    /// What the video next tells, or never once it has ended.
    pub(super) async fn next(&mut self) -> VideoNote {
        let Some(notes) = &mut self.notes else {
            return std::future::pending().await;
        };
        notes.recv().await.unwrap_or(VideoNote::Ended(None))
    }

    /// Applies what the player reports to the video the UI shows.
    pub(super) fn handle(&mut self, note: VideoNote) {
        match note {
            VideoNote::Report(crate::video_player::Report::Opened {
                duration_ms,
                width,
                height,
                sound,
            }) => {
                self.video.loading = false;
                self.video.duration_ms = duration_ms;
                self.video.size = Some((width, height));
                self.video.sound = sound;
            }
            VideoNote::Report(crate::video_player::Report::Finished) => {
                self.video.playing = false;
                self.video.ended = true;
            }
            VideoNote::Report(crate::video_player::Report::Needs { .. }) => {}
            VideoNote::Ended(error) => {
                self.notes = None;
                self.video.playing = false;
                self.video.loading = false;
                self.video.frames = None;
                self.video.error = error;
            }
        }
    }

    /// Applies one of the person's controls.
    pub(super) fn command(&mut self, command: VideoCommand) {
        let control = match command {
            VideoCommand::Play => {
                self.video.playing = true;
                self.video.ended = false;
                crate::video_player::Control::Play
            }
            VideoCommand::Pause => {
                self.video.playing = false;
                crate::video_player::Control::Pause
            }
            VideoCommand::Seek(time_ms) => {
                self.video.ended = false;
                crate::video_player::Control::Seek(time_ms)
            }
            // Pictures larger than the frames file holds wouldn't show.
            VideoCommand::Size { width, height } => crate::video_player::Control::Size {
                width: width.min(1920),
                height: height.min(1080),
            },
            VideoCommand::Mute(muted) => {
                self.video.muted = muted;
                crate::video_player::Control::Volume(video_gain(&self.video))
            }
            VideoCommand::Volume(volume) => {
                let volume = volume.clamp(0.0, 1.0);
                self.video.muted = volume == 0.0;
                if volume > 0.0 {
                    self.video.volume = volume;
                }
                crate::video_player::Control::Volume(video_gain(&self.video))
            }
            VideoCommand::Stop => return,
        };
        let _ = self.controls.send(control);
    }
}

impl Drop for CordnVideo {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        self.task.abort();
    }
}

/// What the video's sound is multiplied by; loudness is heard roughly as the
/// square of the slider's travel.
pub(super) fn video_gain(video: &Video) -> f32 {
    if video.muted {
        0.0
    } else {
        video.volume * video.volume
    }
}

/// What the playing video next tells, or never without one.
pub(super) async fn next_video(video: &mut Option<CordnVideo>) -> VideoNote {
    match video {
        Some(playback) => playback.next().await,
        None => std::future::pending().await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn cordn_video_stops_polling_after_end_and_keeps_error() {
        let (controls, _control_rx) = std::sync::mpsc::channel();
        let (notes_tx, notes) = tokio::sync::mpsc::unbounded_channel();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let task = tokio::spawn(async {});
        let mut playback = CordnVideo {
            video: Video {
                room: "staircase:room".into(),
                item: "msg:1".into(),
                index: 0,
                frames: None,
                duration_ms: None,
                size: None,
                loading: true,
                playing: true,
                ended: false,
                sound: false,
                muted: false,
                volume: 1.0,
                error: None,
            },
            controls,
            notes: Some(notes),
            stop,
            task,
        };

        notes_tx
            .send(VideoNote::Ended(Some("unsupported codec".into())))
            .unwrap();
        drop(notes_tx);

        let note = playback.next().await;
        playback.handle(note);
        assert_eq!(playback.video.error.as_deref(), Some("unsupported codec"));
        assert!(!playback.video.playing);
        assert!(!playback.video.loading);

        // Once ended and the sender dropped, next() must pend rather than spin
        // and overwrite the error.
        let again = tokio::time::timeout(
            std::time::Duration::from_millis(20),
            playback.next(),
        )
        .await;
        assert!(again.is_err(), "ended video must not wake in a tight loop");
        assert_eq!(playback.video.error.as_deref(), Some("unsupported codec"));
    }
}
