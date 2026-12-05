//! Groups and direct chats: creating them, their members and metadata, and the
//! links that invite people to them.

use super::*;

impl AccountRuntime {
    pub async fn create_group(
        &self,
        coordinator_pubkey: Option<&str>,
        name: &str,
        description: &str,
        extra_admins: Vec<String>,
        gid: Option<String>,
    ) -> Result<GroupRecord, RuntimeError> {
        self.create_group_with_icon(coordinator_pubkey, name, description, extra_admins, gid, None)
            .await
    }

    pub async fn create_group_with_icon(
        &self,
        coordinator_pubkey: Option<&str>,
        name: &str,
        description: &str,
        extra_admins: Vec<String>,
        gid: Option<String>,
        icon: Option<String>,
    ) -> Result<GroupRecord, RuntimeError> {
        let coord = match coordinator_pubkey {
            Some(c) => normalize_pubkey(c)
                .ok_or_else(|| RuntimeError::Invalid("Invalid coordinator pubkey".into()))?,
            None => self.default_coordinator_pubkey()?,
        };
        let gid = gid.unwrap_or_else(new_random_gid);
        let own_pk = self.signer.pubkey_hex().to_string();
        let mut admins = vec![own_pk.clone()];
        for a in extra_admins {
            if let Some(norm) = normalize_pubkey(&a)
                && !admins.contains(&norm)
            {
                admins.push(norm);
            }
        }
        let desc = description.trim();
        let meta = GroupMetadata {
            name: name.trim().to_string(),
            description: (!desc.is_empty()).then(|| desc.to_string()),
            admin_pubkeys: admins,
            icon,
            image_url: None,
            trailing: Vec::new(),
        };
        let group = CordnGroup::create(&gid, &own_pk, Some(&meta))
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let snap = group.snapshot().map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let now = now_unix_millis();
        let rec = GroupRecord {
            gid,
            coordinator_pubkey: coord,
            epoch: group.epoch(),
            last_cursor: 0,
            fetch_cursor: 0,
            join_epoch: group.epoch(),
            status: "active".into(),
            metadata: Some(meta),
            state_bytes: snap,
            created_at: now,
            unread_count: 0,
            mention_count: 0,
            last_read_cursor: 0,
            member_count: 1,
            other_member: None,
            behind_cursor: None,
            branch: None,
        };
        {
            let store = self.store.lock().unwrap();
            store.save_group(&rec)?;
        }
        let _ = self.events_tx.send(RuntimeEvent::GroupUpdated {
            gid: rec.gid.clone(),
        });
        Ok(rec)
    }

    pub async fn create_dm(
        &self,
        target_pubkey_or_npub: &str,
        coordinator_pubkey: Option<&str>,
    ) -> Result<GroupRecord, RuntimeError> {
        let (target_pk, hint_relays) = links::parse_user_target(target_pubkey_or_npub)
            .ok_or_else(|| {
                RuntimeError::Invalid("Enter a valid npub, nprofile, nostr: link, or 64-hex pubkey".into())
            })?;
        if target_pk == self.signer.pubkey_hex() {
            return Err(RuntimeError::Invalid("Cannot start a DM with yourself".into()));
        }
        if !hint_relays.is_empty() && matches!(self.transport_override, TransportOverride::RealRelays) {
            let _ = self
                .fetch_profiles_with_hints(&[target_pk.clone()], &hint_relays)
                .await;
        }
        // Return existing active 2-member DM if present.
        if let Some(existing) = self
            .store_snapshot_groups()?
            .into_iter()
            .find(|g| g.status == "active" && g.other_member.as_deref() == Some(target_pk.as_str()))
        {
            return Ok(existing);
        }

        let created = self
            .create_group(
                coordinator_pubkey,
                "",
                "",
                vec![target_pk.clone()],
                None,
            )
            .await?;
        if let Err(err) = self.invite_members(&created.gid, &[target_pk]).await {
            // Mark aborted group inactive so empty failed DM doesn't clutter rail.
            let mut failed = created.clone();
            failed.status = "inactive".into();
            let store = self.store.lock().unwrap();
            let _ = store.save_group(&failed);
            return Err(err);
        }
        self.store_group(&created.gid)?
            .ok_or_else(|| RuntimeError::Invalid("Group disappeared after invite".into()))
    }

    pub async fn invite_members(
        &self,
        gid: &str,
        target_pubkeys: &[String],
    ) -> Result<Vec<String>, RuntimeError> {
        let lock = self.group_lock(gid).await;
        let _guard = lock.lock().await;
        // A commit staged on a view behind the stream is refused by every
        // member who is not behind (Cordn multi-device section 10.6), so
        // read what is there first. A coordinator that cannot be reached
        // could not take the commit either.
        self.catch_up_group_locked(gid).await?;
        let record = self
            .store_group(gid)?
            .ok_or_else(|| RuntimeError::Invalid(format!("Group {gid} not found")))?;
        if record.status != "active" {
            return Err(RuntimeError::Invalid(format!("Group {gid} is {}", record.status)));
        }

        let mut group = CordnGroup::restore_snapshot(&record.state_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let existing_pks: HashSet<String> = group
            .members()
            .into_iter()
            .map(|(_, pk)| pk.to_ascii_lowercase())
            .collect();
        let mut wanted = Vec::new();
        let mut extra_relays = Vec::new();
        for p in target_pubkeys {
            if let Some((pk, hints)) = links::parse_user_target(p)
                && !existing_pks.contains(&pk)
                && !wanted.contains(&pk)
            {
                wanted.push(pk);
                extra_relays.extend(hints);
            }
        }
        if wanted.is_empty() {
            return Ok(Vec::new());
        }
        if !extra_relays.is_empty()
            && matches!(self.transport_override, TransportOverride::RealRelays)
        {
            let _ = self.fetch_profiles_with_hints(&wanted, &extra_relays).await;
        }

        let api = self.session(&record.coordinator_pubkey).await?;
        let mut taken = Vec::new();
        for pk in &wanted {
            let out = match api.kp_take(pk).await {
                Ok(out) => out,
                Err(e) => {
                    let msg = e.to_string();
                    self.record_coordinator_result(&record.coordinator_pubkey, Err(&msg));
                    return Err(RuntimeError::Coordinator(msg));
                }
            };
            let Some(pkg) = out.key_package else {
                continue;
            };
            let kp_bytes = verify_taken_key_package(&pkg, pk)
                .map_err(|e| RuntimeError::Invalid(format!("Invalid key package for {pk}: {e}")))?;
            let info = inspect_key_package(&kp_bytes)
                .map_err(|e| RuntimeError::Mls(format!("Malformed key package: {e}")))?;
            taken.push((pk.clone(), info.kp_ref_hex, kp_bytes));
        }
        if taken.is_empty() {
            return Err(RuntimeError::Invalid(
                "No valid KeyPackages available on coordinator for target user(s)".into(),
            ));
        }

        let pre_key = group
            .exporter_group_payload()
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let kp_slices: Vec<&[u8]> = taken.iter().map(|(_, _, b)| b.as_slice()).collect();
        let commit_res = group
            .commit_add_members(&kp_slices)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let sealed_commit = SealedPayload::seal(&pre_key, &commit_res.framed_commit_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;

        // Persist post-commit MLS state BEFORE posting commit.
        let own_pk = self.signer.pubkey_hex();
        let post_snap = group.snapshot().map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let members_now = group.members();
        let other = group.other_member(&own_pk);
        let meta = group.metadata();
        {
            let store = self.store.lock().unwrap();
            store.save_group(&GroupRecord {
                gid: gid.to_string(),
                coordinator_pubkey: record.coordinator_pubkey.clone(),
                epoch: group.epoch(),
                last_cursor: record.last_cursor,
                fetch_cursor: record.fetch_cursor,
                join_epoch: record.join_epoch,
                status: record.status.clone(),
                metadata: meta.clone(),
                state_bytes: post_snap,
                created_at: record.created_at,
                unread_count: record.unread_count,
                mention_count: record.mention_count,
                last_read_cursor: record.last_read_cursor,
                member_count: members_now.len(),
                other_member: other,
                behind_cursor: record.behind_cursor,
                branch: record.branch.clone(),
            })?;
            // Store empty echo record so our own echoed commit advances cleanly without decryption error.
            store.record_outbound_echo(&OutboundEchoRecord {
                sealed_b64: sealed_commit.clone(),
                gid: gid.to_string(),
                event_id: format!("commit-{}", now_unix_millis()),
                kind: KIND_SYSTEM,
                created_at: now_unix_secs(),
                content: format!(
                    "Added {}",
                    taken
                        .iter()
                        .map(|(pk, _, _)| format!("nostr:{}", crate::nostr::bech32::encode_npub(pk).unwrap_or_else(|| pk.clone())))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                tags: Vec::new(),
                media_key: None,
            })?;
        }

        let posted = match api.msg_post(gid, &sealed_commit).await {
            Ok(p) => {
                self.record_coordinator_result(&record.coordinator_pubkey, Ok(()));
                p
            }
            Err(e) => {
                let msg = e.to_string();
                self.record_coordinator_result(&record.coordinator_pubkey, Err(&msg));
                return Err(RuntimeError::Coordinator(msg));
            }
        };

        if let Some(welcome_bytes) = commit_res.welcome_bytes.as_deref() {
            let welcome_64 = B64.encode(welcome_bytes);
            for (pk, kp_ref, _) in &taken {
                api.welcome_store(pk, kp_ref, &welcome_64, Some(posted.cursor))
                    .await
                    .map_err(|e| RuntimeError::Coordinator(e.to_string()))?;
            }
        }

        // Persist local system message + updated cursor.
        let sys_msg = MessageRecord {
            gid: gid.to_string(),
            cursor: posted.cursor,
            event_id: format!("sys-add-{}-{}", posted.cursor, now_unix_millis()),
            sender: own_pk.to_string(),
            kind: KIND_SYSTEM,
            created_at: now_unix_secs(),
            at_ms: posted.at,
            direction: "outbound".into(),
            content: format!("Invited {} member(s)", taken.len()),
            tags: Vec::new(),
            media_key: None,
        };
        {
            let store = self.store.lock().unwrap();
            store.insert_messages(&[sys_msg.clone()])?;
            if let Some(mut g) = store.load_group(gid)? {
                g.last_cursor = g.last_cursor.max(posted.cursor);
                // The fetch cursor stays where reading got to: others may
                // have posted between that and this post, and this post
                // comes back through the stream as its own echo.
                store.save_group(&g)?;
            }
        }
        let _ = self.events_tx.send(RuntimeEvent::MessagesAdded {
            gid: gid.to_string(),
            messages: vec![sys_msg],
        });
        let _ = self.events_tx.send(RuntimeEvent::GroupUpdated {
            gid: gid.to_string(),
        });
        Ok(taken.into_iter().map(|(pk, _, _)| pk).collect())
    }

    pub async fn update_group_metadata(
        &self,
        gid: &str,
        name: Option<&str>,
        description: Option<&str>,
    ) -> Result<GroupMetadata, RuntimeError> {
        let lock = self.group_lock(gid).await;
        let _guard = lock.lock().await;
        // A commit staged on a view behind the stream is refused by every
        // member who is not behind (Cordn multi-device section 10.6), so
        // read what is there first. A coordinator that cannot be reached
        // could not take the commit either.
        self.catch_up_group_locked(gid).await?;
        let record = self
            .store_group(gid)?
            .ok_or_else(|| RuntimeError::Invalid(format!("Group {gid} not found")))?;
        let mut group = CordnGroup::restore_snapshot(&record.state_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        // The other members refuse a change of settings from anyone but an
        // admin, and this client would go on alone with it.
        if !group.is_admin(self.signer.pubkey_hex()) {
            return Err(RuntimeError::Invalid(
                "Only group admins can change group settings".into(),
            ));
        }
        let mut meta = group
            .editable_metadata()
            .map_err(|e| RuntimeError::Invalid(e.to_string()))?;
        if let Some(n) = name {
            meta.name = n.trim().to_string();
        }
        if let Some(d) = description {
            let trimmed = d.trim();
            meta.description = (!trimmed.is_empty()).then(|| trimmed.to_string());
        }
        let pre_key = group
            .exporter_group_payload()
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let commit_res = group
            .commit_metadata(&meta)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let sealed_commit = SealedPayload::seal(&pre_key, &commit_res.framed_commit_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let snap = group.snapshot().map_err(|e| RuntimeError::Mls(e.to_string()))?;
        {
            let store = self.store.lock().unwrap();
            let mut updated = record.clone();
            updated.epoch = group.epoch();
            updated.metadata = Some(meta.clone());
            updated.state_bytes = snap;
            store.save_group(&updated)?;
            store.record_outbound_echo(&OutboundEchoRecord {
                sealed_b64: sealed_commit.clone(),
                gid: gid.to_string(),
                event_id: format!("meta-{}", now_unix_millis()),
                kind: KIND_SYSTEM,
                created_at: now_unix_secs(),
                content: "Updated group details".into(),
                tags: Vec::new(),
                media_key: None,
            })?;
        }
        let api = self.session(&record.coordinator_pubkey).await?;
        let posted = match api.msg_post(gid, &sealed_commit).await {
            Ok(p) => {
                self.record_coordinator_result(&record.coordinator_pubkey, Ok(()));
                p
            }
            Err(e) => {
                let msg = e.to_string();
                self.record_coordinator_result(&record.coordinator_pubkey, Err(&msg));
                return Err(RuntimeError::Coordinator(msg));
            }
        };
        {
            let store = self.store.lock().unwrap();
            if let Some(mut g) = store.load_group(gid)? {
                g.last_cursor = g.last_cursor.max(posted.cursor);
                // The fetch cursor stays where reading got to: others may
                // have posted between that and this post, and this post
                // comes back through the stream as its own echo.
                store.save_group(&g)?;
            }
        }
        let _ = self.events_tx.send(RuntimeEvent::GroupUpdated {
            gid: gid.to_string(),
        });
        Ok(meta)
    }

    pub async fn remove_member(
        &self,
        gid: &str,
        member_pubkey_or_npub: &str,
    ) -> Result<GroupRecord, RuntimeError> {
        let (target_pk, _) = links::parse_user_target(member_pubkey_or_npub).ok_or_else(|| {
            RuntimeError::Invalid("Enter a valid npub, nprofile, or 64-hex pubkey".into())
        })?;
        let own_pk = self.signer.pubkey_hex().to_string();
        if target_pk.eq_ignore_ascii_case(&own_pk) {
            return Err(RuntimeError::Invalid(
                "Use Leave Group to remove yourself".into(),
            ));
        }

        let lock = self.group_lock(gid).await;
        let _guard = lock.lock().await;
        // A commit staged on a view behind the stream is refused by every
        // member who is not behind (Cordn multi-device section 10.6), so
        // read what is there first. A coordinator that cannot be reached
        // could not take the commit either.
        self.catch_up_group_locked(gid).await?;
        let record = self
            .store_group(gid)?
            .ok_or_else(|| RuntimeError::Invalid(format!("Group {gid} not found")))?;
        if record.status != "active" {
            return Err(RuntimeError::Invalid(format!(
                "Group {gid} is {}",
                record.status
            )));
        }

        let mut group = CordnGroup::restore_snapshot(&record.state_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        if !group.is_admin(&own_pk) {
            return Err(RuntimeError::Invalid(
                "Only group admins can remove members".into(),
            ));
        }
        let leaf_idx = group
            .members()
            .into_iter()
            .find(|(_, pk)| pk.eq_ignore_ascii_case(&target_pk))
            .map(|(leaf, _)| leaf)
            .ok_or_else(|| RuntimeError::Invalid("That user is not a member of this group".into()))?;

        let pre_key = group
            .exporter_group_payload()
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let commit_res = group
            .commit_remove_member(leaf_idx)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let sealed_commit = SealedPayload::seal(&pre_key, &commit_res.framed_commit_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;

        let post_snap = group.snapshot().map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let members_now = group.members();
        let other = group.other_member(&own_pk);
        let meta = group.metadata();
        {
            let store = self.store.lock().unwrap();
            store.save_group(&GroupRecord {
                gid: gid.to_string(),
                coordinator_pubkey: record.coordinator_pubkey.clone(),
                epoch: group.epoch(),
                last_cursor: record.last_cursor,
                fetch_cursor: record.fetch_cursor,
                join_epoch: record.join_epoch,
                status: record.status.clone(),
                metadata: meta,
                state_bytes: post_snap,
                created_at: record.created_at,
                unread_count: record.unread_count,
                mention_count: record.mention_count,
                last_read_cursor: record.last_read_cursor,
                member_count: members_now.len(),
                other_member: other,
                behind_cursor: record.behind_cursor,
                branch: record.branch.clone(),
            })?;
            store.record_outbound_echo(&OutboundEchoRecord {
                sealed_b64: sealed_commit.clone(),
                gid: gid.to_string(),
                event_id: format!("rm-{}", now_unix_millis()),
                kind: KIND_SYSTEM,
                created_at: now_unix_secs(),
                content: "Removed member".into(),
                tags: Vec::new(),
                media_key: None,
            })?;
        }

        let api = self.session(&record.coordinator_pubkey).await?;
        let posted = match api.msg_post(gid, &sealed_commit).await {
            Ok(p) => {
                self.record_coordinator_result(&record.coordinator_pubkey, Ok(()));
                p
            }
            Err(e) => {
                let msg = e.to_string();
                self.record_coordinator_result(&record.coordinator_pubkey, Err(&msg));
                return Err(RuntimeError::Coordinator(msg));
            }
        };

        let sys_msg = MessageRecord {
            gid: gid.to_string(),
            cursor: posted.cursor,
            event_id: format!("sys-rm-{}-{}", posted.cursor, now_unix_millis()),
            sender: own_pk,
            kind: KIND_SYSTEM,
            created_at: now_unix_secs(),
            at_ms: posted.at,
            direction: "outbound".into(),
            content: "Removed member".into(),
            tags: Vec::new(),
            media_key: None,
        };
        {
            let store = self.store.lock().unwrap();
            store.insert_messages(&[sys_msg.clone()])?;
            if let Some(mut g) = store.load_group(gid)? {
                g.last_cursor = g.last_cursor.max(posted.cursor);
                // The fetch cursor stays where reading got to: others may
                // have posted between that and this post, and this post
                // comes back through the stream as its own echo.
                store.save_group(&g)?;
            }
        }
        let _ = self.events_tx.send(RuntimeEvent::MessagesAdded {
            gid: gid.to_string(),
            messages: vec![sys_msg],
        });
        let _ = self.events_tx.send(RuntimeEvent::GroupUpdated {
            gid: gid.to_string(),
        });
        self.store_group(gid)?
            .ok_or_else(|| RuntimeError::Invalid(format!("Group {gid} missing after remove")))
    }

    pub async fn leave_group(&self, gid: &str) -> Result<(), RuntimeError> {
        let lock = self.group_lock(gid).await;
        let _guard = lock.lock().await;
        {
            let store = self.store.lock().unwrap();
            if store.load_group(gid)?.is_none() {
                return Err(RuntimeError::Invalid(format!("Group {gid} not found")));
            }
            store.set_group_status(gid, "left")?;
        }
        let _ = self.events_tx.send(RuntimeEvent::GroupUpdated {
            gid: gid.to_string(),
        });
        Ok(())
    }

    pub async fn request_join_link(&self, input: &str) -> Result<GroupRef, RuntimeError> {
        let parsed = links::parse(input);
        let group_ref = match parsed.link {
            Some(CordnLink::Group { reference, .. }) => reference,
            _ => {
                return Err(RuntimeError::Invalid(
                    parsed.error.unwrap_or_else(|| {
                        "Enter a valid cordn1... invite code or https://staircase.chat link".into()
                    }),
                ));
            }
        };
        let coord_pk = group_ref
            .coordinator_pubkey
            .clone()
            .unwrap_or(self.default_coordinator_pubkey()?);
        if !group_ref.relays.is_empty() {
            let _ = self.add_coordinator(&coord_pk, None, group_ref.relays.clone(), false);
        }
        let kp = self.publish_key_package(&coord_pk, false).await?;
        let api = self.session(&coord_pk).await?;
        api.join_request_store(&group_ref.gid, &kp.kp_ref)
            .await
            .map_err(|e| RuntimeError::Coordinator(e.to_string()))?;
        Ok(group_ref)
    }

    pub fn share_group_link(&self, gid: &str, web_link: bool) -> Result<String, RuntimeError> {
        let g = self
            .store_group(gid)?
            .ok_or_else(|| RuntimeError::Invalid(format!("Group {gid} not found")))?;
        let coords = self.store_coordinators()?;
        let relays = coords
            .into_iter()
            .find(|c| c.pubkey == g.coordinator_pubkey)
            .map(|c| c.relays)
            .unwrap_or_default();
        let gref = GroupRef::new(gid, Some(g.coordinator_pubkey), relays);
        let name = g
            .metadata
            .as_ref()
            .map(|m| m.name.as_str())
            .filter(|s| !s.is_empty());
        let icon = g.metadata.as_ref().and_then(|m| m.icon.as_deref());
        let result = if web_link {
            links::group_share(&gref, name, icon)
        } else {
            links::group_code(&gref, name, icon)
        };
        result.ok_or_else(|| RuntimeError::Invalid("Failed to encode group invite".into()))
    }

    // ---- Inbox & Join Requests
}
