//! Carrying out `chat::Command`s that name one of this network's rooms: opening
//! rooms, sending, editing, reacting, history, attachments and the rest.

use super::*;
use crate::chat::OutgoingFile;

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
                self.open_room = None;
                self.visible_items = None;
                self.open_missing_previews.clear();
                self.open_unread_hint = None;
                self.preview_queue.clear();
                self.dirty_preview_rooms.clear();
            }
            Command::MarkRead { room } => self.on_mark_read(room, events).await,
            Command::Earlier(room) => self.on_earlier(room, events),
            Command::Later(room) => self.on_later(room, events),
            Command::Around { room, .. } => self.on_around(room, events),
            Command::Present(room) => {
                if parse_room(&room).is_some() {
                    self.publish_timeline(&room, events);
                }
            }
            Command::VisibleMessages {
                room,
                items,
                at_end,
            } => {
                if self.open_room.as_deref() == Some(room.as_str()) {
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
            Command::PlayVideo {
                room,
                item,
                index,
                width,
                height,
                speakers,
            } => {
                self.play_video(room, item, index, (width, height), speakers, events);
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
            Command::Cordn(sc) => {
                self.handle_cordn_command(sc, events).await;
            }
            Command::Pictures(urls) => {
                self.fetch_pictures(urls);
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

/// One method for each command above, carried out as it was in the match.
impl Cordn {
    async fn on_open(&mut self, room: String, events: &UnboundedSender<Event>) {
        if self.open_room.as_deref() != Some(room.as_str()) {
            if self.video.take().is_some() {
                let _ = events.send(Event::Video(None));
            }
            self.visible_items = None;
            self.open_missing_previews.clear();
            self.open_unread_hint = None;
            self.preview_queue.clear();
            self.dirty_preview_rooms.clear();
        }
        if let Some(gid) = parse_room(&room).map(str::to_owned) {
            self.open_room = Some(room.clone());
            // Build room & unread hint before marking read so initial preview
            // prioritization knows where unread messages begin.
            self.publish_room(&room, events);
            let _ = self.runtime.mark_group_read(&gid);
            self.publish_lists(events);
            if self.runtime.md_config().map(|c| c.enabled).unwrap_or(false) {
                let rt = self.runtime.clone();
                self.tasks.spawn(async move {
                    let _ = rt.sync_read_marks().await;
                });
            }
            let _ = events.send(Event::HistoryLoaded {
                room: room.clone(),
                direction: Direction::Latest,
                history: History::Loaded {
                    start: true,
                    present: true,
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
        if parse_room(&room).is_some() {
            let _ = events.send(Event::HistoryLoaded {
                room,
                direction: Direction::Earlier,
                history: History::Loaded {
                    start: true,
                    present: true,
                },
            });
        }
    }

    fn on_later(&mut self, room: String, events: &UnboundedSender<Event>) {
        if parse_room(&room).is_some() {
            let _ = events.send(Event::HistoryLoaded {
                room,
                direction: Direction::Later,
                history: History::Loaded {
                    start: true,
                    present: true,
                },
            });
        }
    }

    fn on_around(&mut self, room: String, events: &UnboundedSender<Event>) {
        if parse_room(&room).is_some() {
            // The application drops timelines until it hears that the
            // window is ready, and shows the one that comes after.
            let _ = events.send(Event::HistoryLoaded {
                room: room.clone(),
                direction: Direction::Around,
                history: History::Loaded {
                    start: true,
                    present: true,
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
            let rt = self.runtime.clone();
            let ev = events.clone();
            let hint_target = links::parse_user_target(&q_trimmed);
            self.tasks.spawn(async move {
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
        let emoji_bytes_cache = self.custom_emoji_bytes.clone();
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
            let mut extra_tags: Vec<Vec<String>> = Vec::new();
            let mut attached_shortcodes: HashSet<String> = HashSet::new();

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
                                extra_tags.push(tag);
                                attached_shortcodes.insert(shortcode.clone());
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
                                    mime: mime.to_owned(),
                                    bytes,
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

            // 2. Scan `final_body` for `:shortcode:` tokens and attach their `emoji-media` / `emoji` tags.
            if send_err.is_none() {
                for sc in Nip30::extract_shortcodes(&final_body) {
                    if !attached_shortcodes.insert(sc.clone()) {
                        continue;
                    }
                    let cached = emoji_bytes_cache
                        .lock()
                        .ok()
                        .and_then(|g| g.get(&sc).cloned())
                        .or_else(|| {
                            BuiltInPack::bytes(&sc)
                                .map(|b| ("image/webp".to_owned(), b.to_vec()))
                        });
                    let resolved = match cached {
                        Some(pair) => Some(pair),
                        None => {
                            if let Some(url) = known_emoji_urls.get(&sc)
                                && let Ok(bytes) = rt.blossom_client().fetch(url).await
                                && bytes.len() <= PREVIEW_MAX_BYTES
                            {
                                let mime = if url.to_ascii_lowercase().contains(".gif") {
                                    "image/gif".to_owned()
                                } else if url.to_ascii_lowercase().contains(".webp") {
                                    "image/webp".to_owned()
                                } else {
                                    "image/png".to_owned()
                                };
                                let pic = decode_expression_preview(&bytes).map(Arc::new);
                                let _ = done_tx.send(Done::EmojiLoaded {
                                    shortcode: sc.clone(),
                                    mime: mime.clone(),
                                    bytes: bytes.clone(),
                                    picture: pic,
                                });
                                Some((mime, bytes))
                            } else {
                                None
                            }
                        }
                    };
                    if let Some((mime, bytes)) = resolved {
                        let ext = match mime.as_str() {
                            "image/gif" => "gif",
                            "image/webp" => "webp",
                            "image/jpeg" => "jpg",
                            _ => "png",
                        };
                        let filename = format!("{sc}.{ext}");
                        if let Ok(tag) = rt
                            .prepare_emoji_media_tag(&gid, &sc, &filename, &mime, &bytes)
                            .await
                        {
                            extra_tags.push(tag);
                        }
                    }
                    if let Some(url) = known_emoji_urls.get(&sc) {
                        extra_tags.push(Nip30::build_tag(&sc, url));
                    }
                }
            }

            // 3. Upload any full-size attachments (`imeta`).
            if send_err.is_none() {
                for (idx, file) in full_files.iter().enumerate() {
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
                            let caption = if idx + 1 == full_files.len()
                                && extra_tags.is_empty()
                            {
                                final_body.clone()
                            } else {
                                String::new()
                            };
                            let rto = if idx == 0 {
                                reply_target.as_ref()
                            } else {
                                None
                            };
                            if let Err(err) = rt
                                .send_media(
                                    &gid,
                                    &filename,
                                    mime,
                                    &bytes,
                                    &caption,
                                    dim.as_deref(),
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

            // 4. Send text envelope if no full-size attachments carried it (or if extra emoji tags exist).
            if send_err.is_none()
                && (full_files.is_empty() || !extra_tags.is_empty())
                && (!final_body.trim().is_empty() || !extra_tags.is_empty())
                && let Err(err) = rt
                    .send_text_with_extra_tags(
                        &gid,
                        &final_body,
                        reply_target.as_ref(),
                        extra_tags,
                    )
                    .await
            {
                tracing::warn!(%err, "failed to send Cordn message");
                send_err = Some("Couldn't send message. Check your connection and retry.".to_string());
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
        let (Some(gid), Some(target)) = (
            parse_room(&room),
            parse_item(&item).and_then(|eid| self.find_message_target(parse_room(&room)?, eid)),
        ) else {
            return;
        };
        let gid = gid.to_owned();
        let rt = self.runtime.clone();
        let ev = events.clone();
        let emoji_bytes_cache = self.custom_emoji_bytes.clone();
        self.tasks.spawn(async move {
            let mut extra_tags = Vec::new();
            let trimmed = key.trim();
            if let Some(sc) = trimmed.strip_prefix(':').and_then(|s| s.strip_suffix(':'))
                && !sc.is_empty()
            {
                let cached = emoji_bytes_cache
                    .lock()
                    .ok()
                    .and_then(|g| g.get(sc).cloned())
                    .or_else(|| {
                        BuiltInPack::bytes(sc)
                            .map(|b| ("image/webp".to_owned(), b.to_vec()))
                    });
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
        let Ok(stored) = self.runtime.store_messages(gid) else {
            return;
        };
        let Some(msg) = stored.iter().find(|m| m.event_id == eid) else {
            return;
        };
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
        let body = self
            .runtime
            .store_messages(src_gid)
            .ok()
            .and_then(|msgs| msgs.into_iter().find(|m| m.event_id == src_eid))
            .map(|m| m.content)
            .unwrap_or_default();
        let dst_gid = dst_gid.to_owned();
        let rt = self.runtime.clone();
        let ev = events.clone();
        self.tasks.spawn(async move {
            let res = match rt.send_text(&dst_gid, &body, None).await {
                Ok(_) => match note {
                    Some(n) if !n.trim().is_empty() => rt
                        .send_text(&dst_gid, &n, None)
                        .await
                        .map(|_| ())
                        .map_err(|e| ForwardFailure::Note(e.to_string())),
                    _ => Ok(()),
                },
                Err(e) => Err(ForwardFailure::Forward(e.to_string())),
            };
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
        self.tasks.spawn(async move {
            let result = match media_key.fetch(&rt, &mref).await {
                Ok(bytes) => std::fs::write(&path, &bytes)
                    .map_err(|_| "Could not write the file to disk."),
                Err(_) => Err("Could not download and decrypt this attachment."),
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
