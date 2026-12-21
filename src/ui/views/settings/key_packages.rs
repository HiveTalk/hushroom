//! Settings -> Key Packages: what each coordinator would hand to someone
//! inviting this account, and what this device holds to open the
//! invitation with.

use gpui::{App, Entity, SharedString, div, prelude::*, rems};
use hushroom_core::chat::{CoordinatorKeyPackages, CordnCommand, CordnCoordinator, KeyPackageView};
use kit::icons::Lucide;
use kit::ui::{Alert, Badge, BadgeVariant, Button, ButtonSize, ButtonVariant, Card, CardDensity};
use std::collections::HashSet;

use crate::ui::{store::HushroomStore, theme::HushroomPalette, views::common::short_id};

/// What the page says of one package, under its reference.
pub fn standing(package: &KeyPackageView) -> &'static str {
    match (
        package.last_resort,
        package.published,
        package.here,
        package.used,
    ) {
        (true, true, true, _) => {
            "The coordinator hands this out. Invitations made with it open here."
        }
        (true, true, false, _) => {
            "The coordinator hands this out. Another device holds it, so invitations made with it open there."
        }
        (true, false, _, _) => {
            "An earlier last-resort package, kept so that invitations already made with it still open here."
        }
        (false, _, _, true) => "Used by an invitation you accepted.",
        (false, true, true, _) => "Waiting on the coordinator for the next person who invites you.",
        (false, true, false, _) => "On the coordinator, published by another device.",
        (false, false, _, _) => {
            "No longer on the coordinator: taken for an invitation that has not arrived, or taken back."
        }
    }
}

/// Whether a package can be removed from the page. The last-resort package
/// in use is replaced instead: without one, nobody could invite the
/// account, and Hushroom would publish another at its next start anyway.
pub fn removable(package: &KeyPackageView) -> bool {
    !(package.last_resort && package.published)
}

/// A last-resort key package on another device that the person has not
/// been asked about: whether this device should take its place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub coordinator: String,
    pub label: String,
    pub kp_ref: String,
}

impl Question {
    /// What [`HushroomStore::key_package_answers`] holds once it is answered.
    pub fn key(&self) -> String {
        format!("{}:{}", self.coordinator, self.kp_ref)
    }
}

/// The first coordinator's package to ask about, if any: one that the
/// person has neither left where it is before nor answered about just now.
pub fn question(coordinators: &[CordnCoordinator], answered: &HashSet<String>) -> Option<Question> {
    coordinators.iter().find_map(|c| {
        let answer = c.key_packages.as_ref()?;
        if !answer.elsewhere || answer.elsewhere_left {
            return None;
        }
        let theirs = answer
            .packages
            .iter()
            .find(|k| k.last_resort && k.published && !k.here)?;
        let question = Question {
            coordinator: c.pubkey.clone(),
            label: if c.label.is_empty() {
                short_id(&c.npub)
            } else {
                c.label.clone()
            },
            kp_ref: theirs.kp_ref.clone(),
        };
        (!answered.contains(&question.key())).then_some(question)
    })
}

fn package_row(
    id: String,
    coordinator: &str,
    package: &KeyPackageView,
    store: &Entity<HushroomStore>,
    p: &HushroomPalette,
) -> gpui::AnyElement {
    let kind = if package.last_resort {
        Badge::new("Last resort").variant(BadgeVariant::Outline)
    } else {
        Badge::new("One use").variant(BadgeVariant::Outline)
    };
    let made = u64::try_from(package.at / 1000)
        .ok()
        .filter(|at| *at > 0)
        .map(hushroom_core::clock::day);
    let remove = removable(package).then(|| {
        let st = store.clone();
        let coordinator = coordinator.to_owned();
        let kp_ref = package.kp_ref.clone();
        Button::new(SharedString::from(format!("{id}-rm")), "Remove")
            .size(ButtonSize::Xs)
            .variant(ButtonVariant::Ghost)
            .icon(Lucide::Trash2)
            .on_click(move |_, _, cx| {
                st.update(cx, |s, cx| {
                    s.cordn_cmd(
                        CordnCommand::RemoveKeyPackage {
                            coordinator: coordinator.clone(),
                            kp_ref: kp_ref.clone(),
                        },
                        cx,
                    );
                });
            })
    });
    div()
        .w_full()
        .px_2p5()
        .py_1p5()
        .rounded(p.scaled_radius(rems(0.375)))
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
                                .text_xs()
                                .text_color(p.text)
                                .child(short_id(&package.kp_ref)),
                        )
                        .child(kind)
                        .when_some(made, |d, made| {
                            d.child(div().text_xs().text_color(p.muted).child(made))
                        }),
                )
                .child(div().text_xs().text_color(p.muted).child(standing(package))),
        )
        .when_some(remove, |d, remove| d.child(remove))
        .into_any_element()
}

fn coordinator_card(
    ix: usize,
    label: String,
    pubkey: &str,
    answer: Option<&CoordinatorKeyPackages>,
    store: &Entity<HushroomStore>,
    p: &HushroomPalette,
) -> gpui::AnyElement {
    let command = |make: fn(String) -> CordnCommand| {
        let st = store.clone();
        let coordinator = pubkey.to_owned();
        move |_: &gpui::ClickEvent, _: &mut gpui::Window, cx: &mut App| {
            st.update(cx, |s, cx| s.cordn_cmd(make(coordinator.clone()), cx));
        }
    };
    let card = Card::compact().density(CardDensity::Compact).title(label);
    let Some(answer) = answer else {
        return card
            .description("Asking the coordinator…")
            .into_any_element();
    };
    let served_here = answer
        .packages
        .iter()
        .any(|k| k.last_resort && k.published && k.here);
    let used = answer.packages.iter().filter(|k| k.used).count();
    let asked = answer.error.is_none();
    let rows: Vec<gpui::AnyElement> = answer
        .packages
        .iter()
        .enumerate()
        .map(|(rix, package)| package_row(format!("kp-{ix}-{rix}"), pubkey, package, store, p))
        .collect();

    card.header_action(
        div()
            .flex()
            .items_center()
            .gap_1p5()
            .when(served_here, |d| {
                d.child(Badge::new("Invitations open here").variant(BadgeVariant::Success))
            })
            .when(answer.elsewhere, |d| {
                d.child(Badge::new("Open on another device").variant(BadgeVariant::Warning))
            }),
    )
    .when_some(answer.error.clone(), |card, error| {
        card.child(
            Alert::destructive()
                .title("Couldn't Ask the Coordinator")
                .description(format!(
                    "{error}. Below is what this device holds; what the coordinator lists is not known."
                )),
        )
    })
    .when(answer.elsewhere, |card| {
        card.child(
            Alert::default_variant()
                .title("Invitations Open on Another Device")
                .description(
                    "Another device, or an earlier installation of Hushroom, published the last-resort package this coordinator hands out. Invitations made with it do not open here. Using this device instead replaces it; invitations already sent may need to be sent again.",
                ),
        )
    })
    .when(asked && !served_here && !answer.elsewhere, |card| {
        card.child(
            Alert::default_variant()
                .title("No Last-Resort Package Published")
                .description(
                    "Nobody can invite you on this coordinator until one is published. Hushroom publishes one whenever it connects.",
                ),
        )
    })
    .when(!rows.is_empty(), |card| {
        card.child(div().w_full().flex().flex_col().gap_1p5().children(rows))
    })
    .footer(
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1p5()
            .when(asked && !served_here, |d| {
                d.child(
                    Button::new(
                        SharedString::from(format!("kp-{ix}-here")),
                        if answer.elsewhere {
                            "Use This Device"
                        } else {
                            "Publish Last-Resort Package"
                        },
                    )
                    .size(ButtonSize::Xs)
                    .icon(Lucide::Key)
                    .on_click(command(|coordinator| {
                        CordnCommand::UseThisDeviceForInvitations { coordinator }
                    })),
                )
            })
            .when(served_here, |d| {
                d.child(
                    Button::new(
                        SharedString::from(format!("kp-{ix}-replace")),
                        "Replace Last-Resort Package",
                    )
                    .size(ButtonSize::Xs)
                    .variant(ButtonVariant::Secondary)
                    .icon(Lucide::RefreshCw)
                    .on_click(command(|coordinator| {
                        CordnCommand::ReplaceLastResortKeyPackage { coordinator }
                    })),
                )
            })
            .child(
                Button::new(
                    SharedString::from(format!("kp-{ix}-make")),
                    "Make One-Use Package",
                )
                .size(ButtonSize::Xs)
                .variant(ButtonVariant::Secondary)
                .icon(Lucide::Plus)
                .on_click(command(|coordinator| CordnCommand::MakeKeyPackage {
                    coordinator,
                })),
            )
            .when(used > 0, |d| {
                d.child(
                    Button::new(
                        SharedString::from(format!("kp-{ix}-clear")),
                        format!("Clear {used} Used"),
                    )
                    .size(ButtonSize::Xs)
                    .variant(ButtonVariant::Ghost)
                    .on_click(command(|coordinator| {
                        CordnCommand::ClearUsedKeyPackages { coordinator }
                    })),
                )
            }),
    )
    .into_any_element()
}

pub fn render(store: &Entity<HushroomStore>, cx: &App) -> gpui::AnyElement {
    let p = cx.global::<HushroomPalette>().clone();
    let s = store.read(cx);
    let Some(ref snap) = s.app.state.cordn else {
        return Alert::default_variant()
            .title("Not Signed In")
            .description("Sign in to see this account's key packages.")
            .into_any_element();
    };
    let cards: Vec<gpui::AnyElement> = snap
        .coordinators
        .iter()
        .enumerate()
        .map(|(ix, c)| {
            let label = if c.label.is_empty() {
                short_id(&c.npub)
            } else {
                c.label.clone()
            };
            coordinator_card(ix, label, &c.pubkey, c.key_packages.as_ref(), store, &p)
        })
        .collect();
    let st_refresh = store.clone();

    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_4()
        .child(
            Alert::default_variant()
                .title("What Key Packages Are")
                .description(
                    "A key package is what someone needs to invite this account to a group. Each coordinator keeps a last-resort package for you and hands it out whenever no one-use package is left, so you can always be invited there. An invitation opens only on the device that holds the package it was made with. Removing a package does not affect groups you have already joined, and signing out takes this device's packages back from the coordinators.",
                ),
        )
        .child(
            div().flex().child(
                Button::new("kp-refresh", "Check Again")
                    .size(ButtonSize::Xs)
                    .variant(ButtonVariant::Secondary)
                    .icon(Lucide::RefreshCw)
                    .on_click(move |_, _, cx| {
                        st_refresh.update(cx, |s, cx| {
                            s.cordn_cmd(CordnCommand::RefreshKeyPackages, cx);
                        });
                    }),
            ),
        )
        .children(cards)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn package(last_resort: bool, published: bool, here: bool, used: bool) -> KeyPackageView {
        KeyPackageView {
            kp_ref: "ab".repeat(32),
            last_resort,
            here,
            published,
            used,
            at: 0,
        }
    }

    #[test]
    fn the_last_resort_package_in_use_is_the_only_one_that_cannot_be_removed() {
        assert!(!removable(&package(true, true, true, false)));
        assert!(!removable(&package(true, true, false, false)));
        assert!(removable(&package(true, false, true, false)));
        assert!(removable(&package(false, true, true, false)));
        assert!(removable(&package(false, true, false, false)));
        assert!(removable(&package(false, false, true, true)));
    }

    #[test]
    fn a_package_on_another_device_is_asked_about_once() {
        let theirs = package(true, true, false, false);
        let coordinator = |elsewhere: bool, left: bool| CordnCoordinator {
            pubkey: "c0".repeat(32),
            label: "Staircase".into(),
            key_packages: Some(CoordinatorKeyPackages {
                coordinator: "c0".repeat(32),
                packages: vec![theirs.clone()],
                error: None,
                elsewhere,
                elsewhere_left: left,
            }),
            ..Default::default()
        };
        let mut answered = HashSet::new();
        let asked = question(&[coordinator(true, false)], &answered).unwrap();
        assert_eq!(asked.label, "Staircase");
        assert_eq!(asked.kp_ref, theirs.kp_ref);

        // Not when it was left there before, when this device serves one,
        // or before the coordinator has answered at all.
        assert_eq!(question(&[coordinator(true, true)], &answered), None);
        assert_eq!(question(&[coordinator(false, false)], &answered), None);
        assert_eq!(question(&[CordnCoordinator::default()], &answered), None);

        // And not again once answered, while the answer is on its way.
        answered.insert(asked.key());
        assert_eq!(question(&[coordinator(true, false)], &answered), None);
    }

    #[test]
    fn a_package_says_where_invitations_made_with_it_open() {
        assert!(standing(&package(true, true, true, false)).contains("open here"));
        assert!(standing(&package(true, true, false, false)).contains("open there"));
        assert!(standing(&package(true, false, true, false)).contains("earlier"));
        assert!(standing(&package(false, false, true, true)).contains("Used"));
        assert!(standing(&package(false, true, true, false)).contains("Waiting"));
        assert!(standing(&package(false, true, false, false)).contains("another device"));
        assert!(standing(&package(false, false, true, false)).contains("No longer"));
    }
}
