use crate::common::Folder;

pub(crate) const FROM: &str = "2027-01-01T12:00:00Z";

/// The codes for one schedule, and the lines that explain them.
pub(crate) fn findings(arguments: &[&str]) -> (Vec<String>, String) {
    let common = ["check", "--quiet", "--from", FROM];
    let json = Folder::new(&[]).run(&[&common[..], &["--json"], arguments].concat());
    let text = Folder::new(&[]).run(&[&common[..], arguments].concat());
    let codes: Vec<String> = json
        .json()
        .iter()
        .map(|finding| finding["code"].as_str().expect("a code").to_owned())
        .collect();
    assert_eq!(
        (text.code, json.stderr.as_str()),
        (json.code, ""),
        "{arguments:?}"
    );
    let is_wrong = json.json().iter().any(|finding| finding["advice"] == false);
    assert_eq!(text.code, Some(i32::from(is_wrong)), "{arguments:?}");
    assert_eq!(text.stdout.lines().count(), codes.len());
    (codes, text.stdout)
}

/// Checks the findings of schedules in New York: the system, the schedule, the
/// codes and a part of what is said.
#[track_caller]
fn expect(cases: &[(&str, &str, &[&str], &str)]) {
    for (system, schedule, codes, said) in cases {
        let (system, cron) = match *system {
            "debian" | "cronie" => ("cron", *system),
            other => (other, "debian"),
        };
        let (found, text) = findings(&[
            "-e",
            schedule,
            "--system",
            system,
            "--cron",
            cron,
            "--timezone",
            "America/New_York",
        ]);
        assert_eq!(found, *codes, "{system} {schedule}: {text}");
        assert!(text.contains(said), "{system} {schedule}: {text}");
    }
}

#[test]
fn accepts_schedules_without_a_surprise() {
    expect(&[
        ("debian", "30 4 * * 1-5", &[], ""),
        ("debian", "30 2 * * *", &[], ""),
        ("debian", "*/15 * * * *", &[], ""),
        ("debian", "0 0 1 * *", &[], ""),
        ("debian", "0 0 31 1,12 *", &[], ""),
        ("debian", "*/7 3 * * *", &[], ""),
        ("debian", "@daily", &[], ""),
        ("debian", "@reboot", &[], ""),
        ("cronie", "0~59 4 * * *", &[], ""),
        ("systemd", "Mon *-*-* 04:30", &[], ""),
        ("systemd", "*-*~1 04:30", &[], ""),
        ("systemd", "04:30 UTC", &[], ""),
        ("kubernetes", "*/10 * * * *", &[], ""),
        ("kubernetes", "@every 1h", &[], ""),
        ("github", "17 5 * * *", &[], ""),
        ("github", "17 2 * * *", &[], ""),
    ]);
}

#[test]
fn reports_schedules_that_never_run() {
    expect(&[
        ("debian", "0 0 30 2 *", &["never"], "no such date comes"),
        ("debian", "0 0 31 4,6 *", &["never"], "no such date comes"),
        (
            "debian",
            "0 0 * * fri-sun",
            &["never"],
            "the day of week matches nothing",
        ),
        ("systemd", "*-02-30", &["never"], "no such date comes"),
        (
            "systemd",
            "2026-12-24 18:00",
            &["never"],
            "no such date comes",
        ),
        ("kubernetes", "0 0 30 2 ?", &["never"], "no such date comes"),
        ("github", "1 0 31 2 *", &["never"], "no such date comes"),
    ]);
}

#[test]
fn reports_what_a_change_of_the_clock_does() {
    let gone = "02:30 on 2027-03-14 does not exist in America/New_York";
    let twice = "01:30 on 2027-11-07 comes twice in America/New_York";
    expect(&[
        (
            "debian",
            "*/30 2 * * *",
            &["dst-skipped"],
            "02:00 and later on 2027-03-14",
        ),
        (
            "debian",
            "*/30 1 * * *",
            &["dst-repeated"],
            "Debian's cron runs it both times",
        ),
        (
            "debian",
            "0 0-23 * * *",
            &["dst-skipped"],
            "runs nothing the second time",
        ),
        ("kubernetes", "30 2 * * *", &["dst-skipped"], gone),
        ("kubernetes", "30 1 * * *", &["dst-repeated"], twice),
        (
            "kubernetes",
            "30 1,2 * * *",
            &["dst-skipped", "dst-repeated"],
            twice,
        ),
        ("systemd", "02:30", &["dst-skipped"], gone),
        ("systemd", "01:30", &[], ""),
        (
            "systemd",
            "*:0/30",
            &["dst-skipped"],
            "01:00 and later on 2027-11-07 comes twice",
        ),
        (
            "github",
            "30 1 * * *",
            &["dst-repeated"],
            "does not document",
        ),
    ]);
}

#[test]
fn reports_times_that_a_search_in_whole_hours_misses() {
    for (system, schedule, zone, said) in [
        (
            "kubernetes",
            "0 3 * * *",
            "Australia/Lord_Howe",
            "03:00 on 2027-04-04",
        ),
        ("systemd", "03:50", "Pacific/Chatham", "03:50 on 2027-09-26"),
    ] {
        let (codes, text) = findings(&["-e", schedule, "--system", system, "--timezone", zone]);
        assert_eq!(codes, ["dst-skipped"], "{text}");
        assert!(
            text.contains(said) && text.contains("although it exists"),
            "{text}"
        );
    }
}

#[test]
fn reports_days_that_combine_in_an_unexpected_way() {
    expect(&[
        (
            "debian",
            "0 9 1-7 * 1",
            &["day-or"],
            "one of the two day fields, not both",
        ),
        ("debian", "0 9 1-31 * 1", &["day-or"], "runs it every day"),
        (
            "debian",
            "0 9 */2 * 1",
            &["day-and", "uneven-step"],
            "day of month starts with *",
        ),
        (
            "debian",
            "0 9 1 * */2",
            &["day-and", "uneven-step"],
            "day of week starts with *",
        ),
        (
            "kubernetes",
            "0 9 */2 * 1",
            &["day-or", "uneven-step"],
            "Kubernetes runs it on every",
        ),
        (
            "github",
            "7 9 1 * 1",
            &["day-or"],
            "GitHub runs it on every",
        ),
        (
            "debian",
            "0 0 31 * *",
            &["short-month"],
            "no day 31 in February, April, June",
        ),
        ("debian", "0 0 29 2 *", &["short-month"], "leap years only"),
        (
            "systemd",
            "*-*-30",
            &["short-month"],
            "no day 30 in February",
        ),
    ]);
}

#[test]
fn reports_steps_that_do_not_divide_evenly() {
    expect(&[
        (
            "debian",
            "*/7 * * * *",
            &["uneven-step"],
            "from minute 56 to 0 it is 4",
        ),
        (
            "debian",
            "*/90 * * * *",
            &["uneven-step"],
            "the minute is always 0",
        ),
        (
            "debian",
            "0 */5 * * *",
            &["uneven-step"],
            "from hour 20 to 0 it is 4",
        ),
        (
            "debian",
            "0 0 */10 * *",
            &["uneven-step"],
            "day 1 comes after day 31",
        ),
        (
            "kubernetes",
            "3/7 * * * *",
            &["uneven-step"],
            "from minute 59 to 3 it is 4",
        ),
        (
            "systemd",
            "*:0/7 UTC",
            &["uneven-step", "old-version"],
            "skip 00:00 every day, unless the minute is written as 0..59/7",
        ),
        (
            "systemd",
            "1/7:30 UTC",
            &["uneven-step", "old-version"],
            "the first run of every month, unless the hour is written as 1..23/7",
        ),
        (
            "systemd",
            "*:20/39 UTC",
            &["uneven-step"],
            "from minute 59 to 20 it is 21\n",
        ),
    ]);
}

#[test]
fn reports_the_limits_of_github() {
    expect(&[
        (
            "github",
            "*/2 * * * *",
            &["github-interval"],
            "at most every 5 minutes",
        ),
        (
            "github",
            "2,58 * * * *",
            &["github-interval"],
            "at most every 5 minutes",
        ),
        ("github", "2,58 3 * * *", &[], ""),
        (
            "github",
            "0 5 * * *",
            &["github-delay"],
            "busiest at the start of an hour",
        ),
        ("github", "@daily", &["invalid"], "short forms"),
        ("github", "0 0 * * 7", &["invalid"], "Sunday is 0"),
    ]);
}

#[test]
fn reports_schedules_that_are_refused() {
    expect(&[
        (
            "debian",
            "5/10 * * * *",
            &["invalid"],
            "a step needs a range, such as 5-59/10",
        ),
        (
            "debian",
            "0 0 0 * * *",
            &["invalid"],
            "Cron knows no seconds",
        ),
        (
            "debian",
            "0 0 * *",
            &["invalid"],
            "4 instead of five fields",
        ),
        (
            "debian",
            "*x 4 * * *",
            &["ignored"],
            "ignores \"x\" in the minute",
        ),
        ("debian", "@Daily", &["invalid"], "not one of @reboot"),
        ("cronie", "*x 1 * * *", &["invalid"], "cannot go on with x"),
        ("cronie", "9-1 0 * * *", &["invalid"], "backwards"),
        ("cronie", "9-0 0 * * *", &["invalid"], "backwards"),
        ("cronie", "9~1 0 * * *", &["invalid"], "backwards"),
        ("systemd", "0 0 * * *", &["invalid"], "the notation of cron"),
        ("systemd", "*:*/5", &["invalid"], "0/15 instead of */15"),
        (
            "systemd",
            "25:00",
            &["invalid"],
            "a hour has to be from 0 to 23",
        ),
        ("systemd", "soon", &["invalid"], "not a calendar expression"),
        (
            "kubernetes",
            "CRON_TZ=UTC 0 0 * * *",
            &["invalid"],
            "Set timeZone instead",
        ),
        ("kubernetes", "0 0 * * 7", &["invalid"], "Sunday is 0"),
        ("kubernetes", "@every soon", &["invalid"], "not a duration"),
        ("kubernetes", "@reboot", &["invalid"], "not one of @yearly"),
        (
            "kubernetes",
            "1-2-3 * * * *",
            &["invalid"],
            "too many hyphens",
        ),
        (
            "kubernetes",
            "1/2/3 * * * *",
            &["invalid"],
            "too many slashes",
        ),
        ("kubernetes", "*/0 * * * *", &["invalid"], "a number from 1"),
        ("kubernetes", "30-10 * * * *", &["invalid"], "backwards"),
    ]);
}

#[test]
fn reports_a_timer_that_ends_with_the_season() {
    let berlin = |schedule| {
        let zone = ["--system", "systemd", "--timezone", "Europe/Berlin"];
        findings(&[&["-e", schedule][..], &zone].concat())
    };
    let (codes, text) = berlin("05:00 CET");
    assert_eq!(codes, ["timer-stops"]);
    assert!(text.contains("Write Europe/Berlin instead"), "{text}");
    assert_eq!(berlin("05:00 CEST").0, ["timer-stops"]);
}

#[test]
fn reports_mistakes_in_a_crontab() {
    let crontab = "\
CRON_TZ=America/New_York
TZ=UTC
30 1 * * * job
0 5 * * *
0 5 * * * * job
CRON_TZ=america/new_york
CRON_TZ=\"CET-1CEST,M3.5.0,M10.5.0/3\"
RANDOM_DELAY=45
30 2 * * * job
CRON_TZ=
30 2 * * * last";
    let folder = Folder::new(&[("crontab", crontab)]);
    let ask = |cron| {
        folder.run(&[
            "check",
            "crontab",
            "--from",
            FROM,
            "--timezone",
            "Europe/London",
            "--cron",
            cron,
        ])
    };
    let run = ask("cronie");
    assert_eq!(run.code, Some(1));
    insta::assert_snapshot!("cronie", run.stdout + &run.stderr);
    let run = ask("debian");
    insta::assert_snapshot!("debian", run.stdout + &run.stderr);
}

#[test]
fn cronie_holds_jobs_back_while_its_own_clock_repeats_an_hour() {
    let folder = Folder::new(&[("crontab", "CRON_TZ=UTC\n30 6 * * * job\n")]);
    let arguments = [
        "--cron",
        "cronie",
        "--timezone",
        "America/New_York",
        "crontab",
    ];
    let run = folder.run(&[&["check", "-q", "--from", FROM][..], &arguments].concat());
    assert_eq!(run.code, Some(1));
    assert!(
        run.stdout
            .contains("cronie skips the run of 06:30 on 2027-11-07"),
        "{}",
        run.stdout
    );
    let next = ["next", "-n", "2", "--from", "2027-11-06T12:00"];
    let run = folder.run(&[&next[..], &arguments].concat());
    assert!(!run.stdout.contains("2027-11-07"), "{}", run.stdout);
}

#[test]
fn reports_files_that_cron_does_not_read() {
    let job = "17 5 * * * root job\n";
    let folder = Folder::new(&[
        ("cron.d/backup.sh", job),
        ("cron.d/.placeholder", "# empty\n"),
        ("cron.d/old.rpmsave", job),
        ("cron.d/fine", job),
        ("cron.d/no-user", "17 5 * * * job\n"),
    ]);
    let run = folder.run(&["check", "--from", FROM]);
    insta::assert_snapshot!("cron_d_debian", run.stdout + &run.stderr);
    let run = folder.run(&[
        "check",
        "--from",
        FROM,
        "--cron",
        "cronie",
        "cron.d/old.rpmsave",
    ]);
    assert!(run.stdout.contains(".rpmsave"), "{}", run.stdout);
    let run = folder.run(&["next", "--from", FROM]);
    assert!(
        run.stdout
            .contains("cron does not read a file with this name"),
        "{}",
        run.stdout
    );
}

#[test]
fn reports_mistakes_in_manifests_and_workflows() {
    let folder = Folder::new(&[
        (
            "jobs.yaml",
            "\
apiVersion: batch/v1
kind: CronJob
spec: {schedule: 17 5 * * *, startingDeadlineSeconds: 5}
---
apiVersion: batch/v1
kind: CronJob
spec:
  schedule: 17 5 * * *
  timeZone: Europe/Amsterdm
---
apiVersion: batch/v1
kind: CronJob
spec: {schedule: 17 5 * * *, timeZone: Local}
---
apiVersion: batch/v1
kind: CronJob
spec: {}
---
apiVersion: v1
kind: ConfigMap
",
        ),
        (
            ".github/workflows/a.yml",
            "\
on:
  schedule:
    - cron: 17 5 * * *
      timezone: europe/berlin
    - corn: 17 5 * * *
    - timezone: UTC
",
        ),
        (".github/workflows/b.yml", "on:\n  schedule: 17 5 * * *\n"),
        (".github/workflows/c.yml", "on: [push]\n"),
    ]);
    let run = folder.run(&["check", "--from", FROM]);
    assert_eq!(run.code, Some(1));
    insta::assert_snapshot!("manifests_and_workflows", run.stdout + &run.stderr);
}

#[test]
fn reports_many_jobs_at_the_same_minute() {
    let jobs =
        "0 5 * * * a\n".repeat(3) + "0 */5 * * * b\n30 5 * * * c\n0 5 1 * * d\n" + "@reboot e\n";
    let folder = Folder::new(&[("a.cron", &jobs)]);
    let ask = |number| {
        let run = folder.run(&["check", "-q", "--from", FROM, "--same-minute", number]);
        run.stdout
            .lines()
            .filter(|line| line.contains("same-minute"))
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        ask("4"),
        [
            "a.cron:1: same-minute (advice): 0 5 * * *: 4 jobs start at the same minute: this one, a.cron:2, a.cron:3 and a.cron:4"
        ]
    );
    assert_eq!(ask("5"), [""; 0]);
}

#[test]
fn a_comment_or_an_option_permits_a_finding() {
    let folder = Folder::new(&[
        (
            "a.cron",
            "# first of the month and Mondays\n# clockslip: allow day-or, uneven-step\n*/7 9 1 * 1 x\n0 9 1 * 1 y\n",
        ),
        (
            ".github/workflows/a.yml",
            "on:\n  schedule:\n    - cron: 0 5 * * * # clockslip: allow github-delay\n",
        ),
    ]);
    let run = folder.run(&["check", "--from", FROM]);
    assert_eq!(run.stdout.lines().count(), 1, "{}", run.stdout);
    assert!(run.stdout.starts_with("a.cron:4: day-or"), "{}", run.stdout);
    assert!(
        run.stderr.starts_with("clockslip: 3 schedules, 1 finding."),
        "{}",
        run.stderr
    );
    let run = folder.run(&["check", "-q", "--from", FROM, "--allow", "never,day-or"]);
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr.as_str()),
        (Some(0), "", "")
    );
    folder.write("a.cron", b"# clockslip: allow dayor\n0 9 1 * * x\n");
    let run = folder.run(&["check", "--from", FROM]);
    assert_eq!(run.code, Some(3));
    assert!(
        run.stderr.contains("\"dayor\" is not a finding"),
        "{}",
        run.stderr
    );
}

#[test]
fn what_cannot_be_read_is_not_a_clean_result() {
    let folder = Folder::new(&[
        (".github/workflows/a.yml", "on: [\n"),
        ("b.yaml", "kind: CronJob\n  x: }\n"),
    ]);
    folder.write("c.timer", &vec![b'#'; 9 * 1024 * 1024]);
    let deep = "[".repeat(200) + "CronJob" + &"]".repeat(200);
    folder.write("d.yaml", deep.as_bytes());
    let run = folder.run(&["check"]);
    assert_eq!((run.code, run.stdout.as_str()), (Some(3), ""));
    for expected in [
        "a.yml: line",
        "b.yaml: line",
        "c.timer: it is larger",
        "d.yaml: line 1: it is nested",
    ] {
        assert!(run.stderr.contains(expected), "{expected}: {}", run.stderr);
    }
    assert_eq!(folder.run(&["check", "missing"]).code, Some(3));
    let run = folder.run_with_input(&["check", "-"], "kind: CronJob\nspec: {{ x }}: }\n");
    assert_eq!(run.code, Some(3));
    assert!(
        run.stderr.contains("Perhaps it is a template"),
        "{}",
        run.stderr
    );
}

#[test]
fn an_output_that_cannot_be_written_is_a_failure() {
    let full = std::path::Path::new("/dev/full");
    if !full.exists() {
        return;
    }
    let folder = Folder::new(&[("a.cron", "0 0 30 2 * x\n")]);
    for (command, code) in [("next", 1), ("check", 3), ("man", 1)] {
        let mut command = folder.command(&[command]);
        let output = std::fs::File::create(full).unwrap();
        let output = command.stdout(output).output().unwrap();
        let message = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(code), "{message}");
        assert!(message.contains("cannot write the output"), "{message}");
    }
}

/// Every line was tried with the real programs, in a file in `cron.d`.
#[test]
fn reads_odd_lines_of_a_crontab_like_cron() {
    for (line, debian, cronie) in [
        ("FOO = bar", true, true),
        ("\"A B\" = 'c'", true, true),
        ("FOO=\"q\" z", false, false),
        ("FOO=\"unclosed", false, false),
        ("\"unclosed=x # y", false, false),
        ("\"a=b\"=c", false, false),
        ("\t0 5\t* * * root x", true, true),
        ("- 0 5 * * * root x", false, false),
        ("-0 5 * * * root x", false, true),
        ("0 5 * * * root", false, false),
        ("0 5 * * * root ", true, false),
        ("@daily root x\r", true, true),
        ("@Daily root x", false, false),
        ("0 5 * * root x", false, false),
        ("0 5 * * mon root x", true, true),
        ("* * * * * * root x", false, false),
    ] {
        let folder = Folder::new(&[("cron.d/a", &format!("{line}\n"))]);
        for (cron, accepts) in [("debian", debian), ("cronie", cronie)] {
            let run = folder.run(&["next", "--cron", cron]);
            assert_eq!(
                run.code == Some(0),
                accepts,
                "{cron} {line:?}: {}",
                run.stderr
            );
        }
    }
}

#[test]
fn accepts_the_indentation_that_github_and_kubernetes_accept() {
    let folder = Folder::new(&[
        (
            ".github/workflows/a.yml",
            "\
on:
  schedule: [
    # every morning
    {cron: 17 5 * * *},
  ]
jobs:
  a:
    commands: [
      a,
    ]
    run: |
      done
",
        ),
        (
            "b.yaml",
            "\
apiVersion: batch/v1
kind: CronJob
metadata:
    labels: {a: \"a
  b\"}
spec:
    schedule: '17 5 * * *'
    list:
    - x
",
        ),
    ]);
    let run = folder.run(&["check", "--from", FROM]);
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (Some(0), ""),
        "{}",
        run.stderr
    );
    assert_eq!(run.stderr, "clockslip: 2 schedules, 0 findings\n");
}

/// Tried with systemd 255 and 257, which cannot work out the next run then.
#[test]
fn reports_timers_that_older_versions_of_systemd_stop() {
    let ask = |zone: &str, schedule: &str| {
        let (codes, text) = findings(&["-e", schedule, "--system", "systemd", "--timezone", zone]);
        let stops = codes.contains(&"timer-stops".to_owned());
        assert!(!stops || text.contains('/'), "{text}");
        stops
    };
    for (schedule, berlin, london, santiago) in [
        ("0/5:00", false, true, true),
        ("0/7:00", true, true, true),
        ("1/5:30", true, true, true),
        ("3/4:00", false, false, false),
        ("1/3:00", false, true, true),
        ("0/6:00", false, false, true),
        ("0..23/7:00", false, false, false),
        ("Mon 0/7:00", false, false, false),
        ("Sat 0/7:00", true, true, true),
    ] {
        assert_eq!(ask("Europe/Berlin", schedule), berlin, "Berlin {schedule}");
        assert_eq!(ask("Europe/London", schedule), london, "London {schedule}");
        assert!(!ask("Australia/Lord_Howe", "6/4:00"));
        assert_eq!(
            ask("America/Santiago", schedule),
            santiago,
            "Santiago {schedule}"
        );
    }
}

/// The answers of Debian's cron and of cronie to each file are those of the
/// comparison, which leaves out files as long as these.
#[test]
fn reads_only_the_files_that_cron_reads() {
    let long = |length: usize| format!("1 5 * * * {}\n", "x".repeat(length));
    let many = |lines: usize| "\n".repeat(lines) + "2 5 * * * job\n";
    for (content, debian, cronie, said) in [
        (
            "1 5 * * * a\r\n\r\n2 5 * * * b\r\n".to_owned(),
            0,
            2,
            "instead of five",
        ),
        (
            "1 5 * * * a\n\x0c\n2 5 * * * b\n".to_owned(),
            0,
            2,
            "instead of five",
        ),
        ("1 5 * * * a\n \t\n2 5 * * * b\n".to_owned(), 2, 2, ""),
        ("-1 5 * * * a\n".to_owned(), 0, 0, "refuses it"),
        (long(998), 1, 1, ""),
        (long(999), 0, 1, "longer than 998 characters"),
        (long(1005), 0, 1, "longer than 998 characters"),
        (many(10_002), 1, 1, ""),
        (many(10_003), 0, 1, "more than 10000 lines"),
        (
            format!("#{}\n1 5 * * * a\n", "x".repeat(33_000)),
            1,
            0,
            "a comment is longer",
        ),
        (
            "A=b\n".repeat(1001) + "1 5 * * * a\n",
            1,
            0,
            "more than 1000 variables",
        ),
    ] {
        let folder = Folder::new(&[("crontab", &content)]);
        for (cron, expected) in [("debian", debian), ("cronie", cronie)] {
            let run = folder.run(&["next", "--json", "--cron", cron, "crontab"]);
            let read = run.json();
            let read = read.iter().filter(|job| job["when"].is_null()).count();
            let start = content.chars().take(40).collect::<String>();
            assert_eq!(read, expected, "{cron} {start:?}: {}", run.stderr);
            if read == 0 {
                let run = folder.run(&["check", "--cron", cron, "crontab"]);
                assert_eq!(run.code, Some(1), "{cron} {start:?}");
                assert!(
                    run.stdout.contains(said),
                    "{cron} {start:?}: {}",
                    run.stdout
                );
            }
        }
    }
}

#[test]
fn a_permitted_mistake_still_stops_the_whole_file() {
    let folder = Folder::new(&[(
        "crontab",
        "0 5 * * * good\n# clockslip: allow invalid\n61 5 * * * bad\n",
    )]);
    let run = folder.run(&["next", "crontab"]);
    assert_eq!(run.stderr, "");
    assert!(
        run.stdout.starts_with("cron ignores the whole file"),
        "{}",
        run.stdout
    );
    let run = folder.run(&["next", "--cron", "cronie", "crontab"]);
    assert!(run.stdout.contains("05:00"), "{}", run.stdout);
}

#[test]
fn reports_an_empty_command() {
    let folder = Folder::new(&[
        ("cron.d/a", "1 5 * * * root \n"),
        ("crontab", "1 5 * * *\n"),
    ]);
    let run = folder.run(&["check"]);
    assert_eq!(run.code, Some(1));
    assert_eq!(
        run.stdout.matches(": no-command: ").count(),
        2,
        "{}",
        run.stdout
    );
}

/// What a timer says under `[Timer]`, whether a run can be told, and the finding
/// that names the mistake.
#[test]
fn reports_timers_that_never_start() {
    let refused = "invalid: systemd refuses it: nothing in it says when it runs";
    let waits = "never: it never runs by itself: it waits for its unit";
    let not_right = "OnCalendar=daily\nPersistent=maybe\nUnit=backup\nRandomizedDelaySec=1 hor";
    for (settings, runs, said) in [
        (
            "OnCalender=daily",
            false,
            "no setting OnCalender in [Timer]. It is OnCalendar",
        ),
        ("OnCalender=daily", false, refused),
        ("", false, refused),
        ("OnCalendar=daily\nOnBootSec=", false, refused),
        ("OnClockChange=no", false, refused),
        (
            "OnBootSec=5minz",
            false,
            "OnBootSec=5minz: systemd refuses it: \"5minz\" is not a",
        ),
        ("OnBootSec=1 fortnight", false, refused),
        (
            not_right,
            true,
            "RandomizedDelaySec=1 hor: systemd refuses it",
        ),
        (not_right, true, "\"maybe\" is neither yes nor no"),
        (not_right, true, "\"backup\" is not the name of a unit"),
        ("OnUnitActiveSec=5s", false, waits),
        ("OnUnitInactiveSec=1h\nOnUnitActiveSec=1h", false, waits),
        (
            "OnBootSec=infinity",
            false,
            "never: it never runs: infinity",
        ),
        ("OnBootSec\nOnCalendar=daily", true, "it has no ="),
        (
            "[Install]\nOnCalendar=daily",
            false,
            "OnCalendar belongs in [Timer]",
        ),
        (
            "[timer]\nOnCalendar=daily",
            false,
            "no section [timer] in a timer. It is [Timer]",
        ),
        (
            "OnCalendar=daily\n[Install",
            false,
            "is not the name of a section",
        ),
    ] {
        let folder = Folder::new(&[("a.timer", &format!("[Timer]\n{settings}\n"))]);
        let run = folder.run(&["check"]);
        assert_eq!(run.code, Some(1), "{settings}");
        assert!(run.stdout.contains(said), "{settings}: {}", run.stdout);
        let run = folder.run(&["next"]);
        assert_eq!(
            run.stdout.contains(":00 "),
            runs,
            "{settings}: {}",
            run.stdout
        );
    }
}

#[test]
fn accepts_timers_that_something_starts() {
    let folder = Folder::new(&[
        (
            "a.timer",
            "[Timer]\nOnBootSec=1 min 30s\nOnUnitActiveSec=5s\n",
        ),
        (
            "b.timer",
            "[Timer]\nOnActiveSec=.5h\nX-Own=1\n[X-More]\nx\n",
        ),
        (
            "c.timer",
            "[Timer]\nOnClockChange=yes\nOnTimezoneChange=on\n",
        ),
        (
            "d.timer",
            "; OnCalendar=soon\n[Timer]\n;OnCalendar=soon\n # x \\\nOnBootSec=%i\n",
        ),
        ("masked.timer", ""),
        (
            "a.timer.d/reset.conf",
            "[Timer]\nOnBootSec=\nOnUnitActiveSec=1h\n",
        ),
        ("a.timer.d/unit.conf", "[Timer]\nPersistent=yes\n"),
    ]);
    let run = folder.run(&["check"]);
    assert_eq!((run.code, run.stdout.as_str()), (Some(0), ""));
    let run = folder.run(&["next"]);
    for said in ["when the clock is set", "when the time zone changes"] {
        assert!(run.stdout.contains(said), "{}", run.stdout);
    }
}

/// Tried with systemd 257.13.
#[test]
fn reports_steps_of_months_that_older_versions_of_systemd_cannot_finish() {
    let ask = |schedule: &str| {
        let arguments = [
            "-e",
            schedule,
            "--system",
            "systemd",
            "--timezone",
            "Europe/Berlin",
        ];
        findings(&arguments).0.contains(&"timer-stops".to_owned())
    };
    for (schedule, stops) in [
        ("*-1/5-1 02:30", true),
        ("*-2/5-1 02:30", false),
        ("*-1/7-1 02:30", false),
        ("*-1..12/5-1 02:30", false),
    ] {
        assert_eq!(ask(schedule), stops, "{schedule}");
    }
}

/// The line in `cron.d`, and the word that is not a user.
#[test]
fn reports_lines_without_a_user() {
    for (line, word) in [
        ("0 3 * * * php /var/www/occ cron:run", "php"),
        ("0 3 * * * php8.4 /var/www/occ", "php8.4"),
        ("0 3 * * * python3 -m a", "python3"),
        ("0 3 * * * test -x /usr/sbin/a && /usr/sbin/a", "test"),
        ("0 3 * * * cd / && run-parts /etc/cron.hourly", "cd"),
        ("0 3 * * * curl https://example.com", "curl"),
        ("0 3 * * * backup.sh --all", "backup.sh"),
        ("0 0 3 * * 1-5 root /usr/local/bin/backup.sh", "1-5"),
        ("0 0 3 * * 1 root /usr/local/bin/backup.sh", "1"),
        ("0 0 3 * * MON-fri root /usr/local/bin/backup.sh", "MON-fri"),
        ("0 0 3 * * sun root /usr/local/bin/backup.sh", "sun"),
        ("0 3 * * * -u root x", "-u"),
    ] {
        let folder = Folder::new(&[("cron.d/a", &format!("5 5 * * * root good\n{line}\n"))]);
        for (cron, left) in [("debian", 0), ("cronie", 1)] {
            let run = folder.run(&["check", "-q", "--cron", cron, "--from", FROM]);
            assert_eq!(run.code, Some(1), "{cron} {line}");
            assert!(
                run.stdout.starts_with("cron.d/a:2: invalid: ") && run.stdout.contains(word),
                "{cron} {line}: {}",
                run.stdout
            );
            let run = folder.run(&["next", "--json", "--cron", cron]);
            let read = run.json();
            let read = read.iter().filter(|job| job["when"].is_null());
            assert_eq!(read.count(), left, "{cron} {line}");
        }
    }
    let users = [
        "mail",
        "news",
        "backup",
        "www-data",
        "postgres",
        "git",
        "node",
        "mysql",
        "sync",
        "jan",
        "munin",
        "first.last",
        "el@example.com",
        "user1",
        "a-b",
        "1a",
    ];
    let lines = users.map(|user| format!("17 5 * * * {user} x\n")).concat();
    let folder = Folder::new(&[("etc/crontab", &lines)]);
    let run = folder.run(&["check", "-q", "--from", FROM, "--allow", "same-minute"]);
    assert_eq!((run.code, run.stdout.as_str()), (Some(0), ""));
}

#[test]
fn a_user_can_be_called_like_a_command() {
    let folder = Folder::new(&[(
        "cron.d/a",
        "# clockslip: allow invalid\n17 5 * * * php x\n17 6 * * * php y # clockslip: allow invalid\n",
    )]);
    let run = folder.run(&["next"]);
    assert_eq!((run.code, run.stderr.as_str()), (Some(0), ""));
    assert!(run.stdout.contains("05:17"), "{}", run.stdout);
}

#[test]
fn reports_seconds_in_the_crontab_of_a_user() {
    let folder = Folder::new(&[("crontab", "0 0 3 * * 1-5 /usr/local/bin/backup.sh\n")]);
    let run = folder.run(&["check", "-q", "--from", FROM]);
    assert!(
        run.stdout.contains("no-command") && run.stdout.contains("none for seconds"),
        "{}",
        run.stdout
    );
}

/// Tried with systemd 257 in Debian 13, and with cronie 1.8.0.
#[test]
fn reports_what_only_some_versions_read() {
    let ask = |zone: &str, schedule: &str| {
        findings(&["-e", schedule, "--system", "systemd", "--timezone", zone])
    };
    let (codes, text) = ask("UTC", "05:00 US/Eastern");
    assert_eq!(codes, ["zone-old"]);
    assert!(text.contains("an old name of America/New_York"), "{text}");
    for (zone, schedule, codes) in [
        ("UTC", "05:00 EST", &["zone-old"][..]),
        ("UTC", "05:00 Zulu", &["zone-old"]),
        ("UTC", "05:00 America/New_York", &[]),
        ("US/Eastern", "05:00", &[]),
        ("America/New_York", "05:00 EST", &["timer-stops"]),
    ] {
        assert_eq!(ask(zone, schedule).0, codes, "{schedule} in {zone}");
    }
    for (schedule, codes) in [
        ("17 5 * * sat-sun", &["old-version"][..]),
        ("17 5 * * 6-0", &["old-version"]),
        ("17 5 * * 6-7", &[]),
        ("17 5 * * 0-0", &[]),
    ] {
        assert_eq!(
            findings(&["-e", schedule, "--cron", "cronie"]).0,
            codes,
            "{schedule}"
        );
    }
    let week = [
        "next",
        "-e",
        "17 5 * * sat-sun",
        "--cron",
        "cronie",
        "--from",
        FROM,
        "-n",
        "3",
    ];
    let days = Folder::new(&[]).run(&week).stdout;
    let days: Vec<&str> = days.lines().filter_map(|line| line.get(..3)).collect();
    assert_eq!(days, ["Sat", "Sun", "Sat"]);
}
