//! A room's timeline: stored messages with their edits, reactions, polls, pins
//! and attachments folded into the rows the application shows.

use super::*;

impl Cordn {
    pub(super) fn find_message_target(&self, gid: &str, eid: &str) -> Option<MessageTarget> {
        // A message still on its way can already be replied to, edited or
        // reacted to: its id is settled, and sends to a group go one at a
        // time, so what refers to it is posted after it.
        if let Some(waiting) = self
            .sending
            .get(gid)
            .into_iter()
            .flatten()
            .find(|m| m.event_id == eid)
        {
            return Some(message_target(waiting));
        }
        let msgs = self.runtime.store_messages(gid).ok()?;
        let msg = msgs.into_iter().find(|m| m.event_id == eid)?;
        Some(message_target(&msg))
    }

    pub(super) fn publish_timeline(&mut self, room: &str, events: &UnboundedSender<Event>) {
        let messages = self.build_timeline(room).into_iter().map(Arc::new).collect();
        let _ = events.send(Event::Timeline {
            room: room.to_owned(),
            messages,
        });
    }

    pub(super) fn build_timeline(&mut self, room: &str) -> Vec<ChatMessage> {
        let Some(gid) = parse_room(room).map(str::to_owned) else {
            return vec![];
        };
        let Ok(Some(group)) = self.runtime.store_group(&gid) else {
            return vec![];
        };
        let mut stored = self.runtime.store_messages(&gid).unwrap_or_default();
        // What was sent and isn't answered yet goes last, marked as sending.
        let mut sending: HashSet<String> = HashSet::new();
        for waiting in self.sending.get(&gid).into_iter().flatten() {
            if !stored.iter().any(|m| m.event_id == waiting.event_id) {
                sending.insert(waiting.event_id.clone());
                stored.push(waiting.clone());
            }
        }
        let profiles = self.profile_map();
        let own_pk = self.runtime.pubkey_hex();
        let is_admin = group
            .metadata
            .as_ref()
            .is_none_or(|m| m.is_admin(&own_pk));

        let msg_refs: Vec<MsgRef<'_>> = stored.iter().map(MsgRef).collect();
        let annotations = AnnotationIndex::build(&msg_refs);
        let now_secs = (crate::clock::now_ms() / 1000) as i64;
        let tallies = polls::build_tallies(&msg_refs, &own_pk, now_secs);
        // Every version of an event leads to the event as it stands now;
        // only the latest is a row.
        let event_cards = hushroom_cordn::chat::calendar::project(&msg_refs, &own_pk);
        let events_by_version: HashMap<&str, &hushroom_cordn::chat::calendar::EventCard> =
            event_cards
                .iter()
                .flat_map(|card| card.revision_ids.iter().map(move |id| (id.as_str(), card)))
                .collect();
        let msg_by_id: HashMap<&str, &MessageRecord> =
            stored.iter().map(|m| (m.event_id.as_str(), m)).collect();
        let group_media_key = CordnGroup::restore_snapshot(&group.state_bytes)
            .ok()
            .and_then(|cg| cg.exporter_encrypted_media().ok())
            .map(|k| k.to_vec());
        let default_blossom = self.default_blossom_base();

        let mut timeline = Vec::new();
        let mut pending_previews: Vec<(String, MediaReference, Vec<u8>)> = Vec::new();
        let mut pending_linked: Vec<(String, MediaReference)> = Vec::new();

        for m in &stored {
            if m.kind == KIND_CALL {
                if let Some(ann) = CallAnnouncement::decode(m.kind, &m.tags) {
                    let own = m.sender.eq_ignore_ascii_case(&own_pk);
                    let author = display_author(&m.sender, &profiles);
                    let avatar = profiles
                        .get(&m.sender)
                        .and_then(|p| p.details.picture.clone())
                        .filter(|s| !s.is_empty());
                    let timestamp = m.created_at.max(0) as u64;
                    let text = match ann.status {
                        CallStatus::Live => "started a live voice & video call.".to_owned(),
                        CallStatus::Ended => "ended the voice & video call.".to_owned(),
                    };
                    timeline.push(ChatMessage {
                        id: item_id(&m.event_id),
                        item: item_id(&m.event_id),
                        sender: m.sender.clone(),
                        author,
                        avatar,
                        body: text.clone(),
                        time: crate::clock::time(timestamp),
                        timestamp,
                        own,
                        delivery: Delivery::Sent,
                        notice: Some(Notice {
                            kind: NoticeKind::Call,
                            text,
                        }),
                        ..Default::default()
                    });
                }
                continue;
            }
            // Where the stream held something this device could not read,
            // or a change this account made did not hold, the conversation
            // says so in place.
            if m.event_id
                .starts_with(hushroom_cordn::runtime::UNREADABLE_EVENT_PREFIX)
                || m.event_id
                    .starts_with(hushroom_cordn::runtime::CHANGE_NOTICE_EVENT_PREFIX)
            {
                let timestamp = m.created_at.max(0) as u64;
                timeline.push(ChatMessage {
                    id: item_id(&m.event_id),
                    item: item_id(&m.event_id),
                    body: m.content.clone(),
                    time: crate::clock::time(timestamp),
                    timestamp,
                    delivery: Delivery::Sent,
                    notice: Some(Notice {
                        kind: NoticeKind::SyncIssue,
                        text: m.content.clone(),
                    }),
                    ..Default::default()
                });
                continue;
            }
            if hushroom_cordn::chat::calendar::is_event_kind(m.kind) {
                let card = events_by_version.get(m.event_id.as_str());
                // An earlier version is stood for by the latest.
                if card.is_some_and(|card| card.id != m.event_id) {
                    continue;
                }
                let own = m.sender.eq_ignore_ascii_case(&own_pk);
                let timestamp = m.created_at.max(0) as u64;
                let event =
                    card.map(|card| Arc::new(super::calendar::event_view(card, &own_pk, &profiles)));
                timeline.push(ChatMessage {
                    id: item_id(&m.event_id),
                    item: item_id(&m.event_id),
                    sender: m.sender.clone(),
                    author: display_author(&m.sender, &profiles),
                    avatar: profiles
                        .get(&m.sender)
                        .and_then(|p| p.details.picture.clone())
                        .filter(|s| !s.is_empty()),
                    // What a reply quotes and a search finds; the card is
                    // drawn from `event`.
                    body: match &event {
                        Some(event) => super::calendar::event_line(&event.title),
                        None => super::calendar::UNREADABLE_EVENT.to_owned(),
                    },
                    time: crate::clock::time(timestamp),
                    timestamp,
                    own,
                    delivery: if sending.contains(&m.event_id) {
                        Delivery::Sending
                    } else {
                        Delivery::Sent
                    },
                    edited: event.as_ref().is_some_and(|event| event.edited),
                    // An event is changed and cancelled as an event, by its
                    // card: deleting one version would bring back the one
                    // before it.
                    can_reply: event.is_some(),
                    event,
                    ..Default::default()
                });
                continue;
            }
            let is_chat_kind = m.kind == kinds::KIND_TEXT
                || m.kind == kinds::KIND_THREAD_REPLY
                || m.kind == KIND_POLL
                || m.kind == KIND_CHESS;
            if !is_chat_kind {
                continue;
            }
            if annotations.is_deleted(&m.event_id) {
                continue;
            }

            let own = m.sender.eq_ignore_ascii_case(&own_pk);
            let author = display_author(&m.sender, &profiles);
            let avatar = profiles
                .get(&m.sender)
                .and_then(|p| p.details.picture.clone())
                .filter(|s| !s.is_empty());

            let is_edited = annotations.is_edited(&m.event_id);
            let body_raw = annotations
                .effective_content(&m.event_id, &m.content)
                .to_owned();

            let thread_ref = references::parse_thread(&m.tags);
            let reply = thread_ref.as_ref().and_then(|thr| {
                let target_id = thr.parent_id.as_str();
                let orig = msg_by_id.get(target_id)?;
                // A reply to any version of an event quotes the event, and
                // leads to its row. A cancelled one is still quoted: its
                // card says it was cancelled.
                if let Some(card) = events_by_version.get(target_id) {
                    return Some(Reply {
                        author: if card.author.eq_ignore_ascii_case(&own_pk) {
                            "You".to_owned()
                        } else {
                            display_author(&card.author, &profiles)
                        },
                        avatar: profiles
                            .get(&card.author)
                            .and_then(|p| p.details.picture.clone())
                            .filter(|s| !s.is_empty()),
                        body: super::calendar::event_line(&card.definition.title),
                        item: Some(item_id(&card.id)),
                        color: None,
                    });
                }
                if annotations.is_deleted(target_id) {
                    return None;
                }
                let orig_author = if orig.sender.eq_ignore_ascii_case(&own_pk) {
                    "You".to_owned()
                } else {
                    display_author(&orig.sender, &profiles)
                };
                let orig_avatar = profiles
                    .get(&orig.sender)
                    .and_then(|p| p.details.picture.clone())
                    .filter(|s| !s.is_empty());
                let orig_body = annotations.effective_content(target_id, &orig.content);
                Some(Reply {
                    author: orig_author,
                    avatar: orig_avatar,
                    body: plain_snippet(&snippets::readable(orig_body, &profiles)),
                    item: Some(item_id(target_id)),
                    color: None,
                })
            });
            let replies_to_me = thread_ref
                .as_ref()
                .and_then(|thr| msg_by_id.get(thr.parent_id.as_str()))
                .is_some_and(|orig| orig.sender.eq_ignore_ascii_case(&own_pk));

            let parsed_mentions = references::parse_mentions(&m.tags, &m.content);
            let mentions_me = parsed_mentions
                .iter()
                .any(|p| p.eq_ignore_ascii_case(&own_pk));

            let reactions: Vec<Reaction> = annotations
                .reactions
                .get(&m.event_id)
                .into_iter()
                .flatten()
                .filter(|entry| !entry.authors.is_empty())
                .map(|entry| Reaction {
                    mine: entry.authors.iter().any(|s| s.eq_ignore_ascii_case(&own_pk)),
                    count: entry.authors.len(),
                    key: entry.emoji.clone(),
                })
                .collect();

            let pinned = annotations.is_pinned(&m.event_id);

            let poll = if m.kind == KIND_POLL {
                tallies.get(&m.event_id).map(|tally| {
                    let finalized = !tally.open;
                    Poll {
                        question: tally.definition.question.clone(),
                        answers: tally
                            .options
                            .iter()
                            .enumerate()
                            .map(|(idx, opt)| PollAnswer {
                                id: idx as u64,
                                text: opt.label.clone(),
                                emoji: None,
                                votes: opt.count,
                                mine: tally.selection.contains(&opt.id),
                            })
                            .collect(),
                        expiry: tally.definition.ends_at.and_then(|e| u64::try_from(e).ok()),
                        finalized,
                        multiselect: matches!(tally.definition.poll_type, PollType::MultipleChoice),
                        can_end: false,
                    }
                })
            } else {
                None
            };

            let imetas: Vec<MediaReference> = m.tags.iter().filter_map(|t| Imeta::parse(t)).collect();
            let mk = m.media_key.clone().or_else(|| group_media_key.clone());
            let mut attachments = Vec::with_capacity(imetas.len());
            for im in imetas {
                let is_img = im.is_image();
                let name = if !im.filename.is_empty() {
                    im.filename.clone()
                } else {
                    im.url
                        .rsplit('/')
                        .next()
                        .filter(|s| !s.is_empty())
                        .unwrap_or("attachment")
                        .to_owned()
                };
                // The name is the sender's: see `shown_file_name`.
                let name = hushroom_cordn::codec::imeta::shown_file_name(&name);
                let dimensions = im.dimensions();
                let cache_key = if !im.plaintext_hash_hex.is_empty() {
                    im.plaintext_hash_hex.clone()
                } else {
                    im.url.clone()
                };
                let preview = if is_img {
                    match self.previews.get(&cache_key) {
                        Some(pic) => pic.clone(),
                        None => {
                            if !self.preview_inflight.contains(&cache_key)
                                && let Some(ref key) = mk
                            {
                                let mut full_ref = im.clone();
                                if !full_ref.url.starts_with("http://")
                                    && !full_ref.url.starts_with("https://")
                                    && let Some(base) = default_blossom.as_deref()
                                {
                                    full_ref.url = format!("{base}/{}", full_ref.plaintext_hash_hex);
                                }
                                pending_previews.push((cache_key.clone(), full_ref, key.clone()));
                            }
                            None
                        }
                    }
                } else {
                    None
                };
                attachments.push(Attachment {
                    name,
                    size: None,
                    image: is_img,
                    dimensions,
                    preview,
                    preview_failed: false,
                    placement: Placement::Message,
                    spoiler: false,
                    video: im.is_video(),
                    gif: None,
                    url: Some(im.url.into()),
                    description: im.alt,
                });
            }

            let mut inline_emojis: HashMap<String, Arc<Picture>> = HashMap::new();
            // 1. Encrypted `emoji-media` tags on this message (custom emojis, stickers, shrunk inline GIFs).
            for (sc_name, em) in EmojiMedia::find(&m.tags) {
                let hash_or_url = if !em.media.plaintext_hash_hex.is_empty() {
                    em.media.plaintext_hash_hex.clone()
                } else {
                    em.media.url.clone()
                };
                let cache_key = format!("emoji:{}:{}", sc_name, hash_or_url);
                if let Some(pic) = self.custom_emoji_pictures.get(&sc_name) {
                    inline_emojis.insert(sc_name.clone(), pic.clone());
                } else if let Some(Some(pic)) = self.previews.get(&cache_key) {
                    inline_emojis.insert(sc_name.clone(), pic.clone());
                    self.custom_emoji_pictures
                        .insert(sc_name.clone(), pic.clone());
                } else if !self.preview_inflight.contains(&cache_key)
                    && let Some(ref key) = mk
                {
                    let mut full_ref = em.media.clone();
                    if !full_ref.url.starts_with("http://")
                        && !full_ref.url.starts_with("https://")
                        && let Some(base) = default_blossom.as_deref()
                    {
                        full_ref.url = format!("{base}/{}", full_ref.plaintext_hash_hex);
                    }
                    pending_previews.push((cache_key, full_ref, key.clone()));
                }
            }
            // 2. NIP-30 `["emoji", shortcode, url]` tags on this message.
            for pe in Nip30::emoji_in(&m.tags) {
                if let Some(pic) = self.custom_emoji_pictures.get(&pe.name) {
                    inline_emojis.insert(pe.name, pic.clone());
                } else {
                    self.register_custom_emoji_shortcode(&pe.name, &pe.url);
                    self.queue_emoji_url_fetch(&pe.name, &pe.url);
                }
            }
            // 3. Any `:shortcode:` in message text that matches a built-in sticker or cached custom emoji.
            for sc in Nip30::extract_shortcodes(&body_raw) {
                if !inline_emojis.contains_key(&sc)
                    && let Some(pic) = self.custom_emoji_pictures.get(&sc)
                {
                    inline_emojis.insert(sc, pic.clone());
                }
            }
            // 4. Custom emoji / shrunk GIF reactions on this message.
            if let Some(react_entries) = annotations.reactions.get(&m.event_id) {
                for entry in react_entries {
                    let sc = entry
                        .emoji
                        .trim()
                        .trim_start_matches(':')
                        .trim_end_matches(':');
                    if !sc.is_empty()
                        && let Some(pic) = self.custom_emoji_pictures.get(sc)
                    {
                        inline_emojis.insert(sc.to_owned(), pic.clone());
                    }
                    if let Some(ref em) = entry.custom {
                        let hash_or_url = if !em.media.plaintext_hash_hex.is_empty() {
                            em.media.plaintext_hash_hex.clone()
                        } else {
                            em.media.url.clone()
                        };
                        let cache_key = format!("emoji:{}:{}", em.name, hash_or_url);
                        if let Some(pic) = self.custom_emoji_pictures.get(&em.name) {
                            inline_emojis.insert(em.name.clone(), pic.clone());
                        } else if let Some(Some(pic)) = self.previews.get(&cache_key) {
                            inline_emojis.insert(em.name.clone(), pic.clone());
                            self.custom_emoji_pictures
                                .insert(em.name.clone(), pic.clone());
                        } else if !self.preview_inflight.contains(&cache_key)
                            && let Some(ref key) = entry.key.as_ref().or(mk.as_ref())
                        {
                            let mut full_ref = em.media.clone();
                            if !full_ref.url.starts_with("http://")
                                && !full_ref.url.starts_with("https://")
                                && let Some(base) = default_blossom.as_deref()
                            {
                                full_ref.url = format!("{base}/{}", full_ref.plaintext_hash_hex);
                            }
                            pending_previews.push((cache_key, full_ref, (*key).clone()));
                        }
                    }
                }
            }

            let chess = (m.kind == KIND_CHESS).then(|| parse_chess_nip64(&body_raw, &m.tags));
            let has_poll = poll.is_some();
            let has_chess = chess.is_some();
            let timestamp = m.created_at.max(0) as u64;
            let (body, body_mentions) = if has_poll || has_chess {
                (String::new(), Vec::new())
            } else {
                render_nostr_mentions(&body_raw, &profiles)
            };
            let mentions_me = mentions_me
                || nostr_mentions::pubkeys_in(&body_raw)
                    .iter()
                    .any(|p| p.eq_ignore_ascii_case(&own_pk))
                || body_mentions.iter().any(|mm| {
                    matches!(&mm.target, MentionTarget::User(pk) if pk.eq_ignore_ascii_case(&own_pk))
                });
            let mut embeds = Vec::new();
            let mut linked: Vec<MediaReference> = Vec::new();
            if !has_poll && !has_chess {
                // Notes, articles and other events the message refers to.
                // A repository, issue or patch has a card of its own.
                let mut referred = HashSet::new();
                for reference in hushroom_cordn::nostr::references::find(&body_raw) {
                    if embeds.len() >= reference_cards::CARDS_A_MESSAGE {
                        break;
                    }
                    if crate::git_links::parse_git_link(&reference.token).is_some()
                        || !referred.insert(reference.target.key())
                    {
                        continue;
                    }
                    if let Some(found) =
                        self.runtime.referenced_or_fetch(&gid, &reference.target)
                    {
                        // Its pictures and videos are the message's
                        // attachments after its own files, placed in the card.
                        for shown in reference_cards::media(&found) {
                            let media = MediaReference {
                                url: shown.url.clone(),
                                mime: shown.mime.clone(),
                                filename: shown.name(),
                                plaintext_hash_hex: String::new(),
                                nonce_hex: String::new(),
                                version: String::new(),
                                dim: None,
                                blurhash: None,
                                thumbhash: None,
                                alt: shown.alt.clone(),
                                duration_ms: None,
                                waveform: None,
                            };
                            let cache_key = format!("linked:{}", shown.url);
                            let looked = self.previews.get(&cache_key).cloned();
                            if looked.is_none()
                                && !shown.is_video()
                                && !self.preview_inflight.contains(&cache_key)
                            {
                                pending_linked.push((cache_key, media.clone()));
                            }
                            let preview = looked.clone().flatten();
                            attachments.push(Attachment {
                                name: hushroom_cordn::codec::imeta::shown_file_name(
                                    &shown.name(),
                                ),
                                size: None,
                                image: !shown.is_video(),
                                // Where the event does not say, the picture
                                // itself does once it is here.
                                dimensions: shown.dimensions.or_else(|| {
                                    preview.as_ref().map(|p| (p.width, p.height))
                                }),
                                preview,
                                preview_failed: matches!(looked, Some(None)),
                                placement: Placement::Embed(embeds.len()),
                                spoiler: false,
                                video: shown.is_video(),
                                gif: None,
                                url: Some(shown.url.as_str().into()),
                                description: shown.alt.clone(),
                            });
                            linked.push(media);
                        }
                        embeds.push(reference_cards::card(&reference, &found, &profiles));
                    }
                }
            }
            if linked.is_empty() {
                self.linked_media.remove(&m.event_id);
            } else {
                self.linked_media.insert(m.event_id.clone(), linked);
            }
            let formatted = crate::application::compose::has_markdown(&body)
                || !inline_emojis.is_empty();

            let raw_event = serde_json::to_string_pretty(&serde_json::json!({
                "cursor": m.cursor,
                "createdAt": m.at_ms,
                "eventCreatedAt": m.created_at,
                "direction": m.direction,
                "sender": m.sender,
                "id": m.event_id,
                "kind": m.kind,
                "tags": m.tags,
                "content": m.content,
            }))
            .ok()
            .map(Arc::from);

            timeline.push(ChatMessage {
                id: item_id(&m.event_id),
                item: item_id(&m.event_id),
                sender: m.sender.clone(),
                author,
                avatar,
                body,
                formatted,
                time: crate::clock::time(timestamp),
                timestamp,
                own,
                delivery: if sending.contains(&m.event_id) {
                    Delivery::Sending
                } else {
                    Delivery::Sent
                },
                edited: is_edited,
                reply,
                reactions,
                attachments,
                embeds,
                mentions: body_mentions,
                inline_emojis,
                pinned,
                poll,
                chess,
                mentions_me,
                replies_to_me,
                can_reply: true,
                can_edit: own && !has_poll && !has_chess,
                can_delete: own || is_admin,
                can_react: true,
                can_forward: true,
                can_pin: true,
                raw_event,
                ..Default::default()
            });
        }

        for (cache_key, media) in pending_linked {
            if !self.preview_inflight.insert(cache_key.clone()) {
                continue;
            }
            let rt = self.runtime.clone();
            let done_tx = self.done_tx.clone();
            let room = room.to_owned();
            self.tasks.spawn(async move {
                let picture = match rt.download_linked_media(&media).await {
                    Ok(bytes) => tokio::task::spawn_blocking(move || decode_preview(&bytes))
                        .await
                        .ok()
                        .flatten()
                        .map(Arc::new),
                    Err(_) => None,
                };
                let _ = done_tx.send(Done::PreviewReady {
                    room,
                    cache_key,
                    picture,
                });
            });
        }

        for (cache_key, mref, mk) in pending_previews {
            if !self.preview_inflight.insert(cache_key.clone()) {
                continue;
            }
            let rt = self.runtime.clone();
            let done_tx = self.done_tx.clone();
            let room = room.to_owned();
            self.tasks.spawn(async move {
                let picture = match rt.download_media(&mref, &mk).await {
                    Ok(bytes) => tokio::task::spawn_blocking(move || decode_preview(&bytes))
                        .await
                        .ok()
                        .flatten()
                        .map(Arc::new),
                    Err(_) => None,
                };
                let _ = done_tx.send(Done::PreviewReady {
                    room,
                    cache_key,
                    picture,
                });
            });
        }

        timeline
    }

    pub(super) fn pinned_messages(&mut self, room: &str) -> Vec<ChatMessage> {
        let mut all = self.build_timeline(room);
        all.retain(|m| m.pinned);
        all.reverse();
        all
    }

    pub(super) fn attachment_ref(
        &self,
        room: &str,
        item: &str,
        index: usize,
    ) -> Option<(String, MediaReference, Option<MediaKey>)> {
        let gid = parse_room(room)?.to_owned();
        let eid = parse_item(item)?;
        let stored = self.runtime.store_messages(&gid).ok()?;
        let msg = stored.into_iter().find(|m| m.event_id == eid)?;
        let imetas: Vec<MediaReference> = msg.tags.iter().filter_map(|t| Imeta::parse(t)).collect();
        // Past the message's own files are the pictures and videos of the
        // events it refers to.
        if let Some(past) = index.checked_sub(imetas.len()) {
            let media = self.linked_media.get(eid)?.get(past)?.clone();
            return Some((gid, media, Some(MediaKey::Linked)));
        }
        let mut im = imetas.get(index)?.clone();
        if !im.url.starts_with("http://")
            && !im.url.starts_with("https://")
            && let Some(base) = self.default_blossom_base()
        {
            im.url = format!("{base}/{}", im.plaintext_hash_hex);
        }
        let mk = msg.media_key.or_else(|| {
            let group = self.runtime.store_group(&gid).ok()??;
            CordnGroup::restore_snapshot(&group.state_bytes)
                .ok()
                .and_then(|cg| cg.exporter_encrypted_media().ok())
                .map(|k| k.to_vec())
        });
        Some((gid, im, mk.map(MediaKey::Sealed)))
    }

    pub(super) fn list_reactors(&self, room: &str, item: &str, key: &str) -> Vec<crate::chat::Reactor> {
        let (Some(gid), Some(eid)) = (parse_room(room), parse_item(item)) else {
            return vec![];
        };
        let stored = self.runtime.store_messages(gid).unwrap_or_default();
        let msg_refs: Vec<MsgRef<'_>> = stored.iter().map(MsgRef).collect();
        let annotations = AnnotationIndex::build(&msg_refs);
        let profiles = self.profile_map();
        let own_pk = self.runtime.pubkey_hex();
        let Some(entry) = annotations
            .reactions
            .get(eid)
            .and_then(|entries| entries.iter().find(|e| e.emoji == key))
        else {
            return vec![];
        };
        entry
            .authors
            .iter()
            .map(|pk| {
                let npub = encode_npub(pk).unwrap_or_else(|| pk.clone());
                crate::chat::Reactor {
                    id: pk.clone(),
                    name: display_author(pk, &profiles),
                    username: npub,
                    avatar: profiles
                        .get(pk)
                        .and_then(|p| p.details.picture.clone())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_default(),
                    me: pk.eq_ignore_ascii_case(&own_pk),
                }
            })
            .collect()
    }

    pub(super) fn list_poll_voters(&self, room: &str, item: &str, answer_idx: u64) -> Vec<crate::chat::Reactor> {
        let (Some(gid), Some(eid)) = (parse_room(room), parse_item(item)) else {
            return vec![];
        };
        let stored = self.runtime.store_messages(gid).unwrap_or_default();
        let msg_refs: Vec<MsgRef<'_>> = stored.iter().map(MsgRef).collect();
        let own_pk = self.runtime.pubkey_hex();
        let now_secs = (crate::clock::now_ms() / 1000) as i64;
        let tallies = polls::build_tallies(&msg_refs, &own_pk, now_secs);
        let Some(tally) = tallies.get(eid) else {
            return vec![];
        };
        let Some(option) = tally.definition.options.get(answer_idx as usize) else {
            return vec![];
        };
        let profiles = self.profile_map();
        tally
            .votes
            .iter()
            .filter(|v| v.option_ids.contains(&option.id))
            .map(|v| {
                let npub = encode_npub(&v.voter).unwrap_or_else(|| v.voter.clone());
                crate::chat::Reactor {
                    id: v.voter.clone(),
                    name: display_author(&v.voter, &profiles),
                    username: npub,
                    avatar: profiles
                        .get(&v.voter)
                        .and_then(|p| p.details.picture.clone())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_default(),
                    me: v.voter.eq_ignore_ascii_case(&own_pk),
                }
            })
            .collect()
    }
}
