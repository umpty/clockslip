use std::io::Read;
use std::process::Stdio;

use crate::common::Folder;

/// The first and the third column of the lines about one schedule.
fn times(arguments: &[&str]) -> Vec<String> {
    let run = Folder::new(&[]).run(&[&["next"], arguments].concat());
    assert_eq!(
        (run.code, run.stderr.as_str()),
        (Some(0), ""),
        "{arguments:?}"
    );
    let short = |line: &str| {
        let note = line.split_once('(').map_or("", |(_, note)| note);
        format!("{} {}", line.split("  ").next().unwrap_or(line), note)
    };
    run.stdout
        .lines()
        .map(short)
        .map(|line| line.trim_end().to_owned())
        .collect()
}

#[test]
fn shows_five_runs_of_a_single_schedule() {
    let run = Folder::new(&[]).run(&["next", "-e", "30 4 * * 1-5", "--from", "2027-01-01"]);
    assert_eq!(run.code, Some(0));
    insta::assert_snapshot!("workdays", run.stdout);
}

#[test]
fn cron_makes_up_for_a_job_at_a_fixed_time() {
    let new_york = ["--timezone", "America/New_York", "-n", "2"];
    let ask = |more: &[&str]| times(&[&new_york, more].concat());
    assert_eq!(
        ask(&["-e", "30 2 * * *", "--from", "2027-03-13T12:00"]),
        [
            "Sun 2027-03-14 03:00 -04:00 late, there is no 02:30)",
            "Mon 2027-03-15 02:30 -04:00"
        ]
    );
    assert_eq!(
        ask(&["-e", "*/30 2 * * *", "--from", "2027-03-13T12:00"]),
        ["Mon 2027-03-15 02:00 -04:00", "Mon 2027-03-15 02:30 -04:00"]
    );
    assert_eq!(
        ask(&["-e", "30 1 * * *", "--from", "2027-11-07"]),
        ["Sun 2027-11-07 01:30 -04:00", "Mon 2027-11-08 01:30 -05:00"]
    );
    assert_eq!(
        ask(&["-e", "*/60 1 * * *", "--from", "2027-11-07"]),
        [
            "Sun 2027-11-07 01:00 -04:00",
            "Sun 2027-11-07 01:00 -05:00 second 01:00)"
        ]
    );
}

#[test]
fn every_system_has_its_own_habit() {
    let ask = |system: &str, schedule: &str, from: &str| {
        let zone = ["--timezone", "America/New_York", "-n", "2"];
        times(
            &[
                &["-e", schedule, "--system", system, "--from", from][..],
                &zone,
            ]
            .concat(),
        )
    };
    assert_eq!(
        ask("kubernetes", "30 1 * * *", "2027-11-07"),
        [
            "Sun 2027-11-07 01:30 -04:00",
            "Sun 2027-11-07 01:30 -05:00 second 01:30)"
        ]
    );
    assert_eq!(
        ask("kubernetes", "30 2 * * *", "2027-03-13T12:00"),
        ["Mon 2027-03-15 02:30 -04:00", "Tue 2027-03-16 02:30 -04:00"]
    );
    assert_eq!(
        ask("github", "15,30 2 * * *", "2027-03-13T12:00"),
        [
            "Sun 2027-03-14 03:00 -04:00 late, there is no 02:15)",
            "Mon 2027-03-15 02:15 -04:00"
        ]
    );
    assert_eq!(
        ask("systemd", "*:0/30", "2027-11-07T01:10"),
        ["Sun 2027-11-07 01:30 -04:00", "Sun 2027-11-07 02:00 -05:00"]
    );
    assert_eq!(
        ask("systemd", "*:*:0/0.25", "2027-01-01"),
        [
            "Fri 2027-01-01 00:00:00.250000 -05:00",
            "Fri 2027-01-01 00:00:00.500000 -05:00"
        ]
    );
}

const WORKFLOW: &str = "\
name: Nightly
on:
  push:
  schedule:
    - cron: '30 5 * * *'
    - cron: '30 5 * * *'
      timezone: America/New_York
jobs: {}
";
const MANIFEST: &str = "\
apiVersion: v1
kind: List
items:
- apiVersion: batch/v1
  kind: CronJob
  metadata: {name: report}
  spec: &spec
    schedule: \"@daily\"
    timeZone: Asia/Tokyo
- apiVersion: batch/v1
  kind: CronJob
  metadata: {name: asleep}
  spec:
    <<: *spec
    suspend: true
- apiVersion: batch/v1
  kind: CronJob
  metadata: {name: often}
  spec: {schedule: \"@every 1h30m\"}
";
const TIMER: &str = "\
[Unit]
Description=never read
[Timer]
OnCalendar=hourly
OnBootSec=5min
OnCalendar=
OnBootSec=15min
# a comment
OnCalendar=Mon *-*-* \\
  02:00 UTC
RandomizedDelaySec=1h 30min
OnCalendar=%i
";
const CRONTAB: &str = "\
# minute hour
MAILTO = \"\"
@reboot root start
0 3 * * * root backup
";

fn repository() -> Folder {
    Folder::new(&[
        (".github/workflows/nightly.yml", WORKFLOW),
        (".github/dependabot.yml", "version: 2\n"),
        (".git/hooks/job.cron", "* * * * * x\n"),
        ("deploy/jobs.yaml", MANIFEST),
        (
            "deploy/chart/job.yaml",
            "kind: CronJob\nspec: {{ .Values.spec }}\n  a: }\n",
        ),
        ("system/backup.timer", TIMER),
        (
            "system/backup.timer.d/more.conf",
            "[Timer]\nOnCalendar=Sun 04:00\n",
        ),
        ("etc/cron.d/backup", CRONTAB),
        ("notes.txt", "* * * * *\n"),
    ])
}

#[test]
fn finds_every_format_in_a_directory() {
    let run = repository().run(&["next", "--from", "2027-01-01T12:00:00+01:00"]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    insta::assert_snapshot!("directory", run.stdout);
    insta::assert_snapshot!("directory_problems", run.stderr);
}

#[test]
fn writes_json() {
    let run = repository().run(&[
        "next",
        "--json",
        "--from",
        "2027-01-01T12:00",
        "etc",
        "deploy/jobs.yaml",
    ]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    insta::assert_snapshot!("json", run.stdout);
}

#[test]
fn reads_standard_input() {
    let folder = Folder::new(&[]);
    let from = ["next", "--from", "2027-01-01", "-n", "1", "-"];
    for (input, expected) in [
        ("0 5 * * * x\n", "05:00 +01:00"),
        ("[Timer]\nOnCalendar=05:00\n", "05:00 +01:00"),
        (MANIFEST, "Asia/Tokyo"),
        (WORKFLOW, "05:30 +00:00"),
    ] {
        let run = folder.run_with_input(&from, input);
        assert_eq!((run.code, run.stderr.as_str()), (Some(0), ""));
        assert!(
            run.stdout.contains(expected) && run.stdout.contains("-:"),
            "{}",
            run.stdout
        );
    }
    let run = folder.run_with_input(&from, "");
    assert_eq!(
        (run.code, run.stderr.as_str()),
        (Some(0), "clockslip: no schedules found\n")
    );
    let run = folder.run_with_input(&from, "hello\n");
    assert_eq!(run.code, Some(1));
    assert!(run.stderr.contains("not a crontab"), "{}", run.stderr);
}

#[test]
fn a_named_file_can_be_read_as_another_format() {
    let folder = Folder::new(&[
        ("jobs", "0 5 * * * x\n"),
        ("a.txt", "[Timer]\nOnCalendar=daily\n"),
    ]);
    let ask = |arguments: &[&str]| folder.run(&[&["next"], arguments].concat()).code;
    assert_eq!(ask(&["--system", "cron", "jobs"]), Some(0));
    assert_eq!(ask(&["--system", "systemd", "a.txt"]), Some(0));
    assert_eq!(ask(&["--system", "cron", "a.txt"]), Some(1));
}

#[test]
fn tells_which_schedules_are_refused() {
    let folder = Folder::new(&[("crontab", "0 5 * * * x\n61 * * * * y\n")]);
    let run = folder.run(&["next", "crontab"]);
    assert_eq!(run.code, Some(1));
    assert!(
        run.stdout.contains("cron ignores the whole file"),
        "{}",
        run.stdout
    );
    assert_eq!(
        run.stderr,
        "crontab:2: invalid: 61 * * * *: Debian's cron refuses it: minute 61: 61 is not from 0 to 59\n"
    );
    let run = folder.run(&[
        "next",
        "crontab",
        "--cron",
        "cronie",
        "--from",
        "2027-01-01",
        "-n",
        "1",
    ]);
    assert!(run.stdout.contains("05:00"), "{}", run.stdout);
    let run = folder.run(&["next", "missing"]);
    assert_eq!((run.code, run.stdout.as_str()), (Some(1), ""));
    assert!(
        run.stderr.starts_with("clockslip: missing: "),
        "{}",
        run.stderr
    );
}

#[test]
fn a_file_name_cannot_steer_the_terminal() {
    let folder = Folder::new(&[(
        "w.yml",
        "name: \"a\\e[31mb\\u202Ec\"\non: {schedule: [{cron: 0 5 * * *}]}\n",
    )]);
    let run = folder.run(&["next", "w.yml"]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(
        run.stdout
            .replace('\\', "/")
            .contains("a/u{1b}[31mb/u{202e}c"),
        "{}",
        run.stdout
    );
}

#[test]
fn a_closed_pipe_ends_the_output_quietly() {
    let folder = Folder::new(&[]);
    let mut command = folder.command(&["next", "-e", "* * * * *", "-n", "10000"]);
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    let mut message = String::new();
    child
        .stderr
        .take()
        .expect("a pipe")
        .read_to_string(&mut message)
        .unwrap();
    assert_eq!(
        (child.wait().unwrap().code(), message.as_str()),
        (Some(0), "")
    );
}

#[test]
fn a_very_long_schedule_is_shortened_for_people() {
    let folder = Folder::new(&[]);
    let long = "1,".repeat(5000);
    let good = format!("{long}1 * * * *");
    let bad = format!("{long}61 * * * *");
    let run = folder.run(&["next", "-e", &good, "-n", "1"]);
    assert!(
        run.code == Some(0) && run.stdout.len() < 200,
        "{}",
        run.stdout
    );
    let run = folder.run(&["next", "--json", "-e", &good, "-n", "1"]);
    assert!(run.stdout.contains(&good));
    let run = folder.run(&["next", "-e", &bad]);
    assert!(
        run.code == Some(1) && run.stderr.len() < 1000,
        "{}",
        run.stderr
    );
}

#[test]
fn a_directory_is_recognized_from_the_inside() {
    let folder = repository();
    for (inside, expected) in [
        (".github/workflows", "nightly.yml:5"),
        ("etc/cron.d", "backup:4"),
        ("system/backup.timer.d", "more.conf:2"),
    ] {
        let mut command = folder.command(&["next", "--from", "2027-01-01"]);
        let output = command.current_dir(folder.path(inside)).output().unwrap();
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(text.contains(expected), "{inside}: {text}");
    }
}

#[cfg(unix)]
#[test]
fn links_in_a_directory_are_not_followed() {
    let folder = Folder::new(&[("a/x.cron", "0 5 * * * x\n"), ("b/y.cron", "0 6 * * * y\n")]);
    std::os::unix::fs::symlink(folder.path("b"), folder.path("a/b")).unwrap();
    std::os::unix::fs::symlink(folder.path("a"), folder.path("a/again")).unwrap();
    std::os::unix::fs::symlink(folder.path("b/y.cron"), folder.path("a/y.cron")).unwrap();
    let run = folder.run(&["next", "a", "-n", "1"]);
    assert_eq!((run.code, run.stdout.lines().count()), (Some(0), 1));
    let run = folder.run(&["next", "a/y.cron", "-n", "1"]);
    assert!(run.stdout.contains("0 6 * * *"), "{}", run.stdout);
}

/// Samoa went from December 29 to December 31 in 2011.
#[test]
fn a_day_that_is_left_out_is_no_reason_to_wait() {
    let ask = |system: &str, schedule: &str| {
        let days = [
            "--timezone",
            "Pacific/Apia",
            "--from",
            "2011-12-29T12:00",
            "-n",
            "1",
        ];
        times(&[&["-e", schedule, "--system", system][..], &days].concat())
    };
    for system in ["cron", "kubernetes", "github"] {
        assert_eq!(ask(system, "0 5 * * *"), ["Sat 2011-12-31 05:00 +14:00"]);
        assert_eq!(ask(system, "0 5 31 * *"), ["Sat 2011-12-31 05:00 +14:00"]);
        assert_eq!(ask(system, "0 5 * * 5"), ["Fri 2012-01-06 05:00 +14:00"]);
    }
    assert_eq!(ask("systemd", "Fri 05:00"), ["Fri 2012-01-06 05:00 +14:00"]);
}
