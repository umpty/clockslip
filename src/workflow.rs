//! The schedules in workflows of GitHub Actions.

use std::collections::HashSet;
use std::rc::Rc;

use crate::cron::Refused;
use crate::found::{Defaults, Entry, Found, TEMPLATE, Text};
use crate::job::System;
use crate::words::is_near;
use crate::yaml::{self, Broken, Node};

pub fn read(
    name: &Rc<str>,
    content: &str,
    defaults: &Defaults,
    found: &mut Found,
) -> Result<(), Broken> {
    let text = Text::new(name, content, &mut found.problems);
    for document in yaml::read(content)? {
        let title = document.own("name").and_then(|name| name.text());
        let Some(on) = document.own("on") else {
            if let Some(name) = wrong_on(&document) {
                let wrong = Refused("the key of the events is on".to_owned());
                found.refuse(&text, name.line, System::GitHub, "", &wrong);
            }
            continue;
        };
        if let Some((line, refused)) = wrong_event(on) {
            found.refuse(&text, line, System::GitHub, "", &refused);
        }
        let Some(schedule) = on.own("schedule") else {
            continue;
        };
        if text.is_filled_in(schedule) {
            found.leave_out(&text.place(schedule.line), TEMPLATE);
            continue;
        }
        let Some(entries) = schedule.list() else {
            let wrong = Refused("schedule has to be a list of entries with cron".to_owned());
            found.refuse(&text, schedule.line, System::GitHub, "", &wrong);
            continue;
        };
        for entry in entries {
            let mut nodes = [Some(entry), entry.own("cron"), entry.own("timezone")]
                .into_iter()
                .flatten();
            if nodes.any(|node| text.is_filled_in(node)) {
                found.leave_out(&text.place(entry.line), TEMPLATE);
                continue;
            }
            if let Err((line, refused)) = add(entry, title, &text, defaults, found) {
                found.refuse(&text, line, System::GitHub, "", &refused);
            }
        }
    }
    Ok(())
}

/// Finds a key that was meant to be `on` and has a schedule below it. Programs
/// that take `on` for a boolean write `true`.
fn wrong_on(document: &Node) -> Option<&Rc<Node>> {
    let is_on = |name: &str| {
        ["on", "true"]
            .iter()
            .any(|on| name.eq_ignore_ascii_case(on))
    };
    let holds = |events: &Node| {
        let mut names = events.entries().iter().map(|(name, _)| name);
        names.any(|name| name.text().is_some_and(|name| is_near(name, "schedule")))
    };
    let mut entries = document.entries().iter();
    entries
        .find(|(name, events)| name.text().is_some_and(is_on) && holds(events))
        .map(|(name, _)| name)
}

/// Finds an event that was meant to be the schedule.
fn wrong_event(on: &Node) -> Option<(usize, Refused)> {
    let mut names = on.entries().iter().map(|(name, _)| name);
    let wrong = names.find_map(|name| match name.text()? {
        "<<" => Some((name.line, "it does not merge maps with <<")),
        "schedule" => None,
        text if is_near(text, "schedule") => Some((name.line, "the name of the event is schedule")),
        _ => None,
    });
    let twice = twice(on).filter(|name| name.text() == Some("schedule"));
    let wrong = wrong.or_else(|| Some((twice?.line, "schedule is there twice")));
    wrong.map(|(line, reason)| (line, Refused(reason.to_owned())))
}

/// The first key that is there for the second time.
fn twice(map: &Node) -> Option<&Rc<Node>> {
    let mut known = HashSet::new();
    let mut names = map.entries().iter().map(|(name, _)| name);
    names.find(|name| !known.insert(name.text()))
}

fn add(
    entry: &Node,
    title: Option<&str>,
    text: &Text,
    defaults: &Defaults,
    found: &mut Found,
) -> Result<(), (usize, Refused)> {
    let unknown =
        |(name, _): &&(Rc<Node>, Rc<Node>)| !matches!(name.text(), Some("cron" | "timezone"));
    if let Some((name, _)) = entry.entries().iter().find(unknown) {
        let name_text = name.text().unwrap_or_default();
        let reason = format!("an entry has cron and timezone, not {name_text:?}");
        return Err((name.line, Refused(reason)));
    }
    if let Some(name) = twice(entry) {
        let reason = format!("{} is there twice", name.text().unwrap_or_default());
        return Err((name.line, Refused(reason)));
    }
    let cron = entry
        .own("cron")
        .and_then(|node| Some((node, node.text()?)));
    let Some((cron, expression)) = cron else {
        return Err((entry.line, Refused("cron is missing".to_owned())));
    };
    let zone = match entry.own("timezone") {
        None => Rc::clone(&defaults.utc),
        Some(node) => {
            let name = node.text().unwrap_or_default();
            let found = defaults.zones.find(name);
            found.map_err(|unknown| (node.line, Refused(unknown.describe(name))))?
        }
    };
    let entry = Entry {
        system: System::GitHub,
        expression,
        zone: &zone,
        line: cron.line,
        name: title.map(str::to_owned),
    };
    found.add(text, entry, &defaults.zones);
    Ok(())
}
