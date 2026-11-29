//! Checkout-hash-isolated development environments (`anthos-contracts::checkout_isolation`).
//!
//! Inspired by `get-bb/bb`'s `~/.bb-dev/<checkout-instance>/` isolation model: when self-hosting
//! Anthos across parallel git worktrees, hashing the normalized checkout root yields a
//! deterministic, collision-free `instance_id`, isolated `state_dir`, and non-overlapping local
//! port assignments (`mercury_port`, `remote_workspace_port`, `ipc_bus_port`) so worktree agents
//! never clobber the primary desktop's preferences, memory ledger, or relay state.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Base port ranges for deterministic checkout-isolated local services.
pub const MERCURY_PORT_BASE: u16 = 41_000;
pub const REMOTE_WORKSPACE_PORT_BASE: u16 = 46_000;
pub const IPC_BUS_PORT_BASE: u16 = 51_000;
pub const PORT_SLOT_SPAN: u16 = 5_000;

/// Environment variable enabling checkout-hash state isolation (`1`, `true`, `yes`).
pub const ENV_DEV_ISOLATE: &str = "ANTHOS_DEV_ISOLATE";
/// Optional explicit instance slug overriding the derived checkout hash.
pub const ENV_INSTANCE_ID: &str = "ANTHOS_INSTANCE";
/// Optional explicit state directory override (highest precedence).
pub const ENV_STATE_DIR: &str = "ANTHOS_STATE_DIR";

/// Resolved runtime environment for a single Anthos checkout/worktree.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckoutEnv {
    /// Deterministic instance identifier (e.g. `anthos-a1b2c3d4e5f6` or explicit `ANTHOS_INSTANCE`).
    pub instance_id: String,
    /// Normalized workspace root path used to derive this environment.
    pub workspace_root: PathBuf,
    /// `true` when state is isolated under `<base>/dev-instances/<instance_id>`.
    pub isolated: bool,
    /// Active state directory holding `prefs.anthos`, `ledger.anthoslog.jsonl`, `command_bus.jsonl`, etc.
    pub state_dir: PathBuf,
    /// Deterministic local port for embedded/dev `griffin-mercury` relay.
    pub mercury_port: u16,
    /// Deterministic local port for `RemoteWorkspaceServer`.
    pub remote_workspace_port: u16,
    /// Deterministic local port for optional TCP/WS IPC bridges.
    pub ipc_bus_port: u16,
}

impl CheckoutEnv {
    /// Derives a [`CheckoutEnv`] from `workspace_root` using process environment variables:
    /// - `ANTHOS_STATE_DIR` overrides `state_dir` directly.
    /// - `ANTHOS_INSTANCE` or `ANTHOS_DEV_ISOLATE=1` enables isolated `<base>/dev-instances/<id>`.
    /// - Otherwise returns the shared base state directory with deterministic ports still populated.
    pub fn resolve(workspace_root: &Path) -> Self {
        let base = default_base_state_dir(workspace_root);
        let explicit_dir = env::var(ENV_STATE_DIR)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let explicit_instance = env::var(ENV_INSTANCE_ID)
            .ok()
            .map(|s| sanitize_slug(s.trim()))
            .filter(|s| !s.is_empty());
        let env_isolate = env::var(ENV_DEV_ISOLATE)
            .ok()
            .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"));

        Self::resolve_with_options(
            workspace_root,
            &base,
            explicit_dir.as_deref(),
            explicit_instance.as_deref(),
            env_isolate,
        )
    }

    /// Always constructs an isolated checkout environment under `<base_state_dir>/dev-instances/<slug>`.
    pub fn isolated_for(workspace_root: &Path, base_state_dir: &Path) -> Self {
        Self::resolve_with_options(workspace_root, base_state_dir, None, None, true)
    }

    /// Pure deterministic constructor (ideal for tests and explicit callers).
    pub fn resolve_with_options(
        workspace_root: &Path,
        base_state_dir: &Path,
        explicit_state_dir: Option<&Path>,
        explicit_instance: Option<&str>,
        isolate: bool,
    ) -> Self {
        let norm_root = normalize_checkout_path(workspace_root);
        let hash = fnv1a_64(norm_root.as_bytes());
        let folder = workspace_root
            .file_name()
            .and_then(|n| n.to_str())
            .map(sanitize_slug)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "anthos".to_string());

        let instance_id = explicit_instance
            .map(sanitize_slug)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("{folder}-{hash:012x}"));

        let slot = (fnv1a_64(instance_id.as_bytes()) % u64::from(PORT_SLOT_SPAN)) as u16;
        let isolated = explicit_state_dir.is_none() && (isolate || explicit_instance.is_some());
        let state_dir = if let Some(explicit) = explicit_state_dir {
            explicit.to_path_buf()
        } else if isolated {
            base_state_dir.join("dev-instances").join(&instance_id)
        } else {
            base_state_dir.to_path_buf()
        };

        Self {
            instance_id,
            workspace_root: workspace_root.to_path_buf(),
            isolated,
            state_dir,
            mercury_port: MERCURY_PORT_BASE + slot,
            remote_workspace_port: REMOTE_WORKSPACE_PORT_BASE + slot,
            ipc_bus_port: IPC_BUS_PORT_BASE + slot,
        }
    }

    /// Path to the cross-process Window Command Bus JSONL file for this environment.
    pub fn ipc_bus_path(&self) -> PathBuf {
        self.state_dir.join("command_bus.jsonl")
    }

    /// Directory holding atomic per-command acknowledgement JSON files.
    pub fn ipc_reply_dir(&self) -> PathBuf {
        self.state_dir.join("command_replies")
    }

    /// Path to the enrolled remote hosts registry for this environment.
    pub fn enrolled_hosts_path(&self) -> PathBuf {
        self.state_dir.join("enrolled_hosts.json")
    }
}

/// Resolves the active state directory for `workspace_root`, ensuring the directory exists.
///
/// Shared by `anthos-state::default_state_dir()` and `anthos-hub::resolve_state_dir()` so GPUI,
/// headless CLI, and stdio MCP always target the exact same default or isolated checkout ledger.
pub fn resolve_state_dir_for(workspace_root: &Path, explicit_override: Option<&Path>) -> PathBuf {
    let dir = if let Some(explicit) = explicit_override {
        explicit.to_path_buf()
    } else {
        CheckoutEnv::resolve(workspace_root).state_dir
    };
    let _ = fs::create_dir_all(&dir);
    dir
}

/// Base OS-specific state directory before checkout isolation is applied.
pub fn default_base_state_dir(workspace_root: &Path) -> PathBuf {
    if let Ok(local) = env::var("LOCALAPPDATA")
        && !local.trim().is_empty()
    {
        return PathBuf::from(local).join("Anthos");
    }
    if let Ok(home) = env::var("HOME")
        && !home.trim().is_empty()
    {
        return PathBuf::from(home).join(".config").join("anthos");
    }
    workspace_root.join(".anthos-state")
}

/// Normalizes a checkout path for stable cross-invocation hashing (canonicalize when available,
/// forward slashes, trimmed trailing slash, lowercase on Windows).
pub fn normalize_checkout_path(path: &Path) -> String {
    let resolved = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mut s = resolved.to_string_lossy().replace('\\', "/");
    if let Some(stripped) = s.strip_prefix("//?/") {
        s = stripped.to_string();
    }
    while s.len() > 1 && s.ends_with('/') {
        s.pop();
    }
    if cfg!(windows) {
        s.to_ascii_lowercase()
    } else {
        s
    }
}

fn sanitize_slug(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_dash = false;
    for ch in raw.chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() {
            out.push(lower);
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.len() > 32 {
        out.truncate(32);
    }
    out
}

/// 64-bit FNV-1a hash (pure-std, deterministic across runs and platforms).
fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn isolated_checkouts_derive_distinct_dirs_and_ports() {
        let base = Path::new("/tmp/anthos-base");
        let wt_a = Path::new("/work/anthos-main");
        let wt_b = Path::new("/work/anthos-feature-a");

        let env_a = CheckoutEnv::isolated_for(wt_a, base);
        let env_a2 = CheckoutEnv::isolated_for(wt_a, base);
        let env_b = CheckoutEnv::isolated_for(wt_b, base);

        assert_eq!(env_a, env_a2);
        assert!(env_a.isolated);
        assert_ne!(env_a.instance_id, env_b.instance_id);
        assert_ne!(env_a.state_dir, env_b.state_dir);
        assert!(env_a.state_dir.starts_with(base.join("dev-instances")));
        assert!(env_a.mercury_port >= MERCURY_PORT_BASE);
        assert!(env_a.remote_workspace_port >= REMOTE_WORKSPACE_PORT_BASE);
        assert!(env_a.ipc_bus_port >= IPC_BUS_PORT_BASE);
        assert_ne!(env_a.mercury_port, env_b.mercury_port);
    }

    #[test]
    fn non_isolated_uses_base_state_dir_and_explicit_override_wins() {
        let base = Path::new("/tmp/anthos-base");
        let wt = Path::new("/work/anthos");
        let shared = CheckoutEnv::resolve_with_options(wt, base, None, None, false);
        assert!(!shared.isolated);
        assert_eq!(shared.state_dir, base);

        let custom = Path::new("/custom/state");
        let overridden = CheckoutEnv::resolve_with_options(wt, base, Some(custom), Some("dev1"), true);
        assert!(!overridden.isolated);
        assert_eq!(overridden.state_dir, custom);
        assert_eq!(overridden.instance_id, "dev1");
    }
}
