//! A Cordn link in a message, drawn as cordn.net draws it: what it leads
//! to, by name and picture, and whether this account is already there, with
//! the link itself kept out of sight until asked for.

use std::collections::HashSet;

use gpui::{AnyElement, App, Entity, FontWeight, SharedString, div, prelude::*, px, rems};
use hushroom_core::cordn::links::{self, CordnLink};
use kit::icons::Lucide;
use kit::ui::{Button, ButtonSize, ButtonVariant};

use crate::ui::{
    store::HushroomStore,
    theme::HushroomPalette,
    views::common::{copy_with_toast, render_avatar, short_id},
};

/// The key in a message's revealed set that shows its invite link: no
/// spoiler of a message has this index.
pub const SHOW_LINK: usize = usize::MAX;

/// What a Cordn link in a message leads to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CordnInvite {
    /// The link as written, without the punctuation or backticks around it.
    pub link: String,
    pub kind: InviteKind,
    /// The name the link carries: a group's or a coordinator's.
    pub name: Option<String>,
    /// The icon the link carries for a group.
    pub icon: Option<String>,
    /// A group's id, as rooms are named after it.
    pub gid: Option<String>,
    /// The coordinator it is on, or is, as hex.
    pub coordinator: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InviteKind {
    Group,
    Coordinator,
    Profile,
    Other,
}

impl InviteKind {
    fn label(self) -> &'static str {
        match self {
            Self::Group => "GROUP",
            Self::Coordinator => "COORDINATOR",
            Self::Profile => "PROFILE",
            Self::Other => "LINK",
        }
    }
}

impl CordnInvite {
    /// What a Cordn link leads to, when `clean` is one.
    pub fn of(clean: &str) -> Option<Self> {
        let link = links::parse(clean).link?;
        let invite = |kind| Self {
            link: clean.to_owned(),
            kind,
            name: None,
            icon: None,
            gid: None,
            coordinator: None,
        };
        let nonempty = |s: Option<String>| s.filter(|s| !s.trim().is_empty());
        Some(match link {
            CordnLink::Group {
                reference,
                metadata,
                ..
            } => {
                let (name, icon) = metadata.map(|m| (m.name, m.icon)).unwrap_or_default();
                Self {
                    name: nonempty(name),
                    icon: nonempty(icon),
                    gid: Some(reference.gid),
                    coordinator: reference.coordinator_pubkey,
                    ..invite(InviteKind::Group)
                }
            }
            CordnLink::Coordinator { pubkey, label, .. } => Self {
                name: nonempty(label),
                coordinator: Some(pubkey),
                ..invite(InviteKind::Coordinator)
            },
            CordnLink::Profile { .. } => invite(InviteKind::Profile),
            _ => invite(InviteKind::Other),
        })
    }

    /// What its button does, for someone not already there.
    pub fn action(&self) -> &'static str {
        match self.kind {
            InviteKind::Group => "Join Group",
            InviteKind::Coordinator => "Add Coordinator",
            InviteKind::Profile => "Start DM",
            InviteKind::Other => "Open Link",
        }
    }
}

/// Whether a message is the link and nothing else, so that the card stands
/// in for its text.
pub fn is_link_only(body: &str, invite: &CordnInvite) -> bool {
    let mut words = body.split_whitespace();
    let first = words.next();
    words.next().is_none()
        && first.is_some_and(|w| hushroom_core::git_links::trim_token(w) == invite.link)
}

/// The card for `invite`, in message `ix`, whose shown links are in
/// `revealed` under `item_id`.
pub fn render(
    store: &Entity<HushroomStore>,
    ix: usize,
    item_id: &str,
    invite: &CordnInvite,
    revealed: &HashSet<(String, usize)>,
    p: &HushroomPalette,
    cx: &App,
) -> AnyElement {
    let s = store.read(cx);
    let snap = s.app.state.cordn.as_ref();
    let room_id = invite.gid.as_ref().map(|g| format!("staircase:{g}"));
    let room = room_id
        .as_ref()
        .and_then(|id| s.app.state.rooms.iter().find(|r| r.id == *id));
    let details = room_id
        .as_ref()
        .and_then(|id| snap.and_then(|c| c.room_details.get(id)));
    let coordinator_added = invite.kind == InviteKind::Coordinator
        && invite.coordinator.as_ref().is_some_and(|pk| {
            snap.is_some_and(|c| {
                c.coordinators
                    .iter()
                    .any(|k| k.pubkey.eq_ignore_ascii_case(pk))
            })
        });
    let there = room.is_some() || coordinator_added;

    let name = room
        .map(|r| r.name.clone())
        .or_else(|| invite.name.clone())
        .unwrap_or_else(|| match invite.kind {
            InviteKind::Group => "A Cordn group".to_owned(),
            InviteKind::Coordinator => "A Cordn coordinator".to_owned(),
            InviteKind::Profile => "Someone on Cordn".to_owned(),
            InviteKind::Other => "A Cordn page".to_owned(),
        });
    let coordinator = invite.coordinator.as_deref().map(|pk| {
        details
            .map(|d| d.coordinator_label.clone())
            .filter(|l| !l.trim().is_empty())
            .or_else(|| {
                snap.and_then(|c| {
                    c.coordinators
                        .iter()
                        .find(|k| k.pubkey.eq_ignore_ascii_case(pk))
                        .map(|k| k.label.clone())
                        .filter(|l| !l.trim().is_empty())
                })
            })
            .unwrap_or_else(|| {
                short_id(&hushroom_core::cordn::encode_npub(pk).unwrap_or_else(|| pk.to_owned()))
            })
    });
    let status = match (invite.kind, there) {
        (InviteKind::Group, true) => Some("You're in this group".to_owned()),
        (InviteKind::Coordinator, true) => Some("Already one of your coordinators".to_owned()),
        _ => None,
    };
    let status = match (
        status,
        coordinator.filter(|_| invite.kind == InviteKind::Group),
    ) {
        (Some(st), Some(on)) => Some(format!("{st} · on {on}")),
        (None, Some(on)) => Some(format!("on {on}")),
        (st, None) => st,
    };

    // The group's picture, or its mark, or the icon the link carries.
    let picture = details
        .and_then(|d| d.picture.as_deref())
        .filter(|u| !u.is_empty())
        .and_then(|u| s.images.get_or_queue(u, &s.app.state.pictures));
    let mark = details
        .and_then(|d| d.mark())
        .or_else(|| invite.icon.clone());
    let avatar = match (picture, mark) {
        (Some(pic), _) => render_avatar(Some(pic), &name, 44.0, None, None, p.panel, p),
        (None, Some(mark)) => div()
            .size(px(44.0))
            .flex_none()
            .rounded_full()
            .bg(p.raised)
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(22.0))
            .child(mark)
            .into_any_element(),
        (None, None) => render_avatar(None, &name, 44.0, None, None, p.panel, p),
    };

    let shown = revealed.contains(&(item_id.to_owned(), SHOW_LINK));
    let primary = match (invite.kind, there) {
        (InviteKind::Group, true) => "Open chat",
        (InviteKind::Group, false) => "Join group",
        (InviteKind::Coordinator, true) => "Open coordinator",
        _ => invite.action(),
    };
    let st_open = store.clone();
    let st_show = store.clone();
    let link_open = invite.link.clone();
    let link_copy = invite.link.clone();
    let show_key = (item_id.to_owned(), SHOW_LINK);
    let buttons = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_1p5()
        .child(
            Button::new(SharedString::from(format!("inv-card-open-{ix}")), primary)
                .size(ButtonSize::Sm)
                .on_click(move |_, _, cx| {
                    st_open.update(cx, |s, cx| {
                        s.open_cordn_link(&link_open, cx);
                    });
                }),
        )
        .child(
            Button::new(
                SharedString::from(format!("inv-card-copy-{ix}")),
                "Copy link",
            )
            .size(ButtonSize::Sm)
            .variant(ButtonVariant::Ghost)
            .icon(Lucide::Copy)
            .on_click(move |_, _, cx| {
                copy_with_toast("invite link", link_copy.clone(), cx);
            }),
        )
        .child(
            Button::new(
                SharedString::from(format!("inv-card-show-{ix}")),
                if shown { "Hide link" } else { "Show link" },
            )
            .size(ButtonSize::Sm)
            .variant(ButtonVariant::Ghost)
            .on_click(move |_, _, cx| {
                let key = show_key.clone();
                st_show.update(cx, |s, cx| {
                    if !s.revealed_spoilers.remove(&key) {
                        s.revealed_spoilers.insert(key);
                    }
                    cx.notify();
                });
            }),
        );

    div()
        .mt_1()
        .max_w(px(440.0))
        .p_3()
        .rounded(p.scaled_radius(rems(0.5)))
        .border_1()
        .border_color(p.line)
        .bg(p.sunken)
        .flex()
        .flex_col()
        .gap_2p5()
        .child(
            div().flex().items_center().gap_3().child(avatar).child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(
                        div()
                            .text_size(px(10.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.muted)
                            .child(format!("CORDN INVITE · {}", invite.kind.label())),
                    )
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .truncate()
                            .child(name),
                    )
                    .when_some(status, |d, status| {
                        d.child(div().text_xs().text_color(p.muted).truncate().child(status))
                    }),
            ),
        )
        .child(buttons)
        .when(shown, |d| {
            d.child(
                div()
                    .text_size(px(11.0))
                    .text_color(p.muted)
                    .child(invite.link.clone()),
            )
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use hushroom_core::cordn::GroupRef;

    fn group_link() -> String {
        let coord = "11223344556677889900aabbccddeeff11223344556677889900aabbccddeeff";
        let gref = GroupRef::new(
            "bbbbbbbbbbbbbbbb",
            Some(coord.to_owned()),
            vec!["wss://relay.example.com".to_owned()],
        );
        links::group_code(&gref, Some("Builders"), Some("🪢")).unwrap()
    }

    #[test]
    fn a_group_link_names_its_group_coordinator_and_icon() {
        let link = group_link();
        let invite = CordnInvite::of(&link).expect("a group link");
        assert_eq!(invite.kind, InviteKind::Group);
        assert_eq!(invite.name.as_deref(), Some("Builders"));
        assert_eq!(invite.icon.as_deref(), Some("🪢"));
        assert_eq!(invite.gid.as_deref(), Some("bbbbbbbbbbbbbbbb"));
        assert!(invite.coordinator.is_some());
        assert_eq!(invite.action(), "Join Group");
        assert!(CordnInvite::of("hello there").is_none());
    }

    #[test]
    fn the_card_stands_in_only_for_a_message_that_is_the_link() {
        let link = group_link();
        let invite = CordnInvite::of(&link).unwrap();
        assert!(is_link_only(&link, &invite));
        assert!(is_link_only(&format!("  `{link}`\n"), &invite));
        assert!(!is_link_only(&format!("join us {link}"), &invite));
        assert!(!is_link_only("", &invite));
    }
}
