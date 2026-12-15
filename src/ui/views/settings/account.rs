//! Settings -> My Account: Nostr profile editor (`SaveProfile`), public key (`npub`),
//! private key reveal (`RevealSecretKey`), and encrypted Cordn JSON backup export.

use kit::icons::Lucide;
use kit::primitives::{ControlSize, Sizable};
use kit::text::Input;
use kit::ui::{
    Alert, Badge, BadgeVariant, Button, ButtonSize, ButtonVariant, Card, CardDensity,
    DescriptionList, DescriptionText, QrCode, Tag, Textarea, toast_error,
};
use gpui::{App, Entity, FontWeight, div, prelude::*, px};
use hushroom_core::chat::{InviteLinkStyle, CordnCommand};

use crate::ui::{
    store::HushroomStore,
    theme::HushroomPalette,
    views::{
        common::{
            SegmentedTab, copy_with_toast, pick_file_async, render_avatar, save_file_async,
            segmented_tabs,
        },
        settings::labeled_field,
    },
};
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
                                .rounded_md()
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
                                    .rounded_md()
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
                        )),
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
                        }),
                )
        })
        // Backup export card
        .child(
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
        // Backup import card: merge a backup into the live session. Unlike the
        // sign-in restore (which rebuilds the account from scratch), this keeps
        // the current identity and upserts coordinators, groups, and messages.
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
