//! A small copy of the account's own profile picture, kept unsealed in its
//! folder so that the sign-in screen can show whose account it offers to
//! resume without fetching anything; the cached pictures are sealed.
//!
//! The copy is made when the picture is fetched after signing in, which only
//! happens with Load avatars and banners on. Its name carries a hash of the
//! picture's address, so a copy of a picture the profile no longer names is
//! never shown; making a new copy removes the ones before it. Turning avatars
//! off removes it, and so does another account taking the folder's place.
//! Anyone who can read the account's folder can see the picture, as they
//! can already see the account's public key and profile name in its
//! database.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The copy's side, in pixels: the sign-in card shows it at 32 points, and
/// three times that is sharp on any screen.
const SIDE: u32 = 96;
const PREFIX: &str = "own-picture-";
const SUFFIX: &str = ".png";

/// Where the copy of the picture at `url` is kept in the account folder
/// `dir`, whether or not it is there.
pub(crate) fn path(dir: &Path, url: &str) -> PathBuf {
    dir.join(format!("{PREFIX}{:016x}{SUFFIX}", fnv1a(url.as_bytes())))
}

/// Keeps a copy of the picture `data`, fetched from `url`, in `dir`, cut to
/// a square, in place of any copy of an earlier picture.
pub(crate) fn keep(dir: &Path, url: &str, data: &[u8]) -> io::Result<()> {
    let still = crate::chat::decode_still_picture(data, SIDE * 4, SIDE * 4)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "not a picture"))?;
    let square = image::DynamicImage::ImageRgba8(still).resize_to_fill(
        SIDE,
        SIDE,
        image::imageops::FilterType::Triangle,
    );
    let mut png = Vec::new();
    square
        .write_to(&mut io::Cursor::new(&mut png), image::ImageFormat::Png)
        .map_err(io::Error::other)?;

    let target = path(dir, url);
    // Written beside its place and moved there, so the sign-in screen never
    // reads half of one.
    // Its bytes reach the disk before its name does, so a crash leaves the
    // copy before it or none, not an empty one.
    let part = target.with_extension("png.part");
    {
        use io::Write as _;
        let mut file = fs::File::create(&part)?;
        file.write_all(&png)?;
        file.sync_all()?;
    }
    fs::rename(&part, &target)?;
    forget_others(dir, &target);
    Ok(())
}

/// Removes every copy in `dir` but `keep`.
fn forget_others(dir: &Path, keep: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if name.starts_with(PREFIX) && entry.path() != keep {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// The copy of the picture at `url` in `dir`, when one was kept and its
/// header says it is one: read on the sign-in screen's thread, so only the
/// header is read.
pub(crate) fn find(dir: &Path, url: &str) -> Option<PathBuf> {
    let path = path(dir, url);
    let size = image::ImageReader::open(&path)
        .and_then(|reader| reader.with_guessed_format())
        .ok()?
        .into_dimensions()
        .ok()?;
    (size == (SIDE, SIDE)).then_some(path)
}

/// Where to keep a copy of the picture fetched from `url`: the account
/// folder `dir`, when `url` is the account's own picture `own` and no copy
/// of it there decodes whole. A copy left damaged is made again.
pub(crate) fn keep_in(dir: &Path, own: Option<&str>, url: &str) -> Option<PathBuf> {
    if own != Some(url) {
        return None;
    }
    let sound = find(dir, url)
        .and_then(|path| image::open(path).ok())
        .is_some();
    (!sound).then(|| dir.to_path_buf())
}

/// Removes every copy kept in `dir`.
pub(crate) fn forget(dir: &Path) {
    forget_others(dir, Path::new(""));
}

/// FNV-1a: stable from one version to the next, which a file name needs.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let picture = image::RgbaImage::from_pixel(width, height, image::Rgba([200, 30, 90, 255]));
        let mut out = Vec::new();
        image::DynamicImage::ImageRgba8(picture)
            .write_to(&mut io::Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    /// A wide picture is kept as a small square, found by its address and
    /// by no other, and a new picture's copy takes the old one's place.
    #[test]
    fn the_own_picture_is_kept_small_and_only_for_its_address() {
        let dir = tempfile::tempdir().unwrap();
        let first = "https://example.com/a.png";
        let second = "https://example.com/b.png";
        assert_eq!(find(dir.path(), first), None);

        keep(dir.path(), first, &png(1200, 600)).unwrap();
        let kept = find(dir.path(), first).unwrap();
        let shown = image::open(&kept).unwrap();
        assert_eq!((shown.width(), shown.height()), (SIDE, SIDE));
        assert_eq!(find(dir.path(), second), None);

        keep(dir.path(), second, &png(40, 40)).unwrap();
        assert!(find(dir.path(), second).is_some());
        assert_eq!(find(dir.path(), first), None, "the earlier copy is gone");
        let left: Vec<_> = fs::read_dir(dir.path()).unwrap().flatten().collect();
        assert_eq!(left.len(), 1, "nothing half-written is left");
    }

    /// A copy that is empty or cut short is not shown, and is made again.
    #[test]
    fn a_damaged_copy_counts_as_none() {
        let dir = tempfile::tempdir().unwrap();
        let url = "https://example.com/a.png";
        let own = Some(url);
        assert_eq!(
            keep_in(dir.path(), own, url),
            Some(dir.path().to_path_buf())
        );
        assert_eq!(keep_in(dir.path(), own, "https://example.com/b.png"), None);

        keep(dir.path(), url, &png(10, 10)).unwrap();
        assert_eq!(keep_in(dir.path(), own, url), None, "made once");

        let whole = fs::read(path(dir.path(), url)).unwrap();
        fs::write(path(dir.path(), url), &whole[..whole.len() / 2]).unwrap();
        assert_eq!(
            keep_in(dir.path(), own, url),
            Some(dir.path().to_path_buf())
        );
        fs::write(path(dir.path(), url), b"").unwrap();
        assert_eq!(find(dir.path(), url), None);

        keep(dir.path(), url, &png(10, 10)).unwrap();
        forget(dir.path());
        assert_eq!(find(dir.path(), url), None);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    /// What is not a picture leaves the copy there was.
    #[test]
    fn what_is_not_a_picture_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let url = "https://example.com/a.png";
        keep(dir.path(), url, &png(10, 10)).unwrap();
        assert!(keep(dir.path(), "https://example.com/b.png", b"not a picture").is_err());
        assert!(find(dir.path(), url).is_some());
    }

    #[test]
    fn the_name_stays_the_same_from_one_version_to_the_next() {
        assert_eq!(
            path(Path::new("d"), "https://example.com/a.png"),
            Path::new("d").join(format!(
                "{PREFIX}{:016x}{SUFFIX}",
                fnv1a(b"https://example.com/a.png")
            ))
        );
        // FNV-1a's published value for the empty input.
        assert_eq!(fnv1a(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a(b"a"), 0xaf63_dc4c_8601_ec8c);
    }
}
