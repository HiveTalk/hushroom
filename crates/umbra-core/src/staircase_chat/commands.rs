//! Carrying out `chat::Command`s that name one of this network's rooms: opening
//! rooms, sending, editing, reacting, history, attachments and the rest.

use super::*;

impl Staircase {
    /// Execute a routed command. Returns `false` when logged out.
    pub(crate) async fn command(
        &mut self,
        command: Command,
        events: &UnboundedSender<Event>,
    ) -> bool {
        match command {
            Command::Open(room) => {
                if self.open_room.as_deref() != Some(room.as_str()) && self.video.take().is_some() {
                    let _ = events.send(Event::Video(None));
                }
                if let Some(gid) = parse_room(&room).map(str::to_owned) {
                    self.open_room = Some(room.clone());
                    let _ = self.runtime.mark_group_read(&gid);
                    self.publish_lists(events);
                    self.publish_room(&room, events);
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
            Command::CloseRoom => {
                if self.video.take().is_some() {
                    let _ = events.send(Event::Video(None));
                }
                self.open_room = None;
            }
            Command::MarkRead { room, .. } => {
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
            Command::Earlier(room) => {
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
            Command::Later(room) => {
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
            Command::Around { room, .. } => {
                if parse_room(&room).is_some() {
                    self.publish_timeline(&room, events);
                    let _ = events.send(Event::HistoryLoaded {
                        room,
                        direction: Direction::Around,
                        history: History::Loaded {
                            start: true,
                            present: true,
                        },
                    });
                }
            }
            Command::Present(room) => {
                if parse_room(&room).is_some() {
                    self.publish_timeline(&room, events);
                }
            }
            Command::VisibleMessages { .. }
            | Command::Typing { .. }
            | Command::SaveDraft { .. } => {}
            Command::FindPeople { query } => {
                let people = search_people_in(&self.runtime, &query);
                let _ = events.send(Event::People {
                    query: query.clone(),
                    discord: false,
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
                                discord: false,
                                people: updated,
                            });
                        }
                    });
                }
            }
            Command::StartDm { id, .. } => {
                let rt = self.runtime.clone();
                let ev = events.clone();
                self.tasks.spawn(async move {
                    let res = rt
                        .create_dm(&id, None)
                        .await
                        .map(|g| room_id(&g.gid))
                        .map_err(|e| format!("Couldn't start DM: {e}"));
                    let _ = ev.send(Event::DmStarted(res));
                });
            }
            Command::Send {
                room,
                body,
                reply,
                files,
                ..
            } => {
                let Some(gid) = parse_room(&room).map(str::to_owned) else {
                    let _ = events.send(Event::SendResult {
                        room,
                        body,
                        result: Err("That isn't a Staircase room.".to_string()),
                    });
                    return true;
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
                                        let pic = decode_preview(&bytes).map(Arc::new);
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
                                        let pic = decode_preview(&bytes).map(Arc::new);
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
                                        tracing::warn!(%err, "failed to upload Staircase media");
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
                                    tracing::warn!(%err, "failed to read outgoing Staircase file");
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
                        tracing::warn!(%err, "failed to send Staircase message");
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
            Command::Edit { room, item, body } => {
                let (Some(gid), Some(target)) = (
                    parse_room(&room),
                    parse_item(&item).and_then(|eid| self.find_message_target(parse_room(&room)?, eid)),
                ) else {
                    let _ = events.send(Event::EditResult {
                        room,
                        item,
                        result: Err("Message can't be edited.".into()),
                    });
                    return true;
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
            Command::Delete { room, item } => {
                let (Some(gid), Some(target)) = (
                    parse_room(&room),
                    parse_item(&item).and_then(|eid| self.find_message_target(parse_room(&room)?, eid)),
                ) else {
                    return true;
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
            Command::React { room, item, key } => {
                let (Some(gid), Some(target)) = (
                    parse_room(&room),
                    parse_item(&item).and_then(|eid| self.find_message_target(parse_room(&room)?, eid)),
                ) else {
                    return true;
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
            Command::Reactors {
                room,
                item,
                key,
                after,
                limit,
            } => {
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
            Command::Pin { room, item, pinned } => {
                let (Some(gid), Some(target)) = (
                    parse_room(&room),
                    parse_item(&item).and_then(|eid| self.find_message_target(parse_room(&room)?, eid)),
                ) else {
                    return true;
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
            Command::SendPoll { room, poll } => {
                let Some(gid) = parse_room(&room).map(str::to_owned) else {
                    return true;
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
            Command::Vote {
                room,
                item,
                answers,
            } => {
                let (Some(gid), Some(eid)) = (parse_room(&room), parse_item(&item)) else {
                    return true;
                };
                let Ok(stored) = self.runtime.store_messages(gid) else {
                    return true;
                };
                let Some(msg) = stored.iter().find(|m| m.event_id == eid) else {
                    return true;
                };
                let Some(def) = polls::parse_definition(msg.kind, &msg.content, &msg.tags) else {
                    return true;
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
            Command::Voters {
                room,
                item,
                answer,
                after,
                limit,
            } => {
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
            Command::Forward {
                room,
                item,
                target,
                note,
                ..
            } => {
                let (Some(src_gid), Some(src_eid), Some(dst_gid)) =
                    (parse_room(&room), parse_item(&item), parse_room(&target))
                else {
                    let _ = events.send(Event::Forwarded {
                        room: target,
                        result: Err(ForwardFailure::Forward(
                            "Forwarding only supports Staircase groups.".into(),
                        )),
                    });
                    return true;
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
            Command::SaveAttachment {
                room,
                item,
                index,
                path,
            } => {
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
                    return true;
                };
                let rt = self.runtime.clone();
                let done_tx = self.done_tx.clone();
                self.tasks.spawn(async move {
                    let result = match rt.download_media(&mref, &media_key).await {
                        Ok(bytes) => std::fs::write(&path, &bytes)
                            .map_err(|_| "Could not write the file to disk."),
                        Err(_) => Err("Could not download and decrypt this attachment."),
                    };
                    let _ = done_tx.send(Done::Saved { room, name, result });
                });
            }
            Command::CopyAttachment { room, item, index } => {
                let Some((_, mref, Some(media_key))) = self.attachment_ref(&room, &item, index)
                else {
                    let _ = events.send(Event::Copied(Err(
                        "That attachment is no longer available.",
                    )));
                    return true;
                };
                let rt = self.runtime.clone();
                let done_tx = self.done_tx.clone();
                self.tasks.spawn(async move {
                    let bytes = match rt.download_media(&mref, &media_key).await {
                        Ok(bytes) => Ok(bytes),
                        Err(_) => Err("Could not download and decrypt this image."),
                    };
                    let _ = done_tx.send(Done::Copied(bytes));
                });
            }
            Command::ViewImage { room, item, index } => {
                let Some((_, mref, Some(media_key))) = self.attachment_ref(&room, &item, index)
                else {
                    let _ = events.send(Event::Image {
                        room,
                        item,
                        index,
                        picture: Err("This image is no longer available."),
                    });
                    return true;
                };
                let rt = self.runtime.clone();
                let done_tx = self.done_tx.clone();
                self.tasks.spawn(async move {
                    let picture = match rt.download_media(&mref, &media_key).await {
                        Ok(bytes) => tokio::task::spawn_blocking(move || decode_view(&bytes))
                            .await
                            .ok()
                            .flatten()
                            .map(Arc::new)
                            .ok_or("Umbra can't show this image. Save it to open it elsewhere."),
                        Err(_) => Err("Umbra couldn't download and decrypt this image."),
                    };
                    let _ = done_tx.send(Done::ImageLoaded {
                        room,
                        item,
                        index,
                        picture,
                    });
                });
            }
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
            Command::Video(command) => {
                if let Some(playback) = &mut self.video {
                    playback.command(command);
                    self.video_sound = (playback.video.volume, playback.video.muted);
                    let _ = events.send(Event::Video(Some(playback.video.clone())));
                }
            }
            Command::RetrySync => {
                let rt = self.runtime.clone();
                let done_tx = self.done_tx.clone();
                self.tasks.spawn(async move {
                    let results = rt.reconcile_all_coordinators().await;
                    if let Some((coord, Err(e))) = results.into_iter().find(|(_, r)| r.is_err()) {
                        let _ = done_tx.send(Done::OperationNotice(Some(format!(
                            "KeyPackage reconcile failed ({coord}): {e}"
                        ))));
                    }
                    let _ = rt.poll_inbox().await;
                    let _ = rt.catch_up_all_groups().await;
                    if rt.md_config().map(|c| c.enabled).unwrap_or(false)
                        && rt.sync_folders().await.unwrap_or(false)
                    {
                        let _ = done_tx.send(Done::RefreshSnapshot);
                    }
                });
            }
            Command::Logout => {
                self.tasks.abort_all();
                return false;
            }
            Command::Staircase(sc) => {
                self.handle_staircase_command(sc, events).await;
            }
            Command::Discord(crate::chat::DiscordCommand::Pictures(urls)) => {
                self.fetch_pictures(urls);
            }
            Command::Discord(crate::chat::DiscordCommand::Pins { room }) => {
                let pins = self.pinned_messages(&room);
                let _ = events.send(Event::Pins {
                    room,
                    result: Ok(pins),
                });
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
