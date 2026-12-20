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
            let store = self.store.locked();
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
            let store = self.store.locked();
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
            let store = self.store.locked();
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
            let store = self.store.locked();
            store.update_coordinator_relays(&pk, &norm, pinned)?;
        }
        self.sessions.lock().await.remove(&pk);
        let _ = self.events_tx.send(RuntimeEvent::CoordinatorsChanged);
        Ok(())
    }

    pub async fn update_coordinator_label(
        &self,
        pubkey: &str,
        label: &str,
    ) -> Result<(), RuntimeError> {
        let pk = normalize_pubkey(pubkey)
            .ok_or_else(|| RuntimeError::Invalid("Invalid coordinator public key".into()))?;
        let label = label.trim();
        if label.chars().count() > 64 || label.chars().any(char::is_control) {
            return Err(RuntimeError::Invalid(
                "Coordinator labels must be 64 characters or fewer and contain no control characters"
                    .into(),
            ));
        }
        {
            let store = self.store.locked();
            store.set_coordinator_label(&pk, label)?;
        }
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
            let store = self.store.locked();
            store.update_coordinator_relays(&pk, &discovered, false)?;
        }
        self.sessions.lock().await.remove(&pk);
        let _ = self.events_tx.send(RuntimeEvent::CoordinatorsChanged);
        Ok(discovered)
    }

    /// What [`Self::purge_coordinator`] would take from this device.
    pub fn coordinator_purge_impact(&self, pubkey: &str) -> Result<CoordinatorPurge, RuntimeError> {
        let store = self.store.locked();
        Ok(store.coordinator_purge_impact(pubkey)?)
    }

    /// Removes a coordinator and everything this device keeps for it, as
    /// cordn-web's "Remove coordinator" does. First the key packages this
    /// device published there are taken back, so nobody invites the account
    /// through a coordinator it no longer reads; a package another device
    /// published is left alone, as are the group messages the coordinator
    /// stores and the other members. A coordinator that can't be reached in
    /// [`PURGE_WITHDRAW_TIMEOUT`] keeps its packages, and the removal here
    /// goes on: [`PurgedCoordinator::withdrawn`] is then `None`.
    ///
    /// The last coordinator is not removed: with none, the defaults would
    /// come back at the next start.
    pub async fn purge_coordinator(&self, pubkey: &str) -> Result<PurgedCoordinator, RuntimeError> {
        let pk = pubkey.to_ascii_lowercase();
        let coordinators = self.store_coordinators()?;
        if !coordinators
            .iter()
            .any(|c| c.pubkey.eq_ignore_ascii_case(&pk))
        {
            return Err(RuntimeError::Invalid("That coordinator isn't added".into()));
        }
        if coordinators.len() < 2 {
            return Err(RuntimeError::Invalid(
                "Hushroom needs at least one coordinator: add another before removing this one"
                    .into(),
            ));
        }
        let held: HashSet<String> = {
            let store = self.store.locked();
            store.key_package_infos()?
        }
        .into_iter()
        .filter(|k| k.coordinator_pubkey.eq_ignore_ascii_case(&pk))
        .map(|k| k.kp_ref)
        .collect();
        let withdraw = async {
            let api = self.session(&pk).await.ok()?;
            let served = api.kp_list_own(self.signer.pubkey_hex()).await.ok()?;
            let ours: Vec<String> = served
                .into_iter()
                .map(|k| k.kp_ref)
                .filter(|kp_ref| held.contains(kp_ref))
                .collect();
            if ours.is_empty() {
                return Some(0);
            }
            let removed = api.kp_remove(ours).await.ok()?;
            Some(removed.kp_refs.len())
        };
        let withdrawn = tokio::time::timeout(PURGE_WITHDRAW_TIMEOUT, withdraw)
            .await
            .ok()
            .flatten();
        let removed = {
            let store = self.store.locked();
            store.purge_coordinator(&pk)?
        };
        self.sessions.lock().await.remove(&pk);
        let _ = self.events_tx.send(RuntimeEvent::CoordinatorsChanged);
        let _ = self.events_tx.send(RuntimeEvent::WelcomesUpdated);
        let _ = self.events_tx.send(RuntimeEvent::JoinRequestsUpdated);
        Ok(PurgedCoordinator { removed, withdrawn })
    }

    pub async fn remove_coordinator(&self, pubkey: &str) -> Result<(), RuntimeError> {
        let pk = pubkey.to_ascii_lowercase();
        {
            let store = self.store.locked();
            store.remove_coordinator(&pk)?;
        }
        let mut sessions = self.sessions.lock().await;
        sessions.remove(&pk);
        let _ = self.events_tx.send(RuntimeEvent::CoordinatorsChanged);
        Ok(())
    }

    pub(super) fn record_coordinator_result(&self, coord_pk: &str, ok: Result<(), &str>) {
        let updated = {
            let store = self.store.locked();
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
            let store = self.store.locked();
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
        for client in [&stable, &ephemeral] {
            let mut rx = client.server_info_rx();
            let events_tx = self.events_tx.clone();
            let coord_pk = pk.clone();
            tokio::spawn(async move {
                while rx.changed().await.is_ok() {
                    let _ = events_tx.send(RuntimeEvent::CoordinatorServerInfo {
                        pubkey: coord_pk.clone(),
                    });
                }
            });
        }
        let api = CordnCoordinatorApi::new(stable, ephemeral);
        let mut sessions = self.sessions.lock().await;
        Ok(sessions.entry(pk).or_insert(api).clone())
    }

    /// The coordinator's self-description harvested from its answers
    /// (CEP-35): empty until one of its sessions heard the tags.
    pub async fn coordinator_server_info(&self, coordinator_pubkey: &str) -> CoordinatorServerInfo {
        let pk = coordinator_pubkey.trim().to_ascii_lowercase();
        let sessions = self.sessions.lock().await;
        match sessions.get(&pk) {
            Some(api) => api.server_info(),
            None => CoordinatorServerInfo::default(),
        }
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
            coordinator_pubkey: pk.clone(),
            kp_bytes: std::mem::take(&mut gen_kp.kp_bytes),
            priv_bytes: std::mem::take(&mut gen_kp.bundle_bytes),
            is_last_resort: gen_kp.is_last_resort,
            consumed: false,
            created_at: now_unix_millis(),
        };
        {
            let store = self.store.locked();
            store.save_key_package(&rec)?;
        }
        if rec.is_last_resort {
            self.note_last_resort_claim(&rec.kp_ref, &pk)?;
        }
        Ok(rec)
    }

    /// Sees that invitations for this account on a coordinator open on this
    /// device: that the coordinator serves a last-resort key package this
    /// device holds. One the coordinator has lost is published again, and
    /// with none at all a new one is made.
    ///
    /// A last-resort package this device does not hold is left alone and
    /// reported: another device published it, or an installation before
    /// this one, and publishing here would take its invitations away.
    /// [`Self::take_over_last_resort`] does that when the person says so.
    ///
    /// Asked twice at once for one coordinator, the second waits for the
    /// first, so that no more than one package is made.
    pub async fn reconcile_key_packages(
        &self,
        coordinator_pubkey: &str,
    ) -> Result<Reachable, RuntimeError> {
        let pk = coordinator_pubkey.to_ascii_lowercase();
        // Signing in and adding a coordinator can both ask at once. The
        // second waits and finds what the first published.
        let lock = self.key_package_lock(&pk).await;
        let _held = lock.lock().await;
        let api = self.session(&pk).await?;
        let served = self.own_key_packages_on(&api, &pk).await?;
        let held = {
            let store = self.store.locked();
            let mut held = None;
            for k in served.iter().filter(|k| k.last_resort) {
                if let Some(rec) = store.load_key_package(&k.kp_ref)? {
                    held = Some(rec);
                    break;
                }
            }
            held
        };
        if let Some(rec) = held {
            // Served and held, from this device or another of the
            // account's: the coordinator's is the one (11.5, step 2).
            self.note_last_resort_claim(&rec.kp_ref, &pk)?;
            return Ok(Reachable::Here(rec));
        }
        // The account's one package rather than a new one for each
        // coordinator, so the meta document's covers them all (11.5).
        // Bound first: a lock taken in a `match` head is held to its end.
        let this_coordinators = self.store.locked().last_resort_key_package(&pk)?;
        let local = match this_coordinators {
            Some(rec) => Some(rec),
            None => self.account_last_resort()?,
        };
        if let Some(theirs) = served.into_iter().find(|k| k.last_resort) {
            tracing::info!(
                coord = &pk[..pk.len().min(8)],
                "the coordinator serves a last-resort key package this device does not hold"
            );
            return Ok(Reachable::Elsewhere(theirs));
        }
        self.publish_last_resort(&api, &pk, local)
            .await
            .map(Reachable::Here)
    }

    /// Publishes this device's last-resort key package to a coordinator,
    /// which then serves it in place of any other of this account's: the
    /// one this device has, or a new one when it has none or the
    /// coordinator will not take it again.
    pub(super) async fn publish_last_resort(
        &self,
        api: &CordnCoordinatorApi,
        pk: &str,
        local: Option<KeyPackageRecord>,
    ) -> Result<KeyPackageRecord, RuntimeError> {
        if let Some(rec) = local {
            let kp_64 = B64.encode(&rec.kp_bytes);
            if api.kp_publish(&rec.kp_ref, &kp_64).await.is_ok() {
                self.record_coordinator_result(pk, Ok(()));
                self.note_last_resort_claim(&rec.kp_ref, pk)?;
                tracing::info!(
                    coord = &pk[..pk.len().min(8)],
                    uploaded = false,
                    "reconciled coordinator key package"
                );
                return Ok(rec);
            }
        }
        let published = self.publish_key_package(pk, true).await;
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

    /// This account's key packages as a coordinator lists them, with the
    /// coordinator's health noted either way.
    pub(super) async fn own_key_packages_on(
        &self,
        api: &CordnCoordinatorApi,
        pk: &str,
    ) -> Result<Vec<KeyPackageMeta>, RuntimeError> {
        match api.kp_list_own(self.signer.pubkey_hex()).await {
            Ok(list) => {
                self.record_coordinator_result(pk, Ok(()));
                Ok(list)
            }
            Err(e) => {
                let msg = e.to_string();
                self.record_coordinator_result(pk, Err(&msg));
                Err(RuntimeError::Coordinator(msg))
            }
        }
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

/// How long removing a coordinator waits to take its key packages back.
pub const PURGE_WITHDRAW_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// What [`AccountRuntime::purge_coordinator`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PurgedCoordinator {
    /// What was removed from this device.
    pub removed: CoordinatorPurge,
    /// How many key packages the coordinator gave back, or `None` when it
    /// couldn't be reached and still holds them.
    pub withdrawn: Option<usize>,
}
