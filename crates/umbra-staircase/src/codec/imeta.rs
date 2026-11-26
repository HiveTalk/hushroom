//! NIP-92 `imeta` and `emoji-media` tag codecs matching `cordn-web` / `Imeta.kt` / `EmojiMedia.kt`.

use crate::codec::media::MEDIA_VERSION;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

pub const EMOJI_MEDIA_TAG: &str = "emoji-media";
pub const MAX_EMOJI_NAME: usize = 32;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MediaReference {
    pub url: String,
    pub mime: String,
    pub filename: String,
    pub plaintext_hash_hex: String,
    pub nonce_hex: String,
    pub version: String,
    pub dim: Option<String>,
    pub blurhash: Option<String>,
    pub thumbhash: Option<String>,
    pub alt: Option<String>,
    pub duration_ms: Option<u64>,
    pub waveform: Option<Vec<f64>>,
}

impl MediaReference {
    pub fn is_supported_version(&self) -> bool {
        self.version == MEDIA_VERSION
    }

    pub fn is_image(&self) -> bool {
        self.mime.starts_with("image/")
    }

    pub fn is_video(&self) -> bool {
        self.mime.starts_with("video/")
    }

    pub fn is_audio(&self) -> bool {
        self.mime.starts_with("audio/")
    }

    pub fn is_voice_note(&self) -> bool {
        self.is_audio() && self.duration_ms.is_some()
    }

    pub fn dimensions(&self) -> Option<(u32, u32)> {
        let (w, h) = self.dim.as_deref()?.split_once('x')?;
        Some((w.parse().ok()?, h.parse().ok()?))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EmojiReference {
    pub name: String,
    pub media: MediaReference,
}

pub fn is_valid_emoji_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_EMOJI_NAME
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'+' || b == b'-')
}

pub fn custom_emoji_name(reaction: &str) -> Option<&str> {
    let trimmed = reaction.trim();
    let inner = trimmed.strip_prefix(':')?.strip_suffix(':')?;
    is_valid_emoji_name(inner).then_some(inner)
}

pub fn carries_encrypted_media(tags: &[Vec<String>]) -> bool {
    Imeta::find(tags).is_some() || EmojiMedia::present(tags)
}

pub struct Imeta;

impl Imeta {
    pub fn fields(tag: &[String]) -> HashMap<String, String> {
        let mut fields = HashMap::new();
        for entry in tag.iter().skip(1) {
            if let Some((k, v)) = entry.split_once(' ')
                && !k.is_empty()
            {
                fields.insert(k.to_string(), v.to_string());
            }
        }
        fields
    }

    pub fn build(r: &MediaReference) -> Vec<String> {
        let mut tag = vec![
            "imeta".to_string(),
            format!("url {}", r.url),
            format!("m {}", r.mime),
            format!("filename {}", r.filename),
            format!("x {}", r.plaintext_hash_hex),
            format!("n {}", r.nonce_hex),
            format!("v {}", r.version),
        ];
        if let Some(dim) = r.dim.as_deref().filter(|s| !s.is_empty()) {
            tag.push(format!("dim {dim}"));
        }
        if let Some(bh) = r.blurhash.as_deref().filter(|s| !s.is_empty()) {
            tag.push(format!("blurhash {bh}"));
        }
        if let Some(th) = r.thumbhash.as_deref().filter(|s| !s.is_empty()) {
            tag.push(format!("thumbhash {th}"));
        }
        if let Some(alt) = r.alt.as_deref().filter(|s| !s.is_empty()) {
            tag.push(format!("alt {alt}"));
        }
        if let Some(dur) = r.duration_ms {
            tag.push(format!("duration {dur}"));
        }
        if let Some(wf) = r.waveform.as_ref().filter(|w| !w.is_empty()) {
            let joined = wf
                .iter()
                .map(|v| fixed3(*v))
                .collect::<Vec<_>>()
                .join(",");
            tag.push(format!("waveform {joined}"));
        }
        tag
    }

    pub fn parse(tag: &[String]) -> Option<MediaReference> {
        if tag.first().map(String::as_str) != Some("imeta") {
            return None;
        }
        let mut f = Self::fields(tag);
        let url = f.remove("url").filter(|s| !s.is_empty())?;
        let mime = f.remove("m").filter(|s| !s.is_empty())?;
        let filename = f.remove("filename").filter(|s| !s.is_empty())?;
        let x = f.remove("x").filter(|s| !s.is_empty())?;
        let n = f.remove("n").filter(|s| !s.is_empty())?;
        let v = f.remove("v").filter(|s| !s.is_empty())?;
        Some(MediaReference {
            url,
            mime,
            filename,
            plaintext_hash_hex: x,
            nonce_hex: n,
            version: v,
            dim: f.remove("dim"),
            blurhash: f.remove("blurhash"),
            thumbhash: f.remove("thumbhash"),
            alt: f.remove("alt"),
            duration_ms: f.get("duration").and_then(|s| parse_duration(s)),
            waveform: f.get("waveform").and_then(|s| parse_waveform(s)),
        })
    }

    pub fn find(tags: &[Vec<String>]) -> Option<MediaReference> {
        tags.iter().find_map(|t| Self::parse(t))
    }
}

pub struct EmojiMedia;

impl EmojiMedia {
    pub fn build(name: &str, r: &MediaReference) -> Vec<String> {
        vec![
            EMOJI_MEDIA_TAG.to_string(),
            format!("name {name}"),
            format!("url {}", r.url),
            format!("m {}", r.mime),
            format!("filename {}", r.filename),
            format!("x {}", r.plaintext_hash_hex),
            format!("n {}", r.nonce_hex),
            format!("v {}", r.version),
        ]
    }

    pub fn parse(tag: &[String]) -> Option<EmojiReference> {
        if tag.first().map(String::as_str) != Some(EMOJI_MEDIA_TAG) {
            return None;
        }
        let mut f = Imeta::fields(tag);
        let name = f.remove("name").filter(|s| is_valid_emoji_name(s))?;
        let url = f.remove("url").filter(|s| !s.is_empty())?;
        let mime = f.remove("m").filter(|s| !s.is_empty())?;
        let filename = f.remove("filename").filter(|s| !s.is_empty())?;
        let x = f.remove("x").filter(|s| !s.is_empty())?;
        let n = f.remove("n").filter(|s| !s.is_empty())?;
        let v = f.remove("v").filter(|s| !s.is_empty())?;
        Some(EmojiReference {
            name,
            media: MediaReference {
                url,
                mime,
                filename,
                plaintext_hash_hex: x,
                nonce_hex: n,
                version: v,
                dim: None,
                blurhash: None,
                thumbhash: None,
                alt: None,
                duration_ms: None,
                waveform: None,
            },
        })
    }

    pub fn find(tags: &[Vec<String>]) -> BTreeMap<String, EmojiReference> {
        let mut out = BTreeMap::new();
        for t in tags {
            if let Some(er) = Self::parse(t) {
                out.entry(er.name.clone()).or_insert(er);
            }
        }
        out
    }

    pub fn present(tags: &[Vec<String>]) -> bool {
        tags.iter()
            .any(|t| t.first().map(String::as_str) == Some(EMOJI_MEDIA_TAG))
    }
}

fn parse_duration(raw: &str) -> Option<u64> {
    let val: f64 = raw.parse().ok()?;
    (val.is_finite() && val > 0.0).then_some(val.round() as u64)
}

fn parse_waveform(raw: &str) -> Option<Vec<f64>> {
    let vals: Vec<f64> = raw
        .split(',')
        .filter_map(|p| p.trim().parse::<f64>().ok())
        .filter(|&v| v.is_finite() && (0.0..=1.0).contains(&v))
        .collect();
    (!vals.is_empty()).then_some(vals)
}

fn fixed3(v: f64) -> String {
    let scaled = (v * 1000.0).round() as u64;
    format!("{}.{:03}", scaled / 1000, scaled % 1000)
}
