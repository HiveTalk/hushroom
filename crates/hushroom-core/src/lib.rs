//! Hushroom's application state and native network services, independent of the UI.
//! Cordn is the `cordn` Cargo feature.

use anyhow::Context;
/// What a client may use of the Cordn protocol crate directly: parsing and
/// building share links, and the built-in emoji packs. Everything else about
/// an account goes through [`chat`]'s commands and events, so a client never
/// holds the protocol's runtime or store.
#[cfg(feature = "cordn")]
pub mod cordn {
    pub use hushroom_cordn::codec::nip30::{BuiltInPack, Nip30};
    pub use hushroom_cordn::group_ref::GroupRef;
    pub use hushroom_cordn::links;
    pub use hushroom_cordn::nostr::references;
    pub use hushroom_cordn::device_key;
}

pub mod application;
mod audio_io;
pub use audio_io::set_windows_effects;
pub mod backend;
pub mod blocks;
pub mod camera;
pub mod chat;
pub mod cli;
pub mod clock;
pub mod frames;
#[cfg(feature = "cordn")]
pub mod git_links;
pub mod leveling;
pub mod links;
pub mod logging;
pub mod mention;
mod message_search;
pub mod meter;
pub mod network;
pub mod noise;
pub mod picture;
pub mod push_to_talk;
mod reference_text;
pub mod runtime;
pub mod sounds;
pub mod spoiler;
#[cfg(feature = "cordn")]
pub mod cordn_chat;
#[cfg(feature = "cordn")]
mod cordn_voice;
pub mod video;
pub mod video_player;
pub mod voice;
pub mod voice_roster;
pub mod volume;

/// Install the TLS provider before starting the account or calling services.
pub fn init_tls() -> anyhow::Result<()> {
    rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .map_err(|_| anyhow::anyhow!("could not initialize the TLS provider"))
}

/// Where Hushroom keeps its sessions and local settings unless given --data-dir.
///
/// On the first run, when Hushroom's directory does not yet contain
/// `staircase` or `layout.json`, copies the data of the app this one was
/// forked from: Umbra's local data directory (`chat.umbra/umbra/Umbra`) when
/// it has an account, otherwise Yapfast's (`io.github/yapfast/Yapfast`). The
/// older directory is left as it was. A copy that fails leaves Hushroom's
/// directory without an account, so the next start copies again;
/// `older_data_copy_failure` says why it failed.
pub fn default_directory() -> anyhow::Result<std::path::PathBuf> {
    let target = user_directory()
        .context("could not find an application data directory; pass --data-dir")?;
    if !has_account_data(&target) {
        let legacy = LEGACY_DIRECTORIES
            .iter()
            .filter_map(|(qualifier, organization, application)| {
                directories::ProjectDirs::from(qualifier, organization, application)
            })
            .map(|dirs| dirs.data_local_dir().to_owned())
            .find(|legacy| has_account_data(legacy));
        if let Some(legacy) = legacy {
            let failure = migrate_legacy_data_dir(&legacy, &target).err().map(|error| {
                tracing::warn!(%error, from = %legacy.display(), "the older app's data was not copied");
                format!(
                    "The account in {} could not be copied: {error}. It is still there, and \
                     Hushroom tries again the next time it starts.",
                    legacy.display()
                )
            });
            *COPY_FAILURE.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = failure;
        }
    }
    Ok(target)
}

static COPY_FAILURE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Why this start could not copy the older app's data, for the sign-in screen:
/// without it a person who had an account sees a new, empty Hushroom.
pub fn older_data_copy_failure() -> Option<String> {
    COPY_FAILURE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

/// Hushroom's own directory for this user, whichever `--data-dir` a start was
/// given. Nothing is made or copied.
pub fn user_directory() -> Option<std::path::PathBuf> {
    directories::ProjectDirs::from("org", "hivetalk", "Hushroom")
        .map(|dirs| dirs.data_local_dir().to_owned())
}

/// The data directories of the apps Hushroom descends from, newest first.
const LEGACY_DIRECTORIES: &[(&str, &str, &str)] = &[
    ("chat.umbra", "umbra", "Umbra"),
    ("io.github", "yapfast", "Yapfast"),
];

/// Whether `directory` holds an account or saved settings.
fn has_account_data(directory: &std::path::Path) -> bool {
    directory.join("staircase").exists() || directory.join("layout.json").exists()
}

/// The name of the directory a copy is made in, before the process's number.
const COPYING: &str = ".copying-";
/// How long another start's unfinished copy is left alone before it is taken
/// for abandoned.
const ABANDONED_AFTER: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

/// Copies the older app's data into `dst`, all of it or none.
///
/// The copy is made in a directory of its own inside `dst` and moved into
/// place when it is whole, the account last: a copy that breaks off (a full
/// disk, a crash) leaves `dst` without an account, so the next start copies
/// again, and never with half a key file or half a database.
fn migrate_legacy_data_dir(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    migrate_with(src, dst, &|from, to| std::fs::copy(from, to).map(drop))
}

type CopyFile<'a> = &'a dyn Fn(&std::path::Path, &std::path::Path) -> std::io::Result<()>;

fn migrate_with(
    src: &std::path::Path,
    dst: &std::path::Path,
    copy: CopyFile,
) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    clear_abandoned_copies(dst, ABANDONED_AFTER);
    let stage = dst.join(format!("{COPYING}{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&stage);
    let done = copy_tree(src, &stage, copy).and_then(|()| move_into_place(&stage, dst));
    let _ = std::fs::remove_dir_all(&stage);
    done
}

fn copy_tree(src: &std::path::Path, dst: &std::path::Path, copy: CopyFile) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        // Locks, sockets and logs belong to the running app; `*.backup-*`
        // are copies people keep beside their data.
        if matches!(
            name_str.as_ref(),
            "instance.lock" | "instance.socket" | "yapfast.log" | "umbra.log"
        ) || name_str.contains(".backup-")
        {
            continue;
        }
        let src_path = entry.path();
        let dst_path = dst.join(&name);
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            copy_tree(&src_path, &dst_path, copy)?;
        } else if file_type.is_file() {
            copy(&src_path, &dst_path)?;
        }
    }
    Ok(())
}

/// Moves what was copied into `dst`. What `dst` already has is kept. The
/// account goes next to last and the layout last: they are what
/// `has_account_data` looks for, so until they are there the copy counts as
/// not made.
fn move_into_place(stage: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    let mut names = std::fs::read_dir(stage)?
        .map(|entry| entry.map(|entry| entry.file_name()))
        .collect::<std::io::Result<Vec<_>>>()?;
    let turn = |name: &std::ffi::OsStr| match name.to_str() {
        Some("layout.json") => 2,
        Some("staircase") => 1,
        _ => 0,
    };
    names.sort_by_key(|name| turn(name));
    for name in names {
        move_or_merge(&stage.join(&name), &dst.join(&name))?;
    }
    Ok(())
}

fn move_or_merge(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    if !to.exists() {
        return std::fs::rename(from, to);
    }
    if from.is_dir() && to.is_dir() {
        for entry in std::fs::read_dir(from)? {
            let name = entry?.file_name();
            move_or_merge(&from.join(&name), &to.join(&name))?;
        }
    }
    Ok(())
}

/// Removes the copies other starts left unfinished longer than `after` ago.
/// A younger one may belong to a start that is still copying.
fn clear_abandoned_copies(dst: &std::path::Path, after: std::time::Duration) {
    let Ok(entries) = std::fs::read_dir(dst) else {
        return;
    };
    for entry in entries.flatten() {
        if !entry.file_name().to_string_lossy().starts_with(COPYING) {
            continue;
        }
        let age = entry
            .metadata()
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok());
        if age.is_some_and(|age| age >= after) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// Check linked native services without a session, network request or audio device.
pub async fn check_build() {
    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    #[cfg(feature = "cordn")]
    hushroom_cordn::smoke_check();
}

#[cfg(test)]
mod tests {
    use super::migrate_legacy_data_dir;

    #[test]
    fn legacy_yapfast_data_migrates_without_lock_files() {
        let root = tempfile::tempdir().unwrap();
        let legacy = root.path().join("legacy");
        let target = root.path().join("target");
        std::fs::create_dir_all(legacy.join("staircase").join("keys")).unwrap();
        std::fs::write(legacy.join("layout.json"), br#"{"ok":true}"#).unwrap();
        std::fs::write(legacy.join("staircase").join("keys").join("id"), b"secret").unwrap();
        std::fs::write(legacy.join("instance.lock"), b"123").unwrap();
        std::fs::write(legacy.join("instance.socket"), b"sock").unwrap();
        std::fs::write(legacy.join("yapfast.log"), b"log").unwrap();

        migrate_legacy_data_dir(&legacy, &target).unwrap();

        assert_eq!(
            std::fs::read(target.join("layout.json")).unwrap(),
            br#"{"ok":true}"#
        );
        assert_eq!(
            std::fs::read(target.join("staircase").join("keys").join("id")).unwrap(),
            b"secret"
        );
        assert!(!target.join("instance.lock").exists());
        assert!(!target.join("instance.socket").exists());
        assert!(!target.join("yapfast.log").exists());
    }

    #[test]
    fn umbra_data_migrates_without_its_log_or_kept_backups() {
        let root = tempfile::tempdir().unwrap();
        let legacy = root.path().join("legacy");
        let target = root.path().join("target");
        std::fs::create_dir_all(legacy.join("staircase")).unwrap();
        std::fs::write(legacy.join("staircase").join("staircase.sqlite3"), b"db").unwrap();
        std::fs::write(legacy.join("umbra.log"), b"log").unwrap();
        std::fs::create_dir_all(legacy.join("data.backup-pre-1234")).unwrap();
        std::fs::write(legacy.join("data.backup-pre-1234").join("layout.json"), b"{}").unwrap();
        std::fs::write(legacy.join("umbra.backup-pre-1234"), b"binary").unwrap();
        assert!(super::has_account_data(&legacy));
        assert!(!super::has_account_data(&target));

        migrate_legacy_data_dir(&legacy, &target).unwrap();

        assert!(super::has_account_data(&target));
        assert_eq!(
            std::fs::read(target.join("staircase").join("staircase.sqlite3")).unwrap(),
            b"db"
        );
        assert!(!target.join("umbra.log").exists());
        assert!(!target.join("data.backup-pre-1234").exists());
        assert!(!target.join("umbra.backup-pre-1234").exists());
    }

    /// The names in `directory`, sorted.
    fn names(directory: &std::path::Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(directory)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_copy_that_breaks_off_leaves_no_account_and_the_next_one_is_whole() {
        let root = tempfile::tempdir().unwrap();
        let legacy = root.path().join("legacy");
        let target = root.path().join("target");
        std::fs::create_dir_all(legacy.join("staircase")).unwrap();
        std::fs::write(legacy.join("staircase").join("master.key"), [7u8; 32]).unwrap();
        std::fs::write(legacy.join("staircase").join("staircase.sqlite3"), b"database").unwrap();
        std::fs::write(legacy.join("layout.json"), b"{}").unwrap();
        std::fs::write(legacy.join("keybinds.json"), b"keys").unwrap();

        // The disk fills while the database is written: half of it is there.
        let full_disk = |from: &std::path::Path, to: &std::path::Path| {
            if from.ends_with("staircase.sqlite3") {
                std::fs::write(to, b"data")?;
                return Err(std::io::Error::other("no space left on device"));
            }
            std::fs::copy(from, to).map(drop)
        };
        let failed = super::migrate_with(&legacy, &target, &full_disk).unwrap_err();
        assert!(failed.to_string().contains("no space"));
        assert!(!super::has_account_data(&target));
        // Not the key without its database, and not the directory it was
        // copied in.
        assert_eq!(names(&target), Vec::<String>::new());

        migrate_legacy_data_dir(&legacy, &target).unwrap();
        assert!(super::has_account_data(&target));
        assert_eq!(names(&target), ["keybinds.json", "layout.json", "staircase"]);
        assert_eq!(
            std::fs::read(target.join("staircase").join("staircase.sqlite3")).unwrap(),
            b"database"
        );
        assert_eq!(
            std::fs::read(target.join("staircase").join("master.key")).unwrap(),
            [7u8; 32]
        );
    }

    #[test]
    fn what_hushroom_already_has_is_kept() {
        let root = tempfile::tempdir().unwrap();
        let legacy = root.path().join("legacy");
        let target = root.path().join("target");
        std::fs::create_dir_all(legacy.join("staircase")).unwrap();
        std::fs::write(legacy.join("staircase").join("master.key"), b"old key").unwrap();
        std::fs::create_dir_all(legacy.join("themes")).unwrap();
        std::fs::write(legacy.join("themes").join("dusk.json"), b"older dusk").unwrap();
        std::fs::write(legacy.join("themes").join("dawn.json"), b"older dawn").unwrap();
        std::fs::write(legacy.join("keybinds.json"), b"older keys").unwrap();
        std::fs::create_dir_all(target.join("themes")).unwrap();
        std::fs::write(target.join("themes").join("dusk.json"), b"dusk").unwrap();
        std::fs::write(target.join("keybinds.json"), b"keys").unwrap();

        migrate_legacy_data_dir(&legacy, &target).unwrap();

        let read = |path: &str| std::fs::read(target.join(path)).unwrap();
        assert_eq!(read("keybinds.json"), b"keys");
        assert_eq!(read("themes/dusk.json"), b"dusk");
        assert_eq!(read("themes/dawn.json"), b"older dawn");
        assert_eq!(read("staircase/master.key"), b"old key");
        assert_eq!(names(&target), ["keybinds.json", "staircase", "themes"]);
    }

    #[test]
    fn a_copy_left_unfinished_is_cleared_once_it_is_old() {
        let root = tempfile::tempdir().unwrap();
        let left = root.path().join(format!("{}424242", super::COPYING));
        std::fs::create_dir_all(left.join("staircase")).unwrap();
        std::fs::write(root.path().join("layout.json"), b"{}").unwrap();

        // It may be another start's, still copying.
        super::clear_abandoned_copies(root.path(), super::ABANDONED_AFTER);
        assert!(left.exists());

        super::clear_abandoned_copies(root.path(), std::time::Duration::ZERO);
        assert!(!left.exists());
        assert_eq!(names(root.path()), ["layout.json"]);
    }
}
