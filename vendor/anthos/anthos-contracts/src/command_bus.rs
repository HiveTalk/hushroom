//! Cross-process Window Command Bus (`anthos-contracts::command_bus`).
//!
//! Brings `get-bb/bb`'s UI / CLI / SDK command symmetry to Anthos without adding external crates
//! or platform-specific socket quirks: `anthos-hub` (CLI + MCP) appends typed [`CommandEnvelope`]
//! lines to `<state_dir>/command_bus.jsonl`, and any live GPUI `SuiteWindow` drains new envelopes,
//! dispatches them through the exact same `SiteAction` / workspace handlers used by keyboard & mouse
//! interactions, and writes an atomic [`CommandAck`] to `<state_dir>/command_replies/<id>.json`.

use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const COMMAND_BUS_FILE: &str = "command_bus.jsonl";
pub const COMMAND_REPLIES_DIR: &str = "command_replies";
const MAX_BUS_FILE_BYTES: u64 = 512 * 1024;

/// Typed commands that CLI, MCP, or companion processes can dispatch to a live Anthos GPUI window.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WindowCommand {
    /// Health check returning live window metadata.
    Ping,
    /// Returns a structured snapshot of open windows, active surface, and workspace root.
    InspectState,
    /// Navigates the active window to a named surface (`chat`, `notes`, `whiteboards`, `code`,
    /// `git`, `projects`, `workflows`, `relay`, `finance`, `handbook`, `settings`, `launcher`).
    OpenSurface { surface: String },
    /// Opens a workspace file in the Code IDE surface (optionally jumping to 1-based `line`).
    OpenFile {
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        line: Option<u32>,
    },
    /// Opens or focuses a companion shell window (`agent-studio`, `rebuzz`, `finance`, `handbook`).
    LaunchCompanion { mode: String },
    /// Submits a prompt to the Chat/Agent surface (or focuses the requested surface first).
    SubmitPrompt {
        prompt: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        surface: Option<String>,
    },
    /// Triggers a named workflow or playbook in the running desktop suite.
    TriggerWorkflow {
        workflow_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input: Option<String>,
    },
}

/// Wire envelope appended as a single JSON line to `command_bus.jsonl`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandEnvelope {
    pub id: String,
    pub sender_pid: u32,
    pub sender: String,
    pub created_at_ms: u64,
    pub command: WindowCommand,
}

/// Structured response written atomically by the live GPUI window upon handling a command.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CommandAck {
    pub id: String,
    pub handler_pid: u32,
    pub handled_at_ms: u64,
    pub ok: bool,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

/// File-backed cross-process command bus rooted in an Anthos `state_dir`.
#[derive(Clone, Debug)]
pub struct CommandBus {
    state_dir: PathBuf,
}

impl CommandBus {
    pub fn open(state_dir: impl Into<PathBuf>) -> Self {
        Self {
            state_dir: state_dir.into(),
        }
    }

    pub fn state_dir(&self) -> &Path {
        &self.state_dir
    }

    pub fn bus_path(&self) -> PathBuf {
        self.state_dir.join(COMMAND_BUS_FILE)
    }

    pub fn reply_dir(&self) -> PathBuf {
        self.state_dir.join(COMMAND_REPLIES_DIR)
    }

    pub fn reply_path(&self, command_id: &str) -> PathBuf {
        let safe = sanitize_id(command_id);
        self.reply_dir().join(format!("{safe}.json"))
    }

    /// Returns the current byte length of `command_bus.jsonl` so a newly booted window only
    /// processes commands sent after it started.
    pub fn current_offset(&self) -> u64 {
        fs::metadata(self.bus_path()).map(|m| m.len()).unwrap_or(0)
    }

    /// Enqueues a [`WindowCommand`] onto the bus and returns the persisted [`CommandEnvelope`].
    pub fn enqueue(
        &self,
        sender: impl Into<String>,
        command: WindowCommand,
    ) -> Result<CommandEnvelope, String> {
        fs::create_dir_all(&self.state_dir).map_err(|e| format!("create state_dir: {e}"))?;
        let path = self.bus_path();
        if fs::metadata(&path).map_or(false, |m| m.len() > MAX_BUS_FILE_BYTES) {
            let _ = fs::write(&path, b"");
        }
        let env = CommandEnvelope {
            id: next_command_id(),
            sender_pid: std::process::id(),
            sender: sender.into(),
            created_at_ms: unix_time_ms(),
            command,
        };
        let line = serde_json::to_string(&env).map_err(|e| format!("serialize command: {e}"))?;
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|e| format!("open command bus: {e}"))?;
        writeln!(file, "{line}").map_err(|e| format!("append command bus: {e}"))?;
        let _ = file.flush();
        Ok(env)
    }

    /// Reads all new [`CommandEnvelope`] entries appended after `*byte_offset`, advancing
    /// `*byte_offset` (and resetting to `0` if the bus file was truncated/rotated).
    pub fn poll_since(&self, byte_offset: &mut u64) -> Vec<CommandEnvelope> {
        let path = self.bus_path();
        let Ok(meta) = fs::metadata(&path) else {
            return Vec::new();
        };
        if meta.len() < *byte_offset {
            *byte_offset = 0;
        }
        if meta.len() == *byte_offset {
            return Vec::new();
        }
        let Ok(mut file) = fs::File::open(&path) else {
            return Vec::new();
        };
        if file.seek(SeekFrom::Start(*byte_offset)).is_err() {
            return Vec::new();
        }
        let mut buf = String::new();
        if file.read_to_string(&mut buf).is_err() {
            return Vec::new();
        }
        *byte_offset += buf.len() as u64;
        buf.lines()
            .filter_map(|line| serde_json::from_str::<CommandEnvelope>(line).ok())
            .collect()
    }

    /// Atomically persists a [`CommandAck`] so waiting CLI/MCP callers never observe partial JSON.
    pub fn write_ack(&self, ack: &CommandAck) -> Result<PathBuf, String> {
        let dir = self.reply_dir();
        fs::create_dir_all(&dir).map_err(|e| format!("create reply_dir: {e}"))?;
        let final_path = self.reply_path(&ack.id);
        let tmp_path = dir.join(format!("{}.{}.tmp", sanitize_id(&ack.id), std::process::id()));
        let bytes = serde_json::to_vec_pretty(ack).map_err(|e| format!("serialize ack: {e}"))?;
        fs::write(&tmp_path, bytes).map_err(|e| format!("write ack tmp: {e}"))?;
        if fs::rename(&tmp_path, &final_path).is_err() {
            // Windows fallback when destination exists.
            let _ = fs::remove_file(&final_path);
            fs::rename(&tmp_path, &final_path).map_err(|e| format!("rename ack: {e}"))?;
        }
        Ok(final_path)
    }

    /// Polls for the [`CommandAck`] matching `command_id` up to `timeout`.
    pub fn wait_for_ack(&self, command_id: &str, timeout: Duration) -> Option<CommandAck> {
        let path = self.reply_path(command_id);
        let deadline = Instant::now() + timeout;
        loop {
            if let Ok(bytes) = fs::read(&path)
                && let Ok(ack) = serde_json::from_slice::<CommandAck>(&bytes)
            {
                let _ = fs::remove_file(&path);
                return Some(ack);
            }
            if Instant::now() >= deadline {
                return None;
            }
            thread::sleep(Duration::from_millis(15));
        }
    }

    /// Convenience helper: enqueues `command` and optionally waits up to `timeout` for a live reply.
    pub fn send_and_wait(
        &self,
        sender: impl Into<String>,
        command: WindowCommand,
        timeout: Duration,
    ) -> Result<(CommandEnvelope, Option<CommandAck>), String> {
        let env = self.enqueue(sender, command)?;
        let ack = if timeout.is_zero() {
            None
        } else {
            self.wait_for_ack(&env.id, timeout)
        };
        Ok((env, ack))
    }
}

impl CommandAck {
    pub fn ok(id: impl Into<String>, message: impl Into<String>, data: Option<Value>) -> Self {
        Self {
            id: id.into(),
            handler_pid: std::process::id(),
            handled_at_ms: unix_time_ms(),
            ok: true,
            message: message.into(),
            data,
        }
    }

    pub fn err(id: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            handler_pid: std::process::id(),
            handled_at_ms: unix_time_ms(),
            ok: false,
            message: message.into(),
            data: None,
        }
    }
}

fn next_command_id() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    format!("cmd-{}-{}-{seq}", unix_time_ms(), std::process::id())
}

fn unix_time_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn sanitize_id(raw: &str) -> String {
    raw.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_bus_roundtrip_and_atomic_ack() {
        let dir = std::env::temp_dir().join(format!(
            "anthos_cmd_bus_test_{}_{}",
            std::process::id(),
            unix_time_ms()
        ));
        let bus = CommandBus::open(&dir);
        let mut offset = bus.current_offset();

        let env = bus
            .enqueue(
                "anthos-hub-cli",
                WindowCommand::OpenSurface {
                    surface: "code".into(),
                },
            )
            .expect("enqueue");

        let drained = bus.poll_since(&mut offset);
        assert_eq!(drained.len(), 1);
        assert_eq!(drained[0].id, env.id);
        assert_eq!(
            drained[0].command,
            WindowCommand::OpenSurface {
                surface: "code".into()
            }
        );

        let ack = CommandAck::ok(
            &env.id,
            "Switched to Code surface",
            Some(serde_json::json!({ "surface": "code" })),
        );
        bus.write_ack(&ack).expect("write ack");

        let received = bus
            .wait_for_ack(&env.id, Duration::from_millis(200))
            .expect("ack received");
        assert!(received.ok);
        assert_eq!(received.message, "Switched to Code surface");
        assert!(bus.poll_since(&mut offset).is_empty());

        let _ = fs::remove_dir_all(&dir);
    }
}
