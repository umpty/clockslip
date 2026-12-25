//! Compares the runs with those of the real programs, which `compare/run`
//! wrote down. The variable `ANSWERS` names a directory with other answers.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;

use clockslip::check::check;
use clockslip::civil::{DAY, HOUR, SECOND};
use clockslip::engine::Calendar;
use clockslip::finding::Code;
use clockslip::job::{self, Job, Place, System, Timing};
use clockslip::zone::{Span, Zones};

const SHOWN: usize = 12;

/// One line of the answers.
struct Case<'a> {
    job: Option<Job>,
    from: i64,
    until: i64,
    most: usize,
    answer: &'a str,
}

/// Reads a line. A schedule that is refused has no job.
fn case<'a>(system: System, line: &'a str, zones: &Zones) -> Case<'a> {
    let fields: Vec<&str> = line.split('\t').collect();
    let [zone, own, from, until, most, text, answer] = fields[..] else {
        panic!("{line}: seven fields are expected");
    };
    let number = |text: &str| text.parse::<i64>().expect("a number");
    let machine = zones.find(zone).expect("the zone exists");
    let named = (own != "-").then(|| zones.find(own).expect("the zone exists"));
    let (text, zone) = match &named {
        Some(_) if system == System::Systemd => (format!("{text} {own}"), &machine),
        Some(named) => (text.to_owned(), named),
        None => (text.to_owned(), &machine),
    };
    let job = job::read(system, &text, zone, zones).ok();
    let job = job.map(|(timing, zone)| Job {
        place: Place {
            file: None,
            line: 0,
        },
        name: None,
        system,
        expression: text,
        zone,
        timing: match timing {
            Timing::Cron(cron) if named.is_some() => Timing::CronElsewhere(cron, machine),
            timing => timing,
        },
        delay: 0,
        idle: None,
        allowed: Vec::new(),
    });
    Case {
        job,
        from: number(from) * SECOND,
        until: number(until) * SECOND,
        most: usize::try_from(number(most)).expect("not negative"),
        answer,
    }
}

/// What the program says to a line.
fn own_answer(case: &Case) -> String {
    let Some(job) = &case.job else {
        return "invalid".to_owned();
    };
    let runs = job.runs(case.from).map(|run| run.at);
    let runs: Vec<String> = runs
        .take_while(|at| *at <= case.until)
        .take(case.most)
        .map(|at| at.div_euclid(SECOND).to_string())
        .collect();
    runs.join(" ")
}

pub(crate) fn answers(file: &str) -> String {
    let directory = std::env::var_os("ANSWERS").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/answers"),
        PathBuf::from,
    );
    let path = directory.join(file);
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn compare(system: System, file: &str) {
    let answers = answers(file);
    let zones = Zones::bundled();
    let mut wrong = Vec::new();
    for line in answers.lines() {
        let case = case(system, line, &zones);
        let own = own_answer(&case);
        if own != case.answer {
            wrong.push(format!("{line}\n  but the program says {own}"));
        }
    }
    println!(
        "{file}: {} of {} differ",
        wrong.len(),
        answers.lines().count()
    );
    assert!(answers.lines().count() > 100, "{file} has too few answers");
    let shown = wrong.iter().take(SHOWN).cloned().collect::<Vec<_>>();
    assert!(wrong.is_empty(), "{}", shown.join("\n"));
}

#[test]
fn agrees_with_debian() {
    compare(System::Debian, "debian.txt");
}

#[test]
fn agrees_with_cronie() {
    compare(System::Cronie, "cronie.txt");
}

#[test]
fn agrees_with_systemd() {
    compare(System::Systemd, "systemd.txt");
}

#[test]
fn agrees_with_kubernetes() {
    compare(System::Kubernetes, "kubernetes.txt");
}

/// The runs around each change of the clock, seen without knowing the habits
/// of the system: which matching local times had no run, and which had two.
fn seen(job: &Job, after: i64) -> BTreeSet<Code> {
    let calendar: Rc<dyn Calendar> = match &job.timing {
        Timing::Systemd(expression, _) => Rc::new(expression.clone()),
        timing => Rc::new(timing.cron().expect("a cron schedule").clone()),
    };
    let mut spans: Vec<&Span> = job.zone.spans().iter().collect();
    if let Timing::CronElsewhere(_, machine) = &job.timing {
        spans.extend(machine.spans());
    }
    let changes = spans.iter().map(|span| span.start);
    let mut codes = BTreeSet::new();
    for change in changes.filter(|at| (after..after + 5 * 366 * DAY).contains(at)) {
        let (first, last) = (
            job.zone.local(change - 3 * HOUR),
            job.zone.local(change + 3 * HOUR),
        );
        let mut planned: BTreeMap<i64, usize> = BTreeMap::new();
        for run in job.runs(change - 4 * HOUR) {
            if run.at > change + 4 * HOUR {
                break;
            }
            *planned.entry(run.planned).or_default() += 1;
        }
        let mut next = calendar.next(first, last);
        while let Some(time) = next {
            let runs = planned.get(&time).copied().unwrap_or_default();
            let wanted = if calendar.every_hour() {
                job.zone.instants(time).len()
            } else {
                1
            };
            if runs < wanted {
                codes.insert(Code::DstSkipped);
            } else if runs > wanted {
                codes.insert(Code::DstRepeated);
            }
            next = calendar.next(time + 1, last);
        }
    }
    codes
}

#[test]
fn reports_exactly_the_changes_of_the_clock_that_drop_or_double_runs() {
    let zones = Zones::bundled();
    let mut reported = 0;
    for (system, file) in [
        (System::Debian, "debian.txt"),
        (System::Cronie, "cronie.txt"),
        (System::Systemd, "systemd.txt"),
        (System::Kubernetes, "kubernetes.txt"),
    ] {
        for line in answers(file).lines() {
            let case = case(system, line, &zones);
            let Some(job) = case.job.filter(|job| job.runs(case.from).next().is_some()) else {
                continue;
            };
            let dst = [Code::DstSkipped, Code::DstRepeated];
            let findings = check(std::slice::from_ref(&job), case.from, 2);
            let codes = findings.iter().map(|finding| finding.code);
            let codes: BTreeSet<Code> = codes.filter(|code| dst.contains(code)).collect();
            assert_eq!(codes, seen(&job, case.from), "{file}: {line}");
            reported += codes.len();
        }
    }
    assert!(reported > 100, "only {reported} findings");
}
