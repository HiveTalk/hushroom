//! Keybinds, as Discord's: keys held together that do something in any app,
//! such as push to talk or toggling mute. One [`Watcher`] watches them all:
//! through the GlobalShortcuts portal on Wayland, XInput 2's raw key events on
//! X11, and low-level keyboard and mouse hooks on Windows. Where none of these
//! works, they work while Hushroom's window has the focus, and settings say so.
//!
//! Holding keybinds (push to talk, push to mute) set
//! [`hushroom_core::push_to_talk`]'s atomics from the thread that hears the
//! key, so the microphone never waits on the window; the others go to the
//! window's event loop through [`Toggled`].
use std::{
    cell::RefCell,
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use serde::{Deserialize, Serialize};
use hushroom_core::runtime::BackgroundRuntime;

/// The most keys one keybind holds together.
pub const MOST_KEYS: usize = 4;

/// Mouse buttons share the saved scan-code field, tagged above Windows' 16-bit
/// scan codes so keyboard bindings keep their meaning.
#[cfg(windows)]
const MOUSE_4: u32 = 0xFFFF_0004;
#[cfg(windows)]
const MOUSE_5: u32 = 0xFFFF_0005;

/// Ctrl, Shift, Alt and Super: each side's scan code, as winit gives them,
/// and the XDG shortcuts specification's name for it. In a combination
/// either side holds it.
#[cfg(not(windows))]
const MODIFIERS: [(u32, u32, &str); 4] = [
    (29, 97, "CTRL"),
    (42, 54, "SHIFT"),
    (56, 100, "ALT"),
    (125, 126, "LOGO"),
];
#[cfg(windows)]
const MODIFIERS: [(u32, u32, &str); 4] = [
    (0x1D, 0xE01D, "CTRL"),
    (0x2A, 0x36, "SHIFT"),
    (0x38, 0xE038, "ALT"),
    (0xE05B, 0xE05C, "LOGO"),
];

/// The modifier `code` is a side of, if it's one.
fn modifier(code: u32) -> Option<(u32, u32, &'static str)> {
    MODIFIERS
        .iter()
        .copied()
        .find(|&(left, right, _)| code == left || code == right)
}

/// A key recorded in settings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Key {
    /// winit's scan code for it: evdev's on Linux, which X11 reports 8
    /// higher, and set 1's on Windows, with 0xE000 for an extended key.
    pub scancode: u32,
    /// As settings show it, such as "V" or "Right Ctrl".
    pub name: String,
    /// Its XKB keysym name, such as "v" or "Control_R", from which the
    /// GlobalShortcuts portal gets the shortcut Hushroom would like.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger: Option<String>,
}

impl Key {
    /// Records the primary key of a GPUI `Keystroke`, when a scan code is known.
    pub fn recorded(keystroke: &gpui::Keystroke) -> Option<Self> {
        key_from_gpui_name(&keystroke.key)
    }

    /// Expands a GPUI `Keystroke` (its held modifiers plus primary key) into
    /// recorded [`Key`] entries so combinations like `Ctrl + Shift + M` record cleanly.
    #[allow(dead_code)]
    pub fn shortcut_from_gpui(keystroke: &gpui::Keystroke) -> Option<Shortcut> {
        let mut keys = Vec::new();
        if keystroke.modifiers.control {
            if let Some(k) = key_from_gpui_name("control") {
                keys.push(k);
            }
        }
        if keystroke.modifiers.shift {
            if let Some(k) = key_from_gpui_name("shift") {
                keys.push(k);
            }
        }
        if keystroke.modifiers.alt {
            if let Some(k) = key_from_gpui_name("alt") {
                keys.push(k);
            }
        }
        if keystroke.modifiers.platform {
            if let Some(k) = key_from_gpui_name("platform") {
                keys.push(k);
            }
        }
        if let Some(primary) = Self::recorded(keystroke) {
            keys.push(primary);
        }
        Shortcut::new(keys)
    }

    /// Mouse 4 or 5, which keybinds may hold too.
    #[cfg(windows)]
    pub fn mouse(button: gpui::MouseButton) -> Option<Self> {
        let (scancode, name) = match button {
            gpui::MouseButton::Navigate(gpui::NavigationDirection::Back) => (MOUSE_4, "Mouse 4"),
            gpui::MouseButton::Navigate(gpui::NavigationDirection::Forward) => {
                (MOUSE_5, "Mouse 5")
            }
            _ => return None,
        };
        Some(Self {
            scancode,
            name: name.into(),
            trigger: None,
        })
    }
}

/// The keys of a keybind, held together: one to [`MOST_KEYS`], modifiers
/// first.
///
/// Saved as the last key, with the others before it in `with`. A single key
/// is saved as before keybinds had more, and a build from then reads a
/// combination as its last key rather than failing on the file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Stored", into = "Stored")]
pub struct Shortcut {
    keys: Vec<Key>,
}

#[derive(Serialize, Deserialize)]
struct Stored {
    #[serde(flatten)]
    last: Key,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    with: Vec<Key>,
}

impl From<Stored> for Shortcut {
    fn from(stored: Stored) -> Self {
        let mut keys = stored.with;
        keys.push(stored.last);
        Self::new(keys).expect("one key at least")
    }
}

impl From<Shortcut> for Stored {
    fn from(shortcut: Shortcut) -> Self {
        let mut with = shortcut.keys;
        let last = with.pop().expect("one key at least");
        Self { last, with }
    }
}

impl Shortcut {
    /// These keys held together, each once, modifiers first; none for none.
    pub fn new(keys: Vec<Key>) -> Option<Self> {
        let mut unique: Vec<Key> = Vec::with_capacity(keys.len().min(MOST_KEYS));
        for key in keys {
            if unique.len() < MOST_KEYS && unique.iter().all(|seen| seen.scancode != key.scancode) {
                unique.push(key);
            }
        }
        unique.sort_by_key(|key| modifier(key.scancode).is_none());
        (!unique.is_empty()).then_some(Self { keys: unique })
    }

    #[cfg(test)]
    pub fn keys(&self) -> &[Key] {
        &self.keys
    }

    /// As settings show it, such as "Ctrl + Shift + M": in a combination a
    /// modifier goes without its side, as either side holds it.
    pub fn name(&self) -> String {
        names(&self.keys)
    }

    /// The shortcut to offer the portal in the XDG shortcuts specification's
    /// words, such as "CTRL+SHIFT+m": modifiers and then one other key. None
    /// when the keys can't be put that way.
    #[cfg(target_os = "linux")]
    fn trigger(&self) -> Option<String> {
        let [modifiers @ .., last] = self.keys.as_slice() else {
            return None;
        };
        let mut trigger = String::new();
        for key in modifiers {
            trigger.push_str(modifier(key.scancode)?.2);
            trigger.push('+');
        }
        trigger.push_str(last.trigger.as_deref()?);
        Some(trigger)
    }
}

fn names(keys: &[Key]) -> String {
    let combination = keys.len() > 1;
    let mut name = String::new();
    for key in keys {
        if !name.is_empty() {
            name.push_str(" + ");
        }
        let sided = key.name.as_str();
        let unsided = sided
            .strip_prefix("Left ")
            .or_else(|| sided.strip_prefix("Right "));
        match unsided {
            Some(unsided) if combination && modifier(key.scancode).is_some() => {
                name.push_str(unsided)
            }
            _ => name.push_str(sided),
        }
    }
    name
}

/// What a keybind does, as Discord's actions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    PushToTalk,
    PushToMute,
    ToggleMute,
    ToggleDeafen,
    /// Switches between push to talk and voice activity.
    ToggleVoiceMode,
    /// Does nothing, as a keybind just added; an action from a later
    /// build reads as this, so it's last.
    #[default]
    #[serde(other)]
    Unassigned,
}

impl Action {
    /// The actions settings offer, in Discord's order.
    pub const OFFERED: [Action; 6] = [
        Action::Unassigned,
        Action::PushToTalk,
        Action::PushToMute,
        Action::ToggleMute,
        Action::ToggleDeafen,
        Action::ToggleVoiceMode,
    ];

    /// Its name, as Discord's settings give it; the portal shows it.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub fn label(self) -> &'static str {
        match self {
            Action::Unassigned => "Unassigned",
            Action::PushToTalk => "Push to Talk (Normal)",
            Action::PushToMute => "Push to Mute",
            Action::ToggleMute => "Toggle Mute",
            Action::ToggleDeafen => "Toggle Deafen",
            Action::ToggleVoiceMode => "Toggle VAD",
        }
    }

    /// What it does, as Discord's settings say under it.
    pub fn description(self) -> &'static str {
        match self {
            Action::Unassigned => {
                "This action doesn't do anything! Please choose one from the drop down."
            }
            Action::PushToTalk => {
                "Hold to temporarily enable your microphone while in Push to Talk mode."
            }
            Action::PushToMute => {
                "Hold to temporarily disable your microphone while in Voice Activity mode."
            }
            Action::ToggleMute => "Toggle your microphone's transmission on and off.",
            Action::ToggleDeafen => {
                "Toggle your speaker's playback on and off. Also disables your microphone while deafened."
            }
            Action::ToggleVoiceMode => {
                "Toggle to switch between Push To Talk and Voice Activity mode."
            }
        }
    }

    /// It lasts while its keys are held, rather than happening once a press.
    fn holds(self) -> bool {
        matches!(self, Action::PushToTalk | Action::PushToMute)
    }

    /// Its place among those that hold.
    fn hold_slot(self) -> Option<usize> {
        match self {
            Action::PushToTalk => Some(0),
            Action::PushToMute => Some(1),
            _ => None,
        }
    }
}

/// A keybind in settings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Binding {
    /// Its own number, which the desktop's shortcut for it is named after,
    /// so the desktop keeps what it allowed when others go.
    pub id: u32,
    #[serde(default)]
    pub action: Action,
    /// None until recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keys: Option<Shortcut>,
}

impl Binding {
    /// Its shortcut's name for the portal.
    pub fn shortcut_id(&self) -> String {
        format!("keybind-{}", self.id)
    }
}

/// A keybind to watch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Watched {
    /// The portal's name for it, which stays the same from run to run.
    pub id: String,
    pub action: Action,
    pub keys: Shortcut,
}

/// The shortcut id of the Voice page's push-to-talk key, as before there
/// were other keybinds, so the desktop keeps what it allowed for it.
pub const TALK_SHORTCUT: &str = "push-to-talk";

/// Maps a GPUI key name (e.g. `"v"`, `"space"`, `"f8"`, `"control"`) to a [`Key`]
/// using Set-1 scan codes on Windows and evdev scan codes on Linux.
pub fn key_from_gpui_name(raw_key: &str) -> Option<Key> {
    let lower = raw_key.to_ascii_lowercase();
    let (scancode, display, trigger_name) = map_gpui_key(&lower)?;
    let _ = &trigger_name;
    // The names on a Mac's keys.
    #[cfg(target_os = "macos")]
    let display = match lower.as_str() {
        "alt" => "Left Option".to_owned(),
        "platform" | "super" => "Left Cmd".to_owned(),
        _ => display,
    };
    Some(Key {
        scancode,
        name: display,
        #[cfg(target_os = "linux")]
        trigger: trigger_name,
        #[cfg(not(target_os = "linux"))]
        trigger: None,
    })
}

fn map_gpui_key(lower: &str) -> Option<(u32, String, Option<String>)> {
    // `(gpui_key, windows_set1, linux_evdev, display_name, xkb_trigger)`
    #[rustfmt::skip]
    const TABLE: &[(&str, u32, u32, &str, &str)] = &[
        ("a", 0x1E, 30, "A", "a"),
        ("b", 0x30, 48, "B", "b"),
        ("c", 0x2E, 46, "C", "c"),
        ("d", 0x20, 32, "D", "d"),
        ("e", 0x12, 18, "E", "e"),
        ("f", 0x21, 33, "F", "f"),
        ("g", 0x22, 34, "G", "g"),
        ("h", 0x23, 35, "H", "h"),
        ("i", 0x17, 23, "I", "i"),
        ("j", 0x24, 36, "J", "j"),
        ("k", 0x25, 37, "K", "k"),
        ("l", 0x26, 38, "L", "l"),
        ("m", 0x32, 50, "M", "m"),
        ("n", 0x31, 49, "N", "n"),
        ("o", 0x18, 24, "O", "o"),
        ("p", 0x19, 25, "P", "p"),
        ("q", 0x10, 16, "Q", "q"),
        ("r", 0x13, 19, "R", "r"),
        ("s", 0x1F, 31, "S", "s"),
        ("t", 0x14, 20, "T", "t"),
        ("u", 0x16, 22, "U", "u"),
        ("v", 0x2F, 47, "V", "v"),
        ("w", 0x11, 17, "W", "w"),
        ("x", 0x2D, 45, "X", "x"),
        ("y", 0x15, 21, "Y", "y"),
        ("z", 0x2C, 44, "Z", "z"),
        ("1", 0x02, 2, "1", "1"),
        ("2", 0x03, 3, "2", "2"),
        ("3", 0x04, 4, "3", "3"),
        ("4", 0x05, 5, "4", "4"),
        ("5", 0x06, 6, "5", "5"),
        ("6", 0x07, 7, "6", "6"),
        ("7", 0x08, 8, "7", "7"),
        ("8", 0x09, 9, "8", "8"),
        ("9", 0x0A, 10, "9", "9"),
        ("0", 0x0B, 11, "0", "0"),
        ("-", 0x0C, 12, "-", "minus"),
        ("=", 0x0D, 13, "=", "equal"),
        ("[", 0x1A, 26, "[", "bracketleft"),
        ("]", 0x1B, 27, "]", "bracketright"),
        ("\\", 0x2B, 43, "\\", "backslash"),
        (";", 0x27, 39, ";", "semicolon"),
        ("'", 0x28, 40, "'", "apostrophe"),
        ("`", 0x29, 41, "`", "grave"),
        (",", 0x33, 51, ",", "comma"),
        (".", 0x34, 52, ".", "period"),
        ("/", 0x35, 53, "/", "slash"),
        ("space", 0x39, 57, "Space", "space"),
        ("enter", 0x1C, 28, "Enter", "Return"),
        ("tab", 0x0F, 15, "Tab", "Tab"),
        ("backspace", 0x0E, 14, "Backspace", "BackSpace"),
        ("capslock", 0x3A, 58, "CapsLock", "Caps_Lock"),
        ("scrolllock", 0x46, 70, "ScrollLock", "Scroll_Lock"),
        ("numlock", 0x45, 69, "NumLock", "Num_Lock"),
        ("insert", 0xE052, 110, "Insert", "Insert"),
        ("delete", 0xE053, 111, "Delete", "Delete"),
        ("home", 0xE047, 102, "Home", "Home"),
        ("end", 0xE04F, 107, "End", "End"),
        ("pageup", 0xE049, 104, "PageUp", "Prior"),
        ("pagedown", 0xE051, 109, "PageDown", "Next"),
        ("up", 0xE048, 103, "Up", "Up"),
        ("down", 0xE050, 108, "Down", "Down"),
        ("left", 0xE04B, 105, "Left", "Left"),
        ("right", 0xE04D, 106, "Right", "Right"),
        ("control", 0x1D, 29, "Left Ctrl", "Control_L"),
        ("ctrl", 0x1D, 29, "Left Ctrl", "Control_L"),
        ("shift", 0x2A, 42, "Left Shift", "Shift_L"),
        ("alt", 0x38, 56, "Left Alt", "Alt_L"),
        ("platform", 0xE05B, 125, "Left Super", "Super_L"),
        ("super", 0xE05B, 125, "Left Super", "Super_L"),
        ("f1", 0x3B, 59, "F1", "F1"),
        ("f2", 0x3C, 60, "F2", "F2"),
        ("f3", 0x3D, 61, "F3", "F3"),
        ("f4", 0x3E, 62, "F4", "F4"),
        ("f5", 0x3F, 63, "F5", "F5"),
        ("f6", 0x40, 64, "F6", "F6"),
        ("f7", 0x41, 65, "F7", "F7"),
        ("f8", 0x42, 66, "F8", "F8"),
        ("f9", 0x43, 67, "F9", "F9"),
        ("f10", 0x44, 68, "F10", "F10"),
        ("f11", 0x57, 87, "F11", "F11"),
        ("f12", 0x58, 88, "F12", "F12"),
    ];
    for &(key, win_scan, linux_scan, display, trig) in TABLE {
        if lower == key {
            let code = if cfg!(windows) { win_scan } else { linux_scan };
            return Some((code, display.to_owned(), Some(trig.to_owned())));
        }
    }
    None
}

/// Records a keybind from the keys pressed while settings record one: each
/// key pressed joins it, and it's done once they're all up again.
#[derive(Default)]
pub struct Recorder {
    keys: Vec<Key>,
    /// Keys down now, of those pressed since recording began.
    down: Vec<u32>,
}

impl Recorder {
    /// A key went down or up; the keybind once every key is up again.
    pub fn key(&mut self, key: Key, pressed: bool) -> Option<Shortcut> {
        if pressed {
            if !self.down.contains(&key.scancode) {
                self.down.push(key.scancode);
            }
            if self.keys.len() < MOST_KEYS && self.keys.iter().all(|k| k.scancode != key.scancode) {
                self.keys.push(key);
            }
            return None;
        }
        // A key held from before recording began coming up changes nothing.
        let at = self.down.iter().position(|&code| code == key.scancode)?;
        self.down.swap_remove(at);
        if self.down.is_empty() {
            self.finish()
        } else {
            None
        }
    }

    /// The keys so far, as settings show them while recording.
    #[allow(dead_code)]
    pub fn shown(&self) -> String {
        let mut keys = self.keys.clone();
        keys.sort_by_key(|key| modifier(key.scancode).is_none());
        names(&keys)
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// The keys pressed so far, as when the window loses the focus while
    /// they're held; none if none were.
    pub fn finish(&mut self) -> Option<Shortcut> {
        self.down.clear();
        Shortcut::new(std::mem::take(&mut self.keys))
    }
}

/// Hears toggling keybinds, from any thread; see [`Action`].
pub type Toggled = Arc<dyn Fn(Action) + Send + Sync>;

/// Does what a keybind says as its keys go down or come up.
#[derive(Clone)]
struct Sink {
    toggled: Toggled,
}

impl Sink {
    fn act(&self, action: Action, down: bool) {
        match action {
            Action::Unassigned => {}
            Action::PushToTalk => hushroom_core::push_to_talk::hold(down),
            Action::PushToMute => hushroom_core::push_to_talk::hold_mute(down),
            toggles if down => (self.toggled)(toggles),
            _ => {}
        }
    }
}

/// While settings record a keybind, keybinds do nothing new.
static PAUSED: AtomicBool = AtomicBool::new(false);

/// Keybinds stop and start doing things, as recording starts and stops.
/// Keybinds held already keep on until their keys come up.
#[allow(dead_code)]
pub fn pause(paused: bool) {
    PAUSED.store(paused, Ordering::Relaxed);
}

/// Which keybinds hold, from keys going down and up. It allocates only when
/// made: each event looks through the few keys bound.
struct Matcher {
    /// The scan codes bound, both sides of a modifier in a combination.
    codes: Vec<u32>,
    held: Vec<bool>,
    bindings: Vec<Compiled>,
    /// How many keybinds hold each holding action; see [`Action::hold_slot`].
    holding: [u8; 2],
}

struct Compiled {
    action: Action,
    /// For each key, its index in `codes`, and its other side's for a
    /// modifier in a combination (the same index otherwise).
    keys: Vec<[usize; 2]>,
    active: bool,
    /// Completed by the key going down now.
    fresh: bool,
}

impl Compiled {
    fn uses(&self, index: usize) -> bool {
        self.keys.iter().any(|key| key.contains(&index))
    }

    fn satisfied(&self, held: &[bool]) -> bool {
        self.keys
            .iter()
            .all(|&[one, other]| held[one] || held[other])
    }

    /// Holds every key `other` holds, and more.
    fn covers(&self, other: &Compiled) -> bool {
        self.keys.len() > other.keys.len() && other.keys.iter().all(|key| self.keys.contains(key))
    }
}

type Out<'a> = &'a mut dyn FnMut(Action, bool);

impl Matcher {
    fn new(watched: &[Watched]) -> Self {
        let mut codes = Vec::new();
        let mut index = |code: u32| match codes.iter().position(|&c| c == code) {
            Some(index) => index,
            None => {
                codes.push(code);
                codes.len() - 1
            }
        };
        let bindings = watched
            .iter()
            .map(|watched| {
                let combination = watched.keys.keys.len() > 1;
                let keys = watched
                    .keys
                    .keys
                    .iter()
                    .map(|key| match modifier(key.scancode).filter(|_| combination) {
                        Some((left, right, _)) => [index(left), index(right)],
                        None => {
                            let one = index(key.scancode);
                            [one, one]
                        }
                    })
                    .collect();
                Compiled {
                    action: watched.action,
                    keys,
                    active: false,
                    fresh: false,
                }
            })
            .collect();
        let held = vec![false; codes.len()];
        Self {
            codes,
            held,
            bindings,
            holding: [0; 2],
        }
    }

    fn position(&self, code: u32) -> Option<usize> {
        self.codes.iter().position(|&c| c == code)
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    fn bound(&self, code: u32) -> bool {
        self.position(code).is_some()
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    fn is_held(&self, code: u32) -> bool {
        self.position(code).is_some_and(|index| self.held[index])
    }

    /// Some keybind holds.
    #[cfg_attr(not(windows), allow(dead_code))]
    fn holding(&self) -> bool {
        self.holding.iter().any(|&count| count > 0)
    }

    /// A key went down or came up. A key going down again before coming up
    /// is a repeat and changes nothing. Among the keybinds a key completes,
    /// one that toggles gives way to one that holds all its keys and more,
    /// as Discord's do.
    fn key(&mut self, code: u32, down: bool, out: Out) {
        let Some(index) = self.position(code) else {
            return;
        };
        if self.held[index] == down {
            return;
        }
        self.held[index] = down;
        if !down {
            for binding in 0..self.bindings.len() {
                let compiled = &self.bindings[binding];
                if compiled.active && compiled.uses(index) && !compiled.satisfied(&self.held) {
                    self.deactivate(binding, out);
                }
            }
            return;
        }
        if PAUSED.load(Ordering::Relaxed) {
            return;
        }
        let mut any = false;
        for compiled in &mut self.bindings {
            compiled.fresh =
                !compiled.active && compiled.uses(index) && compiled.satisfied(&self.held);
            any |= compiled.fresh;
        }
        if !any {
            return;
        }
        for binding in 0..self.bindings.len() {
            let compiled = &self.bindings[binding];
            if !compiled.fresh {
                continue;
            }
            let shadowed = !compiled.action.holds()
                && self
                    .bindings
                    .iter()
                    .any(|other| other.fresh && other.covers(compiled));
            self.activate(binding, !shadowed, out);
        }
    }

    /// The desktop says a keybind went down or came up, as the portal does,
    /// having matched its keys itself.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    fn set(&mut self, binding: usize, down: bool, out: Out) {
        let Some(compiled) = self.bindings.get(binding) else {
            return;
        };
        if down && !compiled.active && !PAUSED.load(Ordering::Relaxed) {
            self.activate(binding, true, out);
        } else if !down && compiled.active {
            self.deactivate(binding, out);
        }
    }

    fn activate(&mut self, binding: usize, fire: bool, out: Out) {
        let compiled = &mut self.bindings[binding];
        compiled.active = true;
        match compiled.action.hold_slot() {
            Some(slot) => {
                self.holding[slot] += 1;
                if self.holding[slot] == 1 {
                    out(compiled.action, true);
                }
            }
            None if fire => out(compiled.action, true),
            None => {}
        }
    }

    fn deactivate(&mut self, binding: usize, out: Out) {
        let compiled = &mut self.bindings[binding];
        compiled.active = false;
        if let Some(slot) = compiled.action.hold_slot() {
            self.holding[slot] -= 1;
            if self.holding[slot] == 0 {
                out(compiled.action, false);
            }
        }
    }

    /// Every key comes up, as when the keys stop coming.
    fn release_all(&mut self, out: Out) {
        self.held.fill(false);
        for binding in 0..self.bindings.len() {
            if self.bindings[binding].active {
                self.deactivate(binding, out);
            }
        }
    }

    /// Lets go of keys held here that `is_down` says are up, as a key-up
    /// that never came; all but `except`.
    #[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
    fn resync(&mut self, except: Option<u32>, is_down: impl Fn(u32) -> bool, out: Out) {
        for index in 0..self.codes.len() {
            let code = self.codes[index];
            if self.held[index] && Some(code) != except && !is_down(code) {
                self.key(code, false, out);
            }
        }
    }
}

/// Where keybinds work.
#[allow(dead_code)]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Reach {
    /// Asking the desktop for them.
    #[default]
    Asking,
    /// In every app, as Hushroom hears every key.
    Everywhere,
    /// In every app, as the desktop runs them: it may give them other keys,
    /// or none until it's asked to allow them; see [`Status::given`].
    Desktop,
    /// Only while Hushroom's window has the focus, for this reason, which
    /// the note goes on from.
    Focused(&'static str),
}

/// Where keybinds work, and what the desktop gave each.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub reach: Reach,
    /// Each keybind's shortcut in the desktop's words, by its id, while the
    /// desktop runs them; empty for one it hasn't allowed yet.
    pub given: HashMap<String, String>,
}

impl Status {
    /// What the Voice page says under the push-to-talk key.
    #[allow(dead_code)]
    pub fn talk_note(&self) -> String {
        match &self.reach {
            Reach::Asking => {
                "Asking your desktop to let Hushroom use the key in every app...".into()
            }
            Reach::Everywhere => "Hold the key in any app to talk.".into(),
            Reach::Desktop => match self.given.get(TALK_SHORTCUT) {
                Some(shortcut) if !shortcut.is_empty() => format!(
                    "Your desktop gave push to talk the shortcut {shortcut}. Hold it in any app to talk; change it in your system's global shortcuts settings."
                ),
                _ => "Your desktop hasn't allowed this shortcut yet. Approve it in your system's global shortcuts settings.".into(),
            },
            Reach::Focused(why) => format!(
                "{why}, so push to talk works only while Hushroom's window is in front."
            ),
        }
    }

    /// What the Keybinds page says above the keybinds.
    pub fn page_note(&self) -> String {
        match &self.reach {
            Reach::Asking => {
                "Asking your desktop to let Hushroom use these keybinds in every app...".into()
            }
            Reach::Everywhere => "Keybinds work in any app.".into(),
            Reach::Desktop => "Your desktop runs these keybinds in every app: it may ask you to allow each, or give one other keys. Change them in your system's global shortcuts settings.".into(),
            Reach::Focused(why) => {
                format!("{why}, so keybinds work only while Hushroom's window is in front.")
            }
        }
    }

    /// What the desktop did with keybind `id`, while it runs them.
    #[allow(dead_code)]
    pub fn given_note(&self, id: &str) -> Option<String> {
        if self.reach != Reach::Desktop {
            return None;
        }
        Some(match self.given.get(id) {
            Some(shortcut) if !shortcut.is_empty() => {
                format!("Your desktop gave it the shortcut {shortcut}.")
            }
            _ => "Your desktop hasn't allowed it yet.".into(),
        })
    }
}

type Report = Arc<dyn Fn(Status) + Send + Sync>;

thread_local! {
    /// On the window's thread: keybinds from its own key events, while
    /// nothing else hears them.
    static FOCUSED: RefCell<Option<(Matcher, Sink)>> = const { RefCell::new(None) };
    /// The scan codes push-to-talk keybinds hold.
    static TALK_CODES: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
    /// The modifiers GPUI last said were held; see [`gpui_modifier_keys`].
    static GPUI_MODIFIERS: std::cell::Cell<[bool; 4]> = const { std::cell::Cell::new([false; 4]) };
}
/// The window's own key events stand in for global keys.
static FOCUSED_ON: AtomicBool = AtomicBool::new(false);
/// The window's latest key press holds a push-to-talk keybind.
static PRESSED_TALK_KEY: AtomicBool = AtomicBool::new(false);

/// Whether the key press being handled is a push-to-talk key, which
/// shouldn't also type into the composer.
#[allow(dead_code)]
pub fn pressed_talk_key() -> bool {
    PRESSED_TALK_KEY.load(Ordering::Relaxed)
}

/// Runs keybinds from GPUI's key events while no global keys work.
pub fn handle_gpui_key(keystroke: &gpui::Keystroke, down: bool) {
    let key = Key::recorded(keystroke);
    if down {
        PRESSED_TALK_KEY.store(
            key.as_ref()
                .is_some_and(|k| TALK_CODES.with_borrow(|codes| codes.contains(&k.scancode))),
            Ordering::Relaxed,
        );
    }
    if !FOCUSED_ON.load(Ordering::Relaxed) {
        return;
    }
    let Some(key) = key else { return };
    FOCUSED.with_borrow_mut(|focused| {
        let Some((matcher, sink)) = focused.as_mut() else {
            return;
        };
        let out = &mut |action, down| sink.act(action, down);
        matcher.key(key.scancode, down, out);
    });
}

/// GPUI's names for the modifiers it reports, as [`key_from_gpui_name`]
/// reads them, in the order of [`held_modifiers`].
const GPUI_MODIFIER_NAMES: [&str; 4] = ["control", "shift", "alt", "platform"];

fn held_modifiers(modifiers: &gpui::Modifiers) -> [bool; 4] {
    [
        modifiers.control,
        modifiers.shift,
        modifiers.alt,
        modifiers.platform,
    ]
}

/// The modifier keys that went down or came up between two of GPUI's
/// reports. GPUI gives a modifier no key event of its own: it says which are
/// held whenever that changes, and not which side, so each is its left key.
fn modifier_changes(before: [bool; 4], now: [bool; 4]) -> Vec<(Key, bool)> {
    GPUI_MODIFIER_NAMES
        .iter()
        .zip(before.into_iter().zip(now))
        .filter(|(_, (was, is))| was != is)
        .filter_map(|(name, (_, is))| Some((key_from_gpui_name(name)?, is)))
        .collect()
}

/// The modifier keys that went down or came up since GPUI last said which
/// are held, for the recorder and [`handle_gpui_modifiers`]. Without them a
/// keybind recorded in the window was its last key alone, and one with a
/// modifier in it never ran from the window's keys.
pub fn gpui_modifier_keys(now: &gpui::Modifiers) -> Vec<(Key, bool)> {
    let now = held_modifiers(now);
    let before = GPUI_MODIFIERS.replace(now);
    modifier_changes(before, now)
}

/// Runs keybinds from GPUI's modifier changes while no global keys work, as
/// [`handle_gpui_key`] does from its key events.
pub fn handle_gpui_modifiers(changes: &[(Key, bool)]) {
    if !FOCUSED_ON.load(Ordering::Relaxed) {
        return;
    }
    FOCUSED.with_borrow_mut(|focused| {
        let Some((matcher, sink)) = focused.as_mut() else {
            return;
        };
        let out = &mut |action, down| sink.act(action, down);
        for (key, down) in changes {
            matcher.key(key.scancode, *down, out);
        }
        // macOS sends no key-up for a key let go while Command is held, so
        // once Command is up the other keys are taken as up too: a held one
        // says so again with its next repeat.
        #[cfg(target_os = "macos")]
        if changes
            .iter()
            .any(|(key, down)| !down && key.scancode == COMMAND)
        {
            matcher.resync(None, |code| modifier(code).is_some(), out);
        }
    });
}

/// The scan code [`key_from_gpui_name`] gives GPUI's "platform" modifier.
#[cfg(target_os = "macos")]
const COMMAND: u32 = 125;

/// Runs mouse side-button keybinds from GPUI while no global keys work.
#[cfg(windows)]
pub fn handle_gpui_mouse(button: gpui::MouseButton, down: bool) {
    if !FOCUSED_ON.load(Ordering::Relaxed) {
        return;
    }
    let Some(key) = Key::mouse(button) else {
        return;
    };
    FOCUSED.with_borrow_mut(|focused| {
        let Some((matcher, sink)) = focused.as_mut() else {
            return;
        };
        let out = &mut |action, down| sink.act(action, down);
        matcher.key(key.scancode, down, out);
    });
}

/// Releases any held focused-window keybinds when the window loses focus.
pub fn handle_window_blur() {
    PRESSED_TALK_KEY.store(false, Ordering::Relaxed);
    GPUI_MODIFIERS.set([false; 4]);
    if !FOCUSED_ON.load(Ordering::Relaxed) {
        return;
    }
    FOCUSED.with_borrow_mut(|focused| {
        if let Some((matcher, sink)) = focused.as_mut() {
            matcher.release_all(&mut |action, down| sink.act(action, down));
        }
    });
}

/// Watches keybinds in every app it can, until dropped.
#[allow(dead_code)]
pub struct Watcher {
    watched: Vec<Watched>,
    status: Arc<Mutex<Status>>,
    #[cfg(target_os = "linux")]
    global: Option<linux::Global>,
    #[cfg(windows)]
    global: Option<windows::Hook>,
}

impl Watcher {
    /// Starts watching `watched`. `toggled` hears toggling keybinds and
    /// `told` where they work whenever that changes, both from any thread.
    /// Call it on the window's thread, whose key events stand in where
    /// nothing else hears keys.
    pub fn start(
        watched: Vec<Watched>,
        runtime: &BackgroundRuntime,
        toggled: Toggled,
        told: impl Fn(Status) + Send + Sync + 'static,
    ) -> Self {
        let sink = Sink { toggled };
        FOCUSED.set(Some((Matcher::new(&watched), sink.clone())));
        TALK_CODES.set(
            watched
                .iter()
                .filter(|watched| watched.action == Action::PushToTalk)
                .flat_map(|watched| watched.keys.keys.iter().map(|key| key.scancode))
                .collect(),
        );
        let status = Arc::new(Mutex::new(Status::default()));
        let shared = status.clone();
        let report: Report = Arc::new(move |now: Status| {
            FOCUSED_ON.store(matches!(now.reach, Reach::Focused(_)), Ordering::Relaxed);
            *shared
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = now.clone();
            told(now);
        });
        tracing::info!(
            keybinds = watched.len(),
            keys = watched
                .iter()
                .map(|watched| format!("{:?} {}", watched.action, watched.keys.name()))
                .collect::<Vec<_>>()
                .join(", "),
            "watching keybinds"
        );
        #[cfg(target_os = "linux")]
        let global = linux::Global::start(&watched, runtime, report, sink);
        #[cfg(windows)]
        let global = {
            let _ = runtime;
            windows::Hook::start(Matcher::new(&watched), sink, report)
        };
        #[cfg(not(any(target_os = "linux", windows)))]
        {
            let _ = (runtime, sink);
            report(Status {
                reach: Reach::Focused("Hushroom can't watch keys in other apps on this system yet"),
                given: HashMap::new(),
            });
        }
        Self {
            watched,
            status,
            #[cfg(any(target_os = "linux", windows))]
            global,
        }
    }

    #[allow(dead_code)]
    pub fn watched(&self) -> &[Watched] {
        &self.watched
    }

    #[allow(dead_code)]
    pub fn status(&self) -> Status {
        self.status
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        // What hears keys stops first, so nothing holds a key after this.
        #[cfg(any(target_os = "linux", windows))]
        drop(self.global.take());
        FOCUSED_ON.store(false, Ordering::Relaxed);
        if let Some((mut matcher, sink)) = FOCUSED.take() {
            matcher.release_all(&mut |action, down| sink.act(action, down));
        }
        TALK_CODES.take();
        PRESSED_TALK_KEY.store(false, Ordering::Relaxed);
        hushroom_core::push_to_talk::hold(false);
        hushroom_core::push_to_talk::hold_mute(false);
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::{
        collections::HashMap,
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
    };

    use anyhow::{Context, Result, anyhow, bail};
    use futures_util::StreamExt;
    use x11rb::{
        connection::Connection as _,
        protocol::{
            Event,
            xinput::{self, ConnectionExt as _},
            xproto::{self, ConnectionExt as _},
        },
        rust_connection::RustConnection,
    };
    use hushroom_core::runtime::{BackgroundRuntime, BackgroundTask};
    use zbus::{
        Connection, MessageStream,
        zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value},
    };

    use super::{Matcher, Reach, Report, Sink, Status, Watched};

    /// Global keybinds on Wayland or X11; stop when dropped.
    pub enum Global {
        Portal { _session: BackgroundTask<()> },
        X11 { _events: X11 },
    }

    /// A shortcut to bind through the portal: its id, what settings call
    /// it, and the keys Hushroom would like for it.
    pub(super) struct Wanted {
        pub id: String,
        pub description: &'static str,
        pub trigger: Option<String>,
    }

    impl Global {
        /// Wayland's desktops grab keys through the portal; X11 lets any
        /// client hear every key.
        pub fn start(
            watched: &[Watched],
            runtime: &BackgroundRuntime,
            report: Report,
            sink: Sink,
        ) -> Option<Self> {
            let wayland =
                std::env::var_os("WAYLAND_DISPLAY").is_some_and(|value| !value.is_empty());
            let matcher = Matcher::new(watched);
            if wayland {
                report(Status::default());
                let wanted = watched
                    .iter()
                    .map(|watched| Wanted {
                        id: watched.id.clone(),
                        description: watched.action.label(),
                        trigger: watched.keys.trigger(),
                    })
                    .collect();
                return Some(Global::Portal {
                    _session: runtime.spawn(async move {
                        let mut matcher = matcher;
                        let error = portal(wanted, &mut matcher, &sink, &report).await;
                        matcher.release_all(&mut |action, down| sink.act(action, down));
                        if let Err(error) = error {
                            tracing::info!(
                                error = format!("{error:#}"),
                                "no global keybinds through the portal"
                            );
                            report(Status {
                                reach: Reach::Focused(
                                    "Your desktop doesn't offer Hushroom global shortcuts",
                                ),
                                given: HashMap::new(),
                            });
                        }
                    }),
                });
            }
            match X11::start(matcher, sink, report.clone()) {
                Ok(x11) => {
                    report(Status {
                        reach: Reach::Everywhere,
                        given: HashMap::new(),
                    });
                    Some(Global::X11 { _events: x11 })
                }
                Err(error) => {
                    tracing::info!(error = format!("{error:#}"), "no global keybinds on X11");
                    report(Status {
                        reach: Reach::Focused("Hushroom couldn't watch keys in other apps"),
                        given: HashMap::new(),
                    });
                    None
                }
            }
        }
    }

    pub(super) const PORTAL: &str = "org.freedesktop.portal.Desktop";
    pub(super) const PATH: &str = "/org/freedesktop/portal/desktop";
    pub(super) const SHORTCUTS: &str = "org.freedesktop.portal.GlobalShortcuts";

    /// Binds the keybinds through the GlobalShortcuts portal and runs them
    /// as the desktop says, until the task is dropped, which ends the
    /// session with the connection.
    pub(super) async fn portal(
        wanted: Vec<Wanted>,
        matcher: &mut Matcher,
        sink: &Sink,
        report: &Report,
    ) -> Result<()> {
        let connection = Connection::session().await?;
        // Names Hushroom to the portal, which outside a sandbox can't tell
        // the app otherwise; older portals don't have it.
        let _ = connection
            .call_method(
                Some(PORTAL),
                PATH,
                Some("org.freedesktop.host.portal.Registry"),
                "Register",
                &(crate::icon::APP_ID, HashMap::<&str, Value>::new()),
            )
            .await;
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender(PORTAL)?
            .build();
        let mut signals = MessageStream::for_match_rule(rule, &connection, Some(16)).await?;
        let sender = connection
            .unique_name()
            .context("no name on the session bus")?
            .trim_start_matches(':')
            .replace('.', "_");
        let token = format!("hushroom_{}", std::process::id());
        let request = |step: &str| format!("{PATH}/request/{sender}/{token}_{step}");

        let options = HashMap::from([
            ("handle_token", Value::from(format!("{token}_session"))),
            ("session_handle_token", Value::from(token.clone())),
        ]);
        connection
            .call_method(
                Some(PORTAL),
                PATH,
                Some(SHORTCUTS),
                "CreateSession",
                &(options,),
            )
            .await?;
        let results = response(&mut signals, &request("session")).await?;
        let session = match results.get("session_handle").map(|value| &**value) {
            Some(Value::Str(handle)) => OwnedObjectPath::try_from(handle.as_str())?,
            Some(Value::ObjectPath(handle)) => handle.clone().into(),
            _ => bail!("the portal gave no session"),
        };

        let shortcuts: Vec<(&str, HashMap<&str, Value>)> = wanted
            .iter()
            .map(|wanted| {
                let mut details = HashMap::from([("description", Value::from(wanted.description))]);
                if let Some(trigger) = &wanted.trigger {
                    details.insert("preferred_trigger", Value::from(trigger.as_str()));
                }
                (wanted.id.as_str(), details)
            })
            .collect();
        let options = HashMap::from([("handle_token", Value::from(format!("{token}_bind")))]);
        connection
            .call_method(
                Some(PORTAL),
                PATH,
                Some(SHORTCUTS),
                "BindShortcuts",
                &(&session, shortcuts, "", options),
            )
            .await?;
        let results = response(&mut signals, &request("bind")).await?;
        report(Status {
            reach: Reach::Desktop,
            given: described(&results),
        });

        while let Some(message) = signals.next().await {
            let message = message?;
            let header = message.header();
            let held = match header.member().map(|member| member.as_str()) {
                Some("Activated") => true,
                Some("Deactivated") => false,
                Some("ShortcutsChanged") => {
                    if let Ok((path, shortcuts)) = message
                        .body()
                        .deserialize::<(ObjectPath, Vec<(String, HashMap<String, OwnedValue>)>)>()
                        && path == *session
                    {
                        report(Status {
                            reach: Reach::Desktop,
                            given: given(&shortcuts),
                        });
                    }
                    continue;
                }
                Some("Closed") if header.path().is_some_and(|path| *path == *session) => {
                    bail!("the desktop closed the shortcuts' session");
                }
                _ => continue,
            };
            if let Ok((path, id, ..)) =
                message
                    .body()
                    .deserialize::<(ObjectPath, &str, u64, HashMap<String, OwnedValue>)>()
                && path == *session
                && let Some(binding) = wanted.iter().position(|wanted| wanted.id == id)
            {
                matcher.set(binding, held, &mut |action, down| sink.act(action, down));
            }
        }
        Err(anyhow!("the session bus closed"))
    }

    /// Waits for the portal's answer to a request, at its object path.
    async fn response(
        signals: &mut MessageStream,
        request: &str,
    ) -> Result<HashMap<String, OwnedValue>> {
        while let Some(message) = signals.next().await {
            let message = message?;
            let header = message.header();
            if header
                .member()
                .is_none_or(|member| member.as_str() != "Response")
                || header.path().is_none_or(|path| path.as_str() != request)
            {
                continue;
            }
            let (code, results) = message
                .body()
                .deserialize::<(u32, HashMap<String, OwnedValue>)>()?;
            return match code {
                0 => Ok(results),
                1 => Err(anyhow!("the shortcuts were declined")),
                _ => Err(anyhow!("the portal failed ({code})")),
            };
        }
        Err(anyhow!("the session bus closed"))
    }

    /// The shortcuts the desktop bound, in its words.
    fn described(results: &HashMap<String, OwnedValue>) -> HashMap<String, String> {
        results
            .get("shortcuts")
            .and_then(|value| {
                Vec::<(String, HashMap<String, OwnedValue>)>::try_from(value.try_clone().ok()?).ok()
            })
            .map(|shortcuts| given(&shortcuts))
            .unwrap_or_default()
    }

    /// Each shortcut's trigger, in the desktop's words; empty for one it
    /// bound to no keys yet.
    fn given(shortcuts: &[(String, HashMap<String, OwnedValue>)]) -> HashMap<String, String> {
        shortcuts
            .iter()
            .map(|(id, details)| {
                let text = match details.get("trigger_description").map(|value| &**value) {
                    Some(Value::Str(text)) => text.to_string(),
                    _ => String::new(),
                };
                (id.clone(), text)
            })
            .collect()
    }

    /// XInput 2's raw key events from the root window, which come whatever
    /// window has the focus and leave the key to it. A thread waits on them.
    pub struct X11 {
        connection: Arc<RustConnection>,
        window: xproto::Window,
        stop: Arc<AtomicBool>,
    }

    impl X11 {
        pub(super) fn start(mut matcher: Matcher, sink: Sink, report: Report) -> Result<Self> {
            let (connection, screen) = x11rb::connect(None)?;
            let root = connection.setup().roots[screen].root;
            let version = connection.xinput_xi_query_version(2, 2)?.reply()?;
            if version.major_version < 2 {
                bail!("the X server has no XInput 2");
            }
            // A window of its own to wake the thread with when stopping.
            let window = connection.generate_id()?;
            connection.create_window(
                0,
                window,
                root,
                0,
                0,
                1,
                1,
                0,
                xproto::WindowClass::INPUT_ONLY,
                0,
                &xproto::CreateWindowAux::new(),
            )?;
            connection.xinput_xi_select_events(
                root,
                &[xinput::EventMask {
                    deviceid: xinput::Device::ALL_MASTER.into(),
                    mask: vec![
                        xinput::XIEventMask::RAW_KEY_PRESS | xinput::XIEventMask::RAW_KEY_RELEASE,
                    ],
                }],
            )?;
            connection.flush()?;
            let connection = Arc::new(connection);
            let stop = Arc::new(AtomicBool::new(false));
            let (waiting, stopped) = (connection.clone(), stop.clone());
            std::thread::Builder::new()
                .name("hushroom-keybinds".into())
                .spawn(move || {
                    let out = &mut |action, down| sink.act(action, down);
                    while !stopped.load(Ordering::Relaxed) {
                        // X11 keycodes are evdev's plus 8.
                        match waiting.wait_for_event() {
                            Ok(Event::XinputRawKeyPress(event)) => {
                                matcher.key(event.detail.saturating_sub(8), true, out);
                            }
                            Ok(Event::XinputRawKeyRelease(event)) => {
                                matcher.key(event.detail.saturating_sub(8), false, out);
                            }
                            Ok(_) => {}
                            Err(error) => {
                                tracing::warn!(%error, "lost the X server's keys");
                                report(Status {
                                    reach: Reach::Focused("Hushroom lost the X server's keys"),
                                    given: HashMap::new(),
                                });
                                break;
                            }
                        }
                    }
                    matcher.release_all(out);
                })?;
            Ok(Self {
                connection,
                window,
                stop,
            })
        }
    }

    impl Drop for X11 {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            let wake =
                xproto::ClientMessageEvent::new(32, self.window, xproto::AtomEnum::NONE, [0u32; 5]);
            let _ =
                self.connection
                    .send_event(false, self.window, xproto::EventMask::NO_EVENT, wake);
            let _ = self.connection.flush();
        }
    }

    #[cfg(test)]
    mod tests {
        use std::{
            sync::Mutex,
            time::{Duration, Instant},
        };

        use super::{
            super::{Action, Key, Shortcut, Toggled},
            *,
        };

        /// Waits up to two seconds for push to talk to be `held` or not.
        fn wait_held(held: bool) {
            let until = Instant::now() + Duration::from_secs(2);
            while hushroom_core::push_to_talk::held() != held {
                assert!(Instant::now() < until, "the key wasn't held: {held}");
                std::thread::sleep(Duration::from_millis(10));
            }
        }

        fn watched(id: &str, action: Action, keys: &[(u32, &str)]) -> Watched {
            Watched {
                id: id.into(),
                action,
                keys: Shortcut::new(
                    keys.iter()
                        .map(|&(scancode, trigger)| Key {
                            scancode,
                            name: trigger.to_uppercase(),
                            trigger: Some(trigger.into()),
                        })
                        .collect(),
                )
                .unwrap(),
            }
        }

        /// A sink that keeps the toggles it hears.
        fn sink() -> (Sink, Arc<Mutex<Vec<Action>>>) {
            let toggles = Arc::new(Mutex::new(Vec::new()));
            let heard = toggles.clone();
            let toggled: Toggled = Arc::new(move |action| heard.lock().unwrap().push(action));
            (Sink { toggled }, toggles)
        }

        /// Pressing the keys in another client runs the keybinds. Needs
        /// `DISPLAY` on a private X server, such as `Xvfb :57`, and `xdotool`,
        /// which types through XTEST as a keyboard would.
        #[test]
        #[ignore = "needs DISPLAY on a private X server and xdotool"]
        fn x11_hears_the_keys_whatever_has_the_focus() {
            let (sink, toggles) = sink();
            let matcher = Matcher::new(&[
                watched("talk", Action::PushToTalk, &[(47, "v")]), // evdev's V
                watched("mute", Action::ToggleMute, &[(29, "Control_L"), (50, "m")]),
            ]);
            let x11 = X11::start(matcher, sink, Arc::new(|_| {})).unwrap();
            let xdotool = |args: &[&str]| {
                let status = std::process::Command::new("xdotool")
                    .args(args)
                    .status()
                    .unwrap();
                assert!(status.success());
            };
            xdotool(&["keydown", "v"]);
            wait_held(true);
            xdotool(&["keyup", "v"]);
            wait_held(false);
            // Another key leaves it alone.
            xdotool(&["key", "b"]);
            std::thread::sleep(Duration::from_millis(100));
            assert!(!hushroom_core::push_to_talk::held());
            // The right Ctrl holds the combination as well as the left.
            xdotool(&["key", "Control_R+m"]);
            xdotool(&["key", "m"]);
            let until = Instant::now() + Duration::from_secs(2);
            while toggles.lock().unwrap().is_empty() {
                assert!(Instant::now() < until, "Ctrl+M didn't toggle");
                std::thread::sleep(Duration::from_millis(10));
            }
            std::thread::sleep(Duration::from_millis(100));
            assert_eq!(*toggles.lock().unwrap(), [Action::ToggleMute], "M alone");
            drop(x11);
        }

        /// A stand-in for xdg-desktop-portal's GlobalShortcuts: it answers
        /// each request with Response on the request's path, binds each
        /// shortcut to what was preferred, and then presses the first.
        struct FakePortal {
            bound: Arc<Mutex<Vec<(String, String)>>>,
        }

        #[zbus::interface(name = "org.freedesktop.portal.GlobalShortcuts")]
        impl FakePortal {
            async fn create_session(
                &self,
                options: HashMap<String, OwnedValue>,
                #[zbus(header)] header: zbus::message::Header<'_>,
                #[zbus(connection)] connection: &Connection,
            ) -> OwnedObjectPath {
                let request = request_path(&header, &options);
                let session = format!("{PATH}/session/test/1");
                let results = HashMap::from([("session_handle", Value::from(session))]);
                respond(connection, &request, results).await;
                request
            }

            async fn bind_shortcuts(
                &self,
                session: OwnedObjectPath,
                shortcuts: Vec<(String, HashMap<String, OwnedValue>)>,
                _parent_window: String,
                options: HashMap<String, OwnedValue>,
                #[zbus(header)] header: zbus::message::Header<'_>,
                #[zbus(connection)] connection: &Connection,
            ) -> OwnedObjectPath {
                let request = request_path(&header, &options);
                let mut bound = Vec::new();
                for (id, details) in &shortcuts {
                    let Some(Value::Str(trigger)) = details.get("preferred_trigger").map(|v| &**v)
                    else {
                        panic!("no preferred trigger for {id}");
                    };
                    self.bound
                        .lock()
                        .unwrap()
                        .push((id.clone(), trigger.to_string()));
                    bound.push((
                        id.clone(),
                        HashMap::from([(
                            "trigger_description".to_owned(),
                            Value::from(trigger.to_uppercase()),
                        )]),
                    ));
                }
                respond(
                    connection,
                    &request,
                    HashMap::from([("shortcuts", Value::from(bound))]),
                )
                .await;
                let connection = connection.clone();
                let (session, id) = (session.clone(), shortcuts[0].0.clone());
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(100));
                    zbus::block_on(press(&connection, &session, &id, "Activated"));
                });
                request
            }
        }

        fn request_path(
            header: &zbus::message::Header<'_>,
            options: &HashMap<String, OwnedValue>,
        ) -> OwnedObjectPath {
            let sender = header
                .sender()
                .unwrap()
                .trim_start_matches(':')
                .replace('.', "_");
            let Some(Value::Str(token)) = options.get("handle_token").map(|v| &**v) else {
                panic!("no handle token");
            };
            OwnedObjectPath::try_from(format!("{PATH}/request/{sender}/{token}")).unwrap()
        }

        async fn respond(
            connection: &Connection,
            request: &OwnedObjectPath,
            results: HashMap<&str, Value<'_>>,
        ) {
            connection
                .emit_signal(
                    None::<()>,
                    request,
                    "org.freedesktop.portal.Request",
                    "Response",
                    &(0u32, results),
                )
                .await
                .unwrap();
        }

        async fn press(connection: &Connection, session: &OwnedObjectPath, id: &str, signal: &str) {
            let options = HashMap::<&str, Value>::new();
            connection
                .emit_signal(
                    None::<()>,
                    PATH,
                    SHORTCUTS,
                    signal,
                    &(session, id, 0u64, options),
                )
                .await
                .unwrap();
        }

        /// The portal's handshake, each keybind's shortcut, and push to talk
        /// and a toggle going down and up. Needs a private session bus, as
        /// `dbus-run-session` gives.
        #[test]
        #[ignore = "needs a private session bus"]
        fn the_portal_binds_the_keybinds_and_runs_them() {
            let bound = Arc::new(Mutex::new(Vec::new()));
            let server = zbus::blocking::connection::Builder::session()
                .unwrap()
                .name(PORTAL)
                .unwrap()
                .serve_at(
                    PATH,
                    FakePortal {
                        bound: bound.clone(),
                    },
                )
                .unwrap()
                .build()
                .unwrap();
            let keybinds = [
                watched(
                    super::super::TALK_SHORTCUT,
                    Action::PushToTalk,
                    &[(47, "v")],
                ),
                watched(
                    "keybind-3",
                    Action::ToggleDeafen,
                    &[(29, "Control_L"), (42, "Shift_L"), (32, "d")],
                ),
            ];
            let told = Arc::new(Mutex::new(Vec::new()));
            let heard = told.clone();
            let report: Report = Arc::new(move |status| heard.lock().unwrap().push(status));
            let (sink, toggles) = sink();
            let wanted = keybinds
                .iter()
                .map(|watched| Wanted {
                    id: watched.id.clone(),
                    description: watched.action.label(),
                    trigger: watched.keys.trigger(),
                })
                .collect();
            let mut matcher = Matcher::new(&keybinds);
            let runtime = BackgroundRuntime::new().unwrap();
            let _task =
                runtime.spawn(async move { portal(wanted, &mut matcher, &sink, &report).await });
            let until = Instant::now() + Duration::from_secs(5);
            while !hushroom_core::push_to_talk::held() {
                assert!(
                    Instant::now() < until,
                    "the shortcut wasn't held: {:?}",
                    told.lock().unwrap()
                );
                std::thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(
                *bound.lock().unwrap(),
                [
                    ("push-to-talk".to_owned(), "v".to_owned()),
                    ("keybind-3".to_owned(), "CTRL+SHIFT+d".to_owned())
                ]
            );
            let status = told.lock().unwrap().last().cloned().unwrap();
            assert_eq!(status.reach, Reach::Desktop);
            assert!(status.talk_note().contains("shortcut V."));
            assert_eq!(
                status.given_note("keybind-3").as_deref(),
                Some("Your desktop gave it the shortcut CTRL+SHIFT+D.")
            );
            let session = OwnedObjectPath::try_from(format!("{PATH}/session/test/1")).unwrap();
            zbus::block_on(press(
                server.inner(),
                &session,
                super::super::TALK_SHORTCUT,
                "Deactivated",
            ));
            wait_held(false);
            zbus::block_on(press(server.inner(), &session, "keybind-3", "Activated"));
            zbus::block_on(press(server.inner(), &session, "keybind-3", "Deactivated"));
            let until = Instant::now() + Duration::from_secs(2);
            while toggles.lock().unwrap().is_empty() {
                assert!(Instant::now() < until, "the toggle wasn't heard");
                std::thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(*toggles.lock().unwrap(), [Action::ToggleDeafen]);
        }
    }
}

#[cfg(windows)]
mod windows {
    use std::{cell::RefCell, collections::HashMap, ptr, sync::mpsc};

    use windows_sys::Win32::{
        Foundation::{LPARAM, LRESULT, WPARAM},
        System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
        UI::{
            Input::KeyboardAndMouse::{
                GetAsyncKeyState, GetKeyboardLayout, MAPVK_VK_TO_VSC_EX, MAPVK_VSC_TO_VK_EX,
                MapVirtualKeyExW, MapVirtualKeyW, VK_XBUTTON1, VK_XBUTTON2,
            },
            WindowsAndMessaging::{
                CallNextHookEx, GetForegroundWindow, GetMessageW, GetWindowThreadProcessId,
                HC_ACTION, KBDLLHOOKSTRUCT, KillTimer, LLKHF_EXTENDED, LLKHF_INJECTED, MSG,
                MSLLHOOKSTRUCT, PostThreadMessageW, SetTimer, SetWindowsHookExW,
                UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN, WM_KEYUP, WM_QUIT,
                WM_SYSKEYDOWN, WM_SYSKEYUP, WM_TIMER, WM_XBUTTONDOWN, WM_XBUTTONUP, XBUTTON1,
                XBUTTON2,
            },
        },
    };

    use super::{MOUSE_4, MOUSE_5, Matcher, Reach, Report, Sink, Status};

    /// How often a held keybind checks that its keys are still down, in ms.
    const CHECK_EVERY: u32 = 250;
    /// Key events logged at debug level, to tell why a key isn't heard.
    const LOGGED: u32 = 32;

    /// The hook thread's keybinds; the hook procedures run on it.
    struct Hooked {
        matcher: Matcher,
        sink: Sink,
        /// The timer checking held keys, while some keybind holds.
        timer: usize,
        /// The virtual key each bound key last went down with, which
        /// Windows keeps the state of.
        seen: Vec<(u32, u32)>,
        /// The virtual keys of the bound keys, to log a key that has one of
        /// them but another scan code.
        virtual_keys: Vec<u32>,
        logged: u32,
    }

    thread_local! {
        static HOOKED: RefCell<Option<Hooked>> = const { RefCell::new(None) };
    }

    /// Low-level keyboard and mouse hooks on a thread of their own, which see
    /// every input event, releases included, and pass each on. Removed when
    /// dropped.
    pub struct Hook {
        thread: u32,
    }

    impl Hook {
        pub(super) fn start(matcher: Matcher, sink: Sink, report: Report) -> Option<Self> {
            let mouse = |code: &u32| matches!(*code, MOUSE_4 | MOUSE_5);
            let (keys, buttons) = (
                matcher.codes.iter().any(|code| !mouse(code)),
                matcher.codes.iter().any(mouse),
            );
            let virtual_keys = matcher
                .codes
                .iter()
                .filter(|code| !mouse(code))
                // SAFETY: MapVirtualKeyW only reads its arguments.
                .map(|&code| unsafe { MapVirtualKeyW(code, MAPVK_VSC_TO_VK_EX) })
                .filter(|&virtual_key| virtual_key != 0)
                .collect();
            let (started, thread) = mpsc::sync_channel(1);
            let spawned = std::thread::Builder::new()
                .name("hushroom-keybinds".into())
                .spawn(move || {
                    HOOKED.set(Some(Hooked {
                        matcher,
                        sink,
                        timer: 0,
                        seen: Vec::new(),
                        virtual_keys,
                        logged: 0,
                    }));
                    // SAFETY: the hook procedures below only read the event
                    // Windows hands them; the message loop runs on this
                    // thread, which the hooks need, until WM_QUIT.
                    unsafe {
                        let module = GetModuleHandleW(ptr::null());
                        let keyboard = if keys {
                            SetWindowsHookExW(WH_KEYBOARD_LL, Some(proc), module, 0)
                        } else {
                            ptr::null_mut()
                        };
                        let mouse = if buttons {
                            SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), module, 0)
                        } else {
                            ptr::null_mut()
                        };
                        if (keys && keyboard.is_null()) || (buttons && mouse.is_null()) {
                            for hook in [keyboard, mouse] {
                                if !hook.is_null() {
                                    UnhookWindowsHookEx(hook);
                                }
                            }
                            let _ = started.send(None);
                            return;
                        }
                        let _ = started.send(Some(GetCurrentThreadId()));
                        let mut message: MSG = std::mem::zeroed();
                        while GetMessageW(&mut message, ptr::null_mut(), 0, 0) > 0 {
                            if message.message == WM_TIMER {
                                check_held();
                            }
                        }
                        for hook in [keyboard, mouse] {
                            if !hook.is_null() {
                                UnhookWindowsHookEx(hook);
                            }
                        }
                    }
                    if let Some(mut hooked) = HOOKED.take() {
                        let sink = hooked.sink.clone();
                        hooked
                            .matcher
                            .release_all(&mut |action, down| sink.act(action, down));
                    }
                });
            let thread = spawned.ok().and_then(|_| thread.recv().ok().flatten());
            match thread {
                Some(thread) => {
                    tracing::info!(keys, buttons, "keybind hooks installed");
                    report(Status {
                        reach: Reach::Everywhere,
                        given: HashMap::new(),
                    });
                    Some(Self { thread })
                }
                None => {
                    tracing::warn!("Windows didn't install the keybind hooks");
                    report(Status {
                        reach: Reach::Focused(
                            "Windows didn't let Hushroom watch keys in other apps",
                        ),
                        given: HashMap::new(),
                    });
                    None
                }
            }
        }
    }

    impl Drop for Hook {
        fn drop(&mut self) {
            // SAFETY: posting to a thread id is harmless if it has ended.
            unsafe {
                PostThreadMessageW(self.thread, WM_QUIT, 0, 0);
            }
        }
    }

    /// Converts a low-level hook scan code / virtual key into Set-1 scan code
    /// matching our recorded keys (`0xE000` flag for extended keys). Returns
    /// `None` for synthetic events such as Left Ctrl emitted for AltGr.
    fn code(key: &KBDLLHOOKSTRUCT) -> Option<u32> {
        if key.scanCode > 0xFF {
            return None;
        }
        let scancode = if key.scanCode == 0 {
            // SAFETY: these only read the foreground window's thread's
            // layout and map a key with it.
            unsafe {
                let thread = GetWindowThreadProcessId(GetForegroundWindow(), ptr::null_mut());
                MapVirtualKeyExW(key.vkCode, MAPVK_VK_TO_VSC_EX, GetKeyboardLayout(thread))
            }
        } else if key.flags & LLKHF_EXTENDED != 0 {
            key.scanCode | 0xE000
        } else {
            key.scanCode
        };
        (scancode != 0).then_some(scancode)
    }

    /// Whether Windows has `code` down now, by the virtual key it last went
    /// down with; true for a key that never did, which can't be told.
    fn key_down(seen: &[(u32, u32)], code: u32) -> bool {
        let virtual_key = match code {
            MOUSE_4 => u32::from(VK_XBUTTON1),
            MOUSE_5 => u32::from(VK_XBUTTON2),
            _ => match seen.iter().find(|&&(seen, _)| seen == code) {
                Some(&(_, virtual_key)) => virtual_key,
                None => return true,
            },
        };
        // SAFETY: GetAsyncKeyState only reads the key's state.
        unsafe { GetAsyncKeyState(virtual_key as i32) as u16 & 0x8000 != 0 }
    }

    /// A bound key went down or came up, on the hook thread, with the
    /// virtual key Windows sent for it.
    fn event(code: u32, down: bool, virtual_key: Option<u32>) {
        HOOKED.with_borrow_mut(|hooked| {
            let Some(Hooked {
                matcher,
                sink,
                timer,
                seen,
                ..
            }) = hooked.as_mut()
            else {
                return;
            };
            let out = &mut |action, down| sink.act(action, down);
            if down {
                // The hook runs before Windows notes the key down, so a key
                // held here that Windows has up lost its key-up, as when the
                // secure desktop took the keys; a repeat's reads down.
                if matcher.is_held(code) && !key_down(seen, code) {
                    matcher.key(code, false, out);
                }
                if let Some(virtual_key) = virtual_key {
                    match seen.iter_mut().find(|(seen, _)| *seen == code) {
                        Some(entry) => entry.1 = virtual_key,
                        None => seen.push((code, virtual_key)),
                    }
                }
                // The other keys of a combination, likewise.
                matcher.resync(Some(code), |code| key_down(seen, code), out);
            }
            matcher.key(code, down, out);
            timing(matcher, timer);
        });
    }

    /// Checks the timer runs while some keybind holds, and only then.
    fn timing(matcher: &Matcher, timer: &mut usize) {
        // SAFETY: a thread timer, without a window or callback; WM_TIMER
        // comes to this thread's message loop.
        unsafe {
            if matcher.holding() && *timer == 0 {
                *timer = SetTimer(ptr::null_mut(), 0, CHECK_EVERY, None);
            } else if !matcher.holding() && *timer != 0 {
                KillTimer(ptr::null_mut(), *timer);
                *timer = 0;
            }
        }
    }

    /// Lets a held keybind go once Windows says its key is up, as when the
    /// key-up went to the secure desktop or a program run as administrator.
    fn check_held() {
        HOOKED.with_borrow_mut(|hooked| {
            let Some(Hooked {
                matcher,
                sink,
                timer,
                seen,
                ..
            }) = hooked.as_mut()
            else {
                return;
            };
            matcher.resync(None, |code| key_down(seen, code), &mut |action, down| {
                sink.act(action, down)
            });
            timing(matcher, timer);
        });
    }

    /// Logs a few key events at debug level that might be a bound key: a
    /// scan code of 0, or a bound key's virtual key with another scan code.
    /// Keys bound to nothing else go unlogged.
    fn log(key: &KBDLLHOOKSTRUCT, code: Option<u32>) {
        HOOKED.with_borrow_mut(|hooked| {
            let Some(hooked) = hooked.as_mut() else {
                return;
            };
            let suspect = key.scanCode == 0 || hooked.virtual_keys.contains(&key.vkCode);
            if hooked.logged >= LOGGED || !suspect || !tracing::enabled!(tracing::Level::DEBUG) {
                return;
            }
            hooked.logged += 1;
            tracing::debug!(
                scan = key.scanCode,
                virtual_key = key.vkCode,
                flags = key.flags,
                injected = key.flags & LLKHF_INJECTED != 0,
                ?code,
                "keybind hook heard a key"
            );
        });
    }

    /// Notes bound keys going down or up, and passes every key on.
    pub(super) unsafe extern "system" fn proc(
        code: i32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if code == HC_ACTION as i32 {
            // SAFETY: for HC_ACTION, lparam points at the key's details.
            let key = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
            let down = match wparam as u32 {
                WM_KEYDOWN | WM_SYSKEYDOWN => Some(true),
                WM_KEYUP | WM_SYSKEYUP => Some(false),
                _ => None,
            };
            if let Some(down) = down {
                let scancode = self::code(key);
                let bound = scancode.is_some_and(|scancode| {
                    HOOKED.with_borrow(|hooked| {
                        hooked
                            .as_ref()
                            .is_some_and(|hooked| hooked.matcher.bound(scancode))
                    })
                });
                if down && !bound {
                    log(key, scancode);
                }
                if let (Some(scancode), true) = (scancode, bound) {
                    event(scancode, down, Some(key.vkCode));
                }
            }
        }
        // SAFETY: the next hook gets the event as it came.
        unsafe { CallNextHookEx(ptr::null_mut(), code, wparam, lparam) }
    }

    /// Notes bound side buttons going down or up, and passes every mouse
    /// event on. XBUTTON1 is Mouse 4 (Back); XBUTTON2 is Mouse 5 (Forward).
    pub(super) unsafe extern "system" fn mouse_proc(
        code: i32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if code == HC_ACTION as i32 {
            // SAFETY: for HC_ACTION, lparam points at the mouse event's details.
            let mouse = unsafe { &*(lparam as *const MSLLHOOKSTRUCT) };
            let button = match (mouse.mouseData >> 16) as u16 {
                XBUTTON1 => Some(MOUSE_4),
                XBUTTON2 => Some(MOUSE_5),
                _ => None,
            };
            let down = match wparam as u32 {
                WM_XBUTTONDOWN => Some(true),
                WM_XBUTTONUP => Some(false),
                _ => None,
            };
            if let (Some(button), Some(down)) = (button, down) {
                event(button, down, None);
            }
        }
        // SAFETY: the next hook gets the event as it came.
        unsafe { CallNextHookEx(ptr::null_mut(), code, wparam, lparam) }
    }

    /// Only for the tests, which run the hook procedures on their own
    /// thread.
    #[cfg(test)]
    fn hooked_here(matcher: Matcher, sink: Sink) {
        HOOKED.set(Some(Hooked {
            matcher,
            sink,
            timer: 0,
            seen: Vec::new(),
            virtual_keys: Vec::new(),
            logged: 0,
        }));
    }

    #[cfg(test)]
    mod tests {
        use std::{
            sync::{Arc, Mutex},
            time::{Duration, Instant},
        };

        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
            INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP,
            KEYEVENTF_SCANCODE, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT, SendInput,
        };

        use super::{
            super::{Action, Key, Shortcut, Toggled, Watched},
            *,
        };

        /// The hook tests share the microphone's held state.
        static TALK_STATE: Mutex<()> = Mutex::new(());

        fn watched(action: Action, codes: &[u32]) -> Watched {
            Watched {
                id: String::new(),
                action,
                keys: Shortcut::new(
                    codes
                        .iter()
                        .map(|&scancode| Key {
                            scancode,
                            name: format!("{scancode:#x}"),
                            trigger: None,
                        })
                        .collect(),
                )
                .unwrap(),
            }
        }

        fn sink() -> (Sink, Arc<Mutex<Vec<Action>>>) {
            let toggles = Arc::new(Mutex::new(Vec::new()));
            let heard = toggles.clone();
            let toggled: Toggled = Arc::new(move |action| heard.lock().unwrap().push(action));
            (Sink { toggled }, toggles)
        }

        /// Types a key by its scan code, as a keyboard would.
        fn send(scancode: u16, up: bool) {
            let input = INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: 0,
                        wScan: scancode,
                        dwFlags: KEYEVENTF_SCANCODE | if up { KEYEVENTF_KEYUP } else { 0 },
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            };
            // SAFETY: one input, of the size Windows expects.
            let sent = unsafe { SendInput(1, &input, size_of::<INPUT>() as i32) };
            assert_eq!(sent, 1);
        }

        /// Clicks a side button, as a mouse would.
        fn send_mouse(button: u16, up: bool) {
            let input = INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dx: 0,
                        dy: 0,
                        mouseData: u32::from(button),
                        dwFlags: if up {
                            MOUSEEVENTF_XUP
                        } else {
                            MOUSEEVENTF_XDOWN
                        },
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            };
            // SAFETY: one input, of the size Windows expects.
            let sent = unsafe { SendInput(1, &input, size_of::<INPUT>() as i32) };
            assert_eq!(sent, 1);
        }

        fn wait_held(held: bool) {
            let until = Instant::now() + Duration::from_secs(2);
            while hushroom_core::push_to_talk::held() != held {
                assert!(Instant::now() < until, "the key wasn't held: {held}");
                std::thread::sleep(Duration::from_millis(10));
            }
        }

        /// Hands the keyboard hook a key, as Windows would.
        fn key(message: u32, scan: u32, virtual_key: u32, flags: u32) {
            let details = KBDLLHOOKSTRUCT {
                vkCode: virtual_key,
                scanCode: scan,
                flags,
                ..Default::default()
            };
            // SAFETY: details has the shape a keyboard hook's lparam points at.
            unsafe {
                proc(
                    HC_ACTION as i32,
                    message as usize,
                    &details as *const KBDLLHOOKSTRUCT as LPARAM,
                );
            }
        }

        #[test]
        fn the_window_records_mouse_4_and_5() {
            use gpui::{MouseButton, NavigationDirection};

            for (button, name, scancode) in [
                (
                    MouseButton::Navigate(NavigationDirection::Back),
                    "Mouse 4",
                    MOUSE_4,
                ),
                (
                    MouseButton::Navigate(NavigationDirection::Forward),
                    "Mouse 5",
                    MOUSE_5,
                ),
            ] {
                let key = Key::mouse(button).expect("a side button should be recordable");
                assert_eq!(key.scancode, scancode);
                assert_eq!(key.name, name);
                assert_eq!(key.trigger, None);
            }
            assert!(
                Key::mouse(MouseButton::Left).is_none(),
                "ordinary buttons keep their usual meaning"
            );
        }

        /// A key with a scan code of 0, as keyboard software sends, is the
        /// key its virtual key names; issues #78 and #182.
        #[test]
        fn a_key_without_a_scan_code_is_known_by_its_virtual_key() {
            let _talk = TALK_STATE
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            hooked_here(
                Matcher::new(&[watched(Action::PushToTalk, &[0x2F])]),
                sink().0,
            ); // V
            hushroom_core::push_to_talk::hold(false);
            key(WM_KEYDOWN, 0, 0x56, LLKHF_INJECTED); // VK_V
            assert!(hushroom_core::push_to_talk::held());
            key(WM_KEYUP, 0, 0x56, LLKHF_INJECTED);
            assert!(!hushroom_core::push_to_talk::held());
            // The made-up Left Ctrl of AltGr holds nothing.
            hooked_here(
                Matcher::new(&[watched(Action::PushToTalk, &[0x1D])]),
                sink().0,
            );
            key(WM_KEYDOWN, 0x21D, 0xA2, 0);
            assert!(!hushroom_core::push_to_talk::held());
            HOOKED.take();
        }

        #[test]
        fn an_extended_key_is_its_own() {
            let _talk = TALK_STATE
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            hooked_here(
                Matcher::new(&[watched(Action::PushToTalk, &[0xE01D])]),
                sink().0,
            ); // Right Ctrl
            hushroom_core::push_to_talk::hold(false);
            key(WM_KEYDOWN, 0x1D, 0xA2, 0);
            assert!(!hushroom_core::push_to_talk::held(), "Left Ctrl");
            key(WM_KEYUP, 0x1D, 0xA2, 0);
            key(WM_KEYDOWN, 0x1D, 0xA3, LLKHF_EXTENDED);
            assert!(hushroom_core::push_to_talk::held());
            key(WM_KEYUP, 0x1D, 0xA3, LLKHF_EXTENDED);
            assert!(!hushroom_core::push_to_talk::held());
            HOOKED.take();
        }

        #[test]
        fn the_mouse_hook_hears_the_bound_side_button_go_down_and_up() {
            let _talk = TALK_STATE
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            fn event(message: u32, button: u16) {
                let details = MSLLHOOKSTRUCT {
                    mouseData: u32::from(button) << 16,
                    ..Default::default()
                };
                // SAFETY: details has the shape a mouse hook's lparam points at.
                unsafe {
                    mouse_proc(
                        HC_ACTION as i32,
                        message as usize,
                        &details as *const MSLLHOOKSTRUCT as LPARAM,
                    );
                }
            }

            hushroom_core::push_to_talk::hold(false);
            hooked_here(
                Matcher::new(&[watched(Action::PushToTalk, &[MOUSE_4])]),
                sink().0,
            );
            event(WM_XBUTTONDOWN, XBUTTON2);
            assert!(!hushroom_core::push_to_talk::held());
            event(WM_XBUTTONDOWN, XBUTTON1);
            assert!(hushroom_core::push_to_talk::held());
            event(WM_XBUTTONUP, XBUTTON2);
            assert!(hushroom_core::push_to_talk::held());
            event(WM_XBUTTONUP, XBUTTON1);
            assert!(!hushroom_core::push_to_talk::held());

            hooked_here(
                Matcher::new(&[watched(Action::PushToTalk, &[MOUSE_5])]),
                sink().0,
            );
            event(WM_XBUTTONDOWN, XBUTTON2);
            assert!(hushroom_core::push_to_talk::held());
            event(WM_XBUTTONUP, XBUTTON2);
            assert!(!hushroom_core::push_to_talk::held());
            HOOKED.take();
        }

        /// The installed mouse hook hears Mouse 4 anywhere, down and up. Run it
        /// alone, on a desktop, or under Wine with an X server.
        #[test]
        #[ignore = "clicks the desktop's side buttons"]
        fn the_installed_mouse_hook_hears_mouse_4_go_down_and_up() {
            let _talk = TALK_STATE
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let hook = Hook::start(
                Matcher::new(&[watched(Action::PushToTalk, &[MOUSE_4])]),
                sink().0,
                Arc::new(|_| {}),
            )
            .expect("no hook");
            send_mouse(XBUTTON1, false);
            wait_held(true);
            send_mouse(XBUTTON1, true);
            wait_held(false);
            send_mouse(XBUTTON2, false);
            send_mouse(XBUTTON2, true);
            std::thread::sleep(Duration::from_millis(100));
            assert!(!hushroom_core::push_to_talk::held());
            drop(hook);
        }

        /// The hook hears the keys typed anywhere, down and up, and a
        /// combination toggles once. Run it alone, on a desktop, or under
        /// Wine with an X server.
        #[test]
        #[ignore = "types into the desktop"]
        fn the_hook_hears_the_keys_go_down_and_up() {
            let _talk = TALK_STATE
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let (sink, toggles) = sink();
            let hook = Hook::start(
                Matcher::new(&[
                    watched(Action::PushToTalk, &[0x2F]),       // V
                    watched(Action::ToggleMute, &[0x1D, 0x32]), // Ctrl+M
                ]),
                sink,
                Arc::new(|_| {}),
            )
            .expect("no hook");
            send(0x2F, false);
            wait_held(true);
            send(0x2F, true);
            wait_held(false);
            send(0x30, false); // B
            send(0x30, true);
            std::thread::sleep(Duration::from_millis(100));
            assert!(!hushroom_core::push_to_talk::held());
            send(0x1D, false);
            send(0x32, false);
            send(0x32, false); // a repeat
            send(0x32, true);
            send(0x1D, true);
            let until = Instant::now() + Duration::from_secs(2);
            while toggles.lock().unwrap().is_empty() {
                assert!(Instant::now() < until, "Ctrl+M didn't toggle");
                std::thread::sleep(Duration::from_millis(10));
            }
            std::thread::sleep(Duration::from_millis(100));
            assert_eq!(*toggles.lock().unwrap(), [Action::ToggleMute]);
            drop(hook);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(scancode: u32, name: &str) -> Key {
        Key {
            scancode,
            name: name.into(),
            trigger: Some(name.to_lowercase()),
        }
    }

    fn watched(action: Action, keys: &[u32]) -> Watched {
        Watched {
            id: String::new(),
            action,
            keys: Shortcut::new(
                keys.iter()
                    .map(|&code| key(code, &format!("{code}")))
                    .collect(),
            )
            .unwrap(),
        }
    }

    /// Runs `events` (code, down) through keybinds and returns what they did.
    fn run(watched: &[Watched], events: &[(u32, bool)]) -> Vec<(Action, bool)> {
        let mut matcher = Matcher::new(watched);
        let mut done = Vec::new();
        for &(code, down) in events {
            matcher.key(code, down, &mut |action, down| done.push((action, down)));
        }
        done
    }

    const V: u32 = 47;
    const M: u32 = 50;
    const D: u32 = 32;
    #[cfg(target_os = "linux")]
    const LEFT_CTRL: u32 = 29;
    #[cfg(target_os = "linux")]
    const RIGHT_CTRL: u32 = 97;
    #[cfg(target_os = "linux")]
    const SHIFT: u32 = 42;
    #[cfg(windows)]
    const LEFT_CTRL: u32 = 0x1D;
    #[cfg(windows)]
    const RIGHT_CTRL: u32 = 0xE01D;
    #[cfg(windows)]
    const SHIFT: u32 = 0x2A;

    #[test]
    fn gpui_modifier_reports_become_key_events() {
        let none = [false; 4];
        let ctrl_shift = [true, true, false, false];
        let downs = modifier_changes(none, ctrl_shift);
        assert_eq!(downs.len(), 2);
        assert!(downs.iter().all(|(key, down)| *down && modifier(key.scancode).is_some()));
        assert!(modifier_changes(ctrl_shift, ctrl_shift).is_empty());
        let ups = modifier_changes(ctrl_shift, [false, true, false, false]);
        assert_eq!(ups.len(), 1);
        assert_eq!((ups[0].0.scancode, ups[0].1), (downs[0].0.scancode, false));
    }

    #[test]
    fn a_combination_records_and_runs_from_gpui_modifier_reports() {
        let m = key_from_gpui_name("m").unwrap();
        let mut recorder = Recorder::default();
        let held = modifier_changes([false; 4], [true, true, false, false]);
        for (key, down) in held.clone() {
            assert_eq!(recorder.key(key, down), None);
        }
        assert_eq!(recorder.key(m.clone(), true), None);
        assert_eq!(recorder.key(m.clone(), false), None);
        let mut recorded = None;
        for (key, down) in modifier_changes([true, true, false, false], [false; 4]) {
            recorded = recorder.key(key, down).or(recorded);
        }
        let shortcut = recorded.expect("done once every key is up");
        assert_eq!(shortcut.keys().len(), 3);
        assert_eq!(shortcut.keys()[2], m, "modifiers first");
        assert!(shortcut.name().ends_with(" + M"));
        assert!(!shortcut.name().contains("Left"), "{}", shortcut.name());

        let bound = [Watched {
            id: String::new(),
            action: Action::ToggleMute,
            keys: shortcut,
        }];
        let mut events: Vec<(u32, bool)> =
            held.iter().map(|(key, down)| (key.scancode, *down)).collect();
        assert!(run(&bound, &[(m.scancode, true)]).is_empty(), "not M alone");
        events.push((m.scancode, true));
        assert_eq!(run(&bound, &events), [(Action::ToggleMute, true)]);
    }

    /// As when macOS sends no key-up for a key let go while Command is held.
    #[test]
    fn a_recording_ends_at_its_keys_so_far() {
        let mut recorder = Recorder::default();
        for (key, down) in modifier_changes([false; 4], [false, false, false, true]) {
            recorder.key(key, down);
        }
        recorder.key(key_from_gpui_name("m").unwrap(), true);
        for (key, down) in modifier_changes([false, false, false, true], [false; 4]) {
            assert_eq!(recorder.key(key, down), None, "M never came up");
        }
        assert!(!recorder.is_empty());
        assert_eq!(recorder.finish().unwrap().keys().len(), 2);
    }

    #[test]
    fn a_key_holds_while_down_and_repeats_change_nothing() {
        let done = run(
            &[watched(Action::PushToTalk, &[V])],
            &[
                (V, true),
                (V, true),
                (M, true),
                (M, false),
                (V, false),
                (V, false),
            ],
        );
        assert_eq!(
            done,
            [(Action::PushToTalk, true), (Action::PushToTalk, false)]
        );
    }

    #[test]
    fn a_toggle_happens_once_a_press() {
        let done = run(
            &[watched(Action::ToggleMute, &[M])],
            &[(M, true), (M, true), (M, false), (M, true)],
        );
        assert_eq!(
            done,
            [(Action::ToggleMute, true), (Action::ToggleMute, true)]
        );
    }

    #[test]
    #[cfg(any(target_os = "linux", windows))]
    fn a_combination_needs_its_keys_held_together_and_either_ctrl() {
        let keybinds = [watched(Action::ToggleMute, &[LEFT_CTRL, M])];
        assert_eq!(run(&keybinds, &[(M, true), (M, false)]), []);
        assert_eq!(
            run(&keybinds, &[(M, true), (LEFT_CTRL, true)]),
            [(Action::ToggleMute, true)],
            "in either order"
        );
        assert_eq!(
            run(&keybinds, &[(RIGHT_CTRL, true), (M, true)]),
            [(Action::ToggleMute, true)]
        );
        // A key alone is its side only.
        let right = [watched(Action::PushToTalk, &[RIGHT_CTRL])];
        assert_eq!(run(&right, &[(LEFT_CTRL, true)]), []);
    }

    #[test]
    #[cfg(any(target_os = "linux", windows))]
    fn push_to_talk_holds_while_other_keys_go_down_too() {
        // Talking while moving in a game: other keys don't stop it, and a
        // combination holds while its keys do.
        let done = run(
            &[watched(Action::PushToTalk, &[LEFT_CTRL, V])],
            &[
                (LEFT_CTRL, true),
                (V, true),
                (M, true),
                (D, true),
                (M, false),
                (LEFT_CTRL, false),
                (V, false),
            ],
        );
        assert_eq!(
            done,
            [(Action::PushToTalk, true), (Action::PushToTalk, false)]
        );
    }

    #[test]
    #[cfg(any(target_os = "linux", windows))]
    fn a_shorter_toggle_gives_way_to_a_longer_one_its_keys_complete() {
        let keybinds = [
            watched(Action::ToggleMute, &[LEFT_CTRL, D]),
            watched(Action::ToggleDeafen, &[LEFT_CTRL, SHIFT, D]),
            watched(Action::PushToTalk, &[D]),
        ];
        assert_eq!(
            run(&keybinds, &[(LEFT_CTRL, true), (SHIFT, true), (D, true)]),
            [(Action::ToggleDeafen, true), (Action::PushToTalk, true)],
            "a holding keybind still holds"
        );
        assert_eq!(
            run(&keybinds, &[(LEFT_CTRL, true), (D, true)]),
            [(Action::ToggleMute, true), (Action::PushToTalk, true)]
        );
    }

    #[test]
    fn two_push_to_talk_keybinds_hold_until_both_are_up() {
        let done = run(
            &[
                watched(Action::PushToTalk, &[V]),
                watched(Action::PushToTalk, &[M]),
            ],
            &[(V, true), (M, true), (V, false), (M, false)],
        );
        assert_eq!(
            done,
            [(Action::PushToTalk, true), (Action::PushToTalk, false)]
        );
    }

    #[test]
    fn letting_everything_go_ends_what_holds() {
        let mut matcher = Matcher::new(&[
            watched(Action::PushToTalk, &[V]),
            watched(Action::PushToMute, &[M]),
        ]);
        let mut done = Vec::new();
        let mut out = |action, down| done.push((action, down));
        matcher.key(V, true, &mut out);
        matcher.key(M, true, &mut out);
        matcher.release_all(&mut out);
        matcher.key(V, true, &mut out);
        assert_eq!(
            done,
            [
                (Action::PushToTalk, true),
                (Action::PushToMute, true),
                (Action::PushToTalk, false),
                (Action::PushToMute, false),
                (Action::PushToTalk, true),
            ]
        );
    }

    #[test]
    fn a_key_up_that_never_came_is_found() {
        let mut matcher = Matcher::new(&[watched(Action::PushToTalk, &[V])]);
        let mut done = Vec::new();
        let mut out = |action, down| done.push((action, down));
        matcher.key(V, true, &mut out);
        matcher.resync(None, |_| true, &mut out);
        matcher.resync(Some(V), |_| false, &mut out);
        assert!(matcher.holding());
        matcher.resync(None, |_| false, &mut out);
        assert!(!matcher.holding());
        assert_eq!(
            done,
            [(Action::PushToTalk, true), (Action::PushToTalk, false)]
        );
    }

    #[test]
    fn the_desktop_runs_keybinds_by_name() {
        let mut matcher = Matcher::new(&[
            watched(Action::PushToTalk, &[V]),
            watched(Action::ToggleDeafen, &[D]),
        ]);
        let mut done = Vec::new();
        let mut out = |action, down| done.push((action, down));
        matcher.set(0, true, &mut out);
        matcher.set(0, true, &mut out);
        matcher.set(1, true, &mut out);
        matcher.set(1, false, &mut out);
        matcher.set(0, false, &mut out);
        matcher.set(7, true, &mut out);
        assert_eq!(
            done,
            [
                (Action::PushToTalk, true),
                (Action::ToggleDeafen, true),
                (Action::PushToTalk, false),
            ]
        );
    }

    #[test]
    fn recording_takes_the_keys_held_together_once_they_come_up() {
        let mut recorder = Recorder::default();
        // A key held from before recording began coming up changes nothing.
        assert_eq!(recorder.key(key(28, "Enter"), false), None);
        assert_eq!(recorder.key(key(M, "M"), true), None);
        #[cfg(any(target_os = "linux", windows))]
        {
            assert_eq!(recorder.key(key(LEFT_CTRL, "Left Ctrl"), true), None);
            assert_eq!(recorder.key(key(M, "M"), true), None, "a repeat");
            assert_eq!(recorder.shown(), "Ctrl + M", "either side holds it");
            assert_eq!(recorder.key(key(M, "M"), false), None);
            let shortcut = recorder.key(key(LEFT_CTRL, "Left Ctrl"), false).unwrap();
            assert_eq!(shortcut.name(), "Ctrl + M", "modifiers first");
            let alone = Shortcut::new(vec![key(LEFT_CTRL, "Left Ctrl")]).unwrap();
            assert_eq!(alone.name(), "Left Ctrl", "a key alone is its side");
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        assert!(recorder.key(key(M, "M"), false).is_some());
        assert!(recorder.is_empty());
    }

    #[test]
    fn recording_keeps_four_keys_at_most() {
        let mut recorder = Recorder::default();
        for code in 1..=6 {
            recorder.key(key(code, &code.to_string()), true);
        }
        for code in 1..6 {
            assert_eq!(recorder.key(key(code, &code.to_string()), false), None);
        }
        let shortcut = recorder.key(key(6, "6"), false).unwrap();
        assert_eq!(shortcut.keys().len(), MOST_KEYS);
    }

    #[test]
    fn a_single_key_saves_as_before_and_a_combination_as_its_last_key_with_others() {
        let single = Shortcut::new(vec![key(V, "V")]).unwrap();
        let saved = serde_json::to_value(&single).unwrap();
        assert_eq!(
            saved,
            serde_json::json!({ "scancode": V, "name": "V", "trigger": "v" })
        );
        let old: Shortcut =
            serde_json::from_value(serde_json::json!({ "scancode": 47, "name": "V" })).unwrap();
        assert_eq!(old.keys()[0].scancode, 47);
        assert_eq!(old.keys()[0].trigger, None);

        let both = Shortcut::new(vec![key(M, "M"), key(D, "D")]).unwrap();
        let saved = serde_json::to_value(&both).unwrap();
        assert_eq!(saved["scancode"], D);
        assert_eq!(saved["with"][0]["scancode"], M);
        let read: Shortcut = serde_json::from_value(saved).unwrap();
        assert_eq!(read, both);
    }

    #[test]
    fn an_action_from_a_later_build_reads_as_unassigned() {
        let binding: Binding = serde_json::from_value(serde_json::json!({
            "id": 4, "action": "toggle_go_live", "keys": { "scancode": 47, "name": "V" }
        }))
        .unwrap();
        assert_eq!(binding.action, Action::Unassigned);
        assert_eq!(binding.shortcut_id(), "keybind-4");
        let unrecorded: Binding = serde_json::from_value(serde_json::json!({ "id": 1 })).unwrap();
        assert_eq!(unrecorded.keys, None);
        assert_eq!(
            serde_json::to_value(Binding {
                id: 2,
                action: Action::ToggleDeafen,
                keys: None
            })
            .unwrap(),
            serde_json::json!({ "id": 2, "action": "toggle_deafen" })
        );
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn the_portal_is_offered_modifiers_then_one_key() {
        let shortcut = |keys: Vec<Key>| Shortcut::new(keys).unwrap().trigger();
        assert_eq!(shortcut(vec![key(V, "V")]), Some("v".into()));
        let ctrl = Key {
            scancode: RIGHT_CTRL,
            name: "Right Ctrl".into(),
            trigger: Some("Control_R".into()),
        };
        assert_eq!(shortcut(vec![ctrl.clone()]), Some("Control_R".into()));
        assert_eq!(
            shortcut(vec![key(M, "M"), ctrl.clone(), key(SHIFT, "Shift")]),
            Some("CTRL+SHIFT+m".into())
        );
        assert_eq!(shortcut(vec![key(M, "M"), key(V, "V")]), None);
    }

    #[test]
    fn notes_say_where_keybinds_work() {
        let mut status = Status {
            reach: Reach::Desktop,
            given: HashMap::from([
                (TALK_SHORTCUT.to_owned(), "Ctrl+V".to_owned()),
                ("keybind-2".to_owned(), String::new()),
            ]),
        };
        assert!(status.talk_note().contains("the shortcut Ctrl+V."));
        assert_eq!(
            status.given_note("keybind-2").as_deref(),
            Some("Your desktop hasn't allowed it yet.")
        );
        status.reach = Reach::Focused("Your desktop doesn't offer Hushroom global shortcuts");
        assert_eq!(status.given_note("keybind-2"), None);
        assert_eq!(
            status.page_note(),
            "Your desktop doesn't offer Hushroom global shortcuts, so keybinds work only while Hushroom's window is in front."
        );
    }
}
