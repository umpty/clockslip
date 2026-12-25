//! Time spans of systemd.

const FOREVER: u64 = u64::MAX;
/// The units of a time span, in microseconds. The first that fits is taken.
const TIME_UNITS: [(&str, u64); 30] = [
    ("seconds", 1_000_000),
    ("second", 1_000_000),
    ("sec", 1_000_000),
    ("s", 1_000_000),
    ("minutes", 60_000_000),
    ("minute", 60_000_000),
    ("min", 60_000_000),
    ("months", 2_629_800_000_000),
    ("month", 2_629_800_000_000),
    ("M", 2_629_800_000_000),
    ("msec", 1000),
    ("ms", 1000),
    ("m", 60_000_000),
    ("hours", 3_600_000_000),
    ("hour", 3_600_000_000),
    ("hr", 3_600_000_000),
    ("h", 3_600_000_000),
    ("days", 86_400_000_000),
    ("day", 86_400_000_000),
    ("d", 86_400_000_000),
    ("weeks", 604_800_000_000),
    ("week", 604_800_000_000),
    ("w", 604_800_000_000),
    ("years", 31_557_600_000_000),
    ("year", 31_557_600_000_000),
    ("y", 31_557_600_000_000),
    ("usec", 1),
    ("us", 1),
    ("\u{3bc}s", 1),
    ("\u{b5}s", 1),
];

/// A time span such as `1h 30min`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeSpan {
    /// Microseconds.
    Of(u64),
    Infinite,
}

/// Reads a time span. Nothing when systemd refuses it.
pub fn time_span(text: &str) -> Option<TimeSpan> {
    let blank = [' ', '\t', '\n', '\r'];
    let mut rest = text.trim_start_matches(blank);
    if let Some(after) = rest.strip_prefix("infinity") {
        return after
            .trim_start_matches(blank)
            .is_empty()
            .then_some(TimeSpan::Infinite);
    }
    if rest.is_empty() {
        return None;
    }
    let digits = |text: &str| {
        let end = text.find(|c: char| !c.is_ascii_digit());
        end.unwrap_or(text.len())
    };
    let mut total = 0_u64;
    while !rest.is_empty() {
        let unsigned = rest.strip_prefix('+').unwrap_or(rest);
        let (whole, mut after) = unsigned.split_at(digits(unsigned));
        let mut part = "";
        if let Some(fraction) = after.strip_prefix('.') {
            (part, after) = fraction.split_at(digits(fraction));
            if part.is_empty() || (whole.is_empty() && unsigned != rest) {
                return None;
            }
        } else if whole.is_empty() {
            return None;
        }
        let whole = if whole.is_empty() {
            0
        } else {
            u64::try_from(whole.parse::<i64>().ok()?).ok()?
        };
        let start = after.trim_start_matches(blank);
        let named = TIME_UNITS
            .iter()
            .find_map(|(name, size)| Some((start.strip_prefix(name)?, *size)));
        if named.is_none() && start.len() == after.len() && !start.is_empty() {
            return None;
        }
        let (next, size) = named.unwrap_or((start, 1_000_000));
        if whole >= FOREVER / size {
            return None;
        }
        let mut more = whole * size;
        let mut digit_size = size / 10;
        for digit in part.bytes() {
            more = more.checked_add(u64::from(digit - b'0') * digit_size)?;
            digit_size /= 10;
        }
        total = total.checked_add(more).filter(|total| *total < FOREVER)?;
        rest = next.trim_start_matches(blank);
    }
    Some(TimeSpan::Of(total))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_spans_as_parse_time_does() {
        let of = |text| match time_span(text) {
            Some(TimeSpan::Of(time)) => Some(time),
            _ => None,
        };
        for (text, seconds) in [
            ("5", 5),
            ("5 10", 15),
            ("1h30min", 5400),
            (" 1 h  30 m ", 5400),
            ("1.5 days", 129_600),
            ("+2y", 63_115_200),
            (".5h.5h", 3600),
            ("5\u{b5}s 1000000us", 1),
        ] {
            assert_eq!(
                of(text).map(|time| time / 1_000_000),
                Some(seconds),
                "{text}"
            );
        }
        assert_eq!(of("1.25ms"), Some(1250));
        for text in [
            "",
            " ",
            "-0",
            "5minz",
            "5mins",
            "1 fortnight",
            "1 H",
            "soon",
            "1.",
            "1. 5",
            "1.2.3",
            "1,5h",
            "1:30",
            "+.5",
            "+ 5",
            "infinity s",
            "infinitys",
            "99999999999y",
            "9223372036854775808us",
        ] {
            assert_eq!(time_span(text), None, "{text}");
        }
        assert_eq!(time_span(" infinity "), Some(TimeSpan::Infinite));
    }
}
