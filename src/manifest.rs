//! The `CronJob`s in manifests of Kubernetes.

use std::rc::Rc;

use crate::cron::Refused;
use crate::finding::{Code, Finding};
use crate::found::{Defaults, Entry, Found, TEMPLATE, Text};
use crate::job::System;
use crate::yaml::{Broken, Node};
use crate::{yaml, zone};

/// The controller looks for work every 10 seconds.
const SHORTEST_DEADLINE: i64 = 10;

pub fn read(
    name: &Rc<str>,
    content: &str,
    defaults: &Defaults,
    found: &mut Found,
) -> Result<(), Broken> {
    let text = Text::new(name, content, &mut found.problems);
    for document in yaml::read(content)? {
        object(&document, &text, defaults, found);
        let items = document.get("items").and_then(|items| items.list());
        for item in items.unwrap_or_default() {
            object(item, &text, defaults, found);
        }
    }
    Ok(())
}

fn object(object: &Node, text: &Text, defaults: &Defaults, found: &mut Found) {
    if object.get("kind").and_then(|kind| kind.text()) != Some("CronJob") {
        return;
    }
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
    if !version.is_some_and(|version| version.starts_with("batch/")) {
        return;
    }
    let system = System::Kubernetes;
    let Some((schedule, expression)) = schedule.and_then(|node| Some((node, node.text()?))) else {
        if schedule.is_none() && !found.named {
            let reason = "it has no schedule. A patch for a CronJob can be like that";
            found.leave_out(&text.place(object.line), reason);
            return;
        }
        let missing = Refused("spec.schedule is missing".to_owned());
        found.refuse(text, object.line, system, "", &missing);
        return;
    };
    let zone = match value("timeZone").map(|node| (node, node.text().unwrap_or_default())) {
        None | Some((_, "null" | "~")) => Rc::clone(&defaults.controller),
        Some((node, name)) => match find_zone(name, &defaults.zones) {
            Ok(zone) => zone,
            Err(refused) => {
                found.refuse(text, node.line, system, expression, &refused);
                return;
            }
        },
    };
    let name = object.get("metadata").and_then(|data| data.get("name"));
    let entry = Entry {
        system,
        expression,
        zone: &zone,
        line: schedule.line,
        name: name.and_then(|name| name.text()).map(str::to_owned),
    };
    let Some(job) = found.add(text, entry, &defaults.zones) else {
        return;
    };
    if value("suspend").and_then(|node| node.text()) == Some("true") {
        job.idle = Some("suspended".to_owned());
    }
    let deadline = value("startingDeadlineSeconds");
    let deadline = deadline.and_then(|node| node.text()?.parse::<i64>().ok());
    if let Some(seconds) = deadline.filter(|seconds| *seconds < SHORTEST_DEADLINE)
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

/// Whether another program puts the value there. envsubst and `OpenShift` do it
/// for names after a dollar sign.
fn is_filled_in(node: &Node, text: &Text) -> bool {
    let has_name = |value: &str| value.contains("${") || value.contains("$(");
    text.is_filled_in(node) || node.text().is_some_and(has_name)
}

fn find_zone(name: &str, zones: &zone::Zones) -> Result<Rc<zone::Zone>, Refused> {
    if name.is_empty() || name.eq_ignore_ascii_case("local") {
        return Err(Refused(
            "timeZone has to be a name such as Etc/UTC".to_owned(),
        ));
    }
    zones
        .find(name)
        .map_err(|unknown| Refused(unknown.describe(name)))
}
