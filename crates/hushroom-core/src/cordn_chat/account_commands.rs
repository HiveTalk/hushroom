//! Carrying out the commands only this network has: groups and invitations,
//! coordinators and relays, the profile, linked devices, keys and backups.

use super::*;

impl Cordn {
    pub(super) async fn handle_cordn_command(
        &mut self,
        sc: CordnCommand,
        events: &UnboundedSender<Event>,
    ) {
        let rt = self.runtime.clone();
        let done_tx = self.done_tx.clone();
        match sc {
            CordnCommand::CreateGroup {
                name,
                description,
                coordinator,
                voice,
            } => {
                self.on_create_group(name, description, coordinator, voice, events)
                    .await
            }
            CordnCommand::StartDm {
                target,
                coordinator,
            } => self.on_start_dm(target, coordinator, events).await,
            CordnCommand::KeyPackageDirectory { request } => {
                self.on_key_package_directory(request, events)
            }
            CordnCommand::InviteMembers { room, targets } => {
                self.on_invite_members(room, targets, events).await
            }
            CordnCommand::ShareInviteLink { room, web_link } => {
                self.on_share_invite_link(room, web_link)
            }
            CordnCommand::JoinByLink { link } => self.on_join_by_link(link).await,
            CordnCommand::AcceptWelcome { kp_ref } => self.on_accept_welcome(kp_ref, events).await,
            CordnCommand::DeclineWelcome { kp_ref } => self.on_decline_welcome(kp_ref, events),
            CordnCommand::ApproveJoinRequest { gid, requester_pk } => {
                self.on_approve_join_request(gid, requester_pk).await
            }
            CordnCommand::DeclineJoinRequest { gid, requester_pk } => {
                self.on_decline_join_request(gid, requester_pk, events)
            }
            CordnCommand::SetAutoApprove { room, enabled } => {
                self.on_set_auto_approve(room, enabled, events)
            }
            CordnCommand::PollInbox => self.on_poll_inbox().await,
            CordnCommand::DismissAnsweredJoinRequests => {
                self.on_dismiss_answered_join_requests(events)
            }
            CordnCommand::Pins { room } => self.on_pins(room),
            CordnCommand::Search { query, limit } => self.on_search(query, limit),
            CordnCommand::AddCoordinator {
                pubkey,
                label,
                relays,
                is_default,
            } => {
                self.on_add_coordinator(pubkey, label, relays, is_default)
                    .await
            }
            CordnCommand::RemoveCoordinator { pubkey } => {
                self.on_remove_coordinator(pubkey, events).await
            }
            CordnCommand::SetDefaultCoordinator { pubkey } => {
                self.on_set_default_coordinator(pubkey).await
            }
            CordnCommand::UpdateCoordinatorRelays {
                pubkey,
                relays,
                pinned,
            } => {
                self.on_update_coordinator_relays(pubkey, relays, pinned)
                    .await
            }
            CordnCommand::RediscoverCoordinatorRelays { pubkey } => {
                self.on_rediscover_coordinator_relays(pubkey).await
            }
            CordnCommand::ReconnectRelay { url } => {
                let rt = self.runtime.clone();
                self.tasks
                    .spawn(async move { rt.reconnect_relay(&url).await });
            }
            CordnCommand::ReconcileCoordinator { pubkey } => {
                self.on_reconcile_coordinator(pubkey).await
            }
            CordnCommand::PostEvent { room, draft } => self.on_post_event(room, draft),
            CordnCommand::ReviseEvent {
                room,
                coordinate,
                draft,
            } => self.on_revise_event(room, coordinate, draft),
            CordnCommand::AnswerEvent {
                room,
                coordinate,
                answer,
            } => self.on_answer_event(room, coordinate, answer),
            CordnCommand::CancelEvent { room, coordinate } => {
                self.on_cancel_event(room, coordinate)
            }
            CordnCommand::RefreshKeyPackages => self.key_package_task(None, |_| async { Ok(()) }),
            CordnCommand::MakeKeyPackage { coordinator } => {
                let pk = coordinator.clone();
                self.key_package_task(Some(coordinator), move |rt| async move {
                    rt.publish_key_package(&pk, false)
                        .await
                        .map(|_| ())
                        .map_err(|e| format!("Couldn't make a key package: {e}"))
                });
            }
            CordnCommand::RemoveKeyPackage {
                coordinator,
                kp_ref,
            } => {
                let pk = coordinator.clone();
                self.key_package_task(Some(coordinator), move |rt| async move {
                    rt.remove_key_package(&pk, &kp_ref)
                        .await
                        .map_err(|e| format!("Couldn't remove the key package: {e}"))
                });
            }
            CordnCommand::ReplaceLastResortKeyPackage { coordinator } => {
                let pk = coordinator.clone();
                self.key_package_task(Some(coordinator), move |rt| async move {
                    rt.replace_last_resort(&pk)
                        .await
                        .map(|_| ())
                        .map_err(|e| format!("Couldn't replace the last-resort key package: {e}"))
                });
            }
            CordnCommand::UseThisDeviceForInvitations { coordinator } => {
                let pk = coordinator.clone();
                self.key_package_task(Some(coordinator), move |rt| async move {
                    rt.take_over_last_resort(&pk)
                        .await
                        .map(|_| ())
                        .map_err(|e| {
                            format!("Couldn't publish a key package from this device: {e}")
                        })
                });
            }
            CordnCommand::LeaveKeyPackageElsewhere {
                coordinator,
                kp_ref,
            } => {
                let pk = coordinator.clone();
                self.key_package_task(Some(coordinator), move |rt| async move {
                    rt.leave_key_package_elsewhere(&pk, &kp_ref)
                        .map_err(|e| format!("Couldn't save that choice: {e}"))
                });
            }
            CordnCommand::ClearUsedKeyPackages { coordinator } => {
                let pk = coordinator.clone();
                self.key_package_task(Some(coordinator), move |rt| async move {
                    rt.clear_used_key_packages(&pk)
                        .map(|_| ())
                        .map_err(|e| format!("Couldn't clear the used key packages: {e}"))
                });
            }
            CordnCommand::SaveRelaySettings {
                discovery_relays,
                search_relays,
                blossom_servers,
            } => self.on_save_relay_settings(
                discovery_relays,
                search_relays,
                blossom_servers,
                events,
            ),
            CordnCommand::SaveCallServers { servers, active } => {
                self.on_save_call_servers(servers, active, events)
            }
            CordnCommand::ResetRelaySettings => self.on_reset_relay_settings(events),
            CordnCommand::SyncNip65Relays => {
                let rt = self.runtime.clone();
                let ev = events.clone();
                let done_tx = self.done_tx.clone();
                self.tasks.spawn(async move {
                    match rt.fetch_nip65_relays().await {
                        Ok(relays) => {
                            let mut current = rt.store_discovery_relays().unwrap_or_default();
                            let mut added = 0;
                            for r in &relays {
                                let norm = r.trim().trim_end_matches('/');
                                if !norm.is_empty()
                                    && !current.iter().any(|c| c.trim().trim_end_matches('/') == norm)
                                {
                                    current.push(r.clone());
                                    added += 1;
                                }
                            }
                            let search = rt.store_search_relays().unwrap_or_default();
                            let blossom = rt.store_blossom_servers().unwrap_or_default();
                            if let Err(e) = rt.set_relay_settings(&current, &search, &blossom) {
                                tracing::warn!("could not persist synced relays: {e}");
                            }
                            let _ = done_tx.send(Done::RefreshSnapshot);
                            let _ = ev.send(Event::GroupDone(format!(
                                "Synced {} discovery relays from Nostr ({} new)",
                                relays.len(),
                                added
                            )));
                        }
                        Err(e) => {
                            let _ = ev.send(Event::Error(format!(
                                "Couldn't sync NIP-65 relays: {e}"
                            )));
                        }
                    }
                });
            }
            CordnCommand::PublishNip65Relays => {
                let rt = self.runtime.clone();
                let ev = events.clone();
                self.tasks.spawn(async move {
                    match rt.publish_nip65_relays().await {
                        Ok(()) => {
                            let _ = ev.send(Event::GroupDone(
                                "Published discovery relays to Nostr (NIP-65)".to_string(),
                            ));
                        }
                        Err(e) => {
                            let _ = ev.send(Event::Error(format!(
                                "Couldn't publish NIP-65 relays: {e}"
                            )));
                        }
                    }
                });
            }
            CordnCommand::ClearMediaCache => self.on_clear_media_cache(events),
            CordnCommand::UpdateGroupMetadata {
                room,
                name,
                description,
                icon,
                picture,
            } => {
                let edit = hushroom_cordn::runtime::GroupEdit {
                    name,
                    description,
                    icon,
                    image_url: picture,
                };
                self.on_update_group_metadata(room, edit, events).await
            }
            CordnCommand::RemoveMember { room, member } => {
                self.on_remove_member(room, member, events).await
            }
            CordnCommand::SetMemberAdmin {
                room,
                member,
                admin,
            } => self.on_set_member_admin(room, member, admin, events),
            CordnCommand::SyncGroup { room } => self.on_sync_group(room, events),
            CordnCommand::ClearSyncNotices { room } => self.on_clear_sync_notices(room, events),
            CordnCommand::LeaveGroup { room } => self.on_leave_group(room, events).await,
            CordnCommand::MuteChannel { room, muted } => self.on_mute_channel(room, muted, events),
            CordnCommand::MuteChannelUntil {
                room,
                until_seconds,
            } => self.on_mute_channel_until(room, until_seconds, events),
            CordnCommand::SaveFolders { folders } => {
                self.persist_folders(folders, events);
            }
            CordnCommand::EnableMultiDevice => self.on_enable_multi_device().await,
            CordnCommand::PairMultiDevice { connection_string } => {
                self.on_pair_multi_device(connection_string).await
            }
            CordnCommand::DisableMultiDevice => self.on_disable_multi_device(events),
            CordnCommand::RevealPairingUri { reveal } => self.on_reveal_pairing_uri(reveal, events),
            CordnCommand::SyncFoldersNow => {
                let events = events.clone();
                self.tasks.spawn(async move {
                    // Both run even if the first fails; the first failure is
                    // the one reported.
                    let folders = rt.sync_folders().await;
                    let read = rt.sync_read_marks().await;
                    let result = folders
                        .and(read)
                        .map(drop)
                        .map_err(|error| error.to_string());
                    let _ = events.send(Event::DevicesSynced { result });
                    let _ = done_tx.send(Done::RefreshSnapshot);
                });
            }
            CordnCommand::SetPetname { pubkey, petname } => {
                let _ = self.runtime.set_petname(&pubkey, petname.as_deref());
                self.publish_snapshot(events);
            }
            CordnCommand::SaveProfile {
                display_name,
                name,
                about,
                picture,
                nip05,
            } => {
                self.on_save_profile(display_name, name, about, picture, nip05, events)
                    .await
            }
            CordnCommand::RevealSecretKey { reveal } => {
                let key = if reveal { self.runtime.nsec() } else { None };
                let _ = events.send(Event::SecretKey(key));
            }
            CordnCommand::ExportBackup {
                passphrase,
                include_messages,
                path,
            } => self.on_export_backup(passphrase, include_messages, path),
            CordnCommand::ExportChannelHistory {
                room,
                path,
                as_markdown,
            } => self.on_export_channel_history(room, path, as_markdown, events),
            CordnCommand::ImportBackup {
                backup_json,
                passphrase,
            } => self.on_import_backup(backup_json, passphrase, events),
            CordnCommand::FetchPictures { urls } => {
                self.fetch_pictures(urls);
            }
            CordnCommand::LookUpPerson { pubkey } => self.on_look_up_person(pubkey, events),
            CordnCommand::AddCustomEmoji { shortcode, url } => {
                self.on_add_custom_emoji(shortcode, url, events)
            }
            CordnCommand::AddUserGif {
                shortcode,
                title,
                url,
            } => self.on_add_user_gif(shortcode, title, url, events),
            CordnCommand::SendInlineGif {
                room,
                shortcode,
                url,
                shrink_inline,
            } => {
                self.on_send_inline_gif(room, shortcode, url, shrink_inline, events)
                    .await
            }
            CordnCommand::SendChessNip64 {
                room,
                pgn,
                alt,
                game_id,
                wire_json,
            } => {
                self.on_send_chess_nip64(room, pgn, alt, game_id, wire_json, events)
                    .await
            }
        }
    }
}

/// One method for each command above, carried out as it was in the match.
impl Cordn {
    /// Does `work` on the account's key packages off the actor, then asks
    /// what the coordinator lists now (every coordinator when none is
    /// named), whether the work succeeded or not.
    fn key_package_task<F, Fut>(&mut self, coordinator: Option<String>, work: F)
    where
        F: FnOnce(Arc<AccountRuntime>) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = Result<(), String>> + Send,
    {
        let rt = self.runtime.clone();
        let done_tx = self.done_tx.clone();
        let readings = self.key_package_readings.clone();
        self.tasks.spawn(async move {
            if let Err(e) = work(rt.clone()).await {
                let _ = done_tx.send(Done::OperationNotice(Some(e)));
            }
            let reading = readings.begin();
            let answers = match &coordinator {
                Some(pk) => rt.key_packages(pk).await.ok().into_iter().collect(),
                None => rt.key_packages_everywhere().await,
            };
            let _ = done_tx.send(Done::KeyPackages(reading, answers));
        });
    }

    async fn on_add_coordinator(
        &mut self,
        pubkey: String,
        label: String,
        relays: Vec<String>,
        is_default: bool,
    ) {
        let rt = self.runtime.clone();
        let done_tx = self.done_tx.clone();
        let readings = self.key_package_readings.clone();
        let lbl = label.trim().to_owned();
        self.tasks.spawn(async move {
            let lbl_opt = (!lbl.is_empty()).then_some(lbl.as_str());
            let pinned = !relays.is_empty();
            match rt
                .add_coordinator_with_discovery(&pubkey, lbl_opt, relays, pinned, is_default)
                .await
            {
                Ok(rec) => {
                    let _ = rt.reconcile_key_packages(&rec.pubkey).await;
                    let reading = readings.begin();
                    if let Ok(answer) = rt.key_packages(&rec.pubkey).await {
                        let _ = done_tx.send(Done::KeyPackages(reading, vec![answer]));
                    }
                    // Its stream is watched from `ensure_coordinator_watches`,
                    // which the runtime's word that the coordinators changed
                    // sets off. A second watch started here would read the
                    // same stream twice and could not be stopped.
                    let _ = done_tx.send(Done::RefreshSnapshot);
                }
                Err(e) => {
                    let _ = done_tx.send(Done::OperationNotice(Some(format!(
                        "Couldn't add coordinator: {e}"
                    ))));
                }
            }
        });
    }

    async fn on_remove_coordinator(&mut self, pubkey: String, events: &UnboundedSender<Event>) {
        if let Err(e) = self.runtime.remove_coordinator(&pubkey).await {
            let _ = events.send(Event::Error(format!("Couldn't remove coordinator: {e}")));
        } else {
            self.publish_lists(events);
            self.publish_snapshot(events);
        }
    }

    async fn on_set_default_coordinator(&mut self, pubkey: String) {
        let rt = self.runtime.clone();
        let done_tx = self.done_tx.clone();
        self.tasks.spawn(async move {
            if let Err(e) = rt.set_default_coordinator(&pubkey).await {
                let _ = done_tx.send(Done::OperationNotice(Some(format!(
                    "Couldn't set default coordinator: {e}"
                ))));
            } else {
                let _ = done_tx.send(Done::RefreshSnapshot);
            }
        });
    }

    async fn on_update_coordinator_relays(
        &mut self,
        pubkey: String,
        relays: Vec<String>,
        pinned: bool,
    ) {
        let rt = self.runtime.clone();
        let done_tx = self.done_tx.clone();
        self.tasks.spawn(async move {
            if let Err(e) = rt.update_coordinator_relays(&pubkey, relays, pinned).await {
                let _ = done_tx.send(Done::OperationNotice(Some(format!(
                    "Couldn't update coordinator relays: {e}"
                ))));
            } else {
                let _ = done_tx.send(Done::RefreshSnapshot);
            }
        });
    }

    async fn on_rediscover_coordinator_relays(&mut self, pubkey: String) {
        let rt = self.runtime.clone();
        let done_tx = self.done_tx.clone();
        self.tasks.spawn(async move {
            if let Err(e) = rt.rediscover_coordinator_relays(&pubkey).await {
                let _ = done_tx.send(Done::OperationNotice(Some(format!(
                    "Couldn't discover coordinator relays: {e}"
                ))));
            } else {
                let _ = done_tx.send(Done::RefreshSnapshot);
            }
        });
    }

    async fn on_reconcile_coordinator(&mut self, pubkey: String) {
        let rt = self.runtime.clone();
        let done_tx = self.done_tx.clone();
        let readings = self.key_package_readings.clone();
        self.tasks.spawn(async move {
            if let Err(e) = rt.reconcile_key_packages(&pubkey).await {
                let _ = done_tx.send(Done::OperationNotice(Some(format!(
                    "Couldn't reconcile KeyPackages: {e}"
                ))));
            } else {
                let _ = done_tx.send(Done::RefreshSnapshot);
            }
            let reading = readings.begin();
            if let Ok(answer) = rt.key_packages(&pubkey).await {
                let _ = done_tx.send(Done::KeyPackages(reading, vec![answer]));
            }
        });
    }

    async fn on_create_group(
        &mut self,
        name: String,
        description: String,
        coordinator: Option<String>,
        voice: bool,
        events: &UnboundedSender<Event>,
    ) {
        let rt = self.runtime.clone();
        let ev = events.clone();
        let icon = voice.then(|| "voice".to_owned());
        self.tasks.spawn(async move {
            match rt
                .create_group_with_icon(
                    coordinator.as_deref(),
                    &name,
                    &description,
                    vec![],
                    None,
                    icon,
                )
                .await
            {
                Ok(g) => {
                    let _ = ev.send(Event::ChannelSaved(Ok(Some(room_id(&g.gid)))));
                }
                Err(e) => {
                    let _ = ev.send(Event::ChannelSaved(Err(format!(
                        "Couldn't create group: {e}"
                    ))));
                }
            }
        });
    }

    async fn on_start_dm(
        &mut self,
        target: String,
        coordinator: Option<String>,
        events: &UnboundedSender<Event>,
    ) {
        let rt = self.runtime.clone();
        let ev = events.clone();
        self.tasks.spawn(async move {
            let res = rt
                .create_dm(&target, coordinator.as_deref())
                .await
                .map(|g| room_id(&g.gid))
                .map_err(|e| format!("Couldn't start DM: {e}"));
            let _ = ev.send(Event::DmStarted(res));
        });
    }

    async fn on_invite_members(
        &mut self,
        room: String,
        targets: Vec<String>,
        events: &UnboundedSender<Event>,
    ) {
        let rt = self.runtime.clone();
        let Some(gid) = parse_room(&room).map(str::to_owned) else {
            return;
        };
        let ev = events.clone();
        self.tasks.spawn(async move {
            match rt.invite_members(&gid, &targets).await {
                Ok(_) => {
                    let _ = ev.send(Event::GroupChanged(Ok(room)));
                }
                Err(e) => {
                    let _ = ev.send(Event::GroupChanged(Err(format!(
                        "Couldn't invite member(s): {e}"
                    ))));
                }
            }
        });
    }

    fn on_share_invite_link(&mut self, room: String, web_link: bool) {
        let done_tx = self.done_tx.clone();
        let Some(gid) = parse_room(&room).map(str::to_owned) else {
            return;
        };
        let link = self
            .runtime
            .share_group_link(&gid, web_link)
            .map_err(|e| format!("Couldn't create invite link: {e}"));
        let _ = done_tx.send(Done::InviteLink { room, link });
    }

    async fn on_join_by_link(&mut self, link: String) {
        let rt = self.runtime.clone();
        let done_tx = self.done_tx.clone();
        self.tasks.spawn(async move {
            match rt.request_join_link(&link).await {
                Ok(_) => {
                    let _ = rt.poll_inbox().await;
                }
                Err(e) => {
                    let _ = done_tx.send(Done::OperationNotice(Some(format!(
                        "Couldn't join group: {e}"
                    ))));
                }
            }
        });
    }

    async fn on_accept_welcome(&mut self, kp_ref: String, events: &UnboundedSender<Event>) {
        let rt = self.runtime.clone();
        let done_tx = self.done_tx.clone();
        let Ok(welcomes) = self.runtime.store_pending_welcomes() else {
            return;
        };
        let Some(w) = welcomes.into_iter().find(|w| w.kp_ref == kp_ref) else {
            return;
        };
        let ev = events.clone();
        self.tasks.spawn(async move {
            match rt.accept_welcome(&w).await {
                Ok(g) => {
                    let _ = ev.send(Event::DmStarted(Ok(room_id(&g.gid))));
                }
                Err(e) => {
                    let _ = done_tx.send(Done::OperationNotice(Some(format!(
                        "Couldn't accept invite: {e}"
                    ))));
                }
            }
        });
    }

    fn on_decline_welcome(&mut self, kp_ref: String, events: &UnboundedSender<Event>) {
        let Ok(welcomes) = self.runtime.store_pending_welcomes() else {
            return;
        };
        let Some(w) = welcomes.into_iter().find(|w| w.kp_ref == kp_ref) else {
            return;
        };
        if let Err(e) = self.runtime.decline_welcome(&w) {
            let _ = events.send(Event::Error(format!("Couldn't decline invite: {e}")));
        } else {
            self.publish_snapshot(events);
        }
    }

    async fn on_approve_join_request(&mut self, gid: String, requester_pk: String) {
        let rt = self.runtime.clone();
        let done_tx = self.done_tx.clone();
        let Ok(reqs) = self.runtime.store_pending_join_requests() else {
            return;
        };
        let Some(req) = reqs
            .into_iter()
            .find(|r| r.gid == gid && r.requester_pk == requester_pk)
        else {
            return;
        };
        self.tasks.spawn(async move {
            if let Err(e) = rt.approve_join_request(&req).await {
                let _ = done_tx.send(Done::OperationNotice(Some(format!(
                    "Couldn't approve join request: {e}"
                ))));
            }
        });
    }

    fn on_decline_join_request(
        &mut self,
        gid: String,
        requester_pk: String,
        events: &UnboundedSender<Event>,
    ) {
        let Ok(reqs) = self.runtime.store_pending_join_requests() else {
            return;
        };
        let Some(req) = reqs
            .into_iter()
            .find(|r| r.gid == gid && r.requester_pk == requester_pk)
        else {
            return;
        };
        if let Err(e) = self.runtime.decline_join_request(&req) {
            let _ = events.send(Event::Error(format!("Couldn't decline join request: {e}")));
        } else {
            self.publish_snapshot(events);
        }
    }

    async fn on_poll_inbox(&mut self) {
        let rt = self.runtime.clone();
        let done_tx = self.done_tx.clone();
        self.tasks.spawn(async move {
            if let Err(e) = rt.poll_inbox().await {
                let _ = done_tx.send(Done::OperationNotice(Some(format!(
                    "Inbox refresh failed: {e}"
                ))));
            }
            let _ = rt.catch_up_all_groups().await;
        });
    }

    fn on_set_auto_approve(
        &mut self,
        room: String,
        enabled: bool,
        events: &UnboundedSender<Event>,
    ) {
        let Some(gid) = parse_room(&room).map(str::to_owned) else {
            return;
        };
        match self.runtime.store_folders() {
            Ok(folders) => {
                let updated = folders.set_auto_admit_chat(&gid, enabled);
                self.persist_folders(updated, events);
            }
            Err(e) => {
                let _ = events.send(Event::Error(format!(
                    "Couldn't update auto-approve setting: {e}"
                )));
            }
        }
    }

    fn on_dismiss_answered_join_requests(&mut self, events: &UnboundedSender<Event>) {
        if let Err(e) = self.runtime.dismiss_answered_join_requests() {
            let _ = events.send(Event::Error(format!(
                "Couldn't dismiss answered join requests: {e}"
            )));
        } else {
            self.publish_snapshot(events);
        }
    }

    /// Answers which groups someone is in with this account, from each
    /// group's member list as this device holds it, and asks relays for
    /// their profile again, which may since have gained a banner or an
    /// about.
    fn on_look_up_person(&mut self, pubkey: String, events: &UnboundedSender<Event>) {
        let groups = self.runtime.store_snapshot_groups().unwrap_or_default();
        let rooms = rooms_with_member(
            &pubkey,
            groups
                .iter()
                .map(|g| (room_id(&g.gid), group_member_pubkeys(g))),
        );
        let _ = events.send(Event::CommonGroups {
            person: pubkey.clone(),
            rooms,
        });
        if pubkey.len() == 64 && pubkey.bytes().all(|b| b.is_ascii_hexdigit()) {
            let rt = self.runtime.clone();
            self.tasks.spawn(async move {
                let _ = rt.fetch_profiles(&[pubkey.to_ascii_lowercase()]).await;
            });
        }
    }

    fn on_pins(&mut self, room: String) {
        let done_tx = self.done_tx.clone();
        let pins = self.pinned_messages(&room);
        let _ = done_tx.send(Done::PinsLoaded {
            room,
            result: Ok(pins),
        });
    }

    fn on_save_relay_settings(
        &mut self,
        discovery_relays: Vec<String>,
        search_relays: Vec<String>,
        blossom_servers: Vec<String>,
        events: &UnboundedSender<Event>,
    ) {
        if let Err(e) =
            self.runtime
                .set_relay_settings(&discovery_relays, &search_relays, &blossom_servers)
        {
            let _ = events.send(Event::Error(format!(
                "Couldn't save relay & media settings: {e}"
            )));
        } else {
            self.publish_snapshot(events);
        }
    }

    fn on_save_call_servers(
        &mut self,
        servers: Vec<String>,
        active: String,
        events: &UnboundedSender<Event>,
    ) {
        let res = self.runtime.set_call_settings(&servers, &active);
        if let Err(e) = res {
            let _ = events.send(Event::Error(format!("Couldn't save call servers: {e}")));
        }
        self.publish_snapshot(events);
    }

    fn on_clear_media_cache(&mut self, events: &UnboundedSender<Event>) {
        let rt = self.runtime.clone();
        let ev = events.clone();
        self.tasks.spawn(async move {
            let freed = tokio::task::spawn_blocking(move || rt.clear_media_cache())
                .await
                .unwrap_or(0);
            let _ = ev.send(Event::MediaCacheCleared(freed));
        });
    }

    fn on_reset_relay_settings(&mut self, events: &UnboundedSender<Event>) {
        if let Err(e) = self.runtime.reset_relay_settings() {
            let _ = events.send(Event::Error(format!(
                "Couldn't reset relay & media settings: {e}"
            )));
        } else {
            self.publish_snapshot(events);
        }
    }

    async fn on_update_group_metadata(
        &mut self,
        room: String,
        edit: hushroom_cordn::runtime::GroupEdit,
        events: &UnboundedSender<Event>,
    ) {
        let rt = self.runtime.clone();
        let Some(gid) = parse_room(&room).map(str::to_owned) else {
            return;
        };
        let ev = events.clone();
        self.tasks.spawn(async move {
            match rt.edit_group(&gid, &edit).await {
                Ok(_) => {
                    let _ = ev.send(Event::ChannelSaved(Ok(None)));
                }
                Err(e) => {
                    let _ = ev.send(Event::ChannelSaved(Err(format!(
                        "Couldn't update group: {e}"
                    ))));
                }
            }
        });
    }

    async fn on_remove_member(
        &mut self,
        room: String,
        member: String,
        events: &UnboundedSender<Event>,
    ) {
        let rt = self.runtime.clone();
        let Some(gid) = parse_room(&room).map(str::to_owned) else {
            return;
        };
        let ev = events.clone();
        self.tasks.spawn(async move {
            let res = rt
                .remove_member(&gid, &member)
                .await
                .map(|_| ())
                .map_err(|e| format!("Couldn't remove member: {e}"));
            let _ = ev.send(Event::PersonSaved(res));
        });
    }

    fn on_set_member_admin(
        &mut self,
        room: String,
        member: String,
        admin: bool,
        events: &UnboundedSender<Event>,
    ) {
        let rt = self.runtime.clone();
        let Some(gid) = parse_room(&room).map(str::to_owned) else {
            return;
        };
        let ev = events.clone();
        self.tasks.spawn(async move {
            let said = match rt.set_member_admin(&gid, &member, admin).await {
                Ok(_) if admin => Event::GroupDone("They are an admin of this group now".into()),
                Ok(_) => Event::GroupDone("They are no longer an admin of this group".into()),
                Err(e) => Event::Error(format!("Couldn't change the group's admins: {e}")),
            };
            let _ = ev.send(said);
        });
    }

    fn on_sync_group(&mut self, room: String, events: &UnboundedSender<Event>) {
        let rt = self.runtime.clone();
        let Some(gid) = parse_room(&room).map(str::to_owned) else {
            return;
        };
        let ev = events.clone();
        self.tasks.spawn(async move {
            let said = match rt.catch_up_group(&gid).await {
                Ok(0) => Event::GroupDone(
                    "Nothing new: this device has read the group to its end".into(),
                ),
                Ok(1) => Event::GroupDone("Read 1 new message".into()),
                Ok(n) => Event::GroupDone(format!("Read {n} new messages")),
                Err(e) => Event::Error(format!("Couldn't read the group's messages: {e}")),
            };
            let _ = ev.send(said);
        });
    }

    fn on_clear_sync_notices(&mut self, room: String, events: &UnboundedSender<Event>) {
        let rt = self.runtime.clone();
        let Some(gid) = parse_room(&room).map(str::to_owned) else {
            return;
        };
        let ev = events.clone();
        self.tasks.spawn(async move {
            let said = match rt.clear_unreadable_notices(&gid).await {
                Ok(0) => Event::GroupDone("There were no notices to clear".into()),
                Ok(1) => Event::GroupDone("Cleared 1 notice from this device".into()),
                Ok(n) => Event::GroupDone(format!("Cleared {n} notices from this device")),
                Err(e) => Event::Error(format!("Couldn't clear the notices: {e}")),
            };
            let _ = ev.send(said);
        });
    }

    async fn on_leave_group(&mut self, room: String, events: &UnboundedSender<Event>) {
        let rt = self.runtime.clone();
        let Some(gid) = parse_room(&room).map(str::to_owned) else {
            return;
        };
        let ev = events.clone();
        self.tasks.spawn(async move {
            let res = rt
                .leave_group(&gid)
                .await
                .map_err(|e| format!("Couldn't leave group: {e}"));
            let _ = ev.send(Event::Left {
                place: room,
                result: res,
            });
        });
    }

    fn on_mute_channel(&mut self, room: String, muted: bool, events: &UnboundedSender<Event>) {
        let until = if muted { MUTE_FOREVER } else { MUTE_NONE };
        self.on_mute_channel_until(room, until, events);
    }

    fn on_mute_channel_until(&mut self, room: String, until: i64, events: &UnboundedSender<Event>) {
        let Some(gid) = parse_room(&room).map(str::to_owned) else {
            return;
        };
        match self.runtime.store_folders() {
            Ok(folders) => {
                let stamp = (crate::clock::now_ms() / 1000) as i64;
                let pubkey = self.runtime.pubkey_hex();
                let by = pubkey.get(..8).unwrap_or(&pubkey);
                self.persist_folders(folders.mute_chat(&gid, until, stamp, by), events);
            }
            Err(e) => {
                let _ = events.send(Event::Error(format!("Couldn't load folder settings: {e}")));
            }
        }
    }

    async fn on_enable_multi_device(&mut self) {
        let rt = self.runtime.clone();
        let done_tx = self.done_tx.clone();
        self.tasks.spawn(async move {
            match rt.enable_multi_device().await {
                Ok(uri) => {
                    let _ = done_tx.send(Done::PairingReady(SecretString::new(uri)));
                    let _ = rt.sync_multi_device_all().await;
                    let _ = done_tx.send(Done::RefreshSnapshot);
                }
                Err(e) => {
                    let _ = done_tx.send(Done::OperationNotice(Some(format!(
                        "Couldn't enable linked device sync: {e}"
                    ))));
                }
            }
        });
    }

    async fn on_pair_multi_device(&mut self, connection_string: String) {
        let rt = self.runtime.clone();
        let done_tx = self.done_tx.clone();
        self.tasks.spawn(async move {
            match rt.pair_multi_device(&connection_string).await {
                Ok(()) => {
                    let _ = rt.sync_multi_device_all().await;
                    let _ = done_tx.send(Done::RefreshSnapshot);
                }
                Err(e) => {
                    let _ = done_tx.send(Done::OperationNotice(Some(format!(
                        "Couldn't pair linked device sync: {e}"
                    ))));
                }
            }
        });
    }

    fn on_disable_multi_device(&mut self, events: &UnboundedSender<Event>) {
        if let Err(e) = self.runtime.disable_multi_device() {
            let _ = events.send(Event::Error(format!(
                "Couldn't disable linked device sync: {e}"
            )));
        } else {
            let _ = events.send(Event::PairingUri(None));
            self.publish_snapshot(events);
        }
    }

    fn on_reveal_pairing_uri(&mut self, reveal: bool, events: &UnboundedSender<Event>) {
        let uri = if reveal {
            self.runtime
                .md_config()
                .ok()
                .filter(|cfg| cfg.enabled)
                .and_then(|cfg| cfg.connection_string)
                .map(SecretString::new)
        } else {
            None
        };
        let _ = events.send(Event::PairingUri(uri));
    }

    async fn on_save_profile(
        &mut self,
        display_name: String,
        name: String,
        about: String,
        picture: Option<String>,
        nip05: Option<String>,
        events: &UnboundedSender<Event>,
    ) {
        let rt = self.runtime.clone();
        let details = ProfileDetails {
            display_name: Some(display_name).filter(|s| !s.is_empty()),
            name: Some(name).filter(|s| !s.is_empty()),
            about: Some(about).filter(|s| !s.is_empty()),
            picture: picture.filter(|s| !s.is_empty()),
            nip05: nip05.filter(|s| !s.is_empty()),
            ..Default::default()
        };
        let ev = events.clone();
        self.tasks.spawn(async move {
            let res = rt
                .publish_profile(&details)
                .await
                .map_err(|e| format!("Couldn't save profile: {e}"));
            let _ = ev.send(Event::ProfileSaved {
                server: None,
                result: res,
            });
        });
    }

    fn on_export_backup(
        &mut self,
        passphrase: Option<String>,
        include_messages: bool,
        path: PathBuf,
    ) {
        let pass = passphrase.filter(|p| !p.trim().is_empty());
        let res = self
            .runtime
            .export_backup_json(pass.as_deref(), include_messages, env!("CARGO_PKG_VERSION"))
            .map(SecretString::new)
            .map_err(|e| format!("Couldn't export backup: {e}"));
        let _ = self.done_tx.send(Done::BackupExported {
            json: res,
            path,
            encrypted: pass.is_some(),
        });
    }

    fn on_import_backup(
        &mut self,
        backup_json: String,
        passphrase: Option<String>,
        events: &UnboundedSender<Event>,
    ) {
        let _ = events;
        let pass = passphrase.filter(|p| !p.trim().is_empty());
        let rt = self.runtime.clone();
        let done_tx = self.done_tx.clone();
        // The merge waits for the backup's groups to be free, which a read
        // of the stream may hold for a while. What it changed is shown when
        // the runtime says the coordinators changed.
        self.tasks.spawn(async move {
            let result = rt
                .merge_backup_json(&backup_json, pass.as_deref())
                .await
                .map_err(|e| format!("Couldn't import backup: {e}"));
            let _ = done_tx.send(Done::BackupImported { result });
        });
    }

    fn on_export_channel_history(
        &mut self,
        room: String,
        path: PathBuf,
        as_markdown: bool,
        events: &UnboundedSender<Event>,
    ) {
        let msgs = self.build_timeline(&room);
        let count = msgs.len();
        let ev = events.clone();
        let file_name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let group_title = parse_room(&room)
            .and_then(|gid| self.runtime.store_group_info(gid).ok().flatten())
            .and_then(|g| g.metadata.map(|m| m.name))
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| room.clone());

        self.tasks.spawn(async move {
            let result = tokio::task::spawn_blocking(move || {
                let mut out = String::new();
                if as_markdown {
                    out.push_str(&format!("# {}\n\n", group_title));
                    out.push_str(&format!(
                        "*Exported: {} · Total messages: {}*\n\n---\n\n",
                        chrono::Utc::now().format("%Y-%m-%d %H:%M:%S UTC"),
                        count
                    ));
                    for m in &msgs {
                        let author = if m.author.is_empty() {
                            &m.sender
                        } else {
                            &m.author
                        };
                        let time = if !m.time.is_empty() { &m.time } else { "" };
                        out.push_str(&format!("### **{}** {}\n", author, time));
                        if let Some(r) = &m.reply {
                            out.push_str(&format!("> In reply to **{}**: {}\n\n", r.author, r.body));
                        }
                        if !m.body.is_empty() {
                            out.push_str(&m.body);
                            out.push('\n');
                        }
                        for att in &m.attachments {
                            if let Some(url) = att.url.as_deref() {
                                out.push_str(&format!("\n- Attachment: [{}]({})\n", att.name, url));
                            } else {
                                out.push_str(&format!("\n- Attachment: {}\n", att.name));
                            }
                        }
                        if !m.reactions.is_empty() {
                            let r_str = m
                                .reactions
                                .iter()
                                .map(|r| format!("{} {}", r.key, r.count))
                                .collect::<Vec<_>>()
                                .join(", ");
                            out.push_str(&format!("\n*Reactions: [{}]*\n", r_str));
                        }
                        out.push_str("\n---\n\n");
                    }
                } else {
                    out.push_str(&format!("{} - Chat History Export\n", group_title));
                    out.push_str(&format!(
                        "Exported: {} · Total messages: {}\n\n",
                        chrono::Utc::now().format("%Y-%m-%d %H:%M:%S UTC"),
                        count
                    ));
                    for m in &msgs {
                        let author = if m.author.is_empty() {
                            &m.sender
                        } else {
                            &m.author
                        };
                        let time = if !m.time.is_empty() { &m.time } else { "" };
                        out.push_str(&format!("[{}] {}: {}\n", time, author, m.body));
                        for att in &m.attachments {
                            if let Some(url) = att.url.as_deref() {
                                out.push_str(&format!("    [Attachment: {} ({})]\n", att.name, url));
                            } else {
                                out.push_str(&format!("    [Attachment: {}]\n", att.name));
                            }
                        }
                    }
                }
                std::fs::write(&path, out)
            })
            .await;

            match result {
                Ok(Ok(())) => {
                    let _ = ev.send(Event::GroupDone(format!(
                        "Exported {} messages to {}",
                        count,
                        file_name
                    )));
                }
                Ok(Err(e)) => {
                    let _ = ev.send(Event::Error(format!(
                        "Couldn't export chat history: {e}"
                    )));
                }
                Err(e) => {
                    let _ = ev.send(Event::Error(format!("Export task failed: {e}")));
                }
            }
        });
    }

    fn on_add_custom_emoji(
        &mut self,
        shortcode: String,
        url: String,
        events: &UnboundedSender<Event>,
    ) {
        let sc = sanitize_shortcode(&shortcode);
        let trimmed_url = url.trim().to_owned();
        if !trimmed_url.is_empty() {
            self.register_custom_emoji_shortcode(&sc, &trimmed_url);
            self.queue_emoji_url_fetch(&sc, &trimmed_url);
            self.publish_snapshot(events);
        }
    }

    fn on_add_user_gif(
        &mut self,
        shortcode: String,
        title: String,
        url: String,
        events: &UnboundedSender<Event>,
    ) {
        let sc = sanitize_shortcode(&shortcode);
        let trimmed_url = url.trim().to_owned();
        if !trimmed_url.is_empty() {
            if !self.user_gifs.iter().any(|g| g.url == trimmed_url) {
                self.user_gifs.insert(
                    0,
                    UserGif {
                        shortcode: sc.clone(),
                        title: if title.trim().is_empty() {
                            sc.clone()
                        } else {
                            title.trim().to_owned()
                        },
                        url: trimmed_url.clone(),
                    },
                );
            }
            self.register_custom_emoji_shortcode(&sc, &trimmed_url);
            self.queue_emoji_url_fetch(&sc, &trimmed_url);
            self.publish_snapshot(events);
        }
    }

    async fn on_send_inline_gif(
        &mut self,
        room: String,
        shortcode: String,
        url: String,
        shrink_inline: bool,
        events: &UnboundedSender<Event>,
    ) {
        let rt = self.runtime.clone();
        let Some(gid) = parse_room(&room).map(str::to_owned) else {
            return;
        };
        let sc = sanitize_shortcode(&shortcode);
        let source = self.expression_source(&sc);
        let ev = events.clone();
        self.tasks.spawn(async move {
            // Its file isn't kept: fetched again from where it comes from.
            let resolved = match expression_file(&rt, &sc, source.as_ref()).await {
                Some(pair) => Some(pair),
                None => {
                    if (url.starts_with("http://") || url.starts_with("https://"))
                        && let Ok(bytes) = rt.blossom_client().fetch(&url).await
                    {
                        Some(("image/gif".to_owned(), bytes))
                    } else if let Ok(bytes) = std::fs::read(&url) {
                        Some(("image/gif".to_owned(), bytes))
                    } else {
                        None
                    }
                }
            };
            let Some((mime, bytes)) = resolved else {
                let _ = ev.send(Event::RoomError {
                    room,
                    message: "Couldn't load GIF media.".into(),
                });
                return;
            };
            let filename = format!("{sc}.gif");
            let res = if shrink_inline {
                match rt
                    .prepare_emoji_media_tag(&gid, &sc, &filename, &mime, &bytes)
                    .await
                {
                    Ok(tag) => {
                        let mut extra = vec![tag];
                        if url.starts_with("http://") || url.starts_with("https://") {
                            extra.push(Nip30::build_tag(&sc, &url));
                        }
                        rt.send_text_with_extra_tags(&gid, &format!(":{sc}:"), None, extra)
                            .await
                            .map(|_| ())
                    }
                    Err(e) => Err(e),
                }
            } else {
                rt.send_media(&gid, &filename, &mime, &bytes, "", None, None)
                    .await
                    .map(|_| ())
            };
            if let Err(e) = res {
                let _ = ev.send(Event::RoomError {
                    room,
                    message: format!("Couldn't send GIF: {e}"),
                });
            }
        });
    }

    async fn on_send_chess_nip64(
        &mut self,
        room: String,
        pgn: String,
        alt: String,
        game_id: String,
        wire_json: Option<String>,
        events: &UnboundedSender<Event>,
    ) {
        let rt = self.runtime.clone();
        let Some(gid) = parse_room(&room).map(str::to_owned) else {
            return;
        };
        let mut tags = Vec::with_capacity(3);
        if !alt.trim().is_empty() {
            tags.push(vec!["alt".to_owned(), alt]);
        }
        if !game_id.trim().is_empty() {
            tags.push(vec!["d".to_owned(), game_id]);
        }
        if let Some(wj) = wire_json.filter(|s| !s.is_empty()) {
            tags.push(vec!["hushroom-chess".to_owned(), wj]);
        }
        let ev = events.clone();
        self.tasks.spawn(async move {
            if let Err(e) = rt.send_envelope(&gid, KIND_CHESS, &pgn, tags).await {
                let _ = ev.send(Event::RoomError {
                    room,
                    message: format!("Couldn't send NIP-64 chess move: {e}"),
                });
            }
        });
    }
}
