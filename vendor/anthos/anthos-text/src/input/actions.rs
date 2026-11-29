use gpui::{App, Global, KeyBinding};

struct InputBindingsInitialized;
impl Global for InputBindingsInitialized {}

pub fn ensure_input_keybindings(cx: &mut App) {
    if cx.has_global::<InputBindingsInitialized>() {
        return;
    }
    cx.set_global(InputBindingsInitialized);

    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, Some("AnthosInput")),
        KeyBinding::new("delete", Delete, Some("AnthosInput")),
        KeyBinding::new("ctrl-backspace", DeleteWordLeft, Some("AnthosInput")),
        KeyBinding::new("alt-backspace", DeleteWordLeft, Some("AnthosInput")),
        KeyBinding::new("ctrl-delete", DeleteWordRight, Some("AnthosInput")),
        KeyBinding::new("alt-delete", DeleteWordRight, Some("AnthosInput")),
        KeyBinding::new("left", Left, Some("AnthosInput")),
        KeyBinding::new("right", Right, Some("AnthosInput")),
        KeyBinding::new("up", Up, Some("AnthosInput")),
        KeyBinding::new("down", Down, Some("AnthosInput")),
        KeyBinding::new("home", Home, Some("AnthosInput")),
        KeyBinding::new("end", End, Some("AnthosInput")),
        KeyBinding::new("ctrl-left", WordLeft, Some("AnthosInput")),
        KeyBinding::new("ctrl-right", WordRight, Some("AnthosInput")),
        KeyBinding::new("shift-left", SelectLeft, Some("AnthosInput")),
        KeyBinding::new("shift-right", SelectRight, Some("AnthosInput")),
        KeyBinding::new("shift-up", SelectUp, Some("AnthosInput")),
        KeyBinding::new("shift-down", SelectDown, Some("AnthosInput")),
        KeyBinding::new("shift-home", SelectHome, Some("AnthosInput")),
        KeyBinding::new("shift-end", SelectEnd, Some("AnthosInput")),
        KeyBinding::new("ctrl-shift-left", SelectWordLeft, Some("AnthosInput")),
        KeyBinding::new("ctrl-shift-right", SelectWordRight, Some("AnthosInput")),
        KeyBinding::new("ctrl-a", SelectAll, Some("AnthosInput")),
        KeyBinding::new("cmd-a", SelectAll, Some("AnthosInput")),
        KeyBinding::new("enter", Enter, Some("AnthosInput")),
        KeyBinding::new("ctrl-v", Paste, Some("AnthosInput")),
        KeyBinding::new("cmd-v", Paste, Some("AnthosInput")),
        KeyBinding::new("ctrl-c", Copy, Some("AnthosInput")),
        KeyBinding::new("cmd-c", Copy, Some("AnthosInput")),
        KeyBinding::new("ctrl-x", Cut, Some("AnthosInput")),
        KeyBinding::new("cmd-x", Cut, Some("AnthosInput")),
        KeyBinding::new("ctrl-z", Undo, Some("AnthosInput")),
        KeyBinding::new("cmd-z", Undo, Some("AnthosInput")),
        KeyBinding::new("ctrl-y", Redo, Some("AnthosInput")),
        KeyBinding::new("ctrl-shift-z", Redo, Some("AnthosInput")),
        KeyBinding::new("cmd-shift-z", Redo, Some("AnthosInput")),
    ]);
}

gpui::actions!(
    anthos_input,
    [
        Backspace,
        Delete,
        DeleteWordLeft,
        DeleteWordRight,
        Left,
        Right,
        Up,
        Down,
        Home,
        End,
        WordLeft,
        WordRight,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        SelectHome,
        SelectEnd,
        SelectWordLeft,
        SelectWordRight,
        SelectAll,
        Enter,
        Paste,
        Cut,
        Copy,
        Undo,
        Redo,
    ]
);
