//! What the members pane says of the group itself, on a tab of its own
//! beside the member list and the group's events (`calendar.rs`): its description, who may change it, where it
//! lives, and how far this device has followed it, with the two things a
//! member can do about that.
//!
//! The member menu's admin items are decided here too, so that what is
//! offered follows the same rule as what the runtime will do.

use gpui::{AnyElement, App, Entity, FontWeight, Role, SharedString, div, prelude::*, px, rems};
use hushroom_core::application::{Action, ChannelAsk};
use hushroom_core::chat::{CordnCommand, CordnProfileCard, CordnRoomDetails, default_greeting};
use kit::icons::{Icon, Lucide};
use kit::text::{Input, InputState};
use kit::ui::{
    Badge, BadgeVariant, Button, ButtonSize, ButtonVariant, ContextMenu, DropdownMenuItem,
    ModalShell, Pressable, Switch,
};

use crate::ui::{
    store::HushroomStore,
    theme::HushroomPalette,
    views::{
        common::{
            copy_with_toast, file_export_available, render_avatar, save_file_async, short_id,
        },
        profile_card,
    },
};

/// A group's own mark at `size`: its picture once that is fetched, or its
/// emoji. `None` for a group with neither, where the caller draws what it
/// drew before. Reading a picture that is not here yet asks for it, and the
/// emoji stands in until it comes.
pub fn group_mark(
    s: &HushroomStore,
    details: Option<&CordnRoomDetails>,
    name: &str,
    size: f32,
    p: &HushroomPalette,
) -> Option<AnyElement> {
    let details = details?;
    if let Some(url) = details.picture_url()
        && let Some(image) = s.images.get_or_queue(url, &s.app.state.pictures)
    {
        return Some(render_avatar(
            Some(image),
            name,
            size,
            None,
            None,
            p.chat,
            p,
        ));
    }
    let mark = details.mark()?;
    Some(
        div()
            .w(px(size))
            .h(px(size))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .text_size(px(size * 0.85))
            .line_height(px(size))
            .text_color(p.text)
            .child(mark)
            .into_any_element(),
    )
}

/// What a member's menu offers about being an admin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdminItem {
    /// The group names admins, and this member becomes one more.
    Name,
    /// The group names none, so every member is one. Naming this member
    /// names whoever does it as well, and ends it for everyone else.
    NameWithSelf,
    /// The same, for one's own row: nobody else stays an admin.
    NameSelfAlone,
    /// This member stops being an admin, while another remains.
    Remove,
    /// The same, for one's own row.
    StepDown,
}

impl AdminItem {
    pub fn label(self) -> &'static str {
        match self {
            Self::Name => "Make Admin",
            Self::NameWithSelf => "Make Admin Along with Me",
            Self::NameSelfAlone => "Make Me the Only Admin",
            Self::Remove => "Remove as Admin",
            Self::StepDown => "Step Down as Admin",
        }
    }

    /// Whether choosing it makes the member an admin, or ends that.
    pub fn makes_admin(self) -> bool {
        matches!(self, Self::Name | Self::NameWithSelf | Self::NameSelfAlone)
    }
}

/// What the menu of `member` offers, given the admins the group names.
/// Nothing for someone who may not change them, and nothing that would
/// leave the list empty: the runtime refuses that.
pub fn admin_item(
    admins: &[String],
    member: &str,
    is_self: bool,
    may_change: bool,
) -> Option<AdminItem> {
    if !may_change {
        return None;
    }
    let named = admins.iter().any(|a| a.eq_ignore_ascii_case(member));
    Some(match (admins.is_empty(), named, is_self) {
        (true, _, true) => AdminItem::NameSelfAlone,
        (true, _, false) => AdminItem::NameWithSelf,
        (false, false, _) => AdminItem::Name,
        (false, true, _) if admins.len() < 2 => return None,
        (false, true, true) => AdminItem::StepDown,
        (false, true, false) => AdminItem::Remove,
    })
}

/// What the pane says of how far this device has followed the group, and
/// whether that is something to look into.
pub fn sync_status(details: &CordnRoomDetails) -> (String, bool) {
    let notices = match details.sync_notices {
        0 => String::new(),
        1 => " One line in the conversation marks a message it could not read.".to_owned(),
        n => format!(" {n} lines in the conversation mark messages it could not read."),
    };
    match (details.status.as_str(), details.unread_from) {
        ("removed", _) => (
            "You were removed from this group. Nothing more arrives here.".to_owned(),
            true,
        ),
        ("left", _) => ("You left this group.".to_owned(), true),
        (_, Some(cursor)) => (
            format!(
                "This device could not read the message at position {cursor}, and has read none of the group's current messages since. If nobody answers what you send, ask an admin to remove you and add you again.{notices}"
            ),
            true,
        ),
        _ if details.sync_notices > 0 => (
            format!("This device reads the group's current messages.{notices}"),
            false,
        ),
        _ => (
            "This device has read everything in the group's stream so far.".to_owned(),
            false,
        ),
    }
}

/// The pane's tabs: who is in the group, what is coming up in it, and the
/// group itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PaneTab {
    #[default]
    Members,
    Events,
    Details,
}

impl PaneTab {
    /// The tabs in the order they are drawn.
    pub const ALL: [Self; 3] = [Self::Members, Self::Events, Self::Details];
}

/// What the Details tab is marked with while the member list is in front:
/// how many things there are to look into, or nothing.
pub fn details_badge(details: &CordnRoomDetails) -> Option<u64> {
    sync_status(details)
        .1
        .then(|| (details.sync_notices as u64).max(1))
}

/// The Details tab's page.
#[allow(clippy::too_many_arguments)]
pub fn render(
    store: &Entity<HushroomStore>,
    room_id: &str,
    details: &CordnRoomDetails,
    mark: Option<AnyElement>,
    name: &str,
    description: &str,
    members: usize,
    is_admin: bool,
    p: &HushroomPalette,
    cx: &App,
) -> AnyElement {
    let (status, warn) = sync_status(details);
    // The group at a glance: its name, what this account is in it, what it
    // is for, and how far along it is.
    let role = match details.status.as_str() {
        "removed" => Badge::new("Removed").variant(BadgeVariant::Destructive),
        "left" => Badge::new("Left").variant(BadgeVariant::Outline),
        _ if is_admin => Badge::new("Admin").variant(BadgeVariant::Outline),
        _ => Badge::new("Member").variant(BadgeVariant::Outline),
    };
    let summary = div()
        .w_full()
        .p_3()
        .rounded(p.scaled_radius(rems(0.5)))
        .bg(p.sunken)
        .border_1()
        .border_color(p.line)
        .flex()
        .flex_col()
        .gap_1p5()
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_2()
                        .children(mark)
                        .child(
                            div()
                                .min_w_0()
                                .text_sm()
                                .font_weight(FontWeight::BOLD)
                                .text_color(p.text)
                                .truncate()
                                .child(name.to_owned()),
                        ),
                )
                .child(role),
        )
        .when(!description.trim().is_empty(), |d| {
            d.child(
                div()
                    .text_xs()
                    .text_color(p.secondary)
                    .child(description.trim().to_owned()),
            )
        })
        .child(div().text_xs().text_color(p.muted).child(format!(
            "Epoch {} · {} {}",
            details.epoch,
            members,
            if members == 1 { "member" } else { "members" }
        )));

    let heading = |text: &'static str| {
        div()
            .text_size(px(11.0))
            .font_weight(FontWeight::BOLD)
            .text_color(p.muted)
            .child(text)
    };
    let row = |name: &'static str, value: String| {
        div()
            .w_full()
            .flex()
            .items_baseline()
            .justify_between()
            .gap_2()
            .child(div().text_xs().text_color(p.muted).child(name))
            .child(
                div()
                    .min_w_0()
                    .text_xs()
                    .text_color(p.secondary)
                    .truncate()
                    .child(value),
            )
    };
    let copy_row = |id: &'static str, name: &'static str, what: &'static str, value: String| {
        let shown = short_id(&value);
        div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(div().text_xs().text_color(p.muted).child(name))
            .child(
                Button::new(id, shown)
                    .size(ButtonSize::Xs)
                    .variant(ButtonVariant::Ghost)
                    .icon(Lucide::Copy)
                    .on_click(move |_, _, cx| copy_with_toast(what, value.clone(), cx)),
            )
    };

    let admins = if details.admins.is_empty() {
        "Every member can add and remove people and change these details: the group names no admins.".to_owned()
    } else if details.admins.len() == 1 {
        "One admin can add and remove people and change these details.".to_owned()
    } else {
        format!(
            "{} admins can add and remove people and change these details.",
            details.admins.len()
        )
    };
    let coordinator = if details.coordinator_label.is_empty() {
        short_id(&details.coordinator)
    } else {
        details.coordinator_label.clone()
    };
    let created = u64::try_from(details.created_at).unwrap_or(0);

    let st_sync = store.clone();
    let st_clear = store.clone();
    let st_export_md = store.clone();
    let st_export_txt = store.clone();
    let rid_sync = room_id.to_owned();
    let rid_clear = room_id.to_owned();
    let rid_export_md = room_id.to_owned();
    let rid_export_txt = room_id.to_owned();
    let name_export_md = name.to_owned();
    let name_export_txt = name.to_owned();
    let active = details.status == "active";
    let notices = details.sync_notices;

    div()
        .id("group-details")
        .w_full()
        .px_3()
        .pt_3()
        .pb_2()
        .flex()
        .flex_col()
        .gap_1p5()
        .child(summary)
        .child(div().pt_2().child(heading("GROUP")))
        .child(div().text_xs().text_color(p.muted).child(admins))
        .when(created > 0, |d| {
            d.child(row("On this device since", hushroom_core::clock::day(created)))
        })
        .child(row("Coordinator", coordinator))
        .child(copy_row(
            "group-details-copy-id",
            "Group ID",
            "group ID",
            details.gid.clone(),
        ))
        .when(is_admin, |d| {
            d.child(auto_approve_row(
                store,
                room_id,
                details.auto_approve,
                true,
                "group-details-auto-approve",
                p,
            ))
            .child(greet_row(
                store,
                room_id,
                name,
                details.greet,
                true,
                "group-details-greet",
                "group-details-greet-text",
                &store.read(cx).greeting_input,
                p,
            ))
        })
        .child(div().pt_2().child(heading("SYNC")))
        .map(|d| {
            d.child(
                div()
                    .text_xs()
                    .text_color(if warn { p.danger } else { p.muted })
                    .child(status),
            )
            .child(row("Joined at epoch", details.join_epoch.to_string()))
            .child(row("Last position known", details.last_cursor.to_string()))
            .child(row("Read to position", details.fetch_cursor.to_string()))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .gap_1p5()
                    .pt_1()
                    .child(
                        Button::new("group-details-sync-now", "Sync Now")
                            .size(ButtonSize::Xs)
                            .variant(ButtonVariant::Secondary)
                            .icon(Lucide::RefreshCw)
                            .disabled(!active)
                            .on_click(move |_, _, cx| {
                                st_sync.update(cx, |s, cx| {
                                    s.cordn_cmd(
                                        CordnCommand::SyncGroup {
                                            room: rid_sync.clone(),
                                        },
                                        cx,
                                    );
                                });
                            }),
                    )
                    .when(notices > 0, |d| {
                        d.child(
                            Button::new(
                                "group-details-clear-notices",
                                if notices == 1 {
                                    "Clear 1 Notice".to_owned()
                                } else {
                                    format!("Clear {notices} Notices")
                                },
                            )
                            .size(ButtonSize::Xs)
                            .variant(ButtonVariant::Secondary)
                            .icon(Lucide::Trash2)
                            .on_click(move |_, _, cx| {
                                st_clear.update(cx, |s, cx| {
                                    s.cordn_cmd(
                                        CordnCommand::ClearSyncNotices {
                                            room: rid_clear.clone(),
                                        },
                                        cx,
                                    );
                                });
                            }),
                        )
                    }),
            )
            .when(notices > 0, |d| {
                d.child(div().text_size(px(10.0)).text_color(p.faint).child(
                    "Clearing takes the notices out of this device's copy of the conversation. It reads nothing that was unreadable.",
                ))
            })
            .when(file_export_available(), |d| {
                d.child(div().pt_2().child(heading("EXPORT")))
            .child(
                div()
                    .text_xs()
                    .text_color(p.muted)
                    .child("Export this channel's message history to a file."),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .gap_1p5()
                    .pt_1()
                    .child(
                        Button::new("group-details-export-md", "Export Chat (.md)")
                            .size(ButtonSize::Xs)
                            .variant(ButtonVariant::Secondary)
                            .icon(Lucide::Download)
                            .on_click(move |_, _, cx| {
                                let rid = rid_export_md.clone();
                                let safe_name: String = name_export_md
                                    .chars()
                                    .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
                                    .collect();
                                let ts = chrono::Local::now().format("%Y%m%d-%H%M%S");
                                save_file_async(
                                    "Export Chat to Markdown",
                                    format!("hushroom-{safe_name}-{ts}.md"),
                                    &st_export_md,
                                    cx,
                                    move |path, s, cx| {
                                        s.cordn_cmd(
                                            CordnCommand::ExportChannelHistory {
                                                room: rid,
                                                path,
                                                as_markdown: true,
                                            },
                                            cx,
                                        );
                                    },
                                );
                            }),
                    )
                    .child(
                        Button::new("group-details-export-txt", "Export Chat (.txt)")
                            .size(ButtonSize::Xs)
                            .variant(ButtonVariant::Secondary)
                            .icon(Lucide::Download)
                            .on_click(move |_, _, cx| {
                                let rid = rid_export_txt.clone();
                                let safe_name: String = name_export_txt
                                    .chars()
                                    .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
                                    .collect();
                                let ts = chrono::Local::now().format("%Y%m%d-%H%M%S");
                                save_file_async(
                                    "Export Chat to Text",
                                    format!("hushroom-{safe_name}-{ts}.txt"),
                                    &st_export_txt,
                                    cx,
                                    move |path, s, cx| {
                                        s.cordn_cmd(
                                            CordnCommand::ExportChannelHistory {
                                                room: rid,
                                                path,
                                                as_markdown: false,
                                            },
                                            cx,
                                        );
                                    },
                                );
                            }),
                    ),
            )
            })
        })
        .into_any_element()
}

/// The switch that admits everyone who asks to join with a valid key
/// package, as this device's settings for the group hold it. Someone who may
/// not add people sees it, but cannot turn it.
pub fn auto_approve_row(
    store: &Entity<HushroomStore>,
    room_id: &str,
    enabled: bool,
    may_change: bool,
    id: &'static str,
    p: &HushroomPalette,
) -> AnyElement {
    let st_auto = store.clone();
    let rid_auto = room_id.to_owned();
    div()
        .w_full()
        .pt_1()
        .pb_0p5()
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
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text)
                        .child("Auto-approve join requests"),
                )
                .child(div().text_size(px(10.0)).text_color(p.muted).child(
                    "Admit everyone who asks to join with a valid key package, including those already waiting.",
                )),
        )
        .child(
            div().flex_shrink_0().child(
                Switch::new(id)
                    .checked(enabled)
                    .disabled(!may_change)
                    .on_click(move |_, _, cx| {
                        st_auto.update(cx, |s, cx| {
                            s.cordn_cmd(
                                CordnCommand::SetAutoApprove {
                                    room: rid_auto.clone(),
                                    enabled: !enabled,
                                },
                                cx,
                            );
                        });
                    }),
            ),
        )
        .into_any_element()
}

/// The switch that sends one message welcoming the people a commit from
/// this device adds to the group, as this device's settings for the group
/// hold it, with the words it uses below when it is on. Someone who may not
/// add people sees it, but cannot turn it or change the words.
#[allow(clippy::too_many_arguments)]
pub fn greet_row(
    store: &Entity<HushroomStore>,
    room_id: &str,
    group_name: &str,
    enabled: bool,
    may_change: bool,
    id: &'static str,
    input_id: &'static str,
    input: &Entity<InputState>,
    p: &HushroomPalette,
) -> AnyElement {
    let st_greet = store.clone();
    let st_save = store.clone();
    let st_default = store.clone();
    let in_save = input.clone();
    let in_default = input.clone();
    let rid_greet = room_id.to_owned();
    let rid_save = room_id.to_owned();
    let rid_default = room_id.to_owned();
    div()
        .w_full()
        .pt_1()
        .pb_0p5()
        .flex()
        .flex_col()
        .gap_1p5()
        .child(
            div()
                .w_full()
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
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text)
                                .child("Greet new people"),
                        )
                        .child(div().text_size(px(10.0)).text_color(p.muted).child(
                            "Send one welcome message to people this device invites or approves.",
                        )),
                )
                .child(
                    div().flex_shrink_0().child(
                        Switch::new(id)
                            .checked(enabled)
                            .disabled(!may_change)
                            .on_click(move |_, _, cx| {
                                st_greet.update(cx, |s, cx| {
                                    s.cordn_cmd(
                                        CordnCommand::SetGreet {
                                            room: rid_greet.clone(),
                                            enabled: !enabled,
                                        },
                                        cx,
                                    );
                                });
                            }),
                    ),
                ),
        )
        .when(enabled, |d| {
            d.child(
                Input::new(input_id)
                    .state(input)
                    .placeholder(default_greeting(group_name))
                    .disabled(!may_change),
            )
            .when(may_change, |d| {
                d.child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap_1p5()
                        .child(
                            Button::new(
                                SharedString::from(format!("{input_id}-default")),
                                "Use default",
                            )
                            .size(ButtonSize::Xs)
                            .variant(ButtonVariant::Ghost)
                            .on_click(move |_, _, cx| {
                                in_default.update(cx, |i, cx| i.set_content("", cx));
                                st_default.update(cx, |s, cx| {
                                    s.cordn_cmd(
                                        CordnCommand::SetGreetText {
                                            room: rid_default.clone(),
                                            text: String::new(),
                                        },
                                        cx,
                                    );
                                });
                            }),
                        )
                        .child(
                            Button::new(SharedString::from(format!("{input_id}-save")), "Save")
                                .size(ButtonSize::Xs)
                                .variant(ButtonVariant::Secondary)
                                .on_click(move |_, _, cx| {
                                    let text = in_save.read(cx).content.trim().to_owned();
                                    st_save.update(cx, |s, cx| {
                                        s.cordn_cmd(
                                            CordnCommand::SetGreetText {
                                                room: rid_save.clone(),
                                                text,
                                            },
                                            cx,
                                        );
                                    });
                                }),
                        ),
                )
            })
        })
        .into_any_element()
}

/// An admin as the details dialog lists them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdminRow {
    pub key: String,
    pub name: String,
    pub avatar: Option<String>,
    pub nip05: Option<String>,
}

/// The admins a group names, each with the name and picture Hushroom knows
/// them by (`known`, by hex key) and the NIP-05 address their profile gives
/// (`cards`, by hex key in lower case). Someone unknown is shown by key.
pub fn admin_rows(
    admins: &[String],
    known: impl Fn(&str) -> Option<(String, Option<String>)>,
    cards: &std::collections::HashMap<String, CordnProfileCard>,
) -> Vec<AdminRow> {
    admins
        .iter()
        .map(|key| {
            let (name, avatar) = known(key)
                .filter(|(name, _)| !name.trim().is_empty())
                .unwrap_or_else(|| (short_id(key), None));
            let nip05 = cards
                .get(&key.to_ascii_lowercase())
                .and_then(|card| card.nip05.clone());
            AdminRow {
                key: key.clone(),
                name,
                avatar,
                nip05,
            }
        })
        .collect()
}

/// How wide the group details dialog is, as wide as the window allows.
const DIALOG_WIDTH: f32 = 760.0;
/// How large the group's own mark is beside its name in the dialog.
const DIALOG_MARK: f32 = 44.0;

/// The group details dialog for `room_id`, opened from the room's name in
/// the chat header: the group's picture across its top, then what its
/// settings say of it, its admins, how it takes join requests, and how far
/// this device has followed it, as the Cordn web app's group page shows
/// them. `None` while the group's details are not known. `id_shown` is
/// whether the group ID is revealed; `dialogs.rs` hides it again whenever
/// the dialog is closed. `whole_banner` is whether the group's picture is
/// shown whole rather than cropped to a banner; it too resets on close.
pub fn render_dialog(
    store: &Entity<HushroomStore>,
    room_id: &str,
    id_shown: &Entity<bool>,
    whole_banner: &Entity<bool>,
    p: &HushroomPalette,
    cx: &App,
) -> Option<AnyElement> {
    let s = store.read(cx);
    let sc = s.app.state.cordn.as_ref()?;
    let gid = room_id.strip_prefix("staircase:").unwrap_or(room_id);
    let details = sc
        .room_details
        .get(room_id)
        .or_else(|| sc.room_details.get(gid))?;
    let room = s.app.state.rooms.iter().find(|r| r.id == room_id);
    let name = room.map(|r| r.name.clone()).unwrap_or_default();
    let members = room.map(|r| r.members).unwrap_or(0);
    let description = sc
        .room_descriptions
        .get(room_id)
        .or_else(|| sc.room_descriptions.get(gid))
        .map(|d| d.trim().to_owned())
        .unwrap_or_default();
    let is_admin = sc.admin_rooms.contains(room_id) || sc.admin_rooms.contains(gid);
    let shown = *id_shown.read(cx);

    let banner_image = details
        .picture_url()
        .and_then(|url| s.images.get_or_queue(url, &s.app.state.pictures));
    let banner = banner_with_menu(details.picture_url(), banner_image, whole_banner, p, cx);
    let mark = group_mark(s, Some(details), &name, DIALOG_MARK, p)
        .unwrap_or_else(|| render_avatar(None, &name, DIALOG_MARK, Some(10.0), None, p.chat, p));

    let own_key = sc.pubkey_hex.clone();
    let admins = admin_rows(
        &details.admins,
        |key| {
            if key.eq_ignore_ascii_case(&own_key) {
                let own = if sc.own_display_name.trim().is_empty() {
                    sc.own_name.clone()
                } else {
                    sc.own_display_name.clone()
                };
                return Some((own, sc.own_picture.clone()));
            }
            s.app
                .state
                .person(key)
                .map(|member| (member.name, member.avatar))
                .or_else(|| {
                    sc.contacts
                        .iter()
                        .find(|c| c.id.eq_ignore_ascii_case(key))
                        .map(|c| (c.name.clone(), c.avatar.clone()))
                })
        },
        &sc.profile_cards,
    );
    // This account's own address is its own, not among others' profiles.
    let admins: Vec<_> = admins
        .into_iter()
        .map(|mut admin| {
            if admin.key.eq_ignore_ascii_case(&own_key) && admin.nip05.is_none() {
                admin.nip05 = sc.own_nip05.clone().filter(|n| !n.trim().is_empty());
            }
            admin
        })
        .collect();
    let admin_images: Vec<_> = admins
        .iter()
        .map(|a| s.resolve_peer_avatar_image(&a.key, a.avatar.as_deref(), None))
        .collect();
    let waiting = sc
        .join_requests
        .iter()
        .filter(|r| r.gid.eq_ignore_ascii_case(&details.gid))
        .count();

    // A card of its own for each part, as the web app has them.
    let section = |title: &'static str, about: &'static str| {
        div()
            .w_full()
            .p_4()
            .rounded(p.scaled_radius(rems(0.5)))
            .bg(p.sunken)
            .border_1()
            .border_color(p.line)
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(p.text)
                            .child(title),
                    )
                    .child(div().text_xs().text_color(p.muted).child(about)),
            )
    };
    // One fact in a tile, with what it is above it.
    let tile = |label: &'static str, value: AnyElement| {
        div()
            .flex_1()
            .min_w_0()
            .p_3()
            .rounded(p.scaled_radius(rems(0.375)))
            .border_1()
            .border_color(p.line)
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_size(px(10.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(p.muted)
                    .child(label),
            )
            .child(value)
    };
    let value = |text: String| {
        div()
            .text_sm()
            .font_weight(FontWeight::MEDIUM)
            .text_color(p.text)
            .child(text)
            .into_any_element()
    };
    let tiles = |left: AnyElement, right: AnyElement| {
        div()
            .w_full()
            .flex()
            .items_start()
            .gap_3()
            .child(left)
            .child(right)
    };

    // The group at a glance, under its picture.
    let role = match details.status.as_str() {
        "removed" => Badge::new("Removed").variant(BadgeVariant::Destructive),
        "left" => Badge::new("Left").variant(BadgeVariant::Outline),
        _ if is_admin => Badge::new("Admin").variant(BadgeVariant::Outline),
        _ => Badge::new("Member").variant(BadgeVariant::Outline),
    };
    let heading = div()
        .w_full()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap_3()
                .child(mark)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xl()
                        .font_weight(FontWeight::BOLD)
                        .text_color(p.text)
                        .truncate()
                        .child(name.clone()),
                )
                .when(members > 0, |d| {
                    d.child(
                        Badge::new(format!(
                            "{members} {}",
                            if members == 1 { "member" } else { "members" }
                        ))
                        .variant(BadgeVariant::Secondary),
                    )
                })
                .child(role),
        )
        .when(!description.is_empty(), |d| {
            d.child(
                div()
                    .text_sm()
                    .text_color(p.secondary)
                    .child(description.clone()),
            )
        });

    // What the group's settings carry, and where it lives.
    let id_toggle = id_shown.clone();
    let gid_copy = details.gid.clone();
    let group_id = div()
        .w_full()
        .flex()
        .flex_col()
        .gap_1p5()
        .child(
            div()
                .text_xs()
                .text_color(if shown { p.text } else { p.muted })
                .child(if shown {
                    details.gid.clone()
                } else {
                    "Hidden until revealed".to_owned()
                }),
        )
        .child(
            div()
                .flex()
                .gap_1p5()
                .child(
                    Button::new("room-details-show-id", if shown { "Hide" } else { "Show" })
                        .size(ButtonSize::Xs)
                        .variant(ButtonVariant::Ghost)
                        .icon(if shown { Lucide::EyeOff } else { Lucide::Eye })
                        .on_click(move |_, _, cx| {
                            id_toggle.update(cx, |shown, cx| {
                                *shown = !*shown;
                                cx.notify();
                            });
                        }),
                )
                .child(
                    Button::new("room-details-copy-id", "Copy")
                        .size(ButtonSize::Xs)
                        .variant(ButtonVariant::Ghost)
                        .icon(Lucide::Copy)
                        .on_click(move |_, _, cx| {
                            copy_with_toast("group ID", gid_copy.clone(), cx)
                        }),
                ),
        )
        .into_any_element();
    let coordinator_key = details.coordinator.clone();
    let coordinator = div()
        .w_full()
        .flex()
        .flex_col()
        .gap_1()
        .child(value(if details.coordinator_label.is_empty() {
            short_id(&details.coordinator)
        } else {
            details.coordinator_label.clone()
        }))
        .when(!details.coordinator.is_empty(), |d| {
            d.child(
                div()
                    .text_xs()
                    .text_color(p.muted)
                    .child(details.coordinator.clone()),
            )
            .child(
                div().child(
                    Button::new("room-details-copy-coordinator", "Copy Key")
                        .size(ButtonSize::Xs)
                        .variant(ButtonVariant::Ghost)
                        .icon(Lucide::Copy)
                        .on_click(move |_, _, cx| {
                            copy_with_toast("coordinator key", coordinator_key.clone(), cx)
                        }),
                ),
            )
        })
        .into_any_element();
    let created = u64::try_from(details.created_at).unwrap_or(0);
    let since = if created > 0 {
        format!(
            "{} · {}",
            hushroom_core::clock::day(created),
            hushroom_core::clock::time(created)
        )
    } else {
        "Not known".to_owned()
    };
    let st_edit = store.clone();
    let rid_edit = room_id.to_owned();
    let metadata = section(
        "Metadata",
        "What the group's settings carry, as every member sees them.",
    )
    .child(tiles(
        tile("GROUP ID", group_id).into_any_element(),
        tile("COORDINATOR", coordinator).into_any_element(),
    ))
    .child(tiles(
        tile("ON THIS DEVICE SINCE", value(since)).into_any_element(),
        tile("CURRENT EPOCH", value(details.epoch.to_string())).into_any_element(),
    ))
    .when(is_admin, |d| {
        d.child(
            div().child(
                Button::new("room-details-edit", "Edit Name & Description")
                    .size(ButtonSize::Sm)
                    .variant(ButtonVariant::Secondary)
                    .icon(Lucide::Pencil)
                    .on_click(move |_, _, cx| {
                        st_edit.update(cx, |s, cx| {
                            s.room_details_open = None;
                            s.dispatch(Action::AskChannel(ChannelAsk::Edit(rid_edit.clone())), cx);
                        });
                    }),
            ),
        )
    });

    // Who may change the group.
    let admin_list = section(
        "Admins",
        "Who may add and remove people and change these details. None named means every member may.",
    )
    .map(|d| {
        if admins.is_empty() {
            return d.child(
                div()
                    .text_xs()
                    .text_color(p.secondary)
                    .child("This group names no admins: every member is one."),
            );
        }
        d.children(admins.into_iter().zip(admin_images).enumerate().map(
            |(ix, (admin, image))| {
                let st_profile = store.clone();
                let key = admin.key.clone();
                Pressable::new(SharedString::from(format!("room-details-admin-{ix}")))
                    .role(Role::Button)
                    .aria_label(admin.name.clone())
                    .w_full()
                    .px_3()
                    .py_2()
                    .rounded(p.scaled_radius(rems(0.375)))
                    .border_1()
                    .border_color(p.line)
                    .flex()
                    .items_center()
                    .gap_3()
                    .on_click(move |_, _, cx| {
                        st_profile.update(cx, |s, cx| {
                            s.room_details_open = None;
                            s.dispatch(
                                Action::ShowProfile {
                                    user: key.clone(),
                                    large: false,
                                },
                                cx,
                            );
                        });
                    })
                    .child(Icon::new(Lucide::Shield).size(px(14.0)).color(p.muted))
                    .child(render_avatar(
                        image,
                        &admin.name,
                        32.0,
                        None,
                        None,
                        p.sunken,
                        p,
                    ))
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(p.text)
                                    .truncate()
                                    .child(admin.name),
                            )
                            .when_some(admin.nip05, |d, nip05| {
                                d.child(
                                    div()
                                        .text_xs()
                                        .text_color(p.muted)
                                        .truncate()
                                        .child(nip05),
                                )
                            }),
                    )
                    .into_any_element()
            },
        ))
    });

    // How the group takes people who ask to join.
    let join_requests = section(
        "Join requests",
        "Requests are approved while this device is online.",
    )
    .child(auto_approve_row(
        store,
        room_id,
        details.auto_approve,
        is_admin,
        "room-details-auto-approve",
        p,
    ))
    .child(greet_row(
        store,
        room_id,
        &name,
        details.greet,
        is_admin,
        "room-details-greet",
        "room-details-greet-text",
        &s.greeting_input,
        p,
    ))
    .when(!is_admin, |d| {
        d.child(
            div()
                .text_size(px(10.0))
                .text_color(p.faint)
                .child("Only an admin of the group can change this."),
        )
    })
    .when(waiting > 0, |d| {
        d.child(
            div()
                .text_xs()
                .text_color(p.secondary)
                .child(if waiting == 1 {
                    "One request to join is waiting in the Inbox.".to_owned()
                } else {
                    format!("{waiting} requests to join are waiting in the Inbox.")
                }),
        )
    });

    // How far this device has followed the group.
    let (status, warn) = sync_status(details);
    let st_sync = store.clone();
    let rid_sync = room_id.to_owned();
    let state = section(
        "Group state",
        "How far this device has followed the group's stream.",
    )
    .child(
        div()
            .text_xs()
            .text_color(if warn { p.danger } else { p.secondary })
            .child(status),
    )
    .child(tiles(
        tile("JOINED AT EPOCH", value(details.join_epoch.to_string())).into_any_element(),
        tile("CURRENT EPOCH", value(details.epoch.to_string())).into_any_element(),
    ))
    .child(tiles(
        tile(
            "LAST POSITION KNOWN",
            value(details.last_cursor.to_string()),
        )
        .into_any_element(),
        tile("READ TO POSITION", value(details.fetch_cursor.to_string())).into_any_element(),
    ))
    .child(
        div().child(
            Button::new("room-details-sync-now", "Sync Now")
                .size(ButtonSize::Sm)
                .variant(ButtonVariant::Secondary)
                .icon(Lucide::RefreshCw)
                .disabled(details.status != "active")
                .on_click(move |_, _, cx| {
                    st_sync.update(cx, |s, cx| {
                        s.cordn_cmd(
                            CordnCommand::SyncGroup {
                                room: rid_sync.clone(),
                            },
                            cx,
                        );
                    });
                }),
        ),
    );

    let st_close = store.clone();
    Some(
        ModalShell::new("room-details-modal")
            .open(true)
            .width(px(DIALOG_WIDTH))
            .title("Group Details")
            .show_close_button(true)
            .on_open_change(move |open, _, cx| {
                if !open {
                    st_close.update(cx, |s, cx| {
                        s.room_details_open = None;
                        cx.notify();
                    });
                }
            })
            .child(banner)
            .child(heading)
            .child(metadata)
            .child(admin_list)
            .child(join_requests)
            .child(state)
            .into_any_element(),
    )
}

/// The longest the group's picture is drawn when shown whole.
const WHOLE_BANNER_MAX_HEIGHT: f32 = 560.0;

/// The width the dialog's content has, inside its padding.
const DIALOG_CONTENT_WIDTH: f32 = DIALOG_WIDTH - 48.0;

/// How tall to draw a `width` by `height` picture whole across the
/// dialog, no taller than [`WHOLE_BANNER_MAX_HEIGHT`].
fn whole_banner_height(width: u32, height: u32) -> f32 {
    if width == 0 || height == 0 {
        return WHOLE_BANNER_MAX_HEIGHT;
    }
    (DIALOG_CONTENT_WIDTH * height as f32 / width as f32).min(WHOLE_BANNER_MAX_HEIGHT)
}

/// The group's picture across the top of the dialog: cropped to a banner,
/// or whole when `whole` says so. Clicking it switches between the two; a
/// right click also offers to open the picture in the browser or copy its
/// address.
fn banner_with_menu(
    url: Option<&str>,
    image: Option<std::sync::Arc<gpui::RenderImage>>,
    whole: &Entity<bool>,
    p: &HushroomPalette,
    cx: &App,
) -> AnyElement {
    let Some(url) = url.map(str::to_owned) else {
        return profile_card::banner(None, image, p);
    };
    let show_whole = *whole.read(cx);
    let drawn = match image.clone().filter(|_| show_whole) {
        Some(image) => {
            let size = image.size(0);
            let height = whole_banner_height(size.width.0 as u32, size.height.0 as u32);
            div()
                .relative()
                .w_full()
                .h(px(height))
                .flex_shrink_0()
                .rounded_tl(p.scaled_radius(rems(0.5)))
                .rounded_tr(p.scaled_radius(rems(0.5)))
                .overflow_hidden()
                .bg(p.sunken)
                .child(crate::ui::image_view::contained(image))
                .into_any_element()
        }
        None => profile_card::banner(Some(&url), image, p),
    };
    let toggle = whole.clone();
    let trigger = div()
        .id("room-details-banner")
        .w_full()
        .on_click(move |_, _, cx| {
            toggle.update(cx, |w, cx| {
                *w = !*w;
                cx.notify();
            });
        })
        .child(drawn);
    let toggle_menu = whole.clone();
    let open_url = url.clone();
    ContextMenu::new("room-details-banner-ctx")
        .full_width(true)
        .trigger(trigger)
        .item(
            DropdownMenuItem::new(if show_whole {
                "Show as Banner"
            } else {
                "View Whole Image"
            })
            .icon(if show_whole {
                Lucide::Minimize2
            } else {
                Lucide::Maximize2
            })
            .on_click(move |_, cx| {
                toggle_menu.update(cx, |w, cx| {
                    *w = !*w;
                    cx.notify();
                });
            }),
        )
        .item(
            DropdownMenuItem::new("Open in Browser")
                .icon(Lucide::ExternalLink)
                .on_click(move |_, _| crate::ui::browser::open(&open_url)),
        )
        .item(
            DropdownMenuItem::new("Copy Image Link")
                .icon(Lucide::Copy)
                .on_click(move |_, cx| copy_with_toast("Image link", url.clone(), cx)),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn a_whole_banner_keeps_its_shape_up_to_the_limit() {
        assert_eq!(whole_banner_height(1000, 500), DIALOG_CONTENT_WIDTH / 2.0);
        assert_eq!(whole_banner_height(500, 2000), WHOLE_BANNER_MAX_HEIGHT);
        assert_eq!(whole_banner_height(0, 0), WHOLE_BANNER_MAX_HEIGHT);
    }

    #[test]
    fn the_menu_offers_what_the_runtime_will_do() {
        let two = keys(&["a", "b"]);
        assert_eq!(admin_item(&two, "c", false, true), Some(AdminItem::Name));
        assert_eq!(admin_item(&two, "B", false, true), Some(AdminItem::Remove));
        assert_eq!(admin_item(&two, "a", true, true), Some(AdminItem::StepDown));
        // The last admin is not taken off the list, by anyone.
        let one = keys(&["a"]);
        assert_eq!(admin_item(&one, "a", true, true), None);
        assert_eq!(admin_item(&one, "b", false, true), Some(AdminItem::Name));
        // Whoever is no admin is offered nothing.
        assert_eq!(admin_item(&two, "c", false, false), None);
        assert_eq!(admin_item(&[], "c", false, false), None);
    }

    #[test]
    fn a_group_that_names_no_admins_says_what_naming_one_does() {
        assert_eq!(
            admin_item(&[], "b", false, true),
            Some(AdminItem::NameWithSelf)
        );
        assert_eq!(
            admin_item(&[], "a", true, true),
            Some(AdminItem::NameSelfAlone)
        );
        assert!(AdminItem::NameWithSelf.makes_admin());
        assert!(!AdminItem::StepDown.makes_admin());
    }

    #[test]
    fn what_this_device_could_not_read_is_said_as_something_to_look_into() {
        let mut details = CordnRoomDetails {
            status: "active".into(),
            ..Default::default()
        };
        assert!(!sync_status(&details).1);
        details.sync_notices = 2;
        let (said, warn) = sync_status(&details);
        assert!(!warn && said.contains("2 lines"), "{said}");
        details.unread_from = Some(388);
        let (said, warn) = sync_status(&details);
        assert!(warn && said.contains("position 388"), "{said}");
        details.status = "removed".into();
        assert!(sync_status(&details).0.starts_with("You were removed"));
    }

    #[test]
    fn admins_are_listed_by_name_with_their_address_where_known() {
        let ann = "AA".repeat(32);
        let bob = "bb".repeat(32);
        let mut cards = std::collections::HashMap::new();
        cards.insert(
            ann.to_ascii_lowercase(),
            CordnProfileCard {
                nip05: Some("ann@example.com".into()),
                ..Default::default()
            },
        );
        let known = |key: &str| {
            key.eq_ignore_ascii_case(&ann).then(|| {
                (
                    "Ann".to_owned(),
                    Some("https://example.com/a.png".to_owned()),
                )
            })
        };
        let rows = admin_rows(&[ann.clone(), bob.clone()], known, &cards);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].name, "Ann");
        assert_eq!(rows[0].nip05.as_deref(), Some("ann@example.com"));
        assert!(rows[0].avatar.is_some());
        // Someone Hushroom does not know is shown by key, with no address.
        assert_eq!(rows[1].key, bob);
        assert_eq!(rows[1].name, short_id(&bob));
        assert_eq!(rows[1].nip05, None);
        assert!(admin_rows(&[], known, &cards).is_empty());
    }

    #[test]
    fn the_details_tab_is_marked_only_when_there_is_something_to_look_into() {
        let mut details = CordnRoomDetails {
            status: "active".into(),
            sync_notices: 3,
            ..Default::default()
        };
        // Old notices in a group this device reads again are no alarm.
        assert_eq!(details_badge(&details), None);
        details.unread_from = Some(12);
        assert_eq!(details_badge(&details), Some(3));
        details.sync_notices = 0;
        details.status = "removed".into();
        assert_eq!(details_badge(&details), Some(1));
    }
}
