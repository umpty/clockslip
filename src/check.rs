//! Finds what is surprising about the schedules.

mod clock;

use std::collections::BTreeMap;
use std::rc::Rc;

use crate::civil::{DAY, Date, MINUTE};
use crate::cron::{Cron, Unit};
use crate::engine::Run;
use crate::finding::{Code, Finding};
use crate::job::{Job, System, Timing};
use crate::systemd::{self, Clock};
use crate::zone::Zone;

/// How far ahead jobs at the same minute are looked for.
const TOGETHER: i64 = 8 * DAY;
/// The shortest interval of GitHub, in minutes.
const GITHUB_INTERVAL: u32 = 5;
/// How many jobs a message names.
const NAMED: usize = 5;

/// Checks every job by itself, and then all of them together.
pub fn check(jobs: &[Job], after: i64, same_minute: usize) -> Vec<Finding> {
    let mut findings = Vec::new();
    for job in jobs {
        let mut own = check_job(job, after);
        own.retain(|finding| !job.allowed.contains(&finding.code));
        findings.append(&mut own);
    }
    findings.extend(check_together(jobs, after, same_minute));
    findings
}

fn check_job(job: &Job, after: i64) -> Vec<Finding> {
    if matches!(job.timing, Timing::Unforeseen(_)) {
        return Vec::new();
    }
    if job.runs(after).next().is_none() {
        return vec![never(job, after)];
    }
    let mut findings = Vec::new();
    if let Some(cron) = job.timing.cron() {
        findings.extend(check_words(job, cron));
        findings.extend(check_last_sunday(job, cron));
        findings.extend(check_days(job, cron));
        findings.extend(short_month(job, cron.month.bits, cron.day_limit()));
        findings.extend(check_steps(job, cron));
        if job.system == System::GitHub {
            findings.extend(check_github(job, cron));
        }
    }
    if let Timing::Systemd(expression, clock) = &job.timing {
        findings.extend(check_expression(job, expression, clock));
    }
    findings.extend(clock::check(job, after));
    findings
}

fn never(job: &Job, after: i64) -> Finding {
    if let Timing::Systemd(expression, Clock::Season { zone, summer }) = &job.timing {
        let always = Clock::Zone(Rc::clone(zone));
        if systemd::runs(expression.clone(), &always, after)
            .next()
            .is_some()
        {
            return season(job, zone, *summer);
        }
    }
    let empty = job.timing.cron().and_then(|cron| {
        let mut units = Unit::ALL.into_iter();
        units.find(|unit| cron.field(*unit).bits & unit.all() == 0)
    });
    let message = match empty {
        Some(unit) => format!("it never runs: the {} matches nothing", unit.name()),
        None => "it never runs: no such date comes".to_owned(),
    };
    Finding::of(job, Code::Never, message)
}

/// systemd searches with winter or summer time held fast, and finds nothing
/// once the clock has changed.
fn season(job: &Job, zone: &Zone, summer: bool) -> Finding {
    let name = zone.abbreviation(summer).unwrap_or_default();
    let message = format!(
        "systemd stops this timer when the clock changes, because {name} is only the time of a \
         part of the year. Write {} instead",
        zone.name()
    );
    Finding::of(job, Code::TimerStops, message)
}

/// Reports what Debian's cron reads over.
fn check_words(job: &Job, cron: &Cron) -> Option<Finding> {
    let mut units = Unit::ALL.into_iter();
    let (unit, ignored) =
        units.find_map(|unit| Some((unit, cron.field(unit).ignored.as_ref()?)))?;
    let message = format!(
        "{} ignores {ignored:?} in the {}",
        job.system.name(),
        unit.name()
    );
    Some(Finding::of(job, Code::Ignored, message))
}

/// Reports a range such as `fri-sun`, which only newer versions of cronie read.
fn check_last_sunday(job: &Job, cron: &Cron) -> Option<Finding> {
    if !cron.weekday.wraps {
        return None;
    }
    let message = "Versions of cronie from before 1.8 refuse a range that ends on day 0, or never \
                   run it, unless the distribution has fixed that. End it on day 7";
    Some(Finding::of(job, Code::OldVersion, message.to_owned()))
}

/// Reports a zone that is only there for the sake of older configurations. Debian
/// 13 and Ubuntu 24.04 have them in a package of its own.
fn check_zone(job: &Job, zone: &Zone) -> Option<Finding> {
    let name = zone.name();
    let (_, replacement) = OLD_ZONES
        .lines()
        .filter_map(|line| line.split_once(' '))
        .find(|(old, _)| *old == name && job.expression.ends_with(name))?;
    let message = format!(
        "{name} is an old name of {replacement}. Debian 13 does not know it without the package \
         tzdata-legacy, and then ignores the schedule"
    );
    Some(Finding::of(job, Code::ZoneOld, message))
}

/// The names that Debian 13 has in `tzdata-legacy`, and the current ones.
const OLD_ZONES: &str = include_str!("old-zones.txt");

fn check_days(job: &Job, cron: &Cron) -> Option<Finding> {
    let limits = |unit: Unit| cron.field(unit).bits & unit.all() != unit.all();
    let (day, weekday) = (limits(Unit::DayOfMonth), limits(Unit::DayOfWeek));
    let system = job.system.name();
    if cron.needs_both_days() {
        let open = if cron.day.open {
            Unit::DayOfMonth
        } else {
            Unit::DayOfWeek
        };
        let message = format!(
            "{system} runs it only on days that match both day fields, because the {} starts \
             with *",
            open.name()
        );
        return (day && weekday).then(|| Finding::of(job, Code::DayAnd, message));
    }
    let message = if day && weekday {
        format!("{system} runs it on every day that matches one of the two day fields, not both")
    } else {
        format!("{system} runs it every day, because one of the two day fields matches each day")
    };
    (day || weekday).then(|| Finding::of(job, Code::DayOr, message))
}

/// Reports days that some of the months do not have.
fn short_month(job: &Job, months: u64, days: u64) -> Option<Finding> {
    let first = days.trailing_zeros();
    if !(29..=31).contains(&first) {
        return None;
    }
    let without: Vec<&str> = (1..=12)
        .filter(|month| months & 1 << month != 0)
        .filter(|month| Date::new(2028, *month, 1).days_in_month() < i64::from(first))
        .map(|month| MONTHS[usize::try_from(month - 1).unwrap_or_default()])
        .collect();
    let message = if !without.is_empty() {
        format!("there is no day {first} in {}", listed(&without))
    } else if first == 29 && months & 1 << 2 != 0 {
        "February has a day 29 in leap years only".to_owned()
    } else {
        return None;
    };
    Some(Finding::of(job, Code::ShortMonth, message))
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

fn listed(words: &[&str]) -> String {
    match words {
        [] => String::new(),
        [only] => (*only).to_owned(),
        [most @ .., last] => format!("{} and {last}", most.join(", ")),
    }
}

/// Reports steps over a whole field that end with a shorter one.
fn check_steps(job: &Job, cron: &Cron) -> Option<Finding> {
    let units = Unit::ALL.into_iter();
    let units = units.filter(|unit| *unit != Unit::Minute || goes_on_in_next_hour(cron));
    for unit in units {
        let [range] = cron.field(unit).ranges[..] else {
            continue;
        };
        // The day of the week counts Sunday twice in cron.
        let high = range.high.min(unit.highest());
        let is_whole = high == unit.highest() && range.low < range.step;
        if is_whole && let Some(message) = uneven(unit, range.low, range.step) {
            return Some(Finding::of(job, Code::UnevenStep, message));
        }
    }
    None
}

/// Whether any two hours follow each other, so that the last minute of the one
/// comes before the first of the other.
fn goes_on_in_next_hour(cron: &Cron) -> bool {
    let hours = cron.hour.bits;
    let next_hours = hours >> 1 | (hours & 1) << 23;
    hours & next_hours != 0
}

/// What runs into a fault that systemd had until December 2026. A step that is
/// repeated beyond the end of a day or month is carried over wrongly.
const OLD_SYSTEMD: &str = "Versions of systemd from before December 2026";

/// Reports the run that they lose.
fn lost_by_old_systemd(job: &Job, unit: Unit, low: u32, step: u32) -> Option<Finding> {
    let highest = unit.highest();
    let end = low + (highest - low) / step.max(1) * step;
    let goes_on_past_first = end > low && end < highest && end + step > highest + 1 + low;
    let skipped = match unit {
        Unit::Minute => format!("00:{low:02} every day"),
        Unit::Hour => "the first run of every month".to_owned(),
        _ => return None,
    };
    goes_on_past_first.then(|| {
        let message = format!(
            "{OLD_SYSTEMD} skip {skipped}, unless the {} is written as {low}..{highest}/{step}",
            unit.name()
        );
        Finding::of(job, Code::OldVersion, message)
    })
}

/// Says what is uneven about a step that is repeated up to the end of a unit.
fn uneven(unit: Unit, low: u32, step: u32) -> Option<String> {
    let size = unit.highest() - unit.lowest() + 1;
    if step < 2 || (size.is_multiple_of(step) && unit != Unit::DayOfMonth) {
        return None;
    }
    let name = unit.name();
    let last = low + (unit.highest() - low) / step * step;
    Some(if last == low {
        format!("a step of {step} is never taken: the {name} is always {low}")
    } else if unit == Unit::DayOfMonth {
        format!("the step of {step} days starts anew each month: day {low} comes after day {last}")
    } else {
        let gap = low + size - last;
        format!(
            "the step of {step} does not divide {size}: from {name} {last} to {low} it is {gap}"
        )
    })
}

fn check_github(job: &Job, cron: &Cron) -> Option<Finding> {
    let mut minutes: Vec<u32> = cron.minute.values().collect();
    if goes_on_in_next_hour(cron) {
        minutes.push(minutes[0] + 60);
    }
    let shortest = minutes.windows(2).map(|pair| pair[1] - pair[0]).min();
    if shortest.is_some_and(|gap| gap < GITHUB_INTERVAL) {
        let message = format!(
            "GitHub starts a workflow at most every {GITHUB_INTERVAL} minutes, so it runs less \
             often"
        );
        return Some(Finding::of(job, Code::GithubInterval, message));
    }
    (cron.minute.bits == 1).then(|| {
        let message = "GitHub is busiest at the start of an hour, and delays or drops runs then. \
                       Take another minute";
        Finding::of(job, Code::GithubDelay, message.to_owned())
    })
}

fn check_expression(job: &Job, expression: &systemd::Expression, clock: &Clock) -> Vec<Finding> {
    let mut findings = Vec::new();
    if let Clock::Zone(zone) = clock {
        findings.extend(check_zone(job, zone));
    }
    if let Clock::Season { zone, summer } = clock
        && zone.spans().iter().any(|span| span.summer != *summer)
    {
        findings.push(season(job, zone, *summer));
    }
    if !expression.from_end {
        let months = expression
            .month
            .as_ref()
            .map_or(Unit::Month.all(), |months| systemd::bits(months));
        let days = expression
            .day
            .as_ref()
            .map_or(Unit::DayOfMonth.all(), |days| systemd::bits(days));
        findings.extend(short_month(job, months, days));
    }
    for (unit, components) in systemd::units(expression) {
        let step = systemd::open_step(components)
            .and_then(|(low, step)| Some((u32::try_from(low).ok()?, u32::try_from(step).ok()?)));
        let Some((low, step)) = step.filter(|(low, step)| low < step) else {
            continue;
        };
        if expression.from_end && unit == Unit::DayOfMonth {
            continue;
        }
        let Some(message) = uneven(unit, low, step) else {
            continue;
        };
        findings.push(Finding::of(job, Code::UnevenStep, message));
        findings.extend(lost_by_old_systemd(job, unit, low, step));
        break;
    }
    findings
}

/// The minutes from `from` to `until` in which there is a run, in order. A job
/// can start many times in a minute, and the rest of them is passed over.
fn minutes<R: Iterator<Item = Run>>(
    from: i64,
    until: i64,
    runs_after: impl Fn(i64) -> R,
) -> Vec<i64> {
    let mut found: Vec<i64> = Vec::new();
    let mut runs = runs_after(from);
    while let Some(run) = runs.next().filter(|run| run.at < until) {
        let minute = run.at.div_euclid(MINUTE) * MINUTE;
        if found.last() == Some(&minute) {
            runs = runs_after(minute + MINUTE - 1);
        } else {
            found.push(minute);
        }
    }
    found
}

/// Reports for each system the minute at which the most jobs start.
fn check_together(jobs: &[Job], after: i64, same_minute: usize) -> Vec<Finding> {
    let mut systems: BTreeMap<System, Vec<&Job>> = BTreeMap::new();
    for job in jobs {
        if job.delay == 0 && job.idle.is_none() && !job.allowed.contains(&Code::SameMinute) {
            systems.entry(job.system).or_default().push(job);
        }
    }
    let groups = systems
        .into_values()
        .filter(|jobs| jobs.len() >= same_minute);
    groups
        .filter_map(|jobs| together(&jobs, after, same_minute))
        .collect()
}

fn together(jobs: &[&Job], after: i64, same_minute: usize) -> Option<Finding> {
    // Equal schedules are common, and each is worked out once.
    let mut schedules: BTreeMap<(&str, &str, bool), Vec<&Job>> = BTreeMap::new();
    for job in jobs {
        let elsewhere = matches!(job.timing, Timing::CronElsewhere(..));
        let schedule = (job.expression.as_str(), job.zone.name(), elsewhere);
        schedules.entry(schedule).or_default().push(job);
    }
    let first_minute = after.div_euclid(MINUTE);
    let position = |minute: i64| usize::try_from(minute / MINUTE - first_minute).ok();
    let mut counts = vec![0; position(after + TOGETHER)? + 1];
    for same in schedules.values() {
        let minutes = minutes(after, after + TOGETHER, |after| same[0].runs(after));
        for position in minutes.into_iter().filter_map(position) {
            counts[position] += same.len();
        }
    }
    let most = counts.iter().copied().max()?;
    if most < same_minute {
        return None;
    }
    let busiest = counts.iter().position(|count| *count == most)?;
    let at = (first_minute + i64::try_from(busiest).ok()?) * MINUTE;
    let runs_then = |same: &&Vec<&Job>| {
        let next = same[0].runs(after.max(at - 1)).next();
        next.is_some_and(|run| run.at < at + MINUTE)
    };
    let there = schedules.values().filter(runs_then).flatten();
    let mut there: Vec<&Job> = there.copied().collect();
    there.sort_by_key(|job| &job.place);
    let (first, rest) = there.split_first()?;
    let place = |job: &&Job| match &job.place.file {
        Some(file) => format!("{file}:{}", job.place.line),
        None => job.expression.clone(),
    };
    let mut others: Vec<String> = rest.iter().take(NAMED).map(place).collect();
    if rest.len() > NAMED {
        others.push(format!("{} more", rest.len() - NAMED));
    }
    let others: Vec<&str> = others.iter().map(String::as_str).collect();
    let others = listed(&others);
    let message = format!("{most} jobs start at the same minute: this one, {others}");
    Some(Finding::of(first, Code::SameMinute, message).at(at, &first.zone))
}
