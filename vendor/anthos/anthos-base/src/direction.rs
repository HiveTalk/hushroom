//! Bidirectional (`LTR` / `RTL`) writing direction global and [`LogicalStyledExt`] trait.

use anthos_core::Direction;
use gpui::{AbsoluteLength, App, DefiniteLength, Global, Length, Styled};

/// Global active [`Direction`] (`Ltr` by default).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct GlobalDirection(pub Direction);

impl Global for GlobalDirection {}

/// Installs or updates the global layout [`Direction`].
pub fn set_direction(dir: Direction, cx: &mut App) {
    let changed = cx
        .try_global::<GlobalDirection>()
        .is_none_or(|cur| cur.0 != dir);
    cx.set_global(GlobalDirection(dir));
    if changed {
        cx.refresh_windows();
    }
}

/// Convenience reader for [`Direction`] on [`gpui::App`].
pub trait ActiveDirection {
    fn direction(&self) -> Direction;
}

impl ActiveDirection for App {
    fn direction(&self) -> Direction {
        self.try_global::<GlobalDirection>()
            .map_or(Direction::Ltr, |g| g.0)
    }
}

/// Direction-aware logical spacing, border, corner radius, and row flow helpers for GPUI elements.
pub trait LogicalStyledExt: Styled + Sized {
    /// Applies horizontal flex flow honoring `dir` (`Row` in `Ltr`, `RowReverse` in `Rtl`).
    fn flex_row_dir(self, dir: Direction) -> Self {
        match dir {
            Direction::Ltr => self.flex_row(),
            Direction::Rtl => self.flex_row_reverse(),
        }
    }

    /// Logical `padding-inline-start`.
    fn ps(self, dir: Direction, len: impl Into<DefiniteLength> + Clone) -> Self {
        match dir {
            Direction::Ltr => self.pl(len),
            Direction::Rtl => self.pr(len),
        }
    }

    /// Logical `padding-inline-end`.
    fn pe(self, dir: Direction, len: impl Into<DefiniteLength> + Clone) -> Self {
        match dir {
            Direction::Ltr => self.pr(len),
            Direction::Rtl => self.pl(len),
        }
    }

    /// Logical `margin-inline-start`.
    fn ms(self, dir: Direction, len: impl Into<Length> + Clone) -> Self {
        match dir {
            Direction::Ltr => self.ml(len),
            Direction::Rtl => self.mr(len),
        }
    }

    /// Logical `margin-inline-end`.
    fn me(self, dir: Direction, len: impl Into<Length> + Clone) -> Self {
        match dir {
            Direction::Ltr => self.mr(len),
            Direction::Rtl => self.ml(len),
        }
    }

    /// Logical `border-inline-start-width`.
    fn border_s(self, dir: Direction, width: impl Into<AbsoluteLength> + Clone) -> Self {
        match dir {
            Direction::Ltr => self.border_l(width),
            Direction::Rtl => self.border_r(width),
        }
    }

    /// Logical `1px` inline-start border.
    fn border_s_1(self, dir: Direction) -> Self {
        match dir {
            Direction::Ltr => self.border_l_1(),
            Direction::Rtl => self.border_r_1(),
        }
    }

    /// Logical `border-inline-end-width`.
    fn border_e(self, dir: Direction, width: impl Into<AbsoluteLength> + Clone) -> Self {
        match dir {
            Direction::Ltr => self.border_r(width),
            Direction::Rtl => self.border_l(width),
        }
    }

    /// Logical `1px` inline-end border.
    fn border_e_1(self, dir: Direction) -> Self {
        match dir {
            Direction::Ltr => self.border_r_1(),
            Direction::Rtl => self.border_l_1(),
        }
    }

    /// Logical `border-start-start-radius` + `border-end-start-radius`.
    fn rounded_s(self, dir: Direction, r: impl Into<AbsoluteLength> + Copy) -> Self {
        match dir {
            Direction::Ltr => self.rounded_tl(r).rounded_bl(r),
            Direction::Rtl => self.rounded_tr(r).rounded_br(r),
        }
    }

    /// Logical `border-start-end-radius` + `border-end-end-radius`.
    fn rounded_e(self, dir: Direction, r: impl Into<AbsoluteLength> + Copy) -> Self {
        match dir {
            Direction::Ltr => self.rounded_tr(r).rounded_br(r),
            Direction::Rtl => self.rounded_tl(r).rounded_bl(r),
        }
    }
}

impl<T: Styled + Sized> LogicalStyledExt for T {}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{div, px, DefiniteLength, FlexDirection};

    #[test]
    fn logical_helpers_resolve_opposite_edges_across_ltr_and_rtl() {
        let mut ltr = div().flex_row_dir(Direction::Ltr).ps(Direction::Ltr, px(12.0));
        let mut rtl = div().flex_row_dir(Direction::Rtl).ps(Direction::Rtl, px(12.0));

        let expected: DefiniteLength = px(12.0).into();
        assert_eq!(ltr.style().flex_direction, Some(FlexDirection::Row));
        assert_eq!(ltr.style().padding.left, Some(expected));
        assert_eq!(ltr.style().padding.right, None);

        assert_eq!(rtl.style().flex_direction, Some(FlexDirection::RowReverse));
        assert_eq!(rtl.style().padding.right, Some(expected));
        assert_eq!(rtl.style().padding.left, None);
    }
}
