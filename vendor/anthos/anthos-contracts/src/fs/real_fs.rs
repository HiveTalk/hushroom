//! OS-backed [`WorkspaceFs`] (`RealFs`) with sibling temp-rename atomic writes and
//! `100ms`-coalesced background directory tree watching.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime};

use super::{FsDirEntry, FsEvent, FsEventKind, FsMTime, FsMetadata, FsWatcherHandle, WorkspaceFs};

static NEXT_WRITE_SEQ: AtomicU64 = AtomicU64::new(1);

/// Production OS filesystem implementation of [`WorkspaceFs`].
#[derive(Clone, Copy, Debug, Default)]
pub struct RealFs;

impl RealFs {
    fn stat_mtime(meta: &fs::Metadata, generation: u64) -> FsMTime {
        let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        FsMTime::from_system_time(modified, generation)
    }
}

impl WorkspaceFs for RealFs {
    fn is_real_fs(&self) -> bool {
        true
    }

    fn metadata(&self, path: &Path) -> Result<FsMetadata, String> {
        let sym_meta =
            fs::symlink_metadata(path).map_err(|e| format!("Cannot stat `{}`: {e}", path.display()))?;
        let is_symlink = sym_meta.file_type().is_symlink();
        let target_meta = if is_symlink {
            fs::metadata(path).unwrap_or(sym_meta)
        } else {
            sym_meta
        };
        Ok(FsMetadata {
            is_dir: target_meta.is_dir(),
            is_symlink,
            len: target_meta.len(),
            mtime: Self::stat_mtime(&target_meta, 0),
        })
    }

    fn read_bytes(&self, path: &Path) -> Result<(Vec<u8>, FsMTime), String> {
        let meta =
            fs::metadata(path).map_err(|e| format!("Cannot stat `{}`: {e}", path.display()))?;
        let mtime = Self::stat_mtime(&meta, 0);
        let bytes =
            fs::read(path).map_err(|e| format!("Cannot read `{}`: {e}", path.display()))?;
        Ok((bytes, mtime))
    }

    fn write_atomic(&self, path: &Path, bytes: &[u8]) -> Result<FsMTime, String> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Cannot create parent dir `{}`: {e}", parent.display()))?;
        }
        let seq = NEXT_WRITE_SEQ.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("buffer");
        let tmp_name = format!(".{file_name}.anthos-tmp-{pid}-{seq}");
        let tmp_path = path.with_file_name(tmp_name);

        let write_tmp = (|| -> Result<(), std::io::Error> {
            let mut f = File::create(&tmp_path)?;
            f.write_all(bytes)?;
            f.flush()?;
            Ok(())
        })();

        if write_tmp.is_ok() {
            if fs::rename(&tmp_path, path).is_err() {
                let _ = fs::remove_file(&tmp_path);
                fs::write(path, bytes)
                    .map_err(|e| format!("Failed writing `{}`: {e}", path.display()))?;
            }
        } else {
            let _ = fs::remove_file(&tmp_path);
            fs::write(path, bytes)
                .map_err(|e| format!("Failed writing `{}`: {e}", path.display()))?;
        }

        let meta =
            fs::metadata(path).map_err(|e| format!("Cannot stat `{}`: {e}", path.display()))?;
        Ok(Self::stat_mtime(&meta, seq))
    }

    fn create_dir_all(&self, path: &Path) -> Result<(), String> {
        fs::create_dir_all(path)
            .map_err(|e| format!("Failed creating directory `{}`: {e}", path.display()))
    }

    fn remove_file(&self, path: &Path) -> Result<(), String> {
        fs::remove_file(path).map_err(|e| format!("Failed deleting `{}`: {e}", path.display()))
    }

    fn remove_dir_all(&self, path: &Path) -> Result<(), String> {
        fs::remove_dir_all(path)
            .map_err(|e| format!("Failed deleting directory `{}`: {e}", path.display()))
    }

    fn rename(&self, from: &Path, to: &Path) -> Result<(), String> {
        if let Some(parent) = to.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Cannot create parent dir `{}`: {e}", parent.display()))?;
        }
        fs::rename(from, to).map_err(|e| {
            format!(
                "Failed renaming `{}` -> `{}`: {e}",
                from.display(),
                to.display()
            )
        })
    }

    fn create_symlink(&self, link: &Path, target: &Path) -> Result<(), String> {
        if let Some(parent) = link.parent()
            && !parent.as_os_str().is_empty()
        {
            let _ = fs::create_dir_all(parent);
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(target, link)
                .map_err(|e| format!("Failed creating symlink `{}`: {e}", link.display()))
        }
        #[cfg(windows)]
        {
            let is_dir = fs::metadata(target).map(|m| m.is_dir()).unwrap_or(false);
            let res = if is_dir {
                std::os::windows::fs::symlink_dir(target, link)
            } else {
                std::os::windows::fs::symlink_file(target, link)
            };
            res.map_err(|e| format!("Failed creating symlink `{}`: {e}", link.display()))
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = target;
            Err(format!(
                "Symlinks are unsupported on this platform (`{}`)",
                link.display()
            ))
        }
    }

    fn read_dir(&self, dir: &Path) -> Result<Vec<FsDirEntry>, String> {
        let rd =
            fs::read_dir(dir).map_err(|e| format!("Cannot read directory `{}`: {e}", dir.display()))?;
        let mut out = Vec::new();
        for entry in rd.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let ft = entry.file_type().ok();
            let is_symlink = ft.as_ref().is_some_and(fs::FileType::is_symlink);
            let is_dir = if is_symlink {
                fs::metadata(&path).map(|m| m.is_dir()).unwrap_or(false)
            } else {
                ft.as_ref().is_some_and(fs::FileType::is_dir)
            };
            out.push(FsDirEntry {
                name: name.to_string(),
                path,
                is_dir,
                is_symlink,
            });
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    fn watch(&self, root: &Path, debounce: Duration) -> Box<dyn FsWatcherHandle> {
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = stop.clone();
        let root_buf = root.to_path_buf();
        let interval = debounce.max(Duration::from_millis(100));
        let (tx, rx) = mpsc::channel::<Vec<FsEvent>>();

        let join = thread::Builder::new()
            .name("anthos-fs-watch".into())
            .spawn(move || {
                let mut baseline = snapshot_watch_tree(&root_buf);
                while !stop_bg.load(Ordering::Relaxed) {
                    thread::sleep(interval);
                    if stop_bg.load(Ordering::Relaxed) {
                        break;
                    }
                    let next = snapshot_watch_tree(&root_buf);
                    let events = diff_watch_trees(&baseline, &next);
                    baseline = next;
                    if !events.is_empty() && tx.send(events).is_err() {
                        break;
                    }
                }
            })
            .ok();

        Box::new(RealFsWatcher { stop, rx, join })
    }
}

struct RealFsWatcher {
    stop: Arc<AtomicBool>,
    rx: mpsc::Receiver<Vec<FsEvent>>,
    join: Option<JoinHandle<()>>,
}

impl FsWatcherHandle for RealFsWatcher {
    fn drain_events(&mut self) -> Vec<FsEvent> {
        let mut coalesced: BTreeMap<PathBuf, FsEvent> = BTreeMap::new();
        while let Ok(batch) = self.rx.try_recv() {
            for ev in batch {
                coalesced.insert(ev.path.clone(), ev);
            }
        }
        coalesced.into_values().collect()
    }
}

impl Drop for RealFsWatcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.join.take();
    }
}

const SKIP_WATCH_DIRS: &[&str] = &[
    ".git",
    "target",
    "node_modules",
    ".anthos-state",
    ".vs",
    ".idea",
    "dist",
    "build",
];

fn snapshot_watch_tree(root: &Path) -> BTreeMap<PathBuf, FsMTime> {
    let mut map = BTreeMap::new();
    walk_watch(root, 0, &mut map);
    map
}

fn walk_watch(dir: &Path, depth: usize, out: &mut BTreeMap<PathBuf, FsMTime>) {
    if depth > 8 || out.len() >= 12_000 {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        if out.len() >= 12_000 {
            return;
        }
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_dir() {
            if !SKIP_WATCH_DIRS.contains(&name) {
                walk_watch(&path, depth + 1, out);
            }
        } else {
            let mtime = RealFs::stat_mtime(&meta, 0);
            out.insert(path, mtime);
        }
    }
}

fn diff_watch_trees(
    prev: &BTreeMap<PathBuf, FsMTime>,
    next: &BTreeMap<PathBuf, FsMTime>,
) -> Vec<FsEvent> {
    let mut events = Vec::new();
    for (path, mtime) in next {
        match prev.get(path) {
            None => events.push(FsEvent {
                path: path.clone(),
                kind: FsEventKind::Created,
                mtime: Some(*mtime),
            }),
            Some(old) if mtime != old => events.push(FsEvent {
                path: path.clone(),
                kind: FsEventKind::Modified,
                mtime: Some(*mtime),
            }),
            Some(_) => {}
        }
    }
    for path in prev.keys() {
        if !next.contains_key(path) {
            events.push(FsEvent {
                path: path.clone(),
                kind: FsEventKind::Removed,
                mtime: None,
            });
        }
    }
    events
}
