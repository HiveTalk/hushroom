//! Custom emoji and GIFs: the packs the account and its groups carry, and the
//! pictures fetched for their shortcodes.

use super::*;

impl Staircase {
    pub(super) fn register_custom_emoji_shortcode(&mut self, shortcode: &str, url: &str) {
        let sc = sanitize_shortcode(shortcode);
        if sc.is_empty() || BuiltInPack::is_builtin(&sc) {
            return;
        }
        let pack_idx = self
            .emoji_packs
            .iter()
            .position(|p| p.coordinate == "user:custom")
            .unwrap_or_else(|| {
                self.emoji_packs.push(EmojiPack {
                    coordinate: "user:custom".to_owned(),
                    title: "Custom Emojis".to_owned(),
                    emoji: Vec::new(),
                });
                self.emoji_packs.len() - 1
            });
        let pack = &mut self.emoji_packs[pack_idx];
        if let Some(existing) = pack.emoji.iter_mut().find(|e| e.name == sc) {
            if existing.url.is_empty() && !url.is_empty() {
                existing.url = url.to_owned();
            }
        } else {
            pack.emoji.push(PackEmoji {
                name: sc,
                url: url.to_owned(),
            });
        }
    }

    pub(super) fn queue_emoji_url_fetch(&mut self, shortcode: &str, url: &str) {
        let sc = sanitize_shortcode(shortcode);
        if sc.is_empty()
            || (!url.starts_with("http://") && !url.starts_with("https://"))
            || self.custom_emoji_pictures.contains_key(&sc)
            || !self.emoji_inflight.insert(sc.clone())
        {
            return;
        }
        let rt = self.runtime.clone();
        let done_tx = self.done_tx.clone();
        let url_owned = url.to_owned();
        self.tasks.spawn(async move {
            let (mime, bytes, picture) = match rt.blossom_client().fetch(&url_owned).await {
                Ok(b) if b.len() <= PREVIEW_MAX_BYTES => {
                    let low = url_owned.to_ascii_lowercase();
                    let mime = if low.contains(".gif") {
                        "image/gif".to_owned()
                    } else if low.contains(".webp") {
                        "image/webp".to_owned()
                    } else if low.contains(".jpg") || low.contains(".jpeg") {
                        "image/jpeg".to_owned()
                    } else {
                        "image/png".to_owned()
                    };
                    let b_clone = b.clone();
                    let pic = tokio::task::spawn_blocking(move || decode_preview(&b_clone))
                        .await
                        .ok()
                        .flatten()
                        .map(Arc::new);
                    (mime, b, pic)
                }
                _ => (String::new(), Vec::new(), None),
            };
            let _ = done_tx.send(Done::EmojiLoaded {
                shortcode: sc,
                mime,
                bytes,
                picture,
            });
        });
    }

    pub(super) fn merge_expressions(&mut self, packs: Vec<EmojiPack>, gifs: Vec<UserGif>) {
        let mut to_fetch: Vec<(String, String)> = Vec::new();
        for pack in packs {
            for em in &pack.emoji {
                if !em.url.is_empty() {
                    to_fetch.push((em.name.clone(), em.url.clone()));
                }
            }
            if let Some(existing) = self
                .emoji_packs
                .iter_mut()
                .find(|p| p.coordinate == pack.coordinate)
            {
                for em in pack.emoji {
                    if !existing.emoji.iter().any(|e| e.name == em.name) {
                        existing.emoji.push(em);
                    }
                }
            } else {
                self.emoji_packs.push(pack);
            }
        }
        for gif in gifs {
            if !gif.url.is_empty() {
                to_fetch.push((gif.shortcode.clone(), gif.url.clone()));
            }
            if !self
                .user_gifs
                .iter()
                .any(|g| g.url == gif.url || g.shortcode == gif.shortcode)
            {
                self.user_gifs.push(gif);
            }
        }
        for (sc, url) in to_fetch {
            self.queue_emoji_url_fetch(&sc, &url);
        }
    }

    pub(super) fn harvest_stored_expressions(&mut self) {
        let groups = self.runtime.store_snapshot_groups().unwrap_or_default();
        let default_blossom = self.default_blossom_base();
        let mut encrypted_to_fetch: Vec<(String, MediaReference, Vec<u8>)> = Vec::new();
        let mut url_to_fetch: Vec<(String, String)> = Vec::new();

        for g in groups {
            let group_mk = CordnGroup::restore_snapshot(&g.state_bytes)
                .ok()
                .and_then(|cg| cg.exporter_encrypted_media().ok())
                .map(|k| k.to_vec());
            let msgs = self.runtime.store_messages(&g.gid).unwrap_or_default();
            for m in msgs {
                let mk = m.media_key.clone().or_else(|| group_mk.clone());
                for (sc_name, em) in EmojiMedia::find(&m.tags) {
                    let sc = sanitize_shortcode(&sc_name);
                    self.register_custom_emoji_shortcode(&sc, "");
                    let is_gif = em.media.mime.eq_ignore_ascii_case("image/gif")
                        || em.media.filename.to_ascii_lowercase().ends_with(".gif");
                    if is_gif && !self.user_gifs.iter().any(|ug| ug.shortcode == sc) {
                        self.user_gifs.push(UserGif {
                            shortcode: sc.clone(),
                            title: sc.clone(),
                            url: em.media.url.clone(),
                        });
                    }
                    if !self.custom_emoji_pictures.contains_key(&sc)
                        && let Some(ref key) = mk
                    {
                        let mut full_ref = em.media.clone();
                        if !full_ref.url.starts_with("http://")
                            && !full_ref.url.starts_with("https://")
                            && let Some(base) = default_blossom.as_deref()
                        {
                            full_ref.url = format!("{base}/{}", full_ref.plaintext_hash_hex);
                        }
                        encrypted_to_fetch.push((sc, full_ref, key.clone()));
                    }
                }
                for pe in Nip30::emoji_in(&m.tags) {
                    self.register_custom_emoji_shortcode(&pe.name, &pe.url);
                    if pe.url.to_ascii_lowercase().contains(".gif")
                        && !self
                            .user_gifs
                            .iter()
                            .any(|ug| ug.shortcode == pe.name || ug.url == pe.url)
                    {
                        self.user_gifs.push(UserGif {
                            shortcode: pe.name.clone(),
                            title: pe.name.clone(),
                            url: pe.url.clone(),
                        });
                    }
                    url_to_fetch.push((pe.name, pe.url));
                }
                for im in m.tags.iter().filter_map(|t| Imeta::parse(t)) {
                    let is_gif = im.mime.eq_ignore_ascii_case("image/gif")
                        || im.filename.to_ascii_lowercase().ends_with(".gif");
                    if is_gif
                        && let Some(ref key) = mk
                    {
                        let sc = sanitize_shortcode(if !im.filename.is_empty() {
                            &im.filename
                        } else {
                            &im.plaintext_hash_hex
                        });
                        if !self.user_gifs.iter().any(|ug| ug.shortcode == sc) {
                            let mut full_ref = im.clone();
                            if !full_ref.url.starts_with("http://")
                                && !full_ref.url.starts_with("https://")
                                && let Some(base) = default_blossom.as_deref()
                            {
                                full_ref.url = format!("{base}/{}", full_ref.plaintext_hash_hex);
                            }
                            self.user_gifs.push(UserGif {
                                shortcode: sc.clone(),
                                title: if !im.filename.is_empty() {
                                    im.filename.clone()
                                } else {
                                    sc.clone()
                                },
                                url: full_ref.url.clone(),
                            });
                            encrypted_to_fetch.push((sc, full_ref, key.clone()));
                        }
                    }
                }
            }
        }

        for (sc, url) in url_to_fetch {
            self.queue_emoji_url_fetch(&sc, &url);
        }
        for (sc, mref, mk) in encrypted_to_fetch {
            if self.custom_emoji_pictures.contains_key(&sc) || !self.emoji_inflight.insert(sc.clone())
            {
                continue;
            }
            let rt = self.runtime.clone();
            let done_tx = self.done_tx.clone();
            self.tasks.spawn(async move {
                let mime = if mref.mime.is_empty() {
                    "image/gif".to_owned()
                } else {
                    mref.mime.clone()
                };
                let (bytes, picture) = match rt.download_media(&mref, &mk).await {
                    Ok(b) if b.len() <= PREVIEW_MAX_BYTES => {
                        let b_clone = b.clone();
                        let pic = tokio::task::spawn_blocking(move || decode_preview(&b_clone))
                            .await
                            .ok()
                            .flatten()
                            .map(Arc::new);
                        (b, pic)
                    }
                    _ => (Vec::new(), None),
                };
                let _ = done_tx.send(Done::EmojiLoaded {
                    shortcode: sc,
                    mime,
                    bytes,
                    picture,
                });
            });
        }
    }
}
