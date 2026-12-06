//! The account's coordinators: adding and removing them, finding their relays,
//! sessions with them, and the key packages published to them.

use super::*;

impl AccountRuntime {
    pub fn add_coordinator(
        &self,
        pubkey_or_npub: &str,
        label: Option<&str>,
        relays: Vec<String>,
        is_default: bool,
    ) -> Result<CoordinatorRecord, RuntimeError> {
        let (pk, hint_relays, hint_label) = links::parse_coordinator_target(pubkey_or_npub)
            .ok_or_else(|| {
                RuntimeError::Invalid("Invalid coordinator public key or link".into())
            })?;
        let explicit = normalize_relays(&relays);
        let pinned = !explicit.is_empty();
        let chosen = if pinned {
            explicit
        } else {
            let hints = normalize_relays(&hint_relays);
            if !hints.is_empty() {
                hints
            } else {
                instance::active()
                    .default_coordinator()
                    .relays
                    .iter()
                    .map(|s| s.to_string())
                    .collect()
            }
        };
        let label_final = label
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or(hint_label)
            .or_else(|| {
                instance::active()
                    .coordinator_label(&pk)
                    .map(str::to_string)
            })
            .unwrap_or_else(|| pk[..8].to_string());
        let rec = CoordinatorRecord {
            pubkey: pk,
            label: label_final,
            relays: chosen,
            is_default,
            created_at: now_unix_millis(),
            relays_pinned: pinned,
            last_ok_at: None,
            last_error: None,
        };
        {
            let store = self.store.lock().unwrap();
            store.upsert_coordinator(&rec)?;
        }
        let _ = self.events_tx.send(RuntimeEvent::CoordinatorsChanged);
        Ok(rec)
    }

    pub async fn add_coordinator_with_discovery(
        &self,
        input: &str,
        label: Option<&str>,
        relays: Vec<String>,
        relays_pinned: bool,
        is_default: bool,
    ) -> Result<CoordinatorRecord, RuntimeError> {
        let (pk, hint_relays, hint_label) =
            links::parse_coordinator_target(input).ok_or_else(|| {
                RuntimeError::Invalid("Invalid coordinator public key or link".into())
            })?;
        let explicit = normalize_relays(&relays);
        let pinned = relays_pinned || !explicit.is_empty();
        let mut chosen = if !explicit.is_empty() {
            explicit
        } else {
            normalize_relays(&hint_relays)
        };
        if chosen.is_empty()
            && !pinned
            && matches!(self.transport_override, TransportOverride::RealRelays)
        {
            let discovery = self.store_discovery_relays().unwrap_or_default();
            if let Some(rl) =
                profiles::fetch_coordinator_relays(&self.relays, &pk, &discovery).await
            {
                chosen = profiles::merged_coordinator_relays(&rl);
            }
        }
        if chosen.is_empty() {
            chosen = instance::active()
                .default_coordinator()
                .relays
                .iter()
                .map(|s| s.to_string())
                .collect();
        }
        let label_final = label
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or(hint_label)
            .or_else(|| {
                instance::active()
                    .coordinator_label(&pk)
                    .map(str::to_string)
            })
            .unwrap_or_else(|| pk[..8].to_string());
        let rec = CoordinatorRecord {
            pubkey: pk.clone(),
            label: label_final,
            relays: chosen,
            is_default,
            created_at: now_unix_millis(),
            relays_pinned: pinned,
            last_ok_at: None,
            last_error: None,
        };
        {
            let store = self.store.lock().unwrap();
            store.upsert_coordinator(&rec)?;
        }
        self.sessions.lock().await.remove(&pk);
        let _ = self.events_tx.send(RuntimeEvent::CoordinatorsChanged);
        Ok(rec)
    }

    pub async fn set_default_coordinator(&self, pubkey: &str) -> Result<(), RuntimeError> {
        let pk = normalize_pubkey(pubkey)
            .ok_or_else(|| RuntimeError::Invalid("Invalid coordinator public key".into()))?;
        {
            let store = self.store.lock().unwrap();
            store.set_default_coordinator(&pk)?;
        }
        let _ = self.events_tx.send(RuntimeEvent::CoordinatorsChanged);
        Ok(())
    }

    pub async fn update_coordinator_relays(
        &self,
        pubkey: &str,
        relays: Vec<String>,
        pinned: bool,
    ) -> Result<(), RuntimeError> {
        let pk = normalize_pubkey(pubkey)
            .ok_or_else(|| RuntimeError::Invalid("Invalid coordinator public key".into()))?;
        let norm = normalize_relays(&relays);
        if norm.is_empty() {
            return Err(RuntimeError::Invalid(
                "Enter at least one valid ws:// or wss:// relay URL".into(),
            ));
        }
        {
            let store = self.store.lock().unwrap();
            store.update_coordinator_relays(&pk, &norm, pinned)?;
        }
        self.sessions.lock().await.remove(&pk);
        let _ = self.events_tx.send(RuntimeEvent::CoordinatorsChanged);
        Ok(())
    }

    pub async fn rediscover_coordinator_relays(
        &self,
        pubkey: &str,
    ) -> Result<Vec<String>, RuntimeError> {
        let pk = normalize_pubkey(pubkey)
            .ok_or_else(|| RuntimeError::Invalid("Invalid coordinator public key".into()))?;
        let discovery = self.store_discovery_relays()?;
        let row = profiles::fetch_coordinator_relays(&self.relays, &pk, &discovery)
            .await
            .ok_or_else(|| {
                RuntimeError::Invalid(
                    "No NIP-65 kind-10002 relay list found for this coordinator on discovery relays"
                        .into(),
                )
            })?;
        let discovered = profiles::merged_coordinator_relays(&row);
        if discovered.is_empty() {
            return Err(RuntimeError::Invalid(
                "Coordinator NIP-65 relay list contained no valid relay URLs".into(),
            ));
        }
        {
            let store = self.store.lock().unwrap();
            store.update_coordinator_relays(&pk, &discovered, false)?;
        }
        self.sessions.lock().await.remove(&pk);
        let _ = self.events_tx.send(RuntimeEvent::CoordinatorsChanged);
        Ok(discovered)
    }

    pub async fn remove_coordinator(&self, pubkey: &str) -> Result<(), RuntimeError> {
        let pk = pubkey.to_ascii_lowercase();
        {
            let store = self.store.lock().unwrap();
            store.remove_coordinator(&pk)?;
        }
        let mut sessions = self.sessions.lock().await;
        sessions.remove(&pk);
        let _ = self.events_tx.send(RuntimeEvent::CoordinatorsChanged);
        Ok(())
    }

    pub(super) fn record_coordinator_result(&self, coord_pk: &str, ok: Result<(), &str>) {
        let updated = {
            let store = self.store.lock().unwrap();
            match ok {
                Ok(()) => store
                    .set_coordinator_health(coord_pk, Some(now_unix_millis()), None)
                    .is_ok(),
                Err(err) => store
                    .set_coordinator_health(coord_pk, None, Some(err))
                    .is_ok(),
            }
        };
        if updated {
            let _ = self.events_tx.send(RuntimeEvent::CoordinatorsChanged);
        }
    }

    pub fn default_coordinator_pubkey(&self) -> Result<String, RuntimeError> {
        let coords = self.store_coordinators()?;
        Ok(coords
            .into_iter()
            .find(|c| c.is_default)
            .map(|c| c.pubkey)
            .unwrap_or_else(|| instance::active().default_coordinator().pubkey.to_string()))
    }

    pub async fn session(
        &self,
        coordinator_pubkey: &str,
    ) -> Result<CordnCoordinatorApi, RuntimeError> {
        let pk = coordinator_pubkey.trim().to_ascii_lowercase();
        {
            let sessions = self.sessions.lock().await;
            if let Some(api) = sessions.get(&pk) {
                return Ok(api.clone());
            }
        }
        let relays = {
            let store = self.store.lock().unwrap();
            store
                .coordinators()?
                .into_iter()
                .find(|c| c.pubkey == pk)
                .map(|c| c.relays)
                .filter(|r| !r.is_empty())
                .unwrap_or_else(|| {
                    instance::active()
                        .coordinator_fallback_relays
                        .iter()
                        .map(|relay| (*relay).to_string())
                        .collect()
                })
        };
        let transport: Arc<dyn ContextVmTransport> = match &self.transport_override {
            TransportOverride::RealRelays => {
                Arc::new(RelayTransport::new((*self.relays).clone(), relays))
            }
            TransportOverride::Fixed(t) => t.clone(),
        };
        let cfg = ContextVmConfig::default();
        let stable = ContextVmClient::with_signer(
            pk.clone(),
            self.signer.clone(),
            transport.clone(),
            cfg.clone(),
        );
        let ephemeral = ContextVmClient::new(pk.clone(), self.ephemeral.clone(), transport, cfg);
        let api = CordnCoordinatorApi::new(stable, ephemeral);
        let mut sessions = self.sessions.lock().await;
        Ok(sessions.entry(pk).or_insert(api).clone())
    }

    pub async fn publish_key_package(
        &self,
        coordinator_pubkey: &str,
        last_resort: bool,
    ) -> Result<KeyPackageRecord, RuntimeError> {
        let pk = coordinator_pubkey.to_ascii_lowercase();
        let mut gen_kp = generate_cordn_key_package(self.signer.pubkey_hex(), last_resort)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let kp_64 = B64.encode(&gen_kp.kp_bytes);
        let api = self.session(&pk).await?;
        if let Err(e) = api.kp_publish(&gen_kp.kp_ref_hex, &kp_64).await {
            let msg = e.to_string();
            self.record_coordinator_result(&pk, Err(&msg));
            return Err(RuntimeError::Coordinator(msg));
        }
        self.record_coordinator_result(&pk, Ok(()));
        let rec = KeyPackageRecord {
            kp_ref: std::mem::take(&mut gen_kp.kp_ref_hex),
            coordinator_pubkey: pk,
            kp_bytes: std::mem::take(&mut gen_kp.kp_bytes),
            priv_bytes: std::mem::take(&mut gen_kp.bundle_bytes),
            is_last_resort: gen_kp.is_last_resort,
            consumed: false,
            created_at: now_unix_millis(),
        };
        {
            let store = self.store.lock().unwrap();
            store.save_key_package(&rec)?;
        }
        Ok(rec)
    }

    pub async fn reconcile_key_packages(
        &self,
        coordinator_pubkey: &str,
    ) -> Result<KeyPackageRecord, RuntimeError> {
        let pk = coordinator_pubkey.to_ascii_lowercase();
        let api = self.session(&pk).await?;
        let existing_local = {
            let store = self.store.lock().unwrap();
            store.last_resort_key_package(&pk)?
        };
        if let Some(rec) = existing_local {
            // Check if server still lists a key package matching this ref.
            match api.kp_list().await {
                Ok(list) => {
                    self.record_coordinator_result(&pk, Ok(()));
                    let own_pk = self.signer.pubkey_hex();
                    let served = list
                        .key_packages
                        .iter()
                        .any(|k| k.pk.eq_ignore_ascii_case(own_pk) && k.kp_ref == rec.kp_ref);
                    if served {
                        return Ok(rec);
                    }
                }
                Err(e) => {
                    let msg = e.to_string();
                    self.record_coordinator_result(&pk, Err(&msg));
                    return Err(RuntimeError::Coordinator(msg));
                }
            }
            // Republish existing or mint new if missing on coordinator.
            let kp_64 = B64.encode(&rec.kp_bytes);
            if api.kp_publish(&rec.kp_ref, &kp_64).await.is_ok() {
                self.record_coordinator_result(&pk, Ok(()));
                tracing::info!(
                    coord = &pk[..pk.len().min(8)],
                    uploaded = false,
                    "reconciled coordinator key package"
                );
                return Ok(rec);
            }
        }
        let published = self.publish_key_package(&pk, true).await;
        match &published {
            Ok(_) => tracing::info!(
                coord = &pk[..pk.len().min(8)],
                uploaded = true,
                "published replacement coordinator key package"
            ),
            Err(err) => tracing::warn!(
                coord = &pk[..pk.len().min(8)],
                error = %err,
                "failed to reconcile coordinator key package"
            ),
        }
        published
    }

    pub async fn reconcile_all_coordinators(&self) -> Vec<(String, Result<(), String>)> {
        let coords = self.store_coordinators().unwrap_or_default();
        futures_util::future::join_all(coords.into_iter().map(|c| async move {
            let pk = c.pubkey;
            let r = self
                .reconcile_key_packages(&pk)
                .await
                .map(|_| ())
                .map_err(|e| e.to_string());
            (pk, r)
        }))
        .await
    }

    // ---- Groups, DMs & Invites
}
