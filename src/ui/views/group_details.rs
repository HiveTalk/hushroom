//! What the members pane says of the group itself, above its members: its
//! description, who may change it, where it lives, and how far this device
//! has followed it, with the two things a member can do about that.
//!
//! The member menu's admin items are decided here too, so that what is
//! offered follows the same rule as what the runtime will do.

use gpui::{AnyElement, App, Entity, FontWeight, SharedString, Window, div, prelude::*, px};
use hushroom_core::chat::{CordnCommand, CordnRoomDetails};
use kit::icons::Lucide;
use kit::ui::{Button, ButtonSize, ButtonVariant};

use crate::ui::{
    store::HushroomStore,
    theme::HushroomPalette,
    views::common::{copy_with_toast, short_id},
};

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

/// The section itself. `open` says whether its sync part is unfolded.
pub fn render(
    store: &Entity<HushroomStore>,
    room_id: &str,
    details: &CordnRoomDetails,
    description: &str,
    members: usize,
    may_change: bool,
    p: &HushroomPalette,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let open_state = window.use_keyed_state(
        SharedString::from(format!("group-details-sync-{room_id}")),
        cx,
        |_, _| false,
    );
    let (status, warn) = sync_status(details);
    // What needs looking into is shown without being asked for.
    let open = *open_state.read(cx) || warn;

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

    let toggle_state = open_state.clone();
    let st_sync = store.clone();
    let st_clear = store.clone();
    let rid_sync = room_id.to_owned();
    let rid_clear = room_id.to_owned();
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
        .border_b_1()
        .border_color(p.line)
        .child(heading("GROUP"))
        .when(!description.trim().is_empty(), |d| {
            d.child(
                div()
                    .text_xs()
                    .text_color(p.text)
                    .child(description.trim().to_owned()),
            )
        })
        .child(div().text_xs().text_color(p.muted).child(admins))
        .when(may_change && details.status == "active", |d| {
            d.child(
                div()
                    .text_xs()
                    .text_color(p.muted)
                    .child("Right-click a member to make them an admin or remove them."),
            )
        })
        .child(row("Members", members.to_string()))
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
        .child(
            Button::new(
                "group-details-sync-toggle",
                if open { "Hide Sync" } else { "Sync" },
            )
            .size(ButtonSize::Xs)
            .variant(ButtonVariant::Ghost)
            .icon(if open {
                Lucide::ChevronDown
            } else {
                Lucide::ChevronRight
            })
            .on_click(move |_, _, cx| {
                toggle_state.update(cx, |open, cx| {
                    *open = !*open;
                    cx.notify();
                });
            }),
        )
        .when(open, |d| {
            d.child(
                div()
                    .text_xs()
                    .text_color(if warn { p.danger } else { p.muted })
                    .child(status),
            )
            .child(row("Epoch", details.epoch.to_string()))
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
}
