//! Per-account coordinator icons: a PNG under each account's
//! `coordinator-icons/` folder, plus the bundled cordn.net logo. Local
//! files only — nothing here is uploaded or synced.

use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

use gpui::{Context, RenderImage};
use hushroom_core::{chat, cordn_chat};
use image::ImageEncoder;
use kit::ui::{toast_error, toast_success};

use super::{images, store::HushroomStore};

const CORDN_NET: &str = "92753cbe63e943d0c4a0c61d745437892af6e98f179ce04a7a863aad4e00b1a5";
const CORDN_LOGO: &[u8] = include_bytes!("../../ui/icons/cordn-logo.svg");
const ICON_SIZE: u32 = 96;
const MAX_INPUT: u64 = 2 * 1024 * 1024;
static CORDN_ICON: OnceLock<Option<Arc<RenderImage>>> = OnceLock::new();

#[derive(Default)]
pub(super) struct CoordinatorIcons {
    directory: Option<PathBuf>,
    loading: bool,
    changing: HashSet<String>,
    custom: HashMap<String, Arc<RenderImage>>,
}

fn is_pubkey(pk: &str) -> bool {
    pk.len() == 64
        && pk
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn picture(data: &[u8]) -> Option<chat::Picture> {
    chat::decode_picture(data, ICON_SIZE, ICON_SIZE)
}

fn read_icon(path: &Path) -> io::Result<chat::Picture> {
    let file = File::open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > MAX_INPUT {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Choose an image under 2 MB",
        ));
    }
    let mut bytes = Vec::new();
    file.take(MAX_INPUT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_INPUT {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Choose an image under 2 MB",
        ));
    }
    picture(&bytes)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Choose a valid image"))
}

fn icon_file(directory: &Path, coordinator: &str) -> Option<PathBuf> {
    is_pubkey(coordinator).then(|| directory.join(format!("{coordinator}.png")))
}

fn ready_directory(directory: &Path, create: bool) -> io::Result<()> {
    let account = directory
        .parent()
        .expect("icon directory has an account parent");
    for parent in [
        account.parent().expect("account directory has a parent"),
        account,
    ] {
        if !parent.symlink_metadata()?.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid account directory",
            ));
        }
    }
    if create
        && let Err(err) = fs::create_dir(directory)
        && err.kind() != io::ErrorKind::AlreadyExists
    {
        return Err(err);
    }
    if !directory.symlink_metadata()?.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid coordinator icon directory",
        ));
    }
    Ok(())
}

fn bundled_cordn_icon() -> Option<Arc<RenderImage>> {
    let logo = picture(CORDN_LOGO)?;
    let width = logo.width;
    let height = logo.height;
    let logo = image::RgbaImage::from_raw(width, height, logo.rgba.to_vec())?;
    let mut tile = image::RgbaImage::new(ICON_SIZE, ICON_SIZE);
    image::imageops::overlay(
        &mut tile,
        &logo,
        i64::from((ICON_SIZE - width) / 2),
        i64::from((ICON_SIZE - height) / 2),
    );
    images::picture_to_render_image(&chat::Picture {
        width: ICON_SIZE,
        height: ICON_SIZE,
        rgba: chat::Pixels::new(ICON_SIZE, ICON_SIZE, tile.into_raw()),
        animation: None,
    })
}

fn load_icons(directory: &Path) -> HashMap<String, Arc<RenderImage>> {
    let _ = CORDN_ICON.get_or_init(bundled_cordn_icon);
    if ready_directory(directory, false).is_err() {
        return HashMap::new();
    }
    fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let pk = path.file_stem()?.to_str()?;
            if !is_pubkey(pk)
                || path.extension()?.to_str()? != "png"
                || !entry.file_type().ok()?.is_file()
            {
                return None;
            }
            let image = images::picture_to_render_image(&read_icon(&path).ok()?)?;
            Some((pk.to_owned(), image))
        })
        .collect()
}

fn store_icon(
    directory: &Path,
    coordinator: &str,
    source: Option<&Path>,
) -> io::Result<Option<Arc<RenderImage>>> {
    let path = icon_file(directory, coordinator)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Invalid coordinator"))?;
    if let Some(source) = source {
        let picture = read_icon(source)?;
        let image = images::picture_to_render_image(&picture)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Choose a valid image"))?;
        ready_directory(directory, true)?;
        let mut tmp = tempfile::NamedTempFile::new_in(directory)?;
        image::codecs::png::PngEncoder::new(tmp.as_file_mut())
            .write_image(
                &picture.rgba,
                picture.width,
                picture.height,
                image::ExtendedColorType::Rgba8,
            )
            .map_err(io::Error::other)?;
        tmp.persist(path).map_err(|err| err.error)?;
        return Ok(Some(image));
    }
    match ready_directory(directory, false).and_then(|()| fs::remove_file(path)) {
        Ok(()) => Ok(None),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

impl HushroomStore {
    pub(super) fn load_coordinator_icons(&mut self, user: &str, cx: &mut Context<Self>) {
        let Some((pk, _)) = cordn_chat::parse_user_target(user) else {
            return;
        };
        let Some(dir) = cordn_chat::existing_account_dir(&self.root, &pk) else {
            return;
        };
        let directory = dir.join("coordinator-icons");
        self.coordinator_icons.directory = Some(directory.clone());
        self.coordinator_icons.loading = true;
        let reset = self.app.state.reset_version;
        let user = user.to_owned();
        let work = cx
            .background_executor()
            .spawn(async move { load_icons(&directory) });
        cx.spawn(async move |this, cx| {
            let icons = work.await;
            let _ = this.update(cx, |store, cx| {
                if store.app.state.reset_version == reset
                    && store.app.state.account.as_deref() == Some(user.as_str())
                {
                    for (_, old) in std::mem::replace(&mut store.coordinator_icons.custom, icons) {
                        store.images.retire(old);
                    }
                    store.coordinator_icons.loading = false;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn clear_coordinator_icons(&mut self) {
        for (_, icon) in std::mem::take(&mut self.coordinator_icons).custom {
            self.images.retire(icon);
        }
    }

    pub(super) fn coordinator_icon(&self, pk: &str) -> Option<Arc<RenderImage>> {
        let pk = pk.trim().to_ascii_lowercase();
        self.coordinator_icons.custom.get(&pk).cloned().or_else(|| {
            (pk == CORDN_NET)
                .then(|| CORDN_ICON.get_or_init(bundled_cordn_icon).clone())
                .flatten()
        })
    }

    pub(super) fn has_custom_coordinator_icon(&self, pk: &str) -> bool {
        let pk = pk.trim().to_ascii_lowercase();
        self.coordinator_icons.custom.contains_key(&pk)
    }

    pub(super) fn coordinator_icon_busy(&self, pk: &str) -> bool {
        let pk = pk.trim().to_ascii_lowercase();
        self.coordinator_icons.directory.is_none()
            || self.coordinator_icons.loading
            || self.coordinator_icons.changing.contains(&pk)
    }

    pub(super) fn change_coordinator_icon(
        &mut self,
        pk: String,
        source: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let pk = pk.trim().to_ascii_lowercase();
        if self.coordinator_icon_busy(&pk) {
            return;
        }
        let Some(directory) = self.coordinator_icons.directory.clone() else {
            return;
        };
        self.coordinator_icons.changing.insert(pk.clone());
        let user = self.app.state.account.clone();
        let reset = self.app.state.reset_version;
        let work_pk = pk.clone();
        let work = cx
            .background_executor()
            .spawn(async move { store_icon(&directory, &work_pk, source.as_deref()) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |store, cx| {
                if store.app.state.reset_version != reset || store.app.state.account != user {
                    return;
                }
                store.coordinator_icons.changing.remove(&pk);
                match result {
                    Ok(icon) => {
                        if let Some(old) = store.coordinator_icons.custom.remove(&pk) {
                            store.images.retire(old);
                        }
                        if let Some(icon) = icon {
                            store.coordinator_icons.custom.insert(pk, icon);
                        }
                        toast_success("Coordinator icon updated", None::<String>, cx);
                    }
                    Err(error) => {
                        toast_error(
                            "Couldn't update coordinator icon",
                            Some(error.to_string()),
                            cx,
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_cordn_logo_renders() {
        let picture = picture(CORDN_LOGO).unwrap();
        assert!(picture.width > 0);
        assert!(picture.rgba.chunks_exact(4).any(|pixel| pixel[3] != 0));
        let tile = bundled_cordn_icon().unwrap();
        let bytes = tile.as_bytes(0).unwrap();
        assert_eq!(bytes.len(), (ICON_SIZE * ICON_SIZE * 4) as usize);
        assert!(bytes.chunks_exact(4).any(|p| p[3] != 0));
    }

    #[test]
    fn local_coordinator_icons_are_scoped_to_the_account() {
        let root = tempfile::tempdir().unwrap();
        let a = root.path().join("accounts/a").join("coordinator-icons");
        let b = root.path().join("accounts/b").join("coordinator-icons");
        fs::create_dir_all(a.parent().unwrap()).unwrap();
        fs::create_dir_all(b.parent().unwrap()).unwrap();
        let source = root.path().join("logo.svg");
        fs::write(&source, CORDN_LOGO).unwrap();
        let pk = "c".repeat(64);

        assert!(store_icon(&a, &pk, Some(&source)).unwrap().is_some());
        assert!(load_icons(&a).contains_key(&pk));
        assert!(!load_icons(&b).contains_key(&pk));

        // A source that is not a valid image is refused and leaves the
        // stored icon alone.
        let bad = root.path().join("bad.png");
        fs::write(&bad, b"not an image").unwrap();
        assert!(store_icon(&a, &pk, Some(&bad)).is_err());
        assert!(load_icons(&a).contains_key(&pk));

        assert!(store_icon(&a, &pk, None).unwrap().is_none());
        assert!(!load_icons(&a).contains_key(&pk));
    }

    #[test]
    fn cordn_net_logo_resolves_immediately_and_case_insensitively() {
        let icons = CoordinatorIcons::default();
        let lookup = |pk: &str| {
            let pk = pk.trim().to_ascii_lowercase();
            icons.custom.get(&pk).cloned().or_else(|| {
                (pk == CORDN_NET)
                    .then(|| CORDN_ICON.get_or_init(bundled_cordn_icon).clone())
                    .flatten()
            })
        };
        assert!(lookup(CORDN_NET).is_some());
        assert!(lookup(&format!("  {}  ", CORDN_NET.to_ascii_uppercase())).is_some());
        assert!(lookup(&"a".repeat(64)).is_none());
    }
}
