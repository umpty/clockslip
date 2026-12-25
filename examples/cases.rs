//! Prints random schedules for the comparison with the real programs, see
//! `compare/run`.
//!
//! Every line has the time zone, the zone in the schedule or `-`, the start
//! and the end of the time to look at, the number of runs to list at most, and
//! the schedule.

use std::io::{self, Write};

use clockslip::civil::{DAY, Date, HOUR, MINUTE, SECOND};
use clockslip::zone::{Zone, Zones};

const YEAR: i64 = 2027;
const ZONES: [&str; 14] = [
    "America/New_York",
    "Europe/Berlin",
    "Europe/London",
    "Australia/Lord_Howe",
    "Australia/Sydney",
    "Africa/Cairo",
    "Africa/Casablanca",
    "America/Santiago",
    "America/St_Johns",
    "Antarctica/Troll",
    "Asia/Beirut",
    "Asia/Kolkata",
    "Pacific/Chatham",
    "UTC",
];
const MONTHS: [&str; 5] = ["jan", "MAR", "Apr", "oct", "nov"];
const WEEKDAYS: [&str; 7] = ["sun", "MON", "Tue", "wed", "thu", "fri", "sat"];
const MISTAKES: [&str; 14] = [
    "", "60", "-1", "a", "*5", "5-", "3-1", "1/", "*/0", "1-2-3", "*/2/3", "?", "L", "1~",
];
const SHORT: [&str; 8] = [
    "@yearly",
    "@monthly",
    "@weekly",
    "@daily",
    "@midnight",
    "@hourly",
    "@Daily",
    "@never",
];
const CALENDARS: [&str; 16] = [
    "hourly",
    "daily",
    "weekly",
    "monthly",
    "quarterly",
    "Yearly",
    "semi-annually",
    "minutely",
    "*/5",
    "*:*/5",
    "Mon",
    "5",
    "@1830000000",
    "Mon.. 5:00",
    "2027-10-31",
    "fortnightly",
];

/// A small generator of pseudorandom numbers (xorshift).
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// A number from `low` to `high`.
    fn number(&mut self, low: i64, high: i64) -> i64 {
        let size = u64::try_from(high - low + 1).expect("high is not below low");
        low + i64::try_from(self.next() % size).expect("the size fits")
    }

    /// Whether something with this chance in percent happens.
    fn chance(&mut self, percent: i64) -> bool {
        self.number(1, 100) <= percent
    }

    fn pick<'a>(&mut self, choices: &[&'a str]) -> &'a str {
        let last = i64::try_from(choices.len()).expect("a short list") - 1;
        choices[usize::try_from(self.number(0, last)).expect("not negative")]
    }
}

fn cron(random: &mut Random, system: &str) -> String {
    if random.chance(4) {
        return random.pick(&SHORT).to_owned();
    }
    let mut fields: Vec<String> = [(0, 59), (0, 23), (1, 31), (1, 12), (0, 6)]
        .into_iter()
        .enumerate()
        .map(|(position, range)| field(random, system, position, range))
        .collect();
    if random.chance(1) {
        fields.pop();
    }
    fields.join(" ")
}

/// Whether the answer of cronie is known to be another one: a hyphen in front
/// is an option, a tilde picks a random time, and the program refuses ranges
/// that end on day 0.
fn is_known(text: &str) -> bool {
    let ends = |range: &str| {
        ["-0", "-sun"]
            .iter()
            .any(|end| range.to_ascii_lowercase().contains(end))
    };
    let weekday = text.split(' ').nth(4).unwrap_or_default();
    text.starts_with('-') || text.contains('~') || ends(weekday)
}

fn field(random: &mut Random, system: &str, position: usize, (low, high): (i64, i64)) -> String {
    let open = [10, 45, 60, 85, 65][position];
    if random.chance(open) {
        return "*".to_owned();
    }
    if random.chance(1) {
        return random.pick(&MISTAKES).to_owned();
    }
    let parts = if random.chance(15) {
        random.number(2, 4)
    } else {
        1
    };
    let parts: Vec<String> = (0..parts)
        .map(|_| part(random, system, position, (low, high)))
        .collect();
    parts.join(",")
}

fn part(random: &mut Random, system: &str, position: usize, (low, high): (i64, i64)) -> String {
    let value = |random: &mut Random| {
        if position == 3 && random.chance(20) {
            return random.pick(&MONTHS).to_owned();
        }
        if position == 4 && random.chance(40) {
            return random.pick(&WEEKDAYS).to_owned();
        }
        // The hours around the changes of the clock are the ones that matter.
        let high = if position == 1 && random.chance(70) {
            4
        } else {
            high
        };
        let beyond = i64::from(random.chance(3));
        random.number(low, high + beyond).to_string()
    };
    let step = if random.chance(5) { 70 } else { 9 };
    match random.number(0, 9) {
        0..=2 => format!("*/{}", random.number(1, step)),
        3 => format!("{}-{}", value(random), value(random)),
        4 => format!("{}-{}/{}", value(random), high, random.number(1, step)),
        5 if system == "kubernetes" || system == "github" || random.chance(10) => {
            format!("{}/{}", value(random), random.number(1, step))
        }
        6 if system == "kubernetes" && random.chance(50) => "?".to_owned(),
        _ => value(random),
    }
}

/// Days from the end of the month are left out near a change of the clock.
/// There systemd depends on what the C library was asked before.
fn calendar(random: &mut Random, near_change: bool) -> String {
    if random.chance(4) {
        return random.pick(&CALENDARS).to_owned();
    }
    let mut text = String::new();
    if random.chance(25) {
        let days = ["Mon", "tue", "Wednesday", "Thu", "fri", "Sat", "sunday"];
        let first = random.number(0, 6);
        let name = |day: i64| days[usize::try_from(day).expect("not negative")];
        text.push_str(name(first));
        if random.chance(50) {
            let separator = random.pick(&["..", ",", "-"]);
            text.push_str(separator);
            text.push_str(name(random.number(first, 6)));
        }
        text.push(' ');
    }
    if random.chance(40) {
        if random.chance(50) {
            let year = if random.chance(80) {
                "*"
            } else {
                "2027..2030/2"
            };
            text.push_str(year);
            text.push('-');
        }
        text.push_str(&component(random, (1, 12), 70));
        text.push(if !near_change && random.chance(20) {
            '~'
        } else {
            '-'
        });
        text.push_str(&component(random, (1, 31), 30));
        text.push(' ');
    }
    text.push_str(&component(random, (0, 23), 40));
    text.push(':');
    text.push_str(&component(random, (0, 59), 10));
    if random.chance(15) {
        text.push(':');
        text.push_str(&component(random, (0, 59), 5));
    }
    text
}

fn component(random: &mut Random, (low, high): (i64, i64), open: i64) -> String {
    if random.chance(open) {
        return "*".to_owned();
    }
    let count = if random.chance(15) { 2 } else { 1 };
    let parts: Vec<String> = (0..count)
        .map(|_| {
            let likely = if high == 23 && random.chance(70) {
                4
            } else {
                high
            };
            let beyond = i64::from(random.chance(3));
            let start = random.number(low, likely + beyond);
            let stop = random.number(low, high);
            match random.number(0, 5) {
                0 => format!("{start}..{}", start.max(stop)),
                1 => format!("{start}..{stop}/{}", random.number(1, 9)),
                2 | 3 => format!("{}/{}", start.min(3), random.number(1, 40)),
                _ => format!("{start:02}"),
            }
        })
        .collect();
    parts.join(",")
}

/// The time to look at and the number of runs, near a change of the clock or
/// anywhere in the year. The second is slow with cronie, and without that the
/// time is the same for all schedules in a zone.
fn window(random: &mut Random, zone: &Zone, system: &str) -> (i64, i64, i64) {
    let start = Date::new(YEAR, 1, 1).midnight();
    let end = Date::new(YEAR + 1, 1, 1).midnight();
    let changes: Vec<i64> = zone
        .spans()
        .iter()
        .map(|span| span.start)
        .filter(|change| (start + DAY..end - DAY).contains(change))
        .collect();
    if !changes.is_empty() && (system == "cronie" || random.chance(75)) {
        let last = i64::try_from(changes.len()).expect("a short list") - 1;
        let change = changes[usize::try_from(random.number(0, last)).expect("not negative")];
        return (change - 5 * HOUR, change + 5 * HOUR, 700);
    }
    if system == "cronie" {
        let from = Date::new(YEAR, 5, 1).midnight();
        return (from, from + 10 * HOUR, 700);
    }
    let from = start + random.number(1, 300 * 24 * 60) * MINUTE;
    (from, end, 12)
}

fn main() -> io::Result<()> {
    let mut arguments = std::env::args().skip(1);
    let usage = "usage: cases <debian|cronie|systemd|kubernetes|github> <number> <seed>";
    let system = arguments.next().expect(usage);
    let count: u64 = arguments
        .next()
        .and_then(|text| text.parse().ok())
        .expect(usage);
    let seed: u64 = arguments
        .next()
        .and_then(|text| text.parse().ok())
        .expect(usage);
    let mut random = Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let zones = Zones::system();
    let mut out = io::BufWriter::new(io::stdout().lock());
    for _ in 0..count {
        let name = random.pick(&ZONES);
        let mut own = "-";
        if system == "cronie" && random.chance(30) || system == "systemd" && random.chance(10) {
            own = random.pick(&ZONES);
        }
        let watched = if own != "-" && random.chance(50) {
            own
        } else {
            name
        };
        let zone = zones
            .find(watched)
            .map_err(|unknown| io::Error::other(unknown.describe(watched)))?;
        let (from, until, most) = window(&mut random, &zone, &system);
        let text = if system == "systemd" {
            let mut text = calendar(&mut random, most > 12);
            // There the clock jumps from 02:45 to 03:45, and where the search for
            // seconds goes on is not followed to the last detail.
            while watched == "Pacific/Chatham" && text.matches(':').count() > 1 {
                text = calendar(&mut random, most > 12);
            }
            text
        } else {
            let mut text = cron(&mut random, &system);
            while system == "cronie" && is_known(&text) {
                text = cron(&mut random, &system);
            }
            text
        };
        let (from, until) = (from / SECOND, until / SECOND);
        writeln!(out, "{name}\t{own}\t{from}\t{until}\t{most}\t{text}")?;
    }
    out.flush()
}
