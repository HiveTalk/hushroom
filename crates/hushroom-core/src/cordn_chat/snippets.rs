//! A message's text as it reads in a line that is not the message: the
//! quote above a reply, a notification.
//!
//! The timeline names the people a message mentions by key and shortens the
//! events it refers to as it draws the message. These lines are made from
//! the stored text, so the same is done for them here.

use std::collections::HashMap;

use hushroom_cordn::store::ProfileRecord;

use super::render_nostr_mentions;
use crate::reference_text;

/// `text` with the people it mentions by key named, as `@name`, and the
/// events it refers to shortened.
pub(super) fn readable(text: &str, profiles: &HashMap<String, ProfileRecord>) -> String {
    let (named, _) = render_nostr_mentions(text, profiles);
    reference_text::shortened(&named)
}

#[cfg(test)]
mod tests {
    use hushroom_cordn::nostr::{
        bech32::encode_npub,
        nip19::{Nprofile, encode_note},
    };

    use super::*;
    use crate::chat::{notification_text, plain_snippet};

    #[test]
    fn a_quote_and_a_notification_name_people_and_shorten_events() {
        let key = "33".repeat(32);
        let person = encode_npub(&key).unwrap();
        let again = Nprofile {
            pubkey_hex: key.clone(),
            relays: vec![],
        }
        .encode()
        .unwrap();
        let note = encode_note(&"44".repeat(32)).unwrap();
        let text = format!("nostr:{person} look at nostr:{note}\nand nostr:{again} too");

        let read = readable(&text, &HashMap::new());
        assert!(!read.contains("nostr:"), "{read}");
        assert!(!read.contains(&note), "{read}");

        // Nobody's profile is known here, so the name is the key cut short.
        let quote = plain_snippet(&read);
        assert!(quote.starts_with("@npub1"), "{quote}");
        assert!(quote.contains(" look at note1…"), "{quote}");
        assert!(!quote.contains('\n') && !quote.contains("too"), "{quote}");

        let notice = notification_text(&read);
        assert_eq!(notice.lines().count(), 2, "{notice}");
        assert!(notice.lines().nth(1).unwrap().starts_with("and @npub1"));
    }

    #[test]
    fn plain_text_reads_as_it_was_written() {
        let text = "lunch at one? *maybe*";
        assert_eq!(readable(text, &HashMap::new()), text);
    }
}
