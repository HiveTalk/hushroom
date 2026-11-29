//! Stateful sidebar model modeled on shadcn/ui v4's `SidebarProvider` & `useSidebar`.

use std::collections::BTreeMap;

use gpui::SharedString;

/// Visual chrome variant of a [`super::Sidebar`] + [`super::SidebarShell`] pair.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SidebarVariant {
    /// Classic flush edge sidebar with a hairline separator against the main content.
    #[default]
    Sidebar,
    /// Detached rounded panel floating inside an outer margin with subtle elevation.
    Floating,
    /// Recessed `theme.sidebar` frame surrounding an elevated rounded `SidebarInset` main canvas (`sidebar-08`).
    Inset,
}

impl SidebarVariant {
    pub const ALL: [Self; 3] = [Self::Sidebar, Self::Floating, Self::Inset];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Sidebar => "Flush",
            Self::Floating => "Floating",
            Self::Inset => "Inset",
        }
    }
}

/// Desktop collapse behavior matching shadcn/ui v4's `collapsible` prop.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SidebarCollapsible {
    /// Slides completely off-canvas when collapsed on desktop.
    #[default]
    Offcanvas,
    /// Collapses smoothly to a compact icon-only rail (`52px`) with hover tooltips (`sidebar-07`).
    Icon,
    /// Always expanded on desktop (useful for a fixed primary icon rail in dual-rail `sidebar-09`).
    None,
}

impl SidebarCollapsible {
    pub const ALL: [Self; 3] = [Self::Offcanvas, Self::Icon, Self::None];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Offcanvas => "Offcanvas",
            Self::Icon => "Icon Rail",
            Self::None => "Pinned",
        }
    }
}

/// Which horizontal edge the sidebar attaches to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SidebarSide {
    #[default]
    Left,
    Right,
}

/// Canonical stateful sidebar controller (`Entity<SidebarState>`) shared across trigger,
/// rail, collapsible groups, and `SidebarShell` — native GPUI counterpart to `SidebarProvider`.
#[derive(Clone, Debug)]
pub struct SidebarState {
    pub open: bool,
    pub open_mobile: bool,
    pub variant: SidebarVariant,
    pub collapsible: SidebarCollapsible,
    pub side: SidebarSide,
    pub width_px: f32,
    pub icon_width_px: f32,
    pub breakpoint_px: f32,
    pub is_resizing: bool,
    pub group_states: BTreeMap<SharedString, bool>,
}

impl Default for SidebarState {
    fn default() -> Self {
        Self::new()
    }
}

impl SidebarState {
    pub fn new() -> Self {
        Self {
            open: true,
            open_mobile: false,
            variant: SidebarVariant::Sidebar,
            collapsible: SidebarCollapsible::Offcanvas,
            side: SidebarSide::Left,
            width_px: 256.0,
            icon_width_px: 52.0,
            breakpoint_px: 840.0,
            is_resizing: false,
            group_states: BTreeMap::new(),
        }
    }

    pub fn variant(mut self, variant: SidebarVariant) -> Self {
        self.variant = variant;
        self
    }

    pub fn collapsible(mut self, collapsible: SidebarCollapsible) -> Self {
        self.collapsible = collapsible;
        self
    }

    pub fn side(mut self, side: SidebarSide) -> Self {
        self.side = side;
        self
    }

    pub fn width(mut self, width_px: f32) -> Self {
        self.width_px = width_px.clamp(180.0, 400.0);
        self
    }

    pub fn icon_width(mut self, icon_width_px: f32) -> Self {
        self.icon_width_px = icon_width_px.clamp(44.0, 68.0);
        self
    }

    pub fn default_open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    pub fn breakpoint(mut self, width_px: f32) -> Self {
        self.breakpoint_px = width_px.max(320.0);
        self
    }

    /// Toggles the mobile drawer when `is_compact` is true, otherwise toggles desktop `open`.
    pub fn toggle(&mut self, is_compact: bool) {
        if is_compact {
            self.open_mobile = !self.open_mobile;
        } else if self.collapsible != SidebarCollapsible::None {
            self.open = !self.open;
        }
    }

    pub fn set_open(&mut self, open: bool) {
        self.open = open;
    }

    pub fn set_open_mobile(&mut self, open: bool) {
        self.open_mobile = open;
    }

    /// True when the sidebar should render its compact icon-only rail (`52px`).
    pub fn is_icon_collapsed(&self, is_compact: bool) -> bool {
        !is_compact && !self.open && self.collapsible == SidebarCollapsible::Icon
    }

    /// True when the sidebar should be mounted inline on desktop.
    pub fn is_desktop_visible(&self) -> bool {
        self.open || self.collapsible != SidebarCollapsible::Offcanvas
    }

    /// Target desktop width in logical pixels for animated [`super::SidebarShell`] transitions.
    pub fn target_desktop_width(&self) -> f32 {
        match self.collapsible {
            SidebarCollapsible::None => self.width_px,
            SidebarCollapsible::Offcanvas => {
                if self.open {
                    self.width_px
                } else {
                    0.0
                }
            }
            SidebarCollapsible::Icon => {
                if self.open {
                    self.width_px
                } else {
                    self.icon_width_px
                }
            }
        }
    }

    /// Adjusts `width_px` during live `SidebarRail` dragging (automatically re-opening if closed).
    pub fn resize_by(&mut self, delta_px: f32) {
        let signed = match self.side {
            SidebarSide::Left => delta_px,
            SidebarSide::Right => -delta_px,
        };
        if !self.open {
            self.open = true;
        }
        self.width_px = (self.width_px + signed).clamp(180.0, 400.0);
    }

    /// Reads a named collapsible group's expanded state (falling back to `default_open`).
    pub fn is_group_open(&self, key: &str, default_open: bool) -> bool {
        self.group_states.get(key).copied().unwrap_or(default_open)
    }

    /// Flips a named collapsible group's expanded state.
    pub fn toggle_group(&mut self, key: impl Into<SharedString>, default_open: bool) {
        let k = key.into();
        let cur = self.group_states.get(&k).copied().unwrap_or(default_open);
        self.group_states.insert(k, !cur);
    }

    /// Sets every group in `keys` to `open` (used by Expand All / Collapse All controls).
    pub fn set_all_groups(&mut self, keys: &[&str], open: bool) {
        for &k in keys {
            self.group_states.insert(SharedString::from(k.to_string()), open);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidebar_state_transitions_and_group_memory() {
        let mut st = SidebarState::new()
            .variant(SidebarVariant::Inset)
            .collapsible(SidebarCollapsible::Icon)
            .width(264.0);

        assert!(st.open);
        assert!(!st.is_icon_collapsed(false));
        assert!(st.is_desktop_visible());
        assert_eq!(st.target_desktop_width(), 264.0);

        st.toggle(false);
        assert!(!st.open);
        assert!(st.is_icon_collapsed(false));
        assert!(st.is_desktop_visible());
        assert_eq!(st.target_desktop_width(), 52.0);

        st.resize_by(20.0);
        assert!(st.open);
        assert_eq!(st.width_px, 284.0);

        st.toggle(true);
        assert!(st.open_mobile);
        assert!(!st.is_icon_collapsed(true));

        assert!(st.is_group_open("docs", true));
        st.toggle_group("docs", true);
        assert!(!st.is_group_open("docs", true));
        st.set_all_groups(&["docs", "crates"], true);
        assert!(st.is_group_open("docs", false));
        assert!(st.is_group_open("crates", false));
    }
}
