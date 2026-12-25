//! Finds what is surprising about the schedules.

use std::collections::BTreeMap;
use std::rc::Rc;

use crate::civil::{DAY, Date, HOUR, MINUTE};
use crate::cron::{Cron, Unit};
use crate::engine::{Calendar, Habit, LeftOut, Repeated, Run, Runs};
use crate::finding::{Code, Finding};
use crate::job::{Job, System, Timing};
use crate::systemd::{self, Clock};
use crate::vixie;
use crate::zone::{Span, Zone};

/// How far ahead changes of the clock are looked at.
const CLOCK_CHANGES: i64 = 5 * 366 * DAY;
/// How far ahead jobs at the same minute are looked for.
const TOGETHER: i64 = 8 * DAY;
/// The shortest interval of GitHub, in minutes.
const GITHUB_INTERVAL: u32 = 5;
/// Nothing is made up for and nothing is held back.
const PLAIN: Habit = Habit {
    left_out: LeftOut::Lost,
    repeated: Repeated::Again,
    limit: i64::MAX,
};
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
    findings.extend(check_clock(job, after));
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
    Finding::of(job, Code::ZoneUnknown, message)
}

/// Reports what Debian's cron reads over.
fn check_words(job: &Job, cron: &Cron) -> Option<Finding> {
    let mut units = Unit::ALL.into_iter();
    let (unit, ignored) =
        units.find_map(|unit| Some((unit, cron.field(unit).ignored.as_ref()?)))?;
    let message = format!(
        "{} reads over {ignored:?} in the {}",
        job.system.name(),
        unit.name()
    );
    Some(Finding::of(job, Code::Ignored, message))
}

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
    let hours = cron.hour.bits;
    let next_hours = hours >> 1 | (hours & 1) << 23;
    let units = Unit::ALL.into_iter().filter(|unit| match unit {
        Unit::Minute => hours & next_hours != 0,
        _ => true,
    });
    for unit in units {
        let [range] = cron.field(unit).ranges[..] else {
            continue;
        };
        // The day of the week counts Sunday twice in cron.
        let high = range.high.min(unit.highest());
        let is_whole = high == unit.highest() && range.low < range.step.max(2);
        if is_whole && let Some(message) = uneven(unit, range.low, range.step) {
            return Some(Finding::of(job, Code::UnevenStep, message));
        }
    }
    None
}

/// Says which run systemd loses after a step that goes on into the next day or
/// month. That was repaired in version 263.
fn lost_by_old_systemd(unit: Unit, low: u32, step: u32) -> Option<String> {
    let highest = unit.highest();
    let end = low + (highest - low) / step.max(1) * step;
    let goes_on_past_first = end > low && end < highest && end + step > highest + 1 + low;
    let skipped = match unit {
        Unit::Minute => format!("00:{low:02} every day"),
        Unit::Hour => "the first run of every month".to_owned(),
        _ => return None,
    };
    goes_on_past_first.then(|| format!(". Before version 263 systemd also skips {skipped}"))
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
    let minutes: Vec<u32> = cron.minute.values().collect();
    let shortest = minutes.windows(2).map(|pair| pair[1] - pair[0]).min();
    if shortest.is_some_and(|gap| gap < GITHUB_INTERVAL) {
        let message = format!(
            "GitHub starts a workflow at most every {GITHUB_INTERVAL} minutes, so it runs less \
             often"
        );
        return Some(Finding::of(job, Code::GithubInterval, message));
    }
    (minutes == [0]).then(|| {
        let message = "GitHub is busiest at the start of an hour, and delays or drops runs then. \
                       Take another minute";
        Finding::of(job, Code::GithubDelay, message.to_owned())
    })
}

fn check_expression(job: &Job, expression: &systemd::Expression, clock: &Clock) -> Vec<Finding> {
    let mut findings = Vec::new();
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
    let steps = systemd::units(expression)
        .into_iter()
        .find_map(|(unit, components)| {
            let [component] = components.as_deref()? else {
                return None;
            };
            let low = u32::try_from(component.start).ok()?;
            let step = u32::try_from(component.repeat).ok()?;
            let is_whole =
                component.stop.is_none() && !(expression.from_end && unit == Unit::DayOfMonth);
            let message = uneven(unit, low, step).filter(|_| is_whole && low < step.max(2))?;
            let lost = lost_by_old_systemd(unit, low, step).unwrap_or_default();
            Some(message + &lost)
        });
    findings.extend(steps.map(|message| Finding::of(job, Code::UnevenStep, message)));
    findings
}

/// Reports runs that a change of the clock drops or doubles.
fn check_clock(job: &Job, after: i64) -> Vec<Finding> {
    let mut findings: Vec<Finding> = Vec::new();
    if let Timing::Systemd(_, Clock::Season { .. }) = job.timing {
        return findings;
    }
    let spans = job.zone.spans();
    let first = job.zone.span_at(after) + 1;
    let ahead = spans[first - 1..].windows(2);
    for pair in ahead.take_while(|pair| pair[1].start < after + CLOCK_CHANGES) {
        if let Some(finding) = check_change(job, &pair[0], &pair[1])
            && findings.iter().all(|known| known.code != finding.code)
        {
            findings.push(finding);
        }
        if findings.len() == 2 {
            break;
        }
    }
    if findings.is_empty() {
        findings.extend(check_pause(job, after));
    }
    findings
}

/// The local times of a job, without what the system makes of them.
fn calendar(job: &Job) -> Option<(Box<dyn Calendar>, Habit)> {
    Some(match &job.timing {
        Timing::Cron(cron) => (Box::new(cron.clone()), vixie::habit(cron)),
        Timing::CronElsewhere(cron, _) | Timing::Kubernetes(cron) => {
            (Box::new(cron.clone()), PLAIN)
        }
        Timing::GitHub(cron) => {
            let habit = Habit {
                left_out: LeftOut::LateOnce,
                ..PLAIN
            };
            (Box::new(cron.clone()), habit)
        }
        Timing::Systemd(expression, _) => {
            let habit = Habit {
                repeated: Repeated::OnceFromStart,
                ..PLAIN
            };
            (Box::new(expression.clone()), habit)
        }
        Timing::Unforeseen(_) => return None,
    })
}

fn check_change(job: &Job, before: &Span, span: &Span) -> Option<Finding> {
    let (calendar, habit) = calendar(job)?;
    let (old, new) = (before.local_end(), span.local_start());
    let zone = job.zone.name();
    let system = job.system.name();
    let (code, message) = if new > old {
        if habit.left_out != LeftOut::Lost || calendar.every_hour() {
            return passed_over(job, span);
        }
        let Some(times) = times(&*calendar, old, new) else {
            return passed_over(job, span);
        };
        let message = format!("{times} does not exist in {zone}, and {system} skips the run");
        (Code::DstSkipped, message)
    } else {
        let times = times(&*calendar, new, old)?;
        if job.system == System::GitHub && !calendar.every_hour() {
            let message = format!(
                "{times} comes twice in {zone}. GitHub does not document whether it then runs \
                 once or twice"
            );
            (Code::DstRepeated, message)
        } else if calendar.every_hour() {
            if habit.repeated == Repeated::Again {
                return None;
            }
            let message = format!(
                "{times} comes twice in {zone}, and {system} runs nothing the second time, so the \
                 pause is longer there"
            );
            (Code::DstSkipped, message)
        } else {
            if habit.repeated != Repeated::Again {
                return None;
            }
            let message = format!("{times} comes twice in {zone}, and {system} runs it both times");
            (Code::DstRepeated, message)
        }
    };
    Some(Finding::of(job, code, message).at(span.start, &job.zone))
}

/// The first of the matching times between two local times, with its date.
fn times(calendar: &dyn Calendar, from: i64, until: i64) -> Option<String> {
    let first = calendar.next(from, until)?;
    let more = calendar
        .next((first / MINUTE + 1) * MINUTE, until)
        .is_some();
    let later = if more { " and later" } else { "" };
    let (date, time) = date_and_time(first);
    Some(format!("{time}{later} on {date}"))
}

/// A local date and the time to the minute.
fn date_and_time(local: i64) -> (String, String) {
    let date = Date::of(local);
    let minutes = local.rem_euclid(DAY) / MINUTE;
    (
        format!("{}-{:02}-{:02}", date.year, date.month, date.day),
        format!("{:02}:{:02}", minutes / 60, minutes % 60),
    )
}

/// Reports a run that does exist and that is still passed over. Kubernetes and
/// systemd search in steps of whole hours, which misses times after a clock
/// jumped by two hours or by a part of one.
fn passed_over(job: &Job, span: &Span) -> Option<Finding> {
    if !matches!(job.timing, Timing::Kubernetes(_) | Timing::Systemd(..)) {
        return None;
    }
    let (calendar, _) = calendar(job)?;
    let from = span.start - 3 * HOUR;
    let until = span.start + 3 * HOUR;
    let calendar: Rc<dyn Calendar> = Rc::from(calendar);
    let expected = minutes(from, until, |after| {
        Runs::new(Rc::clone(&calendar), Rc::clone(&job.zone), PLAIN, after)
    });
    let actual = minutes(from, until, |after| job.runs(after));
    let missing = expected
        .into_iter()
        .find(|at| actual.binary_search(at).is_err())?;
    let (date, time) = date_and_time(job.zone.local(missing));
    let message = format!(
        "{} passes over {time} on {date}, although it exists, because of how the clock in {} \
         jumps then",
        job.system.name(),
        job.zone.name()
    );
    Some(Finding::of(job, Code::DstSkipped, message).at(missing, &job.zone))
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

/// Reports a run of a job with `CRON_TZ` that cronie holds back while the
/// clock of the machine repeats an hour.
fn check_pause(job: &Job, after: i64) -> Option<Finding> {
    let Timing::CronElsewhere(cron, machine) = &job.timing else {
        return None;
    };
    if cron.wild {
        return None;
    }
    let near = |(start, _): &(i64, i64)| (after..after + CLOCK_CHANGES).contains(start);
    let mut pauses = vixie::repeated_hours(machine).into_iter().filter(near);
    let (start, times) = pauses.find_map(|(start, end)| {
        let offset = job.zone.offset_at(start);
        Some((start, times(cron, start + offset, end + offset)?))
    })?;
    let message = format!(
        "cronie skips the run of {times}, because the clock of the machine in {} repeats an hour \
         then",
        machine.name()
    );
    Some(Finding::of(job, Code::DstSkipped, message).at(start, &job.zone))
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
