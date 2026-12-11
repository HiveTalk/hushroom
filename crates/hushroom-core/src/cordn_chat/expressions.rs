//! Custom emoji and GIFs: the packs the account and its groups carry, and the
//! pictures fetched for their shortcodes.

use super::*;

impl Cordn {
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

    /// Remembers where `shortcode`'s picture comes from, keeping what was
    /// known first; nothing is fetched until it shows.
    pub(super) fn remember_expression(&mut self, shortcode: &str, source: ExpressionSource) {
        let sc = sanitize_shortcode(shortcode);
        if sc.is_empty() || BuiltInPack::is_builtin(&sc) {
            return;
        }
        if let ExpressionSource::Url(url) = &source
            && !url.starts_with("http://")
            && !url.starts_with("https://")
        {
            return;
        }
        self.expression_sources.entry(sc).or_insert(source);
    }

    /// Where `shortcode`'s picture comes from, when known.
    pub(super) fn expression_source(&self, shortcode: &str) -> Option<ExpressionSource> {
        self.expression_sources
            .get(&sanitize_shortcode(shortcode))
            .cloned()
    }

    /// Remembers `url` for `shortcode` and fetches its picture now: it is
    /// showing, or was just added.
    pub(super) fn queue_emoji_url_fetch(&mut self, shortcode: &str, url: &str) {
        let sc = sanitize_shortcode(shortcode);
        if !self.expression_sources.contains_key(&sc) {
            self.remember_expression(&sc, ExpressionSource::Url(url.to_owned()));
        } else if url.starts_with("http://") || url.starts_with("https://") {
            // Added again with an address: that one, tried afresh.
            self.expression_sources
                .insert(sc.clone(), ExpressionSource::Url(url.to_owned()));
            self.expressions_failed.remove(&sc);
        }
        self.want_expressions([sc]);
    }

    /// Fetches the pictures of the shortcodes showing that aren't here yet,
    /// from where each was remembered to come from.
    pub(super) fn want_expressions(&mut self, shortcodes: impl IntoIterator<Item = String>) {
        for shortcode in shortcodes {
            let sc = sanitize_shortcode(&shortcode);
            if sc.is_empty()
                || self.custom_emoji_pictures.contains_key(&sc)
                || self.expressions_failed.contains(&sc)
                || self.emoji_inflight.contains(&sc)
            {
                continue;
            }
            let Some(source) = self.expression_sources.get(&sc).cloned() else {
                continue;
            };
            self.emoji_inflight.insert(sc.clone());
            let rt = self.runtime.clone();
            let done_tx = self.done_tx.clone();
            let sem = self.emoji_semaphore.clone();
            self.tasks.spawn(async move {
                let _permit = sem.acquire_owned().await.ok();
                let picture = match source.fetch(&rt).await {
                    Some((_, bytes)) => {
                        tokio::task::spawn_blocking(move || decode_expression_preview(&bytes))
                            .await
                            .ok()
                            .flatten()
                            .map(Arc::new)
                    }
                    None => None,
                };
                let _ = done_tx.send(Done::EmojiLoaded {
                    shortcode: sc,
                    picture,
                });
            });
        }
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
            self.remember_expression(&sc, ExpressionSource::Url(url));
        }
    }

    pub(super) fn spawn_stored_expressions_harvest(&mut self) {
        let rt = self.runtime.clone();
        let default_blossom = self.default_blossom_base();
        let done_tx = self.done_tx.clone();
        self.tasks.spawn(async move {
            let Ok(harvested) = tokio::task::spawn_blocking(move || {
                collect_stored_expressions(&rt, default_blossom.as_deref())
            })
            .await
            else {
                return;
            };
            let _ = done_tx.send(Done::StoredExpressionsHarvested(harvested));
        });
    }

    pub(super) fn apply_harvested_expressions(&mut self, harvested: HarvestedExpressions) {
        let mut changed = false;
        for sc in harvested.shortcodes {
            self.register_custom_emoji_shortcode(&sc, "");
            changed = true;
        }
        for (name, url) in &harvested.url_to_fetch {
            self.register_custom_emoji_shortcode(name, url);
            changed = true;
        }
        for gif in harvested.gifs {
            if !self
                .user_gifs
                .iter()
                .any(|ug| ug.shortcode == gif.shortcode || (!gif.url.is_empty() && ug.url == gif.url))
            {
                self.user_gifs.push(gif);
                changed = true;
            }
        }
        for (sc, url) in harvested.url_to_fetch {
            self.remember_expression(&sc, ExpressionSource::Url(url));
        }
        for (sc, mref, key) in harvested.encrypted_to_fetch {
            self.remember_expression(&sc, ExpressionSource::Encrypted { mref, key });
        }
        if changed {
            self.dirty_preview_snapshot = true;
            self.schedule_preview_flush();
        }
    }
}

/// Where a custom emoji's or GIF's file comes from.
#[derive(Clone)]
pub(crate) enum ExpressionSource {
    /// A public address.
    Url(String),
    /// A group's encrypted media, with its key.
    Encrypted { mref: MediaReference, key: Vec<u8> },
}

impl ExpressionSource {
    /// Fetches the file: its type and bytes.
    pub(super) async fn fetch(&self, rt: &AccountRuntime) -> Option<(String, Vec<u8>)> {
        let (mime, bytes) = match self {
            Self::Url(url) => (mime_of_address(url), rt.blossom_client().fetch(url).await.ok()?),
            Self::Encrypted { mref, key } => (
                if mref.mime.is_empty() {
                    "image/gif".to_owned()
                } else {
                    mref.mime.clone()
                },
                rt.download_media(mref, key).await.ok()?,
            ),
        };
        (bytes.len() <= PREVIEW_MAX_BYTES).then_some((mime, bytes))
    }
}

/// The file to send for `shortcode`: a built-in's, or fetched again from
/// where it comes from.
pub(super) async fn expression_file(
    rt: &AccountRuntime,
    shortcode: &str,
    source: Option<&ExpressionSource>,
) -> Option<(String, Vec<u8>)> {
    if let Some(bytes) = BuiltInPack::bytes(shortcode) {
        return Some(("image/webp".to_owned(), bytes.to_vec()));
    }
    source?.fetch(rt).await
}

/// A picture's type, from the ending its address names.
fn mime_of_address(url: &str) -> String {
    let low = url.to_ascii_lowercase();
    if low.contains(".gif") {
        "image/gif"
    } else if low.contains(".webp") {
        "image/webp"
    } else if low.contains(".jpg") || low.contains(".jpeg") {
        "image/jpeg"
    } else {
        "image/png"
    }
    .to_owned()
}

pub(crate) struct HarvestedExpressions {
    shortcodes: Vec<String>,
    gifs: Vec<UserGif>,
    encrypted_to_fetch: Vec<(String, MediaReference, Vec<u8>)>,
    url_to_fetch: Vec<(String, String)>,
}

fn collect_stored_expressions(
    runtime: &AccountRuntime,
    default_blossom: Option<&str>,
) -> HarvestedExpressions {
    let groups = runtime.store_snapshot_groups().unwrap_or_default();
    let mut shortcodes = Vec::new();
    let mut gifs: Vec<UserGif> = Vec::new();
    let mut encrypted_to_fetch: Vec<(String, MediaReference, Vec<u8>)> = Vec::new();
    let mut url_to_fetch: Vec<(String, String)> = Vec::new();

    for g in groups {
        // Only the tags carry files and emoji: the messages' text stays sealed.
        let msgs = runtime.store_message_tags(&g.gid).unwrap_or_default();
        if msgs.is_empty() {
            continue;
        }
        let mut group_mk: Option<Vec<u8>> = None;
        let mut group_mk_loaded = false;
        let mut ensure_group_mk = || -> Option<Vec<u8>> {
            if !group_mk_loaded {
                group_mk_loaded = true;
                group_mk = CordnGroup::restore_snapshot(&g.state_bytes)
                    .ok()
                    .and_then(|cg| cg.exporter_encrypted_media().ok())
                    .map(|k| k.to_vec());
            }
            group_mk.clone()
        };
        for m in msgs {
            let mk = m.media_key.clone().or_else(&mut ensure_group_mk);
            for (sc_name, em) in EmojiMedia::find(&m.tags) {
                let sc = sanitize_shortcode(&sc_name);
                shortcodes.push(sc.clone());
                let is_gif = em.media.mime.eq_ignore_ascii_case("image/gif")
                    || em.media.filename.to_ascii_lowercase().ends_with(".gif");
                if is_gif && !gifs.iter().any(|ug| ug.shortcode == sc) {
                    gifs.push(UserGif {
                        shortcode: sc.clone(),
                        title: sc.clone(),
                        url: em.media.url.clone(),
                    });
                }
                if let Some(ref key) = mk {
                    let mut full_ref = em.media.clone();
                    if !full_ref.url.starts_with("http://")
                        && !full_ref.url.starts_with("https://")
                        && let Some(base) = default_blossom
                    {
                        full_ref.url = format!("{base}/{}", full_ref.plaintext_hash_hex);
                    }
                    encrypted_to_fetch.push((sc, full_ref, key.clone()));
                }
            }
            for pe in Nip30::emoji_in(&m.tags) {
                if pe.url.to_ascii_lowercase().contains(".gif")
                    && !gifs
                        .iter()
                        .any(|ug| ug.shortcode == pe.name || ug.url == pe.url)
                {
                    gifs.push(UserGif {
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
                    if !gifs.iter().any(|ug| ug.shortcode == sc) {
                        let mut full_ref = im.clone();
                        if !full_ref.url.starts_with("http://")
                            && !full_ref.url.starts_with("https://")
                            && let Some(base) = default_blossom
                        {
                            full_ref.url = format!("{base}/{}", full_ref.plaintext_hash_hex);
                        }
                        gifs.push(UserGif {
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

    HarvestedExpressions {
        shortcodes,
        gifs,
        encrypted_to_fetch,
        url_to_fetch,
    }
}
