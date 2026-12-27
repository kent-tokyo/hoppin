//! `hoppin hop import` for workflows: converts a Hop workflow (`.hwf`) to
//! a Hoppin workflow definition ([`WorkflowDef`]).
//!
//! Pipelines and workflows that it runs are referred to by the name the
//! importer gives them (`<name>.hoppin.toml` next to the Hop file); the
//! CLI imports them too. Settings that Hoppin does not carry over are
//! listed as notes, never dropped silently.

use std::path::{Path, PathBuf};

use hoppin_engine::workflow::{
    ActionDef, ActionKind, ChildWait, Compare, IfExists, SftpAction, When, WorkflowDef, WorkflowHop,
};

use crate::import::{DbCtx, environment_values, parameters, project_values};
use crate::model::{Condition, HopFile, Kind, Step};
use crate::project::Project;
use crate::xml::Element;

mod action;
use action::action;
pub(crate) use action::sftp_server;

pub(crate) const ASYNC_CHILD_NOTE: &str = "Hop starts this child without waiting; verify background side effects, result propagation and host-process lifetime";
pub(crate) const CHILD_TIMEOUT_NOTE: &str = "child timeout cancellation is cooperative in Hoppin; verify partial result propagation and external side effects";

/// The result of a workflow import.
#[derive(Debug, Clone)]
pub struct ImportedWorkflow {
    pub definition: WorkflowDef,
    /// Settings that were not carried over or that behave differently.
    pub notes: Vec<String>,
    /// The `.hpl` and `.hwf` files the workflow runs, with the parameter
    /// defaults filled in (relative to the workflow's folder unless
    /// absolute). Files whose names still hold a variable are left out
    /// and named in the notes.
    pub runs: Vec<PathBuf>,
}

/// The name an imported file gets: `sales.hpl` → `sales.hoppin.toml`.
pub fn imported_name(file: &str) -> String {
    for ext in [".hpl", ".hwf", ".ktr", ".kjb"] {
        if let Some(stem) = file.strip_suffix(ext) {
            return format!("{stem}.hoppin.toml");
        }
    }
    file.to_string()
}

/// Imports the workflow at `path`.
pub fn import_workflow(path: &Path, env_files: &[PathBuf]) -> Result<ImportedWorkflow, String> {
    let file = HopFile::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut project = Project::find(path);
    let mut env_vars = Vec::new();
    for f in env_files {
        env_vars.extend(environment_values(f)?);
        project.add_environment_file(f)?;
    }
    let folder = hoppin_core::paths::canonicalize(path)
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_default();
    convert(&file, &project, &folder, &env_vars)
}

/// Converts a parsed workflow. `folder`: the `.hwf` file's folder.
pub fn convert(
    file: &HopFile,
    project: &Project,
    folder: &Path,
    env_values: &[(String, String)],
) -> Result<ImportedWorkflow, String> {
    if file.kind != Kind::Workflow {
        return Err("not a workflow; import pipelines with the same command".into());
    }
    let mut notes = check_hop_overlaps(file)?;
    validate_workflow_graph(file)?;
    let mut problems = Vec::new();
    let mut db = DbCtx {
        formats: Default::default(),
        project,
        folder,
        connection_variables: env_values
            .iter()
            .chain(&project_values(project))
            .cloned()
            .collect(),
        urls: Vec::new(),
        fed: Default::default(),
        once_triggers: Default::default(),
        incoming: Default::default(),
        integer_fields: Default::default(),
        typed_fields: Default::default(),
        declared: Default::default(),
        mapping_paths: Vec::new(),
    };
    let starts: Vec<&str> = file
        .steps
        .iter()
        .filter(|s| s.type_id == "SPECIAL")
        .map(|s| s.name.as_str())
        .collect();
    let mut actions = Vec::new();
    let mut layout = Vec::new();
    // Hop actions that became several (one per source folder).
    let mut split: Vec<(String, Vec<String>)> = Vec::new();
    for s in &file.steps {
        if s.type_id == "SPECIAL" {
            if let Some(description) = s
                .element
                .raw_text_of("description")
                .filter(|text| !text.trim().is_empty())
            {
                notes.push(format!(
                    "{}: the Hop start action description is not carried over: {description}",
                    s.name
                ));
            }
            continue;
        }
        // In a draft, a placeholder stands for what cannot be converted.
        let mut unconverted = None;
        let converted = action(s, &mut notes, &mut db).or_else(|e| {
            if !file.draft {
                return Err(e);
            }
            notes.push(format!("{} ({}): not converted: {e}", s.name, s.type_id));
            unconverted = Some(format!("{}{e}", crate::draft::UNCONVERTED));
            Ok(vec![ActionKind::Success])
        });
        match converted {
            Ok(kinds) => {
                let n = kinds.len();
                let mut names = Vec::new();
                for (i, kind) in kinds.into_iter().enumerate() {
                    let name = if i == 0 {
                        s.name.clone()
                    } else {
                        format!("{} ({})", s.name, i + 1)
                    };
                    if i > 0 && file.steps.iter().any(|step| step.name == name) {
                        return Err(format!(
                            "{}: generated action name {name:?} conflicts with an existing Hop action",
                            s.name
                        ));
                    }
                    if actions.iter().any(|action: &ActionDef| action.name == name) {
                        return Err(format!(
                            "{}: generated action name {name:?} conflicts with another generated action",
                            s.name
                        ));
                    }
                    names.push(name.clone());
                    actions.push(ActionDef {
                        name,
                        kind,
                        note: if unconverted.is_some() {
                            unconverted.clone()
                        } else if i == 0 {
                            s.element
                                .raw_text_of("description")
                                .filter(|text| !text.trim().is_empty())
                                .map(str::to_string)
                        } else {
                            None
                        },
                        retries: 0,
                        retry_wait: 0,
                        parallel: i + 1 == n && yes(&s.element, "parallel"),
                    });
                }
                let position = |key| {
                    s.element
                        .text_of(key)
                        .and_then(|value| value.parse::<i64>().ok())
                };
                if let (Some(x), Some(y)) = (position("xloc"), position("yloc"))
                    && let (Some(x), Some(y)) = (x.checked_mul(2), y.checked_mul(3).map(|n| n / 2))
                {
                    for (index, name) in names.iter().enumerate() {
                        if let Some(x) = i64::try_from(index)
                            .ok()
                            .and_then(|i| i.checked_mul(256))
                            .and_then(|offset| x.checked_add(offset))
                        {
                            layout.push((name.clone(), (x, y)));
                        }
                    }
                }
                if n > 1 {
                    notes.push(format!(
                        "{}: one action per source ({}), run one after the other",
                        s.name,
                        names.join(", ")
                    ));
                    split.push((s.name.clone(), names));
                }
            }
            Err(e) => problems.push(format!("{} ({}): {e}", s.name, s.type_id)),
        }
    }
    if !problems.is_empty() {
        return Err(format!(
            "cannot import yet:\n  {}\nRun `hoppin hop analyze` on the file for what each part needs.",
            problems.join("\n  ")
        ));
    }
    let mut hops = workflow_hops(file, &starts, &actions, &split);
    keep_reached(file, &starts, &mut actions, &mut hops, &mut notes)?;
    let parameters = workflow_parameters(
        file, project, folder, env_values, &actions, &db.urls, &mut notes,
    );
    let runs = child_files(&mut actions, project, folder, &parameters, &mut notes);
    Ok(ImportedWorkflow {
        definition: WorkflowDef {
            keep_failures: false,
            accept_findings: Vec::new(),
            name: file.name.clone(),
            description: None,
            tags: Vec::new(),
            parameters,
            actions,
            hops,
            layout,
            canvas_notes: crate::model::import_canvas_notes(file, &mut notes),
            setting_notes: Vec::new(),
            source_comments: crate::model::import_source_comments(
                file, project, folder, &mut notes,
            ),
        },
        notes,
        runs,
    })
}

/// Refuses hops that would run an action twice; returns the notes on
/// several failure hops.
fn check_hop_overlaps(file: &HopFile) -> Result<Vec<String>, String> {
    // Two simultaneously eligible hops into the same action would run it
    // twice. A success and failure hop are mutually exclusive.
    let links: Vec<_> = file
        .hops
        .iter()
        .enumerate()
        .filter(|(_, hop)| hop.enabled)
        .collect();
    let mut groups = std::collections::HashMap::new();
    let mut overlaps = Vec::new();
    for (index, hop) in links {
        let previous: &mut Vec<(usize, &crate::model::Hop)> =
            groups.entry((&hop.from, &hop.to)).or_default();
        for (first_index, first) in previous.iter() {
            if first.condition == hop.condition
                || first.condition == Condition::Always
                || hop.condition == Condition::Always
            {
                overlaps.push((*first_index, index, *first, hop));
            }
        }
        previous.push((index, hop));
    }
    overlaps.sort_by_key(|(first, second, _, _)| (*first, *second));
    let mut conflicts = Vec::new();
    for (first_index, second_index, first, second) in overlaps {
        conflicts.push(format!(
            "hops {} and {} overlap: {:?} -> {:?} ({:?} / {:?}); choose which hop to keep",
            first_index + 1,
            second_index + 1,
            first.from,
            first.to,
            first.condition,
            second.condition
        ));
    }
    let mut notes = Vec::new();
    for step in &file.steps {
        let targets: Vec<_> = file
            .enabled_hops()
            .filter(|hop| hop.from == step.name && hop.condition == Condition::Failure)
            .map(|hop| hop.to.as_str())
            .collect();
        if targets.len() > 1 {
            notes.push(format!(
                "{}: multiple failure hops run in order: {}; check fallback and notification ordering",
                step.name, targets.join(", ")
            ));
        }
    }
    if !conflicts.is_empty() {
        conflicts.extend(notes);
        return Err(format!(
            "ambiguous enabled workflow hops:\n  {}",
            conflicts.join("\n  ")
        ));
    }
    Ok(notes)
}

/// Hops between the actions, leaving out the start action.
fn workflow_hops(
    file: &HopFile,
    starts: &[&str],
    actions: &[ActionDef],
    split: &[(String, Vec<String>)],
) -> Vec<WorkflowHop> {
    let mut hops = Vec::new();
    for h in file.enabled_hops() {
        if starts.contains(&h.from.as_str()) {
            continue;
        }
        if !actions.iter().any(|a| a.name == h.from) || !actions.iter().any(|a| a.name == h.to) {
            continue;
        }
        hops.push(WorkflowHop {
            from: h.from.clone(),
            to: h.to.clone(),
            when: match h.condition {
                Condition::Always => When::Always,
                Condition::Success => When::Success,
                Condition::Failure => When::Failure,
            },
        });
    }
    // A split action: the parts run in turn; its success hops leave from
    // the last part, its failure hops from every part.
    for (orig, parts) in split {
        let last = parts.last().expect("parts").clone();
        let mut out = Vec::new();
        for h in hops.drain(..) {
            if &h.from != orig {
                out.push(h);
                continue;
            }
            match h.when {
                When::Success => out.push(WorkflowHop {
                    from: last.clone(),
                    ..h
                }),
                When::Missing | When::DataFailure => {
                    unreachable!("Hop only imports success, failure and always")
                }
                When::Failure | When::Always => {
                    for (i, p) in parts.iter().enumerate() {
                        let when = if i + 1 == parts.len() {
                            h.when
                        } else {
                            When::Failure
                        };
                        out.push(WorkflowHop {
                            from: p.clone(),
                            to: h.to.clone(),
                            when,
                        });
                    }
                }
            }
        }
        for w in parts.windows(2) {
            out.push(WorkflowHop {
                from: w[0].clone(),
                to: w[1].clone(),
                when: When::Success,
            });
        }
        hops = out;
    }
    hops
}

/// Leaves out what the start action does not reach and puts the first
/// actions first.
fn keep_reached(
    file: &HopFile,
    starts: &[&str],
    actions: &mut Vec<ActionDef>,
    hops: &mut Vec<WorkflowHop>,
    notes: &mut Vec<String>,
) -> Result<(), String> {
    // Reachability must start at SPECIAL. Keeping the destination of an
    // unreachable link could turn it into an unintended entry action.
    let started: Vec<&str> = file
        .enabled_hops()
        .filter(|h| starts.contains(&h.from.as_str()) && h.condition != Condition::Failure)
        .map(|h| h.to.as_str())
        .collect();
    let mut reachable = std::collections::HashSet::new();
    let mut pending: Vec<String> = started.iter().map(|name| (*name).into()).collect();
    while let Some(name) = pending.pop() {
        if reachable.insert(name.clone()) {
            pending.extend(
                hops.iter()
                    .filter(|hop| hop.from == name)
                    .map(|hop| hop.to.clone()),
            );
        }
    }
    actions.retain(|a| {
        let keep = reachable.contains(&a.name);
        if !keep {
            notes.push(format!(
                "{}: not reached from the start action; left out",
                a.name
            ));
        }
        keep
    });
    hops.retain(|hop| reachable.contains(&hop.from) && reachable.contains(&hop.to));
    if let Some(name) = started
        .iter()
        .find(|name| hops.iter().any(|hop| hop.to == **name))
    {
        return Err(format!(
            "start target {name:?} also has an incoming hop; branching would change when it first runs"
        ));
    }
    if actions.is_empty() {
        return Err("no action is reached from the start action".into());
    }
    // Starts first, in the order Hop's start action lists them.
    actions.sort_by_key(|a| {
        started
            .iter()
            .position(|s| *s == a.name)
            .unwrap_or(usize::MAX)
    });
    Ok(())
}

/// The parameters written to the file; passwords are left out.
fn workflow_parameters(
    file: &HopFile,
    project: &Project,
    folder: &Path,
    env_values: &[(String, String)],
    actions: &[ActionDef],
    urls: &[(String, String)],
    notes: &mut Vec<String>,
) -> Vec<(String, String)> {
    let config = project_values(project);
    let mut parameter_file = file.clone();
    let mut password_variables = std::collections::BTreeSet::new();
    for action in actions {
        if let ActionKind::SftpGet(spec) | ActionKind::SftpPut(spec) = &action.kind
            && let Some(step) = parameter_file.steps.first_mut()
        {
            for value in [
                &spec.host,
                &spec.port,
                &spec.user,
                &spec.remote,
                &spec.local,
                &spec.pattern,
            ] {
                crate::model::variables_in(value, &mut step.variables);
            }
            if let Some(password) = &spec.password {
                crate::model::variables_in(password, &mut step.variables);
                crate::model::variables_in(password, &mut password_variables);
            }
        }
    }
    let mut parameters = parameters(
        &parameter_file,
        project,
        folder,
        &config,
        env_values,
        urls,
        notes,
    );
    // Password variables and secret-looking parameter defaults must not be
    // written, even when their names do not identify the SFTP connection.
    if actions
        .iter()
        .any(|action| matches!(action.kind, ActionKind::SftpGet(_) | ActionKind::SftpPut(_)))
    {
        parameters.retain(|(key, _)| {
            let secret = password_variables.contains(key) || crate::import::is_secret(key);
            if secret {
                notes.push(format!(
                    "{key} is not written to the file; supply it through the environment"
                ));
            }
            !secret
        });
    }
    parameters
}

/// Points the actions that run other definitions at their imported names and
/// returns the files to import with this one.
fn child_files(
    actions: &mut [ActionDef],
    project: &Project,
    folder: &Path,
    parameters: &[(String, String)],
    notes: &mut Vec<String>,
) -> Vec<PathBuf> {
    let here = |s: &str| {
        let mut s = s.to_string();
        for v in [
            "${Internal.Entry.Current.Folder}",
            "${Internal.Workflow.Filename.Directory}",
        ] {
            s = s.replace(&format!("{v}/"), "").replace(v, ".");
        }
        // Java's temporary folder: the system's, as `${HOPPIN_TEMP}`.
        s.replace("${java.io.tmpdir}", "${HOPPIN_TEMP}")
    };
    let mut runs = Vec::new();
    for a in actions {
        each_text(&mut a.kind, &here);
        let f = match &mut a.kind {
            ActionKind::Pipeline { file: f, .. }
            | ActionKind::PipelineEachRow { file: f, .. }
            | ActionKind::Workflow { file: f, .. } => Some(f),
            ActionKind::Repeat(r) => Some(&mut r.file),
            _ => None,
        };
        if let Some(f) = f {
            match resolve(f, parameters, folder) {
                Some(p) => {
                    let p = if Path::new(&p).is_absolute() {
                        PathBuf::from(p)
                    } else {
                        folder.join(p)
                    };
                    if !runs.contains(&p) {
                        runs.push(p);
                    }
                }
                None => notes.push(format!(
                    "{}: {f} names a variable without a default; import it with `hoppin hop import` yourself",
                    a.name
                )),
            }
            *f = imported_name(f);
        }
        if let ActionKind::RunTests { files } = &mut a.kind {
            for f in files.iter_mut() {
                let json = project
                    .metadata_folder
                    .join("unit-test")
                    .join(format!("{f}.json"));
                *f = crate::import_test::relative(
                    folder,
                    &crate::import_test::test_file_name(&json),
                )
                .to_string_lossy()
                .replace('\\', "/");
                if !runs.contains(&json) {
                    runs.push(json);
                }
            }
        }
    }
    runs
}

/// Do not produce a runnable graph after silently dropping malformed hops or
/// treating a scheduling/dummy SPECIAL action as a single start.
fn validate_workflow_graph(file: &HopFile) -> Result<(), String> {
    let mut problems = Vec::new();
    let mut names = std::collections::HashSet::new();
    for step in &file.steps {
        if step.name.trim().is_empty() {
            problems.push("an action has an empty name".to_string());
        } else if !names.insert(step.name.as_str()) {
            problems.push(format!("duplicate action name {:?}", step.name));
        }
    }
    let starts: Vec<_> = file
        .steps
        .iter()
        .filter(|step| step.type_id == "SPECIAL")
        .collect();
    if starts.len() != 1 {
        problems.push(format!(
            "expected exactly one SPECIAL start action, found {}",
            starts.len()
        ));
    }
    for start in &starts {
        // Hop's Start action is a start whatever its `start` tag says; only
        // a legacy dummy entry is not one.
        if start.element.text_of("dummy").is_some_and(|value| {
            matches!(
                value.trim().to_ascii_uppercase().as_str(),
                "Y" | "T" | "TRUE" | "1"
            )
        }) {
            problems.push(format!(
                "SPECIAL action {:?} is not a start action",
                start.name
            ));
        }
        if start.element.text_of("repeat").is_some_and(|value| {
            !matches!(
                value.trim().to_ascii_uppercase().as_str(),
                "N" | "F" | "FALSE" | "0" | ""
            )
        }) {
            problems.push(format!(
                "start action {:?} has a repeating schedule; Hoppin cannot preserve it",
                start.name
            ));
        }
    }
    for (index, hop) in file.hops.iter().enumerate().filter(|(_, hop)| hop.enabled) {
        let number = index + 1;
        if hop.from.trim().is_empty() {
            problems.push(format!("hop {number} has an empty source"));
        } else if !names.contains(hop.from.as_str()) {
            problems.push(format!("hop {number} has unknown source {:?}", hop.from));
        }
        if hop.to.trim().is_empty() {
            problems.push(format!("hop {number} has an empty destination"));
        } else if !names.contains(hop.to.as_str()) {
            problems.push(format!("hop {number} has unknown destination {:?}", hop.to));
        }
        if !hop.from.is_empty() && hop.from == hop.to {
            problems.push(format!(
                "hop {number} connects action {:?} to itself",
                hop.from
            ));
        }
        if starts.iter().any(|start| start.name == hop.to) {
            problems.push(format!("hop {number} enters start action {:?}", hop.to));
        }
        if starts.iter().any(|start| start.name == hop.from) && hop.condition == Condition::Failure
        {
            problems.push(format!("hop {number} leaves start action {:?} on failure; this condition cannot be preserved", hop.from));
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "invalid workflow graph:\n  {}",
            problems.join("\n  ")
        ))
    }
}

fn yes(e: &Element, name: &str) -> bool {
    // Some actions write `T` / `F`.
    matches!(e.text_of(name), Some("Y" | "y" | "T" | "true"))
}

fn text(e: &Element, name: &str) -> String {
    e.text_of(name).unwrap_or_default().to_string()
}

fn required(e: &Element, name: &str) -> Result<String, String> {
    e.text_of(name)
        .map(str::to_string)
        .ok_or_else(|| format!("<{name}> is empty"))
}

/// A simple regular expression (`.*`, `.`, `\.`, `^`, `$`) as a wildcard.
pub fn regex_to_glob(r: &str) -> Option<String> {
    let r = r.strip_prefix('^').unwrap_or(r);
    let r = r.strip_suffix('$').unwrap_or(r);
    let mut out = String::new();
    let mut it = r.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '.' => match it.peek() {
                Some('*') => {
                    it.next();
                    out.push('*');
                }
                Some('+') => {
                    it.next();
                    out.push_str("?*");
                }
                _ => out.push('?'),
            },
            '\\' => match it.next()? {
                c @ ('.' | '-' | '_' | '$' | '(' | ')' | '[' | ']' | '+') => out.push(c),
                _ => return None,
            },
            '*' | '+' | '?' | '[' | ']' | '(' | ')' | '{' | '}' | '|' | '^' | '$' => {
                return None;
            }
            c => out.push(c),
        }
    }
    Some(out)
}

/// `file` with `${NAME}` replaced from the parameter defaults, if every
/// variable has a non-empty one.
/// A file name with its variables filled in; `${HOPPIN_DIR}` is the
/// workflow's own folder.
fn resolve(file: &str, params: &[(String, String)], folder: &Path) -> Option<String> {
    let mut s = file.to_string();
    for _ in 0..8 {
        if !s.contains("${") {
            return Some(s);
        }
        s = hoppin_engine::definition::substitute(&s, &|n| {
            params
                .iter()
                .find(|(k, v)| k == n && !v.is_empty())
                .map(|(_, v)| v.clone())
                .or_else(|| (n == "HOPPIN_DIR").then(|| folder.to_string_lossy().into_owned()))
        })
        .ok()?;
    }
    None
}

fn each_text(k: &mut ActionKind, f: &dyn Fn(&str) -> String) {
    let g = |s: &mut String| *s = f(s);
    match k {
        ActionKind::Pipeline {
            file, params, wait, ..
        }
        | ActionKind::Workflow { file, params, wait } => {
            g(file);
            if let ChildWait::Timeout(value) = wait {
                g(value);
            }
            for (_, v) in params {
                g(v);
            }
        }
        ActionKind::PipelineEachRow { file, params, .. } => {
            g(file);
            for (_, v) in params {
                g(v);
            }
        }
        ActionKind::PublishS3 { file, to, .. } => {
            g(file);
            g(to);
        }
        ActionKind::Sql { sql, file, .. } => {
            g(sql);
            if let Some(f) = file {
                g(f);
            }
        }
        ActionKind::SftpGet(spec) | ActionKind::SftpPut(spec) => {
            for value in [
                &mut spec.host,
                &mut spec.port,
                &mut spec.user,
                &mut spec.remote,
                &mut spec.local,
                &mut spec.pattern,
            ] {
                g(value);
            }
            if let Some(password) = &mut spec.password {
                g(password);
            }
        }
        ActionKind::SnowflakeWarehouse {
            warehouse, size, ..
        } => {
            g(warehouse);
            if let Some(size) = size {
                g(size);
            }
        }
        ActionKind::FileExists { file, .. } | ActionKind::SnowflakeReplaceStaged { file, .. } => {
            g(file)
        }
        ActionKind::FileFresh { file, max_age, .. } => {
            g(file);
            g(max_age);
        }
        ActionKind::FileMetrics {
            source,
            regex,
            value,
            ..
        } => {
            g(source);
            if let Some(pattern) = regex {
                g(pattern);
            }
            g(value);
        }
        ActionKind::FolderEmpty { folder, regex, .. } => {
            g(folder);
            if let Some(pattern) = regex {
                g(pattern);
            }
        }
        ActionKind::CopyFiles { files, to, .. } | ActionKind::MoveFiles { files, to, .. } => {
            g(files);
            g(to);
        }
        ActionKind::DeleteFiles { files, .. } => g(files),
        ActionKind::CreateFolder { folder } => g(folder),
        ActionKind::Log { text } => g(text),
        ActionKind::Notify { url, text } => {
            g(url);
            g(text);
        }
        ActionKind::Fail { message: Some(m) } => g(m),
        ActionKind::DeleteFolder { folder } => g(folder),
        ActionKind::CompareFiles { file, other } => {
            g(file);
            g(other);
        }
        ActionKind::CreateFile { file, .. } => g(file),
        ActionKind::WriteFile { file, text, .. } => {
            g(file);
            g(text);
        }
        ActionKind::Repeat(r) => {
            g(&mut r.file);
            for (_, v) in &mut r.params {
                g(v);
            }
            if let Some(v) = &mut r.until_value {
                g(v);
            }
        }
        ActionKind::Download(d) => {
            g(&mut d.url);
            g(&mut d.file);
            for (_, v) in &mut d.headers {
                g(v);
            }
            if let Some(p) = &mut d.proxy {
                g(p);
            }
        }
        ActionKind::CheckSite(c) => c.urls.iter_mut().for_each(g),
        ActionKind::SetVariables { values } => {
            for (_, v) in values {
                g(v);
            }
        }
        ActionKind::Check { value, to, .. } => {
            g(value);
            if let Some(t) = to {
                g(t);
            }
        }
        ActionKind::RowCount { table, query, .. } => {
            for t in [table, query].into_iter().flatten() {
                g(t);
            }
        }
        ActionKind::Shell {
            command,
            program,
            arguments,
            folder,
            timeout,
            encoding: _,
        } => {
            g(command);
            if let Some(program) = program {
                g(program);
            }
            for argument in arguments {
                g(argument);
            }
            for t in [folder, timeout].into_iter().flatten() {
                g(t);
            }
        }
        ActionKind::CheckSystem(c) => c.texts_mut().for_each(g),
        ActionKind::CheckTable(c) => c.texts_mut().for_each(g),
        ActionKind::CheckDb { .. } | ActionKind::RunTests { .. } => {}
        ActionKind::Wait { .. }
        | ActionKind::Success
        | ActionKind::Join
        | ActionKind::EndRepeat
        | ActionKind::Fail { message: None } => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_malformed_workflow_graphs_before_conversion() {
        let start = "<action><name>Start</name><type>SPECIAL</type><start>Y</start></action>";
        let end = "<action><name>end</name><type>SUCCESS</type></action>";
        let hop = "<hop><from>Start</from><to>end</to><enabled>Y</enabled><unconditional>Y</unconditional></hop>";
        let xml = |actions: &str, hops: &str| {
            format!(
                "<workflow><name>w</name><actions>{actions}</actions><hops>{hops}</hops></workflow>"
            )
        };
        let convert_xml = |xml: String| {
            let file = HopFile::parse(xml.as_bytes())?;
            let folder = std::env::temp_dir();
            convert(&file, &Project::find(&folder), &folder, &[]).map(|_| ())
        };
        assert!(convert_xml(xml(&format!("{start}{end}"), hop)).is_ok());
        let cases = [
            (xml(end, ""), "exactly one SPECIAL"),
            (
                xml(&format!("{start}{start}{end}"), hop),
                "duplicate action name",
            ),
            (
                xml(
                    &format!("{start}<action><name>Other</name><type>SPECIAL</type></action>{end}"),
                    hop,
                ),
                "exactly one SPECIAL",
            ),
            (
                xml(
                    &format!(
                        "{}{end}",
                        start.replace("<start>Y</start>", "<start>N</start><dummy>Y</dummy>")
                    ),
                    hop,
                ),
                "not a start action",
            ),
            (
                xml(
                    &format!(
                        "{}{end}",
                        start.replace("<start>Y</start>", "<start>Y</start><repeat>Y</repeat>")
                    ),
                    hop,
                ),
                "repeating schedule",
            ),
            (
                xml(
                    &format!("{start}{end}"),
                    "<hop><from>ghost</from><to>end</to></hop>",
                ),
                "unknown source",
            ),
            (
                xml(
                    &format!("{start}{end}"),
                    "<hop><from>Start</from><to>ghost</to></hop>",
                ),
                "unknown destination",
            ),
            (
                xml(
                    &format!("{start}{end}"),
                    "<hop><from>end</from><to>Start</to></hop>",
                ),
                "enters start action",
            ),
            (
                xml(
                    &format!("{start}{end}"),
                    "<hop><from>Start</from><to>end</to><evaluation>N</evaluation></hop>",
                ),
                "leaves start action",
            ),
            (
                xml(
                    &format!("{start}{end}"),
                    "<hop><from>end</from><to>end</to></hop>",
                ),
                "to itself",
            ),
            (
                xml(
                    &format!("{start}<action><type>SUCCESS</type></action>{end}"),
                    hop,
                ),
                "has no name",
            ),
            (
                xml(&format!("{start}{end}"), "<hop><from>Start</from></hop>"),
                "has no to",
            ),
            (
                xml(&format!("{start}{end}"), "<hop><to>end</to></hop>"),
                "has no from",
            ),
            (
                xml(
                    &format!("{start}{end}"),
                    "<hop><from>Start</from><to>end</to><enabled>maybe</enabled></hop>",
                ),
                "unsupported enabled value",
            ),
            (
                xml(
                    &format!("{start}{end}"),
                    "<hop><from>Start</from><to>end</to><enabled/></hop>",
                ),
                "unsupported enabled value",
            ),
            (
                xml(
                    &format!("{start}{end}"),
                    "<hop><from>Start</from><to>end</to><evaluation>maybe</evaluation></hop>",
                ),
                "unsupported evaluation value",
            ),
            (
                xml(
                    &format!("{start}{end}"),
                    "<hop><from>Start</from><to>end</to><unconditional>maybe</unconditional></hop>",
                ),
                "unsupported unconditional value",
            ),
        ];
        for (xml, expected) in cases {
            let error = convert_xml(xml).unwrap_err();
            assert!(error.contains(expected), "expected {expected:?}: {error}");
        }
        let multiple = xml(
            &format!("{start}{end}"),
            "<hop><from>missing-a</from><to>missing-b</to></hop><hop><from>end</from><to>missing-c</to></hop>",
        );
        let error = convert_xml(multiple).unwrap_err();
        for expected in [
            "hop 1 has unknown source",
            "hop 1 has unknown destination",
            "hop 2 has unknown destination",
        ] {
            assert!(error.contains(expected), "{error}");
        }
        let disabled =
            format!("{hop}<hop><from>ghost</from><to>other</to><enabled>N</enabled></hop>");
        assert!(convert_xml(xml(&format!("{start}{end}"), &disabled)).is_ok());
    }

    #[test]
    fn rejects_collisions_with_generated_split_action_names() {
        let xml = r#"<workflow><name>w</name><actions>
        <action><name>Start</name><type>SPECIAL</type></action>
        <action><name>check</name><type>FILES_EXIST</type><fields><field><name>a</name></field><field><name>b</name></field></fields></action>
        <action><name>check (2)</name><type>SUCCESS</type></action>
        </actions><hops><hop><from>Start</from><to>check</to><unconditional>Y</unconditional></hop></hops></workflow>"#;
        let file = HopFile::parse(xml.as_bytes()).unwrap();
        let folder = std::env::temp_dir();
        let error = convert(&file, &Project::find(&folder), &folder, &[]).unwrap_err();
        assert!(
            error.contains("generated action name") && error.contains("check (2)"),
            "{error}"
        );
    }

    #[test]
    fn overlapping_hops_keep_original_pair_order() {
        let xml = r#"<workflow><name>w</name><actions>
          <action><name>a</name><type>SUCCESS</type></action>
          <action><name>b</name><type>SUCCESS</type></action>
          <action><name>x</name><type>SUCCESS</type></action>
          <action><name>y</name><type>SUCCESS</type></action></actions><hops>
          <hop><from>a</from><to>b</to><enabled>Y</enabled><evaluation>Y</evaluation></hop>
          <hop><from>x</from><to>y</to><enabled>Y</enabled><evaluation>N</evaluation></hop>
          <hop><from>x</from><to>y</to><enabled>Y</enabled><evaluation>N</evaluation></hop>
          <hop><from>a</from><to>b</to><enabled>Y</enabled><evaluation>Y</evaluation></hop>
          <hop><from>a</from><to>b</to><enabled>Y</enabled><unconditional>Y</unconditional></hop>
          </hops></workflow>"#;
        let file = HopFile::parse(xml.as_bytes()).unwrap();
        let folder = std::env::temp_dir();
        let error = convert(&file, &Project::find(&folder), &folder, &[]).unwrap_err();
        let pairs: Vec<_> = error
            .lines()
            .filter(|line| line.contains("overlap"))
            .collect();
        assert_eq!(pairs.len(), 4, "{error}");
        for (line, expected) in pairs
            .iter()
            .zip(["1 and 4", "1 and 5", "2 and 3", "4 and 5"])
        {
            assert!(line.contains(expected), "{error}");
        }
    }

    #[test]
    fn wildcards_from_regexes() {
        assert_eq!(regex_to_glob(".*\\.csv").as_deref(), Some("*.csv"));
        assert_eq!(
            regex_to_glob("^売上_.*\\.xlsx$").as_deref(),
            Some("売上_*.xlsx")
        );
        assert_eq!(regex_to_glob("a.b").as_deref(), Some("a?b"));
        assert_eq!(regex_to_glob("(a|b)\\.csv"), None);
        assert_eq!(
            imported_name("${PROJECT_HOME}/x.hpl"),
            "${PROJECT_HOME}/x.hoppin.toml"
        );
    }
}

#[cfg(test)]
mod import_tests {
    use super::*;

    #[test]
    fn reports_failure_fanout_even_when_hops_overlap() {
        let xml = r#"<workflow><name>w</name><actions>
          <action><name>input</name><type>PIPELINE</type></action>
          <action><name>fallback</name><type>PIPELINE</type></action>
          <action><name>notify</name><type>PIPELINE</type></action>
          </actions><hops>
          <hop><from>input</from><to>fallback</to><enabled>Y</enabled><evaluation>Y</evaluation></hop>
          <hop><from>input</from><to>fallback</to><enabled>Y</enabled><evaluation>Y</evaluation></hop>
          <hop><from>input</from><to>fallback</to><enabled>Y</enabled><evaluation>N</evaluation></hop>
          <hop><from>input</from><to>notify</to><enabled>Y</enabled><evaluation>N</evaluation></hop>
          </hops></workflow>"#;
        let file = HopFile::parse(xml.as_bytes()).unwrap();
        let folder = std::env::temp_dir();
        let err = convert(&file, &Project::find(&folder), &folder, &[]).unwrap_err();
        assert!(err.contains("hops 1 and 2 overlap"));
        assert!(err.contains("multiple failure hops"));
        assert!(err.contains("fallback, notify"));
    }

    const HWF: &str = r#"<workflow><name>w</name>
<actions>
<action><name>Start</name><type>SPECIAL</type></action>
<action><name>copy</name><type>COPY_FILES</type>
<overwrite_files>N</overwrite_files><include_subfolders>Y</include_subfolders>
<fields>
<field><source_filefolder>in/a</source_filefolder><destination_filefolder>out/a</destination_filefolder><wildcard>.*\.csv</wildcard></field>
<field><source_filefolder>in/b</source_filefolder><destination_filefolder>out/b</destination_filefolder></field>
</fields></action>
<action><name>move</name><type>MOVE_FILES</type><if_file_exists>unique_name</if_file_exists>
<fields><field><source_filefolder>out/a/x.csv</source_filefolder><destination_filefolder>done/x.csv</destination_filefolder></field></fields>
<destination_is_a_file>Y</destination_is_a_file></action>
<action><name>ng</name><type>ABORT</type></action>
</actions>
<hops>
<hop><from>Start</from><to>copy</to><enabled>Y</enabled><unconditional>Y</unconditional></hop>
<hop><from>copy</from><to>move</to><enabled>Y</enabled><evaluation>Y</evaluation></hop>
<hop><from>copy</from><to>ng</to><enabled>Y</enabled><evaluation>N</evaluation></hop>
</hops></workflow>"#;

    #[test]
    #[ignore = "requires isolated local SFTP server configured through HOPPIN_SFTP_TEST_* variables"]
    fn imported_sftp_workflow_roundtrip() {
        let root = std::path::PathBuf::from(std::env::var_os("HOPPIN_SFTP_TEST_DIR").unwrap());
        let port = std::env::var("HOPPIN_SFTP_TEST_PORT").unwrap();
        let user = std::env::var("HOPPIN_SFTP_TEST_USER").unwrap();
        let upload = root.join("hop-upload");
        let download = root.join("hop-download");
        let remote = root.join("hop-remote");
        std::fs::create_dir_all(&upload).unwrap();
        std::fs::write(upload.join("sales.csv"), "Tokyo,12\n").unwrap();
        let path = root.join("sftp.hwf");
        let xml = format!(
            r#"<workflow><name>transfer</name><actions>
<action><name>Start</name><type>SPECIAL</type></action>
<action><name>send</name><type>SFTPPUT</type><servername>127.0.0.1</servername><serverport>{port}</serverport><username>{user}</username><sftpdirectory>{remote}</sftpdirectory><localdirectory>{upload}</localdirectory><wildcard>.*[.]csv</wildcard><createRemoteFolder>Y</createRemoteFolder><successWhenNoFile>N</successWhenNoFile><preserveTargetFileTimestamp>Y</preserveTargetFileTimestamp></action>
<action><name>receive</name><type>SFTP</type><servername>127.0.0.1</servername><serverport>{port}</serverport><username>{user}</username><sftpdirectory>{remote}</sftpdirectory><targetdirectory>{download}</targetdirectory><wildcard>.*[.]csv</wildcard><createtargetfolder>Y</createtargetfolder><preserveTargetFileTimestamp>Y</preserveTargetFileTimestamp></action>
</actions><hops><hop><from>Start</from><to>send</to><enabled>Y</enabled><unconditional>Y</unconditional></hop><hop><from>send</from><to>receive</to><enabled>Y</enabled><evaluation>Y</evaluation></hop></hops></workflow>"#,
            remote = remote.display(),
            upload = upload.display(),
            download = download.display()
        );
        std::fs::write(&path, xml).unwrap();
        let imported = import_workflow(&path, &[]).unwrap();
        let workflow = hoppin_engine::workflow::parse(&imported.definition.to_toml()).unwrap();
        let result = hoppin_engine::workflow::run(
            &workflow,
            &hoppin_engine::runner::RunOptions {
                base_dir: root,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(result.ok, "{:?}", result.actions);
        assert_eq!(
            std::fs::read_to_string(download.join("sales.csv")).unwrap(),
            "Tokyo,12\n"
        );
    }

    #[test]
    #[ignore = "requires HOPPIN_HOP_SFTP pointing to the pinned Hop SFTP project"]
    fn imports_official_sftp_connection_actions() {
        let project = std::path::PathBuf::from(std::env::var_os("HOPPIN_HOP_SFTP").unwrap());
        let result = import_workflow(
            &project.join("main-004-sftp-actions-with-connection.hwf"),
            &[],
        )
        .unwrap();
        assert!(
            result
                .definition
                .actions
                .iter()
                .any(|a| matches!(a.kind, ActionKind::SftpPut(_)))
        );
        assert!(
            result
                .definition
                .actions
                .iter()
                .any(|a| matches!(a.kind, ActionKind::SftpGet(_)))
        );
        assert_eq!(
            hoppin_engine::workflow::parse(&result.definition.to_toml()).unwrap(),
            result.definition
        );
    }

    #[test]
    fn imports_sftp_metadata_without_persisting_passwords() {
        let dir = std::env::temp_dir().join(format!("hoppin-sftp-import-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("metadata/sftp-connection")).unwrap();
        std::fs::write(dir.join("project-config.json"), r#"{"config":{"variables":[{"name":"AUTH","value":"do-not-write-this"},{"name":"SFTP_HOST","value":"127.0.0.1"}]}}"#).unwrap();
        std::fs::write(dir.join("metadata/sftp-connection/example.json"), r#"{"serverName":"${SFTP_HOST}","serverPort":"22","username":"user","password":"${AUTH}","compression":"none","strictHostKeyChecking":"no"}"#).unwrap();
        let path = dir.join("test.hwf");
        let xml = r#"<workflow><name>sftp</name><parameters><parameter><name>SFTP_PASSWORD</name><default_value>parameter-secret</default_value></parameter></parameters><actions>
<action><name>Start</name><type>SPECIAL</type></action>
<action><name>send</name><type>SFTPPUT</type><connection>example</connection><sftpdirectory>/upload</sftpdirectory><localdirectory>in</localdirectory><wildcard>.*\.csv</wildcard><createRemoteFolder>Y</createRemoteFolder><preserveTargetFileTimestamp>Y</preserveTargetFileTimestamp><successWhenNoFile>N</successWhenNoFile></action>
<action><name>receive</name><type>SFTP</type><connection>example</connection><sftpdirectory>/upload</sftpdirectory><targetdirectory>out</targetdirectory><wildcard>.*\.csv</wildcard><createtargetfolder>Y</createtargetfolder><isaddresult>Y</isaddresult></action>
</actions><hops><hop><from>Start</from><to>send</to><enabled>Y</enabled><unconditional>Y</unconditional></hop><hop><from>send</from><to>receive</to><enabled>Y</enabled><evaluation>Y</evaluation></hop></hops></workflow>"#;
        std::fs::write(&path, xml).unwrap();
        let imported = import_workflow(&path, &[]).unwrap();
        let toml = imported.definition.to_toml();
        assert!(!toml.contains("do-not-write-this"));
        assert!(!toml.contains("parameter-secret"));
        assert!(toml.contains("${AUTH}"));
        assert!(toml.contains("SFTP_HOST = \"127.0.0.1\""));
        assert!(
            imported
                .notes
                .iter()
                .any(|n| n.contains("not added to the workflow result"))
        );
        assert_eq!(
            hoppin_engine::workflow::parse(&toml).unwrap(),
            imported.definition
        );
        let unsafe_xml = xml.replace("<connection>example</connection>", "<servername>host</servername><username>user</username><password>plain-secret</password>");
        std::fs::write(&path, unsafe_xml).unwrap();
        let imported = import_workflow(&path, &[]).unwrap();
        assert!(!imported.definition.to_toml().contains("plain-secret"));
        assert!(
            imported
                .notes
                .iter()
                .any(|n| n.contains("password is not copied"))
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn hop_action_description_survives_split_and_roundtrip() {
        let source = HWF.replace("<action><name>copy</name><type>COPY_FILES</type>", "<action><name>copy</name><type>COPY_FILES</type><description>移動前\n確認 &amp; 記録 </description>");
        let file = HopFile::parse(source.as_bytes()).unwrap();
        let path = Path::new("/tmp/hoppin-description-test/workflow.hwf");
        let imported = convert(&file, &Project::find(path), path.parent().unwrap(), &[]).unwrap();
        let saved = imported.definition.to_toml();
        let reopened = hoppin_engine::workflow::parse(&saved).unwrap();
        assert_eq!(
            reopened
                .actions
                .iter()
                .find(|a| a.name == "copy")
                .unwrap()
                .note
                .as_deref(),
            Some("移動前\n確認 & 記録 ")
        );
        assert!(
            reopened
                .actions
                .iter()
                .find(|a| a.name == "copy (2)")
                .unwrap()
                .note
                .is_none()
        );
    }

    #[test]
    fn a_note_setting_that_is_not_shown_is_reported() {
        let source = HWF.replace("</workflow>", "<notepads><notepad><note>x</note><fontstrikeout>Y</fontstrikeout></notepad></notepads></workflow>");
        let file = HopFile::parse(source.as_bytes()).unwrap();
        let path = std::path::Path::new("/tmp/hoppin-notes-test/workflow.hwf");
        let imported = convert(&file, &Project::find(path), path.parent().unwrap(), &[]).unwrap();
        assert!(imported.notes.iter().any(|n| n.contains("canvas note")));
    }

    #[test]
    fn workflow_import_retains_canvas_notes() {
        let source = HWF.replace("</workflow>", "<notepads><notepad><note>工程\n確認</note><xloc>7</xloc><heigth>33</heigth><fontitalic>Y</fontitalic></notepad></notepads></workflow>");
        let file = HopFile::parse(source.as_bytes()).unwrap();
        let path = std::path::Path::new("/tmp/hoppin-notes-test/workflow.hwf");
        let imported = convert(&file, &Project::find(path), path.parent().unwrap(), &[]).unwrap();
        assert_eq!(imported.definition.canvas_notes[0].text, "工程\n確認");
        assert_eq!(imported.definition.canvas_notes[0].height, Some(49));
        assert!(!imported.notes.iter().any(|n| n.contains("canvas note")));
        let saved = imported.definition.to_toml();
        let reopened = hoppin_engine::workflow::parse(&saved).unwrap();
        assert_eq!(reopened.canvas_notes, imported.definition.canvas_notes);
        assert!(
            reopened.canvas_notes[0]
                .hop_source
                .as_ref()
                .unwrap()
                .contains("fontitalic")
        );
    }

    #[test]
    fn imports_and_runs_folder_empty_with_regex() {
        let dir =
            std::env::temp_dir().join(format!("hoppin-hop-folder-empty-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("data/sub")).unwrap();
        std::fs::write(dir.join("data/sub/ab.csv"), "x").unwrap();
        let xml = r#"<workflow><name>w</name><actions><action><name>Start</name><type>SPECIAL</type></action><action><name>check</name><type>FOLDER_IS_EMPTY</type>
        <foldername>data</foldername><include_subfolders>Y</include_subfolders><specify_wildcard>Y</specify_wildcard>
        <wildcard>a|ab.csv</wildcard></action></actions><hops><hop><from>Start</from><to>check</to><enabled>Y</enabled><unconditional>Y</unconditional></hop></hops></workflow>"#;
        let file = HopFile::parse(xml.as_bytes()).unwrap();
        let imported = convert(&file, &Project::find(&dir.join("w.hwf")), &dir, &[]).unwrap();
        let toml = imported.definition.to_toml();
        assert!(toml.contains("folder-empty"), "{toml}");
        assert!(imported.notes.iter().any(|n| n.contains("symbolic links")));
        let def = hoppin_engine::workflow::parse(&toml).unwrap();
        let options = hoppin_engine::runner::RunOptions {
            base_dir: dir.clone(),
            ..Default::default()
        };
        assert!(!hoppin_engine::workflow::run(&def, &options).unwrap().ok);
        std::fs::remove_file(dir.join("data/sub/ab.csv")).unwrap();
        assert!(hoppin_engine::workflow::run(&def, &options).unwrap().ok);
        let remote = xml.replace(
            "<foldername>data</foldername>",
            "<foldername>azure://bucket/</foldername>",
        );
        let remote = HopFile::parse(remote.as_bytes()).unwrap();
        assert!(convert(&remote, &Project::find(&dir.join("w.hwf")), &dir, &[]).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    #[ignore = "requires HOPPIN_HOP_ACTIONS pointing to the pinned Hop actions project"]
    fn official_file_metric_action_counts_matching_files() {
        let source = std::path::PathBuf::from(
            std::env::var_os("HOPPIN_HOP_ACTIONS").expect("set HOPPIN_HOP_ACTIONS"),
        );
        let mut file = HopFile::read(&source.join("main-0013-evaluate-files-metrics.hwf")).unwrap();
        file.steps
            .retain(|s| s.name == "Start" || s.name == "2 files");
        assert_eq!(file.steps.len(), 2);
        let action = file.steps.iter_mut().find(|s| s.name == "2 files").unwrap();
        assert_eq!(action.type_id, "EVAL_FILES_METRICS");
        let field = action
            .element
            .children
            .iter_mut()
            .find(|e| e.name == "fields")
            .unwrap()
            .children
            .iter_mut()
            .find(|e| e.name == "field")
            .unwrap();
        let path = field
            .children
            .iter_mut()
            .find(|e| e.name == "source_filefolder")
            .unwrap();
        assert_eq!(path.text, "${PROJECT_HOME}/files-0013/");
        path.text = "data".into();
        action.variables.clear();
        file.hops = vec![crate::model::Hop {
            from: "Start".into(),
            to: "2 files".into(),
            enabled: true,
            condition: crate::model::Condition::Always,
        }];
        let dir = std::env::temp_dir().join(format!(
            "hoppin-official-file-metric-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("data")).unwrap();
        for name in ["empty.txt", "10-bytes.txt"] {
            std::fs::copy(
                source.join("files-0013").join(name),
                dir.join("data").join(name),
            )
            .unwrap();
        }
        let imported = convert(&file, &Project::find(&dir.join("w.hwf")), &dir, &[]).unwrap();
        let def = hoppin_engine::workflow::parse(&imported.definition.to_toml()).unwrap();
        let options = hoppin_engine::runner::RunOptions {
            base_dir: dir.clone(),
            ..Default::default()
        };
        assert!(hoppin_engine::workflow::run(&def, &options).unwrap().ok);
        std::fs::remove_file(dir.join("data/empty.txt")).unwrap();
        assert!(!hoppin_engine::workflow::run(&def, &options).unwrap().ok);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn imports_and_runs_explicit_file_metrics() {
        let dir =
            std::env::temp_dir().join(format!("hoppin-hop-file-metrics-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("data")).unwrap();
        std::fs::write(dir.join("data/one.txt"), b"abc").unwrap();
        let xml = r#"<workflow><name>w</name><actions><action><name>Start</name><type>SPECIAL</type></action>
        <action><name>check</name><type>EVAL_FILES_METRICS</type><fields><field><source_filefolder>data</source_filefolder>
        <wildcard>.*[.]txt</wildcard><include_subFolders>N</include_subFolders></field></fields>
        <source_files>files</source_files><evaluation_type>size</evaluation_type><scale>bytes</scale>
        <successnumbercondition>equal</successnumbercondition><comparevalue>3</comparevalue></action></actions>
        <hops><hop><from>Start</from><to>check</to><enabled>Y</enabled><unconditional>Y</unconditional></hop></hops></workflow>"#;
        let file = HopFile::parse(xml.as_bytes()).unwrap();
        let imported = convert(&file, &Project::find(&dir.join("w.hwf")), &dir, &[]).unwrap();
        assert!(imported.notes.iter().any(|n| n.contains("symbolic links")));
        let text = imported.definition.to_toml();
        let def = hoppin_engine::workflow::parse(&text).unwrap();
        assert_eq!(def.to_toml(), text);
        let options = hoppin_engine::runner::RunOptions {
            base_dir: dir.clone(),
            ..Default::default()
        };
        assert!(hoppin_engine::workflow::run(&def, &options).unwrap().ok);
        std::fs::write(dir.join("data/two.txt"), b"x").unwrap();
        assert!(!hoppin_engine::workflow::run(&def, &options).unwrap().ok);
        let unsupported = xml.replace(
            "<source_files>files</source_files>",
            "<source_files>filenamesresult</source_files>",
        );
        let unsupported = HopFile::parse(unsupported.as_bytes()).unwrap();
        assert!(convert(&unsupported, &Project::find(&dir.join("w.hwf")), &dir, &[]).is_err());
        for modified in [
            xml.replace(
                "</field></fields>",
                "</field><field><source_filefolder>data</source_filefolder></field></fields>",
            ),
            xml.replace(
                "<successnumbercondition>equal</successnumbercondition>",
                "<successnumbercondition>between</successnumbercondition>",
            ),
        ] {
            let unsupported = HopFile::parse(modified.as_bytes()).unwrap();
            assert!(convert(&unsupported, &Project::find(&dir.join("w.hwf")), &dir, &[]).is_err());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn file_actions() {
        let dir = std::env::temp_dir().join(format!("hoppin-wfimp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = HopFile::parse(HWF.as_bytes()).unwrap();
        let project = Project::find(&dir.join("w.hwf"));
        let r = convert(&file, &project, &dir, &[]).unwrap();
        let d = &r.definition;
        let names: Vec<&str> = d.actions.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["copy", "copy (2)", "move", "ng"]);
        assert!(matches!(
            &d.actions[0].kind,
            ActionKind::CopyFiles { files, if_exists: IfExists::Skip, subfolders: true, .. } if files == "in/a/*.csv"
        ));
        assert!(matches!(
            &d.actions[2].kind,
            ActionKind::MoveFiles {
                if_exists: IfExists::Rename,
                to_file: true,
                ..
            }
        ));
        let hops: Vec<(&str, &str, When)> = d
            .hops
            .iter()
            .map(|h| (h.from.as_str(), h.to.as_str(), h.when))
            .collect();
        for want in [
            ("copy (2)", "move", When::Success),
            ("copy", "ng", When::Failure),
            ("copy (2)", "ng", When::Failure),
            ("copy", "copy (2)", When::Success),
        ] {
            assert!(hops.contains(&want), "{want:?} in {hops:?}");
        }
        assert!(!hops.contains(&("copy", "move", When::Success)));
    }

    #[test]
    fn check_keeps_spaces_and_refuses_day_first_dates() {
        let action = |xml: &str| crate::xml::parse(xml.as_bytes()).unwrap();
        let spaced = action(
            "<action><variablename>V</variablename><fieldtype>string</fieldtype><successcondition>equal</successcondition><comparevalue> a </comparevalue></action>",
        );
        let ActionKind::Check { to, .. } = &super::action::simple_eval(&spaced).unwrap()[0] else {
            panic!("a check");
        };
        assert_eq!(to.as_deref(), Some(" a "));
        let day_first = |condition: &str| {
            super::action::simple_eval(&action(&format!(
                "<action><variablename>V</variablename><fieldtype>datetime</fieldtype><mask>dd/MM/yyyy</mask><successnumbercondition>{condition}</successnumbercondition></action>"
            )))
        };
        assert!(day_first("smaller").unwrap_err().contains("year first"));
        assert!(day_first("equal").is_ok());
    }

    #[test]
    fn checks_variables_and_shell() {
        const W: &str = r#"<workflow><name>w</name>
<actions>
<action><name>Start</name><type>SPECIAL</type></action>
<action><name>vars</name><type>SET_VARIABLES</type><replacevars>Y</replacevars>
<fields><field><variable_name>N</variable_name><variable_value>5</variable_value><variable_type>ROOT_WORKFLOW</variable_type></field></fields></action>
<action><name>range</name><type>SIMPLE_EVAL</type><valuetype>variable</valuetype><variablename>N</variablename>
<fieldtype>number</fieldtype><minvalue>1</minvalue><maxvalue>9</maxvalue><successnumbercondition>between</successnumbercondition></action>
<action><name>dirs</name><type>DELETE_FOLDERS</type><arg_from_previous>N</arg_from_previous>
<fields><field><name>tmp/a</name></field><field><name>tmp/b</name></field></fields><success_condition>success_if_no_errors</success_condition></action>
<action><name>sh</name><type>SHELL</type><insertScript>Y</insertScript><script>echo ${N} $HOME</script><work_directory/></action>
</actions>
<hops>
<hop><from>Start</from><to>vars</to><enabled>Y</enabled><unconditional>Y</unconditional></hop>
<hop><from>vars</from><to>range</to><enabled>Y</enabled><evaluation>Y</evaluation></hop>
<hop><from>range</from><to>dirs</to><enabled>Y</enabled><evaluation>Y</evaluation></hop>
<hop><from>dirs</from><to>sh</to><enabled>Y</enabled><evaluation>Y</evaluation></hop>
</hops></workflow>"#;
        let dir = std::env::temp_dir().join(format!("hoppin-wfimp2-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = HopFile::parse(W.as_bytes()).unwrap();
        let project = Project::find(&dir.join("w.hwf"));
        let r = convert(&file, &project, &dir, &[]).unwrap();
        let toml = r.definition.to_toml();
        for want in [
            "type = \"set-variables\"\nvalues = { N = \"5\" }",
            "value = \"${N}\"\nis = \"greater-or-equal\"\nto = \"1\"\nas = \"number\"",
            "is = \"less-or-equal\"\nto = \"9\"",
            "folder = \"tmp/a\"",
            "folder = \"tmp/b\"",
            "command = \"echo ${N} $HOME\"",
        ] {
            assert!(toml.contains(want), "{want} missing in\n{toml}");
        }
        assert!(
            r.notes
                .iter()
                .any(|n| n.contains("not for the workflows that run it")),
            "{:?}",
            r.notes
        );
        hoppin_engine::workflow::parse(&toml).unwrap();
    }
}
