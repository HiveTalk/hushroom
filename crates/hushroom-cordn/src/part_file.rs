//! A file saved under a name the user chose, written first to a hidden
//! `.hushroom-*.part` file beside it. The part file takes the name only in
//! [`PartFile::keep`], once every write has reached the disk, so a save
//! that fails leaves nothing and an older file under the name stays as it
//! was.
//!
//! While it is written the part file is the owner's alone, since it holds
//! plaintext that may not yet be authenticated; it takes the mode a file
//! written in place would have just before it takes the name: the older
//! file's when it replaces one, otherwise the default the umask gives.

use std::fs::Permissions;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use tempfile::NamedTempFile;
use tokio::io::AsyncWriteExt;

/// A save in progress: see the module documentation.
pub struct PartFile {
    part: NamedTempFile,
    file: tokio::fs::File,
    dest: PathBuf,
    usual: Option<Permissions>,
}

impl PartFile {
    /// Creates the part file in `dest`'s folder.
    pub fn beside(dest: &Path) -> io::Result<Self> {
        let (part, usual) = create_part(dest)?;
        let file = tokio::fs::File::from_std(part.reopen()?);
        Ok(Self {
            part,
            file,
            dest: dest.to_path_buf(),
            usual,
        })
    }

    pub async fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.file.write_all(bytes).await
    }

    /// Puts what was written on the disk and gives it `dest`'s name.
    pub async fn keep(mut self) -> io::Result<()> {
        settle(&mut self.file).await?;
        drop(self.file);
        give_name(self.part, &self.dest, self.usual)
    }
}

/// Writes `bytes` to `dest` the same way, all at once. It blocks.
pub fn write_whole(dest: &Path, bytes: &[u8]) -> io::Result<()> {
    let (mut part, usual) = create_part(dest)?;
    part.write_all(bytes)?;
    part.as_file().sync_all()?;
    give_name(part, dest, usual)
}

/// Waits for every write to finish and reach the disk. A tokio file's
/// `write_all` returns once its bytes are handed to a blocking task, so a
/// failed write shows only at the next write or flush; `sync_all` waits for
/// that task but keeps its error, so it has to be flushed first.
async fn settle(file: &mut tokio::fs::File) -> io::Result<()> {
    file.flush().await?;
    file.sync_all().await
}

fn create_part(dest: &Path) -> io::Result<(NamedTempFile, Option<Permissions>)> {
    let dir = match dest.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    };
    let mut builder = tempfile::Builder::new();
    builder.prefix(".hushroom-").suffix(".part");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        // Created as a plain file would be, the umask applied, to learn
        // the mode it would get; then the owner's alone until it is kept.
        builder.permissions(Permissions::from_mode(0o666));
        let part = builder.tempfile_in(dir)?;
        let usual = part.as_file().metadata()?.permissions();
        part.as_file()
            .set_permissions(Permissions::from_mode(0o600))?;
        Ok((part, Some(usual)))
    }
    #[cfg(not(unix))]
    {
        Ok((builder.tempfile_in(dir)?, None))
    }
}

fn give_name(part: NamedTempFile, dest: &Path, usual: Option<Permissions>) -> io::Result<()> {
    #[cfg(unix)]
    if let Some(usual) = usual {
        // Some network shares refuse a mode. The file is whole and checked
        // by now, so it is kept, the owner's alone, rather than lost.
        if let Err(err) = part.as_file().set_permissions(final_mode(dest, usual)) {
            tracing::warn!(%err, "could not give a saved file its usual mode");
        }
    }
    #[cfg(not(unix))]
    let _ = usual;
    part.persist(dest).map_err(|e| e.error)?;
    Ok(())
}

/// The older file's permission bits when one is replaced, otherwise those a
/// new file gets; never setuid, setgid or sticky.
#[cfg(unix)]
fn final_mode(dest: &Path, usual: Permissions) -> Permissions {
    use std::os::unix::fs::PermissionsExt as _;
    let mode = match std::fs::metadata(dest) {
        Ok(old) if old.is_file() => old.permissions().mode(),
        _ => usual.mode(),
    };
    Permissions::from_mode(mode & 0o777)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_write_that_failed_is_not_settled() {
        // A file opened only for reading refuses every write, as a full disk
        // would; the tokio file still takes the bytes and says nothing yet.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f");
        std::fs::write(&path, b"").unwrap();
        let mut file = tokio::fs::File::from_std(std::fs::File::open(&path).unwrap());
        file.write_all(b"the last piece").await.unwrap();
        assert!(settle(&mut file).await.is_err());
    }

    #[tokio::test]
    async fn a_kept_file_takes_its_name_and_leaves_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("saved.txt");
        let mut part = PartFile::beside(&dest).unwrap();
        part.write(b"one ").await.unwrap();
        part.write(b"two").await.unwrap();
        assert!(!dest.exists(), "the name is taken only when kept");
        part.keep().await.unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"one two");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);

        let dropped = PartFile::beside(&dest).unwrap();
        drop(dropped);
        assert_eq!(std::fs::read(&dest).unwrap(), b"one two");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_saved_file_has_the_mode_a_file_written_in_place_would() {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let dir = tempfile::tempdir().unwrap();
        let plain = dir.path().join("plain");
        std::fs::write(&plain, b"").unwrap();

        let dest = dir.path().join("new");
        let mut part = PartFile::beside(&dest).unwrap();
        assert_eq!(mode(part.part.path()), 0o600, "owner's alone while written");
        part.write(b"x").await.unwrap();
        part.keep().await.unwrap();
        assert_eq!(mode(&dest), mode(&plain));

        let old = dir.path().join("old");
        std::fs::write(&old, b"older").unwrap();
        std::fs::set_permissions(&old, Permissions::from_mode(0o640)).unwrap();
        write_whole(&old, b"newer").unwrap();
        assert_eq!(std::fs::read(&old).unwrap(), b"newer");
        assert_eq!(mode(&old), 0o640, "a replaced file keeps its mode");

        // Only the permission bits are carried over.
        std::fs::set_permissions(&old, Permissions::from_mode(0o4750)).unwrap();
        write_whole(&old, b"newest").unwrap();
        let all = std::fs::metadata(&old).unwrap().permissions().mode() & 0o7777;
        assert_eq!(all, 0o750, "no setuid, setgid or sticky bit is copied");
    }
}
