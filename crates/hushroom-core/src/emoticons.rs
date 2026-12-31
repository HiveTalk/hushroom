//! ASCII emoticons typed in the composer, such as `:D`, and their standard
//! emoji. One standing on its own turns into its emoji as a space is typed
//! after it, as Discord's composer does, so the `:shortcode:` autocomplete
//! never stands between a smiley and its sender.

/// The emoticons that convert, with the emoji each becomes. The set is
/// Discord's whole table, so the typing a chat migrates from there keeps
/// meaning what it meant, with `XD` and the lowercase `:p` beside it as
/// they are typed everywhere; matching is exact, letter case included in
/// each entry, so nothing else that merely contains one converts.
const EMOTICONS: &[(&str, &str)] = &[
    // 🙂 slight smile
    (":)", "🙂"),
    (":-)", "🙂"),
    ("=)", "🙂"),
    ("=-)", "🙂"),
    // 😄 smile
    (":D", "😄"),
    (":-D", "😄"),
    ("=D", "😄"),
    ("=-D", "😄"),
    // 😉 wink
    (";)", "😉"),
    (";-)", "😉"),
    // 😛 stuck-out tongue
    (":P", "😛"),
    (":-P", "😛"),
    (":p", "😛"),
    (":-p", "😛"),
    ("=P", "😛"),
    ("=-P", "😛"),
    // 😮 open mouth
    (":O", "😮"),
    (":-O", "😮"),
    (":o", "😮"),
    (":-o", "😮"),
    ("=O", "😮"),
    ("=-O", "😮"),
    ("=o", "😮"),
    ("=-o", "😮"),
    // 😦 frowning
    (":(", "🙁"),
    (":-(", "🙁"),
    ("=(", "🙁"),
    ("=-(", "🙁"),
    // 😕 confused
    (":/", "😕"),
    (":-/", "😕"),
    (":\\", "😕"),
    (":-\\", "😕"),
    ("=/", "😕"),
    ("=-/", "😕"),
    ("=\\", "😕"),
    ("=-\\", "😕"),
    // 😐 neutral
    (":|", "😐"),
    (":-|", "😐"),
    ("=|", "😐"),
    ("=-|", "😐"),
    // 😂 joy
    (":')", "🥲"),
    (":'-)", "🥲"),
    (":,)", "🥲"),
    (":,-)", "🥲"),
    (":'D", "😂"),
    (":'-D", "😂"),
    (":,D", "😂"),
    (":,-D", "😂"),
    ("=')", "🥲"),
    ("='-)", "🥲"),
    ("=,)", "🥲"),
    ("=,-)", "🥲"),
    ("='D", "😂"),
    ("='-D", "😂"),
    ("=,D", "😂"),
    ("=,-D", "😂"),
    // 😢 cry
    (":'(", "😢"),
    (":'-(", "😢"),
    (":,(", "😢"),
    (":,-(", "😢"),
    ("='(", "😢"),
    ("='-(", "😢"),
    ("=,(", "😢"),
    ("=,-(", "😢"),
    // 😭 sob
    (":,'(", "😭"),
    (":,'-(", "😭"),
    (";(", "😭"),
    (";-(", "😭"),
    ("=,'(", "😭"),
    ("=,'-(", "😭"),
    // 😆 laughing
    ("XD", "😆"),
    ("xD", "😆"),
    ("X-)", "😆"),
    ("x-)", "😆"),
    // 😊 blush
    (":\")", "😊"),
    (":-\")", "😊"),
    ("=\")", "😊"),
    ("=-\")", "😊"),
    // 😗 kissing
    (":*", "😗"),
    (":-*", "😗"),
    ("=*", "😗"),
    ("=-*", "😗"),
    // 😎 sunglasses
    ("8-)", "😎"),
    ("B-)", "😎"),
    // 😇 innocent
    ("o:)", "😇"),
    ("O:)", "😇"),
    ("0:)", "😇"),
    ("o:-)", "😇"),
    ("O:-)", "😇"),
    ("0:-)", "😇"),
    ("o=)", "😇"),
    ("O=)", "😇"),
    ("0=)", "😇"),
    ("o=-)", "😇"),
    ("O=-)", "😇"),
    ("0=-)", "😇"),
    // 😒 unamused
    (":s", "😒"),
    (":-s", "😒"),
    (":S", "😒"),
    (":-S", "😒"),
    (":z", "😒"),
    (":-z", "😒"),
    (":Z", "😒"),
    (":-Z", "😒"),
    (":$", "😒"),
    (":-$", "😒"),
    ("=s", "😒"),
    ("=-s", "😒"),
    ("=z", "😒"),
    ("=-z", "😒"),
    ("=$", "😒"),
    ("=-$", "😒"),
    // 😓 sweat
    (",:(", "😓"),
    (",:-(", "😓"),
    (",=(", "😓"),
    (",=-(", "😓"),
    // 😅 sweat smile
    (",:)", "😅"),
    (",:-)", "😅"),
    (",=)", "😅"),
    (",=-)", "😅"),
    // 😠 angry
    (">:(", "😠"),
    (">:-(", "😠"),
    (">=(", "😠"),
    (">=-(", "😠"),
    // 😡 rage
    (":@", "😡"),
    (":-@", "😡"),
    ("=@", "😡"),
    ("=-@", "😡"),
    // 👿 imp
    ("]:(", "👿"),
    ("]:-(", "👿"),
    ("]=(", "👿"),
    ("]=-(", "👿"),
    // 😈 smiling imp
    ("]:)", "😈"),
    ("]:-)", "😈"),
    ("]=)", "😈"),
    ("]=-)", "😈"),
    // ❤️ heart and 💔 broken
    ("<3", "❤️"),
    ("</3", "💔"),
    ("<\\3", "💔"),
];

/// What an emoticon becomes, or `None` for anything else.
pub fn emoji_for(token: &str) -> Option<&'static str> {
    EMOTICONS
        .iter()
        .find(|(emoticon, _)| *emoticon == token)
        .map(|(_, emoji)| *emoji)
}

/// The text with the emoticon before `cursor` converted, when the cursor
/// sits right after whitespace that itself follows a whitespace-delimited
/// emoticon: the moment a space typed after `:D` turns it into `😄`. The
/// whole token has to be the emoticon, so one inside a word, a link or a
/// span of code is left alone. The cursor returned accounts for the
/// replacement's length.
pub fn convert_trailing(text: &str, cursor: usize) -> Option<(String, usize)> {
    let cursor = cursor.min(text.len());
    let prefix = text.get(..cursor)?;
    if !prefix.ends_with(char::is_whitespace) {
        return None;
    }
    let word = prefix.trim_end();
    if word.is_empty() {
        return None;
    }
    let token = word.split_whitespace().last()?;
    let emoji = emoji_for(token)?;
    let token_at = word.len() - token.len();
    let mut next = String::with_capacity(text.len() - token.len() + emoji.len());
    next.push_str(&text[..token_at]);
    next.push_str(emoji);
    next.push_str(&text[token_at + token.len()..]);
    let new_cursor = cursor - token.len() + emoji.len();
    Some((next, new_cursor))
}

/// The text with an emoticon at its very end converted, for a message sent
/// before a space ever followed one: `see you :D` sends with its `😄`.
pub fn convert_at_end(text: &str) -> Option<String> {
    let (converted, _) = convert_trailing(&format!("{text} "), text.len() + 1)?;
    Some(converted.trim_end().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_on_space() {
        let (text, cursor) = convert_trailing("hello :D ", 9).unwrap();
        assert_eq!(text, "hello 😄 ");
        assert_eq!(cursor, 9 - 2 + "😄".len());
        assert_eq!(&text[..cursor], "hello 😄 ");
    }

    #[test]
    fn converts_first_token() {
        let (text, cursor) = convert_trailing(":) ", 3).unwrap();
        assert_eq!(text, "🙂 ");
        assert_eq!(cursor, "🙂 ".len());
    }

    #[test]
    fn leaves_words_holding_one() {
        assert_eq!(convert_trailing("foo:D ", 6), None);
        assert_eq!(convert_trailing("http://x.com/a:D ", 17), None);
        assert_eq!(convert_trailing("`:D` ", 5), None);
    }

    #[test]
    fn leaves_other_tokens() {
        assert_eq!(convert_trailing(":smile: ", 8), None);
        assert_eq!(convert_trailing("plain ", 6), None);
    }

    #[test]
    fn needs_the_whitespace() {
        assert_eq!(convert_trailing(":D", 2), None);
        assert_eq!(convert_trailing("a :D", 4), None);
    }

    #[test]
    fn converts_at_end() {
        assert_eq!(convert_at_end("see you :D"), Some("see you 😄".to_owned()));
        assert_eq!(convert_at_end("XD"), Some("😆".to_owned()));
        assert_eq!(convert_at_end("see you"), None);
    }

    #[test]
    fn covers_the_table() {
        // One of each face the table holds, run through the space-typed
        // path as it is typed in a composer.
        let cases = [
            ("=)", "🙂"),
            ("=D", "😄"),
            (";-)", "😉"),
            ("=-P", "😛"),
            (":-o", "😮"),
            ("=(", "🙁"),
            ("=-/", "😕"),
            (":|", "😐"),
            (":'D", "😂"),
            (":')", "🥲"),
            ("='(", "😢"),
            (";(", "😭"),
            ("X-)", "😆"),
            (":\")", "😊"),
            (":-*", "😗"),
            ("B-)", "😎"),
            ("o:)", "😇"),
            (":-S", "😒"),
            (",:(", "😓"),
            (",:-)", "😅"),
            (">:(", "😠"),
            (":@", "😡"),
            ("]:(", "👿"),
            ("]:)", "😈"),
            ("<3", "❤️"),
            ("</3", "💔"),
        ];
        for (emoticon, emoji) in cases {
            let typed = format!("x {emoticon} ");
            let want = format!("x {emoji} ");
            assert_eq!(
                convert_trailing(&typed, typed.len()).map(|(text, _)| text),
                Some(want),
                "{emoticon}"
            );
        }
    }

    #[test]
    fn table_has_no_dups() {
        let mut seen = std::collections::HashSet::new();
        for (emoticon, _) in EMOTICONS {
            assert!(seen.insert(emoticon), "dup {emoticon}");
        }
    }
}
