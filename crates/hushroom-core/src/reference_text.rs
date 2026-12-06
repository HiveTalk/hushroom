//! A line of text with the Nostr events it refers to shortened.
//!
//! A message shows a referred-to event as a short link and a card. A line
//! that only quotes the message (the quote above a reply, the bar over the
//! composer, a notification) has no room for either, and the whole
//! `nostr:nevent1…` would fill it, so there each one is cut to its kind and
//! its last characters.

/// `text` with each reference to a Nostr event cut to its short form.
#[cfg(feature = "cordn")]
pub(crate) fn shortened(text: &str) -> String {
    let mut short = String::with_capacity(text.len());
    let mut from = 0;
    for reference in hushroom_cordn::nostr::references::find(text) {
        short.push_str(&text[from..reference.range.start]);
        short.push_str(&reference.short());
        from = reference.range.end;
    }
    short.push_str(&text[from..]);
    short
}

/// Without Cordn there are no such references to find.
#[cfg(not(feature = "cordn"))]
pub(crate) fn shortened(text: &str) -> String {
    text.to_owned()
}

#[cfg(all(test, feature = "cordn"))]
mod tests {
    use hushroom_cordn::nostr::nip19::encode_note;

    use super::*;

    #[test]
    fn a_reference_is_cut_short_and_the_words_around_it_stay() {
        let note = encode_note(&"11".repeat(32)).unwrap();
        let tail = &note[note.len() - 8..];
        assert_eq!(
            shortened(&format!("see nostr:{note}, then {note}.")),
            format!("see note1…{tail}, then note1…{tail}.")
        );
    }

    #[test]
    fn text_with_nothing_to_shorten_is_left_as_it_is() {
        let plain = "lunch at one? https://example.com/note1abc";
        assert_eq!(shortened(plain), plain);
    }
}
