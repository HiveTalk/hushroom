//! Groups and direct chats: creating them, their members and metadata, and the
//! links that invite people to them.

use super::*;

/// What happened when a group invitation could not be delivered directly to
/// every selected person: direct MLS Welcomes, private invitation links, and
/// link deliveries that could not be sent.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InviteMembersOutcome {
    /// People added directly with an MLS Welcome.
    pub added: Vec<String>,
    /// People sent a private group link through an existing or new DM.
    pub link_sent: Vec<String>,
    /// People whose private link could not be delivered.
    pub failed: Vec<String>,
}

impl AccountRuntime {
    pub async fn create_group(
        &self,
        coordinator_pubkey: Option<&str>,
        name: &str,
        description: &str,
        extra_admins: Vec<String>,
        gid: Option<String>,
    ) -> Result<GroupRecord, RuntimeError> {
        self.create_group_with_icon(
            coordinator_pubkey,
            name,
            description,
            extra_admins,
            gid,
            None,
        )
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
        self.create_group_with_picture(
            coordinator_pubkey,
            name,
            description,
            extra_admins,
            gid,
            icon,
            None,
        )
        .await
    }

    /// A new group of this account alone, as [`Self::create_group`] makes
    /// one, with an icon and the address of a picture in its settings
    /// (Cordn spec/01 sections 5.4 and 5.5). This account is always one of
    /// its admins, and `extra_admins` the others.
    #[allow(clippy::too_many_arguments)]
    pub async fn create_group_with_picture(
        &self,
        coordinator_pubkey: Option<&str>,
        name: &str,
        description: &str,
        extra_admins: Vec<String>,
        gid: Option<String>,
        icon: Option<String>,
        image_url: Option<String>,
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
            icon: icon.filter(|i| !i.trim().is_empty()),
            image_url: image_url
                .map(|u| u.trim().to_owned())
                .filter(|u| !u.is_empty()),
            trailing: Vec::new(),
        };
        let group = CordnGroup::create(&gid, &own_pk, Some(&meta))
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let snap = group
            .snapshot()
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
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
            state_bytes: snap.into(),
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
            let store = self.store.locked();
            store.save_group(&rec)?;
        }
        let _ = self.events_tx.send(RuntimeEvent::GroupUpdated {
            gid: rec.gid.clone(),
        });
        self.wake_md_publisher();
        Ok(rec)
    }

    pub async fn create_dm(
        &self,
        target_pubkey_or_npub: &str,
        coordinator_pubkey: Option<&str>,
    ) -> Result<GroupRecord, RuntimeError> {
        let (target_pk, hint_relays) =
            links::parse_user_target(target_pubkey_or_npub).ok_or_else(|| {
                RuntimeError::Invalid(
                    "Enter a valid npub, nprofile, nostr: link, or 64-hex pubkey".into(),
                )
            })?;
        if target_pk == self.signer.pubkey_hex() {
            return Err(RuntimeError::Invalid(
                "Cannot start a DM with yourself".into(),
            ));
        }
        if !hint_relays.is_empty()
            && matches!(self.transport_override, TransportOverride::RealRelays)
        {
            let _ = self
                .fetch_profiles_with_hints(std::slice::from_ref(&target_pk), &hint_relays)
                .await;
        }
        // Return existing active 2-member DM if present.
        if let Some(existing) = self
            .store_group_infos()?
            .into_iter()
            .find(|g| g.status == "active" && g.other_member.as_deref() == Some(target_pk.as_str()))
            && let Some(record) = self.store_group(&existing.gid)?
        {
            return Ok(record);
        }

        // Prefer the coordinator the caller has in mind, but only if the
        // target has a usable package there. In a group, people can have
        // joined through a link and publish packages on another connected
        // coordinator, so blindly using the group's host can strand a new DM.
        let preferred = coordinator_pubkey
            .map(|pk| {
                normalize_pubkey(pk)
                    .ok_or_else(|| RuntimeError::Invalid("Invalid coordinator pubkey".into()))
            })
            .transpose()?;
        let listed = self
            .reachable(std::slice::from_ref(&target_pk))
            .await
            .people
            .into_iter()
            .find(|person| person.pubkey.eq_ignore_ascii_case(&target_pk))
            .ok_or_else(|| {
                RuntimeError::Invalid(
                    "No key package for this person on any connected coordinator".into(),
                )
            })?;
        let coord = preferred
            .filter(|pk| {
                listed
                    .coordinators
                    .iter()
                    .any(|on| on.eq_ignore_ascii_case(pk))
            })
            .unwrap_or(listed.coordinator);
        let created = self
            .create_group(Some(&coord), "", "", vec![target_pk.clone()], None)
            .await?;
        if let Err(err) = self.invite_members(&created.gid, &[target_pk]).await {
            // Mark aborted group inactive so empty failed DM doesn't clutter rail.
            let mut failed = created.clone();
            failed.status = "inactive".into();
            let store = self.store.locked();
            let _ = store.save_group(&failed);
            return Err(err);
        }
        self.store_group(&created.gid)?
            .ok_or_else(|| RuntimeError::Invalid("Group disappeared after invite".into()))
    }

    /// Invites directly where the group host has a KeyPackage, then privately
    /// sends a group link to the remaining people through an existing or newly
    /// reachable DM. Accepting that link publishes the recipient's own
    /// package on the group host and creates a normal, admin-reviewed join
    /// request; it never admits a requester by itself.
    pub async fn invite_members_with_links(
        &self,
        gid: &str,
        target_pubkeys: &[String],
    ) -> Result<InviteMembersOutcome, RuntimeError> {
        let before = self
            .store_group(gid)?
            .ok_or_else(|| RuntimeError::Invalid(format!("Group {gid} not found")))?;
        if before.status != "active" {
            return Err(RuntimeError::Invalid(format!(
                "Group {gid} is {}",
                before.status
            )));
        }
        let before_group = CordnGroup::restore_snapshot(&before.state_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let own = self.signer.pubkey_hex().to_ascii_lowercase();
        if !before_group.is_admin(&own) {
            return Err(RuntimeError::Invalid(
                "Only group admins can add members".into(),
            ));
        }
        let before_members: HashSet<String> = before_group
            .members()
            .into_iter()
            .map(|(_, pk)| pk.to_ascii_lowercase())
            .collect();

        let mut requested = Vec::new();
        for target in target_pubkeys {
            if let Some((pk, _)) = links::parse_user_target(target)
                && pk != own
                && !requested.contains(&pk)
            {
                requested.push(pk);
            }
        }
        if requested.is_empty() {
            return Err(RuntimeError::Invalid(
                "Enter at least one valid person to invite".into(),
            ));
        }

        // A partial direct invite is useful; people without a package on the
        // host are handled below. If delivery errored after a commit landed,
        // read the roster below before deciding who still needs a link.
        let direct = self.invite_members(gid, target_pubkeys).await;
        let after = self
            .store_group(gid)?
            .ok_or_else(|| RuntimeError::Invalid(format!("Group {gid} disappeared")))?;
        if after.status != "active" {
            return Err(RuntimeError::Invalid(format!(
                "Group {gid} is {}",
                after.status
            )));
        }
        let group = CordnGroup::restore_snapshot(&after.state_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        if !group.is_admin(&own) {
            return Err(RuntimeError::Invalid(
                "Only group admins can add members".into(),
            ));
        }
        let current_members: HashSet<String> = group
            .members()
            .into_iter()
            .map(|(_, pk)| pk.to_ascii_lowercase())
            .collect();
        let mut outcome = InviteMembersOutcome {
            added: requested
                .iter()
                .filter(|pk| current_members.contains(*pk) && !before_members.contains(*pk))
                .cloned()
                .collect(),
            ..InviteMembersOutcome::default()
        };
        if let Ok(added) = direct {
            for pk in added {
                if current_members.contains(&pk)
                    && !before_members.contains(&pk)
                    && !outcome.added.contains(&pk)
                {
                    outcome.added.push(pk);
                }
            }
        }
        // People who were already in the group were re-added as a repair and
        // are not greeted; only the genuinely new are.
        if !outcome.added.is_empty() {
            let name = after
                .metadata
                .as_ref()
                .map(|meta| meta.name.as_str())
                .unwrap_or("");
            if let Some(text) =
                inbox::greeting_of(&self.store_folders().unwrap_or_default(), gid, name)
            {
                // Fire-and-forget: a greeting that cannot be sent must not
                // fail the invitation.
                let _ = self.send_text(gid, &text, None).await;
            }
        }

        let missing: Vec<String> = requested
            .into_iter()
            .filter(|pk| !current_members.contains(pk))
            .collect();
        if missing.is_empty() {
            return Ok(outcome);
        }
        let link = match self.share_group_link(gid, true) {
            Ok(link) => link,
            Err(error) => {
                outcome
                    .failed
                    .extend(missing.into_iter().map(|pk| format!("{pk}: {error}")));
                return Ok(outcome);
            }
        };
        let name = after
            .metadata
            .as_ref()
            .map(|meta| meta.name.trim())
            .filter(|name| !name.is_empty())
            .unwrap_or("this group");
        let auto_admit = self
            .store_folders()
            .map(|folders| folders.auto_admit_of(gid))
            .unwrap_or(false);
        let message = if auto_admit {
            format!(
                "You’re invited to join “{name}”. Open this link in Hushroom to join; Hushroom will publish your key package to the group’s coordinator when you accept.\n\n{link}"
            )
        } else {
            format!(
                "You’re invited to join “{name}”. Open this link in Hushroom to request to join. Hushroom will publish your key package to the group’s coordinator when you accept; the group may require an admin to approve your request.\n\n{link}"
            )
        };
        for pk in missing {
            match self.create_dm(&pk, None).await {
                Ok(dm) => match self.send_text(&dm.gid, &message, None).await {
                    Ok(_) => outcome.link_sent.push(pk),
                    Err(error) => outcome.failed.push(format!("{pk}: {error}")),
                },
                Err(error) => outcome.failed.push(format!("{pk}: {error}")),
            }
        }
        Ok(outcome)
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
            return Err(RuntimeError::Invalid(format!(
                "Group {gid} is {}",
                record.status
            )));
        }

        let mut group = CordnGroup::restore_snapshot(&record.state_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        // The other members refuse an addition from anyone but an admin,
        // and this client would go on alone with it, read by none of them.
        // Asked before a key package is taken, which would spend it.
        if !group.is_admin(self.signer.pubkey_hex()) {
            return Err(RuntimeError::Invalid(
                "Only group admins can add members".into(),
            ));
        }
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

        // The welcome goes out only once the commit is seen to have landed:
        // a welcome to a commit that lost would lead into a group nobody
        // else is in.
        let own_pk = self.signer.pubkey_hex();
        let posted = self
            .post_commit_locked(
                &api,
                &record,
                &group,
                commits::StagedCommit {
                    sealed: sealed_commit,
                    echo_event_id: format!("commit-{}", now_unix_millis()),
                    label: format!(
                        "Added {}",
                        taken
                            .iter()
                            .map(|(pk, _, _)| format!(
                                "nostr:{}",
                                crate::nostr::bech32::encode_npub(pk).unwrap_or_else(|| pk.clone())
                            ))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                    followup: commits::CommitFollowup {
                        welcome_64: commit_res
                            .welcome_bytes
                            .as_deref()
                            .map(|bytes| B64.encode(bytes)),
                        welcomes: taken
                            .iter()
                            .map(|(pk, kp_ref, _)| (pk.clone(), kp_ref.clone()))
                            .collect(),
                        join_request: None,
                        repair: false,
                    },
                },
            )
            .await?;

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
            let store = self.store.locked();
            store.insert_messages(std::slice::from_ref(&sys_msg))?;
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
        self.edit_group(
            gid,
            &GroupEdit {
                name: name.map(str::to_owned),
                description: description.map(str::to_owned),
                ..GroupEdit::default()
            },
        )
        .await
    }

    /// Changes a group's name, description, icon or picture with one commit.
    /// What `edit` leaves out stays as it is.
    pub async fn edit_group(
        &self,
        gid: &str,
        edit: &GroupEdit,
    ) -> Result<GroupMetadata, RuntimeError> {
        // Checked before anything is asked of the coordinator.
        let icon = edit
            .icon
            .as_deref()
            .map(checked_icon)
            .transpose()
            .map_err(|e| RuntimeError::Invalid(e.into()))?;
        let image_url = edit
            .image_url
            .as_deref()
            .map(checked_picture)
            .transpose()
            .map_err(|e| RuntimeError::Invalid(e.into()))?;
        let (name, description) = (edit.name.as_deref(), edit.description.as_deref());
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
        let before = meta.clone();
        if let Some(n) = name {
            meta.name = n.trim().to_string();
        }
        if let Some(d) = description {
            let trimmed = d.trim();
            meta.description = (!trimmed.is_empty()).then(|| trimmed.to_string());
        }
        if let Some(icon) = icon {
            meta.icon = icon;
        }
        if let Some(image_url) = image_url {
            meta.image_url = image_url;
        }
        // Saving a form nobody changed is no change to the group, and a
        // commit for it would move every member an epoch on for nothing.
        if meta == before {
            return Ok(meta);
        }
        let pre_key = group
            .exporter_group_payload()
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let commit_res = group
            .commit_metadata(&meta)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let sealed_commit = SealedPayload::seal(&pre_key, &commit_res.framed_commit_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let api = self.session(&record.coordinator_pubkey).await?;
        self.post_commit_locked(
            &api,
            &record,
            &group,
            commits::StagedCommit {
                sealed: sealed_commit,
                echo_event_id: format!("meta-{}", now_unix_millis()),
                label: "Updated group details".into(),
                followup: commits::CommitFollowup::default(),
            },
        )
        .await?;
        let _ = self.events_tx.send(RuntimeEvent::GroupUpdated {
            gid: gid.to_string(),
        });
        Ok(meta)
    }

    /// Makes a member an admin of the group, or takes that away: a change
    /// of the admins named in the group's settings, which only an admin can
    /// make and which every member follows (Cordn spec/01 section 4).
    ///
    /// A group that names no admins lets every member act as one. Naming
    /// the first one ends that for everyone else, so whoever does it is
    /// named too. The last admin is not taken off the list, which would
    /// open the group to every member again without anyone having said so.
    pub async fn set_member_admin(
        &self,
        gid: &str,
        member_pubkey_or_npub: &str,
        admin: bool,
    ) -> Result<GroupMetadata, RuntimeError> {
        let (target_pk, _) = links::parse_user_target(member_pubkey_or_npub).ok_or_else(|| {
            RuntimeError::Invalid("Enter a valid npub, nprofile, or 64-hex pubkey".into())
        })?;
        let target_pk = target_pk.to_ascii_lowercase();
        let own_pk = self.signer.pubkey_hex().to_ascii_lowercase();

        let lock = self.group_lock(gid).await;
        let _guard = lock.lock().await;
        // A commit staged on a view behind the stream is refused by every
        // member who is not behind (Cordn multi-device section 10.6), so
        // read what is there first.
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
                "Only group admins can change who is an admin".into(),
            ));
        }
        let mut meta = group
            .editable_metadata()
            .map_err(|e| RuntimeError::Invalid(e.to_string()))?;
        let members: Vec<String> = group
            .members()
            .into_iter()
            .map(|(_, pk)| pk.to_ascii_lowercase())
            .collect();
        let admins = admins_after_change(&meta.admin_pubkeys, &members, &own_pk, &target_pk, admin)
            .map_err(|why| RuntimeError::Invalid(why.into()))?;
        meta.admin_pubkeys = admins;

        let pre_key = group
            .exporter_group_payload()
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let commit_res = group
            .commit_metadata(&meta)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let sealed_commit = SealedPayload::seal(&pre_key, &commit_res.framed_commit_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let label = if admin {
            format!("Made {} an admin", short_label(&target_pk))
        } else {
            format!("{} is no longer an admin", short_label(&target_pk))
        };
        let api = self.session(&record.coordinator_pubkey).await?;
        let posted = self
            .post_commit_locked(
                &api,
                &record,
                &group,
                commits::StagedCommit {
                    sealed: sealed_commit,
                    echo_event_id: format!("admin-{}", now_unix_millis()),
                    label: label.clone(),
                    followup: commits::CommitFollowup::default(),
                },
            )
            .await?;

        let sys_msg = MessageRecord {
            gid: gid.to_string(),
            cursor: posted.cursor,
            event_id: format!("sys-admin-{}-{}", posted.cursor, now_unix_millis()),
            sender: own_pk,
            kind: KIND_SYSTEM,
            created_at: now_unix_secs(),
            at_ms: posted.at,
            direction: "outbound".into(),
            content: label,
            tags: Vec::new(),
            media_key: None,
        };
        {
            let store = self.store.locked();
            store.insert_messages(std::slice::from_ref(&sys_msg))?;
        }
        let _ = self.events_tx.send(RuntimeEvent::MessagesAdded {
            gid: gid.to_string(),
            messages: vec![sys_msg],
        });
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
        let leaves: Vec<u32> = group
            .members()
            .into_iter()
            .filter(|(_, pk)| pk.eq_ignore_ascii_case(&target_pk))
            .map(|(leaf, _)| leaf)
            .collect();
        if leaves.is_empty() {
            return Err(RuntimeError::Invalid(
                "That user is not a member of this group".into(),
            ));
        }

        let pre_key = group
            .exporter_group_payload()
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let commit_res = group
            .commit_remove_members(&leaves)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;
        let sealed_commit = SealedPayload::seal(&pre_key, &commit_res.framed_commit_bytes)
            .map_err(|e| RuntimeError::Mls(e.to_string()))?;

        let api = self.session(&record.coordinator_pubkey).await?;
        let posted = self
            .post_commit_locked(
                &api,
                &record,
                &group,
                commits::StagedCommit {
                    sealed: sealed_commit,
                    echo_event_id: format!("rm-{}", now_unix_millis()),
                    label: "Removed member".into(),
                    followup: commits::CommitFollowup::default(),
                },
            )
            .await?;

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
            let store = self.store.locked();
            store.insert_messages(std::slice::from_ref(&sys_msg))?;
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
            let store = self.store.locked();
            let Some(group) = store.load_group(gid)? else {
                return Err(RuntimeError::Invalid(format!("Group {gid} not found")));
            };
            store.set_group_status(gid, "left")?;
            store.clear_sent_join_request(&group.coordinator_pubkey, gid)?;
        }
        let _ = self.events_tx.send(RuntimeEvent::GroupUpdated {
            gid: gid.to_string(),
        });
        self.wake_md_publisher();
        Ok(())
    }

    pub async fn request_join_link(&self, input: &str) -> Result<GroupRef, RuntimeError> {
        let parsed = links::parse(input);
        let (group_ref, name) = match parsed.link {
            Some(CordnLink::Group {
                reference,
                metadata,
                ..
            }) => (reference, metadata.and_then(|m| m.name)),
            _ => {
                return Err(RuntimeError::Invalid(parsed.error.unwrap_or_else(|| {
                    "Enter a valid cordn1... invite code or Cordn web link".into()
                })));
            }
        };
        if self
            .store_group_info(&group_ref.gid)?
            .is_some_and(|g| g.status == "active")
        {
            // The desktop matches this message verbatim to open the room
            // instead of complaining (join_link_resulted in src/ui/store.rs).
            return Err(RuntimeError::Invalid("You are already in this room".into()));
        }
        let coord_pk = match group_ref.coordinator_pubkey.clone() {
            Some(pk) => pk,
            None => self.default_coordinator_pubkey()?,
        };
        // A coordinator the account already has keeps its label, pinned
        // relays and default flag: joining its room only needs the session.
        if !group_ref.relays.is_empty()
            && !self
                .store_coordinators()?
                .iter()
                .any(|c| c.pubkey.eq_ignore_ascii_case(&coord_pk))
        {
            self.add_coordinator(&coord_pk, None, group_ref.relays.clone(), false)?;
        }
        let kp = self.publish_key_package(&coord_pk, false).await?;
        let api = self.session(&coord_pk).await?;
        api.join_request_store(&group_ref.gid, &kp.kp_ref)
            .await
            .map_err(|e| RuntimeError::Coordinator(e.to_string()))?;
        // Only a request the coordinator took is remembered: the welcome
        // its approval sends is then answered without asking again.
        {
            let store = self.store.locked();
            store.save_sent_join_request(&crate::store::SentJoinRequest {
                coordinator: coord_pk,
                gid: group_ref.gid.clone(),
                name,
            })?;
        }
        let _ = self.events_tx.send(RuntimeEvent::SentJoinRequestsUpdated);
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
