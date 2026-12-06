//! Desktop notifications on macOS.
//!
//! GPUI posts them through `UNUserNotificationCenter`, so Hushroom keeps no
//! thread or service of its own here. This file says what a notification
//! holds and which conversation a clicked one opens.
//!
//! - Only an app bundle with a bundle id can post. A bare binary from
//!   `cargo build` shows nothing: GPUI checks for the bundle before it
//!   touches the notification center, which would otherwise abort.
//! - macOS asks the person for permission when the first one is posted, and
//!   not before.
//! - A notification has no sound, because Hushroom plays its own, and no
//!   picture, because GPUI has no field for one.

use std::sync::atomic::{AtomicU64, Ordering};

use gpui::{App, SystemNotification};
use hushroom_core::chat::Alert;

use super::Style;

/// Stands between a conversation's id and the number that makes a tag its
/// own. No id holds it.
const MARK: char = '\u{1f}';

/// How many notifications this run has posted.
static POSTED: AtomicU64 = AtomicU64::new(0);

/// What macOS gives back when a notification is clicked. One posted with a
/// tag already in use takes the earlier one's place, so each gets its own
/// and every message stays listed until it is cleared.
fn tag(room: &str, number: u64) -> String {
    format!("{room}{MARK}{number}")
}

/// The conversation a notification with this tag was posted for.
pub fn room_of(tag: &str) -> &str {
    tag.rsplit_once(MARK).map_or(tag, |(room, _)| room)
}

/// Posts a notification for `alert`.
pub fn show(cx: &App, alert: &Alert, style: Style) {
    cx.show_system_notification(SystemNotification {
        tag: tag(&alert.room, POSTED.fetch_add(1, Ordering::Relaxed)).into(),
        title: alert.title.clone().into(),
        body: super::body(alert, style).into(),
        actions: Vec::new(),
    });
}

#[cfg(test)]
mod tests {
    use super::{room_of, tag};

    #[test]
    fn a_tag_gives_its_conversation_back() {
        for room in ["cordn:room:0011aabb", "a room: with # and spaces", ""] {
            assert_eq!(room_of(&tag(room, 0)), room);
            assert_eq!(room_of(&tag(room, 41)), room);
            assert_ne!(tag(room, 1), tag(room, 2), "each notification has its own");
        }
        // A tag from somewhere else is taken as the conversation itself.
        assert_eq!(room_of("cordn:room:0011aabb"), "cordn:room:0011aabb");
    }
}
