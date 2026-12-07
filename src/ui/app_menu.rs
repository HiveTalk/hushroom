//! The application's own menu and the keys every Mac app answers to.
//!
//! GPUI gives an app no menu and no Quit unless it says so. Without them
//! Cmd-Q did nothing, and the only ways out were the window's close button
//! and the tray.

use gpui::{App, actions};

actions!(hushroom, [Quit, Hide, HideOthers, ShowAll]);

/// What each key does, as `(keys, name in the menu)`, in the menu's order.
/// A dash stands for a separator. Kept apart from the menu so that it can
/// be read without a window.
#[cfg(any(target_os = "macos", test))]
const ITEMS: [(&str, &str); 5] = [
    ("cmd-h", "Hide Hushroom"),
    ("alt-cmd-h", "Hide Others"),
    ("", "Show All"),
    ("-", ""),
    ("cmd-q", "Quit Hushroom"),
];

/// Makes the actions do what they say, and on macOS binds their keys and
/// puts them in the application's menu. Quitting ends the app the way the
/// tray's Quit does.
pub fn init(cx: &mut App) {
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());

    #[cfg(target_os = "macos")]
    {
        use gpui::{KeyBinding, Menu, MenuItem};

        cx.bind_keys([
            KeyBinding::new(ITEMS[0].0, Hide, None),
            KeyBinding::new(ITEMS[1].0, HideOthers, None),
            KeyBinding::new(ITEMS[4].0, Quit, None),
        ]);
        cx.set_menus([Menu::new("Hushroom").items([
            MenuItem::action(ITEMS[0].1, Hide),
            MenuItem::action(ITEMS[1].1, HideOthers),
            MenuItem::action(ITEMS[2].1, ShowAll),
            MenuItem::separator(),
            MenuItem::action(ITEMS[4].1, Quit),
        ])]);
    }
}

#[cfg(test)]
mod tests {
    use super::ITEMS;

    #[test]
    fn quit_is_last_in_the_menu_and_on_cmd_q() {
        assert_eq!(ITEMS.last(), Some(&("cmd-q", "Quit Hushroom")));
        // Every key is one GPUI can read.
        for (keys, _) in ITEMS.iter().filter(|(keys, _)| keys.contains("cmd")) {
            assert!(gpui::Keystroke::parse(keys).is_ok(), "{keys}");
        }
    }
}
