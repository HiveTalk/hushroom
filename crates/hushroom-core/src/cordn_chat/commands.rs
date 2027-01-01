//! Carrying out `chat::Command`s that name one of this network's rooms: opening
//! rooms, sending, editing, reacting, history, attachments and the rest.

use super::*;
use crate::chat::OutgoingFile;
use hushroom_cordn::runtime::{Caption, EmojiFile};
use hushroom_cordn::runtime::SaveMediaError;

/// How long signing out waits for the coordinators to take the account's
/// key packages back.
const SIGN_OUT_WAIT: std::time::Duration = std::time::Duration::from_secs(4);

impl Cordn {
    /// Execute a routed command. Returns `false` when logged out.
    pub(crate) async fn command(
        &mut self,
        command: Command,
        events: &UnboundedSender<Event>,
    ) -> bool {
        match command {
            Command::Open(room) => self.on_open(room, events).await,
            Command::CloseRoom => {
                if self.video.take().is_some() {
                    let _ = events.send(Event::Video(None));
                }
                if self.voice_audio.take().is_some() {
                    self.voice_playback = None;
                    let _ = events.send(Event::VoiceMessage(None));
                }
                self.open_room = None;
                self.visible_items = None;
                self.previews.clear_protected();
                self.open_missing_previews.clear();
                self.open_unread_hint = None;
                self.preview_queue.clear();
                self.dirty_preview_rooms.clear();
            }
            Command::MarkRead { room } => self.on_mark_read(room, events).await,
            Command::Earlier(room) => self.on_earlier(room, events),
            Command::Later(room) => self.on_later(room, events),
            Command::Around { room, item } => self.on_around(room, item, events),
            Command::Present(room) => {
                if parse_room(&room).is_some() {
                    if !self.open_window.present() {
                        self.open_window = TimelineWindow::opening();
                    }
                    self.publish_timeline(&room, events);
                }
            }
            Command::VisibleMessages {
                room,
                items,
                at_end,
                read_through,
            } => {
                if self.open_room.as_deref() == Some(room.as_str()) {
                    let at_end = at_end && self.open_window.present();
                    let was_at_end = self.visible_items.as_ref().is_some_and(|v| v.2);
                    if at_end && !was_at_end {
                        self.on_mark_read(room.clone(), events).await;
                    } else if !at_end
                        && let Some(gid) = parse_room(&room)
                        && let Some(eid) = read_through.as_deref().and_then(parse_item)
                        && self.runtime.mark_group_read_through(gid, eid).unwrap_or(false)
                        && let Ok(Some(info)) = self.runtime.store_group_info(gid)
                    {
                        let _ = events.send(Event::ReadProgress {
                            room: room.clone(),
                            unread: info.unread_count.into(),
                            mentions: info.mention_count.into(),
                        });
                    }
                    self.visible_items = Some((room, items, at_end));
                    self.schedule_open_previews();
                }
            }
            Command::Typing { .. }
            | Command::SaveDraft { .. } => {}
            Command::FindPeople { query } => self.on_find_people(query, events).await,
            Command::Send {
                room,
                body,
                reply,
                files,
                ..
            } => self.on_send(room, body, reply, files, events).await,
            Command::Edit { room, item, body } => self.on_edit(room, item, body, events).await,
            Command::Delete { room, item } => self.on_delete(room, item, events).await,
            Command::React { room, item, key } => self.on_react(room, item, key, events).await,
            Command::Reactors {
                room,
                item,
                key,
                after,
                limit,
            } => self.on_reactors(room, item, key, after, limit, events),
            Command::Pin { room, item, pinned } => self.on_pin(room, item, pinned, events).await,
            Command::SendPoll { room, poll } => self.on_send_poll(room, poll).await,
            Command::Vote {
                room,
                item,
                answers,
            } => self.on_vote(room, item, answers, events).await,
            Command::Voters {
                room,
                item,
                answer,
                after,
                limit,
            } => self.on_voters(room, item, answer, after, limit, events),
            Command::Forward {
                room,
                item,
                target,
                note,
                ..
            } => self.on_forward(room, item, target, note, events).await,
            Command::SaveAttachment {
                room,
                item,
                index,
                path,
            } => self.on_save_attachment(room, item, index, path, events).await,
            Command::CopyAttachment { room, item, index } => self.on_copy_attachment(room, item, index, events).await,
            Command::ViewImage { room, item, index } => self.on_view_image(room, item, index, events).await,
            Command::SharpImage {
                room,
                item,
                index,
                side,
            } => self.on_sharp_image(room, item, index, side),
            Command::PlayVideo {
                room,
                item,
                index,
                width,
                height,
                speakers,
            } => {
                if self.voice_audio.take().is_some() {
                    self.voice_playback = None;
                    let _ = events.send(Event::VoiceMessage(None));
                }
                self.play_video(room, item, index, (width, height), speakers, events);
            }
            Command::PlayVoiceMessage {
                room,
                item,
                speakers,
                tuning,
            } => {
                if self.video.take().is_some() {
                    let _ = events.send(Event::Video(None));
                }
                self.play_voice_message(room, item, speakers, tuning, events);
            }
            Command::PauseVoiceMessage => {
                self.pause_voice_message(events);
            }
            Command::Video(VideoCommand::Stop) => {
                if self.video.take().is_some() {
                    let _ = events.send(Event::Video(None));
                }
            }
            Command::Video(command) => self.on_video(command, events),
            Command::RetrySync => self.on_retry_sync().await,
            Command::Logout => {
                // Nobody should be invited through a device that has
                // stopped reading, so its key packages are taken back from
                // the coordinators first. One that does not answer in time
                // keeps them; signing out does not wait for it.
                let _ = tokio::time::timeout(
                    SIGN_OUT_WAIT,
                    self.runtime.withdraw_key_packages(),
                )
                .await;
                self.tasks.abort_all();
                return false;
            }
            Command::Park => {
                // Switching to another account parks this one rather than
                // signing it out: its key packages stay published for the
                // next resume, so only the work in flight is let go.
                self.tasks.abort_all();
                return false;
            }
            Command::Cordn(sc) => {
                self.handle_cordn_command(sc, events).await;
            }
            Command::Pictures(urls) => {
                self.fetch_pictures(urls);
            }
            Command::MediaPrivacy(media) => {
                let refetch = media.auto_load != self.media_gate.privacy.auto_load;
                self.media_gate.privacy = media;
                // The open room's rows gain or lose their Load buttons, and
                // its previews are queued again, or stop being.
                if refetch && let Some(room) = self.open_room.clone() {
                    self.publish_timeline(&room, events);
                }
            }
            Command::LoadMedia { item, index } => {
                if self.media_gate.reveal(&item, index)
                    && let Some(room) = self.open_room.clone()
                {
                    self.publish_timeline(&room, events);
                }
            }
            Command::Expressions(shortcodes) => {
                self.want_expressions(shortcodes);
            }
            Command::LastMessages(wanted) => {
                if std::mem::replace(&mut self.last_messages, wanted) != wanted {
                    if !wanted {
                        self.last_shown
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .clear();
                    }
                    self.publish_lists(events);
                }
            }
            Command::EmbeddedNotes(shown) => {
                // The open room's links become cards, or cards links.
                if std::mem::replace(&mut self.embedded_notes, shown) != shown
                    && let Some(room) = self.open_room.clone()
                {
                    self.publish_timeline(&room, events);
                }
            }
            _ => {}
        }
        true
    }

    pub(super) fn persist_folders(&mut self, folders: FolderDoc, events: &UnboundedSender<Event>) {
        if let Err(e) = self.runtime.save_folders(&folders) {
            let _ = events.send(Event::Error(format!("Couldn't save folders: {e}")));
            return;
        }
        self.publish_lists(events);
        self.publish_snapshot(events);
        self.watch_mute_ends();
        if self.runtime.md_config().map(|c| c.enabled).unwrap_or(false) {
            let rt = self.runtime.clone();
            let done_tx = self.done_tx.clone();
            self.tasks.spawn(async move {
                if rt.sync_folders().await.unwrap_or(false) {
                    let _ = done_tx.send(Done::RefreshSnapshot);
                }
            });
        }
    }
}

impl Cordn {
    /// Waits for the timed mute that ends soonest, then publishes the rooms
    /// again, so a room stops showing muted, and holding back its
    /// notifications, when its mute runs out rather than at the next message.
    pub(super) fn watch_mute_ends(&mut self) {
        let now = (crate::clock::now_ms() / 1000) as i64;
        let next = self
            .runtime
            .store_folders()
            .ok()
            .and_then(|folders| folders.next_mute_end(now));
        if next == self.mute_ends_at {
            return;
        }
        self.mute_ends_at = next;
        if let Some(at) = next {
            let done_tx = self.done_tx.clone();
            let wait = std::time::Duration::from_secs(u64::try_from(at - now).unwrap_or(0) + 1);
            self.tasks.spawn(async move {
                tokio::time::sleep(wait).await;
                let _ = done_tx.send(Done::MuteEnded);
            });
        }
    }
}

/// One method for each command above, carried out as it was in the match.
impl Cordn {
    async fn on_open(&mut self, room: String, events: &UnboundedSender<Event>) {
        if self.open_room.as_deref() != Some(room.as_str()) {
            if self.video.take().is_some() {
                let _ = events.send(Event::Video(None));
            }
            if self.voice_audio.take().is_some() {
                self.voice_playback = None;
                let _ = events.send(Event::VoiceMessage(None));
            }
            self.previews.clear_protected();
            self.open_missing_previews.clear();
            self.open_unread_hint = None;
            self.preview_queue.clear();
            self.dirty_preview_rooms.clear();
        }
        if let Some(gid) = parse_room(&room).map(str::to_owned) {
            self.visible_items = None;
            self.open_window = TimelineWindow::opening();
            if let Ok(Some(info)) = self.runtime.store_group_info(&gid)
                && info.unread_count > 0
            {
                self.open_window = self.open_window_for(&gid, info.last_read_cursor);
            }
            self.open_room = Some(room.clone());
            // Opening is not a read receipt. Wait for the laid-out viewport.
            self.publish_room(&room, events);
            if self.open_missing_previews.is_empty() && self.open_window.present() {
                self.on_mark_read(room.clone(), events).await;
            }
            let _ = events.send(Event::HistoryLoaded {
                room: room.clone(),
                direction: Direction::Latest,
                history: History::Loaded {
                    start: self.open_window_reaches_start(&gid),
                    present: self.open_window.present(),
                },
            });
            if let Ok(Some(group)) = self.runtime.store_group(&gid) {
                let pks = group_member_pubkeys(&group);
                let rt = self.runtime.clone();
                let gid_sync = gid.clone();
                self.tasks.spawn(async move {
                    let _ = rt.catch_up_group(&gid_sync).await;
                    if !pks.is_empty() {
                        let _ = rt.fetch_profiles(&pks).await;
                    }
                });
            }
        } else {
            self.open_room = None;
        }
    }

    async fn on_mark_read(&mut self, room: String, events: &UnboundedSender<Event>) {
        if let Some(gid) = parse_room(&room) {
            let _ = self.runtime.mark_group_read(gid);
            self.publish_lists(events);
            if self.runtime.md_config().map(|c| c.enabled).unwrap_or(false) {
                let rt = self.runtime.clone();
                self.tasks.spawn(async move {
                    let _ = rt.sync_read_marks().await;
                });
            }
        }
    }

    fn on_earlier(&mut self, room: String, events: &UnboundedSender<Event>) {
        let Some(gid) = parse_room(&room).map(str::to_owned) else {
            return;
        };
        if self.open_room.as_deref() == Some(room.as_str()) {
            self.open_window_step_back(&gid);
            self.publish_timeline(&room, events);
        }
        let _ = events.send(Event::HistoryLoaded {
            direction: Direction::Earlier,
            history: History::Loaded {
                start: self.open_window_reaches_start(&gid),
                present: self.open_window.present(),
            },
            room,
        });
    }

    fn on_later(&mut self, room: String, events: &UnboundedSender<Event>) {
        if self.open_room.as_ref() == Some(&room) && let Some(gid) = parse_room(&room) {
            if let TimelineWindow::Page { limit, .. } = &mut self.open_window {
                *limit += timeline::TIMELINE_PAGE;
                self.publish_timeline(&room, events);
            }
            let _ = events.send(Event::HistoryLoaded {
                direction: Direction::Later,
                history: History::Loaded {
                    start: self.open_window_reaches_start(gid),
                    present: self.open_window.present(),
                },
                room,
            });
        }
    }

    fn on_around(&mut self, room: String, item: String, events: &UnboundedSender<Event>) {
        if let Some(gid) = parse_room(&room).map(str::to_owned) {
            if self.open_room.as_deref() == Some(room.as_str())
                && let Some(eid) = parse_item(&item)
            {
                self.open_window_reach(&gid, eid);
            }
            // The application drops timelines until it hears that the
            // window is ready, and shows the one that comes after.
            let _ = events.send(Event::HistoryLoaded {
                room: room.clone(),
                direction: Direction::Around,
                history: History::Loaded {
                    start: self.open_window_reaches_start(&gid),
                    present: self.open_window.present(),
                },
            });
            self.publish_timeline(&room, events);
        }
    }

    async fn on_find_people(&mut self, query: String, events: &UnboundedSender<Event>) {
        let people = search_people_in(&self.runtime, &query);
        let _ = events.send(Event::People {
            query: query.clone(),
            people,
        });
        let q_trimmed = query.trim().to_owned();
        if !q_trimmed.is_empty() {
            let pass = self.people_pass.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            let latest = self.people_pass.clone();
            let rt = self.runtime.clone();
            let ev = events.clone();
            let hint_target = links::parse_user_target(&q_trimmed);
            self.tasks.spawn(async move {
                // One of these waits for every keystroke; the relay is
                // asked only once the typing has rested.
                tokio::time::sleep(std::time::Duration::from_millis(350)).await;
                if latest.load(std::sync::atomic::Ordering::Relaxed) != pass {
                    return;
                }
                if let Some((pk, relays)) = hint_target
                    && !relays.is_empty()
                {
                    let _ = rt.fetch_profiles_with_hints(&[pk], &relays).await;
                }
                if rt.search_people(&q_trimmed).await.is_ok() {
                    let updated = search_people_in(&rt, &query);
                    let _ = ev.send(Event::People {
                        query,
                        people: updated,
                    });
                }
            });
        }
    }

    async fn on_send(
        &mut self,
        room: String,
        body: String,
        reply: Option<String>,
        files: Vec<OutgoingFile>,
        events: &UnboundedSender<Event>,
    ) {
        let Some(gid) = parse_room(&room).map(str::to_owned) else {
            let _ = events.send(Event::SendResult {
                room,
                body,
                result: Err("That isn't a Cordn room.".to_string()),
            });
            return;
        };
        let reply_target = reply
            .as_deref()
            .and_then(parse_item)
            .and_then(|eid| self.find_message_target(&gid, eid));
        let rt = self.runtime.clone();
        let ev = events.clone();
        let done_tx = self.done_tx.clone();
        // Where the custom emoji and GIFs the message names come from: their
        // files aren't kept, so each is fetched again to send.
        let known_sources: HashMap<String, ExpressionSource> = Nip30::extract_shortcodes(&body)
            .into_iter()
            .chain(
                files
                    .iter()
                    .flat_map(|file| Nip30::extract_shortcodes(&file.caption)),
            )
            .filter_map(|sc| Some((sc.clone(), self.expression_source(&sc)?)))
            .collect();
        let mut known_emoji_urls: HashMap<String, String> = HashMap::new();
        for pack in &self.emoji_packs {
            for e in &pack.emoji {
                if e.url.starts_with("http://") || e.url.starts_with("https://") {
                    known_emoji_urls
                        .entry(e.name.clone())
                        .or_insert_with(|| e.url.clone());
                }
            }
        }
        for g in &self.user_gifs {
            if g.url.starts_with("http://") || g.url.starts_with("https://") {
                known_emoji_urls
                    .entry(g.shortcode.clone())
                    .or_insert_with(|| g.url.clone());
            }
        }
        self.tasks.spawn(async move {
            let mut send_err: Option<String> = None;
            let mut final_body = body.clone();
            // The `emoji-media` tags of the files shrunk inline: they go with
            // the text, which names them.
            let mut inline_tags: Vec<Vec<String>> = Vec::new();
            let mut inline_shortcodes: HashSet<String> = HashSet::new();
            // Each named emoji's picture, fetched once for the whole send:
            // the text and every caption that names it use the same.
            let mut emoji_files: HashMap<String, Option<(String, Vec<u8>)>> = HashMap::new();

            let (inline_files, full_files): (Vec<_>, Vec<_>) =
                files.into_iter().partition(|f| f.shrink_inline);

            // 1. Upload any staged files toggled with "Shrink Inline" as `emoji-media` + `:shortcode:`.
            for file in &inline_files {
                match std::fs::read(&file.path) {
                    Ok(bytes) => {
                        let filename = file
                            .path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "emoji.gif".into());
                        let mime = mime_for_path(&file.path);
                        let shortcode = sanitize_shortcode(&filename);
                        match rt
                            .prepare_emoji_media_tag(
                                &gid, &shortcode, &filename, mime, &bytes,
                            )
                            .await
                        {
                            Ok(tag) => {
                                inline_tags.push(tag);
                                inline_shortcodes.insert(shortcode.clone());
                                let token = format!(":{shortcode}:");
                                if !final_body.contains(&token) {
                                    if !final_body.is_empty() && !final_body.ends_with(' ')
                                    {
                                        final_body.push(' ');
                                    }
                                    final_body.push_str(&token);
                                }
                                let pic = decode_expression_preview(&bytes).map(Arc::new);
                                let _ = done_tx.send(Done::EmojiLoaded {
                                    shortcode,
                                    picture: pic,
                                });
                            }
                            Err(err) => {
                                tracing::warn!(%err, "failed to upload shrunk inline media");
                                send_err = Some(
                                    "Couldn't upload inline emoji/GIF. Check Blossom connection.".to_string(),
                                );
                                break;
                            }
                        }
                    }
                    Err(err) => {
                        tracing::warn!(%err, "failed to read outgoing inline file");
                        send_err = Some("Couldn't read the selected file.".to_string());
                        break;
                    }
                }
            }

            // 2. Upload any full-size attachments (`imeta`), one message each,
            // as cordn.net sends them: the first carries the text, unless it
            // has a caption of its own; the rest carry their own captions.
            // Each caption's custom emoji go on its file's message, sealed
            // under the file's key.
            let captions = crate::chat::file_captions(&final_body, &full_files);
            let text_apart = crate::chat::text_goes_apart(&final_body, &full_files);
            if send_err.is_none() {
                for (idx, (file, caption)) in full_files.iter().zip(&captions).enumerate() {
                    match std::fs::read(&file.path) {
                        Ok(bytes) => {
                            let filename = file
                                .path
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| "file".into());
                            let mime = mime_for_path(&file.path);
                            let dim = if mime.starts_with("image/") {
                                image::image_dimensions(&file.path)
                                    .ok()
                                    .map(|(w, h)| format!("{w}x{h}"))
                            } else {
                                None
                            };
                            let rto = if idx == 0 {
                                reply_target.as_ref()
                            } else {
                                None
                            };
                            let carries_text = idx == 0 && !text_apart;
                            let mut sent_caption = Caption {
                                text: caption.clone(),
                                ..Caption::default()
                            };
                            let named = caption_emoji(
                                &rt,
                                caption,
                                &inline_shortcodes,
                                &known_sources,
                                &known_emoji_urls,
                                &mut emoji_files,
                            )
                            .await;
                            sent_caption.emoji = named.0;
                            sent_caption.tags = named.1;
                            if carries_text {
                                sent_caption.tags.extend(inline_tags.drain(..));
                            }
                            if let Err(err) = rt
                                .send_media_captioned(
                                    &gid,
                                    &filename,
                                    mime,
                                    &bytes,
                                    dim.as_deref(),
                                    sent_caption,
                                    rto,
                                )
                                .await
                            {
                                tracing::warn!(%err, "failed to upload Cordn media");
                                send_err = Some(match &err {
                                    RuntimeError::Blossom(detail) => {
                                        attachment_failure_message(
                                            &filename,
                                            bytes.len() as u64,
                                            detail,
                                        )
                                    }
                                    _ => "Couldn't send attachment. Check Blossom/relay connection."
                                        .to_string(),
                                });
                                break;
                            }
                        }
                        Err(err) => {
                            tracing::warn!(%err, "failed to read outgoing Cordn file");
                            send_err = Some("Couldn't read the selected file.".to_string());
                            break;
                        }
                    }
                }
            }

            // 3. The text as a message of its own, when no file carried it:
            // there are none, or the first has a caption of its own.
            if send_err.is_none() && text_apart {
                let (emoji, mut tags) = caption_emoji(
                    &rt,
                    &final_body,
                    &inline_shortcodes,
                    &known_sources,
                    &known_emoji_urls,
                    &mut emoji_files,
                )
                .await;
                for file in emoji {
                    if let Ok(tag) = rt
                        .prepare_emoji_media_tag(
                            &gid,
                            &file.shortcode,
                            &file.filename,
                            &file.mime,
                            &file.bytes,
                        )
                        .await
                    {
                        tags.push(tag);
                    }
                }
                let mut extra_tags = std::mem::take(&mut inline_tags);
                extra_tags.append(&mut tags);
                if let Err(err) = rt
                    .send_text_with_extra_tags(
                        &gid,
                        &final_body,
                        reply_target.as_ref(),
                        extra_tags,
                    )
                    .await
                {
                    tracing::warn!(%err, "failed to send Cordn message");
                    send_err =
                        Some("Couldn't send message. Check your connection and retry.".to_string());
                }
            }
            let _ = ev.send(Event::SendResult {
                room,
                body,
                result: match send_err {
                    None => Ok(()),
                    Some(msg) => Err(msg),
                },
            });
        });
    }

    async fn on_edit(
        &mut self,
        room: String,
        item: String,
        body: String,
        events: &UnboundedSender<Event>,
    ) {
        let (Some(gid), Some(target)) = (
            parse_room(&room),
            parse_item(&item).and_then(|eid| self.find_message_target(parse_room(&room)?, eid)),
        ) else {
            let _ = events.send(Event::EditResult {
                room,
                item,
                result: Err("Message can't be edited.".into()),
            });
            return;
        };
        let gid = gid.to_owned();
        let rt = self.runtime.clone();
        let ev = events.clone();
        self.tasks.spawn(async move {
            let result = rt
                .send_edit(&gid, &target, &body)
                .await
                .map(|_| ())
                .map_err(|e| format!("Couldn't edit message: {e}"));
            let _ = ev.send(Event::EditResult { room, item, result });
        });
    }

    async fn on_delete(&mut self, room: String, item: String, events: &UnboundedSender<Event>) {
        let (Some(gid), Some(target)) = (
            parse_room(&room),
            parse_item(&item).and_then(|eid| self.find_message_target(parse_room(&room)?, eid)),
        ) else {
            return;
        };
        let gid = gid.to_owned();
        let rt = self.runtime.clone();
        let ev = events.clone();
        self.tasks.spawn(async move {
            if let Err(e) = rt.send_delete(&gid, &target).await {
                let _ = ev.send(Event::RoomError {
                    room,
                    message: format!("Couldn't delete message: {e}"),
                });
            }
        });
    }

    async fn on_react(
        &mut self,
        room: String,
        item: String,
        key: String,
        events: &UnboundedSender<Event>,
    ) {
        let (Some(gid), Some(eid)) = (parse_room(&room), parse_item(&item)) else {
            return;
        };
        let Some(target) = self.find_message_target(gid, eid) else {
            return;
        };
        let gid = gid.to_owned();
        let eid = eid.to_owned();
        let rt = self.runtime.clone();
        let ev = events.clone();

        // Check if the current account has already reacted with this emoji (toggle undo/withdrawal)
        let stored = self.runtime.store_messages_from(&gid, &eid).unwrap_or_default();
        let msg_refs: Vec<super::MsgRef<'_>> = stored.iter().map(super::MsgRef).collect();
        let annotations = AnnotationIndex::build(&msg_refs);
        let own_pk = self.runtime.pubkey_hex();
        let existing_reaction_event_id = annotations
            .reactions
            .get(&eid)
            .and_then(|entries| entries.iter().find(|e| e.emoji == key))
            .and_then(|entry| {
                entry
                    .event_ids
                    .iter()
                    .find(|(author, _)| author.eq_ignore_ascii_case(&own_pk))
                    .map(|(_, ev_id)| ev_id.clone())
            });

        if let Some(existing_ev_id) = existing_reaction_event_id {
            self.tasks.spawn(async move {
                let delete_target = hushroom_cordn::chat::references::MessageTarget {
                    id: existing_ev_id,
                    pubkey: own_pk,
                    kind: hushroom_cordn::chat::kinds::KIND_REACTION,
                    tags: vec![],
                };
                if let Err(e) = rt.send_delete(&gid, &delete_target).await {
                    let _ = ev.send(Event::RoomError {
                        room,
                        message: format!("Couldn't remove reaction: {e}"),
                    });
                }
            });
            return;
        }

        let source = key
            .trim()
            .strip_prefix(':')
            .and_then(|s| s.strip_suffix(':'))
            .and_then(|sc| self.expression_source(sc));
        self.tasks.spawn(async move {
            let mut extra_tags = Vec::new();
            let trimmed = key.trim();
            if let Some(sc) = trimmed.strip_prefix(':').and_then(|s| s.strip_suffix(':'))
                && !sc.is_empty()
            {
                let cached = expression_file(&rt, sc, source.as_ref()).await;
                if let Some((mime, bytes)) = cached {
                    let ext = if mime == "image/gif" {
                        "gif"
                    } else if mime == "image/webp" {
                        "webp"
                    } else {
                        "png"
                    };
                    if let Ok(tag) = rt
                        .prepare_emoji_media_tag(
                            &gid,
                            sc,
                            &format!("{sc}.{ext}"),
                            &mime,
                            &bytes,
                        )
                        .await
                    {
                        extra_tags.push(tag);
                    }
                }
            }
            if let Err(e) = rt
                .send_react_with_extra_tags(&gid, &target, &key, extra_tags)
                .await
            {
                let _ = ev.send(Event::RoomError {
                    room,
                    message: format!("Couldn't react: {e}"),
                });
            }
        });
    }

    fn on_reactors(
        &mut self,
        room: String,
        item: String,
        key: String,
        after: Option<String>,
        limit: u32,
        events: &UnboundedSender<Event>,
    ) {
        let reactors = self.list_reactors(&room, &item, &key);
        let _ = events.send(Event::Reactors {
            room,
            item,
            key,
            after,
            limit,
            result: Ok(reactors),
        });
    }

    async fn on_pin(
        &mut self,
        room: String,
        item: String,
        pinned: bool,
        events: &UnboundedSender<Event>,
    ) {
        let (Some(gid), Some(target)) = (
            parse_room(&room),
            parse_item(&item).and_then(|eid| self.find_message_target(parse_room(&room)?, eid)),
        ) else {
            return;
        };
        let gid = gid.to_owned();
        let rt = self.runtime.clone();
        let ev = events.clone();
        self.tasks.spawn(async move {
            if let Err(e) = rt.send_pin(&gid, &target, pinned).await {
                let _ = ev.send(Event::RoomError {
                    room,
                    message: format!("Couldn't update pin: {e}"),
                });
            }
        });
    }

    async fn on_send_poll(&mut self, room: String, poll: NewPoll) {
        let Some(gid) = parse_room(&room).map(str::to_owned) else {
            return;
        };
        let draft = new_poll_to_draft(&poll);
        let rt = self.runtime.clone();
        let done_tx = self.done_tx.clone();
        self.tasks.spawn(async move {
            let result = rt
                .send_poll(&gid, &draft)
                .await
                .map(|_| ())
                .map_err(|e| format!("Couldn't create poll: {e}"));
            let _ = done_tx.send(Done::PollPosted { room, result });
        });
    }

    async fn on_vote(
        &mut self,
        room: String,
        item: String,
        answers: Vec<u64>,
        events: &UnboundedSender<Event>,
    ) {
        let (Some(gid), Some(eid)) = (parse_room(&room), parse_item(&item)) else {
            return;
        };
        let Ok(Some(msg)) = self.runtime.store_message(gid, eid) else {
            return;
        };
        let msg = &msg;
        let Some(def) = polls::parse_definition(msg.kind, &msg.content, &msg.tags) else {
            return;
        };
        let target = message_target(msg);
        let option_ids: Vec<String> = answers
            .into_iter()
            .filter_map(|idx| def.options.get(idx as usize).map(|opt| opt.id.clone()))
            .collect();
        let gid = gid.to_owned();
        let rt = self.runtime.clone();
        let ev = events.clone();
        self.tasks.spawn(async move {
            if let Err(e) = rt.send_vote(&gid, &target, &option_ids, Some(&def)).await {
                let _ = ev.send(Event::RoomError {
                    room,
                    message: format!("Couldn't submit vote: {e}"),
                });
            }
        });
    }

    fn on_voters(
        &mut self,
        room: String,
        item: String,
        answer: u64,
        after: Option<String>,
        limit: u32,
        events: &UnboundedSender<Event>,
    ) {
        let voters = self.list_poll_voters(&room, &item, answer);
        let _ = events.send(Event::Reactors {
            room,
            item,
            key: answer.to_string(),
            after,
            limit,
            result: Ok(voters),
        });
    }

    async fn on_forward(
        &mut self,
        room: String,
        item: String,
        target: String,
        note: Option<String>,
        events: &UnboundedSender<Event>,
    ) {
        let (Some(src_gid), Some(src_eid), Some(dst_gid)) =
            (parse_room(&room), parse_item(&item), parse_room(&target))
        else {
            let _ = events.send(Event::Forwarded {
                room: target,
                result: Err(ForwardFailure::Forward(
                    "Forwarding only supports Cordn groups.".into(),
                )),
            });
            return;
        };
        let (body, imetas, media_key) = match self.runtime.store_message(src_gid, src_eid) {
            Ok(Some(m)) => {
                let mut imetas: Vec<MediaReference> =
                    m.tags.iter().filter_map(|t| Imeta::parse(t)).collect();
                // A reference written without a scheme fetches from the
                // account's own media server, as when it is shown.
                for im in &mut imetas {
                    if !im.url.starts_with("http://")
                        && !im.url.starts_with("https://")
                        && let Some(base) = self.default_blossom_base()
                    {
                        im.url = format!("{base}/{}", im.plaintext_hash_hex);
                    }
                }
                // Sealed media opens with the key its message kept, or the
                // group's current one, as when it is shown.
                let key = m.media_key.or_else(|| {
                    self.runtime
                        .store_group(src_gid)
                        .ok()
                        .flatten()
                        .and_then(|group| {
                            CordnGroup::restore_snapshot(&group.state_bytes)
                                .ok()
                                .and_then(|cg| cg.exporter_encrypted_media().ok())
                                .map(|k| k.to_vec())
                        })
                });
                (m.content, imetas, key)
            }
            _ => (String::new(), vec![], None),
        };
        let dst_gid = dst_gid.to_owned();
        let rt = self.runtime.clone();
        let ev = events.clone();
        self.tasks.spawn(async move {
            let res = async {
                if imetas.is_empty() {
                    rt.send_text(&dst_gid, &body, None)
                        .await
                        .map(|_| ())
                        .map_err(|e| ForwardFailure::Forward(e.to_string()))?;
                } else {
                    // A group opens its sealed media with a key it derives,
                    // so the reference alone would not open in the target:
                    // each file is opened here and sealed again under the
                    // target's own key, the first carrying the message's
                    // text as its caption, as the send of one does.
                    let Some(key) = media_key else {
                        return Err(ForwardFailure::Forward(
                            "The key this message's files were sealed with isn't held.".into(),
                        ));
                    };
                    for (idx, im) in imetas.iter().enumerate() {
                        let bytes = rt.download_media(im, &key).await.map_err(|e| {
                            ForwardFailure::Forward(format!(
                                "could not download {}: {e}",
                                im.filename
                            ))
                        })?;
                        let caption = Caption {
                            text: if idx == 0 { body.clone() } else { String::new() },
                            ..Caption::default()
                        };
                        rt.send_media_captioned(
                            &dst_gid,
                            &im.filename,
                            &im.mime,
                            &bytes,
                            im.dim.as_deref(),
                            caption,
                            None,
                        )
                        .await
                        .map_err(|e| {
                            ForwardFailure::Forward(format!(
                                "could not send {}: {e}",
                                im.filename
                            ))
                        })?;
                    }
                }
                match note {
                    Some(n) if !n.trim().is_empty() => rt
                        .send_text(&dst_gid, &n, None)
                        .await
                        .map(|_| ())
                        .map_err(|e| ForwardFailure::Note(e.to_string())),
                    _ => Ok(()),
                }
            }
            .await;
            let _ = ev.send(Event::Forwarded {
                room: target,
                result: res,
            });
        });
    }

    async fn on_save_attachment(
        &mut self,
        room: String,
        item: String,
        index: usize,
        path: PathBuf,
        events: &UnboundedSender<Event>,
    ) {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let Some((_, mref, Some(media_key))) = self.attachment_ref(&room, &item, index)
        else {
            let _ = events.send(Event::Saved {
                room,
                name,
                result: Err("That attachment is no longer available."),
            });
            return;
        };
        let rt = self.runtime.clone();
        let done_tx = self.done_tx.clone();
        const WRITE_FAILED: &str = "Could not write the file to disk.";
        const FETCH_FAILED: &str = "Could not download and decrypt this attachment.";
        self.tasks.spawn(async move {
            let result = match media_key {
                // Streamed to disk as it downloads: see `save_media`.
                MediaKey::Sealed(key) => match rt.save_media(&mref, &key, &path).await {
                    Ok(()) => Ok(()),
                    Err(SaveMediaError::Write(err)) => {
                        tracing::warn!(%err, "could not write a saved attachment");
                        Err(WRITE_FAILED)
                    }
                    Err(SaveMediaError::Download(err)) => {
                        tracing::warn!(%err, "could not download a saved attachment");
                        Err(FETCH_FAILED)
                    }
                },
                // A linked picture or video is held whole anyway, within its
                // limit; it still takes its name only once it is written.
                MediaKey::Linked => match rt.download_linked_media(&mref).await {
                    Ok(bytes) => tokio::task::spawn_blocking(move || {
                        hushroom_cordn::part_file::write_whole(&path, &bytes)
                    })
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .ok_or(WRITE_FAILED),
                    Err(_) => Err(FETCH_FAILED),
                },
            };
            let _ = done_tx.send(Done::Saved { room, name, result });
        });
    }

    async fn on_copy_attachment(
        &mut self,
        room: String,
        item: String,
        index: usize,
        events: &UnboundedSender<Event>,
    ) {
        let Some((_, mref, Some(media_key))) = self.attachment_ref(&room, &item, index)
        else {
            let _ = events.send(Event::Copied(Err(
                "That attachment is no longer available.",
            )));
            return;
        };
        let rt = self.runtime.clone();
        let done_tx = self.done_tx.clone();
        self.tasks.spawn(async move {
            let bytes = match media_key.fetch(&rt, &mref).await {
                Ok(bytes) => Ok(bytes),
                Err(_) => Err("Could not download and decrypt this image."),
            };
            let _ = done_tx.send(Done::Copied(bytes));
        });
    }

    async fn on_view_image(
        &mut self,
        room: String,
        item: String,
        index: usize,
        events: &UnboundedSender<Event>,
    ) {
        let Some((_, mref, Some(media_key))) = self.attachment_ref(&room, &item, index)
        else {
            let _ = events.send(Event::Image {
                room,
                item,
                index,
                picture: Err("This image is no longer available."),
            });
            return;
        };
        let rt = self.runtime.clone();
        let done_tx = self.done_tx.clone();
        self.tasks.spawn(async move {
            let picture = match media_key.fetch(&rt, &mref).await {
                Ok(bytes) => tokio::task::spawn_blocking(move || decode_view(&bytes))
                    .await
                    .ok()
                    .flatten()
                    .map(Arc::new)
                    .ok_or("Hushroom can't show this image. Save it to open it elsewhere."),
                Err(_) => Err("Hushroom couldn't download and decrypt this image."),
            };
            let _ = done_tx.send(Done::ImageLoaded {
                room,
                item,
                index,
                picture,
            });
        });
    }

    /// The picture decoded again larger, off this task: a sealed one comes
    /// from the media cache when this device keeps it, as it does once the
    /// viewer has shown it.
    /// Always answers, with no picture when there is none to decode: the
    /// viewer asks for one decode at a time and waits for this.
    fn on_sharp_image(&mut self, room: String, item: String, index: usize, side: u32) {
        let done_tx = self.done_tx.clone();
        let Some((_, mref, Some(media_key))) = self.attachment_ref(&room, &item, index) else {
            let _ = done_tx.send(Done::SharpLoaded {
                room,
                item,
                index,
                side,
                picture: None,
            });
            return;
        };
        // Answered with the side asked, which the viewer waits on.
        let most = side.min(crate::chat::SHARP_VIEW_MOST);
        let rt = self.runtime.clone();
        self.tasks.spawn(async move {
            let picture = match media_key.fetch(&rt, &mref).await {
                Ok(bytes) => tokio::task::spawn_blocking(move || {
                    crate::chat::decode_shown_picture(&bytes, most)
                })
                .await
                .ok()
                .flatten()
                .map(Arc::new),
                Err(_) => None,
            };
            let _ = done_tx.send(Done::SharpLoaded {
                room,
                item,
                index,
                side,
                picture,
            });
        });
    }

    fn on_video(&mut self, command: VideoCommand, events: &UnboundedSender<Event>) {
        if let Some(playback) = &mut self.video {
            playback.command(command);
            self.video_sound = (playback.video.volume, playback.video.muted);
            let _ = events.send(Event::Video(Some(playback.video.clone())));
        }
    }

    async fn on_retry_sync(&mut self) {
        let rt = self.runtime.clone();
        let done_tx = self.done_tx.clone();
        let readings = self.key_package_readings.clone();
        self.tasks.spawn(async move {
            let results = rt.reconcile_all_coordinators().await;
            if let Some((coord, Err(e))) = results.into_iter().find(|(_, r)| r.is_err()) {
                let _ = done_tx.send(Done::OperationNotice(Some(format!(
                    "KeyPackage reconcile failed ({coord}): {e}"
                ))));
            }
            let reading = readings.begin();
            let _ = done_tx.send(Done::KeyPackages(
                reading,
                rt.key_packages_everywhere().await,
            ));
            let _ = rt.poll_inbox().await;
            let _ = rt.catch_up_all_groups().await;
            if rt.md_config().map(|c| c.enabled).unwrap_or(false)
                && rt.sync_folders().await.unwrap_or(false)
            {
                let _ = done_tx.send(Done::RefreshSnapshot);
            }
        });
    }
}

/// The picture of the custom emoji `shortcode` names, from where this
/// account has it, fetched at most once a send: `fetched` keeps each answer.
async fn named_emoji_file(
    rt: &AccountRuntime,
    shortcode: &str,
    known_sources: &HashMap<String, ExpressionSource>,
    known_urls: &HashMap<String, String>,
    fetched: &mut HashMap<String, Option<(String, Vec<u8>)>>,
) -> Option<(String, Vec<u8>)> {
    if let Some(file) = fetched.get(shortcode) {
        return file.clone();
    }
    let source = known_sources.get(shortcode).cloned().or_else(|| {
        known_urls
            .get(shortcode)
            .map(|url| ExpressionSource::Url(url.clone()))
    });
    let file = expression_file(rt, shortcode, source.as_ref()).await;
    fetched.insert(shortcode.to_owned(), file.clone());
    file
}

/// The pictures of the custom emoji `text` names, but those in `inline`
/// (files shrunk inline, already uploaded), and the NIP-30 `emoji` tags of
/// those with a public address: what a message with this text carries.
async fn caption_emoji(
    rt: &AccountRuntime,
    text: &str,
    inline: &HashSet<String>,
    known_sources: &HashMap<String, ExpressionSource>,
    known_urls: &HashMap<String, String>,
    fetched: &mut HashMap<String, Option<(String, Vec<u8>)>>,
) -> (Vec<EmojiFile>, Vec<Vec<String>>) {
    let mut emoji = Vec::new();
    let mut tags = Vec::new();
    let mut named = HashSet::new();
    for sc in Nip30::extract_shortcodes(text) {
        if inline.contains(&sc) || !named.insert(sc.clone()) {
            continue;
        }
        if let Some((mime, bytes)) =
            named_emoji_file(rt, &sc, known_sources, known_urls, fetched).await
        {
            emoji.push(EmojiFile {
                filename: emoji_file_name(&sc, &mime),
                shortcode: sc.clone(),
                mime,
                bytes,
            });
        }
        if let Some(url) = known_urls.get(&sc) {
            tags.push(Nip30::build_tag(&sc, url));
        }
    }
    (emoji, tags)
}

/// The name an emoji's sealed picture goes under.
fn emoji_file_name(shortcode: &str, mime: &str) -> String {
    let ext = match mime {
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/jpeg" => "jpg",
        _ => "png",
    };
    format!("{shortcode}.{ext}")
}
