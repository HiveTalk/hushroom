//! Calendar matching `shadcn/ui` v4 (`registry/new-york-v4/ui/calendar.tsx`).
//!
//! Includes a pure-Rust proleptic Gregorian [`SimpleDate`] & [`DateRange`] model,
//! uncontrolled/controlled month paging across arbitrary years, outside-month days,
//! single & range selection modes, and keyboard arrow-day navigation.

mod date;
mod render;

pub use date::{DateRange, SimpleDate};

use std::sync::Arc;

use anthos_core::{ControlSize, Disableable};
use gpui::{App, ElementId, FocusHandle, IntoElement, SharedString, StyleRefinement, Styled, Window};

#[derive(IntoElement)]
pub struct Calendar {
    pub(super) id: ElementId,
    pub(super) viewed_ym: Option<(i32, u8)>,
    pub(super) default_ym: (i32, u8),
    pub(super) selected_date: Option<Option<SimpleDate>>,
    pub(super) default_date: Option<SimpleDate>,
    pub(super) range_mode: bool,
    pub(super) selected_range: Option<DateRange>,
    pub(super) default_range: DateRange,
    pub(super) today: Option<SimpleDate>,
    pub(super) show_outside_days: bool,
    pub(super) size: ControlSize,
    pub(super) disabled: bool,
    pub(super) focus_handle: Option<FocusHandle>,
    pub(super) style: StyleRefinement,
    pub(super) on_select_date: Option<Arc<dyn Fn(SimpleDate, &mut Window, &mut App) + 'static>>,
    pub(super) on_select_range: Option<Arc<dyn Fn(DateRange, &mut Window, &mut App) + 'static>>,
    pub(super) on_select_day: Option<Arc<dyn Fn(u32, &mut Window, &mut App) + 'static>>,
    pub(super) on_month_change: Option<Arc<dyn Fn((i32, u8), &mut Window, &mut App) + 'static>>,
    pub(super) on_prev: Option<Arc<dyn Fn(&mut Window, &mut App) + 'static>>,
    pub(super) on_next: Option<Arc<dyn Fn(&mut Window, &mut App) + 'static>>,
}

impl Calendar {
    pub fn new(id: impl Into<ElementId>) -> Self {
        let default_today = SimpleDate::new(2026, 11, 3);
        Self {
            id: id.into(),
            viewed_ym: None,
            default_ym: (2026, 11),
            selected_date: None,
            default_date: Some(default_today),
            range_mode: false,
            selected_range: None,
            default_range: DateRange::default(),
            today: Some(default_today),
            show_outside_days: true,
            size: ControlSize::default(),
            disabled: false,
            focus_handle: None,
            style: StyleRefinement::default(),
            on_select_date: None,
            on_select_range: None,
            on_select_day: None,
            on_month_change: None,
            on_prev: None,
            on_next: None,
        }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn default_month(mut self, year: i32, month: u8) -> Self {
        self.default_ym = (year, month.clamp(1, 12));
        self
    }

    pub fn viewed_month(mut self, year: i32, month: u8) -> Self {
        self.viewed_ym = Some((year, month.clamp(1, 12)));
        self
    }

    /// Parse `"November 2026"` into `(year, month)` for compatibility.
    pub fn month_label(mut self, label: impl Into<SharedString>) -> Self {
        let s: SharedString = label.into();
        if let Some((m_str, y_str)) = s.as_ref().split_once(' ') {
            if let Ok(year) = y_str.trim().parse::<i32>() {
                let month = match m_str.trim().to_ascii_lowercase().as_str() {
                    "january" | "jan" => 1,
                    "february" | "feb" => 2,
                    "march" | "mar" => 3,
                    "april" | "apr" => 4,
                    "may" => 5,
                    "june" | "jun" => 6,
                    "july" | "jul" => 7,
                    "august" | "aug" => 8,
                    "september" | "sep" => 9,
                    "october" | "oct" => 10,
                    "november" | "nov" => 11,
                    "december" | "dec" => 12,
                    _ => 11,
                };
                self.default_ym = (year, month);
            }
        }
        self
    }

    pub fn days_in_month(self, _count: u32) -> Self {
        self
    }

    pub fn first_weekday(self, _weekday: u32) -> Self {
        self
    }

    pub fn selected_date(mut self, date: Option<SimpleDate>) -> Self {
        self.selected_date = Some(date);
        if let Some(d) = date {
            self.default_ym = (d.year, d.month);
        }
        self
    }

    pub fn default_date(mut self, date: Option<SimpleDate>) -> Self {
        self.default_date = date;
        if let Some(d) = date {
            self.default_ym = (d.year, d.month);
        }
        self
    }

    pub fn selected_day(mut self, day: Option<u32>) -> Self {
        let (y, m) = self.viewed_ym.unwrap_or(self.default_ym);
        self.default_date = day.map(|d| SimpleDate::new(y, m, d as u8));
        self
    }

    pub fn range_mode(mut self, enabled: bool) -> Self {
        self.range_mode = enabled;
        self
    }

    pub fn selected_range(mut self, range: DateRange) -> Self {
        self.range_mode = true;
        if let Some(s) = range.start {
            self.default_ym = (s.year, s.month);
        }
        self.selected_range = Some(range);
        self
    }

    pub fn default_range(mut self, range: DateRange) -> Self {
        self.range_mode = true;
        if let Some(s) = range.start {
            self.default_ym = (s.year, s.month);
        }
        self.default_range = range;
        self
    }

    pub fn today_date(mut self, today: Option<SimpleDate>) -> Self {
        self.today = today;
        self
    }

    pub fn today(mut self, day: Option<u32>) -> Self {
        let (y, m) = self.viewed_ym.unwrap_or(self.default_ym);
        self.today = day.map(|d| SimpleDate::new(y, m, d as u8));
        self
    }

    pub fn show_outside_days(mut self, show: bool) -> Self {
        self.show_outside_days = show;
        self
    }

    pub fn track_focus(mut self, handle: &FocusHandle) -> Self {
        self.focus_handle = Some(handle.clone());
        self
    }

    pub fn format_day(&self, day: u32) -> SharedString {
        let (y, m) = self.viewed_ym.unwrap_or(self.default_ym);
        SimpleDate::new(y, m, day as u8).format_long()
    }

    pub fn on_select_date(
        mut self,
        handler: impl Fn(SimpleDate, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select_date = Some(Arc::new(handler));
        self
    }

    pub fn on_select_range(
        mut self,
        handler: impl Fn(DateRange, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.range_mode = true;
        self.on_select_range = Some(Arc::new(handler));
        self
    }

    pub fn on_select(
        mut self,
        handler: impl Fn(u32, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select_day = Some(Arc::new(handler));
        self
    }

    pub fn on_month_change(
        mut self,
        handler: impl Fn((i32, u8), &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_month_change = Some(Arc::new(handler));
        self
    }

    pub fn on_prev(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_prev = Some(Arc::new(handler));
        self
    }

    pub fn on_next(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_next = Some(Arc::new(handler));
        self
    }
}

impl anthos_core::Sizable for Calendar {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
}

impl Disableable for Calendar {
    fn with_disabled(self, disabled: bool) -> Self {
        Calendar::disabled(self, disabled)
    }
}

impl Styled for Calendar {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}
