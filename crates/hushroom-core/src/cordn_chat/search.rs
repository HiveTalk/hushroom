//! The search of every conversation: a read through the messages this
//! device holds, group by group.
//!
//! Stored messages are sealed column by column, so nothing but reading them
//! can match their text. Unlike building a timeline, the read fetches
//! nothing: no picture, no profile and no referred-to event is asked for on
//! behalf of a message that only matched a search.

use std::sync::atomic::{AtomicU64, Ordering};

use super::*;
use crate::{chat::SearchHit, message_search};

impl Cordn {
    /// Starts a read of every conversation for `query` and ends the one
    /// before it. The answer comes back as [`Done::Searched`].
    pub(super) fn on_search(&mut self, query: String, limit: u32) {
        let pass = self.search_pass.fetch_add(1, Ordering::Relaxed) + 1;
        let words = message_search::words(&query);
        if words.is_empty() {
            return;
        }
        let runtime = self.runtime.clone();
        let latest = self.search_pass.clone();
        let done_tx = self.done_tx.clone();
        self.tasks.spawn(async move {
            // Reading and opening the messages is work for a thread that
            // may block; the adapter goes on meanwhile.
            let read = tokio::task::spawn_blocking(move || {
                search_account(&runtime, &words, limit as usize, pass, &latest)
            })
            .await;
            let result = match read {
                Ok(Ok(Some(found))) => Ok(found),
                // Overtaken: the pass that overtook it answers.
                Ok(Ok(None)) => return,
                Ok(Err(error)) => Err(error),
                Err(_) => Err("The search stopped before it finished.".to_owned()),
            };
            let _ = done_tx.send(Done::Searched {
                query,
                limit,
                result,
            });
        });
    }
}

/// The newest `limit` messages in the account's groups that hold every
/// word, newest first, and how many hold them in all. Nothing, if another
/// pass began while this one read; why, if the groups could not be listed.
/// A group whose messages cannot be read is left out and logged.
fn search_account(
    runtime: &AccountRuntime,
    words: &[String],
    limit: usize,
    pass: u64,
    latest: &AtomicU64,
) -> Result<Option<(Vec<SearchHit>, u32)>, String> {
    let groups = runtime.store_snapshot_groups().map_err(|error| {
        tracing::warn!(%error, "the conversations could not be listed for a search");
        "Couldn't read the conversations to search them.".to_owned()
    })?;
    let profiles = runtime.store_profiles().unwrap_or_default();
    let own = runtime.pubkey_hex();
    let mut hits = Vec::new();
    let mut total = 0;
    for group in groups {
        if latest.load(Ordering::Relaxed) != pass {
            return Ok(None);
        }
        let stored = match runtime.store_messages(&group.gid) {
            Ok(stored) => stored,
            Err(error) => {
                tracing::warn!(%error, "a conversation could not be read for a search");
                continue;
            }
        };
        let (found, count) = search_group(&stored, words, limit, &profiles, &own);
        total += count;
        let room = room_id(&group.gid);
        hits.extend(found.into_iter().map(|message| SearchHit {
            room: room.clone(),
            message,
        }));
    }
    // Each group gave its newest, so the newest of them all are among them.
    hits.sort_by_key(|hit| std::cmp::Reverse(hit.message.timestamp));
    hits.truncate(limit);
    Ok(Some((hits, total)))
}

/// The newest `limit` messages of one group that hold every word, newest
/// first, and how many of its messages do.
///
/// It finds what the conversation's own search finds: messages people
/// wrote, as last edited, that are not deleted, by the text that shows,
/// with a mention reading as the name it shows as.
fn search_group(
    stored: &[MessageRecord],
    words: &[String],
    limit: usize,
    profiles: &HashMap<String, ProfileRecord>,
    own: &str,
) -> (Vec<ChatMessage>, u32) {
    let annotations = AnnotationIndex::build(&stored.iter().map(MsgRef).collect::<Vec<_>>());
    let mut found: Vec<(&MessageRecord, String)> = stored
        .iter()
        .filter(|message| {
            // A poll and a game show no text of their own.
            (message.kind == kinds::KIND_TEXT || message.kind == kinds::KIND_THREAD_REPLY)
                && !is_notice(&message.event_id)
                && !annotations.is_deleted(&message.event_id)
        })
        .filter_map(|message| {
            let written = annotations.effective_content(&message.event_id, &message.content);
            let (body, _) = render_nostr_mentions(written, profiles);
            message_search::holds(&body, words).then_some((message, body))
        })
        .collect();
    let total = found.len() as u32;
    // The store gives a group's messages in the order they came.
    found.reverse();
    found.sort_by_key(|(message, _)| std::cmp::Reverse(message.created_at));
    found.truncate(limit);
    let shown = found
        .into_iter()
        .map(|(message, body)| {
            let timestamp = message.created_at.max(0) as u64;
            ChatMessage {
                id: item_id(&message.event_id),
                item: item_id(&message.event_id),
                sender: message.sender.clone(),
                author: display_author(&message.sender, profiles),
                body,
                time: crate::clock::time(timestamp),
                timestamp,
                own: message.sender.eq_ignore_ascii_case(own),
                delivery: Delivery::Sent,
                edited: annotations.is_edited(&message.event_id),
                ..Default::default()
            }
        })
        .collect();
    (shown, total)
}

/// A line the runtime wrote into the conversation, not a message.
fn is_notice(event_id: &str) -> bool {
    event_id.starts_with(hushroom_cordn::runtime::UNREADABLE_EVENT_PREFIX)
        || event_id.starts_with(hushroom_cordn::runtime::CHANGE_NOTICE_EVENT_PREFIX)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALICE: &str = "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1";
    const BOB: &str = "b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2";

    fn message(id: &str, sender: &str, at: i64, content: &str) -> MessageRecord {
        MessageRecord {
            gid: "group".to_owned(),
            cursor: at,
            event_id: id.to_owned(),
            sender: sender.to_owned(),
            kind: kinds::KIND_TEXT,
            created_at: at,
            at_ms: at * 1000,
            direction: "inbound".to_owned(),
            content: content.to_owned(),
            tags: vec![],
            media_key: None,
        }
    }

    fn found(stored: &[MessageRecord], query: &str, limit: usize) -> (Vec<String>, u32) {
        let words = message_search::words(query);
        let (shown, total) = search_group(stored, &words, limit, &HashMap::new(), ALICE);
        (shown.into_iter().map(|m| m.body).collect(), total)
    }

    #[test]
    fn a_group_gives_its_newest_matches_and_counts_them_all() {
        let stored = [
            message("1", BOB, 10, "Lunch on Friday?"),
            message("2", ALICE, 20, "friday works"),
            message("3", BOB, 30, "see you then"),
            message("4", BOB, 40, "FRIDAY it is"),
        ];
        assert_eq!(
            found(&stored, "friday", 2),
            (
                vec!["FRIDAY it is".to_owned(), "friday works".to_owned()],
                3
            )
        );
        assert_eq!(
            found(&stored, "friday lunch", 5),
            (vec!["Lunch on Friday?".to_owned()], 1)
        );
        assert_eq!(found(&stored, "saturday", 5), (vec![], 0));
    }

    #[test]
    fn a_match_says_who_wrote_it_and_whether_this_account_did() {
        let stored = [
            message("1", BOB, 10, "hello"),
            message("2", ALICE, 20, "hello back"),
        ];
        let words = message_search::words("hello");
        let (shown, _) = search_group(&stored, &words, 5, &HashMap::new(), ALICE);
        assert_eq!(shown[0].item, item_id("2"));
        assert!(shown[0].own);
        assert!(!shown[1].own);
        assert_eq!(shown[1].sender, BOB);
        assert_eq!(shown[1].timestamp, 10);
    }

    #[test]
    fn an_edited_message_is_found_by_what_it_says_now_and_a_deleted_one_is_not() {
        let first = message("1", BOB, 10, "meet on friday");
        let second = message("2", BOB, 20, "bring the friday report");
        let mut edit = message("3", BOB, 30, "meet on monday");
        edit.kind = kinds::KIND_EDIT;
        edit.tags = hushroom_cordn::chat::edit_tags(&message_target(&first), vec![]);
        let mut deletion = message("4", BOB, 40, "");
        deletion.kind = kinds::KIND_DELETION;
        deletion.tags = hushroom_cordn::chat::delete_tags(&message_target(&second));
        let stored = [first, second, edit, deletion];

        assert_eq!(found(&stored, "friday", 5), (vec![], 0));
        let words = message_search::words("monday");
        let (shown, total) = search_group(&stored, &words, 5, &HashMap::new(), ALICE);
        assert_eq!(total, 1);
        assert_eq!(shown[0].item, item_id("1"));
        assert_eq!(shown[0].body, "meet on monday");
        assert!(shown[0].edited);
    }

    #[test]
    fn notices_and_what_is_not_text_are_not_found() {
        let mut poll = message("1", BOB, 10, "friday or saturday");
        poll.kind = KIND_POLL;
        let unread = message(
            &format!("{}7", hushroom_cordn::runtime::UNREADABLE_EVENT_PREFIX),
            "",
            20,
            "a message could not be decrypted on friday",
        );
        let reaction = {
            let mut reaction = message("3", BOB, 30, "friday");
            reaction.kind = 7;
            reaction
        };
        assert_eq!(found(&[poll, unread, reaction], "friday", 5), (vec![], 0));
    }
}
