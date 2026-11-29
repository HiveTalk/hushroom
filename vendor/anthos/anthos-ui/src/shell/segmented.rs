//! Compact segmented pill switcher supporting [`Sizable`] and [`Disableable`].

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use anthos_core::{
    motion, refine_style, shadow_xs, ActiveTheme, Space, StyledExt as _, WidgetStatus,
};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{child_id, slot_id, ControlSize, Controllable, Disableable, Sizable, TransitionExt};
use gpui::{
    canvas, div, prelude::*, px, App, Bounds, ElementId, FontWeight, IntoElement, Pixels,
    RenderOnce, Role, SharedString, StyleRefinement, Styled, Window,
};

#[derive(Default)]
struct SegPillGeom {
    track_x: f32,
    rects: Vec<(f32, f32)>,
}

#[derive(Clone, Debug)]
pub struct SegmentItem {
    pub id: SharedString,
    pub label: SharedString,
    pub icon: Option<Lucide>,
    pub badge: Option<SharedString>,
    pub disabled: bool,
}

impl SegmentItem {
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            badge: None,
            disabled: false,
        }
    }

    pub fn icon(mut self, icon: Lucide) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn badge(mut self, badge: impl Into<SharedString>) -> Self {
        self.badge = Some(badge.into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

#[derive(IntoElement)]
pub struct SegmentedControl {
    id: ElementId,
    style: StyleRefinement,
    items: Vec<SegmentItem>,
    selected: Option<usize>,
    default_selected: usize,
    size: ControlSize,
    disabled: bool,
    full_width: bool,
    icon_only: bool,
    on_select: Option<Arc<dyn Fn(usize, &mut Window, &mut App) + 'static>>,
}

impl SegmentedControl {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            items: Vec::new(),
            selected: None,
            default_selected: 0,
            size: ControlSize::Sm,
            disabled: false,
            full_width: false,
            icon_only: false,
            on_select: None,
        }
    }

    pub fn item(mut self, item: SegmentItem) -> Self {
        self.items.push(item);
        self
    }

    pub fn items(mut self, items: impl IntoIterator<Item = SegmentItem>) -> Self {
        self.items.extend(items);
        self
    }

    pub fn selected(mut self, selected: usize) -> Self {
        self.selected = Some(selected);
        self
    }

    /// Initial segment index when used uncontrolled.
    pub fn default_selected(mut self, selected: usize) -> Self {
        self.default_selected = selected;
        self
    }

    pub fn full_width(mut self, full_width: bool) -> Self {
        self.full_width = full_width;
        self
    }

    /// Renders icon-only segments (with accessible `aria_label`) when segments carry icons.
    pub fn icon_only(mut self, icon_only: bool) -> Self {
        self.icon_only = icon_only;
        self
    }

    pub fn on_select(
        mut self,
        handler: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some(Arc::new(handler));
        self
    }

    /// Unified alias for [`SegmentedControl::on_select`].
    pub fn on_change(
        self,
        handler: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select(handler)
    }
}

impl Styled for SegmentedControl {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Sizable for SegmentedControl {
    fn with_control_size(self, size: ControlSize) -> Self {
        Self { size, ..self }
    }
}

impl Disableable for SegmentedControl {
    fn with_disabled(self, disabled: bool) -> Self {
        Self { disabled, ..self }
    }
}

impl RenderOnce for SegmentedControl {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let parent_id = self.id.clone();
        let ctrl = Controllable::new(
            slot_id(&parent_id, "selected"),
            self.selected,
            self.default_selected,
            window,
            cx,
        );
        let selected_idx = ctrl.get();
        let emit = ctrl.emitter(self.on_select);

        let (h_px, px_pad, text_px, icon_px) = match self.size {
            ControlSize::Xs => (px(22.0), px(7.0), px(11.0), px(11.0)),
            ControlSize::Sm => (px(26.0), px(10.0), px(12.0), px(13.0)),
            ControlSize::Md => (px(30.0), px(12.0), px(13.0), px(14.0)),
            ControlSize::Lg => (px(34.0), px(14.0), px(14.0), px(15.0)),
        };

        let outer_r = theme.control_radius(theme.radius_md());
        let inner_r = theme.concentric_radius(outer_r, px(2.0));
        let full_width = self.full_width;
        let eff_border = theme.effective_border();

        let num_items = self.items.len();
        let geom = window
            .use_keyed_state(slot_id(&parent_id, "pill_geom"), cx, |_, _| {
                Rc::new(RefCell::new(SegPillGeom::default()))
            })
            .read(cx)
            .clone();
        geom.borrow_mut().rects.resize(num_items, (0.0, 0.0));
        let pill_target = geom
            .borrow()
            .rects
            .get(selected_idx)
            .copied()
            .filter(|&(_, w)| w > 0.5);
        let has_measured_pill = pill_target.is_some();

        let mut track = div()
            .id(self.id)
            .role(Role::RadioGroup)
            .relative()
            .p(theme.space(Space::Xxs))
            .rounded(outer_r)
            .border_1()
            .border_color(eff_border.opacity((eff_border.a * 0.65).clamp(0.0, 1.0)))
            .bg(theme.muted.opacity(if theme.is_dark { 0.45 } else { 0.65 }))
            .flex()
            .items_center()
            .gap_0p5()
            .min_w_0()
            .max_w_full()
            .overflow_hidden()
            .when(full_width, |d| d.w_full());

        let geom_probe = geom.clone();
        track = track.child(
            canvas(
                move |bounds: Bounds<Pixels>, _, _| {
                    // Track has a 1px border; pill uses left(...) inside the padding box.
                    geom_probe.borrow_mut().track_x = f32::from(bounds.origin.x) + 1.0;
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        );

        if let Some((target_x, target_w)) = pill_target {
            let pill = div()
                .id(slot_id(&parent_id, "active_pill"))
                .absolute()
                .top(px(2.0))
                .bottom(px(2.0))
                .rounded(inner_r)
                .bg(theme.background)
                .when(theme.profile.shadow_strength() > 0.0, |d| {
                    d.shadow(shadow_xs())
                })
                .with_transition(
                    slot_id(&parent_id, "pill_anim"),
                    (target_x, target_w),
                    motion::normal(),
                    |d, (x, w)| d.left(px(x)).w(px(w)),
                );
            track = track.child(pill);
        }

        for (idx, item) in self.items.into_iter().enumerate() {
            let status = WidgetStatus::idle()
                .selected(idx == selected_idx)
                .disabled(self.disabled || item.disabled);
            let active = status.selected;
            let item_disabled = status.is_disabled();
            let on_sel = emit.clone();
            let seg_id = child_id(&parent_id, "seg", idx);
            let compact_icon_only = self.icon_only && item.icon.is_some();
            let seg_pad = if compact_icon_only { px(6.0) } else { px_pad };
            let geom_item = geom.clone();

            let mut seg = div()
                .id(seg_id)
                .role(Role::RadioButton)
                .aria_selected(active)
                .relative()
                .aria_label(item.label.clone())
                .h(h_px)
                .px(seg_pad)
                .rounded(inner_r)
                .flex()
                .items_center()
                .justify_center()
                .gap_1p5()
                .whitespace_nowrap()
                .text_size(text_px)
                .when(self.full_width, |d| d.flex_1().min_w_0())
                .when(active, |d| {
                    d.text_color(theme.foreground)
                        .font_weight(FontWeight::SEMIBOLD)
                        .when(!has_measured_pill, |d| d.bg(theme.background).elevation_xs())
                })
                .when(!active, |d| d.text_color(theme.muted_foreground));

            if item_disabled {
                seg = seg.opacity(0.45).cursor_not_allowed();
            } else {
                seg = seg.when(!active, |d| {
                    d.hover(|s| s.text_color(theme.foreground))
                });
                seg = seg.on_click(move |_, win, app| on_sel(idx, win, app));
            }

            seg = seg
                .child(
                    canvas(
                        move |bounds: Bounds<Pixels>, window, _| {
                            let mut g = geom_item.borrow_mut();
                            let rx = (f32::from(bounds.origin.x) - g.track_x).max(0.0);
                            let rw = f32::from(bounds.size.width).max(0.0);
                            if idx < g.rects.len() {
                                let prev = g.rects[idx];
                                g.rects[idx] = (rx, rw);
                                if idx == selected_idx
                                    && ((rx - prev.0).abs() > 0.5 || (rw - prev.1).abs() > 0.5)
                                {
                                    window.request_animation_frame();
                                }
                            }
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                )
                .when_some(item.icon, |d, ic| {
                    d.child(Icon::new(ic).size(icon_px).color(if active {
                        theme.primary
                    } else {
                        theme.muted_foreground
                    }))
                })
                .when(!compact_icon_only, |d| {
                    d.child(div().min_w_0().truncate().child(item.label))
                })
                .when_some(item.badge.filter(|_| !compact_icon_only), |d, b| {
                    d.child(
                        div()
                            .px_1()
                            .rounded(theme.radius_xs())
                            .bg(theme.secondary)
                            .text_size(px(10.0))
                            .font_family(theme.font_mono.clone())
                            .text_color(theme.secondary_foreground)
                            .child(b),
                    )
                });

            track = track.child(seg);
        }

        if full_width {
            refine_style(track, &self.style).into_any_element()
        } else {
            // Transparent flex row ensures the track hugs its intrinsic segment width
            // even when mounted inside a block `div()` or `flex_col()` container.
            refine_style(
                div()
                    .flex()
                    .items_center()
                    .self_start()
                    .max_w_full()
                    .child(track),
                &self.style,
            )
            .into_any_element()
        }
    }
}
