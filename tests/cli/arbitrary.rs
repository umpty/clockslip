//! Hostile input: whatever the text is, the program ends with an answer.

use std::rc::Rc;

use clockslip::check::check;
use clockslip::civil::{DAY, Date};
use clockslip::crontab::Kind;
use clockslip::finding::Code;
use clockslip::found::{Defaults, Found};
use clockslip::job::{self, System};
use clockslip::zone::{Zone, Zones};
use clockslip::{crontab, manifest, timer, workflow};
use proptest::prelude::*;

const SYSTEMS: [System; 5] = [
    System::Debian,
    System::Cronie,
    System::Systemd,
    System::Kubernetes,
    System::GitHub,
];

fn start() -> i64 {
    Date::new(2027, 3, 1).midnight()
}

fn defaults(cron: System) -> Defaults {
    let zones = Zones::bundled();
    let machine = zones.find("America/New_York").expect("the zone exists");
    Defaults {
        controller: Rc::clone(&machine),
        machine,
        utc: Rc::new(Zone::utc()),
        zones,
        cron,
    }
}

/// Text that is close to a schedule.
fn schedule() -> impl Strategy<Value = String> {
    prop_oneof![
        "\\PC{0,40}",
        "[0-9*/,~.: @?-]{0,30}",
        "([0-9*]{1,3}([-/,~][0-9*]{1,12}){0,3} ){4}[a-z0-9*]{1,3}",
        "(Mon|tue)?[.,-]{0,2}(Fri)? ?[0-9*./,-]{0,12}[~-][0-9*]{1,2} [0-9*./,]{1,9}:[0-9*./]{1,9}(:[0-9*./]{1,9})?( UTC| EST| Asia/Tokyo)?",
    ]
}

fn read_all(content: &str, cron: System) -> Found {
    let defaults = defaults(cron);
    let name = Rc::from("file");
    let mut found = Found::default();
    crontab::read(&name, content, Kind::User, &defaults, &mut found);
    crontab::read(&name, content, Kind::System, &defaults, &mut found);
    timer::read(&name, content, &defaults, &mut found);
    let _ = manifest::read(&name, content, &defaults, &mut found);
    let _ = workflow::read(&name, content, &defaults, &mut found);
    found
}

proptest! {
    #![proptest_config(ProptestConfig { failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn the_runs_of_any_schedule_come_in_the_order_of_time(text in schedule()) {
        let zones = Zones::bundled();
        let zone = zones.find("America/New_York").unwrap();
        for system in SYSTEMS {
            let Ok((timing, zone)) = job::read(system, &text, &zone, &zones) else {
                continue;
            };
            let mut found = read_all("0 0 * * * x\n", System::Debian);
            let mut job = found.jobs.remove(0);
            (job.system, job.timing, job.zone) = (system, timing, zone);
            let runs: Vec<i64> = job.runs(start()).take(200).map(|run| run.at).collect();
            prop_assert!(runs.is_sorted(), "{system:?} {text}");
            prop_assert!(runs.first().is_none_or(|run| *run > start()), "{system:?} {text}");
            check(&[job], start(), 5);
        }
    }

    #[test]
    fn any_file_is_read_to_its_end(
        lines in proptest::collection::vec(
            prop_oneof![
                "\\PC{0,30}",
                "(CRON_TZ|TZ|RANDOM_DELAY|OnCalendar|RandomizedDelaySec) ?= ?[\"']?\\PC{0,12}",
                "[0-9*/,@ -]{0,16} x",
                " {0,4}(- )?(on|schedule|cron|spec|kind|items|timeZone|<<|&a|\\*a): ?[\\[{*&a-z0-9]{0,8}",
                Just("[Timer]".to_owned()),
                Just("apiVersion: batch/v1\nkind: CronJob".to_owned()),
            ],
            0..12,
        ),
        ending in prop_oneof![Just(""), Just("\n"), Just("\\"), Just("\r\n")],
    ) {
        let content = lines.join("\n") + ending;
        for cron in [System::Debian, System::Cronie] {
            let found = read_all(&content, cron);
            check(&found.jobs, start(), 2);
        }
    }
}

#[test]
fn a_very_long_line_is_refused() {
    let zones = Zones::bundled();
    let zone = Rc::new(Zone::utc());
    let long = "1,".repeat(500_000);
    let number = "9".repeat(100_000);
    for text in [
        format!("{long}1 * * * *"),
        format!("{number} * * * *"),
        format!("*/{number} * * * *"),
        format!("*:{long}1"),
        format!("*:{number}"),
        format!("@{number}"),
        format!("@every {number}h"),
    ] {
        for system in SYSTEMS {
            if let Ok((timing, _)) = job::read(system, &text, &zone, &zones) {
                assert!(
                    timing
                        .cron()
                        .is_none_or(|cron| cron.minute.values().count() < 3)
                );
            }
        }
    }
}

#[test]
fn jobs_at_every_minute_are_one_finding() {
    let content = "* * * * * x\n".repeat(2000);
    let found = read_all(&content, System::Cronie);
    assert_eq!(found.jobs.len(), 4000 - 2000);
    let findings = check(&found.jobs[..20], start() + DAY, 5);
    assert_eq!(findings.len(), 1);
}

#[test]
fn a_timer_with_a_run_in_each_microsecond_is_checked() {
    let content = "[Timer]\nOnCalendar=*:*:0/0.000001\nOnCalendar=*:*:*\n";
    let found = read_all(content, System::Debian);
    let findings = check(&found.jobs, start(), 2);
    let codes: Vec<Code> = findings.iter().map(|finding| finding.code).collect();
    assert_eq!(
        codes,
        [Code::DstSkipped, Code::DstSkipped, Code::SameMinute]
    );
}

#[test]
fn a_manifest_that_repeats_itself_is_cut_off() {
    let job = "&a {apiVersion: batch/v1, kind: CronJob, spec: {schedule: 1 2 * * *}}";
    let content = format!("items: [{job}{}]", ",*a".repeat(120_000));
    let found = read_all(&content, System::Debian);
    assert_eq!(found.jobs.len(), 100_000);
    assert!(
        found
            .problems
            .contains(&"file: there are more than 100000 schedules".to_owned())
    );
}
