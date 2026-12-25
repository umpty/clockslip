use crate::common::Folder;

#[test]
fn prints_the_version() {
    let run = Folder::new(&[]).run(&["--version"]);
    let version = format!("clockslip {}\n", env!("CARGO_PKG_VERSION"));
    assert_eq!((run.code, run.stdout), (Some(0), version));
}

#[test]
fn help_describes_every_option() {
    let folder = Folder::new(&[]);
    for (name, arguments) in [
        ("program", &["--help"][..]),
        ("next", &["next", "--help"]),
        ("check", &["check", "--help"]),
    ] {
        let run = folder.run(arguments);
        assert_eq!((run.code, run.stderr.as_str()), (Some(0), ""));
        insta::assert_snapshot!(name, run.stdout.replace(".exe", ""));
    }
}

#[test]
fn prints_completions_and_manual_pages() {
    let folder = Folder::new(&[]);
    for (arguments, expected) in [
        (&["completions", "bash"][..], "--same-minute"),
        (&["completions", "zsh"], "--same-minute"),
        (&["completions", "fish"], "same-minute"),
        (&["completions", "powershell"], "--same-minute"),
        (&["man"], "clockslip"),
        (&["man", "next"], "timezone"),
        (&["man", "check"], "github"),
    ] {
        let run = folder.run(arguments);
        assert_eq!((run.code, run.stderr.as_str()), (Some(0), ""));
        assert!(
            run.stdout.contains(expected),
            "{arguments:?}: {}",
            run.stdout
        );
    }
}

#[test]
fn wrong_usage_shows_the_usage_line() {
    let folder = Folder::new(&[]);
    for (arguments, expected) in [
        (&["nxt"][..], "next"),
        (&["next", "--jsn"], "--json"),
        (&["next", "--count", "0"], "0 is not in 1..=10000"),
        (&["next", "-e", "* * * * *", "file"], "cannot be used with"),
        (
            &["next", "--timezone", "europe/berlin"],
            "It is Europe/Berlin",
        ),
        (
            &["next", "--timezone", "Mars/Base"],
            "there is no time zone",
        ),
        (&["next", "--from", "tomorrow"], "is not a time such as"),
        (
            &["next", "--from", "1990-01-01"],
            "is not from 2000 to 2099",
        ),
        (
            &["check", "--allow", "everything"],
            "invalid value 'everything'",
        ),
        (&["check", "--same-minute", "1"], "1 is not in 2.."),
    ] {
        let run = folder.run(arguments);
        assert_eq!(
            (run.code, run.stdout.as_str()),
            (Some(2), ""),
            "{arguments:?}"
        );
        assert!(
            run.stderr.contains(expected),
            "{arguments:?}: {}",
            run.stderr
        );
        assert!(
            run.stderr.contains("Usage: "),
            "{arguments:?}: {}",
            run.stderr
        );
    }
}
