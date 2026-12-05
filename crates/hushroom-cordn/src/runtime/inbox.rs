//! What coordinators hold for the account: welcomes to groups and requests to
//! join the groups it administers.

use super::*;

impl AccountRuntime {
    pub fn answered_join_requests_count(&self) -> Result<usize, RuntimeError> {
        let store = self.store.lock().unwrap();
        Ok(store.answered_join_requests_count()?)
    }

    pub fn dismiss_answered_join_requests(&self) -> Result<usize, RuntimeError> {
        let n = {
            let store = self.store.lock().unwrap();
            store.dismiss_answered_join_requests()?
        };
        if n > 0 {
            let _ = self.events_tx.send(RuntimeEvent::JoinRequestsUpdated);
        }
        Ok(n)
    }

    pub async fn poll_inbox(&self) -> Result<(usize, usize), RuntimeError> {
        let coords = self.store_coordinators()?;
        let own_pk = self.signer.pubkey_hex().to_string();
        let outcomes = futures_util::future::join_all(
            coords
                .into_iter()
                .map(|c| self.poll_coordinator_inbox(c.pubkey, own_pk.clone())),
        )
        .await;
        let mut new_welcomes = 0usize;
        let mut new_joins = 0usize;
        for outcome in outcomes {
            if let Ok((nw, nj)) = outcome {
                new_welcomes += nw;
                new_joins += nj;
            }
        }
        if new_welcomes > 0 {
            let _ = self.events_tx.send(RuntimeEvent::WelcomesUpdated);
        }
        if new_joins > 0 {
            let _ = self.events_tx.send(RuntimeEvent::JoinRequestsUpdated);
        }
        Ok((new_welcomes, new_joins))
    }

    pub(super) async fn poll_coordinator_inbox(
        &self,
        coord_pk: String,
        own_pk: String,
    ) -> Result<(usize, usize), RuntimeError> {
        let mut new_welcomes = 0usize;
        let mut new_joins = 0usize;
        let api = self.session(&coord_pk).await?;
        let w_acks = {
            let store = self.store.lock().unwrap();
            store.acks(&coord_pk, "welcome")?
        };
        let consumed_w: Vec<ConsumedWelcome> = w_acks
            .iter()
            .map(|a| ConsumedWelcome {
                kp_ref: a.ref_id.clone(),
                at: a.at_ms,
            })
            .collect();
        let mut any_error: Option<String> = None;
        match api.welcome_take(consumed_w).await {
            Ok(w_out) => {
                let store = self.store.lock().unwrap();
                for a in &w_acks {
                    let _ = store.remove_ack(a);
                }
                for w in w_out.welcomes {
                    store.upsert_welcome(&WelcomeRecord {
                        coordinator: coord_pk.clone(),
                        kp_ref: w.kp_ref,
                        at_ms: w.at,
                        after_cursor: w.after,
                        welcome_b64: w.welcome_64,
                        status: "pending".into(),
                        gid: None,
                        sender_pk: None,
                        group_name: None,
                    })?;
                    new_welcomes += 1;
                }
            }
            Err(e) => {
                any_error = Some(e.to_string());
            }
        }

        let admin_gids: Vec<String> = {
            let store = self.store.lock().unwrap();
            store
                .groups()?
                .into_iter()
                .filter(|g| {
                    g.coordinator_pubkey == coord_pk
                        && g.status == "active"
                        && g.metadata.as_ref().is_none_or(|m| m.is_admin(&own_pk))
                })
                .map(|g| g.gid)
                .collect()
        };
        if !admin_gids.is_empty() {
            let j_acks = {
                let store = self.store.lock().unwrap();
                store.acks(&coord_pk, "join")?
            };
            let consumed_j: Vec<ConsumedJoinRequest> = j_acks
                .iter()
                .map(|a| ConsumedJoinRequest {
                    gid: a.gid.clone(),
                    pk: a.ref_id.clone(),
                    at: a.at_ms,
                })
                .collect();
            match api.join_request_take_many(admin_gids, consumed_j).await {
                Ok(j_out) => {
                    let mut to_auto_admit: Vec<(JoinRequestRecord, Option<String>)> = Vec::new();
                    {
                        let folders = self.store_folders().unwrap_or_default();
                        let store = self.store.lock().unwrap();
                        for a in &j_acks {
                            let _ = store.remove_ack(a);
                        }
                        for req in j_out.requests {
                            if req.pk.eq_ignore_ascii_case(&own_pk) {
                                continue;
                            }
                            let rec = JoinRequestRecord {
                                coordinator: coord_pk.clone(),
                                gid: req.gid,
                                requester_pk: req.pk,
                                at_ms: req.at,
                                kp_ref: (!req.kp_ref.is_empty()).then_some(req.kp_ref),
                                status: "pending".into(),
                            };
                            store.upsert_join_request(&rec)?;
                            new_joins += 1;
                            if let Some(fid) = folders.folder_of(&rec.gid)
                                && folders.auto_admit_of(fid)
                            {
                                let greeting = folders
                                    .greet_of(fid)
                                    .then(|| folders.greet_text_of(fid).trim())
                                    .filter(|s| !s.is_empty())
                                    .map(ToString::to_string);
                                to_auto_admit.push((rec, greeting));
                            }
                        }
                    }
                    for (rec, greeting) in to_auto_admit {
                        if self.approve_join_request(&rec).await.is_ok() {
                            if let Some(text) = greeting {
                                let _ = self.send_envelope(&rec.gid, 1, &text, Vec::new()).await;
                            }
                        }
                    }
                }
                Err(e) => {
                    if any_error.is_none() {
                        any_error = Some(e.to_string());
                    }
                }
            }
        }
        match any_error {
            Some(err) => {
                self.record_coordinator_result(&coord_pk, Err(&err));
            }
            None => {
                self.record_coordinator_result(&coord_pk, Ok(()));
            }
        }
        Ok((new_welcomes, new_joins))
    }

    pub async fn accept_welcome(&self, w: &WelcomeRecord) -> Result<GroupRecord, RuntimeError> {
        let kp = {
            let store = self.store.lock().unwrap();
            store.load_key_package(&w.kp_ref)?
        }
        .ok_or_else(|| RuntimeError::Invalid(format!("Missing local key package for welcome {}", w.kp_ref)))?;

        let welcome_bytes = B64
            .decode(&w.welcome_b64)
            .map_err(|_| RuntimeError::Invalid("Invalid welcome base64".into()))?;
        let group = CordnGroup::join_from_welcome(&welcome_bytes, &kp.kp_bytes, &kp.priv_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;

        let gid = group.gid();
        let own_pk = self.signer.pubkey_hex();
        let after = w.after_cursor.unwrap_or(0);
        let snap = group.snapshot().map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let members = group.members();
        let other = group.other_member(&own_pk);
        let meta = group.metadata();
        let rec = GroupRecord {
            gid: gid.clone(),
            coordinator_pubkey: w.coordinator.clone(),
            epoch: group.epoch(),
            last_cursor: after,
            fetch_cursor: after,
            join_epoch: group.epoch(),
            status: "active".into(),
            metadata: meta,
            state_bytes: snap,
            created_at: w.at_ms,
            unread_count: 0,
            mention_count: 0,
            last_read_cursor: 0,
            member_count: members.len(),
            other_member: other,
            behind_cursor: None,
            branch: None,
        };
        {
            let store = self.store.lock().unwrap();
            store.save_group(&rec)?;
            if !kp.is_last_resort {
                store.mark_key_package_consumed(&kp.kp_ref)?;
            }
            store.set_welcome_status(&w.coordinator, &w.kp_ref, w.at_ms, "accepted", Some(&gid))?;
            store.add_ack(&AckRecord {
                coordinator: w.coordinator.clone(),
                kind: "welcome".into(),
                gid: String::new(),
                ref_id: w.kp_ref.clone(),
                at_ms: w.at_ms,
            })?;
        }
        let _ = self.catch_up_group(&gid).await;
        let _ = self.events_tx.send(RuntimeEvent::GroupUpdated { gid: gid.clone() });
        let _ = self.events_tx.send(RuntimeEvent::WelcomesUpdated);
        self.store_group(&gid)?
            .ok_or_else(|| RuntimeError::Invalid("Joined group missing from store".into()))
    }

    pub fn decline_welcome(&self, w: &WelcomeRecord) -> Result<(), RuntimeError> {
        let store = self.store.lock().unwrap();
        store.set_welcome_status(&w.coordinator, &w.kp_ref, w.at_ms, "declined", None)?;
        store.add_ack(&AckRecord {
            coordinator: w.coordinator.clone(),
            kind: "welcome".into(),
            gid: String::new(),
            ref_id: w.kp_ref.clone(),
            at_ms: w.at_ms,
        })?;
        let _ = self.events_tx.send(RuntimeEvent::WelcomesUpdated);
        Ok(())
    }

    pub async fn approve_join_request(&self, req: &JoinRequestRecord) -> Result<(), RuntimeError> {
        let target = req.kp_ref.as_deref().unwrap_or(&req.requester_pk).to_string();
        let lock = self.group_lock(&req.gid).await;
        let _guard = lock.lock().await;
        // A commit staged on a view behind the stream is refused by every
        // member who is not behind (Cordn multi-device section 10.6), so
        // read what is there first. A coordinator that cannot be reached
        // could not take the commit either.
        self.catch_up_group_locked(&req.gid).await?;
        let record = self
            .store_group(&req.gid)?
            .ok_or_else(|| RuntimeError::Invalid(format!("Group {} not found", req.gid)))?;
        let mut group = CordnGroup::restore_snapshot(&record.state_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let api = self.session(&req.coordinator).await?;
        let taken = api
            .kp_take(&target)
            .await
            .map_err(|e| RuntimeError::Coordinator(e.to_string()))?;
        let Some(pkg) = taken.key_package else {
            let store = self.store.lock().unwrap();
            store.set_join_request_status(
                &req.coordinator,
                &req.gid,
                &req.requester_pk,
                req.at_ms,
                "consumed-elsewhere",
            )?;
            store.add_ack(&AckRecord {
                coordinator: req.coordinator.clone(),
                kind: "join".into(),
                gid: req.gid.clone(),
                ref_id: req.requester_pk.clone(),
                at_ms: req.at_ms,
            })?;
            let _ = self.events_tx.send(RuntimeEvent::JoinRequestsUpdated);
            return Ok(());
        };
        let kp_bytes = verify_taken_key_package(&pkg, &req.requester_pk)
            .map_err(RuntimeError::Invalid)?;
        let info = inspect_key_package(&kp_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let pre_key = group
            .exporter_group_payload()
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;

        let existing_leaf = group
            .members()
            .into_iter()
            .find(|(_, id)| id.eq_ignore_ascii_case(&req.requester_pk))
            .map(|(l, _)| l);
        let commit_res = match existing_leaf {
            Some(leaf) if leaf != group.own_leaf_index() => group
                .commit_replace_members(&[leaf], &[&kp_bytes])
                .map_err(|e| RuntimeError::Mls(e.to_string()))?,
            Some(_) => return Err(RuntimeError::Invalid("Cannot replace self".into())),
            None => group
                .commit_add_members(&[&kp_bytes])
                .map_err(|e| RuntimeError::Mls(e.to_string()))?,
        };
        let sealed_commit = SealedPayload::seal(&pre_key, &commit_res.framed_commit_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let own_pk = self.signer.pubkey_hex();
        let post_snap = group.snapshot().map_err(|e| RuntimeError::Mls(e.to_string()))?;
        {
            let store = self.store.lock().unwrap();
            store.save_group(&GroupRecord {
                gid: req.gid.clone(),
                coordinator_pubkey: record.coordinator_pubkey.clone(),
                epoch: group.epoch(),
                last_cursor: record.last_cursor,
                fetch_cursor: record.fetch_cursor,
                join_epoch: record.join_epoch,
                status: record.status.clone(),
                metadata: group.metadata(),
                state_bytes: post_snap,
                created_at: record.created_at,
                unread_count: record.unread_count,
                mention_count: record.mention_count,
                last_read_cursor: record.last_read_cursor,
                member_count: group.members().len(),
                other_member: group.other_member(&own_pk),
                behind_cursor: record.behind_cursor,
                branch: record.branch.clone(),
            })?;
            store.record_outbound_echo(&OutboundEchoRecord {
                sealed_b64: sealed_commit.clone(),
                gid: req.gid.clone(),
                event_id: format!("join-{}", now_unix_millis()),
                kind: KIND_SYSTEM,
                created_at: now_unix_secs(),
                content: "Approved join request".into(),
                tags: Vec::new(),
                media_key: None,
            })?;
        }
        let posted = api
            .msg_post(&req.gid, &sealed_commit)
            .await
            .map_err(|e| RuntimeError::Coordinator(e.to_string()))?;
        if let Some(wb) = commit_res.welcome_bytes.as_deref() {
            api.welcome_store(
                &req.requester_pk,
                &info.kp_ref_hex,
                &B64.encode(wb),
                Some(posted.cursor),
            )
            .await
            .map_err(|e| RuntimeError::Coordinator(e.to_string()))?;
        }
        {
            let store = self.store.lock().unwrap();
            store.set_join_request_status(
                &req.coordinator,
                &req.gid,
                &req.requester_pk,
                req.at_ms,
                "approved",
            )?;
            store.add_ack(&AckRecord {
                coordinator: req.coordinator.clone(),
                kind: "join".into(),
                gid: req.gid.clone(),
                ref_id: req.requester_pk.clone(),
                at_ms: req.at_ms,
            })?;
        }
        let _ = self.events_tx.send(RuntimeEvent::GroupUpdated {
            gid: req.gid.clone(),
        });
        let _ = self.events_tx.send(RuntimeEvent::JoinRequestsUpdated);
        Ok(())
    }

    pub fn decline_join_request(&self, req: &JoinRequestRecord) -> Result<(), RuntimeError> {
        let store = self.store.lock().unwrap();
        store.set_join_request_status(
            &req.coordinator,
            &req.gid,
            &req.requester_pk,
            req.at_ms,
            "declined",
        )?;
        store.add_ack(&AckRecord {
            coordinator: req.coordinator.clone(),
            kind: "join".into(),
            gid: req.gid.clone(),
            ref_id: req.requester_pk.clone(),
            at_ms: req.at_ms,
        })?;
        let _ = self.events_tx.send(RuntimeEvent::JoinRequestsUpdated);
        Ok(())
    }

    // ---- Chat Sends & Media
}
