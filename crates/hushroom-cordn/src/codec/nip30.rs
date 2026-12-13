//! NIP-30 custom emoji packs (`kind 30030` sets & `kind 10030` user emoji list),
//! the built-in stickers (`BuiltInPack`), and Nostr GIF/emoji preloading (`kind 1063`, `10030`, `30030`).

use std::collections::HashSet;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::{
    codec::imeta::{MAX_EMOJI_NAME, is_valid_emoji_name},
    nostr::{
        event::Filter,
        relay::{RelayPool, query_relays},
    },
};

pub const KIND_EMOJI_SET: u16 = 30030;
pub const KIND_EMOJI_LIST: u16 = 10030;
pub const KIND_FILE_METADATA: u16 = 1063;
pub const MAX_PACK_EMOJI: usize = 500;

/// One custom emoji entry from a NIP-30 pack or built-in sticker bundle.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PackEmoji {
    pub name: String,
    pub url: String,
}

impl PackEmoji {
    pub fn is_gif(&self) -> bool {
        let low = self.url.to_ascii_lowercase();
        low.ends_with(".gif") || low.contains(".gif?")
    }

    pub fn is_builtin_sticker(&self) -> bool {
        BuiltInPack::holds(&self.url)
    }
}

/// A NIP-30 emoji set (`kind 30030`) or built-in sticker pack.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmojiPack {
    pub coordinate: String,
    pub title: String,
    pub emoji: Vec<PackEmoji>,
}

impl EmojiPack {
    pub fn is_sticker_pack(&self) -> bool {
        self.coordinate == BuiltInPack::COORDINATE
            || self.coordinate == BuiltInPack::COORDINATE_BEFORE
    }
}

/// A user's preloaded or saved GIF entry (from Nostr `kind 1063`, `kind 10030`, `kind 30030`, or chat history).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct UserGif {
    pub shortcode: String,
    pub title: String,
    pub url: String,
}

/// The built-in sticker pack, embedded directly in the binary. The `hush-*`
/// stickers are Hushroom's own, drawn by `scripts/make-stickers`; the rest,
/// drawings and names, are the Staircase app's (`BuiltInPack.kt`).
///
/// A sticker goes out as its `:name:` with the picture sealed beside it, so
/// the scheme below is never sent: it names a sticker in this device's own
/// lists, and is read in an `emoji` tag another client wrote.
pub struct BuiltInPack;

impl BuiltInPack {
    pub const SCHEME: &'static str = "hushroom-builtin:sticker/";
    /// The scheme up to 0.0.7, which is the one the Staircase app writes.
    /// Read wherever [`Self::SCHEME`] is, and never written.
    pub const SCHEME_BEFORE: &'static str = "staircase-builtin:sticker/";
    pub const COORDINATE: &'static str = "builtin:hushroom-stickers";
    /// The pack's coordinate up to 0.0.7.
    pub const COORDINATE_BEFORE: &'static str = "builtin:staircase-stickers";
    pub const TITLE: &'static str = "Built-in stickers";

    /// What follows either scheme in `url`, when it has one.
    fn after_scheme(url: &str) -> Option<&str> {
        url.strip_prefix(Self::SCHEME)
            .or_else(|| url.strip_prefix(Self::SCHEME_BEFORE))
    }

    pub const NAMES: [&'static str; 24] = [
        "hush-hi",
        "hush-shh",
        "hush-love",
        "hush-lol",
        "hush-wow",
        "hush-sleepy",
        "hush-thumbs-up",
        "hush-sealed",
        "hush-party",
        "hush-sad",
        "hush-hmm",
        "hush-zap",
        "cindy-wave",
        "cindy-laugh",
        "cindy-shocked",
        "cindy-sleepy",
        "cindy-thumbs-up",
        "sam-heart",
        "step-welcome",
        "step-dance",
        "wolf-huh",
        "wolf-listen",
        "wolf-peek",
        "high-five",
    ];

    pub fn emoji() -> Vec<PackEmoji> {
        Self::NAMES
            .iter()
            .map(|name| PackEmoji {
                name: (*name).to_owned(),
                url: format!("{}{name}", Self::SCHEME),
            })
            .collect()
    }

    pub fn pack() -> EmojiPack {
        EmojiPack {
            coordinate: Self::COORDINATE.to_owned(),
            title: Self::TITLE.to_owned(),
            emoji: Self::emoji(),
        }
    }

    pub fn holds(url: &str) -> bool {
        Self::after_scheme(url).is_some()
    }

    pub fn is_builtin(name: &str) -> bool {
        Self::NAMES.contains(&name)
    }

    pub fn name_of(url: &str) -> Option<&'static str> {
        let rest = Self::after_scheme(url)?;
        Self::NAMES.iter().copied().find(|&n| n == rest)
    }

    pub fn url_of(name: &str) -> Option<String> {
        Self::NAMES
            .contains(&name)
            .then(|| format!("{}{name}", Self::SCHEME))
    }

    /// Returns the embedded `.webp` bytes for a built-in sticker by shortcode name or by its URL under either scheme.
    pub fn bytes(name_or_url: &str) -> Option<&'static [u8]> {
        let name = Self::after_scheme(name_or_url).unwrap_or(name_or_url);
        match name {
            "hush-hi" => Some(include_bytes!("../../assets/stickers/hush-hi.webp")),
            "hush-shh" => Some(include_bytes!("../../assets/stickers/hush-shh.webp")),
            "hush-love" => Some(include_bytes!("../../assets/stickers/hush-love.webp")),
            "hush-lol" => Some(include_bytes!("../../assets/stickers/hush-lol.webp")),
            "hush-wow" => Some(include_bytes!("../../assets/stickers/hush-wow.webp")),
            "hush-sleepy" => Some(include_bytes!("../../assets/stickers/hush-sleepy.webp")),
            "hush-thumbs-up" => Some(include_bytes!("../../assets/stickers/hush-thumbs-up.webp")),
            "hush-sealed" => Some(include_bytes!("../../assets/stickers/hush-sealed.webp")),
            "hush-party" => Some(include_bytes!("../../assets/stickers/hush-party.webp")),
            "hush-sad" => Some(include_bytes!("../../assets/stickers/hush-sad.webp")),
            "hush-hmm" => Some(include_bytes!("../../assets/stickers/hush-hmm.webp")),
            "hush-zap" => Some(include_bytes!("../../assets/stickers/hush-zap.webp")),
            "cindy-wave" => Some(include_bytes!("../../assets/stickers/cindy-wave.webp")),
            "cindy-laugh" => Some(include_bytes!("../../assets/stickers/cindy-laugh.webp")),
            "cindy-shocked" => Some(include_bytes!("../../assets/stickers/cindy-shocked.webp")),
            "cindy-sleepy" => Some(include_bytes!("../../assets/stickers/cindy-sleepy.webp")),
            "cindy-thumbs-up" => Some(include_bytes!("../../assets/stickers/cindy-thumbs-up.webp")),
            "sam-heart" => Some(include_bytes!("../../assets/stickers/sam-heart.webp")),
            "step-welcome" => Some(include_bytes!("../../assets/stickers/step-welcome.webp")),
            "step-dance" => Some(include_bytes!("../../assets/stickers/step-dance.webp")),
            "wolf-huh" => Some(include_bytes!("../../assets/stickers/wolf-huh.webp")),
            "wolf-listen" => Some(include_bytes!("../../assets/stickers/wolf-listen.webp")),
            "wolf-peek" => Some(include_bytes!("../../assets/stickers/wolf-peek.webp")),
            "high-five" => Some(include_bytes!("../../assets/stickers/high-five.webp")),
            _ => None,
        }
    }
}

pub struct Nip30;

impl Nip30 {
    pub fn is_valid_name(name: &str) -> bool {
        is_valid_emoji_name(name)
    }

    pub fn shortcode(name: &str) -> String {
        format!(":{name}:")
    }

    /// If `text` is a single `:name:` token and nothing else, returns `Some(name)`.
    pub fn name_of(text: &str) -> Option<&str> {
        let trimmed = text.trim();
        let inner = trimmed.strip_prefix(':')?.strip_suffix(':')?;
        Self::is_valid_name(inner).then_some(inner)
    }

    /// If `content` is solely a single built-in sticker shortcode (`:cindy-wave:`, etc.), returns its name.
    pub fn lone_sticker(content: &str) -> Option<&'static str> {
        let name = Self::name_of(content)?;
        BuiltInPack::NAMES.iter().copied().find(|&n| n == name)
    }

    /// Extracts all valid `:shortcode:` names from a message body, respecting word boundaries
    /// (so `a:b:` or `https://example.com:8080/a` is ignored).
    pub fn extract_shortcodes(content: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let bytes = content.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b':' {
                let prev_alnum =
                    i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'/');
                if !prev_alnum {
                    let start = i + 1;
                    let mut end = start;
                    while end < bytes.len()
                        && (end - start) <= MAX_EMOJI_NAME
                        && (bytes[end].is_ascii_alphanumeric()
                            || bytes[end] == b'_'
                            || bytes[end] == b'+'
                            || bytes[end] == b'-')
                    {
                        end += 1;
                    }
                    if end > start && end < bytes.len() && bytes[end] == b':' {
                        let name = &content[start..end];
                        if Self::is_valid_name(name) && seen.insert(name.to_owned()) {
                            out.push(name.to_owned());
                        }
                        i = end + 1;
                        continue;
                    }
                }
            }
            i += 1;
        }
        out
    }

    /// Parses NIP-30 `["emoji", "<shortcode>", "<url>"]` tags from an event or message.
    pub fn emoji_in(tags: &[Vec<String>]) -> Vec<PackEmoji> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for t in tags {
            if t.len() < 3 || t[0] != "emoji" {
                continue;
            }
            let name = t[1].trim();
            let url = t[2].trim();
            if !Self::is_valid_name(name) || (!is_http_url(url) && !BuiltInPack::holds(url)) {
                continue;
            }
            if seen.insert(name.to_owned()) {
                out.push(PackEmoji {
                    name: name.to_owned(),
                    url: url.to_owned(),
                });
                if out.len() >= MAX_PACK_EMOJI {
                    break;
                }
            }
        }
        out
    }

    pub fn build_tag(name: &str, url: &str) -> Vec<String> {
        vec!["emoji".to_owned(), name.to_owned(), url.to_owned()]
    }

    pub fn title_in(tags: &[Vec<String>], identifier: &str) -> String {
        tags.iter()
            .find(|t| t.len() >= 2 && t[0] == "title")
            .map(|t| t[1].trim())
            .filter(|s| !s.is_empty())
            .or_else(|| (!identifier.trim().is_empty()).then_some(identifier.trim()))
            .unwrap_or("Custom Emoji Pack")
            .to_owned()
    }
}

fn is_http_url(url: &str) -> bool {
    (url.starts_with("https://") || url.starts_with("http://"))
        && url.len() > 10
        && !url.contains([' ', '\n', '\r'])
}

/// Sanitizes an arbitrary filename or title into a valid NIP-30 shortcode (`[A-Za-z0-9_+-]{1,32}`).
pub fn sanitize_shortcode(raw: &str) -> String {
    let stem = raw
        .rsplit('/')
        .next()
        .unwrap_or(raw)
        .split('.')
        .next()
        .unwrap_or(raw)
        .trim_matches(':');
    let mut out = String::with_capacity(stem.len().min(MAX_EMOJI_NAME));
    for ch in stem.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' || ch == '+' {
            out.push(ch);
        } else if ch.is_whitespace() && !out.ends_with('_') && !out.is_empty() {
            out.push('_');
        }
        if out.len() >= MAX_EMOJI_NAME {
            break;
        }
    }
    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() {
        "custom_gif".to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// Fetches the user's NIP-30 custom emoji packs (`kind 10030` + `kind 30030`) and GIFs
/// (`kind 1063` NIP-94 GIFs + `.gif` entries in `10030`/`30030` + community `30030` sets) from Nostr relays.
pub async fn fetch_user_expressions(
    pool: &RelayPool,
    pubkey_hex: &str,
    relays: &[String],
) -> (Vec<EmojiPack>, Vec<UserGif>) {
    let mut relay_list: Vec<String> = relays.to_vec();
    for default_relay in [
        "wss://relay.damus.io",
        "wss://nos.lol",
        "wss://relay.primal.net",
    ] {
        if !relay_list.iter().any(|r| r == default_relay) {
            relay_list.push(default_relay.to_owned());
        }
    }

    let own_pk = pubkey_hex.trim().to_ascii_lowercase();
    let mut packs: Vec<EmojiPack> = Vec::new();
    let mut gifs: Vec<UserGif> = Vec::new();
    let mut seen_packs: HashSet<String> = HashSet::new();
    let mut seen_gifs: HashSet<String> = HashSet::new();

    // 1. Query user's own kind 10030 (Emoji List), kind 30030 (Emoji Sets), and kind 1063 (File Metadata / GIFs)
    if own_pk.len() == 64 {
        let own_res = query_relays(
            pool,
            &relay_list,
            Filter {
                authors: Some(vec![own_pk.clone()]),
                kinds: Some(vec![KIND_EMOJI_LIST, KIND_EMOJI_SET, KIND_FILE_METADATA]),
                limit: Some(60),
                ..Default::default()
            },
            Duration::from_secs(5),
            Some(Duration::from_millis(900)),
        )
        .await;

        let mut referenced_coords: Vec<(String, String)> = Vec::new();
        let mut personal_emojis: Vec<PackEmoji> = Vec::new();

        for ev in &own_res.events {
            match ev.kind {
                KIND_EMOJI_LIST => {
                    for pe in Nip30::emoji_in(&ev.tags) {
                        if pe.is_gif() && seen_gifs.insert(pe.url.clone()) {
                            gifs.push(UserGif {
                                shortcode: pe.name.clone(),
                                title: format!(":{}:", pe.name),
                                url: pe.url.clone(),
                            });
                        }
                        if !personal_emojis.iter().any(|e| e.name == pe.name) {
                            personal_emojis.push(pe);
                        }
                    }
                    for t in &ev.tags {
                        if t.len() >= 2
                            && t[0] == "a"
                            && let Some(rest) = t[1].strip_prefix("30030:")
                            && let Some((author, ident)) = rest.split_once(':')
                            && author.len() == 64
                        {
                            referenced_coords.push((author.to_ascii_lowercase(), ident.to_owned()));
                        }
                    }
                }
                KIND_EMOJI_SET => {
                    let ident = ev
                        .tags
                        .iter()
                        .find(|t| t.len() >= 2 && t[0] == "d")
                        .map(|t| t[1].trim())
                        .unwrap_or("custom");
                    let coord = format!("30030:{}:{ident}", ev.pubkey.to_ascii_lowercase());
                    let emoji = Nip30::emoji_in(&ev.tags);
                    for pe in &emoji {
                        if pe.is_gif() && seen_gifs.insert(pe.url.clone()) {
                            gifs.push(UserGif {
                                shortcode: pe.name.clone(),
                                title: format!(":{}:", pe.name),
                                url: pe.url.clone(),
                            });
                        }
                    }
                    if !emoji.is_empty() && seen_packs.insert(coord.clone()) {
                        packs.push(EmojiPack {
                            coordinate: coord,
                            title: Nip30::title_in(&ev.tags, ident),
                            emoji,
                        });
                    }
                }
                KIND_FILE_METADATA => {
                    let url = ev
                        .tags
                        .iter()
                        .find(|t| t.len() >= 2 && t[0] == "url")
                        .map(|t| t[1].trim())
                        .unwrap_or("");
                    let mime = ev
                        .tags
                        .iter()
                        .find(|t| t.len() >= 2 && t[0] == "m")
                        .map(|t| t[1].trim().to_ascii_lowercase())
                        .unwrap_or_default();
                    let is_gif = mime == "image/gif"
                        || url.to_ascii_lowercase().ends_with(".gif")
                        || url.to_ascii_lowercase().ends_with(".webp");
                    if is_http_url(url) && is_gif && seen_gifs.insert(url.to_owned()) {
                        let alt = ev
                            .tags
                            .iter()
                            .find(|t| t.len() >= 2 && (t[0] == "alt" || t[0] == "summary"))
                            .map(|t| t[1].trim())
                            .filter(|s| !s.is_empty())
                            .unwrap_or(&ev.content);
                        let code = sanitize_shortcode(if !alt.trim().is_empty() {
                            alt.trim()
                        } else {
                            url
                        });
                        gifs.push(UserGif {
                            shortcode: code.clone(),
                            title: if !alt.trim().is_empty() {
                                alt.trim().to_owned()
                            } else {
                                format!(":{code}:")
                            },
                            url: url.to_owned(),
                        });
                    }
                }
                _ => {}
            }
        }

        if !personal_emojis.is_empty() {
            let coord = format!("10030:{own_pk}:personal");
            if seen_packs.insert(coord.clone()) {
                packs.insert(
                    0,
                    EmojiPack {
                        coordinate: coord,
                        title: "My Custom Emojis".to_owned(),
                        emoji: personal_emojis,
                    },
                );
            }
        }

        // 2. Fetch referenced kind 30030 packs from user's kind 10030 list
        if !referenced_coords.is_empty() {
            let authors: Vec<String> = referenced_coords
                .iter()
                .map(|(a, _)| a.clone())
                .collect::<HashSet<_>>()
                .into_iter()
                .collect();
            let d_tags: Vec<String> = referenced_coords
                .iter()
                .map(|(_, d)| d.clone())
                .collect::<HashSet<_>>()
                .into_iter()
                .collect();
            let mut tags_map = std::collections::BTreeMap::new();
            tags_map.insert('d', d_tags);
            let ref_res = query_relays(
                pool,
                &relay_list,
                Filter {
                    authors: Some(authors),
                    kinds: Some(vec![KIND_EMOJI_SET]),
                    tags: tags_map,
                    limit: Some(32),
                    ..Default::default()
                },
                Duration::from_secs(5),
                Some(Duration::from_millis(900)),
            )
            .await;

            for ev in &ref_res.events {
                if ev.kind != KIND_EMOJI_SET {
                    continue;
                }
                let ident = ev
                    .tags
                    .iter()
                    .find(|t| t.len() >= 2 && t[0] == "d")
                    .map(|t| t[1].trim())
                    .unwrap_or("");
                let coord = format!("30030:{}:{ident}", ev.pubkey.to_ascii_lowercase());
                let emoji = Nip30::emoji_in(&ev.tags);
                for pe in &emoji {
                    if pe.is_gif() && seen_gifs.insert(pe.url.clone()) {
                        gifs.push(UserGif {
                            shortcode: pe.name.clone(),
                            title: format!(":{}:", pe.name),
                            url: pe.url.clone(),
                        });
                    }
                }
                if !emoji.is_empty() && seen_packs.insert(coord.clone()) {
                    packs.push(EmojiPack {
                        coordinate: coord,
                        title: Nip30::title_in(&ev.tags, ident),
                        emoji,
                    });
                }
            }
        }
    }

    // 3. Also query discovery relays for featured NIP-30 custom emoji & reaction GIF sets (kind 30030)
    // so users always have custom emojis and reaction GIFs available out-of-the-box.
    if packs.len() < 3 || gifs.len() < 6 {
        let comm_res = query_relays(
            pool,
            &relay_list,
            Filter {
                kinds: Some(vec![KIND_EMOJI_SET]),
                limit: Some(12),
                ..Default::default()
            },
            Duration::from_secs(4),
            Some(Duration::from_millis(750)),
        )
        .await;

        for ev in &comm_res.events {
            if ev.kind != KIND_EMOJI_SET {
                continue;
            }
            let ident = ev
                .tags
                .iter()
                .find(|t| t.len() >= 2 && t[0] == "d")
                .map(|t| t[1].trim())
                .unwrap_or("community");
            let coord = format!("30030:{}:{ident}", ev.pubkey.to_ascii_lowercase());
            let emoji = Nip30::emoji_in(&ev.tags);
            for pe in &emoji {
                if pe.is_gif() && seen_gifs.insert(pe.url.clone()) {
                    gifs.push(UserGif {
                        shortcode: pe.name.clone(),
                        title: format!(":{}:", pe.name),
                        url: pe.url.clone(),
                    });
                }
            }
            if !emoji.is_empty() && packs.len() < 6 && seen_packs.insert(coord.clone()) {
                packs.push(EmojiPack {
                    coordinate: coord,
                    title: Nip30::title_in(&ev.tags, ident),
                    emoji,
                });
            }
        }
    }

    (packs, gifs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_stickers_are_embedded_and_shortcodes_extract_cleanly() {
        for name in BuiltInPack::NAMES {
            let bytes = BuiltInPack::bytes(name).expect("embedded sticker webp");
            assert!(bytes.len() > 1000, "sticker {name} has valid webp bytes");
            assert!(
                bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP",
                "sticker {name} is a WebP"
            );
            assert!(Nip30::is_valid_name(name), "{name} is a valid shortcode");
        }
        let distinct: HashSet<_> = BuiltInPack::NAMES.iter().collect();
        assert_eq!(distinct.len(), BuiltInPack::NAMES.len(), "no name twice");
        assert_eq!(Nip30::lone_sticker(":hush-sealed:"), Some("hush-sealed"));
        assert_eq!(Nip30::lone_sticker(":cindy-wave:"), Some("cindy-wave"));
        assert_eq!(Nip30::lone_sticker(":cindy-wave: hi"), None);
        assert_eq!(
            Nip30::extract_shortcodes(
                "hey :pepeJAM: check https://example.com:8080 and :cindy-wave:!"
            ),
            vec!["pepeJAM".to_owned(), "cindy-wave".to_owned()]
        );
    }

    #[test]
    fn a_built_in_sticker_is_known_under_its_scheme_and_the_earlier_one() {
        let now = BuiltInPack::url_of("wolf-peek").unwrap();
        assert_eq!(now, "hushroom-builtin:sticker/wolf-peek");
        let before = "staircase-builtin:sticker/wolf-peek";
        for url in [now.as_str(), before] {
            assert!(BuiltInPack::holds(url), "{url}");
            assert_eq!(BuiltInPack::name_of(url), Some("wolf-peek"), "{url}");
            assert_eq!(BuiltInPack::bytes(url), BuiltInPack::bytes("wolf-peek"));
        }
        // The pack offers its stickers under the present scheme only.
        assert!(
            BuiltInPack::emoji()
                .iter()
                .all(|sticker| sticker.url.starts_with(BuiltInPack::SCHEME))
        );
        // A tag another client wrote with the earlier scheme is still an emoji.
        let tags = vec![vec![
            "emoji".to_owned(),
            "wolf-peek".to_owned(),
            before.to_owned(),
        ]];
        assert_eq!(Nip30::emoji_in(&tags).len(), 1);
        // A pack saved under the earlier coordinate is still the sticker pack.
        let mut saved = BuiltInPack::pack();
        assert!(saved.is_sticker_pack());
        saved.coordinate = BuiltInPack::COORDINATE_BEFORE.to_owned();
        assert!(saved.is_sticker_pack());
        // And nothing else passes for one.
        assert!(!BuiltInPack::holds("other-builtin:sticker/wolf-peek"));
        assert_eq!(
            BuiltInPack::name_of("staircase-builtin:sticker/nobody"),
            None
        );
    }
}
