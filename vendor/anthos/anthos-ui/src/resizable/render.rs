use std::cell::Cell;

use anthos_core::{is_focus_visible, refine_style, ActiveTheme, StyledExt};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{slot_id, DragAxis, DragFrame, PointerDrag};
use gpui::{
    canvas, div, prelude::*, px, size, AnyElement, App, IntoElement, KeyDownEvent, RenderOnce,
    Size, Window,
};

use super::{
    adjust_pair, compute_initial_fractions, ResizableEntry, ResizableOrientation, ResizablePanel,
    ResizablePanelGroup,
};

impl RenderOnce for ResizablePanelGroup {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let orientation = self.orientation;

        let panel_refs: Vec<&ResizablePanel> = self
            .entries
            .iter()
            .filter_map(|e| match e {
                ResizableEntry::Panel(p) => Some(p),
                ResizableEntry::Handle(_) => None,
            })
            .collect();
        let panel_mins: Vec<f32> = panel_refs.iter().map(|p| p.min_size).collect();
        let defaults = compute_initial_fractions(&panel_refs);

        let ratios_state = window.use_keyed_state(
            slot_id(&self.id, "ratios"),
            cx,
            |_, _| defaults.clone(),
        );
        let mut current_ratios = ratios_state.read(cx).clone();
        if current_ratios.len() != defaults.len() {
            current_ratios = defaults.clone();
            ratios_state.update(cx, |r, _| {
                *r = defaults;
            });
        }

        let group_size_state = window.use_keyed_state(
            slot_id(&self.id, "group_size"),
            cx,
            |_, _| Cell::new(size(px(400.0), px(200.0))),
        );

        let size_probe = {
            let state_ref = group_size_state.clone();
            canvas(
                move |bounds, _win, cx| {
                    if bounds.size.width > px(1.0) && bounds.size.height > px(1.0) {
                        state_ref.read(cx).set(bounds.size);
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0()
            .size_full()
        };

        // Separate background panels from foreground interactive handles so sibling panels
        // (which paint opaque backgrounds/borders after an inline flex handle) can never
        // obscure the centered grip pill or steal hover/drag hit-testing.
        let mut panel_layer_children: Vec<AnyElement> = Vec::with_capacity(self.entries.len());
        let mut handle_layer_children: Vec<AnyElement> = Vec::with_capacity(self.entries.len());
        let mut has_handles = false;

        let mut panel_cursor = 0usize;
        for entry in self.entries {
            match entry {
                ResizableEntry::Panel(panel) => {
                    let ratio = current_ratios
                        .get(panel_cursor)
                        .copied()
                        .unwrap_or(1.0 / panel_mins.len().max(1) as f32);
                    panel_cursor += 1;

                    let mut p_div = div()
                        .id(panel.id)
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .flex_basis(px(0.0))
                        .overflow_hidden()
                        .children(panel.children);

                    p_div.style().flex_grow = Some(ratio);
                    p_div.style().flex_shrink = Some(1.0);

                    let mut phantom = div().min_w_0().min_h_0().flex_basis(px(0.0));
                    phantom.style().flex_grow = Some(ratio);
                    phantom.style().flex_shrink = Some(1.0);

                    if orientation == ResizableOrientation::Horizontal {
                        p_div = p_div.h_full();
                        phantom = phantom.h_full();
                    } else {
                        p_div = p_div.w_full();
                        phantom = phantom.w_full();
                    }

                    panel_layer_children.push(p_div.into_any_element());
                    handle_layer_children.push(phantom.into_any_element());
                }
                ResizableEntry::Handle(handle) => {
                    has_handles = true;
                    let left_idx = panel_cursor.saturating_sub(1);
                    let min_a = panel_mins.get(left_idx).copied().unwrap_or(0.10);
                    let min_b = panel_mins.get(left_idx + 1).copied().unwrap_or(0.10);
                    let eff_orient = handle.orientation.unwrap_or(orientation);
                    let axis = match eff_orient {
                        ResizableOrientation::Horizontal => DragAxis::Horizontal,
                        ResizableOrientation::Vertical => DragAxis::Vertical,
                    };

                    // 1px structural slot in the panel layer so panel flex geometry stays exact
                    let slot_spacer = if eff_orient == ResizableOrientation::Vertical {
                        div().h_px().w_full().flex_shrink_0()
                    } else {
                        div().w_px().h_full().flex_shrink_0()
                    };
                    panel_layer_children.push(slot_spacer.into_any_element());

                    let focus = window
                        .use_keyed_state(slot_id(&handle.id, "focus"), cx, |_, cx| {
                            cx.focus_handle()
                        })
                        .read(cx)
                        .clone();
                    let is_focused = is_focus_visible(&focus, window);

                    let mut bar = div()
                        .id(slot_id(&handle.id, "bar"))
                        .relative()
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .justify_center()
                        .bg(if is_focused { theme.ring } else { theme.border })
                        .hover(|s| s.bg(theme.ring.opacity(0.75)))
                        .focus_ring(&theme, is_focused)
                        .track_focus(&focus);

                    if eff_orient == ResizableOrientation::Vertical {
                        bar = bar.h_px().w_full();
                    } else {
                        bar = bar.w_px().h_full();
                    }

                    // Keyboard Arrow / Home / End support
                    {
                        let state_k = ratios_state.clone();
                        let ext_cb = handle.on_drag.clone();
                        bar = bar.on_key_down(move |ev: &KeyDownEvent, win, app| {
                            let step = match (eff_orient, ev.keystroke.key.as_str()) {
                                (ResizableOrientation::Horizontal, "left") => Some(-0.05),
                                (ResizableOrientation::Horizontal, "right") => Some(0.05),
                                (ResizableOrientation::Vertical, "up") => Some(-0.05),
                                (ResizableOrientation::Vertical, "down") => Some(0.05),
                                (_, "home") => Some(-1.0),
                                (_, "end") => Some(1.0),
                                _ => None,
                            };
                            if let Some(delta) = step {
                                app.stop_propagation();
                                state_k.update(app, |ratios, app| {
                                    if left_idx + 1 < ratios.len() {
                                        adjust_pair(ratios, left_idx, delta, min_a, min_b);
                                        app.notify();
                                    }
                                });
                                if let Some(ref cb) = ext_cb {
                                    cb(delta, win, app);
                                }
                            }
                        });
                    }

                    if handle.with_handle {
                        let grip_icon = Icon::new(Lucide::GripVertical)
                            .size(px(10.0))
                            .color(theme.muted_foreground);
                        let (pill_w, pill_h) = if eff_orient == ResizableOrientation::Vertical {
                            (px(16.0), px(12.0))
                        } else {
                            (px(12.0), px(16.0))
                        };
                        let pill = div()
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .justify_center()
                            .w(pill_w)
                            .h(pill_h)
                            .rounded(theme.radius_xs())
                            .border_1()
                            .border_color(theme.border)
                            .bg(theme.secondary)
                            .elevation_xs()
                            .hover(|s| s.bg(theme.accent).border_color(theme.ring))
                            .child(grip_icon);
                        bar = bar.child(pill);
                    }

                    let size_ref = group_size_state.clone();
                    let state_drag = ratios_state.clone();
                    let focus_drag = focus.clone();
                    let ext_drag = handle.on_drag;

                    let drag_el = PointerDrag::new(handle.id, bar)
                        .axis(axis)
                        .on_drag_start(move |_pos, win, app| {
                            win.focus(&focus_drag, app);
                        })
                        .on_drag_move(move |frame: DragFrame, win, app| {
                            let group_sz: Size<gpui::Pixels> = size_ref.read(app).get();
                            let span = match eff_orient {
                                ResizableOrientation::Horizontal => {
                                    f32::from(group_sz.width).max(1.0)
                                }
                                ResizableOrientation::Vertical => {
                                    f32::from(group_sz.height).max(1.0)
                                }
                            };
                            let px_delta = match eff_orient {
                                ResizableOrientation::Horizontal => f32::from(frame.delta.x),
                                ResizableOrientation::Vertical => f32::from(frame.delta.y),
                            };
                            let delta_ratio = px_delta / span;
                            if delta_ratio.abs() < 0.0001 {
                                return;
                            }

                            state_drag.update(app, |ratios, app| {
                                if left_idx + 1 < ratios.len() {
                                    adjust_pair(ratios, left_idx, delta_ratio, min_a, min_b);
                                    app.notify();
                                }
                            });
                            if let Some(ref cb) = ext_drag {
                                cb(delta_ratio, win, app);
                            }
                        });

                    handle_layer_children.push(drag_el.into_any_element());
                }
            }
        }

        let mut panels_layer = div().flex().flex_1().size_full().min_w_0().min_h_0();
        let mut handles_layer = div().absolute().inset_0().flex().size_full().min_w_0().min_h_0();
        if orientation == ResizableOrientation::Vertical {
            panels_layer = panels_layer.flex_col();
            handles_layer = handles_layer.flex_col();
        }

        let root = div()
            .id(self.id)
            .relative()
            .flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .w_full()
            .h_full()
            .when(!self.frameless, |d| {
                d.rounded(theme.radius_lg())
                    .border_1()
                    .border_color(theme.border)
            })
            .overflow_hidden()
            .child(size_probe)
            .child(panels_layer.children(panel_layer_children))
            .when(has_handles, |g| {
                g.child(handles_layer.children(handle_layer_children))
            });
        refine_style(root, &self.style)
    }
}
