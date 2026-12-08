//! Cordn chat event kinds (`cordn-web` / `ChatKinds.kt`).

pub const KIND_TEXT: i32 = 9;
pub const KIND_THREAD_REPLY: i32 = 1111;
pub const KIND_REACTION: i32 = 7;
pub const KIND_EDIT: i32 = 1010;
pub const KIND_DELETION: i32 = 5;
pub const KIND_PIN: i32 = 1011;
pub const KIND_POLL: i32 = 1068;
pub const KIND_POLL_RESPONSE: i32 = 1018;
pub const KIND_CHESS: i32 = 64;
pub const KIND_CALL: i32 = 30312;
/// A calendar event on whole days, one at a time of day, and a member's
/// answer to either (NIP-52, as `spec/applications/calendar-events.md`
/// carries it).
pub const KIND_CALENDAR_DATE: i32 = 31922;
pub const KIND_CALENDAR_TIME: i32 = 31923;
pub const KIND_CALENDAR_RSVP: i32 = 31925;
pub const KIND_SYSTEM: i32 = -1;

pub fn is_annotation(kind: i32) -> bool {
    matches!(kind, KIND_REACTION | KIND_EDIT | KIND_DELETION | KIND_PIN)
}

pub fn is_system(kind: i32) -> bool {
    kind == KIND_SYSTEM
}

pub fn is_primary(kind: i32) -> bool {
    matches!(
        kind,
        KIND_TEXT
            | KIND_THREAD_REPLY
            | KIND_POLL
            | KIND_CHESS
            | KIND_CALL
            | KIND_SYSTEM
            | KIND_CALENDAR_DATE
            | KIND_CALENDAR_TIME
    )
}

pub fn is_stream_hidden(kind: i32) -> bool {
    is_annotation(kind) || kind == KIND_POLL_RESPONSE || kind == KIND_CALENDAR_RSVP
}
