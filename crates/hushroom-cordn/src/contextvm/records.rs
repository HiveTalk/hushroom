//! Record framing for Cordn subscriptions (spec/00 section 5.3): records are
//! newline-delimited JSON, and a CEP-41 chunk is a fragment of that text, not
//! a record. A chunk may end in the middle of a record or hold several.

use serde_json::Value;

/// The most text held while waiting for a record's end. The largest record
/// a coordinator serves is well under a megabyte; past this the text is not
/// a record that will ever end, and it is let go.
const MOST_PENDING_BYTES: usize = 16 * 1024 * 1024;

/// Puts a subscription's chunks, taken in order, back into records.
#[derive(Default)]
pub struct RecordFramer {
    pending: String,
}

impl RecordFramer {
    /// Takes the next chunk and returns the records it completed, in order.
    ///
    /// A record ends at its line feed. Coordinators from before the framing
    /// rule sent one whole record a chunk with no line feed, so text that is
    /// already a whole JSON value is a record too; the beginning of a record
    /// is never one, so the two cannot be mistaken.
    pub fn push(&mut self, chunk: &str) -> Vec<Value> {
        self.pending.push_str(chunk);
        let mut records = Vec::new();
        while let Some(end) = self.pending.find('\n') {
            let line: String = self.pending.drain(..=end).collect();
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            match serde_json::from_str::<Value>(line) {
                Ok(record) => records.push(record),
                Err(err) => tracing::warn!(%err, "malformed subscription record"),
            }
        }
        if !self.pending.trim().is_empty()
            && let Ok(record) = serde_json::from_str::<Value>(self.pending.trim())
        {
            records.push(record);
            self.pending.clear();
        }
        if self.pending.len() > MOST_PENDING_BYTES {
            tracing::warn!(
                bytes = self.pending.len(),
                "subscription record never ended; dropping it"
            );
            self.pending.clear();
        }
        records
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn cursors(records: &[Value]) -> Vec<i64> {
        records
            .iter()
            .map(|record| record["cursor"].as_i64().unwrap())
            .collect()
    }

    #[test]
    fn a_record_split_across_chunks_is_put_back_together() {
        let mut framer = RecordFramer::default();
        assert!(framer.push(r#"{"cursor":1,"gid":"g","m"#).is_empty());
        let records = framer.push("sg_64\":\"AAEC\",\"at\":1}\n");
        assert_eq!(
            records,
            vec![json!({"cursor": 1, "gid": "g", "msg_64": "AAEC", "at": 1})]
        );
        // In three pieces, the line feed coming alone.
        assert!(framer.push(r#"{"cursor":2,"#).is_empty());
        assert_eq!(cursors(&framer.push(r#""gid":"g"}"#)), vec![2]);
        assert!(framer.push("\n").is_empty());
    }

    #[test]
    fn several_records_in_one_chunk_all_come_out() {
        let mut framer = RecordFramer::default();
        let records = framer.push("{\"cursor\":1}\n{\"cursor\":2}\n{\"cur");
        assert_eq!(cursors(&records), vec![1, 2]);
        assert_eq!(cursors(&framer.push("sor\":3}\n")), vec![3]);
    }

    #[test]
    fn a_whole_record_without_a_line_feed_is_still_a_record() {
        let mut framer = RecordFramer::default();
        assert_eq!(cursors(&framer.push(r#"{"cursor":1}"#)), vec![1]);
        assert_eq!(cursors(&framer.push(r#"{"cursor":2}"#)), vec![2]);
        // The same wrapped as a JSON-RPC result, as older coordinators did.
        let wrapped = framer.push(r#"{"result":{"cursor":3}}"#);
        assert_eq!(wrapped[0]["result"]["cursor"], 3);
    }

    #[test]
    fn a_line_that_is_not_json_is_dropped_and_the_next_is_read() {
        let mut framer = RecordFramer::default();
        let records = framer.push("not json\n{\"cursor\":4}\n");
        assert_eq!(cursors(&records), vec![4]);
    }
}
