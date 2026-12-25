//! Compares which schedules are read at all with what the real programs read,
//! which `compare/run` wrote down.

use std::rc::Rc;

use clockslip::civil::{DAY, SECOND};
use clockslip::crontab::{self, Kind};
use clockslip::finding::{Code, Finding};
use clockslip::found::{Defaults, Found};
use clockslip::job::System;
use clockslip::yaml::Broken;
use clockslip::zone::{Zone, Zones};
use clockslip::{manifest, systemd, timer, workflow};

use crate::answers::answers;

const SHOWN: usize = 12;
const AHEAD: i64 = 5 * 366 * DAY;

pub(crate) fn defaults(cron: System) -> Defaults {
    let utc = Rc::new(Zone::utc());
    Defaults {
        zones: Zones::bundled(),
        machine: Rc::clone(&utc),
        controller: Rc::clone(&utc),
        utc,
        cron,
    }
}

fn from_hex(text: &str) -> Vec<u8> {
    let digits = |at| u8::from_str_radix(&text[at..at + 2], 16).expect("hexadecimal digits");
    (0..text.len()).step_by(2).map(digits).collect()
}

/// The lines that become a job.
fn read_lines(cron: System, kind: Kind, content: &[u8]) -> Vec<usize> {
    let mut found = Found::default();
    let content = String::from_utf8_lossy(content);
    crontab::read(
        &Rc::from("file"),
        &content,
        kind,
        &defaults(cron),
        &mut found,
    );
    let jobs = found.jobs.iter().filter(|job| job.idle.is_none());
    jobs.map(|job| job.place.line).collect()
}

fn compare(cron: System, file: &str) {
    let answers = answers(file);
    let mut wrong = Vec::new();
    for line in answers.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        let [kind, content, expected] = fields[..] else {
            panic!("{line}: three fields are expected");
        };
        let content = from_hex(content);
        let kind = if kind == "system" {
            Kind::System
        } else {
            Kind::User
        };
        let expected: Vec<usize> = expected
            .split_whitespace()
            .map(|line| line.parse().expect("a number"))
            .collect();
        let read = read_lines(cron, kind, &content);
        // A line without a command cannot tell its number, which is 0 then.
        let mut told = expected.iter().filter(|line| **line > 0);
        if read.len() != expected.len() || !told.all(|line| read.contains(line)) {
            let content = content.escape_ascii().to_string();
            let content = &content[..content.len().min(400)];
            wrong.push(format!(
                "{kind:?} {content}\n  {expected:?} but we read {read:?}"
            ));
        }
    }
    println!(
        "{file}: {} of {} differ",
        wrong.len(),
        answers.lines().count()
    );
    assert!(answers.lines().count() > 100, "{file} has too few answers");
    wrong.sort_by_key(String::len);
    wrong.truncate(SHOWN);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn agrees_with_debian_crontabs() {
    compare(System::Debian, "debian-crontabs.txt");
}

#[test]
fn agrees_with_cronie_crontabs() {
    compare(System::Cronie, "cronie-crontabs.txt");
}

/// The lines of `[Timer]` that systemd ignores, and the timers that it refuses.
#[test]
fn agrees_with_systemd_timers() {
    let answers = answers("systemd-timers.txt");
    let mut wrong = Vec::new();
    for line in answers.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        let [content, ignored, refused] = fields[..] else {
            panic!("{line}: three fields are expected");
        };
        let content = String::from_utf8(from_hex(content)).expect("it is UTF-8");
        let mut found = Found::default();
        let defaults = defaults(System::Debian);
        timer::read(&Rc::from("case.timer"), &content, &defaults, &mut found);
        let of_file = |finding: &&Finding| finding.expression.as_deref() == Some("");
        let own_refused = found.findings.iter().any(|finding| of_file(&finding));
        let of_line = |finding: &&Finding| finding.code.stops() && !of_file(finding);
        let of_line = found.findings.iter().filter(of_line);
        let own: Vec<usize> = of_line.map(|finding| finding.place.line).collect();
        let expected: Vec<usize> = ignored
            .split_whitespace()
            .map(|line| line.parse().expect("a number"))
            .collect();
        // systemd names the last line of those that go on in the next.
        let same = if content.contains('\\') {
            own.len() == expected.len()
        } else {
            own == expected
        };
        if !same || own_refused != (refused == "1") {
            wrong.push(format!(
                "{content:?}\n  {expected:?} {refused} but we say {own:?} {own_refused}"
            ));
        }
    }
    println!(
        "systemd-timers.txt: {} of {} differ",
        wrong.len(),
        answers.lines().count()
    );
    assert!(answers.lines().count() > 100, "too few answers");
    wrong.sort_by_key(String::len);
    wrong.truncate(SHOWN);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The `CronJob`s that the API server of Kubernetes refuses.
#[test]
fn agrees_with_manifests() {
    refuses_the_same("manifests.txt", manifest::read);
}

/// The workflows in which the parser of GitHub's language server finds mistakes.
#[test]
fn agrees_with_workflows() {
    refuses_the_same("workflows.txt", workflow::read);
}

type Read = fn(&Rc<str>, &str, &Defaults, &mut Found) -> Result<(), Broken>;

fn refuses_the_same(file: &str, read: Read) {
    let answers = answers(file);
    let mut wrong = Vec::new();
    for line in answers.lines() {
        let (content, refused) = line.split_once('\t').expect("two fields");
        let content = String::from_utf8(from_hex(content)).expect("it is UTF-8");
        let mut found = Found {
            named: true,
            ..Found::default()
        };
        let result = read(
            &Rc::from("file"),
            &content,
            &defaults(System::Debian),
            &mut found,
        );
        let refusals = found.findings.iter();
        let refusals = refusals.filter(|finding| finding.code == Code::Invalid);
        let own: Vec<&str> = refusals.map(|finding| finding.message.as_str()).collect();
        if (own.is_empty() && result.is_ok()) != refused.is_empty() {
            wrong.push(format!(
                "{content}\n  refused: {refused}, but we say {own:?} {result:?}"
            ));
        }
    }
    println!(
        "{file}: {} of {} differ",
        wrong.len(),
        answers.lines().count()
    );
    assert!(answers.lines().count() > 100, "too few answers");
    wrong.sort_by_key(String::len);
    wrong.dedup();
    wrong.truncate(SHOWN);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The timers that the versions of systemd from before December 2026 end, and
/// the run after which they do.
#[test]
fn agrees_with_old_systemd() {
    let answers = answers("old-systemd.txt");
    let defaults = defaults(System::Debian);
    let mut wrong = Vec::new();
    for line in answers.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        let [zone, start, text, expected] = fields[..] else {
            panic!("{line}: four fields are expected");
        };
        let zone = defaults.zones.find(zone).expect("the zone exists");
        let start: i64 = start.parse().expect("a number");
        let (expression, _) = systemd::read(text, &zone, &defaults.zones).expect("it is valid");
        let ended = systemd::ended(&expression, &zone, start * SECOND, AHEAD);
        let last = ended.map(|ended| ended.last.map_or(start, |last| last / SECOND));
        let expected: Option<i64> = expected.parse().ok();
        let expected = expected.filter(|last| *last < start + AHEAD / SECOND - 366 * 86_400);
        let last = last.filter(|last| *last < start + AHEAD / SECOND - 366 * 86_400);
        if last != expected {
            wrong.push(format!("{line}\n  but we say {last:?}"));
        }
    }
    println!(
        "old-systemd.txt: {} of {} differ",
        wrong.len(),
        answers.lines().count()
    );
    assert!(answers.lines().count() > 100, "too few answers");
    wrong.truncate(SHOWN);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
