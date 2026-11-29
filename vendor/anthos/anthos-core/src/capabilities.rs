//! Shared component capability traits and uniform control sizing tokens.
//!
//! Elevated to `anthos-core` so `Icon`, `Input`, `SmoothScrollViewport`,
//! and every `anthos-ui` control share one canonical density scale and trait API.

/// Canonical control density scale across Anthos interactive components.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum ControlSize {
    /// `24px` height, `11px` font, `8px` horizontal padding, `12px` icon.
    Xs,
    /// `32px` height, `13px` font, `12px` horizontal padding, `14px` icon.
    Sm,
    /// `36px` height, `14px` font, `16px` horizontal padding, `16px` icon (`shadcn/ui` default `h-9`).
    #[default]
    Md,
    /// `40px` height, `15px` font, `20px` horizontal padding, `18px` icon.
    Lg,
}

impl ControlSize {
    /// Ordered array of every [`ControlSize`] variant from smallest to largest.
    pub const ALL: [ControlSize; 4] = [
        ControlSize::Xs,
        ControlSize::Sm,
        ControlSize::Md,
        ControlSize::Lg,
    ];

    /// Human-readable short label (`"XS"`, `"SM"`, `"MD"`, `"LG"`).
    pub fn label(self) -> &'static str {
        match self {
            ControlSize::Xs => "XS",
            ControlSize::Sm => "SM",
            ControlSize::Md => "MD",
            ControlSize::Lg => "LG",
        }
    }

    /// Control outer height in logical pixels (`24.0`, `32.0`, `36.0`, `40.0`).
    pub fn height_px(self) -> f32 {
        match self {
            ControlSize::Xs => 24.0,
            ControlSize::Sm => 32.0,
            ControlSize::Md => 36.0,
            ControlSize::Lg => 40.0,
        }
    }

    /// Control label font size in logical pixels (`11.0`, `13.0`, `14.0`, `15.0`).
    pub fn font_px(self) -> f32 {
        match self {
            ControlSize::Xs => 11.0,
            ControlSize::Sm => 13.0,
            ControlSize::Md => 14.0,
            ControlSize::Lg => 15.0,
        }
    }

    /// Control horizontal padding in logical pixels (`8.0`, `12.0`, `16.0`, `20.0`).
    pub fn pad_x_px(self) -> f32 {
        match self {
            ControlSize::Xs => 8.0,
            ControlSize::Sm => 12.0,
            ControlSize::Md => 16.0,
            ControlSize::Lg => 20.0,
        }
    }

    /// Standard icon size paired with this control density (`12.0`, `14.0`, `16.0`, `18.0`).
    pub fn icon_px(self) -> f32 {
        match self {
            ControlSize::Xs => 12.0,
            ControlSize::Sm => 14.0,
            ControlSize::Md => 16.0,
            ControlSize::Lg => 18.0,
        }
    }

    /// Standard internal gap in logical pixels (`4.0`, `6.0`, `8.0`, `8.0`).
    pub fn gap_px(self) -> f32 {
        match self {
            ControlSize::Xs => 4.0,
            ControlSize::Sm => 6.0,
            ControlSize::Md => 8.0,
            ControlSize::Lg => 8.0,
        }
    }
}

/// Capability trait for controls that support uniform [`ControlSize`] scaling.
pub trait Sizable: Sized {
    fn with_control_size(self, size: ControlSize) -> Self;

    fn xsmall(self) -> Self {
        self.with_control_size(ControlSize::Xs)
    }

    fn small(self) -> Self {
        self.with_control_size(ControlSize::Sm)
    }

    fn medium(self) -> Self {
        self.with_control_size(ControlSize::Md)
    }

    fn large(self) -> Self {
        self.with_control_size(ControlSize::Lg)
    }
}

/// Capability trait for controls that can be interactively disabled.
pub trait Disableable: Sized {
    fn with_disabled(self, disabled: bool) -> Self;
}

/// Capability trait for controls that expose a binary selected/active state.
pub trait Selectable: Sized {
    fn with_selected(self, selected: bool) -> Self;
}

/// Interactive pointer state for unified widget surface/border resolution.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum InteractionState {
    #[default]
    Idle,
    Hovered,
    Pressed,
    Disabled,
}

/// Unified interaction and semantic status descriptor for controls and surfaces.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct WidgetStatus {
    pub interaction: InteractionState,
    pub selected: bool,
    pub open: bool,
    pub focused: bool,
    pub error: bool,
}

impl WidgetStatus {
    pub const fn idle() -> Self {
        Self {
            interaction: InteractionState::Idle,
            selected: false,
            open: false,
            focused: false,
            error: false,
        }
    }

    pub const fn with_interaction(mut self, interaction: InteractionState) -> Self {
        self.interaction = interaction;
        self
    }

    pub const fn disabled(mut self, disabled: bool) -> Self {
        if disabled {
            self.interaction = InteractionState::Disabled;
        } else if matches!(self.interaction, InteractionState::Disabled) {
            self.interaction = InteractionState::Idle;
        }
        self
    }

    pub const fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub const fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    pub const fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    pub const fn error(mut self, error: bool) -> Self {
        self.error = error;
        self
    }

    #[inline]
    pub const fn is_disabled(self) -> bool {
        matches!(self.interaction, InteractionState::Disabled)
    }

    #[inline]
    pub const fn is_hovered(self) -> bool {
        matches!(self.interaction, InteractionState::Hovered)
    }

    #[inline]
    pub const fn is_pressed(self) -> bool {
        matches!(self.interaction, InteractionState::Pressed)
    }
}
