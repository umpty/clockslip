//! What is left out, what fails the check, and where the limits are.

use std::fmt::Write;

use crate::check::{FROM, findings};
use crate::common::Folder;

/// Templates that parse as YAML, a patch of Kustomize, and what is right.
fn charts() -> Folder {
    let job = |spec: &str| format!("apiVersion: batch/v1\nkind: CronJob\nspec:\n  {spec}\n");
    let folder = Folder::new(&[
        (
            "chart/quoted.yaml",
            &job("schedule: \"{{ .Values.schedule }}\""),
        ),
        (
            "chart/bare.yaml",
            &job("schedule: {{ .Values.schedule | quote }}"),
        ),
        (
            "chart/zone.yaml",
            &job("schedule: 17 5 * * *\n  timeZone: {{ .Values.timeZone }}"),
        ),
        (
            "chart/spec.yaml",
            &job("schedule: 17 5 * * *").replace("batch/v1", "{{ .x }}"),
        ),
        ("chart/envsubst.yaml", &job("schedule: ${SCHEDULE}")),
        ("patch.yaml", &job("suspend: true")),
        (
            "a.timer",
            "[Timer]\n{% if x %}\nOnCalendar={{ time }}\n{% endif %}\n",
        ),
        (
            "cron.d/a",
            "{{ minute }} 5 * * * root x\n17 6 * * * {{ user }} y\n17 5 * * * root docker ps --format '{{.ID}}'\n",
        ),
        (
            ".github/workflows/a.yml",
            "on:\n  schedule:\n    - cron: '{{ cookiecutter.cron }}'\n    - cron: 17 5 * * *\n",
        ),
    ]);
    folder.write("job.yaml", job("schedule: 17 5 * * *").as_bytes());
    folder
}

#[test]
fn templates_and_patches_are_left_out_by_name() {
    let folder = charts();
    let run = folder.run(&["check", "-q", "--from", FROM]);
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (Some(0), ""),
        "{}",
        run.stderr
    );
    insta::assert_snapshot!("left_out", run.stderr);
    assert_eq!(folder.run(&["check", "-q", "--strict"]).code, Some(3));
    let run = folder.run(&["next"]);
    assert_eq!(
        (run.code, run.stdout.lines().count()),
        (Some(0), 3),
        "{}",
        run.stdout
    );
}

#[test]
fn manifests_without_a_job_are_fine() {
    let manifest = "---\n# Source: chart/a.yaml\napiVersion: v1\nkind: Service\n";
    let run = Folder::new(&[]).run_with_input(&["check", "-q", "-"], manifest);
    assert_eq!((run.code, run.stderr.as_str()), (Some(0), ""));
}

#[test]
fn a_template_that_was_named_is_a_problem() {
    let folder = charts();
    for name in ["quoted", "bare", "zone", "spec", "envsubst"] {
        let run = folder.run(&["check", "-q", &format!("chart/{name}.yaml")]);
        assert_eq!((run.code, run.stdout.as_str()), (Some(3), ""), "{name}");
        assert!(run.stderr.contains("it is a template"), "{}", run.stderr);
    }
    let run = folder.run(&["check", "-q", "patch.yaml"]);
    assert_eq!(run.code, Some(1));
    assert!(
        run.stdout.contains("spec.schedule is missing"),
        "{}",
        run.stdout
    );
    let expression = "on: {schedule: [{cron: '${{ vars.CRON }}'}]}\n";
    folder.write(".github/workflows/a.yml", expression.as_bytes());
    let run = folder.run(&["check", "-q"]);
    assert!(run.stdout.contains("a.yml:1: invalid"), "{}", run.stdout);
}

#[cfg(unix)]
#[test]
fn links_that_are_not_followed_are_named() {
    let link = |folder: &Folder, target: &str, link: &str| {
        std::os::unix::fs::symlink(folder.path(target), folder.path(link)).unwrap();
    };
    let folder = Folder::new(&[
        ("root/etc/cron.d/own", "17 5 * * * root a\n"),
        ("root/system/b.timer", "[Timer]\nOnCalendar=05:17\n"),
        ("root/wants/README", ""),
        ("root/crontabs/README", ""),
        ("shared/job", "61 5 * * * root b\n"),
        ("shared/c.timer", "[Timer]\nOnCalendar=25:00\n"),
        ("shared/job.yaml", "kind: CronJob\n"),
        ("shared/other.yaml", "kind: Pod\n"),
    ]);
    link(&folder, "shared/job", "root/etc/cron.d/link");
    let run = folder.run(&["check", "-q", "root"]);
    assert_eq!((run.code, run.stderr.as_str()), (Some(1), ""));
    assert!(
        run.stdout.starts_with("root/etc/cron.d/link:1: invalid"),
        "{}",
        run.stdout
    );

    std::fs::remove_file(folder.path("root/etc/cron.d/link")).unwrap();
    link(&folder, "root/system/b.timer", "root/wants/b.timer");
    link(&folder, "shared/other.yaml", "root/other.yaml");
    link(&folder, "shared/c.timer", "root/c.png");
    let run = folder.run(&["check", "-q", "root"]);
    assert_eq!(
        (run.code, run.stderr.as_str()),
        (Some(0), ""),
        "{}",
        run.stdout
    );

    link(&folder, "missing", "root/etc/cron.d/broken");
    let run = folder.run(&["check", "-q", "root"]);
    assert_eq!(run.code, Some(0));
    assert_eq!(
        run.stderr,
        "clockslip: root/etc/cron.d/broken: left out, because it is a link to nothing\n"
    );
    link(&folder, "shared/c.timer", "root/c.timer");
    link(&folder, "shared/job.yaml", "root/job.yaml");
    link(&folder, "shared", "root/shared");
    link(&folder, "shared/job", "root/crontabs/el");
    link(&folder, "root", "root/again");
    let run = folder.run(&["check", "-q", "root"]);
    assert_eq!((run.code, run.stdout.as_str()), (Some(0), ""));
    assert_eq!(
        run.stderr,
        "clockslip: root/c.timer, root/crontabs/el, root/etc/cron.d/broken, root/job.yaml, \
         root/shared: left out, because they are links that lead elsewhere\n"
    );
    assert_eq!(
        folder.run(&["check", "-q", "--strict", "root"]).code,
        Some(3)
    );
    // The targets are read where they are.
    let run = folder.run(&["check", "-q", "root", "shared"]);
    assert!(!run.stderr.contains("elsewhere"), "{}", run.stderr);
}

#[cfg(unix)]
#[test]
fn a_pipe_is_not_waited_for() {
    let folder = Folder::new(&[]);
    let made = std::process::Command::new("mkfifo")
        .arg(folder.path("pipe"))
        .status();
    assert!(made.unwrap().success());
    let mut child = folder
        .command(&["check", "-q", "pipe"])
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let start = std::time::Instant::now();
    while child.try_wait().unwrap().is_none() {
        if start.elapsed().as_secs() > 60 {
            child.kill().unwrap();
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let run = crate::common::Run::from(child.wait_with_output().unwrap());
    assert_eq!(run.code, Some(3));
    assert!(
        run.stderr.contains("pipe: this is a pipe"),
        "{}",
        run.stderr
    );
    let run = folder.run_with_input(&["check", "-q", "/dev/stdin"], "17 5 * * * x\n");
    assert_eq!((run.code, run.stderr.as_str()), (Some(0), ""));
}

#[test]
fn advice_does_not_fail_the_check() {
    let folder = Folder::new(&[(
        ".github/workflows/a.yml",
        "on: {schedule: [{cron: 0 5 * * *}]}\n",
    )]);
    let run = folder.run(&["check", "--from", FROM]);
    assert_eq!(run.code, Some(0));
    assert!(
        run.stdout.contains(": github-delay (advice): "),
        "{}",
        run.stdout
    );
    assert_eq!(
        run.stderr,
        "clockslip: 1 schedule, 1 finding, all of it advice\n"
    );
    let strict = ["check", "--strict", "--from", FROM];
    assert_eq!(folder.run(&strict).code, Some(1));
    let allow = [&strict[..], &["--allow", "github-delay"]].concat();
    assert_eq!(folder.run(&allow).code, Some(0));
    folder.write("a.cron", b"0 0 30 2 * x\n");
    let run = folder.run(&["check", "--from", FROM]);
    assert_eq!(run.code, Some(1));
    assert!(
        run.stderr.contains("2 findings, 1 of them advice"),
        "{}",
        run.stderr
    );
}

#[test]
fn names_the_time_zone_that_was_assumed() {
    let folder = Folder::new(&[
        ("a.cron", "*/30 2 * * * x\n"),
        ("cron/a.timer", "[Timer]\nOnCalendar=05:17 UTC\n"),
        (
            "k.yaml",
            "apiVersion: batch/v1\nkind: CronJob\nspec: {schedule: 17 5 * * *}\n",
        ),
    ]);
    let ask = |arguments: &[&str]| {
        let mut command = folder.command(&[&["check", "--from", FROM][..], arguments].concat());
        let output = command.env("TZ", "UTC").output().unwrap();
        (
            output.status.code(),
            String::from_utf8(output.stderr).unwrap(),
        )
    };
    let assumed = ". Crontabs and timers were read in the time zone of this machine, UTC\n";
    let (code, text) = ask(&["a.cron"]);
    assert_eq!(code, Some(0));
    assert!(text.ends_with(assumed), "{text}");
    let (code, text) = ask(&["a.cron", "--timezone", "Europe/Berlin"]);
    assert_eq!(code, Some(1));
    assert!(!text.contains("of this machine"), "{text}");
    for path in ["cron/a.timer", "k.yaml"] {
        assert!(!ask(&[path]).1.contains("of this machine"), "{path}");
    }
}

/// The answers of the API server.
#[test]
fn reports_what_kubernetes_refuses() {
    let folder = Folder::new(&[]);
    let ask = |lines: &str| {
        let job = format!("kind: CronJob\n{lines}\n");
        let run = folder.run_with_input(&["check", "-q", "-"], &job);
        assert_eq!(
            run.code,
            Some(i32::from(!run.stdout.is_empty())),
            "{}",
            run.stderr
        );
        run.stdout
    };
    let job = |name: &str, spec: &str| {
        format!(
            "apiVersion: batch/v1\nmetadata: {{name: {name}}}\nspec: {{schedule: 17 5 * * *{spec}}}"
        )
    };
    let longest = "a".repeat(52);
    for right in [
        job(&longest, ""),
        job("a.b-1", ", suspend: Off, timeZone: ~"),
        job(
            "a",
            ", startingDeadlineSeconds: 1e2, concurrencyPolicy: Forbid",
        ),
        job("a", ", startingDeadlineSeconds: 0x10, suspend: null"),
        job("a", "").replace("batch/v1", "example.com/v1"),
    ] {
        assert_eq!(ask(&right), "", "{right}");
    }
    for (wrong, said) in [
        (job(&format!("{longest}a"), ""), "metadata.name has to be"),
        (job("A", ""), "metadata.name has to be"),
        (job("7", ""), "metadata.name has to be"),
        (job("", ""), "metadata.name is missing"),
        (
            job("a", ", suspend: \"true\""),
            "suspend has to be true or false",
        ),
        (
            job("a", ", startingDeadlineSeconds: -1"),
            "a whole number from 0",
        ),
        (
            job("a", ", startingDeadlineSeconds: \"600\""),
            "a whole number from 0",
        ),
        (
            job("a", ", startingDeadlineSeconds: 1.5"),
            "a whole number from 0",
        ),
        (
            job("a", ", concurrencyPolicy: allow"),
            "Allow, Forbid or Replace",
        ),
        (job("a", ", timeZone: \"null\""), "no time zone \"null\""),
        (
            job("a", "").replace("v1", "v1beta1"),
            "no CronJob in apiVersion \"batch/v1beta1\"",
        ),
    ] {
        let found = ask(&wrong);
        assert!(
            found.contains(": invalid: ") && found.contains(said),
            "{wrong}: {found}"
        );
    }
}

/// The answers of the parser in GitHub's language server.
#[test]
fn reports_what_github_refuses() {
    let ask = |on: &str| {
        let folder = Folder::new(&[(".github/workflows/a.yml", &format!("on:\n  {on}\n"))]);
        folder.run(&["check", "-q", "--from", FROM]).stdout
    };
    assert_eq!(ask("schedule: [&a {cron: 17 5 * * *}, *a]"), "");
    assert_eq!(ask("schedule: [{cron: 17 5 * 1. *}]"), "");
    for (on, said) in [
        (
            "schedules: [{cron: 17 5 * * *}]",
            "the name of the event is schedule",
        ),
        (
            "Schedules: [{cron: 17 5 * * *}]",
            "the name of the event is schedule",
        ),
        (
            "Schedule: [{cron: 17 5 * * *}]",
            "the name of the event is schedule",
        ),
        (
            "<<: {schedule: [{cron: 17 5 * * *}]}",
            "does not merge maps",
        ),
        (
            "schedule: [{<<: {cron: 17 5 * * *}}]",
            "cron and timezone, not \"<<\"",
        ),
        (
            "schedule: [{cron: 17 5 * * *, cron: 17 6 * * *}]",
            "cron is there twice",
        ),
        ("schedule: []\n  schedule: []", "schedule is there twice"),
        (
            "schedule: [{cron: '17 5 * * * '}]",
            "a space stands before or after it",
        ),
    ] {
        assert!(ask(on).contains(said), "{on}: {}", ask(on));
    }
}

#[test]
fn a_suspended_job_has_no_trouble_with_the_clock() {
    let job = "apiVersion: batch/v1\nkind: CronJob\n\
               spec: {schedule: 30 2 * * *, timeZone: Europe/Berlin, suspend: false}\n";
    let folder = Folder::new(&[("a.yaml", job)]);
    let ask = || folder.run(&["check", "-q", "--from", FROM]).stdout;
    assert!(ask().contains("dst-skipped"));
    folder.write("a.yaml", job.replace("false", "true").as_bytes());
    assert_eq!(ask(), "");
}

#[test]
fn reads_every_way_to_merge_maps() {
    let folder = Folder::new(&[(
        "a.yaml",
        "\
apiVersion: batch/v1
kind: List
items:
- &a {apiVersion: batch/v1, spec: {schedule: 61 5 * * *}}
- &b {kind: CronJob, apiVersion: example.com/v1}
- &c {<<: [*a, *b]}
- {<<: *c, spec: {schedule: 62 5 * * *}}
- {<<: *c, spec: {schedule: 17 5 * * *, <<: {schedule: 63 5 * * *}}}
",
    )]);
    let run = folder.run(&["check", "-q"]);
    let lines: Vec<&str> = run.stdout.lines().collect();
    assert_eq!(lines.len(), 3, "{}", run.stdout);
    assert!(
        lines[0].starts_with("a.yaml:4: invalid: 61 5"),
        "{}",
        lines[0]
    );
    assert!(
        lines[1].starts_with("a.yaml:7: invalid: 62 5"),
        "{}",
        lines[1]
    );

    // What comes later wins for Kubernetes, also when it is merged in.
    assert!(
        lines[2].starts_with("a.yaml:8: invalid: 63 5"),
        "{}",
        lines[2]
    );

    let mut deep = "a: &a0 {x: y}\n".to_owned();
    for level in 1..60 {
        let before = level - 1;
        let merged = format!("*a{before}, *a{before}, *a{before}");
        writeln!(deep, "a{level}: &a{level} {{<<: [{merged}]}}").unwrap();
    }
    folder.write(
        "a.yaml",
        (deep + "<<: [*a59, *a58]\nkind: CronJob\n").as_bytes(),
    );
    let run = folder.run(&["check", "-q"]);
    assert_eq!(run.code, Some(3));
    assert!(
        run.stderr.contains("more than a million entries"),
        "{}",
        run.stderr
    );
}

#[test]
fn a_large_map_is_not_read_again_and_again() {
    let keys: Vec<String> = (0..100_000).map(|key| format!("k{key}: 1")).collect();
    for item in ["*b", "{<<: *b, kind: CronJob, apiVersion: batch/v1}"] {
        let items = format!("- {item}\n").repeat(30_000);
        let list = format!(
            "big: &b {{kind: CronJob, {}}}\nitems:\n{items}",
            keys.join(",")
        );
        let folder = Folder::new(&[("a.yaml", &list)]);
        let start = std::time::Instant::now();
        let run = folder.run(&["check", "-q"]);
        assert_eq!(run.code, Some(3), "{item}");
        assert!(start.elapsed().as_secs() < 60, "{item}");
    }
}

#[test]
fn knows_the_exact_limits() {
    let kubernetes = |deadline| {
        let folder = Folder::new(&[(
            "a.yaml",
            &format!(
                "apiVersion: batch/v1\nkind: CronJob\nspec: {{schedule: 17 5 * * *, startingDeadlineSeconds: {deadline}}}\n"
            ),
        )]);
        folder
            .run(&["check", "-q"])
            .stdout
            .contains("short-deadline")
    };
    assert_eq!([9, 10].map(kubernetes), [true, false]);

    let delay = |minutes: &str| {
        let crontab = format!("RANDOM_DELAY={minutes}\n17 5 * * * x\n");
        let folder = Folder::new(&[("crontab", &crontab)]);
        let run = folder.run(&["next", "--json", "--cron", "cronie", "crontab"]);
        let refused = run.stderr.contains("cronie ignores RANDOM_DELAY");
        (run.json()[0]["random_delay"].as_u64(), refused)
    };
    assert_eq!(delay("1440"), (Some(86_400), false));
    assert_eq!(delay("1441"), (Some(0), true));
    assert_eq!(delay("-5"), (Some(0), true));
    assert_eq!(delay("7m"), (Some(420), false));

    let long = "\n".repeat(10_010) + &"61 5 * * * x\n".repeat(3);
    let run = Folder::new(&[("crontab", &long)]).run(&["check", "-q", "crontab"]);
    assert_eq!(run.stdout.matches("more than 10000 lines").count(), 1);

    // Eight days from the first of January at noon.
    let together = |day| {
        let folder = Folder::new(&[("a.cron", &format!("17 5 {day} 1 * x\n").repeat(5))]);
        let run = folder.run(&["check", "-q", "--from", FROM]);
        run.stdout.contains("same-minute")
    };
    assert_eq!([2, 9, 10].map(together), [true, true, false]);

    let uneven = |minutes| {
        let schedule = format!("{minutes} * * * *");
        findings(&["-e", &schedule])
            .0
            .contains(&"uneven-step".to_owned())
    };
    assert_eq!(
        ["6-59/7", "7-59/7", "1-59"].map(uneven),
        [true, false, false]
    );
    let uneven = |hours| {
        let schedule = format!("{hours}:17 UTC");
        let (codes, _) = findings(&["-e", &schedule, "--system", "systemd"]);
        codes.contains(&"uneven-step".to_owned())
    };
    assert_eq!(["4/5", "5/5"].map(uneven), [true, false]);
}

/// The answers of the package that Kubernetes uses. 2100 has no February 29.
#[test]
fn kubernetes_looks_five_years_ahead() {
    let next = |from| {
        let leap = [
            "next",
            "-e",
            "0 0 29 2 *",
            "--system",
            "kubernetes",
            "-n",
            "1",
        ];
        Folder::new(&[])
            .run(&[&leap[..], &["--from", from]].concat())
            .stdout
    };
    assert!(next("2098-12-31T00:00:00Z").starts_with("never"));
    assert!(next("2099-01-01T00:00:00Z").starts_with("Fri 2104-02-29"));
}

#[test]
fn finds_the_crontabs_of_users() {
    let job = "17 5 * * * x\n";
    let folder = Folder::new(&[
        ("var/spool/cron/root", "-17 5 * * * x\n"),
        ("var/spool/cron/el", job),
        ("var/spool/cron/crontabs/el", job),
        ("var/other/cron/el", job),
    ]);
    let run = folder.run(&["next", "--cron", "cronie"]);
    assert_eq!(
        (run.code, run.stdout.lines().count()),
        (Some(0), 3),
        "{}",
        run.stdout
    );
}

/// Every file here holds a schedule, or shows that it was meant to.
#[test]
fn no_file_is_passed_without_a_word() {
    let job = "apiVersion: batch/v1\nkind: CronJob\nspec: {schedule: 17 5 * * *}\n";
    let json = "{\n\t\"apiVersion\": \"batch/v1\",\n\t\"kind\": \"CronJob\",\n\t\"spec\": \
                {\"schedule\": \"61 5 * * *\"}\n}\n";
    let template = "apiVersion: template.openshift.io/v1\nkind: Template\nobjects:\n\
                    - {apiVersion: batch/v1, kind: CronJob, spec: {schedule: 61 5 * * *}}\n\
                    - {apiVersion: batch/v1, kind: CronJob, spec: {schedule: \"${CRON}\"}}\n";
    let on = |on: &str| format!("{on}:\n  schedule:\n    - cron: 17 5 * * *\n");
    let workflow = ".github/workflows/a.yml";
    let folder = Folder::new(&[]);
    for (path, content, said) in [
        (
            "a.yaml",
            job.replace("CronJob", "cronjob"),
            "a.yaml:1: invalid: Kubernetes refuses it: there is no kind \"cronjob\"",
        ),
        (
            "a.yaml",
            job.replace("CronJob", "\"Cronjob\""),
            "there is no kind \"Cronjob\"",
        ),
        ("a.json", json.to_owned(), "a.json:4: invalid: 61 5"),
        (
            "a.json",
            json.replace(['\n', '\t'], ""),
            "a.json:1: invalid: 61 5",
        ),
        ("a.yaml", template.to_owned(), "a.yaml:4: invalid: 61 5"),
        (
            "a.yaml",
            template.to_owned(),
            "a.yaml:5: left out, because it is a template",
        ),
        (workflow, on("On"), "a.yml:1: invalid"),
        (workflow, on("true"), "a.yml:1: invalid"),
        (
            "cron.d/a.sh",
            "61 5 * * * root x\n".to_owned(),
            "does not read this file",
        ),
    ] {
        folder.write(path, content.as_bytes());
        let run = folder.run(&["check", "-q", "--from", FROM]);
        assert_eq!(run.code, Some(1), "{path}: {content}");
        let all = run.stdout + &run.stderr;
        assert!(all.contains(said), "{said}: {all}");
        std::fs::remove_file(folder.path(path)).unwrap();
    }
    let schema = "{\"definitions\": {\"a\": {\"kind\": \"CronJob\"}}, \"b\": \"CronJob\"}";
    folder.write("schema.json", schema.as_bytes());
    folder.write("broken.json", b"{\"CronJob\": }");
    folder.write("crd.yaml", b"apiVersion: example.com/v1\nkind: Cronjob\n");
    folder.write("tab.yaml", b"apiVersion: example.com/v1\nkind: CronTab\n");
    let large = |word: &str| "x".repeat(9 * 1024 * 1024) + word;
    folder.write("large.json", large("cron job").as_bytes());
    let run = folder.run(&["check", "-q"]);
    assert_eq!(
        (run.code, run.stdout + &run.stderr),
        (Some(0), String::new())
    );
    folder.write("large.json", large("cCronjob").as_bytes());
    let run = folder.run(&["check", "-q"]);
    assert_eq!(
        run.stderr,
        "clockslip: large.json: left out, because it is larger than 8 MiB\n"
    );
}
