//! What a person's profile card shows of their Nostr profile and of Cordn,
//! as the Cordn web app's profile page does: the banner across its top, their
//! name with their NIP-05 address, what they say about themselves, and the
//! groups this account shares with them.

use std::sync::Arc;

use gpui::{
    AnyElement, Entity, FontWeight, RenderImage, Role, SharedString, div, img, prelude::*, px, rems,
};
use hushroom_core::application::{Action, CommonGroup};
use kit::base::StateStyle;
use kit::icons::{Icon, Lucide};
use kit::ui::Pressable;

use crate::ui::{store::HushroomStore, theme::HushroomPalette, views::common::render_avatar};

/// How wide the card is: one column, as wide as the window allows up to this.
pub const CARD_WIDTH: f32 = 600.0;
/// How tall the banner is, and the plain strip when there is none.
const BANNER_HEIGHT: f32 = 180.0;
const STRIP_HEIGHT: f32 = 64.0;
/// How large the avatar is, and how far it reaches up over the banner.
pub const AVATAR_SIZE: f32 = 88.0;
pub const AVATAR_OVERLAP: f32 = 44.0;
/// How large a group's picture is in its row.
const GROUP_PICTURE: f32 = 40.0;

/// The banner across the card's top: their picture once it has come, a
/// strip of its height until then, and a lower plain strip for a profile
/// without one.
pub fn banner(
    url: Option<&str>,
    image: Option<Arc<RenderImage>>,
    p: &HushroomPalette,
) -> AnyElement {
    let height = if url.is_some() {
        BANNER_HEIGHT
    } else {
        STRIP_HEIGHT
    };
    div()
        .w_full()
        .h(px(height))
        .flex_shrink_0()
        .rounded_tl(p.scaled_radius(rems(0.5)))
        .rounded_tr(p.scaled_radius(rems(0.5)))
        .overflow_hidden()
        .bg(p.accent_soft)
        .when_some(image, |strip, image| {
            strip.child(
                img(image)
                    .size_full()
                    .rounded_tl(p.scaled_radius(rems(0.5)))
                    .rounded_tr(p.scaled_radius(rems(0.5)))
                    .object_fit(gpui::ObjectFit::Cover),
            )
        })
        .into_any_element()
}

/// Their name, and under it the NIP-05 address their profile gives.
pub fn name_and_address(name: &str, nip05: Option<&str>, p: &HushroomPalette) -> AnyElement {
    div()
        .px_2()
        .flex()
        .flex_col()
        .gap_0p5()
        .min_w_0()
        .child(
            div()
                .text_xl()
                .font_weight(FontWeight::BOLD)
                .text_color(p.text)
                .truncate()
                .child(name.to_owned()),
        )
        .when_some(nip05, |d, nip05| {
            d.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .min_w_0()
                    .text_xs()
                    .text_color(p.secondary)
                    .child(Icon::new(Lucide::AtSign).size(px(12.0)).color(p.muted))
                    .child(div().truncate().child(nip05.to_owned())),
            )
        })
        .into_any_element()
}

/// What they say about themselves, or that they say nothing.
pub fn about(bio: &str, p: &HushroomPalette) -> AnyElement {
    let bio = bio.trim();
    div()
        .w_full()
        .px_2()
        .text_sm()
        .map(|d| {
            if bio.is_empty() {
                d.text_color(p.muted)
                    .italic()
                    .child("No profile description")
            } else {
                d.text_color(p.text).child(bio.to_owned())
            }
        })
        .into_any_element()
}

/// The groups this account shares with them: how many, then one row each,
/// which opens the group. `None` while Cordn is still looking.
pub fn groups_in_common(
    groups: Option<&[CommonGroup]>,
    store: &Entity<HushroomStore>,
    s: &HushroomStore,
    p: &HushroomPalette,
) -> AnyElement {
    let count = groups.map(<[CommonGroup]>::len);
    let summary = match count {
        None => "Looking for groups you share…".to_owned(),
        Some(0) => "No groups in common".to_owned(),
        Some(1) => "Shared group".to_owned(),
        Some(_) => "Shared groups".to_owned(),
    };
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.text)
                .child(Icon::new(Lucide::Users).size(px(14.0)).color(p.secondary))
                .child("Groups in common"),
        )
        .child(
            div()
                .w_full()
                .px_3()
                .py_2()
                .rounded(p.scaled_radius(rems(0.5)))
                .bg(p.sunken)
                .border_1()
                .border_color(p.line)
                .flex()
                .items_baseline()
                .gap_2()
                .when_some(count, |d, count| {
                    d.child(
                        div()
                            .text_xl()
                            .font_weight(FontWeight::BOLD)
                            .text_color(p.text)
                            .child(count.to_string()),
                    )
                })
                .child(div().text_xs().text_color(p.secondary).child(summary)),
        )
        .children(
            groups
                .into_iter()
                .flatten()
                .enumerate()
                .map(|(ix, group)| group_row(ix, group, store, s, p)),
        )
        .into_any_element()
}

/// A group's row: its picture or mark, its name and its description.
fn group_row(
    ix: usize,
    group: &CommonGroup,
    store: &Entity<HushroomStore>,
    s: &HushroomStore,
    p: &HushroomPalette,
) -> AnyElement {
    let picture = group
        .picture
        .as_deref()
        .and_then(|url| s.images.get_or_queue(url, &s.app.state.pictures));
    let mark = match (picture, &group.mark) {
        (None, Some(mark)) => div()
            .w(px(GROUP_PICTURE))
            .h(px(GROUP_PICTURE))
            .flex_shrink_0()
            .rounded(p.scaled_radius(rems(0.5)))
            .bg(p.raised)
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(GROUP_PICTURE * 0.55))
            .text_color(p.text)
            .child(mark.clone())
            .into_any_element(),
        (picture, _) => render_avatar(
            picture,
            &group.name,
            GROUP_PICTURE,
            Some(8.0),
            None,
            p.panel,
            p,
        ),
    };
    let room = group.room.clone();
    let st = store.clone();
    let row_hover = p.row_hover;
    Pressable::new(SharedString::from(format!("prof-group-{ix}")))
        .role(Role::Button)
        .aria_label(format!("Open {}", group.name))
        .state_style(StateStyle::new().hover(move |st| st.bg(row_hover)))
        .w_full()
        .px_2()
        .py_2()
        .rounded(p.scaled_radius(rems(0.5)))
        .border_1()
        .border_color(p.line)
        .flex()
        .items_center()
        .gap_3()
        .on_click(move |_, _, cx| {
            st.update(cx, |s, cx| {
                s.dispatch(Action::CloseProfile, cx);
                s.dispatch(Action::Open(room.clone()), cx);
            });
        })
        .child(mark)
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
                        .gap_1()
                        .min_w_0()
                        .when(group.voice, |d| {
                            d.child(Icon::new(Lucide::Volume2).size(px(12.0)).color(p.secondary))
                        })
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text)
                                .truncate()
                                .child(group.name.clone()),
                        ),
                )
                .when(!group.description.is_empty(), |d| {
                    d.child(
                        div()
                            .text_xs()
                            .text_color(p.secondary)
                            .line_clamp(2)
                            .child(group.description.clone()),
                    )
                }),
        )
        .child(
            Icon::new(Lucide::ChevronRight)
                .size(px(14.0))
                .color(p.muted),
        )
        .into_any_element()
}
