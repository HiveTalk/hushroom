//! Deleting the documents the account's devices no longer need from the
//! servers (Cordn multi-device 12).
//!
//! Each device deletes only what it uploaded itself, with the key that
//! signed the upload, and only once the tip read just before says nothing
//! it lists is among them:
//!
//! - a meta document, some minutes after the tip moved past it, for a
//!   device that was fetching it then;
//! - a group document [`KEEP_EPOCHS`] epochs or more behind the tip's for
//!   its group: a device catching up walks back that far at most;
//! - a document no tip was ever sent for (its publish started again, or
//!   stopped before the tip went out), after the same minutes. One whose
//!   tip was sent is never taken for that, even if no relay said it took
//!   the tip: a slow one may still keep it.

use super::*;
use crate::md::TipContents;
use crate::md::documents::Document;
use crate::store::StoredUpload;

/// How many epochs of a group's documents are kept behind the tip's.
///
/// The spec asks for at least as far back as a device catching up walks
/// the `prev` chain. Other clients walk it further: the reference client
/// follows up to 1000 links and stops with an error at the first one that
/// is gone, so a device of the account running it that is far behind
/// would lose the group. Documents are small, so far more are kept than
/// Hushroom itself needs.
pub const KEEP_EPOCHS: u64 = 1024;

/// How long a document the tip no longer needs stays, for a device that
/// read the tip before it moved and is fetching it.
pub const CLEANUP_GRACE_MS: i64 = 10 * 60 * 1000;

/// A delete that keeps failing is given up after this many tries.
const DELETE_TRIES: u32 = 5;

/// What one clean-up did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DocumentCleanup {
    /// Addresses deleted from their servers.
    pub deleted: Vec<String>,
    /// Addresses whose delete failed this time.
    pub failed: Vec<String>,
}

impl AccountRuntime {
    /// Notes a document this device has just uploaded, to be deleted once
    /// nothing needs it.
    pub(super) fn note_document_uploaded(
        &self,
        doc: &Document,
        epoch: u64,
        address: &str,
        server: &str,
        uploader: &NostrKeys,
    ) -> Result<(), RuntimeError> {
        let gid = match doc {
            Document::Group(g) => g.gid.clone(),
            Document::Meta(_) => String::new(),
        };
        let store = self.store.locked();
        let mut uploads = store.load_md_uploads()?;
        // One record a server: the same document on two servers is two
        // blobs to delete. Sent again where it was, it stays as sent as it
        // was.
        let same = |u: &StoredUpload| u.address == address && u.server == server;
        let sent = uploads.iter().any(|u| same(u) && u.sent);
        uploads.retain(|u| !same(u));
        uploads.push(StoredUpload {
            address: address.to_string(),
            server: server.to_string(),
            gid,
            epoch,
            uploader: uploader.public_key_hex().to_string(),
            uploaded_ms: now_unix_millis(),
            sent,
            ..StoredUpload::default()
        });
        store.save_md_uploads(&uploads)?;
        Ok(())
    }

    /// Notes that a tip naming these documents, or chaining to them, is
    /// about to be sent to the relays.
    pub(super) fn note_documents_sent(&self, addresses: &[String]) -> Result<(), RuntimeError> {
        let store = self.store.locked();
        let mut uploads = store.load_md_uploads()?;
        for u in uploads.iter_mut() {
            if addresses.contains(&u.address) {
                u.sent = true;
            }
        }
        store.save_md_uploads(&uploads)?;
        Ok(())
    }

    /// Deletes from the servers what this device uploaded and the account
    /// no longer needs. Does nothing with sync off, or while the tip cannot
    /// be read.
    pub async fn clean_up_documents(&self) -> Result<DocumentCleanup, RuntimeError> {
        self.clean_up_documents_as_of(now_unix_millis()).await
    }

    /// [`Self::clean_up_documents`] as if it were `now_ms`, for tests.
    #[doc(hidden)]
    pub async fn clean_up_documents_as_of(
        &self,
        now_ms: i64,
    ) -> Result<DocumentCleanup, RuntimeError> {
        self.clean_up_documents_keeping(now_ms, KEEP_EPOCHS).await
    }

    /// [`Self::clean_up_documents_as_of`] keeping `keep_epochs` epochs of
    /// each group's documents instead of [`KEEP_EPOCHS`], for tests.
    #[doc(hidden)]
    pub async fn clean_up_documents_keeping(
        &self,
        now_ms: i64,
        keep_epochs: u64,
    ) -> Result<DocumentCleanup, RuntimeError> {
        let mut out = DocumentCleanup::default();
        let cfg = self.md_config()?;
        if !self.md_ready(&cfg) {
            return Ok(out);
        }
        // This device's throwaway key, and those of pairing codes it
        // replaced: each upload is deleted with the key that made it.
        let mut keys: HashMap<String, NostrKeys> = HashMap::new();
        for secret in std::iter::once(&cfg.eph_hex).chain(cfg.retired.iter().map(|r| &r.eph_hex)) {
            if let Ok(k) = NostrKeys::parse_secret(secret) {
                keys.insert(k.public_key_hex().to_string(), k);
            }
        }

        let due = self.due_uploads(&keys, now_ms, keep_epochs)?;
        if due.is_empty() {
            return Ok(out);
        }
        // The tip as it stands now: nothing it lists is deleted, whatever
        // this device last took in.
        let tip = self.read_tip(&cfg).await?;
        let Some(contents) = tip.contents else {
            return Ok(out);
        };
        let mut listed: HashSet<String> = listed_by(&contents);
        // Nor anything the tip of a code this device had lists: that code
        // may be the one the other devices use, if it was given again an
        // older one (11). A key whose tip cannot be read deletes nothing.
        let mut unread: HashSet<String> = HashSet::new();
        for code in &cfg.retired {
            let Ok(key) = NostrKeys::parse_secret(&code.eph_hex) else {
                continue;
            };
            let pubkey = key.public_key_hex().to_string();
            if !due.iter().any(|u| u.uploader == pubkey) {
                continue;
            }
            let old = StoredMdConfig {
                eph_hex: code.eph_hex.clone(),
                d_tag: code.d_tag.clone(),
                relays: code.relays.clone(),
                ..cfg.clone()
            };
            match self.read_tip(&old).await {
                Ok(read)
                    if read.answered > 0 && (read.outer.is_none() || read.contents.is_some()) =>
                {
                    listed.extend(read.contents.as_ref().map(listed_by).unwrap_or_default());
                }
                _ => {
                    unread.insert(pubkey);
                }
            }
        }
        let (mut deleted, mut failed) = (Vec::new(), Vec::new());
        for u in due {
            if listed.contains(&u.address) || unread.contains(&u.uploader) {
                continue;
            }
            let Some(key) = keys.get(&u.uploader) else {
                continue;
            };
            match self
                .blossom
                .delete_signed_by(&u.server, &u.address, key)
                .await
            {
                Ok(()) => deleted.push((u.address, u.server)),
                Err(e) => {
                    tracing::debug!(%e, "document not deleted");
                    failed.push((u.address, u.server));
                }
            }
        }

        let store = self.store.locked();
        let mut uploads = store.load_md_uploads()?;
        let on = |list: &[(String, String)], u: &StoredUpload| {
            list.iter().any(|(a, s)| *a == u.address && *s == u.server)
        };
        uploads.retain(|u| !on(&deleted, u));
        for u in uploads.iter_mut() {
            if on(&failed, u) {
                u.tries += 1;
            }
        }
        out.deleted = deleted.into_iter().map(|(a, _)| a).collect();
        out.failed = failed.into_iter().map(|(a, _)| a).collect();
        uploads.retain(|u| {
            let keep = u.tries < DELETE_TRIES;
            if !keep {
                tracing::warn!(server = %u.server, "gave up deleting a document");
            }
            keep
        });
        store.save_md_uploads(&uploads)?;
        // A replaced key nothing noted needs any more is dropped.
        let mut cfg = store.load_md_config()?;
        let before = cfg.retired.len();
        cfg.retired.retain(|code| {
            NostrKeys::parse_secret(&code.eph_hex)
                .is_ok_and(|k| uploads.iter().any(|u| u.uploader == k.public_key_hex()))
        });
        if cfg.retired.len() != before {
            store.save_md_config(&cfg)?;
        }
        Ok(out)
    }

    /// This device's uploads, signed by one of `mine`, that nothing needs as of
    /// `now_ms`, keeping `keep_epochs` of each group's, as far as this
    /// device knows. Notes when a meta document was first seen replaced.
    fn due_uploads(
        &self,
        mine: &HashMap<String, NostrKeys>,
        now_ms: i64,
        keep_epochs: u64,
    ) -> Result<Vec<StoredUpload>, RuntimeError> {
        let store = self.store.locked();
        let state = store.load_md_state()?;
        let mut uploads = store.load_md_uploads()?;
        let mut due = Vec::new();
        let mut marked = false;
        for u in uploads.iter_mut() {
            if !mine.contains_key(&u.uploader) {
                continue;
            }
            let aged = |since: i64| now_ms.saturating_sub(since) >= CLEANUP_GRACE_MS;
            let needless = if !u.sent {
                aged(u.uploaded_ms)
            } else if u.gid.is_empty() {
                if state.meta.as_deref() == Some(u.address.as_str()) {
                    marked |= u.gone_ms.take().is_some();
                    false
                } else {
                    marked |= u.gone_ms.is_none();
                    let since = *u.gone_ms.get_or_insert(now_ms);
                    aged(since)
                }
            } else {
                state
                    .epochs
                    .get(&u.gid)
                    .is_some_and(|&tip| u.epoch.saturating_add(keep_epochs) <= tip)
            };
            if needless {
                due.push(u.clone());
            }
        }
        // Written only when something changed: this runs with every sync.
        if marked {
            store.save_md_uploads(&uploads)?;
        }
        Ok(due)
    }
}

/// The addresses a tip lists.
fn listed_by(contents: &TipContents) -> HashSet<String> {
    contents
        .groups
        .iter()
        .map(|e| e.address.clone())
        .chain(contents.meta.clone())
        .collect()
}
