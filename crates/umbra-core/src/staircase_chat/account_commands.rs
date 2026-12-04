//! Carrying out the commands only this network has: groups and invitations,
//! coordinators and relays, the profile, linked devices, keys and backups.

use super::*;

impl Staircase {
    pub(super) async fn handle_staircase_command(
        &mut self,
        sc: StaircaseCommand,
        events: &UnboundedSender<Event>,
    ) {
        let rt = self.runtime.clone();
        let done_tx = self.done_tx.clone();
        match sc {
            StaircaseCommand::CreateGroup {
                name,
                description,
                coordinator,
                voice,
            } => {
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
            StaircaseCommand::StartDm {
                target,
                coordinator,
            } => {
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
            StaircaseCommand::InviteMembers { room, targets } => {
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
            StaircaseCommand::ShareInviteLink { room, web_link } => {
                let Some(gid) = parse_room(&room).map(str::to_owned) else {
                    return;
                };
                let link = self
                    .runtime
                    .share_group_link(&gid, web_link)
                    .map_err(|e| format!("Couldn't create invite link: {e}"));
                let _ = done_tx.send(Done::InviteLink { room, link });
            }
            StaircaseCommand::JoinByLink { link } => {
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
            StaircaseCommand::AcceptWelcome { kp_ref } => {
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
            StaircaseCommand::DeclineWelcome { kp_ref } => {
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
            StaircaseCommand::ApproveJoinRequest { gid, requester_pk } => {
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
            StaircaseCommand::DeclineJoinRequest { gid, requester_pk } => {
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
                    let _ = events.send(Event::Error(format!(
                        "Couldn't decline join request: {e}"
                    )));
                } else {
                    self.publish_snapshot(events);
                }
            }
            StaircaseCommand::PollInbox => {
                self.tasks.spawn(async move {
                    if let Err(e) = rt.poll_inbox().await {
                        let _ = done_tx.send(Done::OperationNotice(Some(format!(
                            "Inbox refresh failed: {e}"
                        ))));
                    }
                    let _ = rt.catch_up_all_groups().await;
                });
            }
            StaircaseCommand::DismissAnsweredJoinRequests => {
                if let Err(e) = self.runtime.dismiss_answered_join_requests() {
                    let _ = events.send(Event::Error(format!(
                        "Couldn't dismiss answered join requests: {e}"
                    )));
                } else {
                    self.publish_snapshot(events);
                }
            }
            StaircaseCommand::Pins { room } => {
                let pins = self.pinned_messages(&room);
                let _ = done_tx.send(Done::PinsLoaded {
                    room,
                    result: Ok(pins),
                });
            }
            StaircaseCommand::AddCoordinator {
                pubkey,
                label,
                relays,
                is_default,
            } => {
                let lbl = label.trim().to_owned();
                self.tasks.spawn(async move {
                    let lbl_opt = (!lbl.is_empty()).then_some(lbl.as_str());
                    let pinned = !relays.is_empty();
                    match rt
                        .add_coordinator_with_discovery(
                            &pubkey,
                            lbl_opt,
                            relays,
                            pinned,
                            is_default,
                        )
                        .await
                    {
                        Ok(rec) => {
                            let _ = rt.reconcile_key_packages(&rec.pubkey).await;
                            let rt_loop = rt.clone();
                            let pk_loop = rec.pubkey.clone();
                            tokio::spawn(async move {
                                let _ = rt_loop.start_stream_loop(pk_loop).await;
                            });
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
            StaircaseCommand::RemoveCoordinator { pubkey } => {
                if let Err(e) = self.runtime.remove_coordinator(&pubkey).await {
                    let _ = events.send(Event::Error(format!("Couldn't remove coordinator: {e}")));
                } else {
                    self.publish_lists(events);
                    self.publish_snapshot(events);
                }
            }
            StaircaseCommand::SetDefaultCoordinator { pubkey } => {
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
            StaircaseCommand::UpdateCoordinatorRelays {
                pubkey,
                relays,
                pinned,
            } => {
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
            StaircaseCommand::RediscoverCoordinatorRelays { pubkey } => {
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
            StaircaseCommand::ReconcileCoordinator { pubkey } => {
                self.tasks.spawn(async move {
                    if let Err(e) = rt.reconcile_key_packages(&pubkey).await {
                        let _ = done_tx.send(Done::OperationNotice(Some(format!(
                            "Couldn't reconcile KeyPackages: {e}"
                        ))));
                    } else {
                        let _ = done_tx.send(Done::RefreshSnapshot);
                    }
                });
            }
            StaircaseCommand::SaveRelaySettings {
                discovery_relays,
                search_relays,
                blossom_servers,
            } => {
                if let Err(e) = self.runtime.set_relay_settings(
                    &discovery_relays,
                    &search_relays,
                    &blossom_servers,
                ) {
                    let _ = events.send(Event::Error(format!(
                        "Couldn't save relay & media settings: {e}"
                    )));
                } else {
                    self.publish_snapshot(events);
                }
            }
            StaircaseCommand::SaveCallServers { servers, active } => {
                let res = self.runtime.set_call_settings(&servers, &active);
                if let Err(e) = res {
                    let _ = events.send(Event::Error(format!("Couldn't save call servers: {e}")));
                }
                self.publish_snapshot(events);
            }
            StaircaseCommand::ResetRelaySettings => {
                if let Err(e) = self.runtime.reset_relay_settings() {
                    let _ = events.send(Event::Error(format!(
                        "Couldn't reset relay & media settings: {e}"
                    )));
                } else {
                    self.publish_snapshot(events);
                }
            }
            StaircaseCommand::UpdateGroupMetadata {
                room,
                name,
                description,
            } => {
                let Some(gid) = parse_room(&room).map(str::to_owned) else {
                    return;
                };
                let ev = events.clone();
                self.tasks.spawn(async move {
                    match rt
                        .update_group_metadata(&gid, name.as_deref(), description.as_deref())
                        .await
                    {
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
            StaircaseCommand::RemoveMember { room, member } => {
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
            StaircaseCommand::LeaveGroup { room } => {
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
            StaircaseCommand::MuteChannel { room, muted } => {
                let Some(gid) = parse_room(&room).map(str::to_owned) else {
                    return;
                };
                match self.runtime.store_folders() {
                    Ok(folders) => {
                        let stamp = (crate::clock::now_ms() / 1000) as i64;
                        let pubkey = self.runtime.pubkey_hex();
                        let by = pubkey.get(..8).unwrap_or(&pubkey);
                        let until = if muted { MUTE_FOREVER } else { MUTE_NONE };
                        self.persist_folders(folders.mute_chat(&gid, until, stamp, by), events);
                    }
                    Err(e) => {
                        let _ = events.send(Event::Error(format!(
                            "Couldn't load folder settings: {e}"
                        )));
                    }
                }
            }
            StaircaseCommand::SaveFolders { folders } => {
                self.persist_folders(folders, events);
            }
            StaircaseCommand::EnableMultiDevice => {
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
            StaircaseCommand::PairMultiDevice { connection_string } => {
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
            StaircaseCommand::DisableMultiDevice => {
                if let Err(e) = self.runtime.disable_multi_device() {
                    let _ = events.send(Event::Error(format!(
                        "Couldn't disable linked device sync: {e}"
                    )));
                } else {
                    let _ = events.send(Event::PairingUri(None));
                    self.publish_snapshot(events);
                }
            }
            StaircaseCommand::RevealPairingUri { reveal } => {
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
            StaircaseCommand::SyncFoldersNow => {
                self.tasks.spawn(async move {
                    let _ = rt.sync_multi_device_all().await;
                    let _ = done_tx.send(Done::RefreshSnapshot);
                });
            }
            StaircaseCommand::SaveProfile {
                display_name,
                name,
                about,
                picture,
                nip05,
            } => {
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
            StaircaseCommand::RevealSecretKey { reveal } => {
                let key = if reveal { self.runtime.nsec() } else { None };
                let _ = events.send(Event::SecretKey(key));
            }
            StaircaseCommand::ExportBackup {
                passphrase,
                include_messages,
                path,
            } => {
                let pass = passphrase.filter(|p| !p.trim().is_empty());
                let res = self
                    .runtime
                    .export_backup_json(
                        pass.as_deref(),
                        include_messages,
                        env!("CARGO_PKG_VERSION"),
                    )
                    .map(SecretString::new)
                    .map_err(|e| format!("Couldn't export backup: {e}"));
                let _ = self.done_tx.send(Done::BackupExported { json: res, path });
            }
            StaircaseCommand::ImportBackup {
                backup_json,
                passphrase,
            } => {
                let pass = passphrase.filter(|p| !p.trim().is_empty());
                let result = self
                    .runtime
                    .merge_backup_json(&backup_json, pass.as_deref())
                    .map_err(|e| format!("Couldn't import backup: {e}"));
                if result.is_ok() {
                    self.publish_snapshot(events);
                }
                let _ = self.done_tx.send(Done::BackupImported { result });
            }
            StaircaseCommand::FetchPictures { urls } => {
                self.fetch_pictures(urls);
            }
            StaircaseCommand::AddCustomEmoji { shortcode, url } => {
                let sc = sanitize_shortcode(&shortcode);
                let trimmed_url = url.trim().to_owned();
                if !trimmed_url.is_empty() {
                    self.register_custom_emoji_shortcode(&sc, &trimmed_url);
                    self.queue_emoji_url_fetch(&sc, &trimmed_url);
                    self.publish_snapshot(events);
                }
            }
            StaircaseCommand::AddUserGif {
                shortcode,
                title,
                url,
            } => {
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
            StaircaseCommand::SendInlineGif {
                room,
                shortcode,
                url,
                shrink_inline,
            } => {
                let Some(gid) = parse_room(&room).map(str::to_owned) else {
                    return;
                };
                let sc = sanitize_shortcode(&shortcode);
                let emoji_bytes_cache = self.custom_emoji_bytes.clone();
                let ev = events.clone();
                self.tasks.spawn(async move {
                    let cached = emoji_bytes_cache
                        .lock()
                        .ok()
                        .and_then(|g| g.get(&sc).cloned());
                    let resolved = match cached {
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
                                rt.send_text_with_extra_tags(
                                    &gid,
                                    &format!(":{sc}:"),
                                    None,
                                    extra,
                                )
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
            StaircaseCommand::SendChessNip64 {
                room,
                pgn,
                alt,
                game_id,
                wire_json,
            } => {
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
                    tags.push(vec!["umbra-chess".to_owned(), wj]);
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
    }
}
