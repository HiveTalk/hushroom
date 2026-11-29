//! Deterministic in-memory [`WorkspaceFs`] (`MemoryFs`) with logical [`FsMTime`] clock,
//! symlink resolution, atomic mutations, and instant zero-sleep watcher event delivery.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use super::{FsDirEntry, FsEvent, FsEventKind, FsMTime, FsMetadata, FsWatcherHandle, WorkspaceFs};

const MAX_SYMLINK_HOPS: usize = 16;

#[derive(Clone, Debug)]
enum MemNode {
    Dir { mtime: FsMTime },
    File { bytes: Vec<u8>, mtime: FsMTime },
    Symlink { target: String, mtime: FsMTime },
}

struct MemorySubscriber {
    root_norm: String,
    tx: mpsc::Sender<FsEvent>,
}

struct MemoryFsInner {
    clock: u64,
    nodes: BTreeMap<String, MemNode>,
    subscribers: Vec<MemorySubscriber>,
}

/// Thread-safe, deterministic in-memory virtual filesystem for fast offline harness tests and
/// isolated sandbox overlays.
#[derive(Clone)]
pub struct MemoryFs {
    inner: Arc<Mutex<MemoryFsInner>>,
}

impl Default for MemoryFs {
    fn default() -> Self {
        Self::new()
    }
}

impl MemoryFs {
    pub fn new() -> Self {
        let mut nodes = BTreeMap::new();
        nodes.insert("/".to_string(), MemNode::Dir { mtime: FsMTime::synthetic(1) });
        Self {
            inner: Arc::new(Mutex::new(MemoryFsInner {
                clock: 1,
                nodes,
                subscribers: Vec::new(),
            })),
        }
    }

    /// Populates a deterministic virtual workspace at `root` from `(rel_path, contents)` pairs.
    pub fn from_files(root: impl AsRef<Path>, files: &[(&str, &str)]) -> Self {
        let fs = Self::new();
        let root_ref = root.as_ref();
        let _ = fs.create_dir_all(root_ref);
        for (rel, content) in files {
            let full = root_ref.join(rel);
            let _ = fs.write_atomic(&full, content.as_bytes());
        }
        fs
    }

    fn norm(path: &Path) -> String {
        let raw = path.to_string_lossy().replace('\\', "/");
        let mut parts: Vec<&str> = Vec::new();
        let has_drive = raw.as_bytes().get(1) == Some(&b':');
        for seg in raw.split('/') {
            match seg {
                "" | "." => {}
                ".." => {
                    if parts.len() > usize::from(has_drive) {
                        parts.pop();
                    }
                }
                other => parts.push(other),
            }
        }
        if parts.is_empty() {
            "/".to_string()
        } else if has_drive {
            parts.join("/")
        } else {
            format!("/{}", parts.join("/"))
        }
    }

    fn parent_norm(norm: &str) -> Option<String> {
        if norm == "/" || (!norm.starts_with('/') && !norm.contains('/')) {
            return None;
        }
        match norm.rfind('/') {
            Some(0) => Some("/".to_string()),
            Some(idx) => Some(norm[..idx].to_string()),
            None => None,
        }
    }

    fn ensure_dirs_locked(inner: &mut MemoryFsInner, norm_dir: &str) {
        if norm_dir == "/" || norm_dir.is_empty() {
            return;
        }
        let mut chain = Vec::new();
        let mut cur = Some(norm_dir.to_string());
        while let Some(c) = cur {
            if inner.nodes.contains_key(&c) {
                break;
            }
            cur = Self::parent_norm(&c);
            chain.push(c);
        }
        for dir in chain.into_iter().rev() {
            inner.clock += 1;
            let mt = FsMTime::synthetic(inner.clock);
            inner.nodes.insert(dir, MemNode::Dir { mtime: mt });
        }
    }

    fn resolve_locked(inner: &MemoryFsInner, norm: &str, hops: usize) -> Result<String, String> {
        if hops > MAX_SYMLINK_HOPS {
            return Err(format!("Symlink cycle detected resolving `{norm}`"));
        }
        match inner.nodes.get(norm) {
            Some(MemNode::Symlink { target, .. }) => {
                let resolved = if target.starts_with('/') || target.as_bytes().get(1) == Some(&b':') {
                    Self::norm(Path::new(target))
                } else if let Some(parent) = Self::parent_norm(norm) {
                    Self::norm(&Path::new(&parent).join(target))
                } else {
                    Self::norm(Path::new(target))
                };
                Self::resolve_locked(inner, &resolved, hops + 1)
            }
            Some(_) => Ok(norm.to_string()),
            None => Err(format!("Path not found in MemoryFs: `{norm}`")),
        }
    }

    fn notify_locked(
        inner: &mut MemoryFsInner,
        norm_path: &str,
        kind: FsEventKind,
        mtime: Option<FsMTime>,
    ) {
        inner.subscribers.retain(|sub| {
            let under_root = sub.root_norm == "/"
                || norm_path == sub.root_norm
                || norm_path
                    .strip_prefix(&sub.root_norm)
                    .is_some_and(|rest| rest.starts_with('/'));
            if !under_root {
                return true;
            }
            let ev = FsEvent { path: PathBuf::from(norm_path), kind, mtime };
            sub.tx.send(ev).is_ok()
        });
    }
}

impl WorkspaceFs for MemoryFs {
    fn metadata(&self, path: &Path) -> Result<FsMetadata, String> {
        let inner = self.inner.lock().map_err(|_| "MemoryFs poisoned")?;
        let norm = Self::norm(path);
        let is_symlink = matches!(inner.nodes.get(&norm), Some(MemNode::Symlink { .. }));
        let target_key = Self::resolve_locked(&inner, &norm, 0)?;
        match inner.nodes.get(&target_key) {
            Some(MemNode::Dir { mtime }) => Ok(FsMetadata {
                is_dir: true,
                is_symlink,
                len: 0,
                mtime: *mtime,
            }),
            Some(MemNode::File { bytes, mtime }) => Ok(FsMetadata {
                is_dir: false,
                is_symlink,
                len: bytes.len() as u64,
                mtime: *mtime,
            }),
            _ => Err(format!("Cannot stat `{}`", path.display())),
        }
    }

    fn read_bytes(&self, path: &Path) -> Result<(Vec<u8>, FsMTime), String> {
        let inner = self.inner.lock().map_err(|_| "MemoryFs poisoned")?;
        let norm = Self::norm(path);
        let target_key = Self::resolve_locked(&inner, &norm, 0)?;
        match inner.nodes.get(&target_key) {
            Some(MemNode::File { bytes, mtime }) => Ok((bytes.clone(), *mtime)),
            Some(MemNode::Dir { .. }) => Err(format!("`{}` is a directory", path.display())),
            _ => Err(format!("Cannot read `{}`", path.display())),
        }
    }

    fn write_atomic(&self, path: &Path, bytes: &[u8]) -> Result<FsMTime, String> {
        let mut inner = self.inner.lock().map_err(|_| "MemoryFs poisoned")?;
        let norm = Self::norm(path);
        if matches!(inner.nodes.get(&norm), Some(MemNode::Dir { .. })) {
            return Err(format!("Cannot overwrite directory `{}` with file", path.display()));
        }
        if let Some(parent) = Self::parent_norm(&norm) {
            Self::ensure_dirs_locked(&mut inner, &parent);
        }
        let existed = inner.nodes.contains_key(&norm);
        inner.clock += 1;
        let mtime = FsMTime::synthetic(inner.clock);
        inner.nodes.insert(norm.clone(), MemNode::File { bytes: bytes.to_vec(), mtime });
        let kind = if existed { FsEventKind::Modified } else { FsEventKind::Created };
        Self::notify_locked(&mut inner, &norm, kind, Some(mtime));
        Ok(mtime)
    }

    fn create_dir_all(&self, path: &Path) -> Result<(), String> {
        let mut inner = self.inner.lock().map_err(|_| "MemoryFs poisoned")?;
        let norm = Self::norm(path);
        if matches!(inner.nodes.get(&norm), Some(MemNode::File { .. })) {
            return Err(format!("Cannot create directory over file `{}`", path.display()));
        }
        let existed = inner.nodes.contains_key(&norm);
        Self::ensure_dirs_locked(&mut inner, &norm);
        if !existed {
            let mt = FsMTime::synthetic(inner.clock);
            Self::notify_locked(&mut inner, &norm, FsEventKind::Created, Some(mt));
        }
        Ok(())
    }

    fn remove_file(&self, path: &Path) -> Result<(), String> {
        let mut inner = self.inner.lock().map_err(|_| "MemoryFs poisoned")?;
        let norm = Self::norm(path);
        match inner.nodes.get(&norm) {
            Some(MemNode::File { .. } | MemNode::Symlink { .. }) => {
                inner.nodes.remove(&norm);
                Self::notify_locked(&mut inner, &norm, FsEventKind::Removed, None);
                Ok(())
            }
            Some(MemNode::Dir { .. }) => Err(format!("`{}` is a directory", path.display())),
            None => Err(format!("File `{}` does not exist", path.display())),
        }
    }

    fn remove_dir_all(&self, path: &Path) -> Result<(), String> {
        let mut inner = self.inner.lock().map_err(|_| "MemoryFs poisoned")?;
        let norm = Self::norm(path);
        let prefix = format!("{norm}/");
        let keys: Vec<String> = inner
            .nodes
            .keys()
            .filter(|k| *k == &norm || k.starts_with(&prefix))
            .cloned()
            .collect();
        if keys.is_empty() {
            return Err(format!("Directory `{}` does not exist", path.display()));
        }
        for k in keys {
            inner.nodes.remove(&k);
            Self::notify_locked(&mut inner, &k, FsEventKind::Removed, None);
        }
        Ok(())
    }

    fn rename(&self, from: &Path, to: &Path) -> Result<(), String> {
        let mut inner = self.inner.lock().map_err(|_| "MemoryFs poisoned")?;
        let from_norm = Self::norm(from);
        let to_norm = Self::norm(to);
        if let Some(parent) = Self::parent_norm(&to_norm) {
            Self::ensure_dirs_locked(&mut inner, &parent);
        }
        let prefix = format!("{from_norm}/");
        let keys: Vec<String> = inner
            .nodes
            .keys()
            .filter(|k| *k == &from_norm || k.starts_with(&prefix))
            .cloned()
            .collect();
        if keys.is_empty() {
            return Err(format!("Source `{}` does not exist", from.display()));
        }
        inner.clock += 1;
        let mt = FsMTime::synthetic(inner.clock);
        for old_key in keys {
            if let Some(mut node) = inner.nodes.remove(&old_key) {
                let new_key = if old_key == from_norm {
                    to_norm.clone()
                } else {
                    format!("{to_norm}{}", &old_key[from_norm.len()..])
                };
                match &mut node {
                    MemNode::Dir { mtime }
                    | MemNode::File { mtime, .. }
                    | MemNode::Symlink { mtime, .. } => *mtime = mt,
                }
                inner.nodes.insert(new_key.clone(), node);
                Self::notify_locked(&mut inner, &old_key, FsEventKind::Removed, None);
                Self::notify_locked(&mut inner, &new_key, FsEventKind::Created, Some(mt));
            }
        }
        Ok(())
    }

    fn create_symlink(&self, link: &Path, target: &Path) -> Result<(), String> {
        let mut inner = self.inner.lock().map_err(|_| "MemoryFs poisoned")?;
        let norm = Self::norm(link);
        if let Some(parent) = Self::parent_norm(&norm) {
            Self::ensure_dirs_locked(&mut inner, &parent);
        }
        inner.clock += 1;
        let mtime = FsMTime::synthetic(inner.clock);
        inner.nodes.insert(
            norm.clone(),
            MemNode::Symlink {
                target: target.to_string_lossy().replace('\\', "/"),
                mtime,
            },
        );
        Self::notify_locked(&mut inner, &norm, FsEventKind::Created, Some(mtime));
        Ok(())
    }

    fn read_dir(&self, dir: &Path) -> Result<Vec<FsDirEntry>, String> {
        let inner = self.inner.lock().map_err(|_| "MemoryFs poisoned")?;
        let norm = Self::norm(dir);
        let resolved_dir = Self::resolve_locked(&inner, &norm, 0)?;
        if !matches!(inner.nodes.get(&resolved_dir), Some(MemNode::Dir { .. })) {
            return Err(format!("`{}` is not a directory", dir.display()));
        }
        let prefix = if resolved_dir == "/" {
            "/".to_string()
        } else {
            format!("{resolved_dir}/")
        };
        let mut out = Vec::new();
        for (key, node) in &inner.nodes {
            if key == &resolved_dir {
                continue;
            }
            let Some(rest) = key.strip_prefix(&prefix) else {
                continue;
            };
            if rest.is_empty() || rest.contains('/') {
                continue;
            }
            let is_symlink = matches!(node, MemNode::Symlink { .. });
            let is_dir = match node {
                MemNode::Dir { .. } => true,
                MemNode::File { .. } => false,
                MemNode::Symlink { .. } => Self::resolve_locked(&inner, key, 0)
                    .ok()
                    .and_then(|rk| inner.nodes.get(&rk))
                    .is_some_and(|n| matches!(n, MemNode::Dir { .. })),
            };
            out.push(FsDirEntry {
                name: rest.to_string(),
                path: PathBuf::from(key),
                is_dir,
                is_symlink,
            });
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    fn watch(&self, root: &Path, _debounce: Duration) -> Box<dyn FsWatcherHandle> {
        let (tx, rx) = mpsc::channel();
        let root_norm = Self::norm(root);
        if let Ok(mut inner) = self.inner.lock() {
            inner.subscribers.push(MemorySubscriber { root_norm, tx });
        }
        Box::new(MemoryFsWatcher { rx })
    }
}

struct MemoryFsWatcher {
    rx: mpsc::Receiver<FsEvent>,
}

impl FsWatcherHandle for MemoryFsWatcher {
    fn drain_events(&mut self) -> Vec<FsEvent> {
        let mut coalesced: BTreeMap<PathBuf, FsEvent> = BTreeMap::new();
        while let Ok(ev) = self.rx.try_recv() {
            coalesced.insert(ev.path.clone(), ev);
        }
        coalesced.into_values().collect()
    }
}
