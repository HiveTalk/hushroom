//! Cards for the Nostr events a message refers to: a note, an article, or an
//! event of any other kind, once it has been found.
//!
//! A card says what kind of event it is and who wrote it, then a title if
//! the event has one and a few lines of what it says. What an event of a kind
//! not known to hold prose says is never shown as it is: its content may be
//! data or ciphertext, so the card falls back on what the event's tags say
//! about it in words.

use std::collections::HashMap;

use hushroom_cordn::{
    nostr::references::{LinkedMedia, Reference, Referenced},
    store::ProfileRecord,
};

use super::{display_author, snippets};
use crate::chat::Embed;

/// The most cards one message shows for what it refers to.
pub(super) const CARDS_A_MESSAGE: usize = 4;
/// The most pictures and videos one card shows.
const MEDIA_A_CARD: usize = 4;
const CARD_CHARS: usize = 420;
const CARD_LINES: usize = 8;
const TITLE_CHARS: usize = 140;

/// The Nostr events `text` refers to that are looked up for their cards.
/// With embedded notes off there are none: each reference stays a link in
/// the text, and no relay is asked about it.
pub(super) fn to_look_up(text: &str, embedded_notes: bool) -> Vec<Reference> {
    if embedded_notes {
        hushroom_cordn::nostr::references::find(text)
    } else {
        Vec::new()
    }
}

/// What an event of `kind` is called on its card.
pub(super) fn kind_name(kind: u32) -> String {
    let name = match kind {
        0 => "Profile",
        1 => "Note",
        6 | 16 => "Repost",
        7 => "Reaction",
        11 => "Thread",
        20 => "Picture",
        21 | 22 | 34235 | 34236 => "Video",
        40 | 41 => "Channel",
        42 => "Channel message",
        1063 => "File",
        1111 => "Comment",
        1311 => "Live chat message",
        1617 | 1618 => "Git Pull Request",
        1619 => "Git PR Update",
        1621 => "Git Issue",
        1630 => "Git Open Status",
        1631 => "Git Resolved Status",
        1632 => "Git Closed Status",
        1633 => "Git Draft Status",
        1984 => "Report",
        9735 => "Zap",
        9802 => "Highlight",
        30009 => "Badge",
        30023 => "Article",
        30024 => "Draft article",
        30311 => "Live event",
        30402 | 30403 => "Listing",
        30617 => "Git Repository",
        30818 => "Wiki page",
        31922 | 31923 => "Calendar event",
        31989 | 31990 => "App",
        34550 => "Community",
        _ => return format!("Nostr event · kind {kind}"),
    };
    name.to_owned()
}

/// Whether an event of `kind` holds prose a reader can be shown.
fn says_prose(kind: u32) -> bool {
    matches!(
        kind,
        1 | 11
            | 20
            | 21
            | 22
            | 42
            | 1063
            | 1111
            | 1311
            | 1617
            | 1618
            | 1619
            | 1621
            | 9802
            | 31922
            | 31923
            | 34235
            | 34236
    ) || is_long(kind)
}

/// Whether an event of `kind` is a document in Markdown, of which a card
/// shows the summary if it has one.
fn is_long(kind: u32) -> bool {
    matches!(kind, 30023 | 30024 | 30402 | 30403 | 30818)
}

/// The pictures and videos `found`'s card shows: the first few an event that
/// holds prose shows. What an event of another kind points at is not
/// fetched, as its content is not shown.
pub(super) fn media(found: &Referenced) -> &[LinkedMedia] {
    if says_prose(u32::from(found.kind)) {
        &found.media[..found.media.len().min(MEDIA_A_CARD)]
    } else {
        &[]
    }
}

/// The card for `found`, which `reference` referred to. The addresses of
/// the pictures and videos shown with it are left out of its text.
pub(super) fn card(
    reference: &Reference,
    found: &Referenced,
    profiles: &HashMap<String, ProfileRecord>,
) -> Embed {
    let kind = u32::from(found.kind);
    let title = found.title.as_deref().map(str::trim).unwrap_or("");
    let summary = found.summary.as_deref().unwrap_or("");
    let said = if is_long(kind) {
        if summary.is_empty() {
            prose(&found.content, title)
        } else {
            summary.to_owned()
        }
    } else if says_prose(kind) {
        if found.content.trim().is_empty() {
            summary.to_owned()
        } else {
            found.content.clone()
        }
    } else if summary.is_empty() {
        found.alt.clone().unwrap_or_default()
    } else {
        summary.to_owned()
    };
    let said = media(found)
        .iter()
        .fold(said, |said, shown| said.replace(&shown.url, ""));
    Embed {
        provider: kind_name(kind),
        author: display_author(&found.author_pubkey, profiles),
        title: clamp(title, 1, TITLE_CHARS),
        url: format!("https://njump.me/{}", reference.token),
        description: clamp(&tidy(&said, profiles), CARD_LINES, CARD_CHARS),
        footer: crate::clock::time(found.created_at.max(0) as u64),
        ..Default::default()
    }
}

/// A Markdown document as plain lines: no heading marks, no pictures, and no
/// heading that only repeats the title.
fn prose(markdown: &str, title: &str) -> String {
    let mut lines = Vec::new();
    for line in markdown.lines() {
        let line = line.trim();
        if line.starts_with("![") && line.ends_with(')') {
            continue;
        }
        let after_marks = line.trim_start_matches('#');
        let line = if after_marks.len() < line.len() && after_marks.starts_with(' ') {
            after_marks.trim()
        } else {
            line
        };
        if !title.is_empty() && line.eq_ignore_ascii_case(title) {
            continue;
        }
        lines.push(line);
    }
    lines.join("\n")
}

/// Text ready for a card: people it mentions by key are named, events it
/// refers to in turn are shortened, and runs of empty lines are one.
fn tidy(text: &str, profiles: &HashMap<String, ProfileRecord>) -> String {
    let short = snippets::readable(text, profiles);

    let mut out = String::with_capacity(short.len());
    let mut empty_before = true;
    for line in short.lines() {
        let line = line.trim_end();
        if line.is_empty() && empty_before {
            continue;
        }
        empty_before = line.is_empty();
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(line);
    }
    out.trim_end().to_owned()
}

/// `text` cut to `lines` lines and `chars` characters, at a word's end where
/// one is near, with an ellipsis where something was left out.
fn clamp(text: &str, lines: usize, chars: usize) -> String {
    let text = text.trim();
    let mut end = text.len();
    if let Some((at, _)) = text.match_indices('\n').nth(lines.saturating_sub(1)) {
        end = at;
    }
    if let Some((at, _)) = text[..end].char_indices().nth(chars) {
        // Back to the last space, unless that gives up a good part of it.
        end = match text[..at].rfind(char::is_whitespace) {
            Some(space) if text[space..at].chars().count() <= 24 => space,
            _ => at,
        };
    }
    if end == text.len() {
        return text.to_owned();
    }
    format!("{}…", text[..end].trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hushroom_cordn::nostr::nip19::{Nprofile, encode_note};

    fn nobody() -> HashMap<String, ProfileRecord> {
        HashMap::new()
    }

    fn reference() -> Reference {
        hushroom_cordn::nostr::references::find(&encode_note(&"11".repeat(32)).unwrap()).remove(0)
    }

    fn found(kind: u16, content: &str) -> Referenced {
        Referenced {
            event_id: "11".repeat(32),
            author_pubkey: "22".repeat(32),
            kind,
            created_at: 1_700_000_000,
            content: content.into(),
            title: None,
            summary: None,
            alt: None,
            media: Vec::new(),
        }
    }

    fn picture(url: &str) -> LinkedMedia {
        LinkedMedia {
            url: url.into(),
            mime: "image/png".into(),
            dimensions: None,
            alt: None,
        }
    }

    #[test]
    fn a_linked_note_is_looked_up_only_while_embedded_notes_are_on() {
        let note = encode_note(&"11".repeat(32)).unwrap();
        let text = format!("look at nostr:{note} please");
        let shown = to_look_up(&text, true);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].target.key(), reference().target.key());
        // Off: nothing to look up, so no card and no relay is asked.
        assert!(to_look_up(&text, false).is_empty());
    }

    #[test]
    fn pictures_shown_with_a_card_are_not_also_spelt_out_in_it() {
        let urls: Vec<String> = (1..=6)
            .map(|n| format!("https://pics.example/{n}.png"))
            .collect();
        let mut note = found(
            1,
            &format!("before\n{}\n{}\nafter {}", urls[0], urls[1], urls[5]),
        );
        note.media = urls.iter().map(|url| picture(url)).collect();
        let shown: Vec<&str> = media(&note).iter().map(|one| one.url.as_str()).collect();
        assert_eq!(
            shown,
            urls[..MEDIA_A_CARD]
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
        );
        // The sixth is not shown as a picture, so its address stays.
        let card = card(&reference(), &note, &nobody());
        assert_eq!(card.description, format!("before\n\nafter {}", urls[5]));

        // An event whose content is not shown has nothing fetched for it.
        let mut wrapped = found(1059, "");
        wrapped.media = vec![picture(&urls[0])];
        assert!(media(&wrapped).is_empty());
    }

    #[test]
    fn a_note_shows_what_it_says_and_leads_to_itself() {
        let reference = reference();
        let card = card(&reference, &found(1, "gm\n\n\n\nstill here  "), &nobody());
        assert_eq!(card.provider, "Note");
        assert_eq!(card.description, "gm\n\nstill here");
        assert_eq!(card.title, "");
        assert_eq!(card.url, format!("https://njump.me/{}", reference.token));
        // With nobody known, the author is the short form of their key.
        assert!(card.author.starts_with("npub1"), "{}", card.author);
        assert!(!card.footer.is_empty());
    }

    #[test]
    fn an_article_shows_its_title_and_summary_or_else_how_it_begins() {
        let mut article = found(
            30023,
            "# On keys\n\n![cover](https://example.com/c.png)\n\n## Why\nKeys are held, not known.",
        );
        article.title = Some(" On keys ".into());
        let card_of = |article: &Referenced| card(&reference(), article, &nobody());
        let without = card_of(&article);
        assert_eq!(without.provider, "Article");
        assert_eq!(without.title, "On keys");
        assert_eq!(without.description, "Why\nKeys are held, not known.");

        article.summary = Some("What a key is for.".into());
        assert_eq!(card_of(&article).description, "What a key is for.");
    }

    #[test]
    fn an_event_of_another_kind_never_shows_its_content() {
        // A gift wrap's content is ciphertext, an app's is data.
        let mut wrapped = found(1059, "AmV2ZXJ5IHNlY3JldCBjaXBoZXJ0ZXh0");
        let card_of = |event: &Referenced| card(&reference(), event, &nobody());
        let bare = card_of(&wrapped);
        assert_eq!(bare.provider, "Nostr event · kind 1059");
        assert_eq!(bare.description, "");

        wrapped.alt = Some("A sealed message".into());
        assert_eq!(card_of(&wrapped).description, "A sealed message");
        wrapped.summary = Some("Said in its tags".into());
        assert_eq!(card_of(&wrapped).description, "Said in its tags");

        let mut live = found(30311, "");
        live.title = Some("Town hall".into());
        live.summary = Some("Tonight".into());
        let live = card_of(&live);
        assert_eq!(
            (
                live.provider.as_str(),
                live.title.as_str(),
                live.description.as_str()
            ),
            ("Live event", "Town hall", "Tonight")
        );
    }

    #[test]
    fn people_and_events_a_note_names_are_shortened() {
        let person = Nprofile {
            pubkey_hex: "33".repeat(32),
            relays: vec![],
        }
        .encode()
        .unwrap();
        let other = encode_note(&"44".repeat(32)).unwrap();
        let card = card(
            &reference(),
            &found(1, &format!("hey nostr:{person} see nostr:{other}")),
            &nobody(),
        );
        assert!(
            card.description.starts_with("hey @npub1"),
            "{}",
            card.description
        );
        assert!(
            card.description.contains(" see note1…"),
            "{}",
            card.description
        );
        assert!(!card.description.contains("nostr:"), "{}", card.description);
    }

    #[test]
    fn long_text_is_cut_at_a_word_and_many_lines_to_a_few() {
        let long = "word ".repeat(400);
        let cut = clamp(&long, CARD_LINES, CARD_CHARS);
        assert!(cut.ends_with("word…"), "{cut}");
        assert!(cut.chars().count() <= CARD_CHARS + 1);

        // One unbroken run has no word to stop at.
        let run = "₿".repeat(CARD_CHARS * 2);
        let cut = clamp(&run, CARD_LINES, CARD_CHARS);
        assert_eq!(cut.chars().count(), CARD_CHARS + 1);

        let many: String = (1..=20).map(|n| format!("line {n}\n")).collect();
        let cut = clamp(&many, CARD_LINES, CARD_CHARS);
        assert_eq!(cut.lines().count(), CARD_LINES);
        assert!(cut.ends_with("line 8…"), "{cut}");

        // What fits is left as it is.
        assert_eq!(clamp("  short  ", CARD_LINES, CARD_CHARS), "short");
        assert_eq!(clamp("", 1, TITLE_CHARS), "");
    }

    #[test]
    fn every_kind_has_a_name() {
        assert_eq!(kind_name(1), "Note");
        assert_eq!(kind_name(30023), "Article");
        assert_eq!(kind_name(9802), "Highlight");
        assert_eq!(kind_name(31337), "Nostr event · kind 31337");
    }
}
