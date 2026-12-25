//! Turns matching local times into the instants at which a program runs a job.
//!
//! Clocks jump. A local time in the hour that is left out in spring never
//! comes, and one in the hour that is repeated in autumn comes twice. Every
//! program deals with that in its own way, which [`Habit`] describes.

use std::collections::VecDeque;
use std::rc::Rc;

use crate::civil::{DAY, HOUR, MINUTE};
use crate::zone::{Span, Zone};

/// A set of local times.
pub trait Calendar {
    /// The first matching local time from `from` on and before `until`.
    fn next(&self, from: i64, until: i64) -> Option<i64>;

    /// Whether it runs in each hour of the day. Leaving out a local hour then
    /// loses nothing, and repeating it has to repeat the runs.
    fn every_hour(&self) -> bool;
}

impl Calendar for Rc<dyn Calendar> {
    fn next(&self, from: i64, until: i64) -> Option<i64> {
        (**self).next(from, until)
    }

    fn every_hour(&self) -> bool {
        (**self).every_hour()
    }
}

/// What happens to runs in the hour that is left out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeftOut {
    Lost,
    /// Lost, and the search goes on where systemd lands, see `landing`.
    LostToLanding,
    /// All of them run as soon as the clock has jumped.
    Late,
    /// One run stands in for all of them.
    LateOnce,
}

/// What happens to runs in the hour that comes twice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Repeated {
    Again,
    /// Only the first time.
    Once,
    /// Only the first time, unless the search starts after it.
    OnceFromStart,
}

/// How a program deals with a clock that jumps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Habit {
    pub left_out: LeftOut,
    pub repeated: Repeated,
    /// A jump of more than this is taken for a correction of the clock. Then
    /// nothing is made up for and nothing is held back.
    pub limit: i64,
}

/// How a run relates to the time in the schedule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    OnTime,
    /// The time does not exist on this day, and the run comes after the jump.
    Late,
    /// The second time that this local time comes.
    Again,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Run {
    /// When it starts, in microseconds since 1970 in UTC.
    pub at: i64,
    /// The local time in the schedule that it belongs to.
    pub planned: i64,
    pub kind: Kind,
}

/// The runs of a job, in the order of time.
pub struct Runs<C> {
    calendar: C,
    zone: Rc<Zone>,
    habit: Habit,
    span: usize,
    /// The local time up to which everything was given out.
    cursor: i64,
    late: VecDeque<Run>,
    /// Instants between which nothing runs, in the order of time.
    pauses: Vec<(i64, i64)>,
}

impl<C: Calendar> Runs<C> {
    /// The runs later than `after`.
    pub fn new(calendar: C, zone: Rc<Zone>, habit: Habit, after: i64) -> Self {
        let span = zone.span_at(after);
        let mut cursor = after + 1 + zone.spans()[span].offset;
        if habit.repeated == Repeated::Once
            && let Some(repeated) = repeated_until(zone.spans(), span, habit.limit)
        {
            cursor = cursor.max(repeated);
        }
        Self {
            calendar,
            zone,
            habit,
            span,
            cursor,
            late: VecDeque::new(),
            pauses: Vec::new(),
        }
    }

    #[must_use]
    pub fn with_pauses(mut self, pauses: Vec<(i64, i64)>) -> Self {
        self.pauses = pauses;
        self
    }

    /// Goes on after the next change of the clock.
    fn enter_next_span(&mut self) -> Option<()> {
        let before = self.zone.spans()[self.span].local_end();
        self.span += 1;
        let span = self.zone.spans().get(self.span)?;
        let after = span.local_start();
        let start = span.start;
        self.cursor = after;
        if self.habit.left_out == LeftOut::LostToLanding && after > before {
            self.cursor = landing(&self.calendar, before, after);
        }
        if after > before && after - before < self.habit.limit {
            self.collect_late(before, after, start);
        } else if self.habit.repeated != Repeated::Again {
            self.cursor =
                repeated_until(self.zone.spans(), self.span, self.habit.limit).unwrap_or(after);
        }
        Some(())
    }

    fn collect_late(&mut self, from: i64, until: i64, at: i64) {
        let on_time = self.calendar.next(until, until + 1).is_some();
        let most = match self.habit.left_out {
            LeftOut::Lost | LeftOut::LostToLanding => 0,
            LeftOut::Late => usize::MAX,
            LeftOut::LateOnce => usize::from(!on_time),
        };
        let mut next = self.calendar.next(from, until);
        while let Some(planned) = next.filter(|_| self.late.len() < most) {
            self.late.push_back(Run {
                at,
                planned,
                kind: Kind::Late,
            });
            next = self.calendar.next(planned + 1, until);
        }
    }

    fn find(&mut self) -> Option<Run> {
        loop {
            if let Some(run) = self.late.pop_front() {
                return Some(run);
            }
            let spans = self.zone.spans();
            let span = &spans[self.span];
            if let Some(planned) = self.calendar.next(self.cursor, span.local_end()) {
                self.cursor = planned + 1;
                let repeated = repeated_until(spans, self.span, i64::MAX);
                return Some(Run {
                    at: planned - span.offset,
                    planned,
                    kind: if repeated.is_some_and(|until| planned < until) {
                        Kind::Again
                    } else {
                        Kind::OnTime
                    },
                });
            }
            self.enter_next_span()?;
        }
    }
}

/// Where systemd goes on after the local times from `before` to `after`, which
/// do not exist.
///
/// It tries the next hour that matches, or the next minute in the same hour. A
/// time that does not exist becomes a later one, and when that is in another
/// hour the search starts at the beginning of it. After most changes that is
/// exactly `after`. Where a clock jumps by two hours, or into the middle of an
/// hour, it is later.
fn landing(calendar: &impl Calendar, before: i64, after: i64) -> i64 {
    let hour = |local: i64| local.div_euclid(HOUR) * HOUR;
    if calendar.next(before - MINUTE, before).is_some() {
        return after;
    }
    let Some(next) = calendar.next(before, before + DAY) else {
        return after;
    };
    let mut at = if hour(next) >= before {
        hour(next)
    } else {
        next
    };
    while (before..after).contains(&at) {
        let moved = at + after - before;
        at = if hour(moved) == hour(at) {
            moved
        } else {
            hour(moved)
        };
    }
    at.max(after)
}

/// The local time up to which a span repeats the one before it, when its clock
/// went back by no more than `limit`.
fn repeated_until(spans: &[Span], position: usize, limit: i64) -> Option<i64> {
    let before = spans.get(position.checked_sub(1)?)?.local_end();
    let back = before - spans[position].local_start();
    (back > 0 && back <= limit).then_some(before)
}

impl<C: Calendar> Iterator for Runs<C> {
    type Item = Run;

    fn next(&mut self) -> Option<Run> {
        loop {
            let run = self.find()?;
            let next = self.pauses.partition_point(|&(_, end)| end <= run.at);
            if self
                .pauses
                .get(next)
                .is_none_or(|&(start, _)| run.at < start)
            {
                return Some(run);
            }
        }
    }
}
