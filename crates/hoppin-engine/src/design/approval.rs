//! What an `accept-findings` entry approves. An entry can end in `#` and a
//! mark of the content it was given for: what the actions of the finding do
//! (their tables and files, settings, hops, and the files they run) or, in a
//! pipeline, all of its steps. When that changes, the mark no longer matches
//! and the finding shows again.

use sha2::{Digest, Sha256};

use super::effects::{self, Child, Env, MAX_DEPTH};
use crate::definition::{self, PipelineDef, StepKind};
use crate::workflow::{ActionKind, WorkflowDef};

/// Hex digits of a mark.
const DIGITS: usize = 12;

/// An entry of `accept-findings`, split into `code@name` and its mark.
pub(super) fn entry(s: &str) -> (&str, Option<&str>) {
    match s.rsplit_once('#') {
        Some((key, mark))
            if mark.len() == DIGITS
                && mark.bytes().all(|b| b.is_ascii_hexdigit())
                && key.contains('@') =>
        {
            (key, Some(mark))
        }
        _ => (s, None),
    }
}

fn mark(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .take(DIGITS / 2)
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The mark of a pipeline: every finding of it is about its data flow.
pub(super) fn of_pipeline(def: &PipelineDef, env: &Env) -> String {
    let mut out = String::new();
    pipeline(def, env, &mut out);
    mark(&out)
}

/// The mark of the workflow's actions named in `names`.
pub(super) fn of_actions(def: &WorkflowDef, env: &Env, names: &[&str]) -> String {
    let mut out = String::new();
    let mut part = bare(def);
    part.actions = def
        .actions
        .iter()
        .filter(|a| names.contains(&a.name.as_str()))
        .cloned()
        .collect();
    part.hops = def
        .hops
        .iter()
        .filter(|h| names.contains(&h.from.as_str()) || names.contains(&h.to.as_str()))
        .cloned()
        .collect();
    part.keep_failures = def.keep_failures;
    for a in &mut part.actions {
        a.note = None;
    }
    let files: Vec<&ActionKind> = part.actions.iter().map(|a| &a.kind).collect();
    let mut children = String::new();
    for kind in files {
        action_files(kind, env, &mut children);
    }
    write_workflow(part, &def.parameters, &children, &mut out);
    mark(&out)
}

/// The definition without what does not change what it does.
fn bare(def: &WorkflowDef) -> WorkflowDef {
    let mut d = def.clone();
    d.name.clear();
    d.description = None;
    d.tags.clear();
    d.accept_findings.clear();
    d.parameters.clear();
    d.layout = Default::default();
    d.canvas_notes.clear();
    d.setting_notes.clear();
    d.source_comments.clear();
    d
}

/// Appends the canonical text of `part`, its children, and the defaults of
/// the parameters that either one uses.
fn write_workflow(
    mut part: WorkflowDef,
    parameters: &[(String, String)],
    children: &str,
    out: &mut String,
) {
    let text = part.to_toml() + children;
    part.parameters = used(parameters, &text);
    out.push_str(&part.to_toml());
    out.push_str(children);
}

/// Only the parameters `text` refers to, so that a change to another one
/// does not ask for a new approval.
fn used(parameters: &[(String, String)], text: &str) -> Vec<(String, String)> {
    parameters
        .iter()
        .filter(|(k, _)| text.contains(&format!("${{{k}}}")))
        .cloned()
        .collect()
}

fn pipeline(def: &PipelineDef, env: &Env, out: &mut String) {
    let mut d = def.clone();
    d.name.clear();
    d.description = None;
    d.tags.clear();
    d.accept_findings.clear();
    d.layout = Default::default();
    d.canvas_notes.clear();
    d.setting_notes.clear();
    d.source_comments.clear();
    let mut children = String::new();
    for s in &def.steps {
        if let StepKind::RunEach(r) = &s.kind
            && r.file_column.is_none()
        {
            file(env, &r.file, &r.values, &mut children);
        }
    }
    for f in &def.function_files {
        let text = env.text(f).and_then(|f| {
            let path = definition::resolve_path(&f, &env.base);
            crate::user_functions::read_file(&path).ok()
        });
        let text = text.map(|list| {
            let mut out = String::new();
            definition::write_functions(&mut out, &[], &list);
            out
        });
        add(&mut children, f, text.as_deref());
    }
    d.parameters.clear();
    let text = d.to_toml() + &children;
    d.parameters = used(&def.parameters, &text);
    out.push_str(&d.to_toml());
    out.push_str(&children);
}

/// The files an action runs, as far as their names are known.
fn action_files(kind: &ActionKind, env: &Env, out: &mut String) {
    match kind {
        ActionKind::Pipeline {
            file: f, params, ..
        }
        | ActionKind::Workflow {
            file: f, params, ..
        }
        | ActionKind::PipelineEachRow {
            file: f, params, ..
        } => file(env, f, params, out),
        ActionKind::Repeat(r) => file(env, &r.file, &r.params, out),
        ActionKind::Sql { file: Some(f), .. } => {
            let text = env
                .text(f)
                .map(|f| definition::resolve_path(&f, &env.base))
                .and_then(|p| std::fs::read_to_string(p).ok());
            add(out, f, text.map(|t| t.replace("\r\n", "\n")).as_deref());
        }
        _ => {}
    }
}

/// A child pipeline or workflow, with the files it runs itself.
fn file(env: &Env, name: &str, params: &[(String, String)], out: &mut String) {
    match effects::child(env, name, params) {
        Some((Child::Pipeline(def), inner, _)) => {
            add(out, name, Some(""));
            pipeline(&def, &inner, out);
        }
        Some((Child::Workflow(def), mut inner, _)) => {
            add(out, name, Some(""));
            effects::note_changing(&def, &mut inner);
            let mut part = bare(&def);
            for a in &mut part.actions {
                a.note = None;
            }
            let mut children = String::new();
            if inner.depth < MAX_DEPTH {
                for a in &def.actions {
                    action_files(&a.kind, &inner, &mut children);
                }
            }
            write_workflow(part, &def.parameters, &children, out);
        }
        None => add(out, name, None),
    }
}

fn add(out: &mut String, name: &str, text: Option<&str>) {
    out.push_str("\n# file ");
    out.push_str(name);
    match text {
        Some(t) => {
            out.push('\n');
            out.push_str(t);
        }
        None => out.push_str(" (not read)\n"),
    }
}
