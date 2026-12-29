//! Cordn onboarding & sign-in view modeled after Anthos Handbook's
//! `routes/blocks/auth_blocks.rs` (`login-04` split-column enterprise card).

use kit::base::{StateStyle, resolve_viewport};
use kit::core::{ActiveTheme, StyledExt};
use kit::icons::{Icon, Lucide};
use kit::primitives::{ControlSize, Sizable};
use kit::scroll::SmoothScrollViewport;
use kit::text::Input;
use kit::ui::{
    Alert, Badge, BadgeVariant, Button, ButtonSize, ButtonVariant, DescriptionList,
    DescriptionText, InputGroup, InputGroupButton, InputGroupIcon, Label, Pressable, QrCode,
    Separator, Tag, toast_error,
};
use gpui::{App, Entity, FontWeight, Role, SharedString, Window, div, prelude::*, px, svg};
use hushroom_core::{
    application::Action,
    chat::{self, CordnStart},
};

use crate::ui::{
    store::{SettingsSection, SignInTab, HushroomStore},
    theme::HushroomPalette,
    views::common::{SegmentedTab, attach_tooltip, copy_with_toast, pick_file_async, segmented_tabs},
};

pub fn render_sign_in(
    store: &Entity<HushroomStore>,
    window: &Window,
    cx: &App,
) -> gpui::AnyElement {
    let s = store.read(cx);
    let p = cx.global::<HushroomPalette>().clone();
    let theme = cx.theme().clone();
    let vp = resolve_viewport(window, cx);
    let show_split_panel = vp.width_px >= 780.0;

    let tab = s.sign_in_tab;
    let accounts = s.saved_accounts();
    let picker = !accounts.is_empty() && !s.sign_in_adding_account;
    // Asked even with the picker showing, so pictures of accounts set
    // aside or with avatars off are let go.
    s.prune_saved_account_pictures(&accounts);
    let error = s.sign_in_error.clone().or_else(|| s.app.state.notice.clone());
    let reveal_secret = s.reveal_secret_key;
    let display_input = s.display_name_input.clone();
    let secret_input = s.secret_key_input.clone();
    let bunker_input = s.bunker_uri_input.clone();
    let connect_uri = s.nip46_connect_uri.clone();
    let connect_status = s.nip46_connect_status.clone();
    let backup_path_input = s.backup_path_input.clone();
    let backup_pass_input = s.backup_passphrase_input.clone();
    let backup_secret_input = s.backup_secret_input.clone();

    let store_preview = store.clone();
    let store_appear = store.clone();
    let store_tab = store.clone();
    let store_create = store.clone();
    let store_secret = store.clone();
    let store_bunker = store.clone();
    let store_toggle_reveal = store.clone();
    let store_pick_backup = store.clone();
    let store_restore_file = store.clone();

    let tab_body: gpui::AnyElement = match tab {
        SignInTab::NewIdentity => div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_3p5()
            .child(
                div()
                    .text_xs()
                    .line_height(px(18.0))
                    .text_color(theme.muted_foreground)
                    .child("Provision a fresh Nostr keypair + MLS key package locally on this device. Your private key never leaves your machine."),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(Label::new("Display Name"))
                    .child(
                        InputGroup::new("signin-display-ig")
                            .child(InputGroupIcon::new(Lucide::User))
                            .child(
                                div().flex_1().min_w_0().child(
                                    Input::new("signin-display-name")
                                        .state(&display_input)
                                        .chromeless(true)
                                        .placeholder("Alice (optional)")
                                        .on_submit(move |val, _, cx| {
                                            store_create.update(cx, |st, cx| {
                                                st.dispatch(
                                                    Action::CordnStart(
                                                        CordnStart::CreateIdentity {
                                                            display_name: val,
                                                        },
                                                    ),
                                                    cx,
                                                );
                                            });
                                        }),
                                ),
                            ),
                    ),
            )
            .child({
                let store_btn = store.clone();
                Button::new("btn-create-id", "Create New Identity")
                    .icon(Lucide::Sparkles)
                    .full_width(true)
                    .on_click(move |_, _, cx| {
                        store_btn.update(cx, |st, cx| {
                            let name = st.display_name_input.read(cx).content.to_string();
                            st.dispatch(
                                Action::CordnStart(CordnStart::CreateIdentity {
                                    display_name: name,
                                }),
                                cx,
                            );
                        });
                    })
            })
            .into_any_element(),

        SignInTab::SecretKey => div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_3p5()
            .child(
                div()
                    .text_xs()
                    .line_height(px(18.0))
                    .text_color(theme.muted_foreground)
                    .child("Authenticate with an existing NIP-19 nsec1... or 64-character hex private key. Stored encrypted in your local keychain/store."),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(Label::new("Secret Key (nsec1 / hex)"))
                    .child(
                        InputGroup::new("signin-secret-ig")
                            .child(InputGroupIcon::new(Lucide::Key))
                            .child(
                                div().flex_1().min_w_0().child(
                                    Input::new("signin-secret-key")
                                        .state(&secret_input)
                                        .chromeless(true)
                                        .password(!reveal_secret)
                                        .placeholder("nsec1...")
                                        .on_submit(move |val, _, cx| {
                                            let trimmed = val.trim().to_owned();
                                            if trimmed.is_empty() {
                                                return;
                                            }
                                            store_secret.update(cx, |st, cx| {
                                                st.dispatch(
                                                    Action::CordnStart(
                                                        CordnStart::LoginSecret {
                                                            secret: trimmed,
                                                        },
                                                    ),
                                                    cx,
                                                );
                                            });
                                        }),
                                ),
                            )
                            .child(
                                InputGroupButton::new(
                                    "signin-toggle-nsec-vis",
                                    if reveal_secret { "Hide" } else { "Show" },
                                )
                                .icon(if reveal_secret {
                                    Lucide::EyeOff
                                } else {
                                    Lucide::Eye
                                })
                                .on_click(move |_, _, cx| {
                                    store_toggle_reveal.update(cx, |st, cx| {
                                        st.reveal_secret_key = !st.reveal_secret_key;
                                        cx.notify();
                                    });
                                }),
                            ),
                    ),
            )
            .child({
                let store_btn = store.clone();
                Button::new("btn-signin-nsec", "Sign In with Secret Key")
                    .icon(Lucide::Key)
                    .full_width(true)
                    .on_click(move |_, _, cx| {
                        store_btn.update(cx, |st, cx| {
                            let secret = st.secret_key_input.read(cx).content.trim().to_owned();
                            if secret.is_empty() {
                                toast_error("Missing key", Some("Enter nsec1... or 64-hex key"), cx);
                                return;
                            }
                            st.dispatch(
                                Action::CordnStart(CordnStart::LoginSecret { secret }),
                                cx,
                            );
                        });
                    })
            })
            .into_any_element(),

        SignInTab::RestoreBackup => div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .text_xs()
                    .line_height(px(18.0))
                    .text_color(theme.muted_foreground)
                    .child("Import a Cordn JSON backup containing your keypair, coordinator list, and encrypted MLS group ratchets."),
            )
            .child(
                Alert::default_variant()
                    .title("Multi-Device Notice")
                    .description("Restoring a backup on a second device makes a copy of the account, not a linked device. To keep your devices in step, pair this one afterwards in Settings, under Account, Linked Devices & Cordn Sync; a backup brings only messages from before pairing."),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(Label::new("Cordn Backup File (.json)"))
                    .child(
                        InputGroup::new("signin-backup-path-ig")
                            .child(InputGroupIcon::new(Lucide::FileText))
                            .child(
                                div().flex_1().min_w_0().child(
                                    Input::new("signin-backup-path")
                                        .state(&backup_path_input)
                                        .chromeless(true)
                                        .placeholder("Path to backup .json"),
                                ),
                            )
                            .child(
                                InputGroupButton::new("btn-browse-backup", "Browse")
                                    .icon(Lucide::Folder)
                                    .on_click(move |_, _, cx| {
                                        pick_file_async(
                                            "Select Cordn Backup JSON",
                                            &store_pick_backup,
                                            cx,
                                            |path, st, cx| {
                                                let p_str = path.to_string_lossy().into_owned();
                                                st.backup_path_input.update(cx, |inp, cx| {
                                                    inp.set_content(p_str, cx);
                                                });
                                            },
                                        );
                                    }),
                            ),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(Label::new("Backup Passphrase"))
                    .child(
                        Input::new("signin-backup-pass")
                            .state(&backup_pass_input)
                            .password(true)
                            .placeholder("Leave empty if unencrypted"),
                    ),
            )
            // A backup made with a remote signer holds no secret key, and one
            // locked to the account's key opens with it alone.
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(Label::new("Secret Key (only if the backup needs it)"))
                    .child(
                        Input::new("signin-backup-secret")
                            .state(&backup_secret_input)
                            .password(true)
                            .placeholder("nsec1... for a backup without a key, or locked to your key"),
                    ),
            )
            .child(
                Button::new("btn-restore-backup", "Restore Cordn Backup")
                    .icon(Lucide::Upload)
                    .full_width(true)
                    .on_click(move |_, _, cx| {
                        let (path_str, pass, secret) = {
                            let st = store_restore_file.read(cx);
                            (
                                st.backup_path_input.read(cx).content.trim().to_owned(),
                                st.backup_passphrase_input.read(cx).content.trim().to_owned(),
                                st.backup_secret_input.read(cx).content.trim().to_owned(),
                            )
                        };
                        if path_str.is_empty() {
                            toast_error("Select backup file", None::<&str>, cx);
                            return;
                        }
                        match std::fs::read_to_string(&path_str) {
                            Ok(backup_json) => {
                                store_restore_file.update(cx, |st, cx| {
                                    st.dispatch(
                                        Action::CordnStart(CordnStart::RestoreBackup {
                                            backup_json,
                                            passphrase: (!pass.is_empty()).then_some(pass),
                                            secret_override: (!secret.is_empty())
                                                .then_some(secret),
                                        }),
                                        cx,
                                    );
                                });
                            }
                            Err(err) => {
                                toast_error("Could not read backup", Some(err.to_string()), cx);
                            }
                        }
                    }),
            )
            .into_any_element(),

        SignInTab::RemoteSigner => {
            let store_btn = store.clone();
            let store_refresh = store.clone();
            let uri_copy = connect_uri.clone();
            let inline_qr = (!show_split_panel).then(|| connect_uri.clone()).flatten();
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .text_xs()
                        .line_height(px(18.0))
                        .text_color(theme.muted_foreground)
                        .child("Connect an external NIP-46 signer (Amber, Primal, Nsec.app) via bunker:// URI, user@domain, or scan the QR code. Your nsec never leaves your signer."),
                )
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .child(Label::new("Bunker URI or NIP-05 Address"))
                        .child(
                            InputGroup::new("signin-bunker-ig")
                                .child(InputGroupIcon::new(Lucide::Link))
                                .child(
                                    div().flex_1().min_w_0().child(
                                        Input::new("signin-bunker-uri")
                                            .state(&bunker_input)
                                            .chromeless(true)
                                            .placeholder("bunker://... or alice@nsec.app")
                                            .on_submit(move |val, _, cx| {
                                                let trimmed = val.trim().to_owned();
                                                if trimmed.is_empty() {
                                                    return;
                                                }
                                                store_bunker.update(cx, |st, cx| {
                                                    st.dispatch(
                                                        Action::CordnStart(
                                                            CordnStart::LoginNip46 {
                                                                input: trimmed,
                                                            },
                                                        ),
                                                        cx,
                                                    );
                                                });
                                            }),
                                    ),
                                ),
                        ),
                )
                .child(
                    Button::new("btn-signin-nip46", "Connect Remote Signer")
                        .icon(Lucide::Smartphone)
                        .full_width(true)
                        .on_click(move |_, _, cx| {
                            store_btn.update(cx, |st, cx| {
                                let input = st.bunker_uri_input.read(cx).content.trim().to_owned();
                                if input.is_empty() {
                                    toast_error(
                                        "Missing bunker address",
                                        Some("Enter bunker://... or user@domain, or scan the QR"),
                                        cx,
                                    );
                                    return;
                                }
                                st.dispatch(
                                    Action::CordnStart(CordnStart::LoginNip46 { input }),
                                    cx,
                                );
                            });
                        }),
                )
                .when_some(inline_qr, |d, uri| {
                    d.child(
                        div()
                            .w_full()
                            .flex()
                            .justify_center()
                            .pt_1()
                            .child(QrCode::new(uri).size(144.0)),
                    )
                })
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(
                                    connect_status
                                        .clone()
                                        .unwrap_or_else(|| "QR ready for nostrconnect://".into()),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .when_some(uri_copy, |d, uri| {
                                    d.child(
                                        Button::new("btn-copy-nostrconnect", "Copy URI")
                                            .size(ButtonSize::Xs)
                                            .variant(ButtonVariant::Secondary)
                                            .icon(Lucide::Copy)
                                            .on_click(move |_, _, cx| {
                                                copy_with_toast("nostrconnect:// URI", uri.clone(), cx);
                                            }),
                                    )
                                })
                                .child(
                                    Button::new("btn-refresh-nostrconnect", "Refresh QR")
                                        .size(ButtonSize::Xs)
                                        .variant(ButtonVariant::Ghost)
                                        .icon(Lucide::RefreshCw)
                                        .on_click(move |_, _, cx| {
                                            store_refresh.update(cx, |st, cx| {
                                                st.start_nostrconnect_qr(cx);
                                            });
                                        }),
                                ),
                        ),
                )
                .into_any_element()
        }

    };

    let active_tab_idx = match tab {
        SignInTab::NewIdentity => 0,
        SignInTab::SecretKey => 1,
        SignInTab::RestoreBackup => 2,
        SignInTab::RemoteSigner => 3,
    };

    // Left column: Auth & Identity provisioning
    let left_col = div()
        .flex_1()
        .min_w_0()
        .p_6()
        .flex()
        .flex_col()
        .justify_between()
        .gap_4()
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_4()
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_3()
                                .min_w_0()
                                .child(
                                    div()
                                        .size(px(42.0))
                                        .flex_shrink_0()
                                        .rounded(theme.control_radius(theme.radius_lg()))
                                        .bg(p.accent_soft)
                                        .border_1()
                                        .border_color(theme.primary.opacity(0.35))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(
                                            svg()
                                                .path("hushroom/logo.svg")
                                                .size(px(24.0))
                                                .text_color(p.accent),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .text_lg()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(theme.foreground)
                                                .child("Welcome to Hushroom"),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme.muted_foreground)
                                                .child(if cfg!(any(target_os = "android", target_os = "ios")) {
                                                    "Sovereign Cordn MLS Mobile Client"
                                                } else {
                                                    "Sovereign Cordn MLS Desktop Client"
                                                }),
                                        ),
                                ),
                        )
                        .child(Badge::new("Cordn MLS").variant(BadgeVariant::Active)),
                )
                .when_some(error, |d, msg| {
                    d.child(
                        Alert::destructive()
                            .title("Authentication Notice")
                            .description(SharedString::from(msg)),
                    )
                })
                .child(if picker {
                    render_saved_accounts(s, &accounts, store, &theme, &p)
                } else {
                    let mut form = div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_4();
                    if !accounts.is_empty() {
                        let store_back = store.clone();
                        let count = accounts.len();
                        form = form.child(
                            Pressable::new("signin-back-to-accounts")
                                .aria_label("Back to saved identities")
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .on_click(move |_, _, cx| {
                                    store_back.update(cx, |st, cx| {
                                        st.sign_in_saved_accounts(cx);
                                    });
                                })
                                .child(
                                    Icon::new(Lucide::ArrowLeft)
                                        .size(px(14.0))
                                        .color(theme.muted_foreground),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(format!("Saved Identities ({count})")),
                                ),
                        );
                    }
                    let narrow_tabs = f32::from(window.viewport_size().width) < 520.0;
                    form.child(segmented_tabs(
                        "signin-tabs",
                        if narrow_tabs {
                            vec![
                                SegmentedTab::new("tab-new-id", "New", active_tab_idx == 0),
                                SegmentedTab::new("tab-nsec", "Key", active_tab_idx == 1),
                                SegmentedTab::new("tab-backup", "Backup", active_tab_idx == 2),
                                SegmentedTab::new("tab-remote", "Remote", active_tab_idx == 3),
                            ]
                        } else {
                            vec![
                                SegmentedTab::new("tab-new-id", "New Identity", active_tab_idx == 0)
                                    .icon(Lucide::Sparkles),
                                SegmentedTab::new("tab-nsec", "Secret Key", active_tab_idx == 1)
                                    .icon(Lucide::Key),
                                SegmentedTab::new("tab-backup", "Backup", active_tab_idx == 2)
                                    .icon(Lucide::Upload),
                                SegmentedTab::new("tab-remote", "Remote", active_tab_idx == 3)
                                    .icon(Lucide::Smartphone),
                            ]
                        },
                        &p,
                        move |idx, _, cx| {
                            store_tab.update(cx, |st, cx| {
                                st.sign_in_tab = match idx {
                                    0 => SignInTab::NewIdentity,
                                    1 => SignInTab::SecretKey,
                                    2 => SignInTab::RestoreBackup,
                                    _ => SignInTab::RemoteSigner,
                                };
                                if st.sign_in_tab == SignInTab::RemoteSigner {
                                    if st.nip46_connect_uri.is_none() {
                                        st.start_nostrconnect_qr(cx);
                                    }
                                } else {
                                    st.stop_nostrconnect_qr();
                                }
                                cx.notify();
                            });
                        },
                    ))
                    .child(tab_body)
                    .into_any_element()
                }),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .pt_3()
                .border_t_1()
                .border_color(theme.border)
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    Button::new("btn-signin-theme", "Theme Studio")
                        .variant(ButtonVariant::Outline)
                        .size(ButtonSize::Xs)
                        .icon(Lucide::Palette)
                        .on_click(move |_, _, cx| {
                            store_appear.update(cx, |st, cx| {
                                st.open_settings(SettingsSection::Appearance, cx);
                            });
                        }),
                )
                .child(
                    Button::new("btn-local-preview", "Explore Local Preview")
                        .variant(ButtonVariant::Secondary)
                        .size(ButtonSize::Xs)
                        .icon(Lucide::LayoutGrid)
                        .on_click(move |_, _, cx| {
                            store_preview.update(cx, |st, cx| {
                                st.dispatch(Action::Preview, cx);
                            });
                        }),
                ),
        );

    // Right column: Handbook-style Security & Protocol Architecture Panel
    let right_col = show_split_panel.then(|| {
        div()
            .w(px(330.0))
            .flex_shrink_0()
            .border_l_1()
            .border_color(theme.border)
            .bg(theme.surface_sunken())
            .p_6()
            .flex()
            .flex_col()
            .justify_between()
            .gap_4()
            .child({
                if tab == SignInTab::RemoteSigner
                    && let Some(uri) = connect_uri.clone()
                {
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_2p5()
                        .child(QrCode::new(uri).size(152.0))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.foreground)
                                .child("Scan with NIP-46 Signer"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_center()
                                .line_height(px(17.0))
                                .text_color(theme.muted_foreground)
                                .child("Approve the connection in Amber, Primal, or Nsec.app. Your private key never leaves your signer."),
                        )
                } else {
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_2p5()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.foreground)
                                .child("Works with other Cordn clients"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_center()
                                .line_height(px(17.0))
                                .text_color(theme.muted_foreground)
                                .child("Share a cordn1... invite code and exchange messages with people on any app that speaks Cordn."),
                        )
                }
            })
            .child(Separator::horizontal())
            .child(
                DescriptionList::vertical()
                    .columns(2)
                    .bordered(false)
                    .with_control_size(ControlSize::Xs)
                    .item(
                        "Encryption",
                        DescriptionText::element(Tag::success("MLS RFC 9420").pill(true)),
                        1,
                    )
                    .item(
                        "Transport",
                        DescriptionText::element(Tag::secondary("NIP-59 · CEP-41").pill(true)),
                        1,
                    )
                    .item("2-Party Chats", "Direct Messages (@peer)", 1)
                    .item("3+ Member Chats", "Coordinator #channels", 1),
            )
    });

    div()
        .id("sign-in-stage")
        .flex_1()
        .w_full()
        .min_w_0()
        .bg(p.sunken)
        .flex()
        .items_center()
        .justify_center()
        .p_6()
        .child(
            div()
                .w_full()
                .max_w(px(if show_split_panel { 840.0 } else { 480.0 }))
                .min_w_0()
                .surface_card(&theme)
                .overflow_hidden()
                .flex()
                .child(left_col)
                .children(right_col),
        )
        .into_any_element()
}

/// The picker of saved identities: each resumable account's row resumes it
/// in one click, a locked one says why it cannot and can be set aside, and
/// a full-width button leads to the identity form. The list scrolls inside
/// a bounded height so the split card never overflows.
fn render_saved_accounts(
    s: &HushroomStore,
    accounts: &[chat::SavedAccount],
    store: &Entity<HushroomStore>,
    theme: &kit::core::Theme,
    p: &HushroomPalette,
) -> gpui::AnyElement {
    let rows: Vec<gpui::AnyElement> = accounts
        .iter()
        .map(|account| saved_account_row(s, account, store, theme, p))
        .collect();
    let scroll = s.saved_accounts_scroll.clone();
    let store_add = store.clone();
    // Sized, not just capped: a viewport whose child is asked for its
    // intrinsic height would measure every row before scrolling.
    let list_height = (accounts.len() as f32 * 64.0 - 8.0).clamp(56.0, 296.0);
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .w_full()
                .h(px(list_height))
                .max_h(px(296.0))
                .min_h_0()
                .overflow_hidden()
                .child(
                    SmoothScrollViewport::new("saved-identities-scroll", &scroll).child(
                        div().w_full().min_w_0().flex().flex_col().gap_2().children(rows),
                    ),
                ),
        )
        .child(
            Button::new("btn-add-identity", "Add or Import Another Identity")
                .icon(Lucide::Plus)
                .full_width(true)
                .variant(ButtonVariant::Secondary)
                .disabled(s.app.state.busy)
                .on_click(move |_, _, cx| {
                    store_add.update(cx, |st, cx| {
                        st.sign_in_add_account(cx);
                    });
                }),
        )
        .into_any_element()
}

/// One saved account in the picker: its kept picture or initials, its
/// profile name over its short npub. A resumable row is one click to
/// `Action::Restore`; a locked row explains itself and offers Set Aside.
fn saved_account_row(
    s: &HushroomStore,
    account: &chat::SavedAccount,
    store: &Entity<HushroomStore>,
    theme: &kit::core::Theme,
    p: &HushroomPalette,
) -> gpui::AnyElement {
    let picture = s.saved_account_picture(account);
    let title = account
        .name
        .clone()
        .unwrap_or_else(|| account.short_npub.clone());
    let subtitle = if account.name.is_some() {
        account.short_npub.clone()
    } else {
        "Saved on this device".to_owned()
    };
    let avatar = crate::ui::views::common::render_avatar(
        picture,
        &title,
        34.0,
        None,
        None,
        theme.background,
        p,
    );
    let names = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.foreground)
                .truncate()
                .child(title.clone()),
        )
        .child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .truncate()
                .child(subtitle),
        );
    if account.is_locked() {
        let pubkey = account.pubkey.clone();
        let store_aside = store.clone();
        let reason = account
            .locked_reason
            .clone()
            .unwrap_or_else(|| "This account cannot be opened on this device.".to_owned());
        // One truncated line with the whole reason on hover: wrapping it
        // in the row's narrow column is what made the card fill the list.
        let reason_line = attach_tooltip(
            div()
                .id(SharedString::from(format!(
                    "saved-account-reason-{}",
                    account.pubkey
                )))
                .w_full()
                .min_w_0()
                .text_xs()
                .text_color(theme.muted_foreground)
                .truncate()
                .child(reason.clone()),
            SharedString::from(format!("tip-saved-account-reason-{}", account.pubkey)),
            SharedString::from(reason),
        );
        return div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_1p5()
            .px_3()
            .py_2p5()
            .rounded(theme.control_radius(theme.radius_md()))
            .bg(theme.surface_sunken().opacity(0.45))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(avatar)
                    .child(names)
                    .child(
                        div()
                            .flex_shrink_0()
                            .child(Badge::new("Locked").variant(BadgeVariant::Warning)),
                    )
                    .child(
                        div().flex_shrink_0().child(
                            Button::new(
                                SharedString::from(format!("btn-set-aside-{}", account.pubkey)),
                                "Set Aside…",
                            )
                            .size(ButtonSize::Xs)
                            .variant(ButtonVariant::Secondary)
                            .disabled(s.app.state.busy)
                            .on_click(move |_, _, cx| {
                                store_aside.update(cx, |st, cx| {
                                    st.confirm_set_aside = Some(pubkey.clone());
                                    cx.notify();
                                });
                            }),
                        ),
                    ),
            )
            .child(reason_line)
            .into_any_element();
    }
    let pubkey = account.pubkey.clone();
    let store_resume = store.clone();
    let busy = s.app.state.busy;
    Pressable::new(SharedString::from(format!(
        "saved-account-{}",
        account.pubkey
    )))
    .role(Role::Button)
    .aria_label(format!("Resume {title}"))
    .disabled(busy)
    .w_full()
    .min_w_0()
    .flex()
    .items_center()
    .gap_3()
    .px_3()
    .py_2p5()
    .rounded(theme.control_radius(theme.radius_md()))
    .state_style(StateStyle::new().hover(move |st| st.bg(p.row_hover)))
    .on_click(move |_, _, cx| {
        store_resume.update(cx, |st, cx| {
            st.dispatch(Action::Restore(pubkey.clone()), cx);
        });
    })
    .child(avatar)
    .child(names)
    .when(account.last_used, |d| {
        d.child(Badge::new("Recent").variant(BadgeVariant::Secondary))
    })
    .child(
        Icon::new(Lucide::ArrowRight)
            .size(px(16.0))
            .color(theme.muted_foreground),
    )
    .into_any_element()
}
