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
            let store = self.store.lock().unwrap();
            store.export_backup(include_messages, app_version, now_unix_millis())?
        };
        let plain =
            BackupCodec::encode(&doc).map_err(|e| RuntimeError::Backup(e.to_string()))?;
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
    pub fn merge_backup_json(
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
                BackupEnvelope::open_with_signer(backup_json, &keys)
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
        let store = self.store.lock().unwrap();
        Ok(store.merge_backup(&doc, &own, now_unix_millis())?)
    }
}
