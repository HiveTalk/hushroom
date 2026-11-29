//! Virtual Workspace Filesystem Contract (`WorkspaceFs`, `RealFs`, `MemoryFs`).
//!
//! Provides a GPU-free, deterministic filesystem and file-watching abstraction shared across
//! `anthos-buffer`, `anthos-agent`, and `Studio` so production disk operations (`RealFs`) and
//! deterministic multi-actor harness tests (`MemoryFs`) run against the exact same `MTime`,
//! atomic-write, symlink, and `100ms`-coalesced watcher semantics.

mod memory_fs;
mod real_fs;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

pub use memory_fs::MemoryFs;
pub use real_fs::RealFs;

/// High-resolution modification stamp combining wall/logical nanoseconds with a monotonic
/// generation counter so rapid back-to-back writes within a single OS clock tick never collide.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct FsMTime {
    pub nanos: u128,
    pub generation: u64,
}

impl FsMTime {
    pub fn from_system_time(time: SystemTime, generation: u64) -> Self {
        let nanos = time
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        Self { nanos, generation }
    }

    pub const fn synthetic(step: u64) -> Self {
        Self {
            nanos: (step as u128) * 1_000_000,
            generation: step,
        }
    }

    pub fn is_newer_than(&self, other: &Self) -> bool {
        self > other
    }
}

/// File or directory metadata returned by [`WorkspaceFs::metadata`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FsMetadata {
    pub is_dir: bool,
    pub is_symlink: bool,
    pub len: u64,
    pub mtime: FsMTime,
}

/// Immediate child entry returned by [`WorkspaceFs::read_dir`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FsDirEntry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub is_symlink: bool,
}

/// Coalesced filesystem change classification emitted by [`FsWatcherHandle`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum FsEventKind {
    Created,
    Modified,
    Removed,
    Rescan,
}

/// Single filesystem event observed under a watched workspace root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FsEvent {
    pub path: PathBuf,
    pub kind: FsEventKind,
    pub mtime: Option<FsMTime>,
}

/// Non-blocking handle to a background or in-memory filesystem watcher.
pub trait FsWatcherHandle: Send {
    fn drain_events(&mut self) -> Vec<FsEvent>;
}

/// Binary NUL-byte probe over the leading 8 KiB of a candidate text buffer.
#[inline]
pub fn looks_binary_bytes(bytes: &[u8]) -> bool {
    let probe_len = bytes.len().min(8192);
    bytes[..probe_len].contains(&0)
}

/// Virtual filesystem contract implemented by [`RealFs`] (OS disk) and [`MemoryFs`] (in-memory).
pub trait WorkspaceFs: Send + Sync {
    fn is_real_fs(&self) -> bool {
        false
    }

    fn metadata(&self, path: &Path) -> Result<FsMetadata, String>;

    fn exists(&self, path: &Path) -> bool {
        self.metadata(path).is_ok()
    }

    fn read_bytes(&self, path: &Path) -> Result<(Vec<u8>, FsMTime), String>;

    /// Reads UTF-8 text up to `max_bytes` while rejecting binary files and preserving raw
    /// `\r\n` vs `\n` line endings byte-for-byte.
    fn read_text_lossless(&self, path: &Path, max_bytes: u64) -> Result<(String, FsMTime), String> {
        let meta = self.metadata(path)?;
        if meta.is_dir {
            return Err(format!("`{}` is a directory, not a file.", path.display()));
        }
        if meta.len > max_bytes {
            return Err(format!(
                "File `{}` exceeds {} MiB limit ({} bytes).",
                path.display(),
                (max_bytes / (1024 * 1024)).max(1),
                meta.len
            ));
        }
        let (bytes, mtime) = self.read_bytes(path)?;
        if bytes.len() as u64 > max_bytes {
            return Err(format!(
                "File `{}` exceeds {} MiB limit ({} bytes).",
                path.display(),
                (max_bytes / (1024 * 1024)).max(1),
                bytes.len()
            ));
        }
        if looks_binary_bytes(&bytes) {
            return Err(format!(
                "Binary file `{}` skipped (contains NUL bytes).",
                path.display()
            ));
        }
        let text = String::from_utf8(bytes)
            .map_err(|_| format!("File `{}` is not valid UTF-8.", path.display()))?;
        Ok((text, mtime))
    }

    /// Atomically writes `bytes` to `path` (creating parent directories if needed) and returns
    /// the post-write [`FsMTime`].
    fn write_atomic(&self, path: &Path, bytes: &[u8]) -> Result<FsMTime, String>;

    fn create_dir_all(&self, path: &Path) -> Result<(), String>;

    fn remove_file(&self, path: &Path) -> Result<(), String>;

    fn remove_dir_all(&self, path: &Path) -> Result<(), String>;

    fn rename(&self, from: &Path, to: &Path) -> Result<(), String>;

    fn create_symlink(&self, link: &Path, target: &Path) -> Result<(), String>;

    fn read_dir(&self, dir: &Path) -> Result<Vec<FsDirEntry>, String>;

    fn watch(&self, root: &Path, debounce: Duration) -> Box<dyn FsWatcherHandle>;
}
