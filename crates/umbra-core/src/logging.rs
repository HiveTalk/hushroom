use std::{fs::File, io::Write, path::Path, process::Stdio, sync::OnceLock};

use tracing_subscriber::{filter::LevelFilter, filter::Targets, prelude::*};

pub fn init() {
    // Several tests in one process may call this; the first subscriber stays.
    let _ = tracing_subscriber::registry()
        .with(tracing_subscriber::fmt::layer().with_filter(filter()))
        .try_init();
}

/// Logs to standard error, for a worker whose standard output is for Yapfast.
pub fn init_to_stderr() {
    let _ = tracing_subscriber::registry()
        .with(
            tracing_subscriber::fmt::layer()
                .with_writer(std::io::stderr)
                .with_filter(filter()),
        )
        .try_init();
}

/// Logs to `path`, for desktop runs without an attached console. Each start adds
/// to it; one past [`LOG_FILE_SIZE`] starts over. Falls back to standard output
/// when the file won't open.
pub fn init_to_file(path: &Path) {
    init_desktop(path, false);
}

/// Opens (or rotates) `path` for persistent desktop diagnostics and optionally
/// mirrors logs to stderr when launched from a console/script.
pub fn init_desktop(path: &Path, mirror_stderr: bool) {
    if let Some(directory) = path.parent() {
        let _ = std::fs::create_dir_all(directory);
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|file| {
            if file.metadata()?.len() > LOG_FILE_SIZE {
                file.set_len(0)?;
            }
            Ok(file)
        });
    let Ok(file) = file else {
        return init();
    };
    let writer = file.try_clone().map(std::sync::Mutex::new);
    let _ = LOG_FILE.set(file);
    let Ok(writer) = writer else {
        return init();
    };
    let file_layer = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_writer(writer)
        .with_filter(filter());
    if mirror_stderr {
        let stderr_layer = tracing_subscriber::fmt::layer()
            .with_writer(std::io::stderr)
            .with_filter(filter());
        let _ = tracing_subscriber::registry()
            .with(file_layer)
            .with(stderr_layer)
            .try_init();
    } else {
        let _ = tracing_subscriber::registry().with(file_layer).try_init();
    }
}

/// Where a worker Yapfast starts writes its logs: Yapfast's log file, or Yapfast's
/// own standard error.
pub fn for_worker() -> Stdio {
    LOG_FILE
        .get()
        .and_then(|file| file.try_clone().ok())
        .map_or_else(Stdio::inherit, Stdio::from)
}

/// Writes a crash/panic banner directly to the active log file and syncs it to
/// disk, bypassing `tracing_subscriber` in case a panic unwinds mid-log.
pub fn write_crash_line(message: &str) {
    if let Some(mut file) = LOG_FILE.get() {
        let _ = file.write_all(message.as_bytes());
        let _ = file.sync_all();
    }
}

/// Flushes the log file if file logging is active (e.g., right before abort/panic exit).
pub fn flush() {
    if let Some(file) = LOG_FILE.get() {
        let _ = file.sync_all();
    }
}

static LOG_FILE: OnceLock<File> = OnceLock::new();

const LOG_FILE_SIZE: u64 = 4 << 20;

// Dependency debug logs can contain tokens or message content. Keep them off,
// while still capturing dependency `ERROR` diagnostics in `umbra.log`.
// `UMBRA_LOG=debug` (or `YAPFAST_LOG=debug`) shows Umbra's own debug diagnostics.
fn filter() -> Targets {
    let level = if std::env::var("UMBRA_LOG").is_ok_and(|level| level == "debug")
        || std::env::var("YAPFAST_LOG").is_ok_and(|level| level == "debug")
    {
        LevelFilter::DEBUG
    } else {
        LevelFilter::INFO
    };
    Targets::new()
        .with_default(LevelFilter::ERROR)
        .with_target("umbra", level)
        .with_target("yapfast", level)
        .with_target("umbra_core", level)
        .with_target("umbra_staircase", level)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_captures_umbra_targets_and_dependency_errors() {
        let targets = filter();
        assert!(targets.would_enable("umbra", &tracing::Level::INFO));
        assert!(targets.would_enable("umbra_core", &tracing::Level::INFO));
        assert!(targets.would_enable("umbra_staircase", &tracing::Level::INFO));
        assert!(!targets.would_enable("reqwest", &tracing::Level::INFO));
        assert!(targets.would_enable("reqwest", &tracing::Level::ERROR));
    }
}
