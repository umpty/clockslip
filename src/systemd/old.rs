//! The search for the next run in versions of systemd from before December
//! 2026.
//!
//! A step such as `0/7` has no end, so after the last value the search goes on
//! with a time like 28:00. The C library turns that into a time of the next day,
//! and the search then sets the hour to zero, but keeps the note that this is
//! summer time. When the start of that day is in winter time, the C library
//! goes back an hour, to the day before, and the search starts again. After a
//! thousand rounds systemd gives up, and the timer ends. Steps of months and of
//! days fail in the same way.
//!
//! This walks in the same steps, to find the timers that end.

use super::{Component, Components, Expression, next_value};
use crate::civil::{DAY, Date, HOUR, MINUTE};
use crate::zone::{LAST_YEAR, Zone};

const MOST_ROUNDS: usize = 1000;

/// How the search ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum End {
    Found,
    Never,
    /// It runs in a circle.
    Lost,
}

/// A time as the C library takes it, whose parts can be too large.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Parts {
    year: i64,
    month: i64,
    day: i64,
    hour: i64,
    minute: i64,
    microsecond: i64,
    summer: Option<bool>,
}

impl Parts {
    fn of(instant: i64, zone: &Zone) -> Self {
        let span = &zone.spans()[zone.span_at(instant)];
        let local = instant + span.offset;
        let date = Date::of(local);
        let time = local.rem_euclid(DAY);
        Self {
            year: date.year,
            month: date.month,
            day: date.day,
            hour: time / HOUR,
            minute: time % HOUR / MINUTE,
            microsecond: time % MINUTE,
            summer: Some(span.summer),
        }
    }

    /// The same time with parts that are not too large, after `mktime`.
    fn normal(self, zone: &Zone) -> Self {
        let month = Date::new(
            self.year + (self.month - 1).div_euclid(12),
            (self.month - 1).rem_euclid(12) + 1,
            1,
        );
        let time = self.hour * HOUR + self.minute * MINUTE + self.microsecond;
        let local = (month.days() + self.day - 1) * DAY + time;
        Self::of(instant(local, self.summer, zone), zone)
    }

    /// Sets the parts from the hour on to zero.
    fn at_midnight(self) -> Self {
        Self {
            hour: 0,
            minute: 0,
            microsecond: 0,
            ..self
        }
    }

    /// The first moment of a month, which may be one too many.
    fn month(self, year: i64, month: i64) -> Self {
        Self {
            year,
            month,
            day: 1,
            ..self.at_midnight()
        }
    }
}

/// The instant of a local time. Where the clock does not have the wanted season
/// then, the offset of the nearest one that has it is taken.
fn instant(local: i64, summer: Option<bool>, zone: &Zone) -> i64 {
    let spans = zone.spans();
    let near = zone.span_at(local);
    let shown = zone.instants(local);
    let wanted = |at: &&i64| summer.is_none_or(|summer| spans[zone.span_at(**at)].summer == summer);
    if let Some(at) = shown.iter().find(wanted) {
        return *at;
    }
    let other = summer.and_then(|summer| {
        let first = near.saturating_sub(3);
        let around = &spans[first..spans.len().min(near + 4)];
        around
            .iter()
            .filter(|span| span.summer == summer)
            .min_by_key(|span| (span.start - local).abs().min((span.end - local).abs()))
    });
    match (other, shown.first()) {
        (Some(span), _) => local - span.offset,
        (None, Some(at)) => *at,
        // A time that is left out is taken with the clock from before the jump.
        (None, None) => {
            let mut before = spans.iter().rev();
            let before = before.find(|span| span.local_start() <= local);
            local - before.map_or(0, |span| span.offset)
        }
    }
}

/// What became of a time whose parts were set.
enum Bounds {
    Kept,
    /// It became another time, from which the search goes on.
    Moved(Parts),
    Refused,
}

fn within_bounds(parts: Parts, zone: &Zone) -> Bounds {
    if parts.year > LAST_YEAR {
        return Bounds::Refused;
    }
    let mut moved = parts.normal(zone);
    let order = if moved.year != parts.year {
        let order = moved.year.cmp(&parts.year);
        (moved.month, moved.day) = (1, 1);
        order
    } else if moved.month != parts.month {
        let order = moved.month.cmp(&parts.month);
        moved.day = 1;
        order
    } else if moved.day != parts.day {
        let order = moved.day.cmp(&parts.day);
        moved.hour = 0;
        order
    } else if moved.hour != parts.hour {
        let order = moved.hour.cmp(&parts.hour);
        moved.minute = 0;
        order
    } else {
        (moved.minute, moved.microsecond).cmp(&(parts.minute, parts.microsecond))
    };
    if order.is_lt() {
        Bounds::Refused
    } else if order.is_gt() {
        Bounds::Moved(moved)
    } else {
        Bounds::Kept
    }
}

/// Searches for the first run after an instant.
pub(super) fn search(expression: &Expression, zone: &Zone, after: i64) -> End {
    let mut parts = Parts::of(after + 1, zone);
    for _ in 0..MOST_ROUNDS {
        parts = parts.normal(zone);
        parts.summer = None;
        match round(expression, zone, parts) {
            Ok(next) => parts = next,
            Err(end) => return end,
        }
    }
    End::Lost
}

/// The part that matches from a value on, and whether it is another one.
fn matching(components: Option<&Vec<Component>>, value: i64) -> Option<(i64, bool)> {
    let found = next_value(components, value)?;
    Some((found, found != value))
}

/// One round of the search, which ends it or tells where the next one starts.
fn round(expression: &Expression, zone: &Zone, mut parts: Parts) -> Result<Parts, End> {
    let (year, changed) = matching(expression.year.as_ref(), parts.year).ok_or(End::Never)?;
    if changed {
        parts = parts.month(year, 1);
    }
    if !matches!(within_bounds(parts, zone), Bounds::Kept) {
        return Err(End::Never);
    }

    let next = parts.month(parts.year + 1, 1);
    let (month, changed) = matching(expression.month.as_ref(), parts.month).unwrap_or((0, true));
    if month == 0 {
        return Ok(next);
    }
    if changed {
        parts = parts.month(parts.year, month);
    }
    match within_bounds(parts, zone) {
        Bounds::Kept => {}
        Bounds::Moved(moved) => return Ok(moved),
        Bounds::Refused => return Ok(next),
    }

    let next = parts.month(parts.year, parts.month + 1);
    let Some(day) = expression.next_day(Date::new(parts.year, parts.month, parts.day)) else {
        return Ok(next);
    };
    if day != parts.day {
        parts = parts.at_midnight();
        parts.day = day;
    }
    match within_bounds(parts, zone) {
        Bounds::Kept => {}
        Bounds::Moved(moved) => return Ok(moved),
        Bounds::Refused => return Ok(next),
    }

    let mut next = parts.at_midnight();
    next.day += 1;
    if !expression.matches_weekday(Date::new(parts.year, parts.month, parts.day)) {
        return Ok(next);
    }
    round_in_day(expression, zone, parts, next)
}

fn round_in_day(
    expression: &Expression,
    zone: &Zone,
    mut parts: Parts,
    next_day: Parts,
) -> Result<Parts, End> {
    let Some((hour, changed)) = matching(expression.hour.as_ref(), parts.hour) else {
        return Ok(next_day);
    };
    if changed {
        parts = parts.at_midnight();
        parts.hour = hour;
    }
    match within_bounds(parts, zone) {
        Bounds::Kept => {}
        Bounds::Moved(moved) => return Ok(moved),
        Bounds::Refused => return Ok(next_day),
    }

    let next = Parts {
        hour: parts.hour + 1,
        minute: 0,
        microsecond: 0,
        ..parts
    };
    let Some((minute, changed)) = matching(expression.minute.as_ref(), parts.minute) else {
        return Ok(next);
    };
    if changed {
        parts.minute = minute;
        parts.microsecond = 0;
    }
    match within_bounds(parts, zone) {
        Bounds::Kept => {}
        Bounds::Moved(moved) => return Ok(moved),
        Bounds::Refused => return Ok(next),
    }

    let next = Parts {
        minute: parts.minute + 1,
        microsecond: 0,
        ..parts
    };
    let Some((microsecond, _)) = matching(expression.microsecond.as_ref(), parts.microsecond)
    else {
        return Ok(next);
    };
    parts.microsecond = microsecond;
    match within_bounds(parts, zone) {
        Bounds::Kept => Err(End::Found),
        Bounds::Moved(moved) => Ok(moved),
        Bounds::Refused => Ok(next),
    }
}

/// Ends the steps of one part at its highest value.
pub(super) fn closed(components: &Components, highest: i64) -> Components {
    let close = |component: &Component| {
        let mut component = *component;
        if component.stop.is_none() && component.repeat > 0 {
            component.stop = Some(highest);
            super::shorten(&mut component);
        }
        component
    };
    let components = components.as_ref()?;
    Some(components.iter().map(close).collect())
}
