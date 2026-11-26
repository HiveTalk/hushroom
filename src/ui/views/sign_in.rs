//! Staircase onboarding & sign-in view modeled after Anthos Handbook's
//! `routes/blocks/auth_blocks.rs` (`login-04` split-column enterprise card).

use anthos_base::resolve_viewport;
use anthos_core::{ActiveTheme, StyledExt};
use anthos_icons::Lucide;
use anthos_primitives::{ControlSize, Sizable};
use anthos_text::Input;
use anthos_ui::{
    Alert, Badge, BadgeVariant, Button, ButtonSize, ButtonVariant, DescriptionList,
    DescriptionText, InputGroup, InputGroupButton, InputGroupIcon, Item, Label, QrCode, Separator,
    Tag, toast_error,
};
use gpui::{App, Entity, FontWeight, SharedString, Window, div, prelude::*, px, svg};
use umbra_core::{
    application::Action,
    chat::{self, StaircaseStart},
};

use crate::ui::{
    store::{SettingsSection, SignInTab, UmbraStore},
    theme::UmbraPalette,
    views::common::{SegmentedTab, pick_file_async, segmented_tabs},
};

pub fn render_sign_in(
    store: &Entity<UmbraStore>,
    window: &Window,
    cx: &App,
) -> gpui::AnyElement {
    let s = store.read(cx);
    let p = cx.global::<UmbraPalette>().clone();
    let theme = cx.theme().clone();
    let vp = resolve_viewport(window, cx);
    let show_split_panel = vp.width_px >= 780.0;

    let tab = s.sign_in_tab;
    let can_restore = chat::can_restore(&s.root);
    let error = s.sign_in_error.clone().or_else(|| s.app.state.notice.clone());
    let reveal_secret = s.reveal_secret_key;
    let display_input = s.display_name_input.clone();
    let secret_input = s.secret_key_input.clone();
    let backup_path_input = s.backup_path_input.clone();
    let backup_pass_input = s.backup_passphrase_input.clone();

    let store_restore_saved = store.clone();
    let store_preview = store.clone();
    let store_appear = store.clone();
    let store_tab = store.clone();
    let store_create = store.clone();
    let store_secret = store.clone();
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
                    .child("Provision a fresh Nostr keypair + OpenMLS key package locally on this device. Your private key never leaves your machine."),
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
                                                    Action::StaircaseStart(
                                                        StaircaseStart::CreateIdentity {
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
                                Action::StaircaseStart(StaircaseStart::CreateIdentity {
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
                                                    Action::StaircaseStart(
                                                        StaircaseStart::LoginSecret {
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
                                Action::StaircaseStart(StaircaseStart::LoginSecret { secret }),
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
            .child(
                Button::new("btn-restore-backup", "Restore Cordn Backup")
                    .icon(Lucide::Upload)
                    .full_width(true)
                    .on_click(move |_, _, cx| {
                        let (path_str, pass) = {
                            let st = store_restore_file.read(cx);
                            (
                                st.backup_path_input.read(cx).content.trim().to_owned(),
                                st.backup_passphrase_input.read(cx).content.trim().to_owned(),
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
                                        Action::StaircaseStart(StaircaseStart::RestoreBackup {
                                            backup_json,
                                            passphrase: (!pass.is_empty()).then_some(pass),
                                            secret_override: None,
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

        #[cfg(any(feature = "matrix", feature = "discord"))]
        _ => div()
            .text_xs()
            .text_color(theme.muted_foreground)
            .child("Staircase onboarding is active.")
            .into_any_element(),
    };

    let active_tab_idx = match tab {
        SignInTab::NewIdentity => 0,
        SignInTab::SecretKey => 1,
        SignInTab::RestoreBackup => 2,
        #[cfg(any(feature = "matrix", feature = "discord"))]
        _ => 0,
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
                                        .rounded(theme.radius_lg())
                                        .bg(p.accent_soft)
                                        .border_1()
                                        .border_color(theme.primary.opacity(0.35))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(
                                            svg()
                                                .path("yapfast/logo.svg")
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
                                                .child("Welcome to Umbra"),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme.muted_foreground)
                                                .child("Sovereign Staircase & OpenMLS Desktop Client"),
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
                .when(can_restore, |d| {
                    let sr = store_restore_saved.clone();
                    d.child(
                        Item::new("signin-resume-item", "Saved Identity Available")
                            .icon(Lucide::Shield)
                            .description("Resume your encrypted local Staircase session.")
                            .trailing(
                                Button::new("btn-resume-saved", "Resume Session")
                                    .size(ButtonSize::Sm)
                                    .icon(Lucide::ArrowRight)
                                    .on_click(move |_, _, cx| {
                                        sr.update(cx, |st, cx| {
                                            st.dispatch(Action::Restore, cx);
                                        });
                                    }),
                            ),
                    )
                })
                .child(segmented_tabs(
                    "signin-tabs",
                    vec![
                        SegmentedTab::new("tab-new-id", "New Identity", active_tab_idx == 0)
                            .icon(Lucide::Sparkles),
                        SegmentedTab::new("tab-nsec", "Secret Key", active_tab_idx == 1)
                            .icon(Lucide::Key),
                        SegmentedTab::new("tab-backup", "Restore Backup", active_tab_idx == 2)
                            .icon(Lucide::Upload),
                    ],
                    &p,
                    move |idx, _, cx| {
                        store_tab.update(cx, |st, cx| {
                            st.sign_in_tab = match idx {
                                0 => SignInTab::NewIdentity,
                                1 => SignInTab::SecretKey,
                                _ => SignInTab::RestoreBackup,
                            };
                            cx.notify();
                        });
                    },
                ))
                .child(tab_body),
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
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_2p5()
                    .child(QrCode::new("https://staircase.chat/app/").size(136.0))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child("Interoperable with Staircase Web & Mobile"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_center()
                            .line_height(px(17.0))
                            .text_color(theme.muted_foreground)
                            .child("Share cordn1... invite links and exchange messages bidirectionally across Staircase and Umbra."),
                    ),
            )
            .child(Separator::horizontal())
            .child(
                DescriptionList::vertical()
                    .columns(2)
                    .bordered(false)
                    .with_control_size(ControlSize::Xs)
                    .item(
                        "Encryption",
                        DescriptionText::element(Tag::success("OpenMLS RFC 9420").pill(true)),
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
