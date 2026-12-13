//! "Message someone": one list of the people a conversation can start
//! with, in the New DM dialog and in a group's invite popover, as cordn.net
//! has it. It holds the people with a key package on the account's
//! coordinators and the people the account knows. Someone known is asked
//! about only once the person picks them out, by the Known contacts filter
//! or by searching, since asking names them to the coordinators.

use std::{collections::HashSet, rc::Rc};

use gpui::{App, Entity, FontWeight, Hsla, SharedString, div, prelude::*, px};
use hushroom_core::{
    application::Action,
    chat::{Contact, CordnCommand},
    people_directory::{self, Directory, DirectoryPerson, DirectoryUpdate, RowState, ViewOptions},
};
use kit::icons::{Icon, Lucide};
use kit::primitives::Side;
use kit::ui::{Button, ButtonSize, ButtonVariant, VirtualList, toast_info};

use crate::ui::{
    store::HushroomStore,
    theme::HushroomPalette,
    views::common::{icon_btn, render_avatar, short_id},
};

/// The most people shown at once. Each row asks for its picture as it is
/// drawn, so a long list is narrowed with the search instead.

const ROW_HEIGHT: f32 = 44.0;

/// Where the list shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum DirectoryPlace {
    #[default]
    NewDm,
    /// A group's invite popover, by the group's room id.
    Invite(String),
    /// The Create Group form, picking its members on the coordinator it
    /// will be on.
    CreateGroup,
}

/// What the list shows, read from the store.
struct Shown {
    query: String,
    /// The coordinator the list is for, when it is for one.
    coordinator: Option<String>,
    leave_out: HashSet<String>,
}

impl HushroomStore {
    /// Asks the coordinators again who can be messaged, for `place`,
    /// setting aside what an earlier look found.
    pub fn look_up_people_directory(
        &mut self,
        place: DirectoryPlace,
        cx: &mut gpui::Context<Self>,
    ) {
        self.people_directory_count += 1;
        let request = self.people_directory_count;
        self.people_directory_asked = Some(request);
        self.people_directory = None;
        self.people_directory_place = place;
        // The people known first; everyone else is a click away.
        self.people_directory_known_only = true;
        self.people_directory_list = gpui::UniformListScrollHandle::new();
        if self.app.state.preview || self.app.state.account.is_none() {
            // Nobody to ask: say so instead of waiting for an answer.
            self.people_directory = Some(Directory {
                request,
                ..Directory::default()
            });
            return;
        }
        self.cordn_cmd(CordnCommand::KeyPackageDirectory { request }, cx);
    }

    /// Takes in an answer to the latest look, and drops any other.
    pub fn people_directory_came(&mut self, update: DirectoryUpdate, cx: &mut gpui::Context<Self>) {
        if self.people_directory_asked != Some(update.request()) {
            return;
        }
        let listed = matches!(update, DirectoryUpdate::Listed(_));
        match (&mut self.people_directory, update) {
            (slot, DirectoryUpdate::Listed(dir)) => *slot = Some(dir),
            (Some(dir), update) => dir.apply(update),
            (None, _) => {}
        }
        if listed {
            // What was picked out before the listing came is asked now.
            self.check_people_directory(cx);
        }
    }

    /// No look is wanted any more, as when the dialog closes.
    pub fn forget_people_directory(&mut self) {
        self.people_directory_asked = None;
        self.people_directory = None;
        self.people_directory_known_only = false;
        self.people_directory_coordinator = None;
    }

    /// Asks the coordinators about the people the list now shows who have
    /// not been asked about: someone typed in by key, the known people a
    /// search finds, or everyone known under the Known contacts filter.
    pub fn check_people_directory(&mut self, cx: &mut gpui::Context<Self>) {
        let shown = self.people_directory_shown(cx);
        let own = self
            .app
            .state
            .cordn
            .as_ref()
            .map(|c| c.pubkey_hex.to_ascii_lowercase());
        let typed = hushroom_core::cordn_chat::parse_user_target(&shown.query)
            .map(|(pk, _)| pk.to_ascii_lowercase())
            .filter(|pk| Some(pk) != own.as_ref())
            .map(|pk| self.contact_for(&pk));
        let known_only = self.people_directory_known_only;
        let Some(dir) = self.people_directory.as_mut() else {
            return;
        };
        if let Some((contact, named)) = typed {
            dir.add_unchecked(contact, named, false);
        }
        let wanted = people_directory::to_check(
            &dir.people,
            ViewOptions {
                query: &shown.query,
                coordinator: shown.coordinator.as_deref(),
                known_only,
            },
            &shown.leave_out,
        );
        let people = dir.begin_check(wanted);
        if people.is_empty() {
            return;
        }
        let request = dir.request;
        self.cordn_cmd(CordnCommand::CheckReachable { request, people }, cx);
    }

    /// Someone typed in by key, by the profile the snapshot has for them
    /// or by a short npub; and whether a profile gave the name.
    fn contact_for(&self, pk: &str) -> (Contact, bool) {
        let cached = self
            .app
            .state
            .cordn
            .as_ref()
            .and_then(|c| c.contacts.iter().find(|c| c.id.eq_ignore_ascii_case(pk)));
        match cached {
            Some(c) => (
                Contact {
                    id: pk.to_owned(),
                    ..c.clone()
                },
                true,
            ),
            None => {
                let npub = hushroom_core::cordn::encode_npub(pk).unwrap_or_else(|| pk.to_owned());
                (
                    Contact {
                        id: pk.to_owned(),
                        name: short_id(&npub),
                        avatar: None,
                        detail: npub,
                        discord: false,
                    },
                    false,
                )
            }
        }
    }

    /// The search, coordinator and people left out where the list shows.
    fn people_directory_shown(&self, cx: &App) -> Shown {
        match &self.people_directory_place {
            DirectoryPlace::NewDm => Shown {
                query: self.new_dm_pubkey_input.read(cx).content.trim().to_owned(),
                coordinator: self.people_directory_coordinator.clone(),
                leave_out: HashSet::new(),
            },
            DirectoryPlace::Invite(room) => {
                let state = &self.app.state;
                let coordinator = state
                    .cordn
                    .as_ref()
                    .and_then(|c| c.room_details.get(room))
                    .map(|d| d.coordinator.to_ascii_lowercase());
                // The members are known for the room that is open.
                let leave_out = state
                    .selected_room()
                    .filter(|r| r.id == *room)
                    .map(|r| {
                        r.person
                            .clone()
                            .into_iter()
                            .chain(
                                state
                                    .members
                                    .iter()
                                    .flatten()
                                    .flat_map(|m| m.iter().map(|m| m.id.clone())),
                            )
                            .map(|id| id.to_ascii_lowercase())
                            .collect()
                    })
                    .unwrap_or_default();
                Shown {
                    query: self.invite_member_input.read(cx).content.trim().to_owned(),
                    // A group's members come only from its coordinator; a
                    // group whose coordinator isn't known yet has no one.
                    coordinator: Some(coordinator.unwrap_or_default()),
                    leave_out,
                }
            }
            DirectoryPlace::CreateGroup => Shown {
                query: self
                    .create_group_member_search
                    .read(cx)
                    .content
                    .trim()
                    .to_owned(),
                // Anyone on any coordinator can be picked; the group goes
                // on the one that can add the most of them.
                coordinator: None,
                leave_out: HashSet::new(),
            },
        }
    }

    /// The coordinator the group being made will be on, as lowercase hex:
    /// the one picked, or else the one with key packages for the most of
    /// the people picked, the default among those that tie.
    pub fn create_group_hosting(&self) -> Option<String> {
        if let Some(chosen) = &self.create_group_coordinator {
            return Some(chosen.to_ascii_lowercase());
        }
        let coordinators = &self.app.state.cordn.as_ref()?.coordinators;
        coordinators
            .iter()
            .enumerate()
            .max_by_key(|(ix, c)| {
                (
                    self.create_group_coverage(&c.pubkey),
                    c.is_default,
                    std::cmp::Reverse(*ix),
                )
            })
            .map(|(_, c)| c.pubkey.to_ascii_lowercase())
    }

    /// How many of the people picked for the group being made have a key
    /// package on `coordinator`, as far as the directory knows.
    pub fn create_group_coverage(&self, coordinator: &str) -> usize {
        self.create_group_missing_on(coordinator)
            .map_or(0, |missing| self.create_group_members.len() - missing.len())
    }

    /// The people picked for the group being made that `coordinator` has
    /// no key package for, as far as the directory knows.
    pub fn create_group_missing_on(&self, coordinator: &str) -> Option<Vec<&DirectoryPerson>> {
        let dir = self.people_directory.as_ref()?;
        Some(
            self.create_group_members
                .iter()
                .filter_map(|pk| dir.people.iter().find(|p| p.contact.id == *pk))
                .filter(|p| !p.listed_on(Some(coordinator)))
                .collect(),
        )
    }

    /// Picks someone to be in the group being made, or leaves them out
    /// again, and out of its admins with it.
    pub fn toggle_create_group_member(&mut self, pk: &str) {
        let pk = pk.to_ascii_lowercase();
        if let Some(at) = self.create_group_members.iter().position(|m| *m == pk) {
            self.create_group_members.remove(at);
            self.create_group_admins.retain(|a| *a != pk);
        } else {
            self.create_group_members.push(pk);
        }
    }

    /// Makes a picked member an admin of the group being made, or not.
    pub fn toggle_create_group_admin(&mut self, pk: &str) {
        let pk = pk.to_ascii_lowercase();
        if let Some(at) = self.create_group_admins.iter().position(|a| *a == pk) {
            self.create_group_admins.remove(at);
        } else if self.create_group_members.contains(&pk) {
            self.create_group_admins.push(pk);
        }
    }

    /// The person and coordinator to start a DM with from what is typed in
    /// the New DM box: the one person the list shows who can be messaged,
    /// or someone typed in by key whom the directory lists.
    pub fn people_directory_pick(&self, cx: &App) -> Option<(String, String)> {
        let dir = self.people_directory.as_ref()?;
        let shown = self.people_directory_shown(cx);
        let options = ViewOptions {
            query: &shown.query,
            coordinator: shown.coordinator.as_deref(),
            known_only: self.people_directory_known_only,
        };
        let ready: Vec<(String, String)> =
            people_directory::view(&dir.people, options, &shown.leave_out)
                .into_iter()
                .filter_map(|p| match p.state(options.coordinator) {
                    RowState::Ready(on) => Some((p.contact.id.clone(), on)),
                    _ => None,
                })
                .collect();
        (ready.len() == 1).then(|| ready[0].clone())
    }
}

/// The list, for where the directory was last looked up. `can_act` is
/// false where its buttons can't be used, as for someone not an admin of
/// the group they would invite to.
pub fn render_people_directory(
    s: &HushroomStore,
    store: &Entity<HushroomStore>,
    can_act: bool,
    p: &HushroomPalette,
    cx: &App,
) -> gpui::AnyElement {
    let place = s.people_directory_place.clone();
    let invite = matches!(place, DirectoryPlace::Invite(_));
    // One coordinator only: a group's, or the one a group will be on.
    let one_coordinator = !matches!(place, DirectoryPlace::NewDm);
    let mut section = div().w_full().min_w_0().flex().flex_col().gap_2();
    let heading = |count: Option<String>| {
        let st_refresh = store.clone();
        let place = place.clone();
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .text_size(px(11.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(p.muted)
                    .child(match place {
                        DirectoryPlace::NewDm => "MESSAGE SOMEONE",
                        DirectoryPlace::Invite(_) => "ON THIS GROUP'S COORDINATOR",
                        DirectoryPlace::CreateGroup => "MEMBERS",
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .when_some(count, |d, count| {
                        d.child(div().text_size(px(11.0)).text_color(p.muted).child(count))
                    })
                    .child(icon_btn(
                        "dir-refresh",
                        Lucide::RefreshCw,
                        "Look again",
                        false,
                        Side::Top,
                        p,
                        move |_, cx| {
                            let place = place.clone();
                            st_refresh.update(cx, |st, cx| st.look_up_people_directory(place, cx));
                        },
                    )),
            )
    };

    let Some(dir) = s.people_directory.as_ref() else {
        return section
            .child(heading(None))
            .child(note("Looking on your coordinators…", p))
            .into_any_element();
    };

    let on = s.people_directory_shown(cx);
    let options = ViewOptions {
        query: &on.query,
        coordinator: on.coordinator.as_deref(),
        known_only: s.people_directory_known_only,
    };
    let shown = people_directory::view(&dir.people, options, &on.leave_out);
    let ready = shown
        .iter()
        .filter(|p| matches!(p.state(options.coordinator), RowState::Ready(_)))
        .count();
    let picked = if place == DirectoryPlace::CreateGroup {
        format!(" · {} picked", s.create_group_members.len())
    } else {
        String::new()
    };
    let count = format!(
        "{ready} {}{picked}{}",
        if ready == 1 { "person" } else { "people" },
        if dir.naming {
            " · finding names…"
        } else {
            ""
        }
    );
    section = section.child(heading(Some(count)));

    // Everyone, or the people known; and in New DM, which coordinator,
    // when more than one lists anyone.
    let mut pills = div().flex().flex_wrap().items_center().gap_1p5();
    for (known_only, label) in [(false, "Everyone"), (true, "Known contacts")] {
        let st = store.clone();
        pills = pills.child(pill(
            SharedString::from(format!("dir-known-{known_only}")),
            label,
            None,
            s.people_directory_known_only == known_only,
            p,
            move |cx| {
                st.update(cx, |st, cx| {
                    st.people_directory_known_only = known_only;
                    st.check_people_directory(cx);
                    cx.notify();
                });
            },
        ));
    }
    let many_coordinators = !one_coordinator && dir.coordinators.len() > 1;
    if many_coordinators {
        pills = pills.child(div().w(px(1.0)).h(px(14.0)).mx_0p5().bg(p.line));
        let all = std::iter::once((None, "All coordinators".to_string())).chain(
            dir.coordinators
                .iter()
                .map(|(pk, label)| (Some(pk.clone()), label.clone())),
        );
        for (ix, (pk, label)) in all.enumerate() {
            let st = store.clone();
            let active = s.people_directory_coordinator == pk;
            let dot = pk.as_deref().map(coordinator_color);
            pills = pills.child(pill(
                SharedString::from(format!("dir-coord-{ix}")),
                label,
                dot,
                active,
                p,
                move |cx| {
                    let pk = pk.clone();
                    st.update(cx, |st, cx| {
                        st.people_directory_coordinator = pk;
                        cx.notify();
                    });
                },
            ));
        }
    }
    section = section.child(pills);

    if !dir.failed.is_empty() {
        section = section.child(
            div()
                .text_size(px(11.0))
                .text_color(p.danger)
                .child(format!("Couldn't reach {}.", dir.failed.join(", "))),
        );
    }

    if shown.is_empty() {
        let empty = if !options.query.is_empty() {
            "No one matches that search."
        } else if options.known_only {
            "No known contacts yet: they are the people you have a conversation with."
        } else if place == DirectoryPlace::CreateGroup {
            "No one else has a key package on your coordinators yet. You can make the group and invite people later."
        } else if invite {
            "No one else has a key package on this group's coordinator yet."
        } else {
            "No one else is discoverable on your coordinators yet. Ask them to publish a key package, or paste their npub above."
        };
        return section.child(note(empty, p)).into_any_element();
    }

    // Only the rows in sight are drawn, so a long list costs no more
    // than a short one, to show or to scroll.
    let ids: Rc<Vec<String>> = Rc::new(shown.iter().map(|p| p.contact.id.clone()).collect());
    let total = ids.len();
    let tallest = if place == DirectoryPlace::CreateGroup {
        380.0
    } else {
        300.0
    };
    let list_h = (total as f32 * ROW_HEIGHT).clamp(ROW_HEIGHT, tallest);
    let scrolls = total as f32 * ROW_HEIGHT > list_h;
    let handle = s.people_directory_list.clone();
    let rows = {
        let st = store.clone();
        let place = place.clone();
        let coordinator = on.coordinator.clone();
        let with_coordinator = many_coordinators && on.coordinator.is_none();
        let palette = *p;
        let ids = ids.clone();
        VirtualList::new("dir-list", total, move |range, _, app| {
            let s = st.read(app);
            let Some(dir) = s.people_directory.as_ref() else {
                return Vec::new();
            };
            range
                .filter_map(|ix| {
                    let id = ids.get(ix)?;
                    let person = dir.people.iter().find(|p| p.contact.id == *id)?;
                    Some(person_row(
                        s,
                        &st,
                        &place,
                        person,
                        coordinator.as_deref(),
                        with_coordinator,
                        can_act,
                        ix,
                        &palette,
                    ))
                })
                .collect::<Vec<_>>()
        })
        .track_scroll(&handle)
        .height(px(list_h))
        .bordered(false)
    };
    let mut frame = div()
        .relative()
        .w_full()
        .rounded_md()
        .border_1()
        .border_color(p.line)
        .bg(p.sunken)
        .py_1()
        .pl_1()
        .pr(px(if scrolls { 14.0 } else { 4.0 }))
        .child(rows);
    if scrolls {
        // A bar that is always there, so it is plain there is more.
        let offset = -f32::from(handle.0.borrow().base_handle.offset().y);
        let content_h = total as f32 * ROW_HEIGHT;
        let thumb_h = (list_h * list_h / content_h).max(28.0);
        let progress = (offset / (content_h - list_h).max(1.0)).clamp(0.0, 1.0);
        let thumb_top = 4.0 + progress * (list_h - thumb_h);
        frame = frame
            .child(
                div()
                    .absolute()
                    .top(px(4.0))
                    .right(px(4.0))
                    .w(px(6.0))
                    .h(px(list_h))
                    .rounded_full()
                    .bg(p.line),
            )
            .child(
                div()
                    .absolute()
                    .top(px(thumb_top))
                    .right(px(4.0))
                    .w(px(6.0))
                    .h(px(thumb_h))
                    .rounded_full()
                    .bg(p.muted),
            );
    }
    section = section.child(frame);
    if scrolls {
        section = section.child(note(
            format!("{total} listed · scroll the list for more"),
            p,
        ));
    }
    section.into_any_element()
}

/// One person, and what can be done for them.
#[allow(clippy::too_many_arguments)]
fn person_row(
    s: &HushroomStore,
    store: &Entity<HushroomStore>,
    place: &DirectoryPlace,
    person: &DirectoryPerson,
    coordinator: Option<&str>,
    with_coordinator: bool,
    can_act: bool,
    ix: usize,
    p: &HushroomPalette,
) -> gpui::AnyElement {
    let avatar = person
        .contact
        .avatar
        .as_deref()
        .and_then(|u| s.images.get_or_queue(u, &s.app.state.pictures));
    let state = person.state(coordinator);
    // Without a profile the name is already the short npub: the second
    // line says what the coordinators hold for them instead.
    let mut detail: Vec<String> = Vec::new();
    if person.named {
        detail.push(short_id(&person.contact.detail));
    }
    match &state {
        RowState::Ready(_) => {
            detail.push(format!(
                "{} key package{}",
                person.packages,
                if person.packages == 1 { "" } else { "s" }
            ));
            if person.last_resort_only {
                detail.push("last resort".into());
            }
            if *place == DirectoryPlace::CreateGroup {
                // Where they can be added from, the hosting one first.
                let hosting = s.create_group_hosting();
                let labels = s
                    .people_directory
                    .as_ref()
                    .map(|d| d.coordinators.as_slice())
                    .unwrap_or_default();
                let mut on: Vec<(bool, String)> = person
                    .coordinators
                    .iter()
                    .map(|c| {
                        let c = c.to_ascii_lowercase();
                        let label = labels
                            .iter()
                            .find(|(pk, _)| *pk == c)
                            .map(|(_, l)| l.clone())
                            .unwrap_or_else(|| short_id(&c));
                        (hosting.as_deref() == Some(c.as_str()), label)
                    })
                    .collect();
                on.sort_by_key(|(here, _)| !*here);
                let here = on.first().is_some_and(|(here, _)| *here);
                let names: Vec<String> = on.into_iter().map(|(_, l)| l).collect();
                detail.push(if here {
                    format!("on {}", names.join(", "))
                } else {
                    format!("only on {}", names.join(", "))
                });
            } else if with_coordinator {
                detail.push(person.coordinator_label.clone());
            }
        }
        RowState::Checking => detail.push("Checking your coordinators…".into()),
        RowState::Unanswered => detail.push("Not listed by the coordinators that answered".into()),
        RowState::Unreachable => detail.push(
            match place {
                DirectoryPlace::NewDm => "No key package on your coordinators",
                DirectoryPlace::Invite(_) => "No key package on this group's coordinator",
                DirectoryPlace::CreateGroup => "No key package on your coordinators",
            }
            .into(),
        ),
    }
    let picked = *place == DirectoryPlace::CreateGroup
        && s.create_group_members.contains(&person.contact.id);
    let label = match place {
        DirectoryPlace::NewDm => "Message",
        DirectoryPlace::Invite(_) => "Invite",
        DirectoryPlace::CreateGroup if picked => "Added",
        DirectoryPlace::CreateGroup => "Add",
    };
    let ready_on = match &state {
        RowState::Ready(on) => Some(on.clone()),
        _ => None,
    };
    let st = store.clone();
    let place = place.clone();
    let target = person.contact.id.clone();
    let row_hover = p.row_hover;
    let reachable = ready_on.is_some();
    div()
        .w_full()
        .h(px(ROW_HEIGHT))
        .px_2()
        .rounded_md()
        .flex()
        .items_center()
        .gap_2()
        .hover(move |d| d.bg(row_hover))
        .child(
            div()
                .when(!reachable, |d| d.opacity(0.55))
                .child(render_avatar(
                    avatar,
                    &person.contact.name,
                    28.0,
                    None,
                    None,
                    p.panel,
                    p,
                )),
        )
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
                        .min_w_0()
                        .child(
                            div()
                                .min_w_0()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if reachable { p.text } else { p.muted })
                                .truncate()
                                .child(person.contact.name.clone()),
                        )
                        .when(person.known, |d| {
                            d.child(
                                div()
                                    .flex_none()
                                    .px_1()
                                    .rounded_sm()
                                    .bg(p.accent_soft)
                                    .text_size(px(9.0))
                                    .text_color(p.accent)
                                    .child("Known"),
                            )
                        }),
                )
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(p.muted)
                        .truncate()
                        .child(detail.join(" · ")),
                ),
        )
        .child(
            Button::new(SharedString::from(format!("dir-act-{ix}")), label)
                .size(ButtonSize::Xs)
                .variant(if picked {
                    ButtonVariant::Default
                } else {
                    ButtonVariant::Secondary
                })
                .when(picked, |b| b.icon(Lucide::Check))
                // Someone picked can always be left out again.
                .disabled(!can_act || (!reachable && !picked))
                .on_click(move |_, _, cx| {
                    if place == DirectoryPlace::CreateGroup {
                        st.update(cx, |st, cx| {
                            st.toggle_create_group_member(&target);
                            cx.notify();
                        });
                        return;
                    }
                    let Some(on) = ready_on.clone() else {
                        return;
                    };
                    st.update(cx, |st, cx| match &place {
                        DirectoryPlace::NewDm => {
                            st.cordn_cmd(
                                CordnCommand::StartDm {
                                    target: target.clone(),
                                    coordinator: Some(on),
                                },
                                cx,
                            );
                            st.dispatch(Action::CloseJoin, cx);
                            toast_info("Starting encrypted DM...", None::<&str>, cx);
                        }
                        DirectoryPlace::Invite(room) => {
                            st.cordn_cmd(
                                CordnCommand::InviteMembers {
                                    room: room.clone(),
                                    targets: vec![target.clone()],
                                },
                                cx,
                            );
                            toast_info(
                                "Sending invitation...",
                                Some("Fetching KeyPackage & posting MLS Welcome"),
                                cx,
                            );
                        }
                        DirectoryPlace::CreateGroup => {}
                    });
                }),
        )
        .into_any_element()
}

/// The coordinator the group being made will be on, each saying how many
/// of the people picked it can add, and who it can't.
pub fn render_hosting_picker(
    s: &HushroomStore,
    store: &Entity<HushroomStore>,
    p: &HushroomPalette,
) -> gpui::AnyElement {
    let coordinators = s
        .app
        .state
        .cordn
        .as_ref()
        .map(|c| c.coordinators.as_slice())
        .unwrap_or_default();
    let hosting = s.create_group_hosting();
    let mut pills = div().flex().flex_wrap().items_center().gap_1p5();
    for (ix, c) in coordinators.iter().enumerate() {
        let pk = c.pubkey.to_ascii_lowercase();
        let active = hosting.as_deref() == Some(pk.as_str());
        let picked = s.create_group_members.len();
        let label = format!(
            "{}{}{}",
            if c.label.trim().is_empty() {
                short_id(&c.npub)
            } else {
                c.label.trim().to_owned()
            },
            if c.is_default { " · default" } else { "" },
            if picked > 0 {
                format!(" · {} of {picked}", s.create_group_coverage(&pk))
            } else {
                String::new()
            }
        );
        let st = store.clone();
        let chosen = c.pubkey.clone();
        pills = pills.child(pill(
            SharedString::from(format!("cg-host-{ix}")),
            label,
            Some(coordinator_color(&pk)),
            active,
            p,
            move |cx| {
                st.update(cx, |st, cx| {
                    st.create_group_coordinator = Some(chosen.clone());
                    cx.notify();
                });
            },
        ));
    }
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_1p5()
        .child(
            div()
                .text_size(px(11.0))
                .font_weight(FontWeight::BOLD)
                .text_color(p.muted)
                .child("HOSTING ON"),
        )
        .child(if coordinators.is_empty() {
            note("Add a coordinator first, in the Coordinator tab.", p).into_any_element()
        } else {
            pills.into_any_element()
        })
        .children(hosting.as_deref().and_then(|on| {
            let missing = s.create_group_missing_on(on)?;
            if missing.is_empty() {
                return None;
            }
            let names = missing
                .iter()
                .take(3)
                .map(|p| p.contact.name.clone())
                .collect::<Vec<_>>()
                .join(", ");
            let more = missing.len().saturating_sub(3);
            Some(
                div()
                    .text_size(px(11.0))
                    .text_color(p.danger)
                    .child(format!(
                        "{names}{} {} no key package here and won't be added. A group lives on one coordinator: pick one they are all on, or ask them to publish a key package on this one.",
                        if more > 0 { format!(" and {more} more") } else { String::new() },
                        if missing.len() == 1 { "has" } else { "have" },
                    )),
            )
        }))
        .into_any_element()
}

/// The Create Group form's admins: the members picked, each of whom can be
/// made one. This account always is.
pub fn render_admin_picker(
    s: &HushroomStore,
    store: &Entity<HushroomStore>,
    p: &HushroomPalette,
) -> gpui::AnyElement {
    let section = div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_1p5()
        .child(
            div()
                .text_size(px(11.0))
                .font_weight(FontWeight::BOLD)
                .text_color(p.muted)
                .child("ADMINS"),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(p.muted)
                .child("You are always an admin. Admins can add and remove people and change the group's settings."),
        );
    if s.create_group_members.is_empty() {
        return section
            .child(note("Add members first to choose admins.", p))
            .into_any_element();
    }
    let people = s
        .people_directory
        .as_ref()
        .map(|d| d.people.as_slice())
        .unwrap_or_default();
    let mut pills = div().flex().flex_wrap().items_center().gap_1p5();
    for (ix, pk) in s.create_group_members.iter().enumerate() {
        let name = people
            .iter()
            .find(|p| p.contact.id == *pk)
            .map(|p| p.contact.name.clone())
            .unwrap_or_else(|| {
                short_id(&hushroom_core::cordn::encode_npub(pk).unwrap_or_else(|| pk.clone()))
            });
        let admin = s.create_group_admins.contains(pk);
        let st = store.clone();
        let pk = pk.clone();
        pills = pills.child(pill(
            SharedString::from(format!("cg-admin-{ix}")),
            if admin { format!("★ {name}") } else { name },
            None,
            admin,
            p,
            move |cx| {
                st.update(cx, |st, cx| {
                    st.toggle_create_group_admin(&pk);
                    cx.notify();
                });
            },
        ));
    }
    section
        .child(pills)
        .when(s.create_group_members.len() == 1, |d| {
            d.child(note(
                "With one other person in it, the group shows as a direct message.",
                p,
            ))
        })
        .into_any_element()
}

/// A filter that is on or off.
fn pill(
    id: SharedString,
    label: impl Into<SharedString>,
    dot: Option<Hsla>,
    active: bool,
    p: &HushroomPalette,
    on_click: impl Fn(&mut App) + 'static,
) -> gpui::AnyElement {
    let hover = p.text;
    div()
        .id(id)
        .px_2()
        .py_0p5()
        .rounded_full()
        .border_1()
        .border_color(if active { p.accent } else { p.line })
        .when(active, |d| d.bg(p.accent_soft))
        .flex()
        .items_center()
        .gap_1p5()
        .text_size(px(11.0))
        .text_color(if active { p.text } else { p.muted })
        .hover(move |d| d.text_color(hover))
        .when_some(dot, |d, color| {
            d.child(div().size(px(7.0)).rounded_full().bg(color))
        })
        .child(label.into())
        .on_click(move |_, _, cx| on_click(cx))
        .into_any_element()
}

/// A steady colour for a coordinator, from its key.
fn coordinator_color(pk: &str) -> Hsla {
    let hue = pk
        .bytes()
        .fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(u32::from(b)))
        % 360;
    gpui::hsla(hue as f32 / 360.0, 0.55, 0.55, 1.0)
}

fn note(text: impl Into<SharedString>, p: &HushroomPalette) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap_1p5()
        .text_size(px(11.0))
        .text_color(p.muted)
        .child(Icon::new(Lucide::Info).size(px(12.0)).color(p.muted))
        .child(div().flex_1().min_w_0().child(text.into()))
}
