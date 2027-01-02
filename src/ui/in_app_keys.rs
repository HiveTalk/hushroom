//! In-app keyboard shortcuts, rebindable from settings.
//!
//! Two families of shortcuts live here. Window-level shortcuts (the quick
//! switcher, the sidebar, zoom and so on) are matched by hand in the root
//! view's key handler against the keystrokes configured here. Input-level
//! shortcuts (the composer, the quick switcher's input, the message search)
//! go through gpui's keymap in the input's key context; rebinding them adds
//! a binding for the new key and a `NoAction` marker at the old key, which
//! gpui's insertion-ordered precedence then resolves live, with no restart.
//!
//! What the user configures is persisted in `layout.json` as a map of action
//! id to one keystroke string ("ctrl-shift-m" as gpui writes it, or "" for
//! unbound). An action missing from the map keeps its defaults, which may be
//! several keystrokes; a custom binding replaces all of them.

use std::collections::HashMap;

use gpui::{App, KeyBinding, KeyBindingContextPredicate, Keystroke, NoAction};

/// Which dispatch path a shortcut lives on. Conflicts are only possible
/// between actions of one family: input families are separated by their key
/// contexts, so the same key may be a different action in each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    /// Matched in the root view's key handler: no keymap involved, so a
    /// rebind is live the moment the layout is written.
    Window,
    /// `HushroomChatComposer > AnthosInput`, and for the actions the inline
    /// message editor shares, `HushroomEditInput > AnthosInput` as well.
    Composer,
    /// `HushroomQuickSwitcher > AnthosInput`.
    Switcher,
    /// `HushroomSearch > AnthosInput` in the header's search box.
    Search,
    /// `HushroomInbox` on the inbox popout, which takes the focus while it is
    /// open: it holds no input of its own, so the arrows and Enter are the
    /// rows' whole steering.
    Inbox,
}

/// One rebindable shortcut.
pub struct Def {
    /// The id `layout.json` keys overrides by, such as "quick_switcher".
    pub id: &'static str,
    /// How settings label it.
    pub label: &'static str,
    /// What it does, shown small under the row.
    pub blurb: &'static str,
    pub family: Family,
    /// The keystrokes it has before the user binds it, as gpui parses them.
    /// `secondary-` is the platform's command key: ⌘ on a Mac, Ctrl elsewhere.
    pub defaults: &'static [&'static str],
    /// The key contexts keymap bindings go in. Window actions have none.
    pub contexts: &'static [&'static str],
}

const COMPOSER_CTX: &str = "HushroomChatComposer > AnthosInput";
const EDIT_CTX: &str = "HushroomEditInput > AnthosInput";
const SWITCHER_CTX: &str = "HushroomQuickSwitcher > AnthosInput";
const SEARCH_CTX: &str = "HushroomSearch > AnthosInput";
const INBOX_CTX: &str = "HushroomInbox";

/// Every shortcut settings shows, in the order it shows them.
pub const DEFS: &[Def] = &[
    Def {
        id: "search_messages",
        label: "Search messages",
        blurb: "Puts the caret in the message search box.",
        family: Family::Window,
        // Ctrl on every platform: ⌘M is macOS's minimize, which the system
        // keeps for itself before the window ever sees the key.
        defaults: &["ctrl-m"],
        contexts: &[],
    },
    Def {
        id: "quick_switcher",
        label: "Quick switcher",
        blurb: "Opens the Jump to a conversation dialog.",
        family: Family::Window,
        defaults: &["secondary-k"],
        contexts: &[],
    },
    Def {
        id: "toggle_sidebar",
        label: "Toggle sidebar",
        blurb: "Hides or shows the channel list.",
        family: Family::Window,
        defaults: &["secondary-b"],
        contexts: &[],
    },
    Def {
        id: "open_settings",
        label: "Open settings",
        blurb: "Opens settings, or closes them when they are open.",
        family: Family::Window,
        defaults: &["secondary-,"],
        contexts: &[],
    },
    Def {
        id: "toggle_inbox",
        label: "Toggle inbox",
        blurb: "Opens the inbox, or closes it when it is open.",
        family: Family::Window,
        defaults: &["secondary-i"],
        contexts: &[],
    },
    Def {
        id: "jump_next_unread",
        label: "Jump to next unread",
        blurb: "Switches to the next unread conversation without marking it read.",
        family: Family::Window,
        defaults: &["alt-shift-down", "secondary-shift-u"],
        contexts: &[],
    },
    Def {
        id: "zoom_in",
        label: "Zoom in",
        blurb: "Makes everything a little bigger.",
        family: Family::Window,
        defaults: &["secondary-=", "secondary-+", "secondary-shift-="],
        contexts: &[],
    },
    Def {
        id: "zoom_out",
        label: "Zoom out",
        blurb: "Makes everything a little smaller.",
        family: Family::Window,
        defaults: &["secondary--"],
        contexts: &[],
    },
    Def {
        id: "zoom_reset",
        label: "Reset zoom",
        blurb: "Returns everything to its usual size.",
        family: Family::Window,
        defaults: &["secondary-0"],
        contexts: &[],
    },
    Def {
        id: "search_scope_left",
        label: "Search scope: previous",
        blurb: "In the search box, moves the scope towards This chat.",
        family: Family::Search,
        defaults: &["left"],
        contexts: &[SEARCH_CTX],
    },
    Def {
        id: "search_scope_right",
        label: "Search scope: next",
        blurb: "In the search box, moves the scope towards All chats.",
        family: Family::Search,
        defaults: &["right"],
        contexts: &[SEARCH_CTX],
    },
    Def {
        id: "switcher_up",
        label: "Switcher: move up",
        blurb: "In the quick switcher, selects the row above.",
        family: Family::Switcher,
        defaults: &["up"],
        contexts: &[SWITCHER_CTX],
    },
    Def {
        id: "switcher_down",
        label: "Switcher: move down",
        blurb: "In the quick switcher, selects the row below.",
        family: Family::Switcher,
        defaults: &["down"],
        contexts: &[SWITCHER_CTX],
    },
    Def {
        id: "switcher_left",
        label: "Switcher: tab left",
        blurb: "In the quick switcher, cycles the filter tabs leftwards.",
        family: Family::Switcher,
        defaults: &["left"],
        contexts: &[SWITCHER_CTX],
    },
    Def {
        id: "switcher_right",
        label: "Switcher: tab right",
        blurb: "In the quick switcher, cycles the filter tabs rightwards.",
        family: Family::Switcher,
        defaults: &["right"],
        contexts: &[SWITCHER_CTX],
    },
    Def {
        id: "switcher_submit",
        label: "Switcher: open selection",
        blurb: "In the quick switcher, opens the selected conversation.",
        family: Family::Switcher,
        defaults: &["enter"],
        contexts: &[SWITCHER_CTX],
    },
    Def {
        id: "inbox_up",
        label: "Inbox: move up",
        blurb: "In the inbox, selects the row above.",
        family: Family::Inbox,
        defaults: &["up"],
        contexts: &[INBOX_CTX],
    },
    Def {
        id: "inbox_down",
        label: "Inbox: move down",
        blurb: "In the inbox, selects the row below.",
        family: Family::Inbox,
        defaults: &["down"],
        contexts: &[INBOX_CTX],
    },
    Def {
        id: "inbox_left",
        label: "Inbox: tab left",
        blurb: "In the inbox, cycles the tabs leftwards.",
        family: Family::Inbox,
        defaults: &["left"],
        contexts: &[INBOX_CTX],
    },
    Def {
        id: "inbox_right",
        label: "Inbox: tab right",
        blurb: "In the inbox, cycles the tabs rightwards.",
        family: Family::Inbox,
        defaults: &["right"],
        contexts: &[INBOX_CTX],
    },
    Def {
        id: "inbox_submit",
        label: "Inbox: activate selection",
        blurb: "In the inbox, does the selected row's action: opens the conversation, accepts the invite, approves the join.",
        family: Family::Inbox,
        defaults: &["enter"],
        contexts: &[INBOX_CTX],
    },
    Def {
        id: "composer_submit",
        label: "Composer: Enter key",
        blurb: "What Enter does in the composer, as the Enter key preference says.",
        family: Family::Composer,
        defaults: &["enter"],
        contexts: &[COMPOSER_CTX, EDIT_CTX],
    },
    Def {
        id: "composer_newline",
        label: "Composer: new line",
        blurb: "Adds a line to the message instead of sending it.",
        family: Family::Composer,
        defaults: &["shift-enter"],
        contexts: &[COMPOSER_CTX, EDIT_CTX],
    },
    Def {
        id: "composer_send",
        label: "Composer: always send",
        blurb: "Sends the message whatever the Enter key preference says.",
        family: Family::Composer,
        defaults: &["ctrl-enter", "cmd-enter"],
        contexts: &[COMPOSER_CTX, EDIT_CTX],
    },
    Def {
        id: "composer_up",
        label: "Composer: edit last message",
        blurb: "Walks the autocomplete up; in an empty composer, edits your last message.",
        family: Family::Composer,
        defaults: &["up"],
        contexts: &[COMPOSER_CTX],
    },
    Def {
        id: "composer_down",
        label: "Composer: down key",
        blurb: "Walks the autocomplete down.",
        family: Family::Composer,
        defaults: &["down"],
        contexts: &[COMPOSER_CTX],
    },
    Def {
        id: "composer_tab",
        label: "Composer: tab key",
        blurb: "Accepts the highlighted autocomplete.",
        family: Family::Composer,
        defaults: &["tab"],
        contexts: &[COMPOSER_CTX],
    },
    Def {
        id: "composer_paste",
        label: "Composer: paste",
        blurb: "Pastes, including images and files.",
        family: Family::Composer,
        defaults: &["ctrl-v", "cmd-v"],
        contexts: &[COMPOSER_CTX],
    },
    Def {
        id: "composer_escape",
        label: "Composer: escape",
        blurb: "Closes the autocomplete or cancels the reply or edit.",
        family: Family::Composer,
        defaults: &["escape"],
        contexts: &[COMPOSER_CTX, EDIT_CTX],
    },
];

/// The composer-family actions the inline message editor shares; the rest
/// apply their rebinds in the composer's context only.
pub fn find(id: &str) -> Option<&'static Def> {
    DEFS.iter().find(|def| def.id == id)
}

/// The user's overrides as startup keybinding registration reads them. The
/// store writes this global before the first registration; the layout in the
/// store stays the source of truth the rest of the app reads.
struct InAppKeyOverrides(HashMap<String, String>);
impl gpui::Global for InAppKeyOverrides {}

/// Primes the overrides the first keybinding registration reads. Runs before
/// the store's creation registers anything; later rebinds reach the keymap
/// through [`apply_keymap_rebind`], not here.
pub fn prime_overrides(cx: &mut App, overrides: HashMap<String, String>) {
    cx.set_global(InAppKeyOverrides(overrides));
}

/// The primed overrides, empty before the store primes them.
pub fn overrides_of(cx: &App) -> HashMap<String, String> {
    cx.try_global::<InAppKeyOverrides>()
        .map(|held| held.0.clone())
        .unwrap_or_default()
}

/// The keystrokes `id` currently fires on: the user's binding where one is
/// set, nothing where the user unbound it, the defaults otherwise.
pub fn resolved_keys(overrides: &HashMap<String, String>, id: &str) -> Vec<String> {
    let Some(def) = find(id) else {
        return Vec::new();
    };
    match overrides.get(id) {
        Some(custom) if custom.is_empty() => Vec::new(),
        Some(custom) => vec![custom.clone()],
        None => def.defaults.iter().map(|s| (*s).to_owned()).collect(),
    }
}

/// Writes a `Keystroke` as the string gpui parses it back from, modifiers
/// before the key: `ctrl-shift-m`. A press of a modifier alone is not a
/// binding and answers nothing.
pub fn keystroke_string(keystroke: &Keystroke) -> Option<String> {
    let key = keystroke.key.as_str();
    if matches!(
        key,
        "control" | "shift" | "alt" | "meta" | "super" | "fn" | "capslock"
    ) {
        return None;
    }
    let mut out = String::new();
    let mods = keystroke.modifiers;
    if mods.control {
        out.push_str("ctrl-");
    }
    if mods.alt {
        out.push_str("alt-");
    }
    if mods.shift {
        out.push_str("shift-");
    }
    if mods.function {
        out.push_str("fn-");
    }
    if mods.platform {
        out.push_str("cmd-");
    }
    out.push_str(key);
    Some(out)
}

/// The operating system this build runs on, for `secondary-` in keystrokes.
fn host_os() -> gpui::OperatingSystem {
    if cfg!(target_os = "macos") {
        gpui::OperatingSystem::Mac
    } else if cfg!(target_os = "windows") {
        gpui::OperatingSystem::Windows
    } else if cfg!(target_os = "ios") {
        gpui::OperatingSystem::Ios
    } else if cfg!(target_os = "android") {
        gpui::OperatingSystem::Android
    } else if cfg!(target_os = "freebsd") {
        gpui::OperatingSystem::FreeBsd
    } else {
        gpui::OperatingSystem::Linux
    }
}

/// Parses a configured keystroke into the key and modifiers it matches on,
/// resolving `secondary-` for this platform.
fn parse(configured: &str) -> Option<Keystroke> {
    Keystroke::parse_with_os(configured, host_os()).ok()
}

/// Whether a key down in the window is the configured keystroke. The key
/// matches exactly as gpui canonicalizes it; the modifiers match exactly, so
/// `cmd-shift-k` is not `cmd-k`.
pub fn matches(keystroke: &Keystroke, configured: &str) -> bool {
    let Some(target) = parse(configured) else {
        return false;
    };
    target.key == keystroke.key && target.modifiers == keystroke.modifiers
}

/// How a row of keys shows in settings: "⌘K" style per platform where gpui
/// knows the glyphs, the words otherwise. Several keystrokes join with " or ".
pub fn display(keys: &[String]) -> String {
    if keys.is_empty() {
        return "Unbound".to_owned();
    }
    keys.iter()
        .map(|key| display_one(key))
        .collect::<Vec<_>>()
        .join(" or ")
}

fn display_one(key: &str) -> String {
    let Some(parsed) = parse(key) else {
        return key.to_owned();
    };
    let mut out = String::new();
    let mods = parsed.modifiers;
    let symbols = cfg!(target_os = "macos");
    if mods.control {
        out.push_str(if symbols { "⌃" } else { "Ctrl+" });
    }
    if mods.alt {
        out.push_str(if symbols { "⌥" } else { "Alt+" });
    }
    if mods.shift {
        out.push_str(if symbols { "⇧" } else { "Shift+" });
    }
    if mods.function {
        out.push_str(if symbols { "fn" } else { "Fn+" });
    }
    if mods.platform {
        out.push_str(if symbols { "⌘" } else { "Win+" });
    }
    let named = match parsed.key.as_str() {
        "enter" => "Enter",
        "escape" => "Esc",
        "left" => "←",
        "right" => "→",
        "up" => "↑",
        "down" => "↓",
        "tab" => "Tab",
        "space" => "Space",
        "backspace" => "⌫",
        other => {
            out.push_str(&other.to_uppercase());
            return out;
        }
    };
    out.push_str(named);
    out
}

/// The other action in `id`'s family already holding `keystroke` under
/// `overrides`, if one does. The default table never conflicts within a
/// family; a user's binding may not either, so the recorder refuses it.
pub fn conflict(
    overrides: &HashMap<String, String>,
    id: &str,
    keystroke: &str,
) -> Option<&'static str> {
    let def = find(id)?;
    // Keystrokes compare semantically, not as strings: the recorder writes
    // the platform spelling ("cmd-b") where the table says "secondary-b",
    // and one key has to refuse the other either way.
    let pressed = parse(keystroke)?;
    DEFS.iter()
        .filter(|other| other.family == def.family && other.id != id)
        .find(|other| {
            resolved_keys(overrides, other.id)
                .iter()
                .any(|held| matches(&pressed, held))
        })
        .map(|other| other.label)
}

/// Applies a rebind to gpui's keymap for input-family actions: the old keys
/// get `NoAction` markers masking their earlier bindings, the new key gets
/// the action. Insertion order is precedence in gpui's keymap, so the latest
/// state always wins without removing anything. Window-family actions match
/// by hand and need nothing here.
pub fn apply_keymap_rebind(
    cx: &mut App,
    def: &Def,
    action: impl Fn() -> Box<dyn gpui::Action>,
    old_keys: &[String],
    new_keys: &[String],
) {
    if def.contexts.is_empty() {
        return;
    }
    let mut bindings = Vec::new();
    for ctx in def.contexts {
        let Ok(predicate) = KeyBindingContextPredicate::parse(ctx) else {
            continue;
        };
        let predicate: std::rc::Rc<KeyBindingContextPredicate> = predicate.into();
        for old in old_keys {
            if new_keys.len() == 1 && &new_keys[0] == old {
                continue;
            }
            if let Ok(binding) = KeyBinding::load(
                old,
                Box::new(NoAction),
                Some(predicate.clone()),
                false,
                None,
                cx,
            ) {
                bindings.push(binding);
            }
        }
        for new in new_keys {
            if let Ok(binding) =
                KeyBinding::load(new, action(), Some(predicate.clone()), false, None, cx)
            {
                bindings.push(binding);
            }
        }
    }
    if !bindings.is_empty() {
        cx.bind_keys(bindings);
    }
}

/// Registers one input-family action's current keys, as startup does: the
/// resolved keys with no masking, since nothing precedes them.
pub fn register_initial(
    cx: &mut App,
    def: &Def,
    overrides: &HashMap<String, String>,
    action: impl Fn() -> Box<dyn gpui::Action>,
) -> Vec<KeyBinding> {
    let mut bindings = Vec::new();
    for key in resolved_keys(overrides, def.id) {
        for ctx in def.contexts {
            let Ok(predicate) = KeyBindingContextPredicate::parse(ctx) else {
                continue;
            };
            if let Ok(binding) =
                KeyBinding::load(&key, action(), Some(predicate.into()), false, None, cx)
            {
                bindings.push(binding);
            }
        }
    }
    bindings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolution_prefers_override() {
        let mut overrides = HashMap::new();
        assert_eq!(
            resolved_keys(&overrides, "quick_switcher"),
            vec!["secondary-k"]
        );
        overrides.insert("quick_switcher".to_owned(), "ctrl-shift-p".to_owned());
        assert_eq!(
            resolved_keys(&overrides, "quick_switcher"),
            vec!["ctrl-shift-p"]
        );
        overrides.insert("quick_switcher".to_owned(), String::new());
        assert!(resolved_keys(&overrides, "quick_switcher").is_empty());
    }

    #[test]
    fn keystroke_strings_round_trip() {
        let parsed = Keystroke::parse("ctrl-shift-m").unwrap();
        assert_eq!(keystroke_string(&parsed).as_deref(), Some("ctrl-shift-m"));
        let lone = Keystroke::parse("shift").unwrap();
        assert_eq!(keystroke_string(&lone), None);
    }

    #[test]
    fn matching_is_exact_on_modifiers() {
        let pressed = Keystroke::parse("cmd-k").unwrap();
        assert!(matches(&pressed, "cmd-k"));
        assert!(!matches(&pressed, "cmd-shift-k"));
        assert!(!matches(&pressed, "ctrl-k"));
    }

    #[test]
    fn secondary_resolves_for_the_platform() {
        let pressed = if cfg!(target_os = "macos") {
            Keystroke::parse("cmd-k").unwrap()
        } else {
            Keystroke::parse("ctrl-k").unwrap()
        };
        assert!(matches(&pressed, "secondary-k"));
    }

    #[test]
    fn zoom_dash_parses() {
        let pressed = Keystroke::parse_with_os("secondary--", host_os()).unwrap();
        assert!(matches(&pressed, "secondary--"));
    }

    #[test]
    fn conflicts_stay_within_a_family() {
        let overrides = HashMap::new();
        // "up" is both the switcher's and the composer's default, in
        // different key contexts: no conflict.
        assert_eq!(conflict(&overrides, "switcher_up", "up"), None);
        // Within the switcher, "down" is taken.
        assert_eq!(
            conflict(&overrides, "switcher_up", "down"),
            Some("Switcher: move down")
        );
    }

    #[test]
    fn conflict_matching_is_semantic_not_literal() {
        let overrides = HashMap::new();
        // The recorder writes the platform spelling ("cmd-b" on a Mac,
        // "ctrl-b" elsewhere) while the table's defaults say "secondary-b".
        // Same key, different strings: the conflict has to be seen either way.
        let recorder_spelling = if cfg!(target_os = "macos") {
            "cmd-b"
        } else {
            "ctrl-b"
        };
        assert_eq!(
            conflict(&overrides, "search_messages", recorder_spelling),
            Some("Toggle sidebar")
        );
        // Binding an action to a key it already holds is no conflict.
        assert_eq!(conflict(&overrides, "search_messages", "ctrl-m"), None);
    }

    #[test]
    fn table_has_no_duplicate_ids() {
        let mut seen = std::collections::HashSet::new();
        for def in DEFS {
            assert!(seen.insert(def.id), "duplicate id {}", def.id);
        }
    }
}
