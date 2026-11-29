//! Per-workspace, append-only event ledger (`anthos-contracts::ledger`).
//!
//! Event-sourcing patterns absorbed (std-only, no tokio/sqlx) from `timayz/evento` (aggregate
//! streams, handlers/projections with cursors, optimistic concurrency) and `ave-actors`
//! (Light = snapshot + log vs Full = log-only replay [`SnapshotStrategy`]).
//!
//! - One JSONL file per workspace (`<state_dir>/ledger.anthoslog.jsonl`), one event per line.
//! - Every event belongs to a **stream** (`surface:<id>`, `workspace:<id>`, `skill:<name>`) with a
//!   per-stream `version`, plus a global monotonic `seq` used as a subscription cursor.
//! - Every event records **who** (`actor`), **which turn**, **which lease** and **which layer**, so
//!   provenance, undo, time-travel and replay-as-eval fall out of one model.
//! - A truncated trailing line (crash mid-write) is ignored on open instead of failing the load.

mod projection;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use projection::{Projection, ProjectionCursor};

/// Ledger file name inside a workspace state directory.
pub const LEDGER_FILE: &str = "ledger.anthoslog.jsonl";
const SNAPSHOT_DIR: &str = "ledger-snapshots";

/// Stream identifier helper (`kind:id`).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct StreamId(pub String);

impl StreamId {
    pub fn new(kind: &str, id: &str) -> Self {
        Self(format!("{kind}:{id}"))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A committed, immutable event.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LedgerEvent {
    pub seq: u64,
    pub stream: String,
    pub version: u64,
    pub kind: String,
    pub actor: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
    pub ts_ms: u64,
    #[serde(default)]
    pub payload: Value,
}

/// An event that has not been committed yet.
#[derive(Clone, Debug, PartialEq)]
pub struct EventDraft {
    pub stream: String,
    pub kind: String,
    pub actor: String,
    pub turn_id: Option<String>,
    pub lease_id: Option<String>,
    pub layer: Option<String>,
    pub payload: Value,
}

impl EventDraft {
    pub fn new(stream: impl Into<String>, kind: impl Into<String>, actor: impl Into<String>, payload: Value) -> Self {
        Self {
            stream: stream.into(),
            kind: kind.into(),
            actor: actor.into(),
            turn_id: None,
            lease_id: None,
            layer: None,
            payload,
        }
    }
    pub fn turn(mut self, turn_id: impl Into<String>) -> Self {
        self.turn_id = Some(turn_id.into());
        self
    }
    pub fn lease(mut self, lease_id: impl Into<String>) -> Self {
        self.lease_id = Some(lease_id.into());
        self
    }
    pub fn layer(mut self, layer: impl Into<String>) -> Self {
        self.layer = Some(layer.into());
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LedgerError {
    Io(String),
    Codec(String),
    /// Optimistic concurrency failure: the stream moved since the caller last read it.
    Conflict { stream: String, expected: u64, actual: u64 },
}

impl std::fmt::Display for LedgerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "ledger io error: {e}"),
            Self::Codec(e) => write!(f, "ledger codec error: {e}"),
            Self::Conflict { stream, expected, actual } => write!(
                f,
                "ledger conflict on `{stream}`: expected version {expected}, found {actual}"
            ),
        }
    }
}

impl std::error::Error for LedgerError {}

/// Per-aggregate persistence strategy (`ave-actors` Light vs Full persistence).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapshotStrategy {
    /// Log only; state is rebuilt by replaying the whole stream (smallest disk, full audit trail).
    Full,
    /// Log + a snapshot every `every` versions (fast recovery for large/noisy streams).
    Light { every: u64 },
}

impl SnapshotStrategy {
    pub fn should_snapshot(self, version: u64) -> bool {
        match self {
            Self::Full => false,
            Self::Light { every } => every > 0 && version > 0 && version % every == 0,
        }
    }
}

/// Append-only event ledger.
#[derive(Clone, Debug, Default)]
pub struct Ledger {
    path: Option<PathBuf>,
    events: Vec<LedgerEvent>,
    versions: BTreeMap<String, u64>,
    read_offset: u64,
    malformed_lines: usize,
    /// The file ended without a newline (torn write); the next append must start a fresh line.
    torn_tail: bool,
}

pub(super) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

impl Ledger {
    /// Volatile ledger (tests, ephemeral sessions).
    pub fn in_memory() -> Self {
        Self::default()
    }

    /// Opens (or lazily creates) `<state_dir>/ledger.anthoslog.jsonl`.
    pub fn open(state_dir: &Path) -> Result<Self, LedgerError> {
        let path = state_dir.join(LEDGER_FILE);
        let mut ledger = Self {
            path: Some(path),
            ..Self::default()
        };
        let _ = ledger.refresh()?;
        Ok(ledger)
    }

    /// Incrementally reads only newly appended bytes from disk since the last offset.
    /// Resets and replays cleanly if the underlying file was truncated or removed.
    pub fn refresh(&mut self) -> Result<usize, LedgerError> {
        let Some(path) = self.path.clone() else {
            return Ok(0);
        };
        let mut file = match File::open(&path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if self.read_offset > 0 || !self.events.is_empty() {
                    self.events.clear();
                    self.versions.clear();
                    self.read_offset = 0;
                    self.malformed_lines = 0;
                    self.torn_tail = false;
                }
                return Ok(0);
            }
            Err(e) => return Err(LedgerError::Io(e.to_string())),
        };
        let file_len = file
            .metadata()
            .map_err(|e| LedgerError::Io(e.to_string()))?
            .len();
        if file_len < self.read_offset {
            self.events.clear();
            self.versions.clear();
            self.read_offset = 0;
            self.malformed_lines = 0;
            self.torn_tail = false;
        }
        if file_len == self.read_offset {
            return Ok(0);
        }
        file.seek(SeekFrom::Start(self.read_offset))
            .map_err(|e| LedgerError::Io(e.to_string()))?;
        let mut buf = Vec::with_capacity((file_len - self.read_offset).min(1024 * 1024) as usize);
        file.read_to_end(&mut buf)
            .map_err(|e| LedgerError::Io(e.to_string()))?;
        self.read_offset = self.read_offset.saturating_add(buf.len() as u64);
        self.torn_tail = !buf.is_empty() && !buf.ends_with(b"\n");

        let mut added = 0usize;
        let mut need_sort = false;
        let mut prev_last = self.last_seq();
        let raw = String::from_utf8_lossy(&buf);
        for line in raw.lines().map(str::trim).filter(|l| !l.is_empty()) {
            match serde_json::from_str::<LedgerEvent>(line) {
                Ok(ev) => {
                    if ev.seq < prev_last {
                        need_sort = true;
                    } else {
                        prev_last = ev.seq;
                    }
                    self.versions.insert(ev.stream.clone(), ev.version);
                    self.events.push(ev);
                    added += 1;
                }
                Err(_) => self.malformed_lines = self.malformed_lines.saturating_add(1),
            }
        }
        if need_sort {
            self.events.sort_by_key(|e| e.seq);
        }
        Ok(added)
    }

    pub fn malformed_line_count(&self) -> usize {
        self.malformed_lines
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    pub fn last_seq(&self) -> u64 {
        self.events.last().map(|e| e.seq).unwrap_or(0)
    }

    pub fn stream_version(&self, stream: &str) -> u64 {
        self.versions.get(stream).copied().unwrap_or(0)
    }

    /// Appends an event unconditionally.
    pub fn append(&mut self, draft: EventDraft) -> Result<LedgerEvent, LedgerError> {
        let version = self.stream_version(&draft.stream) + 1;
        self.commit(draft, version)
    }

    /// Appends only if the stream is still at `expected_version` (optimistic concurrency).
    pub fn append_expecting(&mut self, draft: EventDraft, expected_version: u64) -> Result<LedgerEvent, LedgerError> {
        let actual = self.stream_version(&draft.stream);
        if actual != expected_version {
            return Err(LedgerError::Conflict {
                stream: draft.stream,
                expected: expected_version,
                actual,
            });
        }
        self.commit(draft, actual + 1)
    }

    fn commit(&mut self, draft: EventDraft, version: u64) -> Result<LedgerEvent, LedgerError> {
        let ev = LedgerEvent {
            seq: self.last_seq() + 1,
            stream: draft.stream,
            version,
            kind: draft.kind,
            actor: draft.actor,
            turn_id: draft.turn_id,
            lease_id: draft.lease_id,
            layer: draft.layer,
            ts_ms: now_ms(),
            payload: draft.payload,
        };
        if let Some(path) = &self.path {
            let line = serde_json::to_string(&ev).map_err(|e| LedgerError::Codec(e.to_string()))?;
            if let Some(dir) = path.parent() {
                fs::create_dir_all(dir).map_err(|e| LedgerError::Io(e.to_string()))?;
            }
            let mut f = OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .map_err(|e| LedgerError::Io(e.to_string()))?;
            let prefix = if self.torn_tail { "\n" } else { "" };
            writeln!(f, "{prefix}{line}").map_err(|e| LedgerError::Io(e.to_string()))?;
            if let Ok(meta) = f.metadata() {
                self.read_offset = meta.len();
            }
            self.torn_tail = false;
        }
        self.versions.insert(ev.stream.clone(), ev.version);
        self.events.push(ev.clone());
        Ok(ev)
    }

    /// All events in one stream, oldest first.
    pub fn stream<'a>(&'a self, stream: &'a str) -> impl Iterator<Item = &'a LedgerEvent> + 'a {
        self.events.iter().filter(move |e| e.stream == stream)
    }

    /// Stream events up to and including `version` (time travel).
    pub fn stream_until<'a>(&'a self, stream: &'a str, version: u64) -> impl Iterator<Item = &'a LedgerEvent> + 'a {
        self.stream(stream).filter(move |e| e.version <= version)
    }

    /// Events with `seq > cursor` (subscription catch-up).
    pub fn since(&self, cursor: u64) -> &[LedgerEvent] {
        let idx = self.events.partition_point(|e| e.seq <= cursor);
        &self.events[idx..]
    }

    /// Distinct stream ids starting with `prefix` (e.g. `"surface:"`).
    pub fn streams_with_prefix(&self, prefix: &str) -> Vec<String> {
        self.versions
            .keys()
            .filter(|k| k.starts_with(prefix))
            .cloned()
            .collect()
    }

    fn snapshot_path(&self, stream: &str) -> Option<PathBuf> {
        let dir = self.path.as_ref()?.parent()?.join(SNAPSHOT_DIR);
        let safe: String = stream
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
            .collect();
        Some(dir.join(format!("{safe}.json")))
    }

    /// Persists a projection snapshot for `stream` at `version` (no-op for in-memory ledgers).
    pub fn save_snapshot(&self, stream: &str, version: u64, state: &Value) -> Result<(), LedgerError> {
        let Some(path) = self.snapshot_path(stream) else {
            return Ok(());
        };
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(|e| LedgerError::Io(e.to_string()))?;
        }
        let body = serde_json::json!({ "stream": stream, "version": version, "state": state });
        let raw = serde_json::to_string(&body).map_err(|e| LedgerError::Codec(e.to_string()))?;
        fs::write(path, raw).map_err(|e| LedgerError::Io(e.to_string()))
    }

    /// Loads the latest snapshot `(version, state)` for `stream`, if any.
    pub fn load_snapshot(&self, stream: &str) -> Option<(u64, Value)> {
        let raw = fs::read_to_string(self.snapshot_path(stream)?).ok()?;
        let v: Value = serde_json::from_str(&raw).ok()?;
        Some((v.get("version")?.as_u64()?, v.get("state")?.clone()))
    }
}
