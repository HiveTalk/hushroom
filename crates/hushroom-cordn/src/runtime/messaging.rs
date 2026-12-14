//! Sending into a group: text, edits, deletions, reactions, pins, polls, calls
//! and media, each sealed in an envelope and committed to the group's stream.

use super::*;
use crate::codec::media::MediaOpener;
use crate::part_file::PartFile;
use std::path::Path;

/// Said when a message is larger than a coordinator takes.
pub const TOO_LONG_MESSAGE: &str = "This message is too long to send. A coordinator takes about 1 MB at most; send it in parts or as a file.";

/// The largest kept copy [`AccountRuntime::save_media`] reads instead of
/// downloading: the cache seals a file whole, so it is read whole.
pub const SAVE_FROM_CACHE_MOST: u64 = 16 * 1024 * 1024;

/// How long a save may download for in all: a large file on a slow link
/// takes longer than a picture's two minutes.
const SAVE_WITHIN: std::time::Duration = std::time::Duration::from_secs(60 * 60);
/// How long a save waits for the next piece before it gives up.
const SAVE_STALL: std::time::Duration = std::time::Duration::from_secs(60);

/// Why [`AccountRuntime::save_media`] saved nothing.
#[derive(Debug, Error)]
pub enum SaveMediaError {
    /// The file could not be fetched, or it was not the one the message
    /// sealed.
    #[error("{0}")]
    Download(String),
    #[error("{0}")]
    Write(std::io::Error),
}

/// A file's caption: its text, the pictures of the custom emoji it names,
/// and any other tags its message carries, such as NIP-30 `emoji` tags.
#[derive(Clone, Debug, Default)]
pub struct Caption {
    pub text: String,
    pub emoji: Vec<EmojiFile>,
    pub tags: Vec<Vec<String>>,
}

/// A custom emoji's picture, to be sealed as an `emoji-media` tag.
#[derive(Clone, Debug)]
pub struct EmojiFile {
    pub shortcode: String,
    pub filename: String,
    pub mime: String,
    pub bytes: Vec<u8>,
}

impl AccountRuntime {
    pub async fn send_text(
        &self,
        gid: &str,
        content: &str,
        reply_to: Option<&MessageTarget>,
    ) -> Result<MessageRecord, RuntimeError> {
        self.send_text_with_extra_tags(gid, content, reply_to, Vec::new())
            .await
    }

    pub async fn send_text_with_extra_tags(
        &self,
        gid: &str,
        content: &str,
        reply_to: Option<&MessageTarget>,
        extra_tags: Vec<Vec<String>>,
    ) -> Result<MessageRecord, RuntimeError> {
        let shape = text_outbound(content, reply_to, extra_tags);
        self.send_envelope(gid, shape.kind, &shape.content, shape.tags)
            .await
    }

    /// Encrypts and uploads a custom emoji or inline shrunk GIF to Blossom under the group's
    /// current `encrypted-media` exporter key and returns the `["emoji-media", ...]` tag.
    pub async fn prepare_emoji_media_tag(
        &self,
        gid: &str,
        shortcode: &str,
        filename: &str,
        mime: &str,
        plaintext: &[u8],
    ) -> Result<Vec<String>, RuntimeError> {
        let record = self
            .store_group(gid)?
            .ok_or_else(|| RuntimeError::Invalid(format!("Group {gid} not found")))?;
        let group = CordnGroup::restore_snapshot(&record.state_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let media_key = group
            .exporter_encrypted_media()
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        self.seal_emoji(&media_key, shortcode, filename, mime, plaintext)
            .await
    }

    /// Seals and uploads a custom emoji's picture under `media_key` and
    /// returns its `["emoji-media", ...]` tag.
    async fn seal_emoji(
        &self,
        media_key: &[u8],
        shortcode: &str,
        filename: &str,
        mime: &str,
        plaintext: &[u8],
    ) -> Result<Vec<String>, RuntimeError> {
        let enc = encrypt_media(media_key, plaintext, mime, filename)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let servers = {
            let store = self.store.locked();
            let _ = store.save_media_cache(&enc.plaintext_hash_hex(), plaintext);
            Self::media_upload_servers(store.blossom_servers()?)
        };
        let uploaded = self
            .blossom
            .upload_with_fallback(&servers, &enc.blob, Some(&self.signer), true)
            .await
            .map_err(|e| RuntimeError::Blossom(e.to_string()))?;
        let mref = MediaReference {
            url: uploaded.url,
            mime: mime.to_string(),
            filename: filename.to_string(),
            plaintext_hash_hex: enc.plaintext_hash_hex(),
            nonce_hex: enc.nonce_hex(),
            version: MEDIA_VERSION.to_string(),
            dim: None,
            blurhash: None,
            thumbhash: None,
            alt: None,
            duration_ms: None,
            waveform: None,
        };
        Ok(crate::codec::imeta::EmojiMedia::build(shortcode, &mref))
    }

    /// Sends a NIP-53 `kind 30312` call announcement (`open` or `closed`) inside the MLS group.
    pub async fn send_call_announcement(
        &self,
        gid: &str,
        announcement: &crate::calls::CallAnnouncement,
    ) -> Result<MessageRecord, RuntimeError> {
        tracing::info!(
            gid = &gid[..gid.len().min(8)],
            status = announcement.status.wire(),
            has_strand = announcement.strand.is_some(),
            "sending Cordn call announcement"
        );
        self.send_envelope(gid, crate::chat::kinds::KIND_CALL, "", announcement.tags())
            .await
    }

    /// Returns `(epoch, e2ee_call_exporter_32, member_pubkeys)` for a group to derive LiveKit E2EE keys.
    pub fn group_call_material(
        &self,
        gid: &str,
    ) -> Result<(u64, [u8; 32], Vec<String>), RuntimeError> {
        let record = self
            .store_group(gid)?
            .ok_or_else(|| RuntimeError::Invalid(format!("Group {gid} not found")))?;
        if record.status != "active" {
            return Err(RuntimeError::Invalid(format!(
                "Group {gid} is {}",
                record.status
            )));
        }
        let group = CordnGroup::restore_snapshot(&record.state_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let exporter = group
            .exporter_call_key()
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let mut members: Vec<String> = group.members().into_iter().map(|(_, pk)| pk).collect();
        if let Some(other) = record.other_member
            && !members.iter().any(|m| m.eq_ignore_ascii_case(&other))
        {
            members.push(other);
        }
        tracing::debug!(
            gid = &gid[..gid.len().min(8)],
            epoch = group.epoch(),
            members = members.len(),
            "derived Cordn group call exporter material"
        );
        Ok((group.epoch(), exporter, members))
    }

    /// Fetches the user's NIP-30 custom emoji packs and GIFs from discovery/search relays.
    pub async fn fetch_user_expressions(
        &self,
    ) -> (
        Vec<crate::codec::nip30::EmojiPack>,
        Vec<crate::codec::nip30::UserGif>,
    ) {
        if !matches!(self.transport_override, TransportOverride::RealRelays) {
            return (Vec::new(), Vec::new());
        }
        let mut relays = self.store_discovery_relays().unwrap_or_default();
        for sr in self.store_search_relays().unwrap_or_default() {
            if !relays.contains(&sr) {
                relays.push(sr);
            }
        }
        crate::codec::nip30::fetch_user_expressions(&self.relays, &self.pubkey_hex(), &relays).await
    }

    pub async fn send_edit(
        &self,
        gid: &str,
        target: &MessageTarget,
        new_content: &str,
    ) -> Result<MessageRecord, RuntimeError> {
        let tags = edit_tags(target, mention_tags(&mentions::pubkeys_in(new_content)));
        self.send_envelope(gid, crate::chat::kinds::KIND_EDIT, new_content.trim(), tags)
            .await
    }

    pub async fn send_delete(
        &self,
        gid: &str,
        target: &MessageTarget,
    ) -> Result<MessageRecord, RuntimeError> {
        self.send_envelope(
            gid,
            crate::chat::kinds::KIND_DELETION,
            "",
            delete_tags(target),
        )
        .await
    }

    pub async fn send_react(
        &self,
        gid: &str,
        target: &MessageTarget,
        emoji: &str,
    ) -> Result<MessageRecord, RuntimeError> {
        self.send_react_with_extra_tags(gid, target, emoji, Vec::new())
            .await
    }

    pub async fn send_react_with_extra_tags(
        &self,
        gid: &str,
        target: &MessageTarget,
        emoji: &str,
        extra_tags: Vec<Vec<String>>,
    ) -> Result<MessageRecord, RuntimeError> {
        let mut tags = reaction_tags(target);
        tags.extend(extra_tags);
        self.send_envelope(gid, crate::chat::kinds::KIND_REACTION, emoji.trim(), tags)
            .await
    }

    pub async fn send_pin(
        &self,
        gid: &str,
        target: &MessageTarget,
        pin: bool,
    ) -> Result<MessageRecord, RuntimeError> {
        let op = if pin { PinOp::Add } else { PinOp::Remove };
        self.send_envelope(gid, crate::chat::kinds::KIND_PIN, "", pin_tags(target, op))
            .await
    }

    pub async fn send_poll(
        &self,
        gid: &str,
        draft: &PollDraft,
    ) -> Result<MessageRecord, RuntimeError> {
        let tags = polls::poll_tags(draft, now_unix_secs()).map_err(RuntimeError::Invalid)?;
        self.send_envelope(gid, crate::chat::kinds::KIND_POLL, &draft.question, tags)
            .await
    }

    pub async fn send_vote(
        &self,
        gid: &str,
        target: &MessageTarget,
        option_ids: &[String],
        def: Option<&PollDefinition>,
    ) -> Result<MessageRecord, RuntimeError> {
        let tags = polls::response_tags(target, option_ids).map_err(RuntimeError::Invalid)?;
        let fallback = polls::describe_vote(def, option_ids);
        self.send_envelope(gid, crate::chat::kinds::KIND_POLL_RESPONSE, &fallback, tags)
            .await
    }

    /// Blossom servers for uploads: the user's configured servers first,
    /// then any missing defaults as a safety net. Blossom blobs are
    /// encrypted, content-addressed ciphertext, so a fallback server learns
    /// nothing beyond size; configured servers keep priority for everything
    /// they can actually accept, and large media no longer fails outright
    /// when a stale or trimmed server list caps out below video sizes.
    pub(super) fn media_upload_servers(configured: Vec<String>) -> Vec<String> {
        let mut out = configured;
        for server in instance::active().blossom_servers {
            let trimmed = server.trim_end_matches('/');
            if !out.iter().any(|s| s.trim_end_matches('/') == trimmed) {
                out.push(server.to_string());
            }
        }
        out
    }

    // What a file needs said of it to be sent: the group, the file, and how
    // it is shown.
    #[allow(clippy::too_many_arguments)]
    pub async fn send_media(
        &self,
        gid: &str,
        filename: &str,
        mime: &str,
        plaintext: &[u8],
        caption: &str,
        dim: Option<&str>,
        reply_to: Option<&MessageTarget>,
    ) -> Result<MessageRecord, RuntimeError> {
        let caption = Caption {
            text: caption.to_owned(),
            ..Caption::default()
        };
        self.send_media_captioned(gid, filename, mime, plaintext, dim, caption, reply_to)
            .await
    }

    /// Sends a file with a caption that may name custom emoji: each emoji's
    /// picture is sealed under the same key as the file, in the same hold
    /// on the group, so whoever can open the file can open them, as
    /// cordn.net sends a caption's emoji. An emoji that can't be uploaded is
    /// left out and the file still goes.
    #[allow(clippy::too_many_arguments)]
    pub async fn send_media_captioned(
        &self,
        gid: &str,
        filename: &str,
        mime: &str,
        plaintext: &[u8],
        dim: Option<&str>,
        caption: Caption,
        reply_to: Option<&MessageTarget>,
    ) -> Result<MessageRecord, RuntimeError> {
        let lock = self.group_lock(gid).await;
        let _guard = lock.lock().await;
        let _ = self.catch_up_group_locked(gid).await;
        let record = self
            .store_group(gid)?
            .ok_or_else(|| RuntimeError::Invalid(format!("Group {gid} not found")))?;
        let group = CordnGroup::restore_snapshot(&record.state_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let media_key = group
            .exporter_encrypted_media()
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let enc = encrypt_media(&media_key, plaintext, mime, filename)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;

        let servers = {
            let store = self.store.locked();
            let _ = store.save_media_cache(&enc.plaintext_hash_hex(), plaintext);
            Self::media_upload_servers(store.blossom_servers()?)
        };
        let uploaded = self
            .blossom
            .upload_with_fallback(&servers, &enc.blob, Some(&self.signer), true)
            .await
            .map_err(|e| RuntimeError::Blossom(e.to_string()))?;
        let mref = MediaReference {
            url: uploaded.url,
            mime: mime.to_string(),
            filename: filename.to_string(),
            plaintext_hash_hex: enc.plaintext_hash_hex(),
            nonce_hex: enc.nonce_hex(),
            version: MEDIA_VERSION.to_string(),
            dim: dim.map(str::to_string),
            blurhash: None,
            thumbhash: None,
            alt: None,
            duration_ms: None,
            waveform: None,
        };
        let mut tags = vec![Imeta::build(&mref)];
        for emoji in &caption.emoji {
            match self
                .seal_emoji(
                    &media_key,
                    &emoji.shortcode,
                    &emoji.filename,
                    &emoji.mime,
                    &emoji.bytes,
                )
                .await
            {
                Ok(tag) => tags.push(tag),
                Err(err) => tracing::warn!(%err, "left a caption's custom emoji out"),
            }
        }
        tags.extend(caption.tags);
        let shape = text_outbound(&caption.text, reply_to, tags);
        self.send_envelope_locked(gid, shape.kind, &shape.content, shape.tags, None)
            .await
    }

    /// A sealed file this device keeps in its media cache: one it sent, or
    /// one it downloaded before. Nothing is fetched; `None` when the cache
    /// has no copy, as for a file a linked device sent.
    pub async fn kept_media(
        &self,
        media_ref: &MediaReference,
    ) -> Result<Option<Vec<u8>>, RuntimeError> {
        if media_ref.plaintext_hash_hex.is_empty() {
            return Ok(None);
        }
        let cache = self.store.locked().media_cache();
        let hash_hex = media_ref.plaintext_hash_hex.clone();
        let kept = tokio::task::spawn_blocking(move || cache.load(&hash_hex))
            .await
            .map_err(|e| RuntimeError::Blossom(format!("media cache task failed: {e}")))?;
        Ok(kept?)
    }

    pub async fn download_media(
        &self,
        media_ref: &MediaReference,
        media_key: &[u8],
    ) -> Result<Vec<u8>, RuntimeError> {
        if let Some(bytes) = self.kept_media(media_ref).await? {
            return Ok(bytes);
        }
        let cache = self.store.locked().media_cache();
        let blob = self
            .blossom
            .fetch(&media_ref.url)
            .await
            .map_err(|e| RuntimeError::Blossom(e.to_string()))?;
        let key_owned = media_key.to_vec();
        let mref_owned = media_ref.clone();
        tokio::task::spawn_blocking(move || {
            let plain = decrypt_media_ref(&key_owned, &blob, &mref_owned)
                .map_err(|e| RuntimeError::Blossom(e.to_string()))?;
            drop(blob);
            let _ = cache.save(&mref_owned.plaintext_hash_hex, &plain);
            Ok(plain)
        })
        .await
        .map_err(|e| RuntimeError::Blossom(format!("media decrypt task failed: {e}")))?
    }

    /// Saves a sealed file to `dest` as it downloads: each piece is opened
    /// and written to a hidden file beside `dest`, which takes its name only
    /// once the whole blob has been authenticated, so what is held stays
    /// the same whatever the file's size and a failed save leaves nothing.
    /// A copy this device keeps is used when it is small; the cache seals
    /// each file whole, so a large one is downloaded again instead.
    pub async fn save_media(
        &self,
        media_ref: &MediaReference,
        media_key: &[u8],
        dest: &Path,
    ) -> Result<(), SaveMediaError> {
        let mut part = PartFile::beside(dest).map_err(SaveMediaError::Write)?;
        let cache = self.store.locked().media_cache();
        let kept_small = !media_ref.plaintext_hash_hex.is_empty()
            && cache
                .kept_len(&media_ref.plaintext_hash_hex)
                .is_some_and(|len| len <= SAVE_FROM_CACHE_MOST);
        let kept = if kept_small {
            self.kept_media(media_ref).await.ok().flatten()
        } else {
            None
        };
        if let Some(bytes) = kept {
            part.write(&bytes).await.map_err(SaveMediaError::Write)?;
        } else {
            let mut opener = MediaOpener::new(media_key, media_ref)
                .map_err(|e| SaveMediaError::Download(e.to_string()))?;
            let mut res = self
                .blossom
                .open(&media_ref.url, SAVE_WITHIN)
                .await
                .map_err(|e| SaveMediaError::Download(e.to_string()))?;
            let mut plain = Vec::new();
            loop {
                let piece = tokio::time::timeout(SAVE_STALL, res.chunk())
                    .await
                    .map_err(|_| {
                        SaveMediaError::Download("the media server stopped sending".into())
                    })?
                    .map_err(|e| SaveMediaError::Download(e.to_string()))?;
                let Some(piece) = piece else {
                    break;
                };
                opener
                    .update(&piece, &mut plain)
                    .map_err(|e| SaveMediaError::Download(e.to_string()))?;
                part.write(&plain).await.map_err(SaveMediaError::Write)?;
            }
            opener
                .finish()
                .map_err(|e| SaveMediaError::Download(e.to_string()))?;
        }
        part.keep().await.map_err(SaveMediaError::Write)
    }

    /// A picture or video that an event a message refers to shows, from the
    /// web in the open: see [`crate::linked_media`]. Nothing of it is kept
    /// on disk.
    pub async fn download_linked_media(
        &self,
        media: &MediaReference,
    ) -> Result<Vec<u8>, RuntimeError> {
        if !matches!(self.transport_override, TransportOverride::RealRelays) {
            return Err(RuntimeError::Invalid("there is no network here".into()));
        }
        let most = if media.is_video() {
            crate::linked_media::VIDEO_MOST
        } else {
            crate::linked_media::PICTURE_MOST
        };
        self.linked_media
            .fetch(&media.url, most)
            .await
            .map_err(RuntimeError::Invalid)
    }

    pub async fn send_envelope(
        &self,
        gid: &str,
        kind: i32,
        content: &str,
        tags: Vec<Vec<String>>,
    ) -> Result<MessageRecord, RuntimeError> {
        self.send_envelope_after(gid, kind, content, tags, None)
            .await
    }

    /// Sends a message that has to count as later than one that stands, for
    /// the kinds where the later of two by their own clocks wins: it is
    /// stamped with this device's time, or with the second after `after`
    /// when the message it replaces came from a clock ahead of this one.
    pub async fn send_envelope_after(
        &self,
        gid: &str,
        kind: i32,
        content: &str,
        tags: Vec<Vec<String>>,
        after: Option<i64>,
    ) -> Result<MessageRecord, RuntimeError> {
        // The envelope's id depends on nothing the group's state decides, so
        // the message can be announced before anything is asked of the
        // coordinator: both the catch-up below and the post take a round trip.
        let own_pk = self.signer.pubkey_hex().trim().to_ascii_lowercase();
        let env = Envelope::build(
            &own_pk,
            u16::try_from(kind).unwrap_or(crate::chat::kinds::KIND_TEXT as u16),
            tags.clone(),
            content,
            after.map_or_else(now_unix_secs, |after| {
                now_unix_secs().max(after.saturating_add(1))
            }),
        );
        let event_id = env.id.clone();
        self.announce_pending(gid, &env, &own_pk, kind, content, &tags, None);
        let lock = self.group_lock(gid).await;
        let _guard = lock.lock().await;
        let _ = self.catch_up_group_locked(gid).await;
        let sent = self
            .send_envelope_locked(gid, kind, content, tags, Some(env))
            .await;
        if sent.is_err() {
            let _ = self.events_tx.send(RuntimeEvent::MessageFailed {
                gid: gid.to_string(),
                event_id,
            });
        }
        sent
    }

    /// Tells whoever shows the timeline that a message is on its way.
    #[allow(clippy::too_many_arguments)]
    fn announce_pending(
        &self,
        gid: &str,
        env: &Envelope,
        own_pk: &str,
        kind: i32,
        content: &str,
        tags: &[Vec<String>],
        media_key: Option<Vec<u8>>,
    ) {
        let _ = self.events_tx.send(RuntimeEvent::MessagePending {
            gid: gid.to_string(),
            message: MessageRecord {
                gid: gid.to_string(),
                cursor: i64::MAX,
                event_id: env.id.clone(),
                sender: own_pk.to_string(),
                kind,
                created_at: env.created_at,
                at_ms: now_unix_millis(),
                direction: "outbound".into(),
                content: content.to_string(),
                tags: tags.to_vec(),
                media_key,
            },
        });
    }

    pub(super) async fn send_envelope_locked(
        &self,
        gid: &str,
        kind: i32,
        content: &str,
        tags: Vec<Vec<String>>,
        prepared: Option<Envelope>,
    ) -> Result<MessageRecord, RuntimeError> {
        let record = self
            .store_group(gid)?
            .ok_or_else(|| RuntimeError::Invalid(format!("Group {gid} not found")))?;
        if record.status != "active" {
            return Err(RuntimeError::Invalid(format!(
                "Group {gid} is {}",
                record.status
            )));
        }
        // A message sealed under an epoch only this account has reached
        // could be read by nobody if that epoch never comes to be.
        if self.has_unsettled_commit(gid)? {
            return Err(RuntimeError::Invalid(
                commits::UNSETTLED_CHANGE_ERROR.into(),
            ));
        }
        let mut group = CordnGroup::restore_snapshot(&record.state_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let own_pk = self.signer.pubkey_hex().trim().to_ascii_lowercase();
        let announced = prepared.is_some();
        let env = prepared.unwrap_or_else(|| {
            Envelope::build(
                &own_pk,
                u16::try_from(kind).unwrap_or(crate::chat::kinds::KIND_TEXT as u16),
                tags.clone(),
                content,
                now_unix_secs(),
            )
        });
        let env_bytes = env.encode();
        let mls_msg = group
            .encrypt_application(&env_bytes, own_pk.as_bytes())
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let key = group
            .exporter_group_payload()
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let sealed =
            SealedPayload::seal(&key, &mls_msg).map_err(|e| RuntimeError::Mls(e.to_string()))?;
        // Refused here, the message has used nothing: the state that made
        // it is dropped and the stored one still holds its place in the
        // ratchet. Posted, the coordinator would refuse it after that
        // place was spent.
        if !payload_fits(&sealed) {
            return Err(RuntimeError::Invalid(TOO_LONG_MESSAGE.into()));
        }
        let media_key = carries_encrypted_media(&tags)
            .then(|| group.exporter_encrypted_media().ok())
            .flatten()
            .map(|k| k.to_vec());

        // Persist updated ratchet BEFORE posting so generation can never be reused.
        let snap = group
            .snapshot()
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        {
            let store = self.store.locked();
            store.save_group(&GroupRecord {
                state_bytes: snap.into(),
                epoch: group.epoch(),
                member_count: group.members().len(),
                other_member: group.other_member(&own_pk),
                metadata: group.metadata(),
                ..record.clone()
            })?;
            store.record_outbound_echo(&OutboundEchoRecord {
                sealed_b64: sealed.clone(),
                gid: gid.to_string(),
                event_id: env.id.clone(),
                kind,
                created_at: env.created_at,
                content: content.to_string(),
                tags: tags.clone(),
                media_key: media_key.clone(),
            })?;
        }

        if !announced {
            self.announce_pending(gid, &env, &own_pk, kind, content, &tags, media_key.clone());
        }
        let failed = |runtime: &Self| {
            let _ = runtime.events_tx.send(RuntimeEvent::MessageFailed {
                gid: gid.to_string(),
                event_id: env.id.clone(),
            });
        };
        let api = match self.session(&record.coordinator_pubkey).await {
            Ok(api) => api,
            Err(e) => {
                failed(self);
                return Err(e);
            }
        };
        let posted = match api.msg_post(gid, &sealed).await {
            Ok(p) => {
                self.record_coordinator_result(&record.coordinator_pubkey, Ok(()));
                p
            }
            Err(e) => {
                let msg = e.to_string();
                self.record_coordinator_result(&record.coordinator_pubkey, Err(&msg));
                failed(self);
                return Err(RuntimeError::Coordinator(msg));
            }
        };
        let msg_row = MessageRecord {
            gid: gid.to_string(),
            cursor: posted.cursor,
            event_id: env.id,
            sender: own_pk,
            kind,
            created_at: env.created_at,
            at_ms: posted.at,
            direction: "outbound".into(),
            content: content.to_string(),
            tags,
            media_key,
        };
        {
            let store = self.store.locked();
            store.insert_messages(std::slice::from_ref(&msg_row))?;
            if let Some(mut g) = store.load_group(gid)? {
                g.last_cursor = g.last_cursor.max(posted.cursor);
                // The fetch cursor stays where reading got to: others may
                // have posted between that and this post, and this post
                // comes back through the stream as its own echo.
                store.save_group(&g)?;
            }
        }
        let _ = self.events_tx.send(RuntimeEvent::MessagesAdded {
            gid: gid.to_string(),
            messages: vec![msg_row.clone()],
        });
        Ok(msg_row)
    }

    // ---- Sync & Ingestion
}
