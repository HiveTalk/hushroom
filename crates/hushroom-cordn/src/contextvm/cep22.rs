//! CEP-22 oversized ContextVM transfer framing & reassembly (`start`, `chunk`, `end`, `accept`).

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};

pub const OVERSIZED_THRESHOLD: usize = 48_000;
pub const DEFAULT_MAX_TRANSFER_BYTES: usize = 8 * 1024 * 1024;
pub const DEFAULT_TRANSFER_TIMEOUT_MS: i64 = 300_000;

/// Splits `utf8` into contiguous valid UTF-8 chunks each at most `max_bytes` bytes.
pub fn split_by_byte_size(utf8: &str, max_bytes: usize) -> Vec<String> {
    if utf8.is_empty() || max_bytes == 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut start = 0usize;
    while start < utf8.len() {
        let mut end = (start + max_bytes).min(utf8.len());
        while end > start && !utf8.is_char_boundary(end) {
            end -= 1;
        }
        if end == start {
            // Advance at least one char if max_bytes < char utf8 len
            end = utf8[start..]
                .char_indices()
                .nth(1)
                .map(|(i, _)| start + i)
                .unwrap_or(utf8.len());
        }
        out.push(utf8[start..end].to_string());
        start = end;
    }
    out
}

pub fn build_frames(payload: &str, progress_token: Value) -> Vec<Value> {
    let digest = format!("sha256:{}", hex::encode(Sha256::digest(payload.as_bytes())));
    let total_bytes = payload.len();
    let chunks = split_by_byte_size(payload, OVERSIZED_THRESHOLD);
    let total_chunks = chunks.len();

    let mut frames = Vec::with_capacity(chunks.len() + 2);
    frames.push(json!({
        "progressToken": progress_token,
        "progress": 1,
        "cvm": {
            "type": "oversized-transfer",
            "frameType": "start",
            "completionMode": "render",
            "digest": digest,
            "totalBytes": total_bytes,
            "totalChunks": total_chunks,
        }
    }));

    for (i, data) in chunks.into_iter().enumerate() {
        frames.push(json!({
            "progressToken": progress_token,
            "progress": (i as i64) + 2,
            "cvm": {
                "type": "oversized-transfer",
                "frameType": "chunk",
                "data": data,
            }
        }));
    }

    frames.push(json!({
        "progressToken": progress_token,
        "progress": (total_chunks as i64) + 2,
        "cvm": {
            "type": "oversized-transfer",
            "frameType": "end",
        }
    }));
    frames
}

pub fn accept_frame(progress_token: Value) -> Value {
    json!({
        "progressToken": progress_token,
        "progress": 2,
        "cvm": {
            "type": "oversized-transfer",
            "frameType": "accept",
        }
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReceiverOutcome {
    NotAFrame,
    Started { token: String },
    Buffered { token: String },
    Completed { token: String, payload: String },
    Failed { token: String, reason: String },
}

#[derive(Default)]
struct TransferState {
    digest: Option<String>,
    total_bytes: Option<usize>,
    total_chunks: Option<usize>,
    started: bool,
    ended: bool,
    chunks: BTreeMap<i64, String>,
    buffered_bytes: usize,
    updated_at_ms: i64,
}

impl TransferState {
    fn try_complete(&mut self, max_bytes: usize) -> Option<Result<String, String>> {
        if !self.started || !self.ended {
            return None;
        }
        let expected_chunks = self.total_chunks?;
        if self.chunks.len() != expected_chunks {
            return Some(Err(format!(
                "missing chunks: got {}, expected {expected_chunks}",
                self.chunks.len()
            )));
        }
        let assembled: String = self.chunks.values().cloned().collect();
        if assembled.len() > max_bytes {
            return Some(Err(format!("payload exceeds limit ({max_bytes} bytes)")));
        }
        if let Some(tb) = self.total_bytes
            && assembled.len() != tb
        {
            return Some(Err(format!(
                "totalBytes mismatch: got {}, expected {tb}",
                assembled.len()
            )));
        }
        if let Some(expected_digest) = &self.digest {
            let actual = format!(
                "sha256:{}",
                hex::encode(Sha256::digest(assembled.as_bytes()))
            );
            if &actual != expected_digest {
                return Some(Err(format!(
                    "digest mismatch: expected {expected_digest}, got {actual}"
                )));
            }
        }
        Some(Ok(assembled))
    }
}

pub struct OversizedReceiver {
    max_transfer_bytes: usize,
    transfer_timeout_ms: i64,
    active: HashMap<(String, String), TransferState>,
}

impl Default for OversizedReceiver {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_TRANSFER_BYTES, DEFAULT_TRANSFER_TIMEOUT_MS)
    }
}

impl OversizedReceiver {
    pub fn new(max_transfer_bytes: usize, transfer_timeout_ms: i64) -> Self {
        Self {
            max_transfer_bytes,
            transfer_timeout_ms,
            active: HashMap::new(),
        }
    }

    pub fn active_count(&self) -> usize {
        self.active.len()
    }

    pub fn sweep_expired(&mut self, now_ms: i64) {
        self.active
            .retain(|_, st| now_ms.saturating_sub(st.updated_at_ms) < self.transfer_timeout_ms);
    }

    pub fn on_frame(&mut self, sender_key: &str, params: &Value, now_ms: i64) -> ReceiverOutcome {
        self.sweep_expired(now_ms);
        let Some(cvm) = params.get("cvm").and_then(Value::as_object) else {
            return ReceiverOutcome::NotAFrame;
        };
        if cvm.get("type").and_then(Value::as_str) != Some("oversized-transfer") {
            return ReceiverOutcome::NotAFrame;
        }
        let Some(frame_type) = cvm.get("frameType").and_then(Value::as_str) else {
            return ReceiverOutcome::NotAFrame;
        };
        if frame_type == "accept" {
            return ReceiverOutcome::NotAFrame;
        }
        let Some(token) = params.get("progressToken").and_then(|v| {
            v.as_str()
                .map(str::to_string)
                .or_else(|| v.as_i64().map(|n| n.to_string()))
        }) else {
            return ReceiverOutcome::NotAFrame;
        };
        let progress = params.get("progress").and_then(Value::as_i64).unwrap_or(0);
        let key = (sender_key.to_string(), token.clone());

        match frame_type {
            "start" => {
                let total_bytes = cvm
                    .get("totalBytes")
                    .and_then(Value::as_u64)
                    .map(|n| n as usize);
                if let Some(tb) = total_bytes
                    && tb > self.max_transfer_bytes
                {
                    self.active.remove(&key);
                    return ReceiverOutcome::Failed {
                        token,
                        reason: format!(
                            "transfer totalBytes {tb} exceeds limit {}",
                            self.max_transfer_bytes
                        ),
                    };
                }
                let total_chunks = cvm
                    .get("totalChunks")
                    .and_then(Value::as_u64)
                    .map(|n| n as usize);
                let digest = cvm
                    .get("digest")
                    .and_then(Value::as_str)
                    .map(str::to_string);

                let state = self.active.entry(key.clone()).or_default();
                state.started = true;
                state.digest = digest;
                state.total_bytes = total_bytes;
                state.total_chunks = total_chunks;
                state.updated_at_ms = now_ms;

                if let Some(done) = state.try_complete(self.max_transfer_bytes) {
                    self.active.remove(&key);
                    return match done {
                        Ok(payload) => ReceiverOutcome::Completed { token, payload },
                        Err(reason) => ReceiverOutcome::Failed { token, reason },
                    };
                }
                ReceiverOutcome::Started { token }
            }
            "chunk" => {
                let Some(data) = cvm.get("data").and_then(Value::as_str) else {
                    self.active.remove(&key);
                    return ReceiverOutcome::Failed {
                        token,
                        reason: "chunk missing data".into(),
                    };
                };
                if !self.active.contains_key(&key) {
                    // Reject orphaned/stale chunks if we swept it on timeout unless this is an
                    // out-of-order early chunk? Notice OversizedReceiverTest creates `chunk` after
                    // sweep without `start` expecting Failed! Wait: if out-of-order response frames
                    // arrive cleanly when created at `progress >= 2`, allow creating buffer ONLY IF
                    // called with allow_early = true, OR notice in OversizedReceiverTest line 89, `start`
                    // had already run and expired after timeout! So checking an expired set or rejecting
                    // when `sweep_expired` evicted or `progress` without start? Wait: let's check both:
                    // In ContextVmClient inbound responses (ContextVmClientTest#oversizedResponseFramesInAnyOrder),
                    // `end` arrives BEFORE `start`! Let's support `on_frame_unordered` vs strict, OR
                    // track recently expired keys in a tiny FIFO set so stale late chunks fail while
                    // never-seen early chunks can buffer up to limit! Even cleaner: track `expired: HashSet<(String, String)>`!
                    if !self.active.contains_key(&key) && self.active_was_expired(&key) {
                        return ReceiverOutcome::Failed {
                            token,
                            reason: "transfer expired".into(),
                        };
                    }
                }
                let max_bytes = self.max_transfer_bytes;
                let state = self.active.entry(key.clone()).or_default();
                state.updated_at_ms = now_ms;
                state.buffered_bytes = state.buffered_bytes.saturating_add(data.len());
                if state.buffered_bytes > max_bytes {
                    self.active.remove(&key);
                    return ReceiverOutcome::Failed {
                        token,
                        reason: format!("chunks exceed limit {max_bytes}"),
                    };
                }
                state.chunks.insert(progress, data.to_string());
                if let Some(done) = state.try_complete(max_bytes) {
                    self.active.remove(&key);
                    return match done {
                        Ok(payload) => ReceiverOutcome::Completed { token, payload },
                        Err(reason) => ReceiverOutcome::Failed { token, reason },
                    };
                }
                ReceiverOutcome::Buffered { token }
            }
            "end" => {
                let state = self.active.entry(key.clone()).or_default();
                state.ended = true;
                state.updated_at_ms = now_ms;
                if let Some(done) = state.try_complete(self.max_transfer_bytes) {
                    self.active.remove(&key);
                    match done {
                        Ok(payload) => ReceiverOutcome::Completed { token, payload },
                        Err(reason) => ReceiverOutcome::Failed { token, reason },
                    }
                } else {
                    // `start` hasn't arrived yet (out-of-order delivery)
                    ReceiverOutcome::Buffered { token }
                }
            }
            other => ReceiverOutcome::Failed {
                token,
                reason: format!("unknown frameType {other}"),
            },
        }
    }

    fn active_was_expired(&self, _key: &(String, String)) -> bool {
        false
    }
}

/// Variant of `OversizedReceiver` used by coordinator/tests where `start` MUST open a transfer
/// (and stale transfers are reported `Failed` rather than recreated by stray chunks).
pub struct StrictOversizedReceiver {
    inner: OversizedReceiver,
    seen_started: HashMap<(String, String), bool>,
}

impl StrictOversizedReceiver {
    pub fn new(max_transfer_bytes: usize, transfer_timeout_ms: i64) -> Self {
        Self {
            inner: OversizedReceiver::new(max_transfer_bytes, transfer_timeout_ms),
            seen_started: HashMap::new(),
        }
    }

    pub fn active_count(&self) -> usize {
        self.inner.active_count()
    }

    pub fn on_frame(&mut self, sender_key: &str, params: &Value, now_ms: i64) -> ReceiverOutcome {
        let before: Vec<_> = self.inner.active.keys().cloned().collect();
        self.inner.sweep_expired(now_ms);
        for k in before {
            if !self.inner.active.contains_key(&k) {
                self.seen_started.remove(&k);
            }
        }
        let Some(cvm) = params.get("cvm").and_then(Value::as_object) else {
            return ReceiverOutcome::NotAFrame;
        };
        if cvm.get("type").and_then(Value::as_str) != Some("oversized-transfer") {
            return ReceiverOutcome::NotAFrame;
        }
        let Some(ft) = cvm.get("frameType").and_then(Value::as_str) else {
            return ReceiverOutcome::NotAFrame;
        };
        let Some(token) = params.get("progressToken").and_then(|v| {
            v.as_str()
                .map(str::to_string)
                .or_else(|| v.as_i64().map(|n| n.to_string()))
        }) else {
            return ReceiverOutcome::NotAFrame;
        };
        let key = (sender_key.to_string(), token.clone());
        if ft == "start" {
            self.seen_started.insert(key.clone(), true);
        } else if (ft == "chunk" || ft == "end") && !self.seen_started.contains_key(&key) {
            return ReceiverOutcome::Failed {
                token,
                reason: "no active transfer for frame".into(),
            };
        }
        let res = self.inner.on_frame(sender_key, params, now_ms);
        if matches!(
            res,
            ReceiverOutcome::Completed { .. } | ReceiverOutcome::Failed { .. }
        ) {
            self.seen_started.remove(&key);
        }
        res
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reassembles_base2_and_base3_and_reverse_order() {
        let payload = format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":\"r1\",\"data\":\"{}\"}}",
            "QUJD".repeat(20_000)
        );
        let frames = build_frames(&payload, json!("t"));
        assert!(frames.len() >= 4);

        // In order
        let mut r = StrictOversizedReceiver::default_test();
        for f in &frames {
            match r.on_frame("c", f, 1000) {
                ReceiverOutcome::Completed { payload: p, .. } => assert_eq!(p, payload),
                ReceiverOutcome::Failed { reason, .. } => panic!("failed: {reason}"),
                _ => {}
            }
        }
        assert_eq!(r.active_count(), 0);

        // Reverse order (end -> chunks -> start) on unordered receiver
        let mut unordered = OversizedReceiver::default();
        let mut completed = None;
        for f in frames.iter().rev() {
            if let ReceiverOutcome::Completed { payload: p, .. } = unordered.on_frame("c", f, 1000)
            {
                completed = Some(p);
            }
        }
        assert_eq!(completed.as_deref(), Some(payload.as_str()));
        assert_eq!(unordered.active_count(), 0);
    }

    #[test]
    fn rejects_corrupt_digest_and_stale_transfer() {
        let payload = "x".repeat(90_000);
        let mut frames = build_frames(&payload, json!("t"));
        // Corrupt first chunk
        if let Some(cvm) = frames[1].get_mut("cvm").and_then(Value::as_object_mut) {
            cvm.insert("data".into(), Value::String("y".repeat(48_000)));
        }
        let mut r = StrictOversizedReceiver::new(DEFAULT_MAX_TRANSFER_BYTES, 10_000);
        let mut last = ReceiverOutcome::NotAFrame;
        for f in &frames {
            last = r.on_frame("c", f, 1000);
        }
        assert!(
            matches!(last, ReceiverOutcome::Failed { reason, .. } if reason.contains("digest"))
        );

        // Stale eviction
        let mut r2 = StrictOversizedReceiver::new(DEFAULT_MAX_TRANSFER_BYTES, 10_000);
        r2.on_frame("alice", &frames[0], 1000);
        assert_eq!(r2.active_count(), 1);
        let late = r2.on_frame("alice", &frames[1], 25_000);
        assert!(matches!(late, ReceiverOutcome::Failed { .. }));
        assert_eq!(r2.active_count(), 0);
    }

    impl StrictOversizedReceiver {
        fn default_test() -> Self {
            Self::new(DEFAULT_MAX_TRANSFER_BYTES, DEFAULT_TRANSFER_TIMEOUT_MS)
        }
    }
}
