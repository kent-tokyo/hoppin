//! Splits a job into subjobs and assembles the pipelines and workflow.

use std::collections::{BTreeMap, BTreeSet};

use super::components::{self, Build, Flow};
use super::{Connection, Node, Parsed, TalendJob};

/// Connections that carry rows.
pub(super) const DATA: &[&str] = &["FLOW", "FILTER", "REJECT", "UNIQUE", "DUPLICATE"];

/// Components that only mark where work starts or ends.
const MARKERS: &[&str] = &["tPrejob", "tPostjob"];

pub(crate) fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if c.is_control() => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Parameters the files of a job declare.
#[derive(Default)]
pub(super) struct Parameters(pub BTreeMap<String, String>);

impl Parameters {
    pub fn toml(&self, body: &str) -> String {
        let used: Vec<_> = self
            .0
            .iter()
            .filter(|(name, _)| body.contains(&format!("${{{name}}}")))
            .collect();
        if used.is_empty() {
            return String::new();
        }
        let mut out = String::from("\n[parameters]\n");
        for (name, value) in used {
            out.push_str(&format!("{} = {}\n", quote(name), quote(value)));
        }
        out
    }
}

/// Groups the components that rows connect: the job's subjobs.
fn subjobs<'a>(nodes: &[&'a Node], connections: &[Connection]) -> Vec<Vec<&'a Node>> {
    let mut group: BTreeMap<&str, usize> = BTreeMap::new();
    for (i, n) in nodes.iter().enumerate() {
        group.insert(n.name.as_str(), i);
    }
    loop {
        let mut changed = false;
        for c in connections
            .iter()
            .filter(|c| DATA.contains(&c.kind.as_str()))
        {
            let (Some(&a), Some(&b)) = (group.get(c.source.as_str()), group.get(c.target.as_str()))
            else {
                continue;
            };
            if a != b {
                let (keep, drop) = (a.min(b), a.max(b));
                group
                    .values_mut()
                    .filter(|g| **g == drop)
                    .for_each(|g| *g = keep);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let mut grouped: BTreeMap<usize, Vec<&Node>> = BTreeMap::new();
    for n in nodes {
        grouped.entry(group[n.name.as_str()]).or_default().push(*n);
    }
    let mut out: Vec<Vec<&Node>> = grouped.into_values().collect();
    // Talend starts unconnected subjobs from the top left.
    out.sort_by_key(|g| g.iter().map(|n| n.start_order).min());
    out
}

enum Action {
    Pipeline(Flow),
    /// A workflow action written as TOML keys.
    Other(String),
}

pub(super) fn convert(job: &Parsed, stem: &str, draft: bool) -> Result<TalendJob, String> {
    let mut notes = Vec::new();
    let mut problems = Vec::new();
    let mut parameters = Parameters::default();
    for (name, ty, value) in &job.context {
        let secret = ty == "id_Password" || crate::import::is_secret(name);
        if secret && !value.is_empty() {
            notes.push(format!(
                "{name}: sensitive context value omitted; provide it at run time"
            ));
        }
        let value = if secret { "" } else { value.as_str() };
        parameters.0.insert(name.clone(), value.to_string());
    }
    let live: Vec<&Node> = job
        .nodes
        .iter()
        .filter(|n| n.active && !MARKERS.contains(&n.component.as_str()))
        .collect();
    for n in job.nodes.iter().filter(|n| !n.active) {
        notes.push(format!("{}: deactivated in Talend; left out", n.name));
    }
    let names: BTreeSet<&str> = live.iter().map(|n| n.name.as_str()).collect();
    let connections: Vec<Connection> = job
        .connections
        .iter()
        .filter(|c| names.contains(c.source.as_str()) && names.contains(c.target.as_str()))
        .cloned()
        .collect();

    // Database connection, commit and close components have no Hoppin
    // step: every database step connects and commits by itself.
    let work: Vec<&Node> = live
        .iter()
        .copied()
        .filter(|n| !components::is_session(&n.component))
        .collect();
    if work.len() < live.len() {
        notes.push("connection, commit, rollback and close components are not needed: each Hoppin step connects by itself and commits when the run ends".into());
    }
    if work.is_empty() {
        return Err("the job has no components to convert".into());
    }
    let groups = subjobs(&work, &connections);
    let group_of = |name: &str| groups.iter().position(|g| g.iter().any(|n| n.name == name));

    let mut actions = Vec::new();
    for group in &groups {
        let mut build = Build {
            job,
            draft,
            stem,
            connections: &connections,
            notes: &mut notes,
            parameters: &mut parameters,
        };
        let action = match group.as_slice() {
            [only] if components::is_action(&only.component) => {
                components::action(only, &mut build).map(Action::Other)
            }
            _ => components::pipeline(group, &mut build).map(Action::Pipeline),
        };
        match action {
            Ok(a) => actions.push(Some(a)),
            Err(e) if draft && group.iter().all(|n| components::is_action(&n.component)) => {
                let reason = e.join("; ");
                notes.push(format!("not converted: {reason}"));
                actions.push(Some(Action::Other(format!(
                    "type = \"todo\"\n{}\n",
                    crate::draft::todo(&reason)[0]
                ))));
            }
            Err(e) => {
                problems.extend(e);
                actions.push(None);
            }
        }
    }

    // Triggers between subjobs become workflow hops.
    let mut hops: Vec<(usize, usize, &str)> = Vec::new();
    for c in connections
        .iter()
        .filter(|c| !DATA.contains(&c.kind.as_str()))
    {
        let (Some(from), Some(to)) = (group_of(&c.source), group_of(&c.target)) else {
            // A trigger from a session component orders nothing that is kept.
            continue;
        };
        let when = match c.kind.as_str() {
            "SUBJOB_OK" | "COMPONENT_OK" => "success",
            "SUBJOB_ERROR" | "COMPONENT_ERROR" => "failure",
            other => {
                let problem = format!(
                    "{} -> {}: the {other} trigger is not supported",
                    c.source, c.target
                );
                if draft {
                    notes.push(format!("not converted: {problem}"));
                } else {
                    problems.push(problem);
                }
                continue;
            }
        };
        if from == to {
            problems.push(format!(
                "{} -> {}: a trigger inside one subjob is not supported",
                c.source, c.target
            ));
        } else if !hops.contains(&(from, to, when)) {
            hops.push((from, to, when));
        }
    }
    if !problems.is_empty() {
        problems.sort();
        problems.dedup();
        return Err(format!("cannot import:\n  {}", problems.join("\n  ")));
    }
    let actions: Vec<Action> = actions.into_iter().flatten().collect();

    let mut files = Vec::new();
    let pipeline_count = actions
        .iter()
        .filter(|a| matches!(a, Action::Pipeline(_)))
        .count();
    if actions.len() == 1
        && let Some(Action::Pipeline(flow)) = actions.first()
    {
        files.push((format!("{stem}.hoppin.toml"), flow.toml(stem, &parameters)));
        return Ok(TalendJob { files, notes });
    }
    let mut workflow = String::new();
    let mut labels = Vec::new();
    let mut number = 0;
    for (action, group) in actions.iter().zip(&groups) {
        let label = group
            .iter()
            .map(|n| (n.start_order, n.name.as_str()))
            .min()
            .map(|(_, n)| n.to_string())
            .unwrap_or_default();
        workflow.push_str(&format!("\n[[actions]]\nname = {}\n", quote(&label)));
        match action {
            Action::Pipeline(flow) => {
                number += 1;
                let file = if pipeline_count == 1 {
                    format!("{stem}_flow.hoppin.toml")
                } else {
                    format!("{stem}_{number}.hoppin.toml")
                };
                workflow.push_str(&format!("type = \"pipeline\"\nfile = {}\n", quote(&file)));
                files.push((file, flow.toml(&label, &parameters)));
            }
            Action::Other(keys) => workflow.push_str(keys),
        }
        labels.push(label);
    }
    for (from, to, when) in hops {
        workflow.push_str(&format!(
            "\n[[hops]]\nfrom = {}\nto = {}\n",
            quote(&labels[from]),
            quote(&labels[to])
        ));
        if when != "success" {
            workflow.push_str(&format!("when = \"{when}\"\n"));
        }
    }
    let head = format!("name = {}\n{}", quote(stem), parameters.toml(&workflow));
    files.insert(
        0,
        (format!("{stem}.hoppin.toml"), format!("{head}{workflow}")),
    );
    Ok(TalendJob { files, notes })
}
