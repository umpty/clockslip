//! Unit files of systemd, read in the steps of its parser.

use std::borrow::Cow;

/// systemd gives up on a file with a longer line.
const LONGEST_LINE: usize = 1024 * 1024;
const BLANK: [char; 4] = [' ', '\t', '\n', '\r'];

/// What a line says. Lines are numbered by the line breaks before them.
#[derive(Debug, PartialEq, Eq)]
pub enum Statement {
    Section(String),
    /// A key and its value.
    Setting(String, String),
    /// A line that is passed over, and why.
    Ignored(String),
    /// systemd reads no further, and why.
    Broken(String),
}

/// Reads a file up to the line that systemd stops at.
pub fn read(content: &str) -> Vec<(usize, Statement)> {
    let mut statements = Vec::new();
    let mut section_seen = false;
    for (line, text) in joined(content) {
        let statement = match text {
            Ok(text) => statement(text.trim_matches(BLANK), section_seen),
            Err(reason) => Some(Statement::Broken(reason)),
        };
        section_seen |= matches!(statement, Some(Statement::Section(_)));
        let is_end = matches!(statement, Some(Statement::Broken(_)));
        statements.extend(statement.map(|statement| (line, statement)));
        if is_end {
            break;
        }
    }
    statements
}

fn statement(text: &str, section_seen: bool) -> Option<Statement> {
    if text.is_empty() {
        return None;
    }
    let ignored = |reason: &str| Some(Statement::Ignored(reason.to_owned()));
    if text.contains(char::REPLACEMENT_CHARACTER) {
        return ignored("it is not valid UTF-8");
    }
    if let Some(header) = text.strip_prefix('[') {
        let name = header.strip_suffix(']').filter(|name| is_safe(name));
        return Some(name.map_or_else(
            || Statement::Broken(format!("{text} is not the name of a section in brackets")),
            |name| Statement::Section(name.to_owned()),
        ));
    }
    if !section_seen {
        return ignored("it stands before the first section");
    }
    match text.split_once('=') {
        None => ignored("it has no ="),
        Some(("", _)) => ignored("nothing stands before the ="),
        Some((key, value)) => {
            let trimmed = |text: &str| text.trim_matches(BLANK).to_owned();
            Some(Statement::Setting(trimmed(key), trimmed(value)))
        }
    }
}

fn is_safe(name: &str) -> bool {
    let is_wrong = |c: char| c.is_ascii_control() || "\\\"'*?[".contains(c);
    !name.is_empty() && !name.contains(is_wrong)
}

/// The lines without comments. A line that ends with a backslash goes on in the
/// next one, also over comments.
fn joined(content: &str) -> Vec<(usize, Result<Cow<'_, str>, String>)> {
    let mut found: Vec<(usize, Result<Cow<str>, String>)> = Vec::new();
    let mut open: Option<(usize, String)> = None;
    let mut mark_seen = false;
    for (line, mut text) in split(content) {
        if text.trim_start_matches(BLANK).starts_with(['#', ';']) {
            continue;
        }
        if !mark_seen && let Some(rest) = text.strip_prefix('\u{feff}') {
            text = rest;
            mark_seen = true;
        }
        let length = text.len() + open.as_ref().map_or(0, |(_, before)| before.len());
        if length >= LONGEST_LINE {
            found.push((line, Err("a line is longer than 1 MiB".to_owned())));
            return found;
        }
        let goes_on = text.len() - text.trim_end_matches('\\').len();
        match (&mut open, goes_on % 2 == 1) {
            (Some((_, before)), true) => {
                before.push_str(&text[..text.len() - 1]);
                before.push(' ');
            }
            (None, true) => open = Some((line, format!("{} ", &text[..text.len() - 1]))),
            (Some(_), false) => {
                let (line, before) = open.take().unwrap_or_default();
                found.push((line, Ok(Cow::Owned(before + text))));
            }
            (None, false) => found.push((line, Ok(Cow::Borrowed(text)))),
        }
    }
    found.extend(open.map(|(line, text)| (line, Ok(Cow::Owned(text)))));
    found
}

/// Splits where systemd does: at a line feed, a carriage return, a zero byte, or
/// different ones of them together.
fn split(content: &str) -> impl Iterator<Item = (usize, &str)> {
    let is_end = |byte: &u8| matches!(byte, b'\n' | b'\r' | 0);
    let mut rest = content;
    let mut line = 1;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let bytes = rest.as_bytes();
        let end = bytes.iter().position(is_end);
        let end = end.unwrap_or(bytes.len());
        let mut after = end;
        while after < bytes.len() && is_end(&bytes[after]) {
            let before = &bytes[end..after];
            if before.contains(&0) || before.contains(&bytes[after]) {
                break;
            }
            after += 1;
        }
        let (number, text) = (line, &rest[..end]);
        line += usize::from(bytes[end..after].contains(&b'\n'));
        rest = &rest[after..];
        Some((number, text))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_end_and_go_on_as_in_systemd() {
        let read = |content: &str| {
            let lines = joined(content).into_iter();
            lines
                .map(|(line, text)| (line, text.unwrap().into_owned()))
                .collect::<Vec<_>>()
        };
        let lines = |content: &str| {
            let texts = read(content).into_iter().map(|(_, text)| text);
            texts.collect::<Vec<_>>()
        };
        assert_eq!(lines("a\r\nb\rc\n\rd\0e"), ["a", "b", "c", "d", "e"]);
        assert_eq!(lines("a\n\nb"), ["a", "", "b"]);
        assert_eq!(lines("a \\\n ; no\n# no\n  b\\\\\nc"), ["a    b\\\\", "c"]);
        assert_eq!(lines("\u{feff}a\\"), ["a "]);
        assert_eq!(
            read("a\r\n# b\n\nc\\\nd\ne"),
            [
                (1, "a".to_owned()),
                (3, String::new()),
                (4, "c d".to_owned()),
                (6, "e".to_owned())
            ]
        );
    }

    #[test]
    fn a_line_that_is_too_long_ends_the_file() {
        let long = "a=".to_owned() + &"x".repeat(LONGEST_LINE);
        let read = read(&format!("[Timer]\n{long}\nb=c\n"));
        assert_eq!(read.len(), 2);
        assert!(matches!(read[1], (2, Statement::Broken(_))));
    }
}
