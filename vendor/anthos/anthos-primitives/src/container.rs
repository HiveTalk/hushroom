//! Container-Query & 2D Spatial Grid Layout Primitives (`anthos-primitives::container`).
//!
//! Brings Chrome's Modern CSS Layout hierarchy (**Container Queries**, **Intrinsic `min-content`
//! track floors**, **Proportional Control Ratios**, and **Subgrid Cross-Card Row Alignment**) to
//! 240Hz GPUI views—evaluating against the *actual rendered container slot width* rather than the
//! OS window size so docked/split Stage panes reflow cleanly.

use std::rc::Rc;

use gpui::{
    canvas, div, prelude::*, px, AnyElement, App, Bounds, ElementId, IntoElement, Pixels,
    RenderOnce, Window,
};

use crate::id::slot_id;

/// Container-width tier analogous to CSS `@container (inline-size >= ...)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum ContainerTier {
    /// Narrow split pane (`< 620px`): stack Bento cards into a single readable column.
    Compact,
    /// Medium docked Stage (`620px .. 1020px`): pack into 6-column (2-up) balanced rows.
    Medium,
    /// Full desktop Stage (`1020px .. 1560px`): full 12-column Spatial Bento grid.
    #[default]
    Expanded,
    /// Ultrawide studio monitor (`>= 1560px`): 12-column Bento grid with generous breathing room.
    Ultrawide,
}

impl ContainerTier {
    /// Classifies a measured container width in logical pixels.
    #[inline]
    pub fn from_width_px(width_px: f32) -> Self {
        if width_px < 620.0 {
            Self::Compact
        } else if width_px < 1020.0 {
            Self::Medium
        } else if width_px < 1560.0 {
            Self::Expanded
        } else {
            Self::Ultrawide
        }
    }

    /// Number of active grid columns in this container tier (`1`, `6`, or `12`).
    #[inline]
    pub fn grid_columns(self) -> u8 {
        match self {
            Self::Compact => 1,
            Self::Medium => 6,
            Self::Expanded | Self::Ultrawide => 12,
        }
    }

    /// Remaps an authored 12-column `col_span` (`1..=12`) into the active container's track count.
    #[inline]
    pub fn effective_span(self, authored_12_col_span: u8) -> u8 {
        let clamped = authored_12_col_span.clamp(1, 12);
        match self {
            Self::Compact => 1,
            Self::Medium => {
                if clamped >= 8 {
                    6
                } else if clamped >= 4 {
                    3
                } else {
                    2
                }
            }
            Self::Expanded | Self::Ultrawide => clamped,
        }
    }
}

/// Measured dimensions + resolved [`ContainerTier`] of a [`ContainerQuery`] host box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContainerMetrics {
    pub width_px: f32,
    pub height_px: f32,
    pub tier: ContainerTier,
}

impl Default for ContainerMetrics {
    fn default() -> Self {
        Self {
            width_px: 1120.0,
            height_px: 720.0,
            tier: ContainerTier::Expanded,
        }
    }
}

/// Enforces Dieter Rams / Modern Layout proportional control hierarchy: primary search/query
/// controls maintain at least `1.6x` (strictly `>= 1.4x`) flex-grow weight relative to adjacent
/// categorical filter controls.
#[inline]
pub fn search_filter_weights(requested_search: f32, requested_filter: f32) -> (f32, f32) {
    let filter = requested_filter.max(1.0);
    let search = requested_search.max(filter * 1.65);
    (search, filter)
}

/// Subgrid-style row slot alignment metadata computed across sibling cards in a Bento row so
/// headers, primary content viewports, and provenance footers share crisp horizontal axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SubgridRowSpec {
    /// Uniform header height when any card in the row carries a two-line title + subtitle.
    pub header_height_px: f32,
    /// Shared minimum body height when a hero visual (`Scene3d`, `Flow`, `Chart`) anchors the row.
    pub min_body_height_px: Option<f32>,
    /// Whether any sibling card in the row renders a bottom provenance/citation strip.
    pub has_footer_track: bool,
}

impl Default for SubgridRowSpec {
    fn default() -> Self {
        Self {
            header_height_px: 40.0,
            min_body_height_px: None,
            has_footer_track: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct CqState {
    width_px: f32,
    height_px: f32,
    last_vp_w: f32,
    measured: bool,
}

impl CqState {
    fn apply_viewport_delta(&mut self, cur_vp_w: f32) -> ContainerMetrics {
        if self.measured && (cur_vp_w - self.last_vp_w).abs() > 0.5 {
            self.width_px = (self.width_px + (cur_vp_w - self.last_vp_w)).clamp(80.0, cur_vp_w.max(80.0));
            self.last_vp_w = cur_vp_w;
        }
        ContainerMetrics {
            width_px: self.width_px,
            height_px: self.height_px,
            tier: ContainerTier::from_width_px(self.width_px),
        }
    }
}

fn estimate_initial_slot_width(vp_w: f32, custom_fallback: Option<f32>) -> f32 {
    if let Some(fb) = custom_fallback {
        return fb.min((vp_w - 24.0).max(200.0));
    }
    if vp_w >= 840.0 {
        (vp_w - 256.0).max(620.0)
    } else {
        (vp_w - 32.0).max(220.0)
    }
}

/// Declarative GPUI `@container` wrapper that measures its own live layout width and re-renders
/// children cleanly on width or tier changes, using same-frame viewport-delta prediction to avoid
/// multi-frame resize tearing and flicker.
#[derive(IntoElement)]
pub struct ContainerQuery {
    id: ElementId,
    fallback_width_px: Option<f32>,
    tier_only: bool,
    builder: Rc<dyn Fn(ContainerMetrics, &mut Window, &mut App) -> AnyElement>,
}

impl ContainerQuery {
    pub fn new(
        id: impl Into<ElementId>,
        builder: impl Fn(ContainerMetrics, &mut Window, &mut App) -> AnyElement + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            fallback_width_px: None,
            tier_only: false,
            builder: Rc::new(builder),
        }
    }

    pub fn fallback_width(mut self, width_px: f32) -> Self {
        self.fallback_width_px = Some(width_px.max(240.0));
        self
    }

    /// Only re-notifies on [`ContainerTier`] boundary crossings rather than pixel width changes.
    pub fn tier_only(mut self, tier_only: bool) -> Self {
        self.tier_only = tier_only;
        self
    }
}

impl RenderOnce for ContainerQuery {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let cur_vp_w = f32::from(window.viewport_size().width).max(240.0);
        let initial_w = estimate_initial_slot_width(cur_vp_w, self.fallback_width_px);

        let metrics_ent = window.use_keyed_state(
            slot_id(&self.id, "cq_state"),
            cx,
            move |_, _| CqState {
                width_px: initial_w,
                height_px: 640.0,
                last_vp_w: cur_vp_w,
                measured: false,
            },
        );

        let current = metrics_ent.update(cx, |st, _| st.apply_viewport_delta(cur_vp_w));
        let child = (self.builder)(current, window, cx);
        let probe_ent = metrics_ent.clone();
        let tier_only = self.tier_only;

        div()
            .id(self.id)
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                // Zero-height layout measurement probe capturing exact container slot width.
                canvas(
                    move |bounds: Bounds<Pixels>, _win, app| {
                        let w = f32::from(bounds.size.width);
                        if w > 80.0 {
                            let new_tier = ContainerTier::from_width_px(w);
                            let prev = *probe_ent.read(app);
                            let prev_tier = ContainerTier::from_width_px(prev.width_px);
                            let width_diff = (prev.width_px - w).abs();
                            let should_notify = prev_tier != new_tier
                                || (!tier_only && width_diff > 8.0)
                                || (!prev.measured && width_diff > 16.0);
                            probe_ent.update(app, |m, cx_notify| {
                                m.width_px = w;
                                m.last_vp_w = cur_vp_w;
                                m.measured = true;
                                if should_notify {
                                    cx_notify.notify();
                                }
                            });
                        }
                    },
                    |_, _, _, _| {},
                )
                .w_full()
                .h(px(0.0)),
            )
            .child(child)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn container_tiers_and_effective_spans_scale_cleanly() {
        assert_eq!(ContainerTier::from_width_px(480.0), ContainerTier::Compact);
        assert_eq!(ContainerTier::from_width_px(820.0), ContainerTier::Medium);
        assert_eq!(ContainerTier::from_width_px(1280.0), ContainerTier::Expanded);
        assert_eq!(ContainerTier::from_width_px(1800.0), ContainerTier::Ultrawide);

        assert_eq!(ContainerTier::Compact.effective_span(8), 1);
        assert_eq!(ContainerTier::Medium.effective_span(8), 6);
        assert_eq!(ContainerTier::Medium.effective_span(6), 3);
        assert_eq!(ContainerTier::Expanded.effective_span(8), 8);

        let (s, f) = search_filter_weights(1.0, 1.0);
        assert!(s / f >= 1.4);
    }

    #[test]
    fn same_frame_viewport_delta_prediction_avoids_stale_tier_lag() {
        assert_eq!(estimate_initial_slot_width(1440.0, None), 1184.0);
        assert_eq!(estimate_initial_slot_width(390.0, None), 358.0);

        let mut st = CqState {
            width_px: 1050.0,
            height_px: 640.0,
            last_vp_w: 1440.0,
            measured: true,
        };
        let m = st.apply_viewport_delta(500.0);
        assert!(m.width_px < 620.0);
        assert_eq!(m.tier, ContainerTier::Compact);
    }
}
