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

/// A file's name as its sender gave it, made fit to show and to offer in a
/// save box: the last part of a path, with nothing a file name cannot hold
/// on some system and nothing that changes how it reads.
///
/// The name comes from another person. A save box given `..\..\x.bat` or a
/// whole path as the name to start from would write there if the reader only
/// pressed Save, and a name with a character that turns the text round can
/// show `exe` as `png`. The name inside a sealed file's key is not this one:
/// [`MediaReference::filename`] stays as it was sent.
pub fn shown_file_name(name: &str) -> String {
    /// Most file systems hold 255 bytes in a name; this leaves room.
    const LONGEST: usize = 200;
    /// An ending longer than this is not kept when a name is cut.
    const LONGEST_ENDING: usize = 16;

    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let mut clean = String::with_capacity(last.len());
    for c in last.chars() {
        if c.is_control() || turns_or_hides(c) {
            continue;
        }
        clean.push(match c {
            '<' | '>' | ':' | '"' | '|' | '?' | '*' => '_',
            c => c,
        });
    }
    // Windows drops dots and spaces from a name's end, so they go here too:
    // what is shown is what would be written.
    let clean = clean.trim().trim_end_matches(['.', ' ']);
    if clean.chars().all(|c| c == '.') {
        return "attachment".to_owned();
    }
    if clean.len() <= LONGEST {
        return clean.to_owned();
    }
    let ending = clean
        .rfind('.')
        .map(|dot| &clean[dot..])
        .filter(|ending| ending.len() <= LONGEST_ENDING)
        .unwrap_or_default();
    let mut end = LONGEST - ending.len();
    while !clean.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{ending}", &clean[..end])
}

/// Characters that are not seen and change how a name reads: the ones that
/// turn the direction of text, and the ones with no width.
fn turns_or_hides(c: char) -> bool {
    matches!(
        c,
        '\u{00ad}'
            | '\u{061c}'
            | '\u{180e}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{2069}'
            | '\u{feff}'
    )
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
            let joined = wf.iter().map(|v| fixed3(*v)).collect::<Vec<_>>().join(",");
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ordinary_name_is_shown_as_it_was_sent() {
        for name in [
            "holiday.jpg",
            "notes (2).tar.gz",
            "Año nuevo — 東京.png",
            ".env",
        ] {
            assert_eq!(shown_file_name(name), name);
        }
    }

    #[test]
    fn a_path_is_cut_to_the_file_it_names() {
        assert_eq!(
            shown_file_name("../../.ssh/authorized_keys"),
            "authorized_keys"
        );
        assert_eq!(shown_file_name(r"C:\Users\me\Startup\run.bat"), "run.bat");
        assert_eq!(shown_file_name(r"..\..\run.bat"), "run.bat");
        assert_eq!(shown_file_name("/etc/passwd"), "passwd");
    }

    #[test]
    fn a_name_that_is_no_file_gets_a_plain_one() {
        for name in ["", ".", "..", "a/", r"a\..", " . ", "\u{202e}", "\n"] {
            assert_eq!(shown_file_name(name), "attachment", "{name:?}");
        }
    }

    #[test]
    fn what_turns_or_hides_text_is_taken_out() {
        // Shown turned round, this would read `evilgnp.exe` as `evilexe.png`.
        assert_eq!(shown_file_name("evil\u{202e}gnp.exe"), "evilgnp.exe");
        assert_eq!(shown_file_name("a\u{200b}b\u{feff}.txt\r\n"), "ab.txt");
        assert_eq!(shown_file_name("tab\there\0.txt"), "tabhere.txt");
    }

    #[test]
    fn what_windows_refuses_or_drops_is_not_offered() {
        assert_eq!(shown_file_name("a<b>c:d\"e|f?g*.txt"), "a_b_c_d_e_f_g_.txt");
        assert_eq!(shown_file_name("picture.png. . "), "picture.png");
    }

    #[test]
    fn a_long_name_is_cut_and_keeps_its_ending() {
        let long = format!("{}.jpeg", "é".repeat(400));
        let shown = shown_file_name(&long);
        assert!(shown.len() <= 200, "{}", shown.len());
        assert!(shown.ends_with(".jpeg") && shown.starts_with('é'));

        // An ending too long to be one is cut with the rest.
        let odd = format!("a.{}", "b".repeat(400));
        assert_eq!(shown_file_name(&odd).len(), 200);
    }

    /// Whatever comes in, what goes out is a name a save box can start from.
    #[test]
    fn any_input_gives_one_plain_name() {
        let pieces = [
            "a", ".", "..", "/", "\\", ":", " ", "\u{202e}", "\0", "é", "*", ".exe", "\n",
        ];
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        for _ in 0..20_000 {
            let mut name = String::new();
            for _ in 0..(state % 9) {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                name.push_str(pieces[(state >> 33) as usize % pieces.len()]);
            }
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            let shown = shown_file_name(&name);
            assert!(
                !shown.is_empty() && shown != "." && shown != "..",
                "{name:?}"
            );
            assert!(
                !shown.contains(['/', '\\', ':', '\0', '\n', '\u{202e}']),
                "{name:?} gave {shown:?}"
            );
            assert!(!shown.ends_with(['.', ' ']) && !shown.starts_with(' '));
            assert_eq!(
                shown_file_name(&shown),
                shown,
                "cleaning twice changes nothing"
            );
        }
    }
}
