//! The `CronJob`s in manifests of Kubernetes.

use std::rc::Rc;

use crate::cron::Refused;
use crate::finding::{Code, Finding};
use crate::found::{Defaults, Entry, Found, TEMPLATE, Text};
use crate::job::System;
use crate::words::is_near;
use crate::yaml;
use crate::yaml::{Broken, Node};
use crate::zone::Zone;

/// The controller looks for work every 10 seconds.
const SHORTEST_DEADLINE: i64 = 10;
const KIND: &str = "CronJob";
const VERSION: &str = "batch/v1";
const LONGEST_NAME: usize = 52;

/// Whether a file can hold a `CronJob`, also when the kind is written wrongly.
pub fn is_likely(content: &str) -> bool {
    content.contains(KIND) || names_kind(content)
}

/// Whether something in a file has this kind.
pub fn names_kind(content: &str) -> bool {
    content.match_indices("kind").any(|(at, word)| {
        let rest = content[at + word.len()..].trim_start_matches(['"', '\'', ' ']);
        let value = rest.strip_prefix(':').map(|rest| {
            let rest = rest.trim_start_matches(['"', '\'', ' ']);
            let end = rest.find(|c: char| !c.is_ascii_alphanumeric());
            &rest[..end.unwrap_or(rest.len())]
        });
        value.is_some_and(|value| value.len() < 2 * KIND.len() && is_near(value, KIND))
    })
}

pub fn read(
    name: &Rc<str>,
    content: &str,
    defaults: &Defaults,
    found: &mut Found,
) -> Result<(), Broken> {
    let text = Text::new(name, content, &mut found.problems);
    for document in yaml::read(content)? {
        object(&document, &text, defaults, found);
        // A template of OpenShift has objects where a list has items.
        for list in ["items", "objects"] {
            let items = document.get(list).and_then(|items| items.list());
            for item in items.unwrap_or_default() {
                object(item, &text, defaults, found);
            }
        }
    }
    Ok(())
}

fn object(object: &Node, text: &Text, defaults: &Defaults, found: &mut Found) {
    let kind = object.get("kind").and_then(|kind| kind.text());
    let Some(kind) = kind.filter(|kind| is_near(kind, KIND)) else {
        return;
    };
    let version = object.get("apiVersion");
    let spec = object.get("spec");
    let value = |name| spec.and_then(|spec| spec.get(name));
    let schedule = value("schedule");
    let nodes = [version, spec, schedule, value("timeZone")];
    let filled_in = nodes
        .into_iter()
        .flatten()
        .find(|node| is_filled_in(node, text));
    if let Some(node) = filled_in {
        found.leave_out(&text.place(node.line), TEMPLATE);
        return;
    }
    let version = version.and_then(|version| version.text());
    if version.is_some_and(|version| version.contains('.')) {
        // A kind of someone else with the same name.
        return;
    }
    if kind != KIND {
        let reason = format!("there is no kind {kind:?}. It is {KIND}");
        found.refuse(text, object.line, System::Kubernetes, "", &Refused(reason));
        return;
    }
    if version.is_none() && !found.named {
        found.leave_out(&text.place(object.line), "it has no apiVersion");
        return;
    }
    if version != Some(VERSION) {
        let version = version.unwrap_or_default();
        let reason = format!("there is no CronJob in apiVersion {version:?}. It is {VERSION}");
        found.refuse(text, object.line, System::Kubernetes, "", &Refused(reason));
        return;
    }
    let schedule = schedule.filter(|node| !node.is_null());
    let Some(schedule) = schedule else {
        if found.named {
            let missing = Refused("spec.schedule is missing".to_owned());
            found.refuse(text, object.line, System::Kubernetes, "", &missing);
        } else {
            let reason = "it has no schedule. A patch for a CronJob can be like that";
            found.leave_out(&text.place(object.line), reason);
        }
        return;
    };
    let expression = schedule.text().unwrap_or_default();
    let metadata = object.get("metadata");
    let mut refused = mistakes(metadata, spec, found.named);
    let zone = zone(value("timeZone"), defaults).unwrap_or_else(|mistake| {
        refused.push(mistake);
        Rc::clone(&defaults.controller)
    });
    for (line, reason) in &refused {
        let line = line.unwrap_or(object.line);
        found.refuse(text, line, System::Kubernetes, expression, reason);
    }
    let name = metadata.and_then(|data| data.get("name"));
    let entry = Entry {
        system: System::Kubernetes,
        expression,
        zone: &zone,
        line: schedule.line,
        name: name.and_then(|name| name.text()).map(str::to_owned),
    };
    let Some(job) = found.add(text, entry, &defaults.zones) else {
        return;
    };
    if !refused.is_empty() {
        job.idle = Some("Kubernetes refuses the CronJob".to_owned());
    } else if value("suspend").and_then(|node| node.boolean()) == Some(true) {
        job.idle = Some("suspended".to_owned());
    }
    let deadline = value("startingDeadlineSeconds").and_then(|node| node.integer());
    if let Some(seconds) = deadline.filter(|seconds| (0..SHORTEST_DEADLINE).contains(seconds))
        && !job.allowed.contains(&Code::ShortDeadline)
    {
        let message = format!(
            "startingDeadlineSeconds is {seconds}. Kubernetes looks for work every \
             {SHORTEST_DEADLINE} seconds and can miss runs with less"
        );
        let finding = Finding::of(job, Code::ShortDeadline, message);
        found.findings.push(finding);
    }
}

/// A mistake and its line, which is that of the object when nothing is there.
type Mistake = (Option<usize>, Refused);

/// What Kubernetes refuses besides the schedule and its time zone.
fn mistakes(metadata: Option<&Rc<Node>>, spec: Option<&Rc<Node>>, named: bool) -> Vec<Mistake> {
    let mut mistakes = Vec::new();
    let mut add = |node: &Node, reason: String| mistakes.push((Some(node.line), Refused(reason)));
    let of_metadata = |name| {
        let node = metadata.and_then(|data| data.get(name));
        node.filter(|node| !node.is_null() && node.text() != Some(""))
    };
    let name = of_metadata("name");
    if let Some(name) = name.filter(|name| !is_name(name)) {
        add(
            name,
            format!(
                "metadata.name has to be of at most {LONGEST_NAME} small letters, digits, - and ."
            ),
        );
    }
    let of_spec = |name| {
        spec.and_then(|spec| spec.get(name))
            .filter(|node| !node.is_null())
    };
    if let Some(node) = of_spec("startingDeadlineSeconds")
        && node.integer().is_none_or(|seconds| seconds < 0)
    {
        add(
            node,
            "startingDeadlineSeconds has to be a whole number from 0".to_owned(),
        );
    }
    if let Some(node) = of_spec("suspend").filter(|node| node.boolean().is_none()) {
        add(node, "suspend has to be true or false".to_owned());
    }
    if let Some(node) = of_spec("concurrencyPolicy")
        && !matches!(node.text(), Some("" | "Allow" | "Forbid" | "Replace"))
    {
        add(
            node,
            "concurrencyPolicy has to be Allow, Forbid or Replace".to_owned(),
        );
    }
    // A patch can say elsewhere which job it is for.
    if named && name.is_none() && of_metadata("generateName").is_none() {
        mistakes.push((None, Refused("metadata.name is missing".to_owned())));
    }
    mistakes
}

/// Whether a `CronJob` can have this name. The names of its jobs are longer.
fn is_name(node: &Node) -> bool {
    let is_inside = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-';
    let is_part = |part: &str| {
        !part.is_empty()
            && !part.starts_with('-')
            && !part.ends_with('-')
            && part.bytes().all(is_inside)
    };
    let is_text = !(node.plain && (node.integer().is_some() || node.boolean().is_some()));
    let name = node.text().filter(|_| is_text);
    name.is_some_and(|name| name.len() <= LONGEST_NAME && name.split('.').all(is_part))
}

fn zone(node: Option<&Rc<Node>>, defaults: &Defaults) -> Result<Rc<Zone>, Mistake> {
    let Some(node) = node.filter(|node| !node.is_null()) else {
        return Ok(Rc::clone(&defaults.controller));
    };
    let refused = |reason: String| (Some(node.line), Refused(reason));
    let name = node.text().unwrap_or_default();
    if name.is_empty() || name.eq_ignore_ascii_case("local") {
        return Err(refused(
            "timeZone has to be a name such as Etc/UTC".to_owned(),
        ));
    }
    let zone = defaults.zones.find(name);
    zone.map_err(|unknown| refused(unknown.describe(name)))
}

/// Whether another program puts the value there. envsubst and `OpenShift` do it
/// for names after a dollar sign.
fn is_filled_in(node: &Node, text: &Text) -> bool {
    let has_name = |value: &str| value.contains("${") || value.contains("$(");
    text.is_filled_in(node) || node.text().is_some_and(has_name)
}
