//! Settings -> My Account: Nostr profile editor (`SaveProfile`), public key (`npub`),
//! private key reveal (`RevealSecretKey`), and encrypted Cordn JSON backup export.

use kit::icons::Lucide;
use kit::primitives::{ControlSize, Sizable};
use kit::text::Input;
use kit::ui::{
    Alert, Badge, BadgeVariant, Button, ButtonSize, ButtonVariant, Card, CardDensity,
    DescriptionList, DescriptionText, QrCode, Tag, Textarea, toast_error,
};
use gpui::{rems, App, Entity, FontWeight, div, prelude::*, px};
use hushroom_core::chat::{InviteLinkStyle, CordnCommand};

use crate::ui::{
    store::HushroomStore,
    theme::HushroomPalette,
    views::{
        common::{
            SegmentedTab, copy_with_toast, file_export_available, pick_file_async, render_avatar,
            save_file_async, segmented_tabs, short_id,
        },
        settings::{labeled_field, toggle_row},
    },
};
use hushroom_core::chat::MdHealth;
/// What the devices section says above its controls, as a heading and a
/// sentence: what linking cannot undo or protect (docs/multi-device.md).
const MULTI_DEVICE_NOTICE: (&str, &str) = (
    "Before you link another device",
    "A linked device cannot be removed again, short of moving to a new account, so link only devices you keep. Keep the pairing code private: it cannot read your groups, which also takes your account key, but whoever has it can stop your devices seeing each other's changes and see when they sync. If it leaks, make a new one. Do not use this account on a device with sync turned off; its changes leave your other devices behind.",
);

/// What the devices section says when another device's changes stopped
/// reaching this one (Cordn multi-device 11), as a heading and a sentence.
pub(crate) const SYNC_STOPPED_NOTICE: (&str, &str) = (
    "Sync with another device has stopped",
    "Another of your devices changed a group, and its changes did not reach this one. If you made a new pairing code on that device, paste it below. If you made one here, paste it on that device. If the account is in use somewhere with sync turned off, turn it on there.",
);

/// What the chat says, once, when sync is first found stopped; Settings
/// goes on saying [`SYNC_STOPPED_NOTICE`].
pub(crate) const SYNC_STOPPED_ONCE: &str = "Another of your devices changed a group, and its changes did not reach this one. If you made a new pairing code on that device, paste it here in Settings, under Linked Devices & Cordn Sync. If you made one here, paste it on that device. If the account is in use somewhere with sync turned off, turn it on there.";

/// The stop to show over the chat, if any: one the runtime has not had
/// shown yet, that this window has not just shown either, while Settings,
/// which says it already, is closed.
pub(crate) fn sync_stopped_to_show(
    unshown: Option<i64>,
    seen_here: Option<i64>,
    settings_open: bool,
) -> Option<i64> {
    unshown.filter(|at| !settings_open && seen_here != Some(*at))
}

/// What making a new pairing code does, asked before it is made.
pub(crate) const NEW_PAIRING_CODE_NOTICE: &str = "This makes a new pairing code and stops the old one working. Your other devices stop syncing with this one until you paste the new code on each of them. Do this if the code may have leaked.";

/// What unlinking this device does, asked before it is done.
pub(crate) const UNLINK_DEVICE_NOTICE: &str = "This stops syncing on this device and forgets the whole pairing it held: the sync key's address, its throwaway key and the document key. Turning sync on again starts a fresh pairing; it does not resume this one. Your other devices keep syncing with each other. If this device should sync again, paste a pairing code from one of them.";

/// What turning sync on does, said beside the button: it uses the pairing
/// this device had, or makes one, and is not how to join another device.
const TURN_ON_SYNC_NOTE: &str = "Turn On Sync uses the pairing this device had before, or makes a new pairing code if it had none. If another device or app of this account already syncs, paste its pairing code below instead.";

pub fn render(store: &Entity<HushroomStore>, cx: &mut App) -> gpui::AnyElement {
    let p = cx.global::<HushroomPalette>().clone();
    let (
        snap,
        account_avatar_url,
        d_in,
        n_in,
        a_in,
        av_in,
        nip_in,
        banner_in,
        exp_in,
        md_in,
        imp_path_in,
        imp_pass_in,
    ) = {
        let s = store.read(cx);
        let Some(ref snap) = s.app.state.cordn else {
            return Alert::default_variant()
                .title("Preview or Signed Out")
                .description("Sign in with a Nostr identity to manage your profile, keys, and backups.")
                .into_any_element();
        };
        (
            snap.clone(),
            s.app.state.account_avatar.clone(),
            s.profile_display_input.clone(),
            s.profile_name_input.clone(),
            s.profile_about_input.clone(),
            s.profile_avatar_input.clone(),
            s.profile_nip05_input.clone(),
            s.profile_banner_input.clone(),
            s.export_passphrase_input.clone(),
            s.md_conn_input.clone(),
            s.backup_path_input.clone(),
            s.backup_passphrase_input.clone(),
        )
    };

    let own_name = if !snap.own_display_name.is_empty() {
        snap.own_display_name.clone()
    } else if !snap.own_name.is_empty() {
        snap.own_name.clone()
    } else {
        "You".to_owned()
    };
    let npub = snap.npub.clone();
    let pubkey_hex = snap.pubkey_hex.clone();
    // The key is in the state only while the person asked to see it. This
    // copy lives as long as the frame that draws it.
    let revealed_nsec = store
        .read(cx)
        .app
        .state
        .revealed_secret_key
        .as_ref()
        .map(|key| key.expose().to_owned());
    let own_avatar = account_avatar_url
        .as_deref()
        .and_then(|u| {
            let s = store.read(cx);
            s.images.get_or_queue(u, &s.app.state.pictures)
        });

    let npub_copy = npub.clone();
    let npub_qr = npub.clone();
    let hex_copy = pubkey_hex.clone();
    let st_save_prof = store.clone();
    let st_md_enable = store.clone();
    let st_md_pair = store.clone();
    let st_md_sync = store.clone();
    let st_md_disable = store.clone();
    let st_md_rotate = store.clone();
    let st_md_dismiss = store.clone();
    let st_md_unlink = store.clone();
    let st_md_dev = store.clone();
    let st_md_health = store.clone();
    let st_md_debug = store.clone();
    let md_enabled = snap.multi_device_enabled;
    let md_stopped = snap.multi_device_stopped;
    // The pairing URI holds a private key, so it is in the state only while
    // the person asked to see it, as the secret key is.
    let md_conn_uri = store
        .read(cx)
        .app
        .state
        .revealed_pairing_uri
        .as_ref()
        .map(|uri| uri.expose().to_owned());
    let st_md_reveal = store.clone();
    let md_last_synced = snap.multi_device_last_synced;
    let live_folder_count = snap.folders.live_folders().len();

    let st_inv_style = store.clone();
    let st_reveal = store.clone();
    let st_export = store.clone();
    let is_revealed = revealed_nsec.is_some();

    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_4()
        // Profile card
        .child(
            Card::new()
                .density(CardDensity::Compact)
                .title("Public Nostr Profile")
                .description("Published as NIP-01 metadata (kind 0) across your configured discovery relays.")
                .header_action(render_avatar(own_avatar, &own_name, 42.0, None, None, p.raised, &p))
                .child(
                    div()
                        .w_full()
                        .grid()
                        .grid_cols(2)
                        .gap_3()
                        .child(labeled_field(
                            "Display Name",
                            Input::new("acct-disp").state(&d_in).placeholder("Alice"),
                            &p,
                        ))
                        .child(labeled_field(
                            "Username / Handle",
                            Input::new("acct-name").state(&n_in).placeholder("alice"),
                            &p,
                        ))
                        .child(labeled_field(
                            "Avatar Image URL",
                            Input::new("acct-av").state(&av_in).placeholder("https://..."),
                            &p,
                        ))
                        .child(labeled_field(
                            "NIP-05 Address",
                            Input::new("acct-nip").state(&nip_in).placeholder("alice@example.com"),
                            &p,
                        )),
                )
                .child(labeled_field(
                    "Banner Image URL",
                    Input::new("acct-banner")
                        .state(&banner_in)
                        .placeholder("https://..."),
                    &p,
                ))
                .child(labeled_field(
                    "About / Bio",
                    Textarea::new("acct-about")
                        .state(&a_in)
                        .rows(3)
                        .placeholder("Write a short bio..."),
                    &p,
                ))
                .footer(
                    Button::new("acct-save-prof", "Save Profile")
                        .icon(Lucide::Save)
                        .on_click(move |_, _, cx| {
                            st_save_prof.update(cx, |st, cx| {
                                let display_name =
                                    st.profile_display_input.read(cx).content.trim().to_owned();
                                let name = st.profile_name_input.read(cx).content.trim().to_owned();
                                let about = st.profile_about_input.read(cx).content.trim().to_owned();
                                let av = st.profile_avatar_input.read(cx).content.trim().to_owned();
                                let nip = st.profile_nip05_input.read(cx).content.trim().to_owned();
                                let banner =
                                    st.profile_banner_input.read(cx).content.trim().to_owned();
                                st.cordn_cmd(
                                    CordnCommand::SaveProfile {
                                        display_name,
                                        name,
                                        about,
                                        picture: (!av.is_empty()).then_some(av),
                                        nip05: (!nip.is_empty()).then_some(nip),
                                        banner: (!banner.is_empty()).then_some(banner),
                                    },
                                    cx,
                                );
                            });
                        }),
                ),
        )
        // Keys card (NIP-19 npub / nsec + scannable QR + DescriptionList)
        .child(
            Card::new()
                .density(CardDensity::Compact)
                .title("NIP-19 Identity Keys & QR")
                .description("Share your npub with contacts. Never share your nsec secret key with anyone.")
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .when(!npub_qr.is_empty(), |d| {
                            d.child(
                                div()
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .child(QrCode::new(npub_qr.clone()).size(120.0))
                                    .child(
                                        div().flex_1().min_w_0().child(
                                            DescriptionList::vertical()
                                                .bordered(true)
                                                .with_control_size(ControlSize::Xs)
                                                .item(
                                                    "MLS Cipher Suite",
                                                    DescriptionText::element(
                                                        Tag::success("MLS RFC 9420 + NIP-44v2")
                                                            .pill(true),
                                                    ),
                                                    1,
                                                )
                                                .item("Public Key (npub1)", npub_qr, 1),
                                        ),
                                    ),
                            )
                        })
                        .child(
                            div()
                                .w_full()
                                .p_2p5()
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
                                        .child(
                                            div()
                                                .text_size(px(10.5))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(p.muted)
                                                .child("PUBLIC KEY (npub)"),
                                        )
                                        .child(div().text_xs().text_color(p.text).truncate().child(npub)),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            Button::new("acct-copy-npub", "Copy npub")
                                                .size(ButtonSize::Xs)
                                                .variant(ButtonVariant::Secondary)
                                                .icon(Lucide::Copy)
                                                .on_click(move |_, _, cx| {
                                                    copy_with_toast("npub", npub_copy.clone(), cx);
                                                }),
                                        )
                                        .child(
                                            Button::new("acct-copy-hex", "Copy Hex")
                                                .size(ButtonSize::Xs)
                                                .variant(ButtonVariant::Ghost)
                                                .on_click(move |_, _, cx| {
                                                    copy_with_toast("hex pubkey", hex_copy.clone(), cx);
                                                }),
                                        ),
                                ),
                        )
                        .child(if snap.is_remote_signer {
                            let relay_summary = if snap.nip46_relays.is_empty() {
                                "external bunker".to_owned()
                            } else {
                                snap.nip46_relays.join(", ")
                            };
                            div()
                                .w_full()
                                .p_2p5()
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
                                                .flex()
                                                .items_center()
                                                .gap_1p5()
                                                .child(
                                                    div()
                                                        .text_size(px(10.5))
                                                        .font_weight(FontWeight::BOLD)
                                                        .text_color(p.accent)
                                                        .child("REMOTE SIGNER (NIP-46)"),
                                                )
                                                .child(
                                                    Badge::new("Connected")
                                                        .variant(BadgeVariant::Active),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(p.muted)
                                                .truncate()
                                                .child(format!(
                                                    "Signing delegated to bunker ({relay_summary}). Private key is not stored on this device."
                                                )),
                                        ),
                                )
                                .into_any_element()
                        } else {
                            div()
                                .w_full()
                                .p_2p5()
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
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_1p5()
                                                .child(
                                                    div()
                                                        .text_size(px(10.5))
                                                        .font_weight(FontWeight::BOLD)
                                                        .text_color(p.danger)
                                                        .child("SECRET KEY (nsec)"),
                                                )
                                                .child(Badge::new("Sensitive").variant(BadgeVariant::Destructive)),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(if is_revealed { p.text } else { p.muted })
                                                .truncate()
                                                .child(
                                                    revealed_nsec
                                                        .clone()
                                                        .unwrap_or_else(|| "••••••••••••••••••••••••••••••••".to_owned()),
                                                ),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            Button::new(
                                                "acct-reveal-nsec",
                                                if is_revealed { "Hide" } else { "Reveal" },
                                            )
                                            .size(ButtonSize::Xs)
                                            .variant(ButtonVariant::Secondary)
                                            .icon(if is_revealed { Lucide::EyeOff } else { Lucide::Eye })
                                            .on_click(move |_, _, cx| {
                                                st_reveal.update(cx, |s, cx| {
                                                    s.cordn_cmd(
                                                        CordnCommand::RevealSecretKey {
                                                            reveal: !is_revealed,
                                                        },
                                                        cx,
                                                    );
                                                });
                                            }),
                                        )
                                        .when_some(revealed_nsec, |d, sec| {
                                            d.child(
                                                Button::new("acct-copy-nsec", "Copy")
                                                    .size(ButtonSize::Xs)
                                                    .variant(ButtonVariant::Destructive)
                                                    .icon(Lucide::Copy)
                                                    .on_click(move |_, _, cx| {
                                                        copy_with_toast("nsec secret key", sec.clone(), cx);
                                                    }),
                                            )
                                        }),
                                )
                                .into_any_element()
                        }),
                ),
        )
        // Invite link presentation style
        .child(
            Card::new()
                .density(CardDensity::Compact)
                .title("Invite Links")
                .description("How copied group invite links are presented. The cordn1 payload is identical either way; web links open in the hosted web app, the raw code suits pasting into clients directly. A coordinator's link is copied the same way, as its nprofile when raw.")
                .child({
                    let style = store.read(cx).layout.invite_link_style;
                    let custom_input = store.read(cx).invite_custom_origin_input.clone();
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(segmented_tabs(
                        "invite-link-style-tabs",
                        vec![
                            SegmentedTab::new("inv-raw", "Raw cordn1", style == InviteLinkStyle::Raw),
                            SegmentedTab::new("inv-cordn", "cordn.net", style == InviteLinkStyle::CordnWeb),
                            SegmentedTab::new("inv-hush", "hush.hivetalk.org", style == InviteLinkStyle::HiveTalk),
                            SegmentedTab::new("inv-custom", "Custom", style == InviteLinkStyle::Custom),
                        ],
                        &p,
                        move |idx, _window, cx| {
                            st_inv_style.update(cx, |st, cx| {
                                if let Some(choice) = InviteLinkStyle::ALL.get(idx).copied() {
                                    st.layout.invite_link_style = choice;
                                    st.schedule_save_layout(cx);
                                }
                            });
                        },
                        ))
                        .when(style == InviteLinkStyle::Custom, |d| {
                            d.child(labeled_field(
                                "Custom Web Origin",
                                Input::new("invite-custom-origin")
                                    .state(&custom_input),
                                &p,
                            ))
                        })
                }),
        )
        // Linked devices and Cordn sync: folders and read marks
        .child({
            let md_status = if md_enabled {
                let synced_lbl = md_last_synced
                    .filter(|ts| *ts > 0)
                    .and_then(|ts| u64::try_from(ts).ok())
                    .map(|ts| {
                        format!(
                            " · synced {}, {}",
                            hushroom_core::clock::day(ts),
                            hushroom_core::clock::time(ts)
                        )
                    })
                    .unwrap_or_default();
                format!("Active · {live_folder_count} folders{synced_lbl}")
            } else {
                "Off".to_owned()
            };
            Card::new()
                .density(CardDensity::Compact)
                .title("Linked Devices & Cordn Sync")
                .description("Share your groups, new messages, categories and unread marks between your devices and with cordn.net, end-to-end encrypted.")
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_2p5()
                        // What pairing does not do, said where it is offered:
                        // groups are not shared between devices yet
                        // (docs/multi-device.md).
                        .child(
                            div()
                                .w_full()
                                .p_2p5()
                                .rounded(p.scaled_radius(rems(0.375)))
                                .border_1()
                                .border_color(p.danger)
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(p.text)
                                        .child(MULTI_DEVICE_NOTICE.0),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.secondary)
                                        .child(MULTI_DEVICE_NOTICE.1),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    Badge::new(if md_enabled { "Enabled" } else { "Disabled" }).variant(
                                        if md_enabled {
                                            BadgeVariant::Default
                                        } else {
                                            BadgeVariant::Secondary
                                        },
                                    ),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.secondary)
                                        .child(md_status),
                                ),
                        )
                        .when(md_enabled && md_stopped, |d| {
                            d.child(
                                div()
                                    .w_full()
                                    .p_2p5()
                                    .rounded(p.scaled_radius(rems(0.375)))
                                    .border_1()
                                    .border_color(p.danger)
                                    .flex()
                                    .items_start()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(p.text)
                                                    .child(SYNC_STOPPED_NOTICE.0),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(p.secondary)
                                                    .child(SYNC_STOPPED_NOTICE.1),
                                            ),
                                    )
                                    .child(
                                        Button::new("acct-md-stopped-dismiss", "Dismiss")
                                            .size(ButtonSize::Xs)
                                            .variant(ButtonVariant::Ghost)
                                            .on_click(move |_, _, cx| {
                                                st_md_dismiss.update(cx, |s, cx| {
                                                    s.cordn_cmd(
                                                        CordnCommand::DismissSyncStopped,
                                                        cx,
                                                    );
                                                });
                                            }),
                                    ),
                            )
                        })
                        .when(!md_enabled, |d| {
                            d.child(
                                div()
                                    .text_xs()
                                    .text_color(p.muted)
                                    .child(TURN_ON_SYNC_NOTE),
                            )
                        })
                        .when(md_enabled, |d| {
                            let shown = md_conn_uri.is_some();
                            d.child(
                                div()
                                    .p_2p5()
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
                                            .text_xs()
                                            .text_color(if shown { p.text } else { p.muted })
                                            .truncate()
                                            .child(md_conn_uri.clone().unwrap_or_else(|| {
                                                "Pairing code hidden: it holds a private key."
                                                    .to_owned()
                                            })),
                                    )
                                    .child(
                                        Button::new(
                                            "acct-md-reveal-uri",
                                            if shown { "Hide" } else { "Show Pairing Code" },
                                        )
                                        .size(ButtonSize::Xs)
                                        .variant(ButtonVariant::Secondary)
                                        .icon(if shown { Lucide::EyeOff } else { Lucide::Eye })
                                        .on_click(move |_, _, cx| {
                                            st_md_reveal.update(cx, |s, cx| {
                                                s.cordn_cmd(
                                                    CordnCommand::RevealPairingUri {
                                                        reveal: !shown,
                                                    },
                                                    cx,
                                                );
                                            });
                                        }),
                                    )
                                    .when_some(md_conn_uri.clone(), |d, uri| {
                                        d.child(
                                            Button::new("acct-md-copy-uri", "Copy Pairing Code")
                                                .size(ButtonSize::Xs)
                                                .variant(ButtonVariant::Secondary)
                                                .icon(Lucide::Copy)
                                                .on_click(move |_, _, cx| {
                                                    copy_with_toast(
                                                        "pairing code",
                                                        uri.clone(),
                                                        cx,
                                                    );
                                                }),
                                        )
                                    }),
                            )
                        })
                        .child(labeled_field(
                            "Pair With Existing Device",
                            Input::new("acct-md-conn-in")
                                .state(&md_in)
                                .placeholder("Paste the pairing code from another Hushroom device"),
                            &p,
                        ))
                        .child(toggle_row(
                            "acct-md-dev-mode",
                            "Developer Mode",
                            "Show what this device reads and writes for sync, and check its relays and document servers, when troubleshooting.",
                            snap.multi_device_dev_mode,
                            &p,
                            move |on, _, cx| {
                                st_md_dev.update(cx, |s, cx| {
                                    s.cordn_cmd(CordnCommand::SetMdDevMode { on }, cx);
                                });
                            },
                        ))
                        .when(snap.multi_device_dev_mode, |d| {
                            d.child(md_dev_panel(
                                &snap,
                                &p,
                                st_md_health.clone(),
                                st_md_debug.clone(),
                            ))
                        }),
                )
                .footer(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .when(!md_enabled, |d| {
                            d.child(
                                Button::new("acct-md-enable", "Turn On Sync")
                                    .size(ButtonSize::Sm)
                                    .icon(Lucide::Shield)
                                    .on_click(move |_, _, cx| {
                                        st_md_enable.update(cx, |s, cx| {
                                            s.cordn_cmd(CordnCommand::EnableMultiDevice, cx);
                                        });
                                    }),
                            )
                        })
                        .child(
                            Button::new("acct-md-pair", "Pair")
                                .size(ButtonSize::Sm)
                                .variant(ButtonVariant::Secondary)
                                .icon(Lucide::Link)
                                .on_click(move |_, _, cx| {
                                    st_md_pair.update(cx, |s, cx| {
                                        let uri = s.md_conn_input.read(cx).content.trim().to_owned();
                                        if !uri.is_empty() {
                                            s.cordn_cmd(
                                                CordnCommand::PairMultiDevice {
                                                    connection_string: uri,
                                                },
                                                cx,
                                            );
                                            s.md_conn_input.update(cx, |i, cx| {
                                                i.set_content(String::new(), cx);
                                            });
                                        }
                                    });
                                }),
                        )
                        .when(md_enabled, |d| {
                            d.child(
                                Button::new("acct-md-sync-now", "Sync Categories & Unreads")
                                    .size(ButtonSize::Sm)
                                    .variant(ButtonVariant::Secondary)
                                    .icon(Lucide::RefreshCw)
                                    .on_click(move |_, _, cx| {
                                        st_md_sync.update(cx, |s, cx| {
                                            s.cordn_cmd(CordnCommand::SyncFoldersNow, cx);
                                        });
                                    }),
                            )
                            .child(
                                Button::new("acct-md-rotate", "Make New Pairing Code")
                                    .size(ButtonSize::Sm)
                                    .variant(ButtonVariant::Secondary)
                                    .icon(Lucide::Key)
                                    .on_click(move |_, _, cx| {
                                        // It stops the other devices
                                        // syncing until each is given the
                                        // new code, so it is asked first.
                                        st_md_rotate.update(cx, |s, cx| {
                                            s.confirm_new_pairing_code = true;
                                            cx.notify();
                                        });
                                    }),
                            )
                            .child(
                                Button::new("acct-md-disable", "Disable Sync")
                                    .size(ButtonSize::Sm)
                                    .variant(ButtonVariant::Ghost)
                                    .icon(Lucide::X)
                                    .on_click(move |_, _, cx| {
                                        st_md_disable.update(cx, |s, cx| {
                                            s.cordn_cmd(CordnCommand::DisableMultiDevice, cx);
                                        });
                                    }),
                            )
                        })
                        // A pairing that is off can still be let go, which is
                        // how a link made by mistake is taken back.
                        .when(snap.multi_device_configured, |d| {
                            d.child(
                                Button::new("acct-md-unlink", "Unlink This Device")
                                    .size(ButtonSize::Sm)
                                    .variant(ButtonVariant::Ghost)
                                    .icon(Lucide::Trash)
                                    .on_click(move |_, _, cx| {
                                        st_md_unlink.update(cx, |s, cx| {
                                            s.confirm_unlink_device = true;
                                            cx.notify();
                                        });
                                    }),
                            )
                        }),
                )
        })
        // Backup export card
        .when(file_export_available(), |d| {
            d.child(
            Card::new()
                .density(CardDensity::Compact)
                .title("Export Cordn Backup")
                .description("Save a JSON snapshot of your identity, groups and messages, encrypted with a passphrase.")
                .child(labeled_field(
                    "Backup Passphrase",
                    Input::new("acct-export-pass")
                        .state(&exp_in)
                        .password(true)
                        .placeholder("Passphrase for this backup"),
                    &p,
                ))
                .child(
                    div()
                        .text_xs()
                        .text_color(p.muted)
                        .child("Without a passphrase the file is not encrypted and holds your secret key as plain text: anyone who gets the file has your account."),
                )
                .footer(
                    Button::new("acct-export-btn", "Export Backup File...")
                        .icon(Lucide::Download)
                        .variant(ButtonVariant::Secondary)
                        .on_click(move |_, _, cx| {
                            let ts = chrono::Local::now().format("%Y%m%d-%H%M%S");
                            save_file_async(
                                "Export Cordn Backup",
                                format!("hushroom-cordn-backup-{ts}.json"),
                                &st_export,
                                cx,
                                |path, st, cx| {
                                    let pass = st
                                        .export_passphrase_input
                                        .read(cx)
                                        .content
                                        .trim()
                                        .to_owned();
                                    st.cordn_cmd(
                                        CordnCommand::ExportBackup {
                                            passphrase: (!pass.is_empty()).then_some(pass),
                                            include_messages: true,
                                            path,
                                        },
                                        cx,
                                    );
                                },
                            );
                        }),
                ),
            )
        })
        // Backup import card: merge a backup into the live session, keeping
        // the current identity while upserting coordinators, groups, and
        // messages.
        .child(
            Card::new()
                .density(CardDensity::Compact)
                .title("Import Cordn Backup")
                .description("Merge groups and messages from a Cordn JSON backup into this account. The backup must belong to this identity; already-present messages are skipped.")
                .child(
                    Alert::default_variant()
                        .title("Multi-Device Notice")
                        .description("Importing a backup from another device brings in its past messages and groups once. It does not link the devices: to keep them in step, pair them under Linked Devices & Cordn Sync, and use a backup for messages from before pairing."),
                )
                .child(labeled_field(
                    "Backup File (.json)",
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .gap_2()
                        .child(
                            div().flex_1().min_w_0().child(
                                Input::new("acct-import-path")
                                    .state(&imp_path_in)
                                    .placeholder("Path to backup .json"),
                            ),
                        )
                        .child({
                            let st_browse = store.clone();
                            Button::new("acct-import-browse", "Browse")
                                .size(ButtonSize::Sm)
                                .variant(ButtonVariant::Secondary)
                                .icon(Lucide::Folder)
                                .on_click(move |_, _, cx| {
                                    pick_file_async(
                                        "Select Cordn Backup JSON",
                                        &st_browse,
                                        cx,
                                        |path, st, cx| {
                                            let p_str = path.to_string_lossy().into_owned();
                                            st.backup_path_input.update(cx, |inp, cx| {
                                                inp.set_content(p_str, cx);
                                            });
                                        },
                                    );
                                })
                        }),
                    &p,
                ))
                .child(labeled_field(
                    "Backup Passphrase (if encrypted)",
                    Input::new("acct-import-pass")
                        .state(&imp_pass_in)
                        .password(true)
                        .placeholder("Leave blank if unencrypted"),
                    &p,
                ))
                .footer({
                    let st_import = store.clone();
                    Button::new("acct-import-btn", "Import Backup")
                        .icon(Lucide::Upload)
                        .variant(ButtonVariant::Secondary)
                        .on_click(move |_, _, cx| {
                            let (path_str, pass) = {
                                let st = st_import.read(cx);
                                (
                                    st.backup_path_input.read(cx).content.trim().to_owned(),
                                    st.backup_passphrase_input
                                        .read(cx)
                                        .content
                                        .trim()
                                        .to_owned(),
                                )
                            };
                            if path_str.is_empty() {
                                toast_error("Select a backup file first", None::<&str>, cx);
                                return;
                            }
                            match std::fs::read_to_string(&path_str) {
                                Ok(backup_json) => {
                                    st_import.update(cx, |st, cx| {
                                        st.cordn_cmd(
                                            CordnCommand::ImportBackup {
                                                backup_json,
                                                passphrase: (!pass.is_empty()).then_some(pass),
                                            },
                                            cx,
                                        );
                                    });
                                }
                                Err(e) => {
                                    toast_error(
                                        "Couldn't read backup file",
                                        Some(format!("{e}")),
                                        cx,
                                    );
                                }
                            }
                        })
                }),
        )
        .into_any_element()
}

/// A label/value row inside the dev-mode panel.
fn dev_row(label: &str, value: impl Into<gpui::SharedString>, p: &HushroomPalette) -> gpui::Div {
    div()
        .w_full()
        .min_w_0()
        .flex()
        .items_start()
        .gap_3()
        .child(
            div()
                .w(px(110.0))
                .flex_shrink_0()
                .text_xs()
                .text_color(p.muted)
                .child(label.to_owned()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_xs()
                .text_color(p.text)
                .child(value.into()),
        )
}

/// A small heading over a dev-mode section.
fn dev_heading(title: &str, p: &HushroomPalette) -> gpui::Div {
    div()
        .text_xs()
        .font_weight(FontWeight::BOLD)
        .text_color(p.secondary)
        .child(title.to_owned())
}

/// The dev-mode panel: what this device reads and writes for sync, its
/// tip-read history, and the relay and document-server probes of the
/// health check.
fn md_dev_panel(
    snap: &hushroom_core::chat::CordnSnapshot,
    p: &HushroomPalette,
    st_health: Entity<HushroomStore>,
    st_debug: Entity<HushroomStore>,
) -> gpui::AnyElement {
    let dev = snap.multi_device_dev.clone().unwrap_or_default();
    let empty = dev.d_tag.is_empty() && dev.eph_pubkey.is_none();
    div()
        .w_full()
        .min_w_0()
        .p_2p5()
        .rounded(p.scaled_radius(rems(0.375)))
        .bg(p.sunken)
        .border_1()
        .border_color(p.line)
        .flex()
        .flex_col()
        .gap_2()
        .when(empty, |d| {
            d.child(
                div()
                    .text_xs()
                    .text_color(p.muted)
                    .child("No sync key is set up on this device: turn sync on or pair first."),
            )
        })
        .when(!empty, |d| {
            d.child(dev_heading("This Device", p))
                .child(dev_row(
                    "Tip key",
                    dev.eph_pubkey
                        .as_deref()
                        .map(short_id)
                        .unwrap_or_else(|| "—".to_owned()),
                    p,
                ))
                .child(dev_row(
                    "Tip address",
                    if dev.d_tag.is_empty() {
                        "—".to_owned()
                    } else {
                        short_id(&dev.d_tag)
                    },
                    p,
                ))
                .child(dev_row(
                    "Sealing",
                    if dev.owner_sealed {
                        "account key only (no document key)"
                    } else {
                        "document key"
                    },
                    p,
                ))
                .child(dev_row(
                    "Last synced",
                    dev.last_synced_at
                        .filter(|ts| *ts > 0)
                        .and_then(|ts| u64::try_from(ts).ok())
                        .map(|ts| {
                            format!(
                                "{}, {}",
                                hushroom_core::clock::day(ts),
                                hushroom_core::clock::time(ts)
                            )
                        })
                        .unwrap_or_else(|| "never".to_owned()),
                    p,
                ))
                .child(dev_row(
                    "Tip relays",
                    if dev.relays.is_empty() {
                        "the live relay set".to_owned()
                    } else {
                        dev.relays.join("\n")
                    },
                    p,
                ))
                .child(dev_row(
                    "Doc servers",
                    if dev.servers.is_empty() {
                        "the account's Blossom servers".to_owned()
                    } else {
                        dev.servers.join("\n")
                    },
                    p,
                ))
                .child(dev_row("Old tip keys", dev.retired_keys.to_string(), p))
                .child(dev_heading("Taken In So Far", p))
                .child(dev_row("Group documents", dev.docs_taken_in.to_string(), p))
                .child(dev_row("Removed", dev.docs_removed.to_string(), p))
                .child(dev_row(
                    "Meta document",
                    dev.meta_address
                        .as_deref()
                        .map(short_id)
                        .unwrap_or_else(|| "none".to_owned()),
                    p,
                ))
                .child(dev_row(
                    "Owed republish",
                    dev.outbox_commit_points.to_string(),
                    p,
                ))
                .child(dev_row(
                    "Uploads tracked",
                    dev.uploads_tracked.to_string(),
                    p,
                ))
                .when(!dev.held_groups.is_empty(), |d| {
                    d.child(dev_row(
                        "Held groups",
                        dev.held_groups
                            .iter()
                            .map(|g| short_id(g))
                            .collect::<Vec<_>>()
                            .join("\n"),
                        p,
                    ))
                })
        })
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    Button::new(
                        "acct-md-health",
                        if snap.md_health_running {
                            "Checking…"
                        } else {
                            "Check Health"
                        },
                    )
                    .size(ButtonSize::Xs)
                    .variant(ButtonVariant::Secondary)
                    .icon(Lucide::Activity)
                    .disabled(snap.md_health_running)
                    .on_click(move |_, _, cx| {
                        st_health.update(cx, |s, cx| {
                            s.cordn_cmd(CordnCommand::CheckMdHealth, cx);
                        });
                    }),
                )
                .child(
                    Button::new("acct-md-debug-copy", "Copy Debug Info")
                        .size(ButtonSize::Xs)
                        .variant(ButtonVariant::Ghost)
                        .icon(Lucide::Copy)
                        .on_click(move |_, _, cx| {
                            st_debug.update(cx, |s, cx| {
                                if let Some(snap) = s.app.state.cordn.as_ref() {
                                    copy_with_toast("debug info", md_debug_text(snap), cx);
                                }
                            });
                        }),
                ),
        )
        .when_some(snap.md_health.as_ref(), |d, result| match result {
            Err(e) => d.child(
                div()
                    .text_xs()
                    .text_color(p.danger)
                    .child(format!("Health check: {e}")),
            ),
            Ok(health) => d.child(md_health_block(health, p)),
        })
        .when(!dev.tip_history.is_empty(), |d| {
            d.child(dev_heading("Tip Reads", p)).children(
                dev.tip_history.iter().map(|obs| {
                    let when = u64::try_from(obs.seen_ms / 1000)
                        .map(|ts| {
                            format!(
                                "{}, {}",
                                hushroom_core::clock::day(ts),
                                hushroom_core::clock::time(ts)
                            )
                        })
                        .unwrap_or_else(|_| obs.seen_ms.to_string());
                    let what = if obs.event_id.is_empty() {
                        if obs.answered > 0 {
                            "no tip".to_owned()
                        } else {
                            format!("{} relays silent", obs.answered)
                        }
                    } else if obs.opened {
                        format!(
                            "{} · {} docs{}",
                            short_id(&obs.event_id),
                            obs.groups,
                            if obs.meta { " + meta" } else { "" }
                        )
                    } else {
                        format!("{} · not this account's", short_id(&obs.event_id))
                    };
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.muted)
                                .flex_shrink_0()
                                .child(when),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .text_color(p.text)
                                .truncate()
                                .child(what),
                        )
                }),
            )
        })
        .into_any_element()
}

/// The health check's answers: the tip on each relay, then each document
/// address on each server.
fn md_health_block(health: &MdHealth, p: &HushroomPalette) -> gpui::Div {
    let coherent = health
        .relays
        .iter()
        .filter_map(|r| r.event_id.as_deref())
        .collect::<std::collections::BTreeSet<_>>()
        .len();
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_1p5()
        .child(dev_heading("Health Check", p))
        .children(health.relays.iter().map(|r| {
            let (mark, color) = if r.event_id.is_some() {
                ("✓", p.live)
            } else if r.answered {
                ("·", p.secondary)
            } else {
                ("✗", p.danger)
            };
            div()
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .gap_2()
                .child(div().text_xs().text_color(color).child(mark))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .text_color(p.text)
                        .truncate()
                        .child(r.relay.clone()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(p.muted)
                        .flex_shrink_0()
                        .child(match (&r.event_id, r.created_at) {
                            (Some(id), Some(at)) => format!(
                                "{} @ {}",
                                short_id(id),
                                u64::try_from(at)
                                    .map(|ts| hushroom_core::clock::time(ts).to_string())
                                    .unwrap_or_else(|_| at.to_string())
                            ),
                            (Some(id), None) => short_id(id),
                            _ if r.answered => "no tip".to_owned(),
                            _ => "no answer".to_owned(),
                        }),
                )
        }))
        .when_some(health.tip.as_ref(), |d, tip| {
            d.child(
                div()
                    .text_xs()
                    .text_color(if coherent > 1 { p.danger } else { p.muted })
                    .child(if coherent > 1 {
                        format!(
                            "The relays do not agree: {coherent} different tips are out."
                        )
                    } else {
                        format!(
                            "Tip {}: {} group documents{} · {} servers.",
                            short_id(&tip.event_id),
                            tip.groups.len(),
                            if tip.meta.is_some() { " + meta" } else { "" },
                            tip.servers.len()
                        )
                    }),
            )
        })
        .when(!health.blobs.is_empty(), |d| {
            d.child(dev_heading("Documents", p))
                .children(health.blobs.iter().map(|b| {
                    let ok = b.status.is_some_and(|s| (200..300).contains(&s));
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .text_color(if ok { p.live } else { p.danger })
                                .child(if ok { "✓" } else { "✗" }),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.text)
                                .truncate()
                                .flex_shrink_0()
                                .w(px(150.0))
                                .child(short_id(&b.address)),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.muted)
                                .truncate()
                                .flex_shrink_0()
                                .w(px(80.0))
                                .child(b.gid.as_deref().map(short_id).unwrap_or_else(|| {
                                    "meta".to_owned()
                                })),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .text_color(p.muted)
                                .truncate()
                                .child(b.server.clone()),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.muted)
                                .flex_shrink_0()
                                .child(match (b.status, b.size) {
                                    (Some(s), Some(n)) => format!("{s} · {} B", n),
                                    (Some(s), None) => s.to_string(),
                                    _ => b
                                        .error
                                        .clone()
                                        .unwrap_or_else(|| "unreachable".to_owned()),
                                }),
                        )
                }))
        })
}

/// The debug report `Copy Debug Info` puts on the clipboard: the device's
/// sync setup and the last health check's answers, as plain text.
fn md_debug_text(snap: &hushroom_core::chat::CordnSnapshot) -> String {
    let dev = snap.multi_device_dev.clone().unwrap_or_default();
    let mut out = String::from("Hushroom multi-device debug info\n");
    out.push_str(&format!(
        "enabled={} configured={} stopped={}\n",
        snap.multi_device_enabled, snap.multi_device_configured, snap.multi_device_stopped
    ));
    out.push_str(&format!(
        "tip_key={} tip_address={} sealing={} last_synced={:?}\n",
        dev.eph_pubkey.as_deref().unwrap_or("none"),
        if dev.d_tag.is_empty() { "none" } else { &dev.d_tag },
        if dev.owner_sealed { "owner" } else { "dek" },
        dev.last_synced_at
    ));
    out.push_str(&format!(
        "tip_relays={:?}\ndoc_servers={:?}\n",
        dev.relays, dev.servers
    ));
    out.push_str(&format!(
        "docs_in={} removed={} meta={} outbox={} uploads={} held={:?} old_keys={}\n",
        dev.docs_taken_in,
        dev.docs_removed,
        dev.meta_address.as_deref().unwrap_or("none"),
        dev.outbox_commit_points,
        dev.uploads_tracked,
        dev.held_groups,
        dev.retired_keys
    ));
    if !dev.tip_history.is_empty() {
        out.push_str("tip reads (newest first):\n");
        for obs in &dev.tip_history {
            out.push_str(&format!(
                "  {} event={} tip_at={:?} docs={} meta={} opened={} answered={}\n",
                obs.seen_ms, obs.event_id, obs.tip_created_at, obs.groups, obs.meta,
                obs.opened, obs.answered
            ));
        }
    }
    if let Some(result) = &snap.md_health {
        match result {
            Err(e) => out.push_str(&format!("health check failed: {e}\n")),
            Ok(health) => {
                out.push_str("health check:\n");
                for r in &health.relays {
                    out.push_str(&format!(
                        "  relay {} answered={} event={} at={:?}\n",
                        r.relay,
                        r.answered,
                        r.event_id.as_deref().unwrap_or("none"),
                        r.created_at
                    ));
                }
                if let Some(tip) = &health.tip {
                    out.push_str(&format!(
                        "  tip {} at={} docs={} meta={:?} servers={:?} dek={}\n",
                        tip.event_id,
                        tip.created_at,
                        tip.groups.len(),
                        tip.meta,
                        tip.servers,
                        tip.has_document_key
                    ));
                }
                for b in &health.blobs {
                    out.push_str(&format!(
                        "  doc {} {} on {} status={:?} size={:?} err={:?}\n",
                        b.address,
                        b.gid.as_deref().unwrap_or("meta"),
                        b.server,
                        b.status,
                        b.size,
                        b.error
                    ));
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::sync_stopped_to_show;

    #[test]
    fn a_sync_stop_is_shown_over_the_chat_once() {
        // Nothing stopped, or the runtime noted it shown.
        assert_eq!(sync_stopped_to_show(None, None, false), None);
        // A stop not yet shown, with Settings closed.
        assert_eq!(sync_stopped_to_show(Some(5), None, false), Some(5));
        // Settings says it already.
        assert_eq!(sync_stopped_to_show(Some(5), None, true), None);
        // Answered here, before the runtime has noted it.
        assert_eq!(sync_stopped_to_show(Some(5), Some(5), false), None);
        // Another stop, after that one went.
        assert_eq!(sync_stopped_to_show(Some(9), Some(5), false), Some(9));
    }
}
