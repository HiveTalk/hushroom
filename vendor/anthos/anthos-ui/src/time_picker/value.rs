/// Clock time value (`hour` in `0..=23`, `minute` in `0..=59`, `second` in `0..=59`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimeValue {
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

impl Default for TimeValue {
    fn default() -> Self {
        Self::new(9, 0, 0)
    }
}

impl TimeValue {
    pub const PRESETS: [(&'static str, TimeValue); 4] = [
        ("09:00", TimeValue::new(9, 0, 0)),
        ("12:00", TimeValue::new(12, 0, 0)),
        ("15:00", TimeValue::new(15, 0, 0)),
        ("18:00", TimeValue::new(18, 0, 0)),
    ];

    pub const fn new(hour: u8, minute: u8, second: u8) -> Self {
        Self {
            hour: if hour > 23 { 23 } else { hour },
            minute: if minute > 59 { 59 } else { minute },
            second: if second > 59 { 59 } else { second },
        }
    }

    /// Format as 24-hour `HH:MM`.
    pub fn format_24h(self) -> String {
        format!("{:02}:{:02}", self.hour.min(23), self.minute.min(59))
    }

    /// Format as 24-hour `HH:MM:SS`.
    pub fn format_24h_with_seconds(self) -> String {
        format!(
            "{:02}:{:02}:{:02}",
            self.hour.min(23),
            self.minute.min(59),
            self.second.min(59)
        )
    }

    /// Format as 12-hour `hh:MM AM/PM`.
    pub fn format_12h(self) -> String {
        let h24 = self.hour.min(23);
        let period = if h24 < 12 { "AM" } else { "PM" };
        let h12 = match h24 % 12 {
            0 => 12,
            v => v,
        };
        format!("{:02}:{:02} {}", h12, self.minute.min(59), period)
    }

    /// Format as 12-hour `hh:MM:SS AM/PM`.
    pub fn format_12h_with_seconds(self) -> String {
        let h24 = self.hour.min(23);
        let period = if h24 < 12 { "AM" } else { "PM" };
        let h12 = match h24 % 12 {
            0 => 12,
            v => v,
        };
        format!(
            "{:02}:{:02}:{:02} {}",
            h12,
            self.minute.min(59),
            self.second.min(59),
            period
        )
    }

    /// Add signed `delta` minutes, wrapping cleanly across midnight (`0..1440`).
    pub fn add_minutes(self, delta: i32) -> Self {
        let base = i32::from(self.hour.min(23)) * 60 + i32::from(self.minute.min(59));
        let wrapped = (base + delta).rem_euclid(24 * 60);
        Self {
            hour: (wrapped / 60) as u8,
            minute: (wrapped % 60) as u8,
            second: self.second.min(59),
        }
    }

    pub const fn is_pm(self) -> bool {
        self.hour >= 12
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_12h_and_24h_accurately() {
        assert_eq!(TimeValue::new(0, 5, 0).format_24h(), "00:05");
        assert_eq!(TimeValue::new(0, 5, 0).format_12h(), "12:05 AM");
        assert_eq!(TimeValue::new(12, 30, 0).format_12h(), "12:30 PM");
        assert_eq!(TimeValue::new(15, 45, 9).format_24h(), "15:45");
        assert_eq!(TimeValue::new(15, 45, 9).format_12h(), "03:45 PM");
        assert_eq!(
            TimeValue::new(15, 45, 9).format_24h_with_seconds(),
            "15:45:09"
        );
    }

    #[test]
    fn wraps_minutes_across_midnight() {
        let late = TimeValue::new(23, 50, 12);
        assert_eq!(late.add_minutes(25), TimeValue::new(0, 15, 12));

        let early = TimeValue::new(0, 10, 0);
        assert_eq!(early.add_minutes(-25), TimeValue::new(23, 45, 0));
    }
}
