//! Zero-lag prepaint-locked scroll synchronization across split panes.

use gpui::{
    px, App, Bounds, Element, ElementId, Entity, GlobalElementId, InspectorElementId,
    LayoutId, Pixels, Position, Style, WeakEntity, Window,
};

use crate::SmoothScrollState;

const SYNC_EPSILON_PX: f32 = 0.25;

/// Coordinate space used to synchronize scroll offsets across panes in a [`ScrollSyncGroup`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ScrollSyncMode {
    /// Lock absolute vertical pixel offsets (`y` in pixels).
    #[default]
    Pixel,
    /// Lock normalized vertical scroll progress (`0.0..=1.0` ratio of `max_offset_y`).
    Ratio,
}

#[inline]
pub(crate) fn encode_leader_value(mode: ScrollSyncMode, scroll_y: f32, max_y: f32) -> f32 {
    match mode {
        ScrollSyncMode::Pixel => scroll_y.max(0.0),
        ScrollSyncMode::Ratio => (scroll_y / max_y.max(1.0)).clamp(0.0, 1.0),
    }
}

#[inline]
pub(crate) fn decode_target_y(mode: ScrollSyncMode, leader_value: f32, max_y: f32) -> f32 {
    let raw = match mode {
        ScrollSyncMode::Pixel => leader_value,
        ScrollSyncMode::Ratio => leader_value.clamp(0.0, 1.0) * max_y.max(0.0),
    };
    raw.clamp(0.0, max_y.max(0.0))
}

/// Shared coordinator entity (`Entity<ScrollSyncGroup>`) synchronizing two or more
/// [`SmoothScrollState`] viewports during GPUI's `prepaint` pass with zero frame lag.
pub struct ScrollSyncGroup {
    mode: ScrollSyncMode,
    enabled: bool,
    leader_value: f32,
    last_observed: Vec<f32>,
    panes: Vec<Option<WeakEntity<SmoothScrollState>>>,
    mode_dirty: bool,
}

impl ScrollSyncGroup {
    pub fn new(mode: ScrollSyncMode) -> Self {
        Self {
            mode,
            enabled: true,
            leader_value: 0.0,
            last_observed: Vec::new(),
            panes: Vec::new(),
            mode_dirty: true,
        }
    }

    pub fn mode(&self) -> ScrollSyncMode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: ScrollSyncMode) {
        if self.mode != mode {
            self.mode = mode;
            self.mode_dirty = true;
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        if self.enabled != enabled {
            self.enabled = enabled;
            if enabled {
                self.mode_dirty = true;
            }
        }
    }

    fn ensure_slot(&mut self, pane_index: usize, initial_y: f32, handle: WeakEntity<SmoothScrollState>) {
        if self.last_observed.len() <= pane_index {
            self.last_observed.resize(pane_index + 1, initial_y);
        }
        if self.panes.len() <= pane_index {
            self.panes.resize(pane_index + 1, None);
        }
        self.panes[pane_index] = Some(handle);
    }
}

impl Default for ScrollSyncGroup {
    fn default() -> Self {
        Self::new(ScrollSyncMode::default())
    }
}

/// Construct a zero-size (`0px x 0px`) prepaint probe linking `scroll` at `pane_index` into `group`.
pub fn scroll_sync_probe(
    group: &Entity<ScrollSyncGroup>,
    pane_index: usize,
    scroll: &Entity<SmoothScrollState>,
) -> ScrollSyncProbe {
    ScrollSyncProbe {
        group: group.clone(),
        pane_index,
        scroll: scroll.clone(),
    }
}

/// Zero-size (`0px x 0px`) element that reconciles [`SmoothScrollState`] offsets inside `prepaint`.
pub struct ScrollSyncProbe {
    group: Entity<ScrollSyncGroup>,
    pane_index: usize,
    scroll: Entity<SmoothScrollState>,
}

impl Element for ScrollSyncProbe {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.position = Position::Absolute;
        style.size.width = px(0.0).into();
        style.size.height = px(0.0).into();
        let layout_id = window.request_layout(style, [], cx);
        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        cx: &mut App,
    ) {
        let (cur_y, cur_max_y) = {
            let s = self.scroll.read(cx);
            (s.scroll_y(), s.max_offset_y())
        };

        let (enabled, mode, mode_dirty, panes, last_obs) = self.group.update(cx, |g, _| {
            g.ensure_slot(self.pane_index, cur_y, self.scroll.downgrade());
            if !g.enabled {
                g.last_observed[self.pane_index] = cur_y;
            }
            (g.enabled, g.mode, g.mode_dirty, g.panes.clone(), g.last_observed.clone())
        });

        if !enabled {
            return;
        }

        if mode_dirty {
            let seeded = encode_leader_value(mode, cur_y, cur_max_y);
            self.group.update(cx, |g, _| {
                g.leader_value = seeded;
                g.last_observed[self.pane_index] = cur_y;
                g.mode_dirty = false;
            });
            return;
        }

        let prev_self = last_obs.get(self.pane_index).copied().unwrap_or(cur_y);
        if (cur_y - prev_self).abs() > SYNC_EPSILON_PX {
            let leader = encode_leader_value(mode, cur_y, cur_max_y);
            self.group.update(cx, |g, _| {
                g.leader_value = leader;
                g.last_observed[self.pane_index] = cur_y;
            });
            return;
        }

        // Also check if a later sibling pane moved prior to this frame's prepaint so earlier panes lock on the same frame.
        for (idx, maybe_weak) in panes.iter().enumerate() {
            if idx == self.pane_index {
                continue;
            }
            if let Some(sib) = maybe_weak.as_ref().and_then(WeakEntity::upgrade) {
                let (sib_y, sib_max_y) = {
                    let s = sib.read(cx);
                    (s.scroll_y(), s.max_offset_y())
                };
                let prev_sib = last_obs.get(idx).copied().unwrap_or(sib_y);
                if (sib_y - prev_sib).abs() > SYNC_EPSILON_PX {
                    let leader = encode_leader_value(mode, sib_y, sib_max_y);
                    self.group.update(cx, |g, _| {
                        g.leader_value = leader;
                        g.last_observed[idx] = sib_y;
                    });
                    break;
                }
            }
        }

        let leader_value = self.group.read(cx).leader_value;
        let target_y = decode_target_y(mode, leader_value, cur_max_y);
        if (target_y - cur_y).abs() > SYNC_EPSILON_PX && !self.scroll.read(cx).is_animating() {
            let synced_y = self.scroll.update(cx, |s, _| {
                s.set_scroll_y_synced(target_y);
                s.scroll_y()
            });
            self.group.update(cx, |g, _| {
                g.last_observed[self.pane_index] = synced_y;
            });
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        _window: &mut Window,
        _cx: &mut App,
    ) {
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixel_and_ratio_sync_math() {
        assert_eq!(ScrollSyncMode::default(), ScrollSyncMode::Pixel);

        let px_leader = encode_leader_value(ScrollSyncMode::Pixel, 240.0, 800.0);
        assert_eq!(px_leader, 240.0);
        assert_eq!(decode_target_y(ScrollSyncMode::Pixel, px_leader, 500.0), 240.0);
        assert_eq!(decode_target_y(ScrollSyncMode::Pixel, px_leader, 180.0), 180.0);

        let ratio_leader = encode_leader_value(ScrollSyncMode::Ratio, 200.0, 800.0);
        assert!((ratio_leader - 0.25).abs() < 1e-6);
        assert!((decode_target_y(ScrollSyncMode::Ratio, ratio_leader, 1200.0) - 300.0).abs() < 1e-4);
        assert_eq!(encode_leader_value(ScrollSyncMode::Ratio, 0.0, 0.0), 0.0);
    }

    #[test]
    fn group_mode_and_enabled_transitions() {
        let mut group = ScrollSyncGroup::new(ScrollSyncMode::Pixel);
        assert!(group.is_enabled());
        assert_eq!(group.mode(), ScrollSyncMode::Pixel);

        group.set_mode(ScrollSyncMode::Ratio);
        assert_eq!(group.mode(), ScrollSyncMode::Ratio);

        group.set_enabled(false);
        assert!(!group.is_enabled());
        group.set_enabled(true);
        assert!(group.is_enabled());
    }
}
