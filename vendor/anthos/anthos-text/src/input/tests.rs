use unicode_segmentation::UnicodeSegmentation;

use super::state::InputState;

#[test]
fn test_utf16_round_trip() {
    let text = "Hello 🌍 World 🚀!";
    for (byte_idx, _) in text.char_indices() {
        let utf16 = InputState::offset_to_utf16_str(text, byte_idx);
        let back = InputState::offset_from_utf16_str(text, utf16);
        assert_eq!(back, byte_idx);
    }
    let total_utf16 = InputState::offset_to_utf16_str(text, text.len());
    assert_eq!(
        InputState::offset_from_utf16_str(text, total_utf16),
        text.len()
    );
}

#[test]
fn test_word_boundary_selection() {
    let text = "hello world";
    let words: Vec<(usize, &str)> = text.split_word_bound_indices().collect();
    assert_eq!(words.len(), 3); // "hello", " ", "world"
    assert_eq!(words[0], (0, "hello"));
    assert_eq!(words[1], (5, " "));
    assert_eq!(words[2], (6, "world"));

    // At index 0, word is "hello" (0..5)
    let w0 = words
        .iter()
        .find(|(idx, w)| 0 >= *idx && 0 < (*idx + w.len()))
        .unwrap();
    assert_eq!(w0.1, "hello");

    // At index 6, word is "world" (6..11)
    let w6 = words
        .iter()
        .find(|(idx, w)| 6 >= *idx && 6 < (*idx + w.len()))
        .unwrap();
    assert_eq!(w6.1, "world");
}

#[test]
fn test_single_line_newline_replacement() {
    let input = "hello\r\nworld\nfrom\rtest";
    let sanitized = input
        .replace("\r\n", " ")
        .replace('\n', " ")
        .replace('\r', " ");
    assert_eq!(sanitized, "hello world from test");
}

#[test]
fn test_chromeless_input_layout_sizing_contract() {
    use gpui::{px, AbsoluteLength, Styled};
    let plain = super::Input::new("row-edit").chromeless(true);
    assert!(plain.chromeless);
    assert!(plain.style.text.font_size.is_none());

    let heading = super::Input::new("heading-edit")
        .chromeless(true)
        .text_size(px(22.0));
    assert!(heading.chromeless);
    assert_eq!(
        heading.style.text.font_size,
        Some(AbsoluteLength::Pixels(px(22.0)))
    );
}
