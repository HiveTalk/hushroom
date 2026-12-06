//! Exporting the account as a Cordn backup and merging one into it.

use super::*;

impl AccountRuntime {
    pub fn export_backup_json(
        &self,
        passphrase: Option<&str>,
        include_messages: bool,
        app_version: &str,
    ) -> Result<String, RuntimeError> {
        let doc: BackupDocument = {
            let store = self.store.locked();
            store.export_backup(include_messages, app_version, now_unix_millis())?
        };
        let plain = BackupCodec::encode(&doc).map_err(|e| RuntimeError::Backup(e.to_string()))?;
        match passphrase.map(str::trim).filter(|p| !p.is_empty()) {
            Some(pass) => BackupEnvelope::seal_with_passphrase(&plain, pass)
                .map_err(|e| RuntimeError::Backup(e.to_string())),
            None => Ok(plain),
        }
    }

    /// Merges a backup document into the live session without replacing the
    /// account identity: coordinators, groups (with their MLS ratchet state),
    /// and messages are upserted into the store. The backup must belong to the
    /// signed-in identity — restoring someone else's backup would leak their
    /// messages into a foreign account, so owner mismatch is an error.
    ///
    /// It waits for whatever is reading or changing one of the backup's
    /// groups to finish, and holds those groups while it writes. A read or
    /// a change loads a group, works on it and writes the whole of it back;
    /// a merge in between would be written over with what was loaded before
    /// it, the backup's later keys and its place in the stream with it.
    pub async fn merge_backup_json(
        &self,
        backup_json: &str,
        passphrase: Option<&str>,
    ) -> Result<crate::store::BackupMergeStats, RuntimeError> {
        let plain_json = match BackupEnvelope::lock_kind(backup_json) {
            BackupLock::None => backup_json.to_string(),
            BackupLock::Passphrase => {
                let pass = passphrase
                    .map(str::trim)
                    .filter(|p| !p.is_empty())
                    .ok_or_else(|| {
                        RuntimeError::Backup("This backup requires a passphrase".into())
                    })?;
                BackupEnvelope::open_with_passphrase(backup_json, pass)
                    .map_err(|e| RuntimeError::Backup(e.to_string()))?
            }
            BackupLock::Nip44 { .. } => {
                let keys = self.signer.local_keys().ok_or_else(|| {
                    RuntimeError::Backup(
                        "This backup is locked to a Nostr key and this session uses a remote signer; restore it at sign-in instead".into(),
                    )
                })?;
                BackupEnvelope::open_with_signer(backup_json, keys)
                    .map_err(|e| RuntimeError::Backup(e.to_string()))?
            }
        };
        let doc =
            BackupCodec::decode(&plain_json).map_err(|e| RuntimeError::Backup(e.to_string()))?;
        let owner = doc.manifest.owner_pubkey.to_ascii_lowercase();
        let own = self.pubkey_hex().to_ascii_lowercase();
        if !owner.is_empty() && owner != own {
            let prefix: String = owner.chars().take(8).collect();
            return Err(RuntimeError::Backup(format!(
                "This backup belongs to a different identity ({prefix}…); sign in with that identity to restore it"
            )));
        }
        // In one order every time, so that two merges cannot each hold a
        // group the other waits for. Nothing else holds two groups at once.
        let gids: BTreeSet<&str> = doc.groups.iter().map(|group| group.id.as_str()).collect();
        let mut held = Vec::with_capacity(gids.len());
        for gid in gids {
            held.push(self.group_lock(gid).await.lock_owned().await);
        }
        let stats = {
            let store = self.store.locked();
            store.merge_backup(&doc, &own, now_unix_millis())?
        };
        drop(held);
        // A coordinator the backup added has to be watched, and its groups
        // listed.
        let _ = self.events_tx.send(RuntimeEvent::CoordinatorsChanged);
        Ok(stats)
    }
}
