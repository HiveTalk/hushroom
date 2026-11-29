//! Settings -> Coordinators & Relays / Blossom Media servers.

use kit::icons::Lucide;
use kit::primitives::Side;
use kit::text::Input;
use kit::ui::{
    Alert, Badge, BadgeVariant, Button, ButtonSize, ButtonVariant, Card, CardDensity, toast_error,
};
use gpui::{App, Entity, SharedString, div, prelude::*};
use umbra_core::chat::StaircaseCommand;

use crate::ui::{
    store::UmbraStore,
    theme::UmbraPalette,
    views::{
        common::{copy_with_toast, icon_btn, short_id},
        settings::labeled_field,
    },
};

pub fn render_coordinators(store: &Entity<UmbraStore>, cx: &App) -> gpui::AnyElement {
    let p = cx.global::<UmbraPalette>().clone();
    let s = store.read(cx);

    let Some(ref snap) = s.app.state.staircase else {
        return Alert::default_variant()
            .title("Not Signed In")
            .description("Sign in with a Staircase account to configure Coordinators.")
            .into_any_element();
    };

    let coords = snap.coordinators.clone();
    let pk_in = s.add_coord_pubkey_input.clone();
    let lbl_in = s.add_coord_label_input.clone();
    let rel_in = s.add_coord_relay_input.clone();
    let st_add = store.clone();

    let coord_cards: Vec<gpui::AnyElement> = coords
        .into_iter()
        .enumerate()
        .map(|(ix, c)| {
            let st_def = store.clone();
            let st_redisc = store.clone();
            let st_rec = store.clone();
            let st_rm = store.clone();
            let pk_def = c.pubkey.clone();
            let pk_redisc = c.pubkey.clone();
            let pk_rec = c.pubkey.clone();
            let pk_rm = c.pubkey.clone();
            let npub_cp = c.npub.clone();
            let link_cp = c.share_link.clone();

            Card::compact()
                .density(CardDensity::Compact)
                .title(if c.label.is_empty() {
                    short_id(&c.npub)
                } else {
                    c.label.clone()
                })
                .description(format!("{} · {} relays", short_id(&c.npub), c.relays.len()))
                .header_action(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .when(c.is_default, |d| {
                            d.child(Badge::new("Default").variant(BadgeVariant::Success))
                        })
                        .when(c.relays_pinned, |d| {
                            d.child(Badge::new("Pinned").variant(BadgeVariant::Outline))
                        }),
                )
                .when_some(c.last_error.clone(), |card, err| {
                    card.child(Alert::destructive().title("Coordinator Error").description(err))
                })
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .children(c.relays.iter().map(|r| Badge::mono(r.clone()))),
                )
                .footer(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_1p5()
                        .when(!c.is_default, |d| {
                            d.child(
                                Button::new(
                                    SharedString::from(format!("coord-def-{ix}")),
                                    "Set Default",
                                )
                                .size(ButtonSize::Xs)
                                .variant(ButtonVariant::Secondary)
                                .on_click(move |_, _, cx| {
                                    st_def.update(cx, |s, cx| {
                                        s.staircase_cmd(
                                            StaircaseCommand::SetDefaultCoordinator {
                                                pubkey: pk_def.clone(),
                                            },
                                            cx,
                                        );
                                    });
                                }),
                            )
                        })
                        .child(
                            Button::new(
                                SharedString::from(format!("coord-redisc-{ix}")),
                                "Rediscover Relays",
                            )
                            .size(ButtonSize::Xs)
                            .variant(ButtonVariant::Secondary)
                            .icon(Lucide::Globe)
                            .on_click(move |_, _, cx| {
                                st_redisc.update(cx, |s, cx| {
                                    s.staircase_cmd(
                                        StaircaseCommand::RediscoverCoordinatorRelays {
                                            pubkey: pk_redisc.clone(),
                                        },
                                        cx,
                                    );
                                });
                            }),
                        )
                        .child(
                            Button::new(
                                SharedString::from(format!("coord-rec-{ix}")),
                                "Reconcile Groups",
                            )
                            .size(ButtonSize::Xs)
                            .variant(ButtonVariant::Secondary)
                            .icon(Lucide::RefreshCw)
                            .on_click(move |_, _, cx| {
                                st_rec.update(cx, |s, cx| {
                                    s.staircase_cmd(
                                        StaircaseCommand::ReconcileCoordinator {
                                            pubkey: pk_rec.clone(),
                                        },
                                        cx,
                                    );
                                });
                            }),
                        )
                        .child(
                            Button::new(SharedString::from(format!("coord-cp-{ix}")), "Copy npub")
                                .size(ButtonSize::Xs)
                                .variant(ButtonVariant::Ghost)
                                .icon(Lucide::Copy)
                                .on_click(move |_, _, cx| {
                                    copy_with_toast("coordinator npub", npub_cp.clone(), cx);
                                }),
                        )
                        .when_some(link_cp, |d, lnk| {
                            d.child(
                                Button::new(
                                    SharedString::from(format!("coord-cplnk-{ix}")),
                                    "Copy Link",
                                )
                                .size(ButtonSize::Xs)
                                .variant(ButtonVariant::Ghost)
                                .on_click(move |_, _, cx| {
                                    copy_with_toast("coordinator link", lnk.clone(), cx);
                                }),
                            )
                        })
                        .child(
                            Button::new(SharedString::from(format!("coord-rm-{ix}")), "Remove")
                                .size(ButtonSize::Xs)
                                .variant(ButtonVariant::Destructive)
                                .on_click(move |_, _, cx| {
                                    st_rm.update(cx, |s, cx| {
                                        s.staircase_cmd(
                                            StaircaseCommand::RemoveCoordinator {
                                                pubkey: pk_rm.clone(),
                                            },
                                            cx,
                                        );
                                    });
                                }),
                        ),
                )
                .into_any_element()
        })
        .collect();

    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_4()
        .child(
            Alert::default_variant()
                .title("How Staircase Coordinators Work")
                .description("Each Coordinator acts like a server in your left rail holding encrypted MLS group channels (#channels), while 2-party conversations automatically appear in Direct Messages."),
        )
        .children(coord_cards)
        .child(
            Card::new()
                .density(CardDensity::Compact)
                .title("Add Coordinator")
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_2p5()
                        .child(labeled_field(
                            "Coordinator cordn1 / nprofile1 / npub1 / URL",
                            Input::new("set-coord-pk")
                                .state(&pk_in)
                                .placeholder("cordn1…, nprofile1…, npub1…, or invite URL"),
                            &p,
                        ))
                        .child(
                            div()
                                .w_full()
                                .grid()
                                .grid_cols(2)
                                .gap_2p5()
                                .child(labeled_field(
                                    "Display Label (optional)",
                                    Input::new("set-coord-lbl")
                                        .state(&lbl_in)
                                        .placeholder("Community Server"),
                                    &p,
                                ))
                                .child(labeled_field(
                                    "Relay URL (optional)",
                                    Input::new("set-coord-rel")
                                        .state(&rel_in)
                                        .placeholder("wss://relay.example.com"),
                                    &p,
                                )),
                        ),
                )
                .footer(
                    Button::new("set-add-coord-btn", "Add Coordinator")
                        .icon(Lucide::Plus)
                        .on_click(move |_, _, cx| {
                            st_add.update(cx, |st, cx| {
                                let raw_input =
                                    st.add_coord_pubkey_input.read(cx).content.trim().to_owned();
                                let manual_label =
                                    st.add_coord_label_input.read(cx).content.trim().to_owned();
                                let relay =
                                    st.add_coord_relay_input.read(cx).content.trim().to_owned();
                                let Some((pubkey, mut relays, parsed_label)) =
                                    umbra_core::umbra_staircase::links::parse_coordinator_target(
                                        &raw_input,
                                    )
                                else {
                                    toast_error(
                                        "Enter valid cordn1, nprofile1, npub1, hex, or invite URL",
                                        None::<&str>,
                                        cx,
                                    );
                                    return;
                                };
                                if !relay.is_empty() && !relays.iter().any(|r| r == &relay) {
                                    relays.push(relay);
                                }
                                let label = if manual_label.is_empty() {
                                    parsed_label.unwrap_or_default()
                                } else {
                                    manual_label
                                };
                                st.staircase_cmd(
                                    StaircaseCommand::AddCoordinator {
                                        pubkey,
                                        label,
                                        relays,
                                        is_default: false,
                                    },
                                    cx,
                                );
                                st.add_coord_pubkey_input.update(cx, |i, cx| i.set_content("", cx));
                                st.add_coord_label_input.update(cx, |i, cx| i.set_content("", cx));
                                st.add_coord_relay_input.update(cx, |i, cx| i.set_content("", cx));
                            });
                        }),
                ),
        )
        .into_any_element()
}

pub fn render_relays(store: &Entity<UmbraStore>, cx: &App) -> gpui::AnyElement {
    let p = cx.global::<UmbraPalette>().clone();
    let s = store.read(cx);

    let Some(ref snap) = s.app.state.staircase else {
        return Alert::default_variant()
            .title("Not Signed In")
            .description("Sign in with a Staircase account to configure Discovery, Search, and Blossom media relays.")
            .into_any_element();
    };

    let discovery = snap.discovery_relays.clone();
    let search = snap.search_relays.clone();
    let blossom = snap.blossom_servers.clone();

    let add_rel_in = s.add_relay_input.clone();
    let add_sr_in = s.add_search_relay_input.clone();
    let add_bl_in = s.add_blossom_input.clone();
    let add_hw_in = s.add_hushwire_input.clone();
    let call_servers = snap.call_servers.clone();
    let call_active = snap.call_service_active.clone();
    let st_reset = store.clone();

    let relay_list_card = |title: &str,
                           desc: &str,
                           items: Vec<String>,
                           input: Entity<kit::text::InputState>,
                           kind: u8| {
        let p = p;
        let items_for_add = items.clone();
        let disc_c = discovery.clone();
        let sr_c = search.clone();
        let bl_c = blossom.clone();
        let st_add = store.clone();

        Card::new()
            .density(CardDensity::Compact)
            .title(title.to_owned())
            .description(desc.to_owned())
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .children(items.iter().enumerate().map(|(ix, url)| {
                        let st_rm = store.clone();
                        let mut d_rm = disc_c.clone();
                        let mut s_rm = sr_c.clone();
                        let mut b_rm = bl_c.clone();
                        match kind {
                            0 => {
                                d_rm.remove(ix);
                            }
                            1 => {
                                s_rm.remove(ix);
                            }
                            _ => {
                                b_rm.remove(ix);
                            }
                        }
                        div()
                            .w_full()
                            .px_2p5()
                            .py_1p5()
                            .rounded_md()
                            .bg(p.sunken)
                            .border_1()
                            .border_color(p.line)
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(div().text_xs().text_color(p.text).truncate().child(url.clone()))
                            .child(icon_btn(
                                SharedString::from(format!("rel-rm-{kind}-{ix}")),
                                Lucide::Trash2,
                                "Remove",
                                false,
                                Side::Left,
                                &p,
                                move |_, cx| {
                                    st_rm.update(cx, |st, cx| {
                                        st.staircase_cmd(
                                            StaircaseCommand::SaveRelaySettings {
                                                discovery_relays: d_rm.clone(),
                                                search_relays: s_rm.clone(),
                                                blossom_servers: b_rm.clone(),
                                            },
                                            cx,
                                        );
                                    });
                                },
                            ))
                    })),
            )
            .footer(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(SharedString::from(format!("rel-in-{kind}")))
                                .state(&input)
                                .placeholder(if kind == 2 {
                                    "https://blossom.example.com"
                                } else {
                                    "wss://relay.example.com"
                                }),
                        ),
                    )
                    .child(
                        Button::new(SharedString::from(format!("rel-add-btn-{kind}")), "Add")
                            .size(ButtonSize::Sm)
                            .icon(Lucide::Plus)
                            .on_click(move |_, _, cx| {
                                let url = input.read(cx).content.trim().to_owned();
                                if url.is_empty() {
                                    return;
                                }
                                let mut next_list = items_for_add.clone();
                                if !next_list.contains(&url) {
                                    next_list.push(url);
                                }
                                let (d_next, s_next, b_next) = match kind {
                                    0 => (next_list, sr_c.clone(), bl_c.clone()),
                                    1 => (disc_c.clone(), next_list, bl_c.clone()),
                                    _ => (disc_c.clone(), sr_c.clone(), next_list),
                                };
                                input.update(cx, |i, cx| i.set_content("", cx));
                                st_add.update(cx, |st, cx| {
                                    st.staircase_cmd(
                                        StaircaseCommand::SaveRelaySettings {
                                            discovery_relays: d_next,
                                            search_relays: s_next,
                                            blossom_servers: b_next,
                                        },
                                        cx,
                                    );
                                });
                            }),
                    ),
            )
    };

    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_4()
        .child(relay_list_card(
            "Discovery Relays",
            "Nostr relays used to fetch NIP-01 profiles, NIP-65 relay lists, and Coordinator metadata.",
            discovery.clone(),
            add_rel_in,
            0,
        ))
        .child(relay_list_card(
            "Search Relays (NIP-50)",
            "Relays queried when searching contacts or directory entries.",
            search.clone(),
            add_sr_in,
            1,
        ))
        .child(relay_list_card(
            "Blossom Media Servers",
            "Servers used to store encrypted file & image blobs for MLS attachments.",
            blossom.clone(),
            add_bl_in,
            2,
        ))
        .child({
            // Hushwire token services: the active one is written into call
            // announcements the user starts; joiners always follow the
            // announcement, so any listed instance interoperates.
            let hw_list = call_servers.clone();
            let hw_active = call_active.clone();
            Card::new()
                .density(CardDensity::Compact)
                .title("Hushwire Call Servers")
                .description(
                    "Token services for E2EE voice/video calls. The active server hosts calls you start; joining a call always uses the server named in its announcement."
                        .to_owned(),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .children(hw_list.iter().enumerate().map(|(ix, url)| {
                            let is_active = url.trim_end_matches('/') == hw_active.trim_end_matches('/');
                            let st_row = store.clone();
                            let mut rm_list = hw_list.clone();
                            rm_list.remove(ix);
                            let url_c = url.clone();
                            let row_active = if is_active {
                                hw_active.clone()
                            } else {
                                rm_list.first().cloned().unwrap_or_default()
                            };
                            div()
                                .w_full()
                                .px_2p5()
                                .py_1p5()
                                .rounded_md()
                                .bg(p.sunken)
                                .border_1()
                                .border_color(p.line)
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(p.text)
                                                .truncate()
                                                .child(url.clone()),
                                        )
                                        .when(is_active, |d| {
                                            d.child(
                                                Badge::new("Active").variant(BadgeVariant::Success),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .when(!is_active, |d| {
                                            let st_use = st_row.clone();
                                            let list_use = hw_list.clone();
                                            let url_use = url_c.clone();
                                            d.child(icon_btn(
                                                SharedString::from(format!("hw-use-{ix}")),
                                                Lucide::Check,
                                                "Set active",
                                                false,
                                                Side::Left,
                                                &p,
                                                move |_, cx| {
                                                    st_use.update(cx, |st, cx| {
                                                        st.staircase_cmd(
                                                            StaircaseCommand::SaveCallServers {
                                                                servers: list_use.clone(),
                                                                active: url_use.clone(),
                                                            },
                                                            cx,
                                                        );
                                                    });
                                                },
                                            ))
                                        })
                                        .child(icon_btn(
                                            SharedString::from(format!("hw-rm-{ix}")),
                                            Lucide::Trash2,
                                            "Remove",
                                            false,
                                            Side::Left,
                                            &p,
                                            move |_, cx| {
                                                st_row.update(cx, |st, cx| {
                                                    st.staircase_cmd(
                                                        StaircaseCommand::SaveCallServers {
                                                            servers: rm_list.clone(),
                                                            active: row_active.clone(),
                                                        },
                                                        cx,
                                                    );
                                                });
                                            },
                                        )),
                                )
                        })),
                )
                .footer(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div().flex_1().min_w_0().child(
                                Input::new("hw-in")
                                    .state(&add_hw_in)
                                    .placeholder("https://hushwire.example.com"),
                            ),
                        )
                        .child({
                            let st_add_hw = store.clone();
                            let list_add = hw_list.clone();
                            let active_add = hw_active.clone();
                            let input_add = add_hw_in.clone();
                            Button::new("hw-add-btn", "Add")
                                .size(ButtonSize::Sm)
                                .icon(Lucide::Plus)
                                .on_click(move |_, _, cx| {
                                    let url = input_add.read(cx).content.trim().to_owned();
                                    if url.is_empty() {
                                        return;
                                    }
                                    if !url.starts_with("https://") && !url.starts_with("http://") {
                                        toast_error(
                                            "Hushwire servers are https URLs",
                                            Some(format!("'{url}' is missing the scheme")),
                                            cx,
                                        );
                                        return;
                                    }
                                    let mut next = list_add.clone();
                                    if !next.iter().any(|u| u.trim_end_matches('/') == url.trim_end_matches('/')) {
                                        next.push(url);
                                    }
                                    input_add.update(cx, |i, cx| i.set_content("", cx));
                                    st_add_hw.update(cx, |st, cx| {
                                        st.staircase_cmd(
                                            StaircaseCommand::SaveCallServers {
                                                servers: next,
                                                active: active_add.clone(),
                                            },
                                            cx,
                                        );
                                    });
                                })
                        }),
                )
        })
        .child(
            div().flex().justify_end().child(
                Button::new("relays-reset-btn", "Reset to Defaults")
                    .variant(ButtonVariant::Outline)
                    .size(ButtonSize::Sm)
                    .icon(Lucide::RefreshCw)
                    .on_click(move |_, _, cx| {
                        st_reset.update(cx, |s, cx| {
                            s.staircase_cmd(StaircaseCommand::ResetRelaySettings, cx);
                        });
                    }),
            ),
        )
        .into_any_element()
}
