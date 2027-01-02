//! Settings -> Coordinators & Relays / Blossom Media servers.

use gpui::{App, Entity, SharedString, div, prelude::*, rems};
use hushroom_core::chat::{CordnCommand, RelayHealth, RelayState};
use kit::icons::Lucide;
use kit::primitives::Side;
use kit::text::Input;
use kit::ui::{
    Alert, Badge, BadgeVariant, Button, ButtonSize, ButtonVariant, Card, CardDensity, toast_error,
};
use std::collections::HashMap;

use crate::ui::{
    store::HushroomStore,
    theme::HushroomPalette,
    views::{
        common::{copy_with_toast, icon_btn, pick_file_async, short_id},
        settings::labeled_field,
    },
};

/// A relay's entry in the snapshot's health, whose keys have no trailing slash.
fn health_of<'a>(health: &'a HashMap<String, RelayHealth>, url: &str) -> Option<&'a RelayHealth> {
    health.get(url.trim().trim_end_matches('/'))
}

/// One relay of a list: its address, how it is doing, a way to try it again
/// once Hushroom has stopped trying by itself, and `trailing`, as a button that
/// removes it. A relay not needed since sign-in says nothing of how it is.
fn relay_row(
    id: String,
    url: &str,
    health: Option<&RelayHealth>,
    store: &Entity<HushroomStore>,
    p: &HushroomPalette,
    trailing: Option<gpui::AnyElement>,
) -> gpui::AnyElement {
    let state = health.map(|health| health.state);
    let badge = state.map(|state| match state {
        RelayState::Connected => Badge::new("Connected").variant(BadgeVariant::Success),
        RelayState::Connecting => Badge::new("Connecting").variant(BadgeVariant::Outline),
        RelayState::Reconnecting => Badge::new("Reconnecting").variant(BadgeVariant::Warning),
        RelayState::Unreachable => Badge::new("Unreachable").variant(BadgeVariant::Destructive),
    });
    let unreachable = state == Some(RelayState::Unreachable);
    let why = health
        .filter(|_| unreachable)
        .map(|health| match health.error.as_deref() {
            Some(error) => format!(
                "Couldn't be reached ({error}). Hushroom won't try it again until you reconnect."
            ),
            None => {
                "Couldn't be reached. Hushroom won't try it again until you reconnect.".to_owned()
            }
        });
    let st_reconnect = store.clone();
    let url_reconnect = url.to_owned();
    div()
        .w_full()
        .px_2p5()
        .py_1p5()
        .rounded(p.scaled_radius(rems(0.375)))
        .bg(p.sunken)
        .border_1()
        .border_color(p.line)
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text)
                        .truncate()
                        .child(url.to_owned()),
                )
                .when_some(why, |d, why| {
                    d.child(div().text_xs().text_color(p.muted).child(why))
                }),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .when_some(badge, |d, badge| d.child(badge))
                .when(unreachable, |d| {
                    d.child(
                        Button::new(SharedString::from(format!("{id}-reconnect")), "Reconnect")
                            .size(ButtonSize::Xs)
                            .variant(ButtonVariant::Secondary)
                            .icon(Lucide::RefreshCw)
                            .on_click(move |_, _, cx| {
                                st_reconnect.update(cx, |s, cx| {
                                    s.cordn_cmd(
                                        CordnCommand::ReconnectRelay {
                                            url: url_reconnect.clone(),
                                        },
                                        cx,
                                    );
                                });
                            }),
                    )
                })
                .when_some(trailing, |d, trailing| d.child(trailing)),
        )
        .into_any_element()
}

pub fn render_coordinators(store: &Entity<HushroomStore>, cx: &App) -> gpui::AnyElement {
    let p = cx.global::<HushroomPalette>().clone();
    let s = store.read(cx);

    let Some(ref snap) = s.app.state.cordn else {
        return Alert::default_variant()
            .title("Not Signed In")
            .description("Sign in to configure Coordinators.")
            .into_any_element();
    };

    let coords = snap.coordinators.clone();
    let health = snap.relay_health.clone();
    let editing = s.editing_coord_relays.clone();
    let editing_label = s.editing_coord_label.clone();
    let link_style = s.layout.invite_link_style;
    let link_custom = s.layout.invite_link_custom.clone();
    let relay_edit_in = s.coord_relay_edit_input.clone();
    let label_edit_in = s.coord_label_edit_input.clone();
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
            let link_cp = c.share_link.as_deref().map(|link| {
                hushroom_core::chat::restyle_coordinator_link(
                    link,
                    link_style,
                    Some(link_custom.as_str()),
                )
            });
            let is_editing = editing.as_deref() == Some(c.pubkey.as_str());
            let is_editing_label = editing_label.as_deref() == Some(c.pubkey.as_str());
            let st_edit = store.clone();
            let pk_edit = c.pubkey.clone();
            let st_edit_label = store.clone();
            let pk_edit_label = c.pubkey.clone();
            let label_edit_initial = c.label.clone();
            let label_edit_in = label_edit_in.clone();
            let label_edit_read = label_edit_in.clone();
            let p_label = p.clone();
            let st_save_label = store.clone();
            let pk_save_label = c.pubkey.clone();
            let label_input_for_save = label_edit_read.clone();
            let st_add_relay = store.clone();
            let pk_add_relay = c.pubkey.clone();
            let relays_add = c.relays.clone();
            let relay_edit_in = relay_edit_in.clone();
            let relay_edit_read = relay_edit_in.clone();
            let icon_busy = store.read(cx).coordinator_icon_busy(&c.pubkey);
            let custom_icon = store.read(cx).has_custom_coordinator_icon(&c.pubkey);
            let icon_pick_store = store.clone();
            let icon_reset_store = store.clone();
            let icon_pick_pk = c.pubkey.clone();
            let icon_reset_pk = c.pubkey.clone();
            // The last relay stays until another is added: a coordinator
            // with none couldn't be reached at all.
            let removable = is_editing && c.relays.len() > 1;
            let relay_rows: Vec<gpui::AnyElement> = c
                .relays
                .iter()
                .enumerate()
                .map(|(rix, url)| {
                    let remove = removable.then(|| {
                        let st_rm_relay = store.clone();
                        let pk_rm_relay = c.pubkey.clone();
                        let mut rest = c.relays.clone();
                        rest.remove(rix);
                        icon_btn(
                            SharedString::from(format!("coord-{ix}-relay-rm-{rix}")),
                            Lucide::Trash2,
                            "Remove relay",
                            false,
                            Side::Left,
                            &p,
                            move |_, cx| {
                                st_rm_relay.update(cx, |s, cx| {
                                    s.cordn_cmd(
                                        CordnCommand::UpdateCoordinatorRelays {
                                            pubkey: pk_rm_relay.clone(),
                                            relays: rest.clone(),
                                            pinned: true,
                                        },
                                        cx,
                                    );
                                });
                            },
                        )
                    });
                    relay_row(
                        format!("coord-{ix}-relay-{rix}"),
                        url,
                        health_of(&health, url),
                        store,
                        &p,
                        remove,
                    )
                })
                .collect();

            let chats_count = c.removal.groups.max(
                snap.room_details
                    .values()
                    .filter(|d| d.coordinator.eq_ignore_ascii_case(&c.pubkey))
                    .count(),
            );
            let connected_relays = c
                .relays
                .iter()
                .filter(|r| health_of(&health, r).map(|h| h.state) == Some(RelayState::Connected))
                .count();
            let unreachable_relays = c
                .relays
                .iter()
                .filter(|r| health_of(&health, r).map(|h| h.state) == Some(RelayState::Unreachable))
                .count();

            Card::compact()
                .density(CardDensity::Compact)
                .title(if c.label.is_empty() {
                    short_id(&c.npub)
                } else {
                    c.label.clone()
                })
                .description(format!(
                    "{} · {} chat{} · {}/{} relays connected{}",
                    short_id(&c.npub),
                    chats_count,
                    if chats_count == 1 { "" } else { "s" },
                    connected_relays,
                    c.relays.len(),
                    if unreachable_relays > 0 {
                        format!(" ({unreachable_relays} unreachable)")
                    } else {
                        String::new()
                    }
                ))
                .header_action(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .when(chats_count > 0, |d| {
                            d.child(
                                Badge::new(format!(
                                    "{} chat{}",
                                    chats_count,
                                    if chats_count == 1 { "" } else { "s" }
                                ))
                                .variant(BadgeVariant::Outline),
                            )
                        })
                        .when(connected_relays > 0, |d| {
                            d.child(Badge::new("Active").variant(BadgeVariant::Secondary))
                        })
                        .when(!c.relays.is_empty() && unreachable_relays == c.relays.len(), |d| {
                            d.child(Badge::new("Offline").variant(BadgeVariant::Destructive))
                        })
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
                        .flex_col()
                        .gap_1p5()
                        .children(relay_rows),
                )
                .when(is_editing_label, move |card| {
                    card.child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div().flex_1().min_w_0().child(
                                            Input::new(SharedString::from(format!(
                                                "coord-{ix}-label-in"
                                            )))
                                            .state(&label_edit_in)
                                            .placeholder("e.g. Hushwire Pro"),
                                        ),
                                    )
                                    .child(
                                        Button::new(
                                            SharedString::from(format!(
                                                "coord-{ix}-label-save"
                                            )),
                                            "Save",
                                        )
                                        .size(ButtonSize::Sm)
                                        .icon(Lucide::Check)
                                        .on_click(move |_, _, cx| {
                                            let label = label_input_for_save
                                                .read(cx)
                                                .content
                                                .trim()
                                                .to_owned();
                                            if label.chars().count() > 64 {
                                                toast_error(
                                                    "Label is too long",
                                                    Some("Use 64 characters or fewer."),
                                                    cx,
                                                );
                                                return;
                                            }
                                            st_save_label.update(cx, |s, cx| {
                                                s.cordn_cmd(
                                                    CordnCommand::UpdateCoordinatorLabel {
                                                        pubkey: pk_save_label.clone(),
                                                        label: label.clone(),
                                                    },
                                                    cx,
                                                );
                                                s.editing_coord_label = None;
                                                cx.notify();
                                            });
                                        }),
                                    ),
                            )
                            .child(div().text_xs().text_color(p_label.muted).child(
                                "Stored on this device. Leave blank to use the shortened public key.",
                            )),
                    )
                })
                .when(is_editing, |card| {
                    card.child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div().flex_1().min_w_0().child(
                                    Input::new(SharedString::from(format!("coord-{ix}-relay-in")))
                                        .state(&relay_edit_in)
                                        .placeholder("wss://relay.example.com"),
                                ),
                            )
                            .child(
                                Button::new(
                                    SharedString::from(format!("coord-{ix}-relay-add")),
                                    "Add Relay",
                                )
                                .size(ButtonSize::Sm)
                                .icon(Lucide::Plus)
                                .on_click(move |_, _, cx| {
                                    let url = relay_edit_read
                                        .read(cx)
                                        .content
                                        .trim()
                                        .trim_end_matches('/')
                                        .to_owned();
                                    if url.is_empty() {
                                        return;
                                    }
                                    if !url.starts_with("wss://") && !url.starts_with("ws://") {
                                        toast_error(
                                            "Relays are wss:// addresses",
                                            Some(format!("'{url}' is missing the scheme")),
                                            cx,
                                        );
                                        return;
                                    }
                                    let mut next = relays_add.clone();
                                    if !next.iter().any(|r| r.trim_end_matches('/') == url) {
                                        next.push(url);
                                    }
                                    relay_edit_read.update(cx, |i, cx| i.set_content("", cx));
                                    st_add_relay.update(cx, |s, cx| {
                                        s.cordn_cmd(
                                            CordnCommand::UpdateCoordinatorRelays {
                                                pubkey: pk_add_relay.clone(),
                                                relays: next,
                                                pinned: true,
                                            },
                                            cx,
                                        );
                                    });
                                }),
                            ),
                    )
                    .child(div().text_xs().text_color(p.muted).child(
                        "A list you edit is pinned: Hushroom keeps it as it is. Rediscover Relays replaces it with the list the coordinator publishes.",
                    ))
                })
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
                                        s.cordn_cmd(
                                            CordnCommand::SetDefaultCoordinator {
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
                                SharedString::from(format!("coord-edit-label-{ix}")),
                                if is_editing_label { "Done" } else { "Edit Label" },
                            )
                            .size(ButtonSize::Xs)
                            .variant(if is_editing_label {
                                ButtonVariant::Default
                            } else {
                                ButtonVariant::Secondary
                            })
                            .icon(Lucide::Pencil)
                            .on_click(move |_, _, cx| {
                                st_edit_label.update(cx, |s, cx| {
                                    if is_editing_label {
                                        s.editing_coord_label = None;
                                    } else {
                                        s.editing_coord_relays = None;
                                        s.editing_coord_label = Some(pk_edit_label.clone());
                                        s.coord_label_edit_input.update(cx, |i, cx| {
                                            i.set_content(label_edit_initial.clone(), cx)
                                        });
                                    }
                                    cx.notify();
                                });
                            }),
                        )
                        .child(
                            Button::new(
                                SharedString::from(format!("coord-icon-pick-{ix}")),
                                "Choose Local Icon",
                            )
                            .size(ButtonSize::Xs)
                            .variant(ButtonVariant::Secondary)
                            .disabled(icon_busy)
                            .on_click(move |_, _, cx| {
                                let pk = icon_pick_pk.clone();
                                pick_file_async(
                                    "Choose a coordinator icon",
                                    &icon_pick_store,
                                    cx,
                                    move |path, s, cx| {
                                        s.change_coordinator_icon(pk, Some(path), cx);
                                    },
                                );
                            }),
                        )
                        .when(custom_icon, |d| {
                            d.child(
                                Button::new(
                                    SharedString::from(format!("coord-icon-reset-{ix}")),
                                    "Reset Icon",
                                )
                                .size(ButtonSize::Xs)
                                .variant(ButtonVariant::Secondary)
                                .disabled(icon_busy)
                                .on_click(move |_, _, cx| {
                                    icon_reset_store.update(cx, |s, cx| {
                                        s.change_coordinator_icon(
                                            icon_reset_pk.clone(),
                                            None,
                                            cx,
                                        );
                                    });
                                }),
                            )
                        })
                        .child(
                            Button::new(
                                SharedString::from(format!("coord-edit-relays-{ix}")),
                                if is_editing { "Done" } else { "Edit Relays" },
                            )
                            .size(ButtonSize::Xs)
                            .variant(if is_editing {
                                ButtonVariant::Default
                            } else {
                                ButtonVariant::Secondary
                            })
                            .icon(Lucide::Pencil)
                            .on_click(move |_, _, cx| {
                                st_edit.update(cx, |s, cx| {
                                    s.editing_coord_label = None;
                                    s.editing_coord_relays = if is_editing {
                                        None
                                    } else {
                                        Some(pk_edit.clone())
                                    };
                                    s.coord_relay_edit_input
                                        .update(cx, |i, cx| i.set_content("", cx));
                                    cx.notify();
                                });
                            }),
                        )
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
                                    s.cordn_cmd(
                                        CordnCommand::RediscoverCoordinatorRelays {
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
                                "Republish Key Package",
                            )
                            .size(ButtonSize::Xs)
                            .variant(ButtonVariant::Secondary)
                            .icon(Lucide::RefreshCw)
                            .on_click(move |_, _, cx| {
                                st_rec.update(cx, |s, cx| {
                                    s.cordn_cmd(
                                        CordnCommand::ReconcileCoordinator {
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
                            let (label, what) = if lnk.starts_with("http") {
                                ("Copy Link", "coordinator link")
                            } else {
                                ("Copy nprofile", "coordinator nprofile")
                            };
                            d.child(
                                Button::new(
                                    SharedString::from(format!("coord-cplnk-{ix}")),
                                    label,
                                )
                                .size(ButtonSize::Xs)
                                .variant(ButtonVariant::Ghost)
                                .on_click(move |_, _, cx| {
                                    copy_with_toast(what, lnk.clone(), cx);
                                }),
                            )
                        })
                        .child(
                            Button::new(SharedString::from(format!("coord-rm-{ix}")), "Remove")
                                .size(ButtonSize::Xs)
                                .variant(ButtonVariant::Destructive)
                                .on_click(move |_, _, cx| {
                                    // Removing takes its groups from this
                                    // device, so it is confirmed first.
                                    st_rm.update(cx, |s, cx| {
                                        s.confirm_remove_coordinator = Some(pk_rm.clone());
                                        cx.notify();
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
                .title("How Coordinators Work")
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
                                    hushroom_core::cordn::links::parse_coordinator_target(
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
                                st.cordn_cmd(
                                    CordnCommand::AddCoordinator {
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

pub fn render_relays(store: &Entity<HushroomStore>, cx: &App) -> gpui::AnyElement {
    let p = cx.global::<HushroomPalette>().clone();
    let s = store.read(cx);

    let Some(ref snap) = s.app.state.cordn else {
        return Alert::default_variant()
            .title("Not Signed In")
            .description("Sign in to configure Discovery, Search, and Blossom media relays.")
            .into_any_element();
    };

    let discovery = snap.discovery_relays.clone();
    let search = snap.search_relays.clone();
    let blossom = snap.blossom_servers.clone();
    let health = snap.relay_health.clone();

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

        let card = Card::new()
            .density(CardDensity::Compact)
            .title(title.to_owned())
            .description(desc.to_owned());
        let card = if kind == 0 {
            let st_sync = store.clone();
            let st_pub = store.clone();
            card.header_action(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        Button::new("sync-nip65-btn", "Sync NIP-65")
                            .size(ButtonSize::Xs)
                            .variant(ButtonVariant::Secondary)
                            .icon(Lucide::Download)
                            .on_click(move |_, _, cx| {
                                st_sync.update(cx, |st, cx| {
                                    st.cordn_cmd(CordnCommand::SyncNip65Relays, cx);
                                });
                            }),
                    )
                    .child(
                        Button::new("publish-nip65-btn", "Publish NIP-65")
                            .size(ButtonSize::Xs)
                            .variant(ButtonVariant::Secondary)
                            .icon(Lucide::Upload)
                            .on_click(move |_, _, cx| {
                                st_pub.update(cx, |st, cx| {
                                    st.cordn_cmd(CordnCommand::PublishNip65Relays, cx);
                                });
                            }),
                    ),
            )
        } else {
            card
        };

        card.child(div().w_full().flex().flex_col().gap_1p5().children(
            items.iter().enumerate().map(|(ix, url)| {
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
                let remove = icon_btn(
                    SharedString::from(format!("rel-rm-{kind}-{ix}")),
                    Lucide::Trash2,
                    "Remove",
                    false,
                    Side::Left,
                    &p,
                    move |_, cx| {
                        st_rm.update(cx, |st, cx| {
                            st.cordn_cmd(
                                CordnCommand::SaveRelaySettings {
                                    discovery_relays: d_rm.clone(),
                                    search_relays: s_rm.clone(),
                                    blossom_servers: b_rm.clone(),
                                },
                                cx,
                            );
                        });
                    },
                );
                // Blossom servers are plain HTTPS: there is no
                // connection to say anything about.
                let health = (kind != 2).then(|| health_of(&health, url)).flatten();
                relay_row(
                    format!("rel-{kind}-{ix}"),
                    url,
                    health,
                    store,
                    &p,
                    Some(remove),
                )
            }),
        ))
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
                                st.cordn_cmd(
                                    CordnCommand::SaveRelaySettings {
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
                                .rounded(p.scaled_radius(rems(0.375)))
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
                                                        st.cordn_cmd(
                                                            CordnCommand::SaveCallServers {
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
                                                    st.cordn_cmd(
                                                        CordnCommand::SaveCallServers {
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
                                        st.cordn_cmd(
                                            CordnCommand::SaveCallServers {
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
                            s.cordn_cmd(CordnCommand::ResetRelaySettings, cx);
                        });
                    }),
            ),
        )
        .into_any_element()
}
