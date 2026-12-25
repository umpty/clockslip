//! Compares the runs with those of the real programs, which `compare/run`
//! wrote down. The variable `ANSWERS` names a directory with other answers.

use std::fs;
use std::path::PathBuf;
use std::rc::Rc;

use clockslip::civil::SECOND;
use clockslip::job::{self, Job, Place, System, Timing};
use clockslip::zone::Zones;

const SHOWN: usize = 12;

/// What the program says to one line of the answers.
fn own_answer(system: System, line: &str, zones: &Zones) -> String {
    let fields: Vec<&str> = line.split('\t').collect();
    let [zone, own, from, until, most, text, _] = fields[..] else {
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
    let Ok((mut timing, zone)) = job::read(system, &text, zone, zones) else {
        return "invalid".to_owned();
    };
    if named.is_some()
        && let Timing::Cron(cron) = timing
    {
        timing = Timing::CronElsewhere(cron, Rc::clone(&machine));
    }
    let job = Job {
        place: Place {
            file: None,
            line: 0,
        },
        name: None,
        system,
        expression: text,
        zone,
        timing,
        delay: 0,
        idle: None,
        allowed: Vec::new(),
    };
    let runs = job
        .runs(number(from) * SECOND)
        .map(|run| run.at.div_euclid(SECOND));
    let runs = runs.take_while(|at| *at <= number(until));
    let runs: Vec<String> = runs
        .take(usize::try_from(number(most)).expect("not negative"))
        .map(|at| at.to_string())
        .collect();
    runs.join(" ")
}

fn compare(system: System, file: &str) {
    let directory = std::env::var_os("ANSWERS").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/answers"),
        PathBuf::from,
    );
    let path = directory.join(file);
    let answers = fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path:?}: {error}"));
    let zones = Zones::bundled();
    let mut wrong = Vec::new();
    for line in answers.lines() {
        let (_, expected) = line
            .rsplit_once('\t')
            .expect("the last field is the answer");
        let own = own_answer(system, line, &zones);
        if own != expected {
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
