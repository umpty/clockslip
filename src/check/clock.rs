//! Finds the runs that a change of the clock drops or doubles.

use super::{OLD_SYSTEMD, minutes};
use crate::civil::{DAY, Date, HOUR, MINUTE};
use crate::engine::{Calendar, LeftOut, Repeated};
use crate::finding::{Code, Finding};
use crate::job::{Job, Timing};
use crate::systemd::{self, Clock};
use crate::zone::Zone;
use crate::{github, vixie};

/// How far ahead changes of the clock are looked at.
const AHEAD: i64 = 5 * 366 * DAY;
/// How far around a change runs can go missing.
const AROUND: i64 = 3 * HOUR;

/// What goes wrong with a local time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fault {
    Lost,
    Doubled,
}

/// A local time in the schedule that does not run as often as it should.
struct Surprise {
    fault: Fault,
    time: i64,
    /// Whether the same happens to a later time at this change of the clock.
    more: bool,
    /// How many times the clock shows the time.
    comes: usize,
}

/// The first dropped and the first doubled run in the years ahead.
pub(super) fn check(job: &Job, after: i64) -> Vec<Finding> {
    let mut findings: Vec<Finding> = Vec::new();
    let near = |change: &i64| (after..after + AHEAD).contains(change);
    for change in changes(job).into_iter().filter(near) {
        let surprises = surprises(job, change).into_iter();
        let found = surprises.map(|surprise| describe(job, &surprise));
        for finding in found.chain(stopped(job, change)) {
            if findings.iter().all(|known| known.code != finding.code) {
                findings.push(finding);
            }
        }
    }
    findings
}

/// Reports a timer that older versions of systemd stop in the night before the
/// clock goes forward. The hour after the last one of the day is carried over to
/// a time after the jump, and from there the search runs in a circle.
fn stopped(job: &Job, change: i64) -> Option<Finding> {
    let Timing::Systemd(expression, _) = &job.timing else {
        return None;
    };
    let (first, step) = systemd::open_step(&expression.hour)?;
    let position = job.zone.span_at(change);
    let spans = &job.zone.spans()[position - 1..];
    let (before, after) = (spans[0].local_end(), spans[1].local_start());
    let midnight = Date::of(before).midnight();
    let last = first + (23 - first) / step * step;
    let carried = midnight + (last + step - 24) * HOUR;
    // A jump within the hour does not send the search back.
    let same_hour = carried < after && (carried + after - before) / HOUR == carried / HOUR;
    if after < before || last == 23 || carried < before || same_hour {
        return None;
    }
    let runs_last = expression.next(midnight - DAY + last * HOUR, midnight);
    runs_last?;
    let zone = job.zone.name();
    let date = date(before);
    let message = format!(
        "{OLD_SYSTEMD} stop this timer in the night to {date}, when the clock in {zone} goes \
         forward, until it is started again. Write {first}..23/{step} for the hour"
    );
    Some(Finding::of(job, Code::TimerStops, message).at(change, &job.zone))
}

/// The instants at which a clock changes that matters to the job.
fn changes(job: &Job) -> Vec<i64> {
    let zones: &[&Zone] = match &job.timing {
        Timing::Systemd(_, Clock::Season { .. }) => &[],
        Timing::CronElsewhere(_, machine) => &[&job.zone, machine],
        _ => &[&job.zone],
    };
    let starts = |zone: &&Zone| {
        let spans = zone.spans().iter().skip(1);
        spans.map(|span| span.start).collect::<Vec<_>>()
    };
    let mut changes: Vec<i64> = zones.iter().flat_map(starts).collect();
    changes.sort_unstable();
    changes.dedup();
    changes
}

fn surprises(job: &Job, change: i64) -> Vec<Surprise> {
    match &job.timing {
        Timing::Cron(cron) => {
            let habit = vixie::habit(cron);
            known(job, cron, change, habit.left_out, habit.repeated)
        }
        Timing::GitHub(cron) => {
            let habit = github::habit(cron);
            // It is not known whether a run comes twice, and that is reported.
            known(job, cron, change, habit.left_out, Repeated::Again)
        }
        Timing::CronElsewhere(cron, _) | Timing::Kubernetes(cron) => observed(job, cron, change),
        Timing::Systemd(expression, _) => observed(job, expression, change),
        Timing::Unforeseen(_) => Vec::new(),
    }
}

/// What follows from the habits of a system.
fn known(
    job: &Job,
    calendar: &impl Calendar,
    change: i64,
    left_out: LeftOut,
    repeated: Repeated,
) -> Vec<Surprise> {
    let spans = job.zone.spans();
    let position = job.zone.span_at(change);
    let (before, now) = (
        spans[position - 1].local_end(),
        spans[position].local_start(),
    );
    let (from, until) = (before.min(now), before.max(now));
    let (fault, comes) = if now > before {
        let is_lost = left_out == LeftOut::Lost && !calendar.every_hour();
        (is_lost.then_some(Fault::Lost), 0)
    } else if calendar.every_hour() {
        ((repeated != Repeated::Again).then_some(Fault::Lost), 2)
    } else {
        ((repeated == Repeated::Again).then_some(Fault::Doubled), 2)
    };
    let surprise = fault.and_then(|fault| {
        let time = calendar.next(from, until)?;
        Some(Surprise {
            fault,
            time,
            more: calendar.next(next_minute(time), until).is_some(),
            comes,
        })
    });
    surprise.into_iter().collect()
}

/// What the runs themselves show, for systems that search in a way of their
/// own.
fn observed(job: &Job, calendar: &impl Calendar, change: i64) -> Vec<Surprise> {
    let runs = minutes(change - AROUND, change + AROUND, |after| job.runs(after));
    let from = job.zone.local(change - AROUND) + 1;
    let until = job.zone.local(change + AROUND - 1);
    let mut surprises: Vec<Surprise> = Vec::new();
    let mut next = calendar.next(from.min(until), from.max(until));
    while let Some(time) = next {
        let shown = job.zone.instants(time.div_euclid(MINUTE) * MINUTE);
        let started = shown
            .iter()
            .filter(|at| runs.binary_search(at).is_ok())
            .count();
        let wanted = if calendar.every_hour() {
            shown.len()
        } else {
            1
        };
        let fault = if started < wanted {
            Some(Fault::Lost)
        } else {
            (started > wanted).then_some(Fault::Doubled)
        };
        let known = surprises
            .iter_mut()
            .find(|known| Some(known.fault) == fault);
        match (fault, known) {
            (Some(_), Some(known)) => known.more |= known.comes == shown.len(),
            (Some(fault), None) => surprises.push(Surprise {
                fault,
                time,
                more: false,
                comes: shown.len(),
            }),
            (None, _) => {}
        }
        next = calendar.next(next_minute(time), from.max(until));
    }
    surprises
}

fn next_minute(time: i64) -> i64 {
    (time.div_euclid(MINUTE) + 1) * MINUTE
}

fn describe(job: &Job, surprise: &Surprise) -> Finding {
    let zone = job.zone.name();
    let system = job.system.name();
    let time = shown(surprise);
    let (code, message) = match (surprise.fault, surprise.comes, &job.timing) {
        (Fault::Doubled, _, Timing::GitHub(_)) => (
            Code::DstRepeated,
            format!(
                "{time} comes twice in {zone}. GitHub does not document whether it then runs \
                 once or twice"
            ),
        ),
        (Fault::Doubled, ..) => (
            Code::DstRepeated,
            format!("{time} comes twice in {zone}, and {system} runs it both times"),
        ),
        (Fault::Lost, 0, _) => (
            Code::DstSkipped,
            format!("{time} does not exist in {zone}, and {system} skips the run"),
        ),
        (Fault::Lost, _, Timing::CronElsewhere(_, machine)) => (
            Code::DstSkipped,
            format!(
                "cronie skips the run of {time}, because the clock of the machine in {} repeats \
                 an hour then",
                machine.name()
            ),
        ),
        (Fault::Lost, 1, _) => (
            Code::DstSkipped,
            format!(
                "{system} passes over {time}, although it exists, because of how the clock in \
                 {zone} jumps then"
            ),
        ),
        (Fault::Lost, ..) => (
            Code::DstSkipped,
            format!(
                "{time} comes twice in {zone}, and {system} runs nothing the second time, so \
                 the pause is longer there"
            ),
        ),
    };
    let at = job.zone.instant(surprise.time);
    Finding::of(job, code, message).at(at, &job.zone)
}

/// The time and the date of a surprise.
fn shown(surprise: &Surprise) -> String {
    let minutes = surprise.time.rem_euclid(DAY) / MINUTE;
    format!(
        "{:02}:{:02}{} on {}",
        minutes / 60,
        minutes % 60,
        if surprise.more { " and later" } else { "" },
        date(surprise.time)
    )
}

fn date(local: i64) -> String {
    let date = Date::of(local);
    format!("{}-{:02}-{:02}", date.year, date.month, date.day)
}
