//! Schedules of five fields, and the days and minutes they stand for.
//!
//! Four programs read almost the same notation. [`vixie`](crate::vixie),
//! [`kubernetes`](crate::kubernetes) and [`github`](crate::github) hold what
//! each of them accepts.

use crate::civil::{DAY, Date, MINUTE};
use crate::engine::Calendar;

/// What a field counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    Minute,
    Hour,
    DayOfMonth,
    Month,
    DayOfWeek,
}

const LEAP_YEAR: i64 = 2028;

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];
const WEEKDAYS: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];

impl Unit {
    pub const ALL: [Self; 5] = [
        Self::Minute,
        Self::Hour,
        Self::DayOfMonth,
        Self::Month,
        Self::DayOfWeek,
    ];

    pub fn lowest(self) -> u32 {
        match self {
            Self::Minute | Self::Hour | Self::DayOfWeek => 0,
            Self::DayOfMonth | Self::Month => 1,
        }
    }

    /// The highest value, with Saturday as the last day of the week.
    pub fn highest(self) -> u32 {
        match self {
            Self::Minute => 59,
            Self::Hour => 23,
            Self::DayOfMonth => 31,
            Self::Month => 12,
            Self::DayOfWeek => 6,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Minute => "minute",
            Self::Hour => "hour",
            Self::DayOfMonth => "day of month",
            Self::Month => "month",
            Self::DayOfWeek => "day of week",
        }
    }

    /// The value of a name such as `jan` or `MON`.
    pub fn named(self, text: &str) -> Option<u32> {
        let names: &[&str] = match self {
            Self::Month => &MONTHS,
            Self::DayOfWeek => &WEEKDAYS,
            _ => &[],
        };
        let position = names
            .iter()
            .position(|name| name.eq_ignore_ascii_case(text))?;
        Some(u32::try_from(position).ok()? + self.lowest())
    }

    /// A field with every value.
    pub fn all(self) -> u64 {
        bits(self.lowest(), self.highest(), 1)
    }
}

/// The values from `low` to `high`, `step` apart, as a set of bits.
pub fn bits(low: u32, high: u32, step: u32) -> u64 {
    (low..=high.min(63))
        .step_by(step.max(1) as usize)
        .fold(0, |set, value| set | 1 << value)
}

/// One part of a list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Range {
    pub low: u32,
    pub high: u32,
    pub step: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    /// The values that match, value 0 in the lowest bit.
    pub bits: u64,
    /// Whether the program takes the field for one that does not limit the
    /// day, which decides how the two day fields are combined.
    pub open: bool,
    pub ranges: Vec<Range>,
    /// Whether the program picks one of the values by itself.
    pub random: bool,
    /// Text that the program reads over without a word.
    pub ignored: Option<String>,
    /// Whether a range ends on day 0 and means day 7.
    pub wraps: bool,
}

impl Field {
    pub fn new(ranges: Vec<Range>, open: bool) -> Self {
        let bits = ranges.iter().fold(0, |set, range| {
            set | bits(range.low, range.high, range.step)
        });
        Self {
            bits,
            open,
            ranges,
            random: false,
            ignored: None,
            wraps: false,
        }
    }

    pub fn has(&self, value: i64) -> bool {
        (0..64).contains(&value) && self.bits & (1 << value) != 0
    }

    /// The first value that matches, counting from `value`.
    fn next(&self, value: i64) -> Option<i64> {
        let rest = u32::try_from(value).ok().filter(|value| *value < 64)?;
        let left = self.bits >> rest;
        (left != 0).then(|| value + i64::from(left.trailing_zeros()))
    }

    pub fn values(&self) -> impl Iterator<Item = u32> {
        let bits = self.bits;
        (0..64).filter(move |value| bits & (1 << value) != 0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cron {
    pub minute: Field,
    pub hour: Field,
    pub day: Field,
    pub month: Field,
    pub weekday: Field,
    /// Whether cron treats it as a job that runs all the time, which it does
    /// when the minute or the hour starts with an asterisk.
    pub wild: bool,
    /// Whether there is any time that matches.
    possible: bool,
}

/// Why a schedule is refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct Refused(pub String);

impl Cron {
    /// Reads the five fields with the rules of one program.
    pub fn read(
        fields: [&str; 5],
        read: impl Fn(Unit, &str) -> Result<Field, Refused>,
    ) -> Result<Self, Refused> {
        let [minute, hour, day, month, weekday] = fields;
        let mut cron = Self {
            minute: read(Unit::Minute, minute)?,
            hour: read(Unit::Hour, hour)?,
            day: read(Unit::DayOfMonth, day)?,
            month: read(Unit::Month, month)?,
            weekday: read(Unit::DayOfWeek, weekday)?,
            wild: minute.starts_with('*') || hour.starts_with('*'),
            possible: false,
        };
        cron.possible = cron.is_possible();
        Ok(cron)
    }

    fn is_possible(&self) -> bool {
        let days = (1..=12)
            .filter(|month| self.month.has(*month))
            .map(|month| Date::new(LEAP_YEAR, month, 1).days_in_month())
            .max();
        let has_day = days.is_some_and(|days| (1..=days).any(|day| self.day.has(day)));
        let has_weekday = self.weekday.bits != 0;
        let has_date = if self.needs_both_days() {
            has_day && has_weekday
        } else {
            has_day || (has_weekday && days.is_some())
        };
        has_date && self.hour.bits != 0 && self.minute.bits != 0
    }

    /// Whether there is any time that matches.
    pub fn possible(&self) -> bool {
        self.possible
    }

    pub fn field(&self, unit: Unit) -> &Field {
        match unit {
            Unit::Minute => &self.minute,
            Unit::Hour => &self.hour,
            Unit::DayOfMonth => &self.day,
            Unit::Month => &self.month,
            Unit::DayOfWeek => &self.weekday,
        }
    }

    /// Whether a day has to match both day fields and not just one of them.
    pub fn needs_both_days(&self) -> bool {
        self.day.open || self.weekday.open
    }

    /// The days of the month outside of which it never runs.
    pub fn day_limit(&self) -> u64 {
        if self.needs_both_days() || self.weekday.bits == 0 {
            self.day.bits
        } else {
            Unit::DayOfMonth.all()
        }
    }

    pub fn matches_day(&self, date: Date) -> bool {
        let day = self.day.has(date.day);
        let weekday = self.weekday.has(date.weekday());
        if self.needs_both_days() {
            day && weekday
        } else {
            day || weekday
        }
    }

    /// The first matching minute of a day, counting from a minute of it.
    fn next_minute(&self, from: i64) -> Option<i64> {
        let (hour, minute) = (from / 60, from % 60);
        if self.hour.has(hour)
            && let Some(minute) = self.minute.next(minute)
        {
            return Some(hour * 60 + minute);
        }
        let hour = self.hour.next(hour + 1)?;
        Some(hour * 60 + self.minute.next(0)?)
    }
}

impl Calendar for Cron {
    fn next(&self, from: i64, until: i64) -> Option<i64> {
        if !self.possible {
            return None;
        }
        let mut at = from.div_euclid(MINUTE) + i64::from(from.rem_euclid(MINUTE) > 0);
        while at * MINUTE < until {
            let date = Date::of(at * MINUTE);
            if !self.month.has(date.month) {
                at = date.next_month().midnight() / MINUTE;
                continue;
            }
            let midnight = date.midnight() / MINUTE;
            if self.matches_day(date)
                && let Some(minute) = self.next_minute(at - midnight)
            {
                let found = (midnight + minute) * MINUTE;
                return (found < until).then_some(found);
            }
            at = midnight + DAY / MINUTE;
        }
        None
    }

    fn every_hour(&self) -> bool {
        self.hour.bits & Unit::Hour.all() == Unit::Hour.all()
    }
}

/// The short forms that every program but GitHub knows, as five fields.
pub fn shorthand(name: &str) -> Option<[&'static str; 5]> {
    Some(match name {
        "@yearly" | "@annually" => ["0", "0", "1", "1", "*"],
        "@monthly" => ["0", "0", "1", "*", "*"],
        "@weekly" => ["0", "0", "*", "*", "0"],
        "@daily" | "@midnight" => ["0", "0", "*", "*", "*"],
        "@hourly" => ["0", "*", "*", "*", "*"],
        _ => return None,
    })
}
