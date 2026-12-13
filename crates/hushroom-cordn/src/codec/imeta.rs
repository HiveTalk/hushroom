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
    /// Windows drops dots and spaces from a name's end, so they go here
    /// too: what is shown is what would be written.
    const DROPPED_AT_THE_END: [char; 2] = ['.', ' '];

    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let mut clean = String::with_capacity(last.len());
    for c in last.chars() {
        if c.is_control() || turns_or_hides(c) {
            continue;
        }
        // A run of blanks is one space. Left as it came, a long run would
        // push the name's real ending out of sight: `photo.png`, forty
        // spaces, `.exe`.
        if c.is_whitespace() || looks_blank(c) {
            if !clean.is_empty() && !clean.ends_with(' ') {
                clean.push(' ');
            }
            continue;
        }
        clean.push(match c {
            '<' | '>' | ':' | '"' | '|' | '?' | '*' => '_',
            c => c,
        });
    }
    let mut clean = clean.trim_end_matches(DROPPED_AT_THE_END).to_owned();
    if is_a_windows_device(&clean) {
        clean.insert(0, '_');
    }
    if clean.len() > LONGEST {
        let ending = clean
            .rfind('.')
            .map(|dot| &clean[dot..])
            .filter(|ending| ending.len() <= LONGEST_ENDING)
            .unwrap_or_default();
        let mut end = LONGEST - ending.len();
        while !clean.is_char_boundary(end) {
            end -= 1;
        }
        clean = format!("{}{ending}", &clean[..end])
            .trim_end_matches(DROPPED_AT_THE_END)
            .to_owned();
    }
    if clean.is_empty() {
        return "attachment".to_owned();
    }
    clean
}

/// Whether Windows takes `name` for a device and not a file: `NUL`,
/// `con.txt`. It reads the part before the first dot, whatever the case.
fn is_a_windows_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().trim_end();
    let numbered = |prefix: &str| {
        stem.len() == 4
            && stem[..3].eq_ignore_ascii_case(prefix)
            && matches!(stem.as_bytes()[3], b'1'..=b'9')
    };
    ["CON", "PRN", "AUX", "NUL"]
        .iter()
        .any(|device| stem.eq_ignore_ascii_case(device))
        || (stem.is_char_boundary(3) && (numbered("COM") || numbered("LPT")))
}

/// Characters that are drawn as an empty space without being one.
fn looks_blank(c: char) -> bool {
    matches!(
        c,
        '\u{115f}' | '\u{1160}' | '\u{2800}' | '\u{3164}' | '\u{ffa0}'
    )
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

    /// Whether the file plays as a voice note rather than showing as a
    /// file: any sound file, as cordn-web plays every `audio/*` attachment.
    /// Its recordings also carry `duration` and `waveform`, but those are
    /// display hints, and a recording without them still plays.
    pub fn is_voice_note(&self) -> bool {
        self.is_audio()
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

    /// A voice note as cordn-web's recorder sends it.
    fn cordn_web_voice_note(extra: &[&str]) -> Vec<String> {
        let mut tag: Vec<String> = [
            "imeta",
            "url https://blossom.example/abc",
            "m audio/webm;codecs=opus",
            "filename voice-1765573260000.webm",
            "x 00",
            "n 00",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        tag.push(format!("v {MEDIA_VERSION}"));
        tag.extend(extra.iter().map(|s| s.to_string()));
        tag
    }

    #[test]
    fn cordn_web_voice_notes_read_as_voice_notes() {
        let note = Imeta::parse(&cordn_web_voice_note(&[
            "duration 3120",
            "waveform 0.100,0.500,1.000",
        ]))
        .unwrap();
        assert!(note.is_voice_note());
        assert_eq!(note.duration_ms, Some(3120));
        assert_eq!(note.waveform, Some(vec![0.1, 0.5, 1.0]));
        // Without its display hints it still plays.
        assert!(
            Imeta::parse(&cordn_web_voice_note(&[]))
                .unwrap()
                .is_voice_note()
        );
        let mut video = note.clone();
        video.mime = "video/webm".into();
        assert!(!video.is_voice_note());
    }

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
    fn blanks_do_not_hide_how_a_name_ends() {
        let spaced = format!("photo.png{}.exe", " ".repeat(40));
        assert_eq!(shown_file_name(&spaced), "photo.png .exe");
        // Blank without being spaces, and the separators of lines.
        assert_eq!(
            shown_file_name("photo.png\u{2800}\u{3164}\u{2028}\u{a0}\u{3000}.exe"),
            "photo.png .exe"
        );
        assert_eq!(shown_file_name("  two  words .txt"), "two words .txt");
    }

    #[test]
    fn a_name_windows_takes_for_a_device_is_not_offered_as_it_is() {
        for (sent, shown) in [
            ("CON", "_CON"),
            ("nul.txt", "_nul.txt"),
            ("Com1.tar.gz", "_Com1.tar.gz"),
            ("LPT9", "_LPT9"),
            ("aux .log", "_aux .log"),
        ] {
            assert_eq!(shown_file_name(sent), shown);
        }
        for plain in ["console.txt", "COM10", "COM0", "nully", "a.nul", "LPTé"] {
            assert_eq!(shown_file_name(plain), plain);
        }
    }

    #[test]
    fn a_cut_name_does_not_end_in_what_windows_drops() {
        // No ending short enough to keep, and the cut falls after a dot.
        let dotted = format!("{}{}", "a.".repeat(100), "b".repeat(100));
        let shown = shown_file_name(&dotted);
        assert!(shown.len() <= 200 && shown.ends_with('a'), "{shown}");
        // Nothing but dots is left of this one once it is cut.
        let dots = format!("{}{}", ".".repeat(300), "x".repeat(20));
        assert_eq!(shown_file_name(&dots), "attachment");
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
        let long_dotted = "a.".repeat(60);
        let long_plain = "x".repeat(90);
        let pieces = [
            "a",
            ".",
            "..",
            "/",
            "\\",
            ":",
            " ",
            "\u{202e}",
            "\0",
            "é",
            "*",
            ".exe",
            "\n",
            "\u{3164}",
            "CON",
            "nul.",
            long_dotted.as_str(),
            long_plain.as_str(),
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
            assert!(shown.len() <= 200 && !shown.contains("  "), "{shown:?}");
            assert!(!is_a_windows_device(&shown), "{name:?} gave {shown:?}");
            assert_eq!(
                shown_file_name(&shown),
                shown,
                "cleaning twice changes nothing"
            );
        }
    }
}
