//! Settings -> Appearance & Theme Studio:
//! - Anthos Handbook Curated & Shadcn Palettes (12 `BaseColor` families × Light & Dark split cards)
//! - Hushroom Signature Themes (12 built-in + Custom Theme Builder with `ColorPicker` per slot)
//! - Layout Geometry (`RadiusChoice`), Message Density (`Cozy` / `Compact`), Client Style (`Hushroom` Stream Rows vs `Classic` Chat Bubbles)
//! - UI Zoom (`75%..=150%`), Telemetry Status Bar toggle, and Clock & Date formatting.

use kit::core::{Appearance, Theme as AnthosTheme};
use kit::icons::{Icon, Lucide};
use kit::primitives::{ControlSize, Sizable};
use kit::text::Input;
use kit::ui::{
    Badge, BadgeVariant, Button, ButtonSize, ButtonVariant, Card, ColorPicker, ColorValue,
    GroupBoxVariant, SegmentItem, SegmentedControl, Select, SettingGroup, SettingItem, SettingPage,
    Slider, Switch, Text,
};
use kit::{StyleProfile, wcag_contrast};
use gpui::{rems, App, Entity, FontWeight, MouseButton, SharedString, Window, div, prelude::*, px};
use hushroom_core::clock::DateFormat;

use crate::ui::{
    layout_prefs::{AnthosBaseChoice, MessageDensity, RadiusChoice, SidebarLayout},
    store::HushroomStore,
    theme::{self, ClientStyle, CustomTheme, HushroomPalette},
    views::{
        common::{SegmentedTab, file_export_available, pick_file_async, save_file_async, segmented_tabs},
        settings::{labeled_field, toggle_row},
    },
};

pub fn render(store: &Entity<HushroomStore>, window: &mut Window, cx: &App) -> gpui::AnyElement {
    let _ = window;
    let p = cx.global::<HushroomPalette>().clone();
    let s = store.read(cx);

    let (active_id, _, _) = theme::lookup(s.layout.theme.as_deref(), &s.layout.custom_themes);
    let current_theme_id = s.layout.theme.clone();
    let use_anthos_palette = s.layout.use_anthos_palette;
    let anthos_base = s.layout.anthos_base;
    let anthos_dark = s.layout.anthos_is_dark();
    let custom_themes = s.layout.custom_themes.clone();
    let draft_opt = s.editing_theme_draft.clone();
    let name_input = s.custom_theme_name_input.clone();
    let filter_cat = s.theme_filter_cat;

    let style = s.layout.client_style;
    let density = s.layout.message_density;
    let sidebar_layout = s.layout.sidebar_layout;
    let radius = s.layout.radius_preset;
    let style_profile = s.layout.style_profile;
    let zoom = s.layout.zoom_pct();
    let show_status_bar = s.layout.show_status_bar();
    let twelve_h = s.layout.twelve_hour_clock;
    let clock_sec = s.layout.clock_seconds;
    let rad_idx = RadiusChoice::ALL
        .iter()
        .position(|c| *c == radius)
        .unwrap_or(3);
    let profile_idx = StyleProfile::ALL
        .iter()
        .position(|&sp| sp == style_profile)
        .unwrap_or(0);
    let date_idx = s.layout.date_format.map(|d| (d as usize) + 1).unwrap_or(0);

    let st_style = store.clone();
    let st_density = store.clone();
    let st_sidebar = store.clone();
    let st_zoom = store.clone();
    let st_zreset = store.clone();
    let st_rad = store.clone();
    let st_profile = store.clone();
    let st_status = store.clone();
    let st_12h = store.clone();
    let st_sec = store.clone();
    let st_df = store.clone();
    let st_new_custom = store.clone();
    let st_import = store.clone();

    let st_pol = store.clone();
    let st_cat = store.clone();

    #[derive(Clone)]
    struct SwatchChoice {
        id: String,
        label: &'static str,
        cat: u8, // 1 = Curated, 2 = Signature, 3 = Neutral
        dots: [gpui::Hsla; 3],
        selected: bool,
        anthos: Option<AnthosBaseChoice>,
    }

    let want_dark = p.dark;
    let appearance_mode = if want_dark {
        Appearance::Dark
    } else {
        Appearance::Light
    };

    let mut swatches: Vec<SwatchChoice> = Vec::new();
    for bt in theme::BUILT_IN {
        if bt.palette.dark != want_dark {
            continue;
        }
        swatches.push(SwatchChoice {
            id: bt.id.to_owned(),
            label: bt.name,
            cat: 2,
            dots: [bt.palette.chat, bt.palette.raised, bt.palette.accent],
            selected: !use_anthos_palette
                && (current_theme_id.as_deref() == Some(bt.id)
                    || (current_theme_id.is_none() && bt.id == active_id)),
            anthos: None,
        });
    }
    for choice in AnthosBaseChoice::ALL {
        let at = AnthosTheme::new(choice.into_base_color(), appearance_mode);
        let cat = if choice.is_curated() { 1 } else { 3 };
        swatches.push(SwatchChoice {
            id: format!("anthos-{}", choice.label().to_lowercase()),
            label: choice.label(),
            cat,
            dots: [at.background, at.secondary, at.primary],
            selected: use_anthos_palette
                && anthos_base == choice
                && anthos_dark == want_dark,
            anthos: Some(choice),
        });
    }

    let filtered_swatches: Vec<gpui::AnyElement> = swatches
        .into_iter()
        .filter(|sw| filter_cat == 0 || sw.cat == filter_cat)
        .enumerate()
        .map(|(ix, sw)| {
            let st_pick = store.clone();
            let sel = sw.selected;
            let anthos_opt = sw.anthos;
            let theme_id = sw.id.clone();
            div()
                .id(SharedString::from(format!("myc-sw-{ix}-{}", sw.id)))
                .h(px(if cfg!(any(target_os = "android", target_os = "ios")) { 44.0 } else { 36.0 }))
                .px_2p5()
                .rounded(p.scaled_radius(rems(0.375)))
                .bg(if sel { p.accent_soft } else { p.sunken })
                .border_1()
                .border_color(if sel { p.accent } else { p.line })
                .hover(|st| st.bg(p.hover))
                .flex()
                .items_center()
                .gap_2()
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    st_pick.update(cx, |st, cx| {
                        if let Some(choice) = anthos_opt {
                            st.select_anthos_palette(choice, want_dark, window, cx);
                        } else {
                            st.cycle_theme(Some(theme_id.clone()), window, cx);
                        }
                    });
                })
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap_0p5()
                        .child(swatch_dot(sw.dots[0]))
                        .child(swatch_dot(sw.dots[1]))
                        .child(swatch_dot(sw.dots[2])),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .font_weight(if sel {
                            FontWeight::BOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if sel { p.accent } else { p.text })
                        .truncate()
                        .child(sw.label),
                )
                .when(sel, |d| {
                    d.child(Icon::new(Lucide::Check).size(px(12.0)).color(p.accent))
                })
                .into_any_element()
        })
        .collect();

    let polarity_bar = segmented_tabs(
        "theme-polarity-tabs",
        vec![
            SegmentedTab::new("pol-light", "Light", !want_dark),
            SegmentedTab::new("pol-dark", "Dark", want_dark),
        ],
        &p,
        move |idx, window, cx| {
            let target_dark = idx == 1;
            st_pol.update(cx, |st, cx| {
                st.set_theme_polarity(target_dark, window, cx);
            });
        },
    );

    let cat_labels = ["All", "Curated", "Signature", "Neutral"];
    let cat_chips: Vec<gpui::AnyElement> = cat_labels
        .iter()
        .enumerate()
        .map(|(ix, &lbl)| {
            let active = filter_cat as usize == ix;
            let st_c = st_cat.clone();
            div()
                .id(SharedString::from(format!("theme-cat-chip-{ix}")))
                .px_2p5()
                .h(px(if cfg!(any(target_os = "android", target_os = "ios")) { 40.0 } else { 26.0 }))
                .rounded_full()
                .border_1()
                .border_color(if active { p.accent } else { p.line })
                .bg(if active { p.accent_soft } else { p.sunken })
                .flex()
                .items_center()
                .text_xs()
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if active { p.accent } else { p.secondary })
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    st_c.update(cx, |st, cx| {
                        st.theme_filter_cat = ix as u8;
                        cx.notify();
                    });
                })
                .child(lbl)
                .into_any_element()
        })
        .collect();

    // Saved Custom theme pills
    let custom_rows: Vec<gpui::AnyElement> = custom_themes
        .iter()
        .enumerate()
        .map(|(ix, ct)| {
            let is_sel =
                !use_anthos_palette && current_theme_id.as_deref() == Some(ct.id.as_str());
            let st_use = store.clone();
            let st_edit = store.clone();
            let st_del = store.clone();
            let cid = ct.id.clone();
            let cid_e = ct.id.clone();
            let ct_clone = ct.clone();
            let cid_d = ct.id.clone();
            let cid_x = ct.id.clone();
            let st_export = store.clone();
            let export_name = crate::ui::cordn_theme::file_name(&ct.name);
            let can_export = ct.twin.is_some();

            div()
                .w_full()
                .p_2()
                .rounded(p.scaled_radius(rems(0.375)))
                .bg(p.sunken)
                .border_1()
                .border_color(if is_sel { p.accent } else { p.line })
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(swatch_dot(ct.palette.accent))
                        .child(swatch_dot(ct.palette.chat))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text)
                                .child(ct.name.clone()),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            Button::new(SharedString::from(format!("ct-use-{ix}")), "Apply")
                                .size(ButtonSize::Xs)
                                .variant(if is_sel {
                                    ButtonVariant::Default
                                } else {
                                    ButtonVariant::Secondary
                                })
                                .on_click(move |_, window, cx| {
                                    st_use.update(cx, |st, cx| {
                                        st.cycle_theme(Some(cid.clone()), window, cx);
                                    });
                                }),
                        )
                        .child(
                            Button::new(SharedString::from(format!("ct-edit-{ix}")), "Edit")
                                .size(ButtonSize::Xs)
                                .variant(ButtonVariant::Ghost)
                                .on_click(move |_, _, cx| {
                                    st_edit.update(cx, |st, cx| {
                                        st.editing_theme_id = Some(cid_e.clone());
                                        st.editing_theme_draft = Some(ct_clone.clone());
                                        let name = ct_clone.name.clone();
                                        st.custom_theme_name_input
                                            .update(cx, |i, cx| i.set_content(name, cx));
                                        cx.notify();
                                    });
                                }),
                        )
                        .when(can_export && file_export_available(), |d| {
                            d.child(
                                Button::new(SharedString::from(format!("ct-export-{ix}")), "Export")
                                    .size(ButtonSize::Xs)
                                    .variant(ButtonVariant::Ghost)
                                    .on_click(move |_, _, cx| {
                                        let id = cid_x.clone();
                                        save_file_async(
                                            "Export theme",
                                            export_name.clone(),
                                            &st_export,
                                            cx,
                                            move |path, st, cx| st.export_cordn_theme(&id, &path, cx),
                                        );
                                    }),
                            )
                        })
                        .child(
                            Button::new(SharedString::from(format!("ct-del-{ix}")), "Delete")
                                .size(ButtonSize::Xs)
                                .variant(ButtonVariant::Destructive)
                                .on_click(move |_, window, cx| {
                                    st_del.update(cx, |st, cx| {
                                        st.layout.delete_custom_theme(&cid_d);
                                        st.apply_theme_globals(window, cx);
                                        st.schedule_save_layout(cx);
                                        cx.notify();
                                    });
                                }),
                        ),
                )
                .into_any_element()
        })
        .collect();

    // Active Custom Theme Draft Editor
    let custom_editor_el: Option<gpui::AnyElement> = draft_opt.map(|draft| {
        let st_save = store.clone();
        let st_cancel = store.clone();
        let st_dark = store.clone();
        let dark_flag = draft.palette.dark;
        // A theme with both a light and a dark set keeps each in its own mode:
        // the light and dark switch picks between them.
        let paired = draft.twin.is_some();

        let slot_pickers: Vec<gpui::AnyElement> = HushroomPalette::SLOT_NAMES
            .iter()
            .enumerate()
            .filter_map(|(six, sname)| {
                let col = draft.palette.slot(six)?;
                let st_col = store.clone();
                let cv = ColorValue::new(col.h, col.s, col.l, col.a);
                Some(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .p_2()
                        .rounded(p.scaled_radius(rems(0.375)))
                        .bg(p.sunken)
                        .border_1()
                        .border_color(p.line)
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text)
                                .child(sname.to_uppercase()),
                        )
                        .child(
                            ColorPicker::new(SharedString::from(format!("ct-slot-{six}")), cv)
                                .popover(true)
                                .on_change(move |next, _, cx| {
                                    st_col.update(cx, |st, cx| {
                                        if let Some(ref mut d) = st.editing_theme_draft {
                                            d.palette.set_slot(six, next.to_hsla());
                                            cx.notify();
                                        }
                                    });
                                }),
                        )
                        .into_any_element(),
                )
            })
            .collect();

        Card::compact()
            .title("Custom Theme Editor")
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_2p5()
                    .child(labeled_field(
                        "Theme Name",
                        Input::new("ct-name-in")
                            .state(&name_input)
                            .placeholder("My Custom Palette"),
                        &p,
                    ))
                    .when(!paired, |d| d.child(toggle_row(
                        "ct-dark-sw",
                        "Dark Mode Surfaces",
                        "Controls dark/light theme polarity.",
                        dark_flag,
                        &p,
                        move |checked, _, cx| {
                            st_dark.update(cx, |st, cx| {
                                if let Some(ref mut d) = st.editing_theme_draft {
                                    d.palette.dark = checked;
                                    cx.notify();
                                }
                            });
                        },
                    )))
                    .child(
                        div()
                            .w_full()
                            .grid()
                            .grid_cols(2)
                            .gap_2()
                            .children(slot_pickers),
                    ),
            )
            .footer(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("ct-save-btn", "Save & Apply")
                            .size(ButtonSize::Sm)
                            .on_click(move |_, window, cx| {
                                st_save.update(cx, |st, cx| {
                                    if let Some(mut d) = st.editing_theme_draft.take() {
                                        let typed = st
                                            .custom_theme_name_input
                                            .read(cx)
                                            .content
                                            .trim()
                                            .to_owned();
                                        if !typed.is_empty() {
                                            d.name = typed;
                                        }
                                        let id = d.id.clone();
                                        if let Some(existing) =
                                            st.layout.custom_themes.iter_mut().find(|c| c.id == id)
                                        {
                                            *existing = d;
                                        } else {
                                            st.layout.custom_themes.push(d);
                                        }
                                        st.editing_theme_id = None;
                                        st.cycle_theme(Some(id), window, cx);
                                    }
                                });
                            }),
                    )
                    .child(
                        Button::new("ct-cancel-btn", "Cancel")
                            .size(ButtonSize::Sm)
                            .variant(ButtonVariant::Ghost)
                            .on_click(move |_, _, cx| {
                                st_cancel.update(cx, |st, cx| {
                                    st.editing_theme_id = None;
                                    st.editing_theme_draft = None;
                                    cx.notify();
                                });
                            }),
                    ),
            )
            .into_any_element()
    });

    let theme_group = SettingGroup::new()
        .title("Theme & Color Mode")
        .description("Switch between Light and Dark polarity, then pick a compact palette preset.")
        .variant(GroupBoxVariant::Outline)
        .item(SettingItem::custom(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_3()
                .child(polarity_bar)
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_1p5()
                        .children(cat_chips),
                )
                .child(
                    div()
                        .w_full()
                        .grid()
                        .grid_cols(4)
                        .gap_2()
                        .children(filtered_swatches),
                )
                .child({
                    let accent_surface = wcag_contrast(p.accent, p.chat);
                    let on_accent = wcag_contrast(p.on_accent, p.accent);
                    let grade = |ratio: f32| -> (&'static str, BadgeVariant) {
                        if ratio >= 7.0 {
                            ("AAA", BadgeVariant::Success)
                        } else if ratio >= 4.5 {
                            ("AA", BadgeVariant::Success)
                        } else if ratio >= 3.0 {
                            ("AA Large", BadgeVariant::Warning)
                        } else {
                            ("Low", BadgeVariant::Destructive)
                        }
                    };
                    let (surf_lbl, surf_var) = grade(accent_surface);
                    let (ink_lbl, ink_var) = grade(on_accent);
                    div()
                        .w_full()
                        .px_3()
                        .py_2()
                        .rounded(p.scaled_radius(rems(0.375)))
                        .bg(p.sunken)
                        .border_1()
                        .border_color(p.line)
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .px_2()
                                        .py_0p5()
                                        .rounded(p.scaled_radius(rems(0.25)))
                                        .bg(p.accent)
                                        .child(
                                            Text::label("Aa")
                                                .weight(FontWeight::BOLD)
                                                .color(p.on_accent),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(p.secondary)
                                        .child("Seed-Accent WCAG Contrast"),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_3()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(p.muted)
                                                .child("Accent / Surface"),
                                        )
                                        .child(
                                            Text::metric(format!("{accent_surface:.2}:1"))
                                                .text_size(px(11.5))
                                                .weight(FontWeight::BOLD)
                                                .color(p.text),
                                        )
                                        .child(
                                            Badge::new(surf_lbl)
                                                .size(ControlSize::Xs)
                                                .variant(surf_var),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(p.muted)
                                                .child("On-Accent / Accent"),
                                        )
                                        .child(
                                            Text::metric(format!("{on_accent:.2}:1"))
                                                .text_size(px(11.5))
                                                .weight(FontWeight::BOLD)
                                                .color(p.text),
                                        )
                                        .child(
                                            Badge::new(ink_lbl)
                                                .size(ControlSize::Xs)
                                                .variant(ink_var),
                                        ),
                                ),
                        )
                })
                .child(
                    div()
                        .w_full()
                        .pt_1()
                        .border_t_1()
                        .border_color(p.line)
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.secondary)
                                .child("Custom Themes"),
                        )
                        .child(
                            div().flex().items_center().gap_1p5().child(
                                Button::new("ct-import-btn", "Import Theme")
                                    .size(ButtonSize::Xs)
                                    .variant(ButtonVariant::Ghost)
                                    .icon(Lucide::Upload)
                                    .on_click(move |_, _, cx| {
                                        pick_file_async(
                                            "Import a Cordn theme",
                                            &st_import,
                                            cx,
                                            |path, st, cx| st.import_cordn_theme(&path, cx),
                                        );
                                    }),
                            ).child(
                            Button::new("ct-new-btn", "New Custom Theme")
                                .size(ButtonSize::Xs)
                                .variant(ButtonVariant::Secondary)
                                .icon(Lucide::Palette)
                                .on_click(move |_, _, cx| {
                                    st_new_custom.update(cx, |st, cx| {
                                        let id = theme::next_custom_id(&st.layout.custom_themes);
                                        let (_, cur_pal, cur_name) = theme::lookup(
                                            st.layout.theme.as_deref(),
                                            &st.layout.custom_themes,
                                        );
                                        let twin = theme::other_mode_palette(
                                            st.layout.theme.as_deref(),
                                            &st.layout.custom_themes,
                                        )
                                        .unwrap_or_else(|| theme::invert_mode(&cur_pal));
                                        let draft = CustomTheme {
                                            id: id.clone(),
                                            name: format!("{cur_name} Remix"),
                                            base: "yap",
                                            palette: cur_pal,
                                            twin: Some(twin),
                                        };
                                        st.custom_theme_name_input.update(cx, |i, cx| {
                                            i.set_content(draft.name.clone(), cx)
                                        });
                                        st.editing_theme_id = Some(id);
                                        st.editing_theme_draft = Some(draft);
                                        cx.notify();
                                    });
                                }),
                        )),
                )
                .children(custom_rows)
                .when_some(custom_editor_el, |d, el| d.child(el)),
        ));

    let radius_tabs: Vec<SegmentedTab> = RadiusChoice::ALL
        .iter()
        .enumerate()
        .map(|(idx, rc)| {
            SegmentedTab::new(
                SharedString::from(format!("rad-tab-{idx}")),
                rc.short_label(),
                idx == rad_idx,
            )
        })
        .collect();

    let mut profile_seg = SegmentedControl::new("app-style-profile-seg")
        .with_control_size(ControlSize::Sm)
        .full_width(true)
        .selected(profile_idx)
        .on_select(move |idx, window, cx| {
            if let Some(&prof) = StyleProfile::ALL.get(idx) {
                st_profile.update(cx, |st, cx| {
                    st.set_style_profile(prof, window, cx);
                });
            }
        });
    for prof in StyleProfile::ALL {
        profile_seg = profile_seg.item(SegmentItem::new(prof.label(), prof.label()));
    }

    let is_android = cfg!(any(target_os = "android", target_os = "ios"));
    let mut layout_group = SettingGroup::new()
        .title("Geometry, Conversation Chrome & Workspace Layout")
        .description(
            "Customize style profiles, corner radius tokens, stream rows vs P2P chat bubbles, and message density.",
        )
        .variant(GroupBoxVariant::Outline)
        .item(
            SettingItem::new(
                "Visual Style Profile",
                div()
                    .when(is_android, |d| d.w_full().max_w(px(340.0)))
                    .when(!is_android, |d| d.w(px(340.0)))
                    .child(profile_seg),
            )
            .description(style_profile.description()),
        )
        .item(
            SettingItem::new(
                "Corner Radius Scale",
                div()
                    .when(is_android, |d| d.w_full().max_w(px(300.0)))
                    .when(!is_android, |d| d.w(px(300.0)))
                    .child(segmented_tabs(
                        "app-radius-seg",
                        radius_tabs,
                        &p,
                        move |idx, window, cx| {
                            if let Some(&choice) = RadiusChoice::ALL.get(idx) {
                                st_rad.update(cx, |st, cx| {
                                    st.set_radius(choice, window, cx);
                                });
                            }
                        },
                    )),
            )
            .description("Controls card, dialog, popover, button, and input border rounding."),
        )
        .item(
            SettingItem::new(
                "Conversation Chrome Style",
                div()
                    .when(is_android, |d| d.w_full().max_w(px(280.0)))
                    .when(!is_android, |d| d.w(px(280.0)))
                    .child(segmented_tabs(
                        "app-style-tabs",
                        vec![
                            SegmentedTab::new(
                                "sty-yap",
                                "Stream Rows",
                                style == ClientStyle::Hushroom,
                            )
                            .icon(Lucide::Hash),
                            SegmentedTab::new(
                                "sty-cls",
                                "Chat Bubbles",
                                style == ClientStyle::Classic,
                            )
                            .icon(Lucide::MessageSquare),
                        ],
                        &p,
                        move |idx, _, cx| {
                            let next = if idx == 1 {
                                ClientStyle::Classic
                            } else {
                                ClientStyle::Hushroom
                            };
                            st_style.update(cx, |st, cx| st.set_client_style(next, cx));
                        },
                    )),
            )
            .description(
                "Switch between full-width stream rows and P2P chat bubbles.",
            ),
        )
        .item(
            SettingItem::new(
                "Message Display Density",
                div()
                    .when(is_android, |d| d.w_full().max_w(px(240.0)))
                    .when(!is_android, |d| d.w(px(240.0)))
                    .child(segmented_tabs(
                        "app-density-tabs",
                        vec![
                            SegmentedTab::new(
                                "den-cozy",
                                "Cozy",
                                density == MessageDensity::Cozy,
                            ),
                            SegmentedTab::new(
                                "den-compact",
                                "Compact",
                                density == MessageDensity::Compact,
                            ),
                        ],
                        &p,
                        move |idx, _, cx| {
                            let d = if idx == 1 {
                                MessageDensity::Compact
                            } else {
                                MessageDensity::Cozy
                            };
                            st_density.update(cx, |st, cx| st.set_density(d, cx));
                        },
                    )),
            )
            .description("Cozy groups avatars and headers; Compact maximizes vertical lines."),
        )
        .item(
            SettingItem::new(
                "Sidebar Layout",
                div()
                    .when(is_android, |d| d.w_full().max_w(px(360.0)))
                    .when(!is_android, |d| d.w(px(360.0)))
                    .child(segmented_tabs(
                        "app-sidebar-layout-tabs",
                        vec![
                            SegmentedTab::new(
                                "side-coords",
                                "Coordinators",
                                sidebar_layout == SidebarLayout::Coordinators,
                            ),
                            SegmentedTab::new(
                                "side-sections",
                                "Folder Sections",
                                sidebar_layout == SidebarLayout::Sections,
                            ),
                            SegmentedTab::new(
                                "side-rail",
                                "Folder Rail",
                                sidebar_layout == SidebarLayout::FolderRail,
                            ),
                        ],
                        &p,
                        move |idx, _, cx| {
                            let next = match idx {
                                1 => SidebarLayout::Sections,
                                2 => SidebarLayout::FolderRail,
                                _ => SidebarLayout::Coordinators,
                            };
                            st_sidebar.update(cx, |st, cx| st.set_sidebar_layout(next, cx));
                        },
                    )),
            )
            .description(
                "Coordinators lists each coordinator's channels by category. Folder Sections \
                 lists every chat in one list, a section for each folder; Folder Rail puts your \
                 folders where the coordinators were. Folders, pins and mutes are the same in all three.",
            ),
        );
    if !is_android {
        layout_group = layout_group
            .item(
                SettingItem::new(
                    "UI Zoom Scale",
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div().w(px(180.0)).child(
                                Slider::new("app-zoom-slider", zoom)
                                    .min(75.0)
                                    .max(150.0)
                                    .step(5.0)
                                    .on_change(move |val, window, cx| {
                                        st_zoom.update(cx, |st, cx| {
                                            st.layout.zoom = Some(val);
                                            st.apply_theme_globals(window, cx);
                                            st.schedule_save_layout(cx);
                                            cx.notify();
                                        });
                                    }),
                            ),
                        )
                        .child(Badge::new(format!("{zoom:.0}%")).variant(BadgeVariant::Secondary))
                        .child(
                            Button::new("app-zoom-reset", "100%")
                                .size(ButtonSize::Xs)
                                .variant(ButtonVariant::Ghost)
                                .on_click(move |_, window, cx| {
                                    st_zreset.update(cx, |st, cx| st.zoom_reset(window, cx));
                                }),
                        ),
                )
                .description("Scale typography and layout chrome (Ctrl+= / Ctrl+- / Ctrl+0)."),
            )
            .item(
                SettingItem::new(
                    "Show Bottom Telemetry Status Bar",
                    Switch::new("app-statusbar-sw")
                        .checked(show_status_bar)
                        .on_checked_change(move |checked, window, cx| {
                            st_status.update(cx, |st, cx| {
                                st.set_status_bar_visible(checked, window, cx);
                            });
                        }),
                )
                .description(
                    "Displays live Cordn MLS runtime status, relay counts, pending invites, and active palette at the bottom of the window.",
                ),
            );
    }

    let clock_group = SettingGroup::new()
        .title("Time & Date Formatting")
        .description("Configure message timestamp and calendar date presentation.")
        .variant(GroupBoxVariant::Outline)
        .item(
            SettingItem::new(
                "12-Hour Clock",
                Switch::new("app-12h-sw")
                    .checked(twelve_h)
                    .on_checked_change(move |checked, _, cx| {
                        st_12h.update(cx, |st, cx| {
                            st.layout.twelve_hour_clock = checked;
                            st.layout.apply_clock();
                            st.schedule_save_layout(cx);
                            cx.notify();
                        });
                    }),
            )
            .description("Display message timestamps as 4:30 PM instead of 16:30."),
        )
        .item(
            SettingItem::new(
                "Show Seconds",
                Switch::new("app-sec-sw")
                    .checked(clock_sec)
                    .on_checked_change(move |checked, _, cx| {
                        st_sec.update(cx, |st, cx| {
                            st.layout.clock_seconds = checked;
                            st.schedule_save_layout(cx);
                            cx.notify();
                        });
                    }),
            )
            .description("Include seconds in full timestamp tooltips."),
        )
        .item(
            SettingItem::new(
                "Date Format",
                div().w(px(260.0)).child(
                    Select::new("app-date-fmt", "Auto")
                        .option("0", "Auto (Follows 12h/24h Clock)")
                        .option("1", "DD/MM/YYYY (20 October 2026)")
                        .option("2", "MM/DD/YYYY (October 20, 2026)")
                        .option("3", "YYYY-MM-DD (2026-10-20)")
                        .selected(Some(date_idx))
                        .on_select(move |idx, _, cx| {
                            st_df.update(cx, |st, cx| {
                                st.layout.date_format = if idx == 0 {
                                    None
                                } else {
                                    Some((idx - 1).min(DateFormat::ALL.len() - 1) as i32)
                                };
                                st.layout.apply_clock();
                                st.schedule_save_layout(cx);
                                cx.notify();
                            });
                        }),
                ),
            )
            .description("Calendar format for day dividers and message history."),
        );

    SettingPage::new("appearance-setting-page", "Appearance & Theme Studio")
        .icon(Lucide::Palette)
        .description(
            "Switch instantaneously between curated palettes, signature themes, geometry scales, and conversation styles.",
        )
        .group(theme_group)
        .group(layout_group)
        .group(clock_group)
        .into_any_element()
}

fn swatch_dot(color: gpui::Hsla) -> gpui::AnyElement {
    div()
        .w(px(14.0))
        .h(px(14.0))
        .rounded_full()
        .bg(color)
        .border_1()
        .border_color(gpui::rgba(0xffffff30))
        .into_any_element()
}
