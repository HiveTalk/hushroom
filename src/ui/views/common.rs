//! Shared UI helpers built on Anthos Handbook primitives: avatar rendering,
//! presence badges, `SegmentedControl` tabs, toolbar icon triggers, and
//! non-blocking native file pickers (`rfd` off the GPUI render path).

use std::{path::PathBuf, sync::Arc};

use kit::core::ActiveTheme;
use kit::icons::{Icon, Lucide};
use kit::primitives::{ControlSize, Side, Sizable};
use kit::ui::{SegmentItem, SegmentedControl, Text, Tooltip, toast_success};
use gpui::{rems, 
    App, Context, ElementId, Entity, FontWeight, Hsla, IntoElement, MouseButton, RenderImage,
    SharedString, Window, div, img, prelude::*, px,
};
use hushroom_core::chat::Presence;

use crate::ui::{store::HushroomStore, theme::HushroomPalette};

/// Extracts up to two uppercase initials for fallback avatars.
pub const COMPACT_SHELL_MAX_PX: f32 = 760.0;
pub const EXPANDED_INSPECTOR_MIN_PX: f32 = 960.0;

#[inline]
pub fn is_compact_shell_width(width_px: f32) -> bool {
    width_px < COMPACT_SHELL_MAX_PX
}

#[inline]
pub fn should_show_inline_inspector(
    width_px: f32,
    search_active: bool,
    panel_requested: bool,
) -> bool {
    panel_requested && (search_active || width_px >= EXPANDED_INSPECTOR_MIN_PX)
}

pub fn initials(name: &str) -> SharedString {
    let mut out = String::with_capacity(2);
    for word in name.split_whitespace().take(2) {
        if let Some(ch) = word.chars().next() {
            out.extend(ch.to_uppercase());
        }
    }
    if out.is_empty() {
        if let Some(ch) = name.chars().next() {
            out.extend(ch.to_uppercase());
        } else {
            out.push('?');
        }
    }
    out.into()
}

/// Deterministic pleasing pastel/saturated fill when no avatar picture exists.
pub fn fallback_avatar_color(seed: &str, p: &HushroomPalette) -> Hsla {
    if seed.is_empty() {
        return p.avatar;
    }
    let mut hash: u32 = 2_166_136_261;
    for b in seed.as_bytes() {
        hash ^= u32::from(*b);
        hash = hash.wrapping_mul(16_777_619);
    }
    let hue = (hash % 360) as f32 / 360.0;
    Hsla {
        h: hue,
        s: if p.dark { 0.48 } else { 0.56 },
        l: if p.dark { 0.42 } else { 0.52 },
        a: 1.0,
    }
}

/// Shortens long `npub1...` or 64-hex Nostr pubkeys cleanly for subtitles/chips.
pub fn short_id(id: &str) -> String {
    let trimmed = id.trim();
    if trimmed.len() <= 20 {
        return trimmed.to_owned();
    }
    let prefix: String = trimmed.chars().take(10).collect();
    let suffix: String = trimmed
        .chars()
        .rev()
        .take(6)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("{prefix}…{suffix}")
}

/// Maps a presence state onto the active palette's semantic dot color.
pub fn presence_color(presence: Presence, p: &HushroomPalette) -> Hsla {
    match presence {
        Presence::Online | Presence::Mobile => p.live,
        Presence::Idle => p.loud,
        Presence::DoNotDisturb => p.danger,
        Presence::Offline => p.faint,
    }
}

/// Renders an avatar circle/squircle from an optional preloaded `RenderImage`,
/// with initials fallback and optional presence status dot.
/// Label for the primary copy-invite action, reflecting the user's invite
/// link style so the menu never promises a cordn.net link while copying a
/// raw or custom one. The explicit "Copy cordn1 Code" item is separate
/// and unchanged.
pub fn invite_copy_label(
    style: hushroom_core::chat::InviteLinkStyle,
    custom_origin: &str,
) -> String {
    use hushroom_core::chat::InviteLinkStyle as S;
    match style {
        S::Raw => "Copy cordn1 Invite Code".to_owned(),
        S::CordnWeb => "Copy cordn.net Invite Link".to_owned(),
        S::Custom => {
            let trimmed = custom_origin.trim();
            let after_scheme = trimmed
                .split_once("://")
                .map(|(_, rest)| rest)
                .unwrap_or(trimmed);
            let host = after_scheme.split('/').next().unwrap_or("").trim();
            if host.is_empty() {
                "Copy Custom Invite Link".to_owned()
            } else {
                format!("Copy {host} Invite Link")
            }
        }
    }
}

pub fn render_avatar(
    img_opt: Option<Arc<RenderImage>>,
    name: &str,
    size_px: f32,
    rounded_px: Option<f32>,
    presence: Option<Presence>,
    ring_bg: Hsla,
    p: &HushroomPalette,
) -> gpui::AnyElement {
    render_avatar_with_seed(
        img_opt, name, name, size_px, rounded_px, presence, ring_bg, p,
    )
}

/// Renders an avatar with a stable, identity-based fallback color. The
/// displayed initials still come from `name`; `color_seed` lets repeated
/// names (such as coordinators both labelled "Cordn") remain distinguishable.
pub fn render_avatar_with_seed(
    img_opt: Option<Arc<RenderImage>>,
    name: &str,
    color_seed: &str,
    size_px: f32,
    rounded_px: Option<f32>,
    presence: Option<Presence>,
    ring_bg: Hsla,
    p: &HushroomPalette,
) -> gpui::AnyElement {
    let bg = fallback_avatar_color(color_seed, p);
    // GPUI content masks are rectangular, so rounding a wrapper with
    // overflow_hidden cannot curve the corners of what's inside. The corner
    // radius has to ride on the painted element itself: sprites and quads
    // rasterize their radii in the shader, exactly like zed's own Avatar.
    let round_image = |element: gpui::Div| match rounded_px {
        Some(r) => element.rounded(p.scaled_radius(px(r))),
        None => element.rounded_full(),
    };
    let inner = match img_opt {
        Some(render_img) => {
            // Without an explicit aspect ratio taffy lays the image out at
            // its intrinsic ratio, so portrait sources stretch vertically out
            // of the square frame. aspect_square pins the layout to the
            // frame; object_fit Cover then crops inside it (GPUI's own
            // explicit_aspect_ratio test documents exactly this pairing).
            let image = img(render_img)
                .size_full()
                .aspect_square()
                .object_fit(gpui::ObjectFit::Cover);
            match rounded_px {
                Some(r) => image.rounded(p.scaled_radius(px(r))).into_any_element(),
                None => image.rounded_full().into_any_element(),
            }
        }
        None => round_image(
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(bg)
                .text_color(gpui::rgb(0xffffff))
                .font_weight(FontWeight::BOLD)
                .text_size(px((size_px * 0.38).clamp(10.0, 22.0)))
                .child(initials(name)),
        )
        .into_any_element(),
    };

    let mut frame = div()
        .relative()
        .flex_shrink_0()
        .w(px(size_px))
        .h(px(size_px));

    frame = frame.child(div().size_full().child(inner));

    if let Some(pres) = presence {
        let dot_sz = (size_px * 0.32).clamp(8.0, 14.0);
        frame = frame.child(
            div()
                .absolute()
                .right(px(-1.0))
                .bottom(px(-1.0))
                .w(px(dot_sz))
                .h(px(dot_sz))
                .rounded_full()
                .bg(presence_color(pres, p))
                .border_2()
                .border_color(ring_bg),
        );
    }

    frame.into_any_element()
}

/// Compact unread / mention counter pill.
pub fn unread_pill(count: u64, accent: bool, p: &HushroomPalette) -> gpui::AnyElement {
    let text = if count > 99 {
        "99+".to_owned()
    } else {
        count.to_string()
    };
    div()
        .px_1p5()
        .py(px(1.0))
        .min_w(px(18.0))
        .rounded_full()
        .bg(if accent { p.danger } else { p.button_default })
        .flex()
        .items_center()
        .justify_center()
        .child(
            Text::metric(text)
                .text_size(px(10.0))
                .weight(FontWeight::BOLD)
                .color(if accent { p.on_danger } else { p.text }),
        )
        .into_any_element()
}

fn icon_btn_box(
    id: ElementId,
    icon: Lucide,
    active: bool,
    p: &HushroomPalette,
) -> gpui::Stateful<gpui::Div> {
    let btn_bg = if active { p.active } else { gpui::transparent_black() };
    let icon_color = if active { p.accent } else { p.secondary };
    let hover_bg = p.hover;

    div()
        .id(id)
        .w(px(28.0))
        .h(px(28.0))
        .rounded(p.scaled_radius(rems(0.375)))
        .flex()
        .items_center()
        .justify_center()
        .bg(btn_bg)
        .hover(move |s| s.bg(hover_bg))
        .child(Icon::new(icon).size(px(15.5)).color(icon_color))
}

struct NativeTooltipView {
    id: ElementId,
    text: SharedString,
}

impl gpui::Render for NativeTooltipView {
    fn render(&mut self, _window: &mut Window, _cx: &mut gpui::Context<Self>) -> impl IntoElement {
        Tooltip::new(self.id.clone(), self.text.clone())
    }
}

/// Attaches a GPUI window-managed tooltip rendering an Anthos [`Tooltip`] bubble.
///
/// Using GPUI's native `InteractiveElement::tooltip` guarantees at most one tooltip
/// can exist in the window at any instant and automatically dismisses it on pointer
/// leave, click, scroll, key press, or when the trigger element turns invisible/unmounts.
pub fn attach_tooltip<E: gpui::InteractiveElement + gpui::StatefulInteractiveElement>(
    el: E,
    id: impl Into<ElementId>,
    tooltip: impl Into<SharedString>,
) -> E {
    let id: ElementId = id.into();
    let text: SharedString = tooltip.into();
    if text.is_empty() {
        return el;
    }
    el.tooltip(move |_, cx| {
        let id = id.clone();
        let text = text.clone();
        cx.new(|_| NativeTooltipView { id, text }).into()
    })
}

/// Subtle square/rounded toolbar icon button with hover fill & tooltip.
pub fn icon_btn(
    id: impl Into<ElementId>,
    icon: Lucide,
    tooltip: impl Into<SharedString>,
    active: bool,
    _side: Side,
    p: &HushroomPalette,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> gpui::AnyElement {
    let id: ElementId = id.into();
    let tip_id = SharedString::from(format!("tip-{}", id));

    attach_tooltip(
        icon_btn_box(id, icon, active, p).on_mouse_down(
            MouseButton::Left,
            move |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
                on_click(window, cx);
            },
        ),
        tip_id,
        tooltip,
    )
    .into_any_element()
}

/// Toolbar icon button used as an `kit::ui::Popover` trigger (omits `.on_mouse_down`
/// propagation stopping so the outer `Popover` handles toggling cleanly).
pub fn popover_icon_trigger(
    id: impl Into<ElementId>,
    icon: Lucide,
    tooltip: impl Into<SharedString>,
    active: bool,
    _side: Side,
    p: &HushroomPalette,
) -> gpui::AnyElement {
    let id: ElementId = id.into();
    let tip_id = SharedString::from(format!("tip-{}", id));

    if active {
        icon_btn_box(id, icon, active, p).into_any_element()
    } else {
        attach_tooltip(icon_btn_box(id, icon, active, p), tip_id, tooltip).into_any_element()
    }
}

/// Definition for a single equal-width tab in [`segmented_tabs`].
pub struct SegmentedTab {
    pub id: SharedString,
    pub label: SharedString,
    pub icon: Option<Lucide>,
    pub count: Option<u64>,
    pub active: bool,
}

impl SegmentedTab {
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>, active: bool) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            count: None,
            active,
        }
    }

    pub fn icon(mut self, icon: Lucide) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn count(mut self, count: u64) -> Self {
        self.count = Some(count);
        self
    }
}

/// Centered, full-width contained segmented tab control powered by Anthos Handbook's
/// [`SegmentedControl`] + [`SegmentItem`] with optional icons and count badges.
pub fn segmented_tabs(
    id: impl Into<ElementId>,
    tabs: Vec<SegmentedTab>,
    _p: &HushroomPalette,
    on_change: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> gpui::AnyElement {
    let selected = tabs.iter().position(|t| t.active).unwrap_or(0);
    let mut ctrl = SegmentedControl::new(id)
        .with_control_size(ControlSize::Sm)
        .full_width(true)
        .selected(selected)
        .on_select(on_change);

    for tab in tabs {
        let mut item = SegmentItem::new(tab.id, tab.label);
        if let Some(ic) = tab.icon {
            item = item.icon(ic);
        }
        if let Some(cnt) = tab.count {
            let badge_txt = if cnt > 99 {
                "99+".to_owned()
            } else {
                cnt.to_string()
            };
            item = item.badge(badge_txt);
        }
        ctrl = ctrl.item(item);
    }

    ctrl.into_any_element()
}

/// Section eyebrow label matching Anthos Handbook typography hierarchy.
#[allow(dead_code)]
pub fn section_eyebrow(label: impl Into<SharedString>, cx: &App) -> gpui::Div {
    let theme = cx.theme();
    div()
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme.muted_foreground)
        .child(label.into())
}

/// Copies a string to clipboard and displays an Anthos success toast.
pub fn copy_with_toast(label: &str, value: String, cx: &mut App) {
    cx.write_to_clipboard(gpui::ClipboardItem::new_string(value.clone()));
    toast_success(format!("Copied {label}"), Some(short_id(&value)), cx);
}

/// The nostr.at page for the person `id` names — a hex pubkey or bech32 —
/// or `None` when it isn't a key this client can encode.
pub fn nostr_profile_url(id: &str) -> Option<String> {
    let npub = hushroom_core::cordn::encode_npub(id).or_else(|| {
        hushroom_core::cordn::normalize_pubkey(id)
            .and_then(|hex| hushroom_core::cordn::encode_npub(&hex))
    })?;
    Some(format!("https://nostr.at/{npub}"))
}

/// Spawns a non-blocking native single-file chooser dialog on GPUI's background executor.
pub fn pick_file_async(
    title: &'static str,
    store: &Entity<HushroomStore>,
    cx: &mut App,
    on_picked: impl FnOnce(PathBuf, &mut HushroomStore, &mut Context<HushroomStore>) + 'static,
) {
    let store = store.clone();
    let bg = cx.background_executor().clone();
    // A pick that lands after the account changed belongs to the old
    // session: let the dialog finish, but its answer goes nowhere.
    let state = &store.read(cx).app.state;
    let (account, reset_version) = (state.account.clone(), state.reset_version);
    cx.spawn(async move |cx| {
        let picked = bg
            .spawn(async move { rfd::FileDialog::new().set_title(title).pick_file() })
            .await;
        if let Some(path) = picked {
            let _ = store.update(cx, |s, cx| {
                if s.app.state.reset_version == reset_version && s.app.state.account == account
                {
                    on_picked(path, s, cx);
                    cx.notify();
                }
            });
        }
    })
    .detach();
}

/// Spawns a non-blocking native multi-file chooser dialog on GPUI's background executor.
pub fn pick_files_async(
    title: &'static str,
    store: &Entity<HushroomStore>,
    cx: &mut App,
    on_picked: impl FnOnce(Vec<PathBuf>, &mut HushroomStore, &mut Context<HushroomStore>) + 'static,
) {
    let store = store.clone();
    let bg = cx.background_executor().clone();
    let state = &store.read(cx).app.state;
    let (account, reset_version) = (state.account.clone(), state.reset_version);
    cx.spawn(async move |cx| {
        let picked = bg
            .spawn(async move { rfd::FileDialog::new().set_title(title).pick_files() })
            .await;
        if let Some(paths) = picked
            && !paths.is_empty()
        {
            let _ = store.update(cx, |s, cx| {
                if s.app.state.reset_version == reset_version && s.app.state.account == account
                {
                    on_picked(paths, s, cx);
                    cx.notify();
                }
            });
        }
    })
    .detach();
}

/// Spawns a non-blocking native save-file dialog on GPUI's background executor.
pub fn save_file_async(
    title: &'static str,
    default_name: String,
    store: &Entity<HushroomStore>,
    cx: &mut App,
    on_picked: impl FnOnce(PathBuf, &mut HushroomStore, &mut Context<HushroomStore>) + 'static,
) {
    let store = store.clone();
    let bg = cx.background_executor().clone();
    let state = &store.read(cx).app.state;
    let (account, reset_version) = (state.account.clone(), state.reset_version);
    cx.spawn(async move |cx| {
        let picked = bg
            .spawn(async move {
                rfd::FileDialog::new()
                    .set_title(title)
                    .set_file_name(&default_name)
                    .save_file()
            })
            .await;
        if let Some(path) = picked {
            let _ = store.update(cx, |s, cx| {
                if s.app.state.reset_version == reset_version && s.app.state.account == account
                {
                    on_picked(path, s, cx);
                    cx.notify();
                }
            });
        }
    })
    .detach();
}
