//! A room's timeline: stored messages with their edits, reactions, polls, pins
//! and attachments folded into the rows the application shows.

use super::*;

/// How many stored messages a conversation opens with, and how many more
/// each step back into its history loads. Stored messages include
/// reactions, edits and votes, so fewer rows than this show.
pub(super) const TIMELINE_WINDOW: usize = 300;
pub(super) const TIMELINE_PAGE: usize = 300;
/// A message jumped to is shown with this many stored messages before it.
const AROUND_MARGIN: usize = 50;
/// The most a conversation opens with to reach its first unread message.
const MOST_OPENING_WINDOW: usize = 3000;

/// Which of the open room's stored messages its timeline is built from.
/// Only these are opened and rebuilt when a message comes, so a long history
/// costs nothing until it's scrolled back to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TimelineWindow {
    /// The newest this many, as a conversation opens or steps back.
    Latest(usize),
    /// A long unread backlog: start at the receipt and grow toward the present.
    Page { offset: usize, limit: usize },
    /// This message and every one after it: once a window is loaded, it
    /// keeps its oldest message while new ones come, so rows are added
    /// below and none drop off the top.
    From(String),
    /// Everything the room keeps.
    All,
}

impl TimelineWindow {
    pub(super) fn opening() -> Self {
        Self::Latest(TIMELINE_WINDOW)
    }

    pub(super) fn present(&self) -> bool {
        !matches!(self, Self::Page { .. })
    }
}

fn linked_reference(shown: &hushroom_cordn::nostr::references::LinkedMedia) -> MediaReference {
    MediaReference {
        url: shown.url.clone(),
        mime: shown.mime.clone(),
        filename: shown.name(),
        plaintext_hash_hex: String::new(),
        nonce_hex: String::new(),
        version: String::new(),
        dim: shown
            .dimensions
            .map(|(width, height)| format!("{width}x{height}")),
        blurhash: None,
        thumbhash: None,
        alt: shown.alt.clone(),
        duration_ms: None,
        waveform: None,
    }
}

fn linked_attachment(
    shown: &hushroom_cordn::nostr::references::LinkedMedia,
    preview: Option<Arc<Picture>>,
    known_dimensions: Option<(u32, u32)>,
    preview_failed: bool,
    placement: Placement,
) -> Attachment {
    Attachment {
        name: hushroom_cordn::codec::imeta::shown_file_name(&shown.name()),
        size: None,
        image: !shown.is_video(),
        // Where the address or event does not say, the picture itself does
        // once it has been decoded at least once.
        dimensions: shown
            .dimensions
            .or_else(|| preview.as_ref().map(|p| (p.width, p.height)))
            .or(known_dimensions),
        preview,
        preview_failed,
        placement,
        spoiler: false,
        video: shown.is_video(),
        gif: None,
        url: Some(shown.url.as_str().into()),
        description: shown.alt.clone(),
    }
}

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
        let msg = self.runtime.store_message(gid, eid).ok()??;
        Some(message_target(&msg))
    }

    /// The open room's window as it opens: its newest messages, and back
    /// to its first unread one when that is further.
    pub(super) fn open_window_for(&self, gid: &str, last_read_cursor: i64) -> TimelineWindow {
        let unread = self
            .runtime
            .store_messages_after_cursor_count(gid, last_read_cursor)
            .unwrap_or(0);
        if unread + AROUND_MARGIN > MOST_OPENING_WINDOW {
            let count = self.runtime.store_message_count(gid).unwrap_or(unread);
            return TimelineWindow::Page {
                offset: count.saturating_sub(unread + AROUND_MARGIN),
                limit: TIMELINE_WINDOW,
            };
        }
        TimelineWindow::Latest(TIMELINE_WINDOW.max(unread + AROUND_MARGIN))
    }

    /// The stored messages of the open room's window, oldest first. A
    /// window of the newest settles to the oldest message it loaded.
    fn open_window_messages(&mut self, gid: &str) -> Vec<MessageRecord> {
        match self.open_window.clone() {
            TimelineWindow::Page { offset, limit } => {
                let mut msgs = self
                    .runtime
                    .store_message_page(gid, offset, limit + 1)
                    .unwrap_or_default();
                if msgs.len() > limit {
                    msgs.pop();
                } else if let Some(first) = msgs.first() {
                    self.open_window = TimelineWindow::From(first.event_id.clone());
                }
                msgs
            }
            TimelineWindow::Latest(limit) => {
                let msgs = self
                    .runtime
                    .store_latest_messages(gid, limit)
                    .unwrap_or_default();
                self.open_window = match msgs.first() {
                    Some(first) if msgs.len() >= limit => {
                        TimelineWindow::From(first.event_id.clone())
                    }
                    _ => TimelineWindow::All,
                };
                msgs
            }
            TimelineWindow::From(oldest) => {
                let msgs = self
                    .runtime
                    .store_messages_from(gid, &oldest)
                    .unwrap_or_default();
                if msgs.is_empty() {
                    // Its oldest is gone: open afresh.
                    self.open_window = TimelineWindow::opening();
                    return self.open_window_messages(gid);
                }
                msgs
            }
            TimelineWindow::All => self.runtime.store_messages(gid).unwrap_or_default(),
        }
    }

    /// Whether the open room's window reaches back to its first message.
    pub(super) fn open_window_reaches_start(&self, gid: &str) -> bool {
        let count = || self.runtime.store_message_count(gid).unwrap_or(0);
        match &self.open_window {
            TimelineWindow::All => true,
            TimelineWindow::Page { offset, .. } => *offset == 0,
            TimelineWindow::Latest(limit) => count() <= *limit,
            TimelineWindow::From(oldest) => self
                .runtime
                .store_messages_since_count(gid, oldest)
                .ok()
                .flatten()
                .is_none_or(|shown| shown >= count()),
        }
    }

    /// Widens the open room's window by a page of older messages.
    pub(super) fn open_window_step_back(&mut self, gid: &str) {
        if let TimelineWindow::Page { offset, limit } = &mut self.open_window {
            let earlier = (*offset).min(TIMELINE_PAGE);
            *offset -= earlier;
            *limit += earlier;
        } else if let TimelineWindow::From(oldest) = &self.open_window {
            let shown = self
                .runtime
                .store_messages_since_count(gid, oldest)
                .ok()
                .flatten()
                .unwrap_or(0);
            self.open_window = TimelineWindow::Latest(shown + TIMELINE_PAGE);
        }
    }

    /// Widens the open room's window back to `event_id`, with some before
    /// it, when it doesn't reach that far.
    pub(super) fn open_window_reach(&mut self, gid: &str, event_id: &str) {
        let since = |id: &str| {
            self.runtime
                .store_messages_since_count(gid, id)
                .ok()
                .flatten()
        };
        let shown = match &self.open_window {
            TimelineWindow::All => return,
            TimelineWindow::From(oldest) => since(oldest).unwrap_or(0),
            TimelineWindow::Latest(limit) => *limit,
            TimelineWindow::Page { .. } => 0,
        };
        if let Some(needed) = since(event_id)
            && needed > shown
        {
            self.open_window = TimelineWindow::Latest(needed + AROUND_MARGIN);
        }
    }

    pub(super) fn publish_timeline(&mut self, room: &str, events: &UnboundedSender<Event>) {
        let messages = self
            .build_timeline_inner(room, true)
            .into_iter()
            .map(Arc::new)
            .collect();
        if self.visible_items.is_none()
            && let Some(item) = &self.open_unread_hint
        {
            let _ = events.send(Event::FirstUnread {
                room: room.to_owned(),
                item: item.clone(),
            });
        }
        let _ = events.send(Event::Timeline {
            room: room.to_owned(),
            messages,
        });
    }

    pub(super) fn build_timeline(&mut self, room: &str) -> Vec<ChatMessage> {
        self.build_timeline_inner(room, false)
    }

    fn build_timeline_inner(&mut self, room: &str, for_open_room: bool) -> Vec<ChatMessage> {
        let Some(gid) = parse_room(room).map(str::to_owned) else {
            return vec![];
        };
        let Ok(Some(group_info)) = self.runtime.store_group_info(&gid) else {
            return vec![];
        };
        if for_open_room {
            // Only the open room's rows have Load buttons to press.
            self.media_gate.held.clear();
        }
        let mut stored = if for_open_room {
            self.open_window_messages(&gid)
        } else {
            self.runtime.store_messages(&gid).unwrap_or_default()
        };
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
        let is_admin = group_info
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
        // Messages replied to from before the window are quoted all the
        // same: they're looked up one by one.
        let earlier_replied: Vec<MessageRecord> = {
            let in_window: HashSet<&str> = stored.iter().map(|m| m.event_id.as_str()).collect();
            let missing: Vec<String> = stored
                .iter()
                .filter_map(|m| references::parse_thread(&m.tags))
                .map(|thread| thread.parent_id)
                .filter(|parent| !in_window.contains(parent.as_str()))
                .collect::<HashSet<_>>()
                .into_iter()
                .collect();
            if missing.is_empty() {
                Vec::new()
            } else {
                let ids: Vec<&str> = missing.iter().map(String::as_str).collect();
                self.runtime
                    .store_messages_by_id(&gid, &ids)
                    .unwrap_or_default()
            }
        };
        let msg_by_id: HashMap<&str, &MessageRecord> = stored
            .iter()
            .chain(&earlier_replied)
            .map(|m| (m.event_id.as_str(), m))
            .collect();
        let runtime_for_mk = self.runtime.clone();
        let gid_for_mk = gid.clone();
        let mut group_media_key: Option<Option<Vec<u8>>> = None;
        let mut fallback_media_key = || -> Option<Vec<u8>> {
            group_media_key
                .get_or_insert_with(|| {
                    runtime_for_mk
                        .store_group(&gid_for_mk)
                        .ok()
                        .flatten()
                        .and_then(|g| CordnGroup::restore_snapshot(&g.state_bytes).ok())
                        .and_then(|cg| cg.exporter_encrypted_media().ok())
                        .map(|k| k.to_vec())
                })
                .clone()
        };
        let default_blossom = self.default_blossom_base();

        let mut timeline = Vec::new();
        let mut rows_missing: Vec<(String, Vec<String>, Vec<(String, PreviewJob)>)> = Vec::new();
        let mut unread_start = None;

        for m in &stored {
            if m.cursor > group_info.last_read_cursor && unread_start.is_none() {
                unread_start = Some(timeline.len());
            }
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
                    rows_missing.push((item_id(&m.event_id), Vec::new(), Vec::new()));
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
                rows_missing.push((item_id(&m.event_id), Vec::new(), Vec::new()));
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
                let event = card
                    .map(|card| Arc::new(super::calendar::event_view(card, &own_pk, &profiles)));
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
                rows_missing.push((item_id(&m.event_id), Vec::new(), Vec::new()));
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
                .map(|entry| {
                    let mine = entry
                        .authors
                        .iter()
                        .any(|s| s.eq_ignore_ascii_case(&own_pk));
                    let mut authors = Vec::with_capacity(entry.authors.len());
                    if mine {
                        authors.push("You".to_owned());
                    }
                    for pk in &entry.authors {
                        if !pk.eq_ignore_ascii_case(&own_pk) {
                            authors.push(display_author(pk, &profiles));
                        }
                    }
                    Reaction {
                        mine,
                        count: entry.authors.len(),
                        key: entry.emoji.clone(),
                        authors,
                    }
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

            let mut row_present_keys: Vec<String> = Vec::new();
            let mut row_missing_jobs: Vec<(String, PreviewJob)> = Vec::new();
            // The pictures waiting for their Load button: by attachment
            // index, with their preview's cache key.
            let mut row_held: Vec<(usize, String)> = Vec::new();
            let emoji_media = EmojiMedia::find(&m.tags);
            let has_custom_react = annotations
                .reactions
                .get(&m.event_id)
                .is_some_and(|entries| {
                    entries
                        .iter()
                        .any(|e| e.custom.is_some() && e.key.is_none())
                });
            let imetas: Vec<MediaReference> =
                m.tags.iter().filter_map(|t| Imeta::parse(t)).collect();
            let needs_mk = !imetas.is_empty() || !emoji_media.is_empty() || has_custom_react;
            let mk = if needs_mk {
                m.media_key.clone().or_else(&mut fallback_media_key)
            } else {
                None
            };
            let mut voice_message = None;
            let mut attachments = Vec::with_capacity(imetas.len());
            for im in imetas {
                let is_voice = voice_message.is_none() && im.is_voice_note();
                if is_voice {
                    let duration_ms = im.duration_ms.unwrap_or(0);
                    let waveform_bytes: Vec<u8> = if let Some(ref wf) = im.waveform {
                        wf.iter()
                            .map(|val| (val.clamp(0.0, 1.0) * 255.0) as u8)
                            .collect()
                    } else {
                        Vec::new()
                    };
                    voice_message = Some(crate::chat::VoiceMessage {
                        duration_ms,
                        waveform: Arc::from(waveform_bytes),
                    });
                }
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
                let looked = is_img
                    .then(|| self.previews.peek(&cache_key).cloned())
                    .flatten();
                let preview = if is_img {
                    match &looked {
                        Some(pic) => {
                            row_present_keys.push(cache_key.clone());
                            pic.clone()
                        }
                        None => {
                            if let Some(ref key) = mk {
                                let mut full_ref = im.clone();
                                if !full_ref.url.starts_with("http://")
                                    && !full_ref.url.starts_with("https://")
                                    && let Some(base) = default_blossom.as_deref()
                                {
                                    full_ref.url =
                                        format!("{base}/{}", full_ref.plaintext_hash_hex);
                                }
                                let (job, held) = self.media_gate.encrypted_job(
                                    &cache_key,
                                    own,
                                    full_ref,
                                    key.clone(),
                                );
                                if held {
                                    row_held.push((attachments.len(), cache_key.clone()));
                                }
                                row_missing_jobs.push((cache_key.clone(), job));
                            }
                            None
                        }
                    }
                } else {
                    None
                };
                let known_dimensions = self.preview_dimensions.get(&cache_key).copied();
                attachments.push(Attachment {
                    name,
                    size: None,
                    image: is_img,
                    dimensions: dimensions
                        .or_else(|| preview.as_ref().map(|p| (p.width, p.height)))
                        .or(known_dimensions),
                    preview,
                    preview_failed: matches!(looked, Some(None)),
                    // The voice note plays from its waveform, not as a file.
                    placement: if is_voice {
                        Placement::Voice
                    } else {
                        Placement::Message
                    },
                    spoiler: false,
                    video: im.is_video(),
                    gif: None,
                    url: Some(im.url.into()),
                    description: im.alt,
                });
            }

            let mut inline_emojis: Vec<(String, Arc<Picture>)> = Vec::new();
            let put_inline_emoji =
                |list: &mut Vec<(String, Arc<Picture>)>, key: String, pic: Arc<Picture>| {
                    if let Some(entry) = list.iter_mut().find(|(k, _)| k == &key) {
                        entry.1 = pic;
                    } else {
                        list.push((key, pic));
                    }
                };
            // 1. Encrypted `emoji-media` tags on this message (custom emojis, stickers, shrunk inline GIFs).
            for (sc_name, em) in emoji_media {
                let hash_or_url = if !em.media.plaintext_hash_hex.is_empty() {
                    em.media.plaintext_hash_hex.clone()
                } else {
                    em.media.url.clone()
                };
                let cache_key = format!("emoji:{}:{}", sc_name, hash_or_url);
                if let Some(pic) = self.custom_emoji_pictures.get(&sc_name) {
                    put_inline_emoji(&mut inline_emojis, sc_name.clone(), pic.clone());
                } else if let Some(Some(pic)) = self.previews.peek(&cache_key).cloned() {
                    row_present_keys.push(cache_key);
                    put_inline_emoji(&mut inline_emojis, sc_name.clone(), pic.clone());
                    self.custom_emoji_pictures.insert(sc_name.clone(), pic);
                } else if self.previews.peek(&cache_key).is_none()
                    && let Some(ref key) = mk
                {
                    let mut full_ref = em.media.clone();
                    if !full_ref.url.starts_with("http://")
                        && !full_ref.url.starts_with("https://")
                        && let Some(base) = default_blossom.as_deref()
                    {
                        full_ref.url = format!("{base}/{}", full_ref.plaintext_hash_hex);
                    }
                    // Sending it again fetches it from here.
                    self.remember_expression(
                        &sc_name,
                        ExpressionSource::Encrypted {
                            mref: full_ref.clone(),
                            key: key.clone(),
                        },
                    );
                    row_missing_jobs.push((
                        cache_key,
                        PreviewJob::Encrypted {
                            mref: full_ref,
                            key: key.clone(),
                        },
                    ));
                }
            }
            // 2. NIP-30 `["emoji", shortcode, url]` tags on this message.
            for pe in Nip30::emoji_in(&m.tags) {
                if let Some(pic) = self.custom_emoji_pictures.get(&pe.name) {
                    put_inline_emoji(&mut inline_emojis, pe.name, pic.clone());
                } else {
                    self.register_custom_emoji_shortcode(&pe.name, &pe.url);
                    // A message's custom emoji wait while media doesn't load
                    // by itself, showing their shortcode, as on cordn.net.
                    if self.media_gate.privacy.auto_load {
                        self.queue_emoji_url_fetch(&pe.name, &pe.url);
                    }
                }
            }
            // 3. Any `:shortcode:` in message text that matches a built-in sticker or cached custom emoji.
            for sc in Nip30::extract_shortcodes(&body_raw) {
                if inline_emojis.iter().any(|(k, _)| k == &sc) {
                    continue;
                }
                if let Some(pic) = self.custom_emoji_pictures.get(&sc) {
                    put_inline_emoji(&mut inline_emojis, sc, pic.clone());
                } else if self.media_gate.privacy.auto_load {
                    // Fetched as it first shows.
                    self.want_expressions([sc]);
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
                    if !sc.is_empty() {
                        if let Some(pic) = self.custom_emoji_pictures.get(sc) {
                            put_inline_emoji(&mut inline_emojis, sc.to_owned(), pic.clone());
                        } else if entry.custom.is_none() && self.media_gate.privacy.auto_load {
                            self.want_expressions([sc.to_owned()]);
                        }
                    }
                    if let Some(ref em) = entry.custom {
                        let hash_or_url = if !em.media.plaintext_hash_hex.is_empty() {
                            em.media.plaintext_hash_hex.clone()
                        } else {
                            em.media.url.clone()
                        };
                        let cache_key = format!("emoji:{}:{}", em.name, hash_or_url);
                        if let Some(pic) = self.custom_emoji_pictures.get(&em.name) {
                            put_inline_emoji(&mut inline_emojis, em.name.clone(), pic.clone());
                        } else if let Some(Some(pic)) = self.previews.peek(&cache_key).cloned() {
                            row_present_keys.push(cache_key);
                            put_inline_emoji(&mut inline_emojis, em.name.clone(), pic.clone());
                            self.custom_emoji_pictures.insert(em.name.clone(), pic);
                        } else if self.previews.peek(&cache_key).is_none()
                            && let Some(ref key) = entry.key.as_ref().or(mk.as_ref())
                        {
                            let mut full_ref = em.media.clone();
                            if !full_ref.url.starts_with("http://")
                                && !full_ref.url.starts_with("https://")
                                && let Some(base) = default_blossom.as_deref()
                            {
                                full_ref.url = format!("{base}/{}", full_ref.plaintext_hash_hex);
                            }
                            row_missing_jobs.push((
                                cache_key,
                                PreviewJob::Encrypted {
                                    mref: full_ref,
                                    key: (*key).clone(),
                                },
                            ));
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
                // Bare public picture and video addresses in the message show
                // with its own files. They are fetched through the same open,
                // anonymous client as the media of events a message refers to.
                for shown in hushroom_cordn::nostr::references::media_in_text(&body_raw) {
                    let media = linked_reference(&shown);
                    let cache_key = format!("linked:{}", shown.url);
                    let known_dimensions = self.preview_dimensions.get(&cache_key).copied();
                    let looked = self.previews.peek(&cache_key).cloned();
                    if looked.is_some() {
                        row_present_keys.push(cache_key.clone());
                    } else if !shown.is_video() {
                        if !self.media_gate.admits(&cache_key) {
                            row_held.push((attachments.len(), cache_key.clone()));
                        }
                        row_missing_jobs.push((
                            cache_key,
                            PreviewJob::Linked {
                                media: media.clone(),
                            },
                        ));
                    }
                    let preview = looked.clone().flatten();
                    attachments.push(linked_attachment(
                        &shown,
                        preview,
                        known_dimensions,
                        matches!(looked, Some(None)),
                        Placement::Message,
                    ));
                    linked.push(media);
                }

                // Notes, articles and other events the message refers to.
                // A repository, issue or patch has a card of its own. With
                // embedded notes off none is looked up: each stays a link.
                let mut referred = HashSet::new();
                for reference in reference_cards::to_look_up(&body_raw, self.embedded_notes) {
                    if embeds.len() >= reference_cards::CARDS_A_MESSAGE {
                        break;
                    }
                    if crate::git_links::parse_git_link(&reference.token).is_some()
                        || !referred.insert(reference.target.key())
                    {
                        continue;
                    }
                    if let Some(found) = self.runtime.referenced_or_fetch(&gid, &reference.target) {
                        // Its pictures and videos are the message's
                        // attachments after its own files, placed in the card.
                        for shown in reference_cards::media(&found) {
                            if linked.iter().any(|media| media.url == shown.url) {
                                continue;
                            }
                            let media = linked_reference(&shown);
                            let cache_key = format!("linked:{}", shown.url);
                            let known_dimensions = self.preview_dimensions.get(&cache_key).copied();
                            let looked = self.previews.peek(&cache_key).cloned();
                            if looked.is_some() {
                                row_present_keys.push(cache_key.clone());
                            } else if !shown.is_video() {
                                if !self.media_gate.admits(&cache_key) {
                                    row_held.push((attachments.len(), cache_key.clone()));
                                }
                                row_missing_jobs.push((
                                    cache_key,
                                    PreviewJob::Linked {
                                        media: media.clone(),
                                    },
                                ));
                            }
                            let preview = looked.clone().flatten();
                            attachments.push(linked_attachment(
                                &shown,
                                preview,
                                known_dimensions,
                                matches!(looked, Some(None)),
                                Placement::Embed(embeds.len()),
                            ));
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
            let formatted =
                crate::application::compose::has_markdown(&body) || !inline_emojis.is_empty();

            let is_bot = profiles.get(&m.sender).is_some_and(|p| {
                p.details.bot
                    || p.details.name.as_deref().is_some_and(|n| {
                        let lower = n.to_lowercase();
                        lower.ends_with("(bot)") || lower.ends_with("[bot]") || lower == "bot"
                    })
            });

            let row_item = item_id(&m.event_id);
            timeline.push(ChatMessage {
                id: row_item.clone(),
                item: row_item.clone(),
                sender: m.sender.clone(),
                author,
                avatar,
                body,
                formatted,
                bot: is_bot,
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
                voice: voice_message,
                mentions_me,
                replies_to_me,
                can_reply: true,
                can_edit: own && !has_poll && !has_chess,
                can_delete: own || is_admin,
                can_react: true,
                can_forward: true,
                can_pin: true,
                held_media: row_held.iter().map(|(index, _)| *index).collect(),
                ..Default::default()
            });
            if row_held.is_empty() {
                self.media_gate.held.remove(&row_item);
            } else {
                self.media_gate.held.insert(row_item.clone(), row_held);
            }
            rows_missing.push((row_item, row_present_keys, row_missing_jobs));
        }

        if for_open_room {
            self.open_missing_previews = rows_missing;
            self.open_unread_hint = unread_start
                .filter(|_| group_info.unread_count > 0)
                .and_then(|start| {
                    timeline[start..].iter().find(|row| {
                        !row.own
                            && row
                                .notice
                                .as_ref()
                                .is_none_or(|n| n.kind != NoticeKind::SyncIssue)
                    })
                })
                .map(|row| row.item.clone());
            self.schedule_open_previews();
        } else {
            for (idx, (_, present_keys, jobs)) in rows_missing.into_iter().enumerate() {
                if timeline.get(idx).is_some_and(|m| m.pinned) {
                    for key in present_keys {
                        self.previews.touch(&key);
                    }
                    for (cache_key, job) in jobs {
                        if self.previews.peek(&cache_key).is_none()
                            && self.media_gate.admits_job(&cache_key, &job)
                            && !self.preview_inflight.contains(&cache_key)
                            && !self
                                .preview_queue
                                .iter()
                                .any(|(_, existing, _)| existing == &cache_key)
                        {
                            self.preview_queue
                                .push_back((room.to_owned(), cache_key, job));
                        }
                    }
                }
            }
            self.pump_preview_queue();
        }

        timeline
    }

    pub(super) fn pinned_messages(&mut self, room: &str) -> Vec<ChatMessage> {
        let mut all = self.build_timeline(room);
        all.retain(|m| m.pinned);
        all.reverse();
        all
    }

    /// Which of a message's files is its voice note: the first that is, as
    /// the timeline shows it.
    pub(super) fn voice_attachment_index(&self, room: &str, item: &str) -> Option<usize> {
        let gid = parse_room(room)?;
        let eid = parse_item(item)?;
        let msg = self.runtime.store_message(gid, eid).ok()??;
        msg.tags
            .iter()
            .filter_map(|t| Imeta::parse(t))
            .position(|im| im.is_voice_note())
    }

    pub(super) fn attachment_ref(
        &self,
        room: &str,
        item: &str,
        index: usize,
    ) -> Option<(String, MediaReference, Option<MediaKey>)> {
        let gid = parse_room(room)?.to_owned();
        let eid = parse_item(item)?;
        let msg = self.runtime.store_message(&gid, eid).ok()??;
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

    pub(super) fn list_reactors(
        &self,
        room: &str,
        item: &str,
        key: &str,
    ) -> Vec<crate::chat::Reactor> {
        let (Some(gid), Some(eid)) = (parse_room(room), parse_item(item)) else {
            return vec![];
        };
        // Only what came after a message reacts to it.
        let stored = self
            .runtime
            .store_messages_from(gid, eid)
            .unwrap_or_default();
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

    pub(super) fn list_poll_voters(
        &self,
        room: &str,
        item: &str,
        answer_idx: u64,
    ) -> Vec<crate::chat::Reactor> {
        let (Some(gid), Some(eid)) = (parse_room(room), parse_item(item)) else {
            return vec![];
        };
        // Only what came after a poll votes in it.
        let stored = self
            .runtime
            .store_messages_from(gid, eid)
            .unwrap_or_default();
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
