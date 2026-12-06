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

use std::{
    sync::{
        LazyLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use gpui::{App, SystemNotification};
use hushroom_core::chat::Alert;

use super::Style;

/// Stands between a conversation's id and the number that makes a tag its
/// own. No id holds it.
const MARK: char = '\u{1f}';

/// The number the next notification's tag ends with. It starts from the
/// time this run began, in milliseconds, and not from nothing: a
/// notification of an earlier run that is still listed has a tag too, and
/// one posted with the same tag would take its place.
static NEXT: LazyLock<AtomicU64> = LazyLock::new(|| {
    let began = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64);
    AtomicU64::new(began)
});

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
        tag: tag(&alert.room, NEXT.fetch_add(1, Ordering::Relaxed)).into(),
        title: alert.title.clone().into(),
        body: super::body(alert, style).into(),
        actions: Vec::new(),
    });
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use super::{NEXT, room_of, tag};

    #[test]
    fn a_run_numbers_its_notifications_from_when_it_began() {
        // After 2020 in milliseconds: far past any count of notifications,
        // so two runs do not give the same numbers.
        assert!(NEXT.load(Ordering::Relaxed) > 1_577_836_800_000);
    }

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
