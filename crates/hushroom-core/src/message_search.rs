//! What it means for a message to match a search: the one rule that the
//! search of the open conversation and the search of them all both use.

/// A query's words, in lower case.
pub(crate) fn words(query: &str) -> Vec<String> {
    query.split_whitespace().map(str::to_lowercase).collect()
}

/// Whether `text` holds each of `words` somewhere, whatever the case.
pub(crate) fn holds(text: &str, words: &[String]) -> bool {
    let text = text.to_lowercase();
    words.iter().all(|word| text.contains(word.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_word_has_to_be_there_in_any_case_and_any_order() {
        let asked = words("  Lunch   FRIDAY ");
        assert_eq!(asked, ["lunch", "friday"]);
        assert!(holds("Friday? lunch at one", &asked));
        assert!(!holds("lunch on Thursday", &asked));
        // A word is found inside a longer one.
        assert!(holds("party", &words("art")));
    }
}
