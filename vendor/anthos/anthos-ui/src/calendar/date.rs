use gpui::SharedString;

/// Civil calendar date (`year`, `1..=12` `month`, `1..=31` `day`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SimpleDate {
    pub year: i32,
    pub month: u8,
    pub day: u8,
}

impl SimpleDate {
    pub const fn new(year: i32, month: u8, day: u8) -> Self {
        Self { year, month, day }
    }

    pub const fn is_leap_year(year: i32) -> bool {
        (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
    }

    pub const fn days_in_month(year: i32, month: u8) -> u32 {
        match month {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 => {
                if Self::is_leap_year(year) {
                    29
                } else {
                    28
                }
            }
            _ => 30,
        }
    }

    /// Day of week (`0 = Sunday .. 6 = Saturday`) via Sakamoto's Gregorian formula.
    pub const fn weekday(year: i32, month: u8, day: u8) -> u32 {
        const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
        let m = if month < 1 {
            0
        } else if month > 12 {
            11
        } else {
            (month - 1) as usize
        };
        let y = if month < 3 { year - 1 } else { year };
        let w = (y + y / 4 - y / 100 + y / 400 + T[m] + day as i32).rem_euclid(7);
        w as u32
    }

    pub const fn month_name(month: u8) -> &'static str {
        match month {
            1 => "January",
            2 => "February",
            3 => "March",
            4 => "April",
            5 => "May",
            6 => "June",
            7 => "July",
            8 => "August",
            9 => "September",
            10 => "October",
            11 => "November",
            12 => "December",
            _ => "Unknown",
        }
    }

    pub const fn month_short(month: u8) -> &'static str {
        match month {
            1 => "Jan",
            2 => "Feb",
            3 => "Mar",
            4 => "Apr",
            5 => "May",
            6 => "Jun",
            7 => "Jul",
            8 => "Aug",
            9 => "Sep",
            10 => "Oct",
            11 => "Nov",
            12 => "Dec",
            _ => "???",
        }
    }

    pub const fn prev_month(year: i32, month: u8) -> (i32, u8) {
        if month <= 1 {
            (year - 1, 12)
        } else {
            (year, month - 1)
        }
    }

    pub const fn next_month(year: i32, month: u8) -> (i32, u8) {
        if month >= 12 {
            (year + 1, 1)
        } else {
            (year, month + 1)
        }
    }

    pub fn add_days(self, delta: i32) -> Self {
        let mut y = self.year;
        let mut m = self.month;
        let mut d = self.day as i32 + delta;
        while d < 1 {
            let (py, pm) = Self::prev_month(y, m);
            y = py;
            m = pm;
            d += Self::days_in_month(y, m) as i32;
        }
        loop {
            let dim = Self::days_in_month(y, m) as i32;
            if d <= dim {
                break;
            }
            d -= dim;
            let (ny, nm) = Self::next_month(y, m);
            y = ny;
            m = nm;
        }
        Self::new(y, m, d as u8)
    }

    pub fn format_long(self) -> SharedString {
        SharedString::from(format!(
            "{} {}, {}",
            Self::month_name(self.month),
            self.day,
            self.year
        ))
    }

    pub fn format_short(self) -> SharedString {
        SharedString::from(format!(
            "{} {}, {}",
            Self::month_short(self.month),
            self.day,
            self.year
        ))
    }
}

/// Inclusive start..=end range for [`Calendar`] range mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DateRange {
    pub start: Option<SimpleDate>,
    pub end: Option<SimpleDate>,
}

impl DateRange {
    pub const fn new(start: Option<SimpleDate>, end: Option<SimpleDate>) -> Self {
        Self { start, end }
    }

    pub fn step_select(self, clicked: SimpleDate) -> Self {
        match (self.start, self.end) {
            (Some(s), None) => {
                if clicked < s {
                    Self {
                        start: Some(clicked),
                        end: Some(s),
                    }
                } else {
                    Self {
                        start: Some(s),
                        end: Some(clicked),
                    }
                }
            }
            _ => Self {
                start: Some(clicked),
                end: None,
            },
        }
    }

    pub fn contains(&self, date: SimpleDate) -> bool {
        match (self.start, self.end) {
            (Some(s), Some(e)) => date >= s && date <= e,
            (Some(s), None) => date == s,
            _ => false,
        }
    }

    pub fn format_label(&self) -> Option<SharedString> {
        match (self.start, self.end) {
            (Some(s), Some(e)) => Some(SharedString::from(format!(
                "{} – {}",
                s.format_short(),
                e.format_short()
            ))),
            (Some(s), None) => Some(s.format_short()),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sakamoto_weekdays_and_leap_years_match_civil_calendar() {
        assert_eq!(SimpleDate::weekday(2026, 11, 1), 0); // Sunday
        assert_eq!(SimpleDate::weekday(2026, 11, 3), 2); // Tuesday
        assert_eq!(SimpleDate::weekday(2026, 12, 1), 2); // Tuesday
        assert_eq!(SimpleDate::days_in_month(2024, 2), 29);
        assert_eq!(SimpleDate::days_in_month(2026, 2), 28);
        assert_eq!(SimpleDate::days_in_month(2000, 2), 29);
        assert_eq!(SimpleDate::days_in_month(1900, 2), 28);
    }

    #[test]
    fn add_days_crosses_month_and_year_boundaries() {
        let dec_30 = SimpleDate::new(2026, 12, 30);
        assert_eq!(dec_30.add_days(5), SimpleDate::new(2027, 1, 4));
        assert_eq!(SimpleDate::new(2027, 1, 4).add_days(-5), dec_30);
    }
}
