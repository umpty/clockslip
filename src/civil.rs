//! Dates and times of day, without a time zone.
//!
//! A local time is a number of microseconds since 1970-01-01 00:00 on the
//! clock of its place, so that comparing and adding are plain arithmetic.

pub const SECOND: i64 = 1_000_000;
pub const MINUTE: i64 = 60 * SECOND;
pub const HOUR: i64 = 60 * MINUTE;
pub const DAY: i64 = 24 * HOUR;

const DAYS_PER_ERA: i64 = 146_097;
const DAYS_TO_1970: i64 = 719_468;

/// A calendar date. Months and days count from 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Date {
    pub year: i64,
    pub month: i64,
    pub day: i64,
}

impl Date {
    pub fn new(year: i64, month: i64, day: i64) -> Self {
        Self { year, month, day }
    }

    /// The date of a local time.
    pub fn of(local: i64) -> Self {
        Self::from_days(local.div_euclid(DAY))
    }

    /// The date that is `days` after 1970-01-01.
    pub fn from_days(days: i64) -> Self {
        // Years start in March here, so that a leap day is the last of its year.
        let days = days + DAYS_TO_1970;
        let era = days.div_euclid(DAYS_PER_ERA);
        let day_of_era = days.rem_euclid(DAYS_PER_ERA);
        let year_of_era =
            (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
        let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let shifted = (5 * day_of_year + 2) / 153;
        let month = if shifted < 10 {
            shifted + 3
        } else {
            shifted - 9
        };
        Self {
            year: year_of_era + era * 400 + i64::from(month <= 2),
            month,
            day: day_of_year - (153 * shifted + 2) / 5 + 1,
        }
    }

    /// Days since 1970-01-01.
    pub fn days(self) -> i64 {
        let year = self.year - i64::from(self.month <= 2);
        let era = year.div_euclid(400);
        let year_of_era = year.rem_euclid(400);
        let day_of_year = (153 * ((self.month + 9) % 12) + 2) / 5 + self.day - 1;
        let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
        era * DAYS_PER_ERA + day_of_era - DAYS_TO_1970
    }

    /// Midnight at the start of the day, as a local time.
    pub fn midnight(self) -> i64 {
        self.days() * DAY
    }

    /// The day of the week, 0 for Sunday.
    pub fn weekday(self) -> i64 {
        (self.days() + 4).rem_euclid(7)
    }

    /// The first day of the next month.
    #[must_use]
    pub fn next_month(self) -> Self {
        if self.month == 12 {
            Self::new(self.year + 1, 1, 1)
        } else {
            Self::new(self.year, self.month + 1, 1)
        }
    }

    pub fn days_in_month(self) -> i64 {
        self.next_month().days() - Self::new(self.year, self.month, 1).days()
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    proptest! {
        #[test]
        fn agrees_with_another_calendar(days in -20_000_i64..200_000) {
            let date = Date::from_days(days);
            let other = jiff::civil::date(1970, 1, 1)
                .checked_add(jiff::Span::new().days(days))
                .unwrap();
            prop_assert_eq!(
                (date.year, date.month, date.day),
                (other.year().into(), other.month().into(), other.day().into())
            );
            prop_assert_eq!(date.days(), days);
            prop_assert_eq!(date.weekday(), i64::from(other.weekday().to_sunday_zero_offset()));
            prop_assert_eq!(date.days_in_month(), i64::from(other.days_in_month()));
        }
    }
}
