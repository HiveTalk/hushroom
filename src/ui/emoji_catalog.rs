//! Unicode emoji catalog and `:shortcode:` lookup backed by the `emojis` crate
//! and Discord emoji aliases.

use emojis::Group;

#[derive(Clone, Debug)]
pub struct EmojiEntry {
    pub glyph: &'static str,
    pub name: &'static str,
    pub shortcode: String,
    pub category: &'static str,
}

/// Ordered category tabs shown in the Emoji Picker.
#[allow(dead_code)]
pub const CATEGORIES: [&str; 8] = [
    "Smileys & People",
    "Animals & Nature",
    "Food & Drink",
    "Travel & Places",
    "Activities",
    "Objects",
    "Symbols",
    "Flags",
];

fn group_label(group: Group) -> &'static str {
    match group {
        Group::SmileysAndEmotion | Group::PeopleAndBody => "Smileys & People",
        Group::AnimalsAndNature => "Animals & Nature",
        Group::FoodAndDrink => "Food & Drink",
        Group::TravelAndPlaces => "Travel & Places",
        Group::Activities => "Activities",
        Group::Objects => "Objects",
        Group::Symbols => "Symbols",
        Group::Flags => "Flags",
    }
}

/// Builds the full emoji catalog filtered to well-supported Unicode <= 15.0 glyphs.
pub fn catalog() -> Vec<EmojiEntry> {
    const MAX_UNICODE: emojis::UnicodeVersion = emojis::UnicodeVersion::new(15, 0);
    emojis::iter()
        .filter(|e| e.unicode_version() <= MAX_UNICODE)
        .map(|e| {
            let shortcode = e
                .shortcode()
                .map(str::to_owned)
                .unwrap_or_else(|| e.name().to_lowercase().replace([' ', '-'], "_"));
            EmojiEntry {
                glyph: e.as_str(),
                name: e.name(),
                shortcode,
                category: group_label(e.group()),
            }
        })
        .collect()
}

/// Searches emojis by `:shortcode` or Unicode description name for composer autocomplete.
pub fn search_shortcodes<'a>(
    entries: &'a [EmojiEntry],
    query: &str,
    limit: usize,
) -> Vec<&'a EmojiEntry> {
    let q = query.trim().trim_start_matches(':').to_ascii_lowercase();
    if q.is_empty() {
        return entries.iter().take(limit).collect();
    }
    let mut prefix = Vec::new();
    let mut substr = Vec::new();
    for entry in entries {
        if entry.shortcode.starts_with(&q) {
            prefix.push(entry);
        } else if entry.shortcode.contains(&q) || entry.name.to_ascii_lowercase().contains(&q) {
            substr.push(entry);
        }
        if prefix.len() >= limit {
            break;
        }
    }
    prefix.extend(substr);
    prefix.truncate(limit);
    prefix
}
