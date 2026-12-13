//! "Message someone": the people with a key package on the account's
//! coordinators, in the New DM dialog. Picking one starts a DM on the
//! coordinator their key package is on. A group's invite popover lists
//! the ones on its coordinator who are not in it yet.

use std::collections::HashSet;

use gpui::{App, Entity, FontWeight, SharedString, div, prelude::*, px};
use hushroom_core::{
    application::Action,
    chat::CordnCommand,
    people_directory::{self, Directory, DirectoryPerson},
};
use kit::icons::{Icon, Lucide};
use kit::primitives::Side;
use kit::scroll::SmoothScrollViewport;
use kit::text::Input;
use kit::ui::{Button, ButtonSize, ButtonVariant, toast_info};

use crate::ui::{
    store::HushroomStore,
    theme::HushroomPalette,
    views::common::{icon_btn, render_avatar, short_id},
};

/// The most people shown at once. Each row asks for its picture as it is
/// drawn, so a long list is narrowed with the filter instead.
const SHOWN_AT_MOST: usize = 100;

/// Past this many people, a filter box shows.
const FILTER_FROM: usize = 8;

const ROW_HEIGHT: f32 = 40.0;

impl HushroomStore {
    /// Asks the coordinators again who can be messaged, setting aside what
    /// an earlier look found.
    pub fn look_up_people_directory(&mut self, cx: &mut gpui::Context<Self>) {
        self.people_directory_count += 1;
        let request = self.people_directory_count;
        self.people_directory_asked = Some(request);
        self.people_directory = None;
        self.people_directory_filter
            .update(cx, |i, cx| i.set_content("", cx));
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

    /// Keeps an answer to the latest look, and drops any other.
    pub fn people_directory_came(&mut self, found: Directory) {
        if self.people_directory_asked == Some(found.request) {
            self.people_directory = Some(found);
        }
    }

    /// No look is wanted any more, as when the dialog closes.
    pub fn forget_people_directory(&mut self) {
        self.people_directory_asked = None;
        self.people_directory = None;
    }
}

/// The "Message someone" section of the New DM dialog.
pub fn render_people_directory(
    s: &HushroomStore,
    store: &Entity<HushroomStore>,
    p: &HushroomPalette,
    cx: &App,
) -> gpui::AnyElement {
    let heading = div().flex().items_center().justify_between().gap_2().child(
        div()
            .text_size(px(11.0))
            .font_weight(FontWeight::BOLD)
            .text_color(p.muted)
            .child("MESSAGE SOMEONE"),
    );
    let mut section = div().w_full().min_w_0().flex().flex_col().gap_1p5();

    let Some(found) = s.people_directory.as_ref() else {
        let st_retry = store.clone();
        let asked = s.people_directory_asked.is_some();
        return section
            .child(heading)
            .child(if asked {
                note("Looking on your coordinators…", p).into_any_element()
            } else {
                Button::new("dir-look", "Find people on your coordinators")
                    .size(ButtonSize::Xs)
                    .variant(ButtonVariant::Secondary)
                    .icon(Lucide::Users)
                    .on_click(move |_, _, cx| {
                        st_retry.update(cx, |st, cx| st.look_up_people_directory(cx));
                    })
                    .into_any_element()
            })
            .into_any_element();
    };

    let query = s.people_directory_filter.read(cx).content.trim().to_owned();
    let matching: Vec<_> = people_directory::filter(&found.people, &query).collect();
    let total = found.people.len();
    let matching_count = matching.len();
    let shown = matching_count.min(SHOWN_AT_MOST);
    let many_coordinators = s
        .app
        .state
        .cordn
        .as_ref()
        .is_some_and(|c| c.coordinators.len() > 1);

    let count = if query.is_empty() {
        format!(
            "{total} {}{}",
            if total == 1 { "person" } else { "people" },
            if found.naming {
                " · finding names…"
            } else {
                ""
            }
        )
    } else {
        format!("{matching_count} of {total}")
    };
    let st_refresh = store.clone();
    section = section.child(
        heading.child(
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .child(div().text_size(px(11.0)).text_color(p.muted).child(count))
                .child(icon_btn(
                    "dir-refresh",
                    Lucide::RefreshCw,
                    "Look again",
                    false,
                    Side::Top,
                    p,
                    move |_, cx| {
                        st_refresh.update(cx, |st, cx| st.look_up_people_directory(cx));
                    },
                )),
        ),
    );

    if total > FILTER_FROM {
        let st_filter = store.clone();
        section = section.child(
            Input::new("dir-filter")
                .state(&s.people_directory_filter)
                .placeholder("Filter by name or key")
                .on_change(move |_, _, cx| {
                    st_filter.update(cx, |_, cx| cx.notify());
                }),
        );
    }

    if !found.failed.is_empty() {
        section = section.child(
            div()
                .text_size(px(11.0))
                .text_color(p.danger)
                .child(format!("Couldn't reach {}.", found.failed.join(", "))),
        );
    }

    if total == 0 {
        return section
            .child(note(
                "No one else is discoverable on your coordinators yet. Ask them to publish a key package, or paste their npub above.",
                p,
            ))
            .into_any_element();
    }
    if matching.is_empty() {
        return section
            .child(note("No one matches that filter.", p))
            .into_any_element();
    }

    let rows = matching
        .into_iter()
        .take(SHOWN_AT_MOST)
        .enumerate()
        .map(|(ix, person)| {
            let st_dm = store.clone();
            let target = person.contact.id.clone();
            let coordinator = person.coordinator.clone();
            person_row(
                s,
                person,
                many_coordinators,
                SharedString::from(format!("dir-dm-{ix}")),
                "Message",
                false,
                p,
                move |cx| {
                    st_dm.update(cx, |st, cx| {
                        st.cordn_cmd(
                            CordnCommand::StartDm {
                                target: target.clone(),
                                coordinator: Some(coordinator.clone()),
                            },
                            cx,
                        );
                        st.dispatch(Action::CloseJoin, cx);
                        toast_info("Starting encrypted DM...", None::<&str>, cx);
                    });
                },
            )
        })
        .collect::<Vec<_>>();

    section = section.child(
        div()
            .w_full()
            .h(px((shown as f32 * ROW_HEIGHT + 8.0).clamp(56.0, 248.0)))
            .rounded_md()
            .border_1()
            .border_color(p.line)
            .bg(p.sunken)
            .p_1()
            .flex()
            .flex_col()
            .child(
                SmoothScrollViewport::new("dir-vp", &s.people_directory_scroll)
                    .child(div().w_full().flex().flex_col().children(rows)),
            ),
    );
    if matching_count > SHOWN_AT_MOST {
        section = section.child(note(
            format!("Showing the newest {SHOWN_AT_MOST}. Filter to find someone else."),
            p,
        ));
    }
    section.into_any_element()
}

/// The people on a group's coordinator who are not in it yet, for its
/// invite popover: `already` are the people the popover lists above, and
/// `query` is what is typed in its invite box. Nothing when no one is.
#[allow(clippy::too_many_arguments)]
pub fn render_invite_directory(
    s: &HushroomStore,
    store: &Entity<HushroomStore>,
    room: &str,
    already: &HashSet<String>,
    query: &str,
    can_invite: bool,
    p: &HushroomPalette,
    cx: &App,
) -> Option<gpui::AnyElement> {
    let _ = cx;
    let found = s.people_directory.as_ref()?;
    let coordinator = s
        .app
        .state
        .cordn
        .as_ref()?
        .room_details
        .get(room)?
        .coordinator
        .to_ascii_lowercase();
    let state = &s.app.state;
    let members: HashSet<String> = state
        .selected_room()
        .and_then(|r| r.person.clone())
        .into_iter()
        .chain(
            state
                .members
                .iter()
                .flatten()
                .flat_map(|m| m.iter().map(|m| m.id.clone())),
        )
        .map(|id| id.to_ascii_lowercase())
        .collect();
    let invitable: Vec<_> = people_directory::filter(&found.people, query)
        .filter(|person| {
            let pk = person.contact.id.as_str();
            person.coordinators.iter().any(|c| *c == coordinator)
                && !members.contains(pk)
                && !already.contains(pk)
        })
        .collect();
    if invitable.is_empty() {
        return None;
    }
    let shown = invitable.len().min(SHOWN_AT_MOST);
    let rows = invitable
        .into_iter()
        .take(SHOWN_AT_MOST)
        .enumerate()
        .map(|(ix, person)| {
            let st_inv = store.clone();
            let room = room.to_owned();
            let target = person.contact.id.clone();
            person_row(
                s,
                person,
                false,
                SharedString::from(format!("inv-dir-{ix}")),
                "Invite",
                !can_invite,
                p,
                move |cx| {
                    st_inv.update(cx, |st, cx| {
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
                    });
                },
            )
        })
        .collect::<Vec<_>>();
    Some(
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_size(px(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.secondary)
                    .child("On this group's coordinator"),
            )
            .child(
                div()
                    .w_full()
                    .h(px((shown as f32 * ROW_HEIGHT).clamp(ROW_HEIGHT, 184.0)))
                    .flex()
                    .flex_col()
                    .child(
                        SmoothScrollViewport::new("inv-dir-vp", &s.people_directory_scroll)
                            .child(div().w_full().pr_2().flex().flex_col().children(rows)),
                    ),
            )
            .into_any_element(),
    )
}

/// One person, with a button that does `act`.
#[allow(clippy::too_many_arguments)]
fn person_row(
    s: &HushroomStore,
    person: &DirectoryPerson,
    with_coordinator: bool,
    button_id: SharedString,
    button_label: &'static str,
    disabled: bool,
    p: &HushroomPalette,
    act: impl Fn(&mut App) + 'static,
) -> gpui::AnyElement {
    let avatar = person
        .contact
        .avatar
        .as_deref()
        .and_then(|u| s.images.get_or_queue(u, &s.app.state.pictures));
    let mut detail = short_id(&person.contact.detail);
    if with_coordinator {
        detail = format!("{detail} · {}", person.coordinator_label);
    }
    let row_hover = p.row_hover;
    div()
        .w_full()
        .h(px(ROW_HEIGHT))
        .px_2()
        .rounded_md()
        .flex()
        .items_center()
        .gap_2()
        .hover(move |d| d.bg(row_hover))
        .child(render_avatar(
            avatar,
            &person.contact.name,
            26.0,
            None,
            None,
            p.panel,
            p,
        ))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text)
                        .truncate()
                        .child(person.contact.name.clone()),
                )
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(p.muted)
                        .truncate()
                        .child(detail),
                ),
        )
        .child(
            Button::new(button_id, button_label)
                .size(ButtonSize::Xs)
                .variant(ButtonVariant::Secondary)
                .disabled(disabled)
                .on_click(move |_, _, cx| act(cx)),
        )
        .into_any_element()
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
