//! A group's calendar: reading its events from the stored messages, and
//! posting, changing, answering and cancelling them.

use super::*;
use crate::chat::calendar::{self, EventCard, EventDraft, Rsvp};
use crate::chat::kinds::{KIND_CALENDAR_RSVP, KIND_DELETION};

/// What an event's author alone may do, said to anyone else who tries.
const NOT_THE_AUTHOR: &str = "Only the person who posted an event can change or cancel it";

impl crate::chat::ChatMessageLike for MessageRecord {
    fn id(&self) -> &str {
        &self.event_id
    }
    fn sender(&self) -> &str {
        &self.sender
    }
    fn kind(&self) -> i32 {
        self.kind
    }
    fn content(&self) -> &str {
        &self.content
    }
    fn tags(&self) -> &[Vec<String>] {
        &self.tags
    }
    fn created_at(&self) -> i64 {
        self.created_at
    }
    fn at_ms(&self) -> i64 {
        self.at_ms
    }
    fn cursor(&self) -> i64 {
        self.cursor
    }
    fn media_key(&self) -> Option<&[u8]> {
        self.media_key.as_deref()
    }
}

impl AccountRuntime {
    /// The events of a group as its stored messages make them, soonest
    /// first, cancelled ones among them.
    pub fn calendar(&self, gid: &str) -> Result<Vec<EventCard>, RuntimeError> {
        let messages = self.store_messages(gid)?;
        Ok(calendar::project(&messages, self.signer.pubkey_hex()))
    }

    fn event_at(&self, gid: &str, coordinate: &str) -> Result<EventCard, RuntimeError> {
        self.calendar(gid)?
            .into_iter()
            .find(|card| card.coordinate == coordinate)
            .ok_or_else(|| RuntimeError::Invalid("That event is no longer in this group".into()))
    }

    /// Posts a new event to a group.
    pub async fn post_event(
        &self,
        gid: &str,
        draft: &EventDraft,
    ) -> Result<MessageRecord, RuntimeError> {
        let (kind, content, tags) = calendar::event_message(&calendar::new_identifier(), draft)
            .map_err(RuntimeError::Invalid)?;
        self.send_envelope(gid, kind, &content, tags).await
    }

    /// Posts a changed version of an event this account posted. It keeps
    /// the event's address, so it has to stay all-day or timed as it was;
    /// a cancelled event that is changed is an event again.
    pub async fn revise_event(
        &self,
        gid: &str,
        coordinate: &str,
        draft: &EventDraft,
    ) -> Result<MessageRecord, RuntimeError> {
        let card = self.event_at(gid, coordinate)?;
        if !card.author.eq_ignore_ascii_case(self.signer.pubkey_hex()) {
            return Err(RuntimeError::Invalid(NOT_THE_AUTHOR.into()));
        }
        let (kind, content, tags) =
            calendar::event_message(&card.definition.d, draft).map_err(RuntimeError::Invalid)?;
        if kind != card.definition.kind {
            return Err(RuntimeError::Invalid(
                "An event stays all-day or timed as it was posted. Cancel it and post another to change that."
                    .into(),
            ));
        }
        // The later version by its own clock is the one that stands, so
        // this one is stamped after the one it replaces.
        self.send_envelope_after(gid, kind, &content, tags, Some(card.created_at))
            .await
    }

    /// When this account's standing answer to an event says it was made.
    fn own_answer_at(&self, gid: &str, coordinate: &str) -> Result<Option<i64>, RuntimeError> {
        let me = self.signer.pubkey_hex();
        Ok(self
            .store_messages(gid)?
            .iter()
            .filter(|m| m.kind == KIND_CALENDAR_RSVP && m.sender.eq_ignore_ascii_case(me))
            .filter(|m| {
                calendar::parse_rsvp(m.kind, &m.tags)
                    .is_some_and(|(address, _)| address == coordinate)
            })
            .map(|m| m.created_at)
            .max())
    }

    /// Answers an event for this account. A later answer replaces this one.
    pub async fn answer_event(
        &self,
        gid: &str,
        coordinate: &str,
        status: Rsvp,
    ) -> Result<MessageRecord, RuntimeError> {
        let card = self.event_at(gid, coordinate)?;
        if card.cancelled {
            return Err(RuntimeError::Invalid("That event was cancelled".into()));
        }
        let tags = calendar::rsvp_tags(&card.target(), status);
        // As with a changed event: an answer given from a clock ahead of
        // this one must not outlast the answer that replaces it.
        let after = self.own_answer_at(gid, coordinate)?;
        self.send_envelope_after(gid, KIND_CALENDAR_RSVP, status.label(), tags, after)
            .await
    }

    /// Cancels an event this account posted.
    pub async fn cancel_event(
        &self,
        gid: &str,
        coordinate: &str,
    ) -> Result<MessageRecord, RuntimeError> {
        let card = self.event_at(gid, coordinate)?;
        if !card.author.eq_ignore_ascii_case(self.signer.pubkey_hex()) {
            return Err(RuntimeError::Invalid(NOT_THE_AUTHOR.into()));
        }
        let tags = calendar::cancel_tags(&card.target());
        self.send_envelope(gid, KIND_DELETION, "", tags).await
    }
}
