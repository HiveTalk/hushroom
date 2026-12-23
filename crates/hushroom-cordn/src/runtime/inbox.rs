//! What coordinators hold for the account: welcomes to groups and requests to
//! join the groups it administers.

use super::*;

impl AccountRuntime {
    pub fn answered_join_requests_count(&self) -> Result<usize, RuntimeError> {
        let store = self.store.locked();
        Ok(store.answered_join_requests_count()?)
    }

    pub fn dismiss_answered_join_requests(&self) -> Result<usize, RuntimeError> {
        let n = {
            let store = self.store.locked();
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
        for (nw, nj) in outcomes.into_iter().flatten() {
            new_welcomes += nw;
            new_joins += nj;
        }
        // After the poll and not only for what it brought: a welcome taken
        // by an earlier build, or before its key package was at hand, is
        // read now.
        let read = self.read_pending_welcomes().unwrap_or(0);
        // And the welcomes a join request by link is waiting on open their
        // rooms without asking; anything else stays in the Inbox.
        self.accept_requested_welcomes().await;
        if new_welcomes > 0 || read > 0 {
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
            let store = self.store.locked();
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
                let store = self.store.locked();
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
                        member_count: None,
                    })?;
                    new_welcomes += 1;
                }
            }
            Err(e) => {
                any_error = Some(e.to_string());
            }
        }

        let admin_gids: Vec<String> = {
            let store = self.store.locked();
            store
                .group_infos()?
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
                let store = self.store.locked();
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
                    let mut to_auto_admit: Vec<JoinRequestRecord> = Vec::new();
                    {
                        let folders = self.store_folders().unwrap_or_default();
                        let store = self.store.locked();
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
                            if folders.auto_admit_of(&rec.gid) {
                                to_auto_admit.push(rec);
                            }
                        }
                    }
                    for rec in to_auto_admit {
                        let _ = self.approve_join_request(&rec).await;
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

    /// Reads each pending welcome that has not been read yet and writes down
    /// its group, its group's name, who made it and how many members there
    /// are, so an invitation can say what it is for before it is answered.
    /// Reading sends nothing and uses nothing up. A welcome that cannot be
    /// read (its key package is gone, or it is damaged) is left as it is and
    /// tried again next time. Returns how many were read.
    pub fn read_pending_welcomes(&self) -> Result<usize, RuntimeError> {
        let unread: Vec<(WelcomeRecord, KeyPackageRecord)> = {
            let store = self.store.locked();
            let mut unread = Vec::new();
            for w in store.pending_welcomes()? {
                if w.gid.is_some() {
                    continue;
                }
                if let Ok(Some(kp)) = store.load_key_package(&w.kp_ref) {
                    unread.push((w, kp));
                }
            }
            unread
        };
        // The store is not held while the welcomes are opened.
        let previews: Vec<(WelcomeRecord, WelcomePreview)> = unread
            .into_iter()
            .filter_map(|(w, kp)| {
                let bytes = B64.decode(&w.welcome_b64).ok()?;
                let preview =
                    CordnGroup::preview_welcome(&bytes, &kp.kp_bytes, &kp.priv_bytes).ok()?;
                Some((w, preview))
            })
            .collect();
        let store = self.store.locked();
        for (w, preview) in &previews {
            store.set_welcome_preview(
                w,
                &preview.gid,
                preview.inviter.as_deref(),
                preview.name.as_deref(),
                preview.member_count,
            )?;
        }
        Ok(previews.len())
    }

    pub async fn accept_welcome(&self, w: &WelcomeRecord) -> Result<GroupRecord, RuntimeError> {
        self.accept_welcome_inner(w, false).await?.ok_or_else(|| {
            RuntimeError::Invalid("This invitation has already been answered".into())
        })
    }

    /// Opens the pending welcomes a join sent by link is waiting on, with
    /// no further ask: each one whose group the request named joins its
    /// room. A welcome that does not match a sent request — or cannot be
    /// read — stays pending for the Inbox like any other invitation.
    async fn accept_requested_welcomes(&self) {
        // The store is not held while welcomes are opened; the matching
        // set is read once, scoped to this block.
        let waiting: Vec<WelcomeRecord> = {
            let store = self.store.locked();
            let Ok(sent) = store.sent_join_requests() else {
                return;
            };
            if sent.is_empty() {
                return;
            }
            let waits: HashSet<(String, String)> = sent
                .iter()
                .map(|r| (r.coordinator.to_ascii_lowercase(), r.gid.clone()))
                .collect();
            store
                .pending_welcomes()
                .unwrap_or_default()
                .into_iter()
                .filter(|w| {
                    w.gid.as_ref().is_some_and(|gid| {
                        waits.contains(&(w.coordinator.to_ascii_lowercase(), gid.clone()))
                    })
                })
                .collect()
        };
        for w in waiting {
            // A poll may run this twice or race a manual accept; the
            // store-side check inside makes only the first one join.
            if let Ok(Some(group)) = self.accept_welcome_inner(&w, true).await {
                let _ = self
                    .events_tx
                    .send(RuntimeEvent::RequestedRoomJoined { gid: group.gid });
            }
        }
    }

    async fn accept_welcome_inner(
        &self,
        w: &WelcomeRecord,
        requested_only: bool,
    ) -> Result<Option<GroupRecord>, RuntimeError> {
        let kp = {
            let store = self.store.locked();
            store.load_key_package(&w.kp_ref)?
        }
        .ok_or_else(|| {
            RuntimeError::Invalid(format!(
                "Missing local key package for welcome {}",
                w.kp_ref
            ))
        })?;

        let welcome_bytes = B64
            .decode(&w.welcome_b64)
            .map_err(|_| RuntimeError::Invalid("Invalid welcome base64".into()))?;
        let group = CordnGroup::join_from_welcome(&welcome_bytes, &kp.kp_bytes, &kp.priv_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;

        // The welcome must have landed this identity's own leaf: one
        // addressed to another account is refused before anything is
        // written for it.
        let own_pk = self.signer.pubkey_hex();
        if !group
            .own_identity_hex()
            .is_some_and(|id| id.eq_ignore_ascii_case(own_pk))
        {
            return Err(RuntimeError::Invalid(
                "This invitation belongs to another Cordn identity".into(),
            ));
        }

        let gid = group.gid();
        let after = w.after_cursor.unwrap_or(0);
        let snap = group
            .snapshot()
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let members = group.members();
        let other = group.other_member(own_pk);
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
            state_bytes: snap.into(),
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
            let store = self.store.locked();
            // The pending check and every write are one store transaction:
            // a stale record — a manual click on an answered welcome, a
            // second window's runtime, a cancelled request — joins nothing.
            if !store.record_accepted_welcome(w, &rec, !kp.is_last_resort, requested_only)? {
                return Ok(None);
            }
        }
        // An automatic join does not wait on the catch-up: the group's own
        // updates and the app opening it bring it current.
        if !requested_only {
            let _ = self.catch_up_group(&gid).await;
        }
        let _ = self
            .events_tx
            .send(RuntimeEvent::GroupUpdated { gid: gid.clone() });
        let _ = self.events_tx.send(RuntimeEvent::WelcomesUpdated);
        self.wake_md_publisher();
        Ok(Some(self.store_group(&gid)?.ok_or_else(|| {
            RuntimeError::Invalid("Joined group missing from store".into())
        })?))
    }

    /// The joins this account sent by link and still waits on.
    pub fn store_sent_join_requests(
        &self,
    ) -> Result<Vec<crate::store::SentJoinRequest>, RuntimeError> {
        Ok(self.store.locked().sent_join_requests()?)
    }

    /// Stops waiting on a sent join request: should its welcome still
    /// arrive it is left for the Inbox like any other invitation. Nothing
    /// is sent to the coordinator.
    pub fn stop_waiting_for_join(&self, coordinator: &str, gid: &str) -> Result<(), RuntimeError> {
        {
            let store = self.store.locked();
            store.clear_sent_join_request(coordinator, gid)?;
        }
        let _ = self.events_tx.send(RuntimeEvent::SentJoinRequestsUpdated);
        Ok(())
    }

    pub fn decline_welcome(&self, w: &WelcomeRecord) -> Result<(), RuntimeError> {
        // Declining answers the invitation only; a sent join request it
        // may have come from is stopped explicitly, not by this.
        if self.store.locked().record_declined_welcome(w)? {
            let _ = self.events_tx.send(RuntimeEvent::WelcomesUpdated);
        }
        Ok(())
    }

    /// Admits every join request to `gid` that waits, as one arriving after
    /// auto-admit was turned on would be. Answers how many were admitted,
    /// and the first failure, if any.
    pub async fn admit_pending_join_requests(
        &self,
        gid: &str,
    ) -> Result<(usize, Option<String>), RuntimeError> {
        let waiting: Vec<JoinRequestRecord> = self
            .store_pending_join_requests()?
            .into_iter()
            .filter(|r| r.gid == gid)
            .collect();
        let mut admitted = 0;
        let mut failure = None;
        for rec in waiting {
            match self.approve_join_request(&rec).await {
                Ok(()) => {
                    admitted += 1;
                }
                Err(e) => {
                    failure.get_or_insert_with(|| e.to_string());
                }
            }
        }
        Ok((admitted, failure))
    }

    pub async fn approve_join_request(&self, req: &JoinRequestRecord) -> Result<(), RuntimeError> {
        let target = req
            .kp_ref
            .as_deref()
            .unwrap_or(&req.requester_pk)
            .to_string();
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
        // As with an invitation: the other members refuse an addition from
        // anyone but an admin, so it is not made, and the requester's key
        // package is not spent on it.
        if !group.is_admin(self.signer.pubkey_hex()) {
            return Err(RuntimeError::Invalid(
                "Only group admins can add members".into(),
            ));
        }
        let api = self.session(&req.coordinator).await?;
        let taken = api
            .kp_take(&target)
            .await
            .map_err(|e| RuntimeError::Coordinator(e.to_string()))?;
        let Some(pkg) = taken.key_package else {
            let store = self.store.locked();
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
        let kp_bytes =
            verify_taken_key_package(&pkg, &req.requester_pk).map_err(RuntimeError::Invalid)?;
        let info = inspect_key_package(&kp_bytes).map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let pre_key = group
            .exporter_group_payload()
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;

        let existing_leaf = group
            .members()
            .into_iter()
            .find(|(_, id)| id.eq_ignore_ascii_case(&req.requester_pk))
            .map(|(l, _)| l);
        // Someone already in the group is re-added as a repair, not greeted.
        let greeting = if existing_leaf.is_none() {
            let name = record
                .metadata
                .as_ref()
                .map(|m| m.name.as_str())
                .unwrap_or("");
            greeting_of(&self.store_folders().unwrap_or_default(), &req.gid, name)
        } else {
            None
        };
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
        // Once the commit is seen to have landed, the requester gets the
        // welcome and the request is marked answered; a commit that lost
        // leaves the request as it was, to be approved again.
        self.post_commit_locked(
            &api,
            &record,
            &group,
            commits::StagedCommit {
                sealed: sealed_commit,
                echo_event_id: format!("join-{}", now_unix_millis()),
                label: "Approved join request".into(),
                followup: commits::CommitFollowup {
                    welcome_64: commit_res
                        .welcome_bytes
                        .as_deref()
                        .map(|bytes| B64.encode(bytes)),
                    welcomes: vec![(req.requester_pk.clone(), info.kp_ref_hex.clone())],
                    join_request: Some(commits::AnsweredJoinRequest {
                        coordinator: req.coordinator.clone(),
                        requester_pk: req.requester_pk.clone(),
                        at_ms: req.at_ms,
                    }),
                    repair: false,
                },
            },
        )
        .await?;
        // The greeting goes out only once the commit is seen to have landed,
        // sealed at the epoch after it, so it is the first thing the newcomer
        // can read. Sending takes the group's lock, held until now.
        drop(_guard);
        if let Some(text) = greeting {
            let _ = self.send_text(&req.gid, &text, None).await;
        }
        let _ = self.events_tx.send(RuntimeEvent::GroupUpdated {
            gid: req.gid.clone(),
        });
        let _ = self.events_tx.send(RuntimeEvent::JoinRequestsUpdated);
        Ok(())
    }

    pub fn decline_join_request(&self, req: &JoinRequestRecord) -> Result<(), RuntimeError> {
        let store = self.store.locked();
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

/// The greeting the chat of `gid` sends the members this device adds to it,
/// if it has one: its own or its folder's greeting switch, then its own or
/// its folder's words, or the default naming the group.
pub(super) fn greeting_of(folders: &FolderDoc, gid: &str, group_name: &str) -> Option<String> {
    if !folders.greet_of(gid) {
        return None;
    }
    let text = folders.greet_text_of(gid).trim();
    Some(if text.is_empty() {
        crate::chat::default_greeting(group_name)
    } else {
        text.to_string()
    })
}
