//! What the members pane says of the group itself, on a tab of its own
//! beside the member list and the group's events (`calendar.rs`): its description, who may change it, where it
//! lives, and how far this device has followed it, with the two things a
//! member can do about that.
//!
//! The member menu's admin items are decided here too, so that what is
//! offered follows the same rule as what the runtime will do.

use gpui::{AnyElement, Entity, FontWeight, div, prelude::*, px};
use hushroom_core::chat::{CordnCommand, CordnRoomDetails};
use kit::icons::Lucide;
use kit::ui::{Badge, BadgeVariant, Button, ButtonSize, ButtonVariant, Switch};

use crate::ui::{
    store::HushroomStore,
    theme::HushroomPalette,
    views::common::{copy_with_toast, render_avatar, save_file_async, short_id},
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
        .rounded_lg()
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
            let st_auto = store.clone();
            let rid_auto = room_id.to_owned();
            let auto_approve_val = details.auto_approve;
            d.child(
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
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(p.muted)
                                    .child("Admit everyone who asks to join with a valid key package, including those already waiting."),
                            ),
                    )
                    .child(
                        Switch::new("group-details-auto-approve")
                            .checked(details.auto_approve)
                            .on_click(move |_, _, cx| {
                                st_auto.update(cx, |s, cx| {
                                    s.cordn_cmd(
                                        CordnCommand::SetAutoApprove {
                                            room: rid_auto.clone(),
                                            enabled: !auto_approve_val,
                                        },
                                        cx,
                                    );
                                });
                            }),
                    ),
            )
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
            .child(div().pt_2().child(heading("EXPORT")))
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
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| n.to_string()).collect()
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
