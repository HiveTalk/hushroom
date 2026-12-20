//! Cordn chat semantics: kinds, NIP-22 references, mentions, NIP-88 polls, annotations, and LWW folders.

pub mod annotations;
pub mod calendar;
pub mod folders;
pub mod kinds;
pub mod mentions;
pub mod polls;
pub mod read_marks;
pub mod references;

pub use annotations::{AnnotationIndex, ChatMessageLike, PinEntry, ReactionEntry};
pub use folders::{ChatEntry, Folder, FolderDoc, Lww, Stamp, default_greeting};
pub use kinds::{
    KIND_CALENDAR_DATE, KIND_CALENDAR_RSVP, KIND_CALENDAR_TIME, KIND_CALL, KIND_CHESS,
    KIND_DELETION, KIND_EDIT, KIND_PIN, KIND_POLL, KIND_POLL_RESPONSE, KIND_REACTION, KIND_SYSTEM,
    KIND_TEXT, KIND_THREAD_REPLY, is_annotation, is_primary, is_stream_hidden, is_system,
};
pub use polls::{
    PollDefinition, PollDraft, PollOption, PollOptionResult, PollTally, PollType, PollVote,
    build_tallies, describe_vote, parse_definition, parse_response, poll_tags, response_tags,
};
pub use references::{
    DeleteRef, EditRef, MessageTarget, OutboundShape, PinOp, PinRef, ReactionRef, ThreadRef,
    delete_tags, edit_tags, mention_tags, parse_delete, parse_edit, parse_mentions, parse_pin,
    parse_reaction, parse_thread, pin_tags, reaction_tags, reply_tags, text_outbound,
};
