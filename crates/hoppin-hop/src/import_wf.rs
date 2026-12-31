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
        lengths: Default::default(),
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
        graph_feeds: Default::default(),
        pipeline_name: Default::default(),
        integer_fields: Default::default(),
        bignumber_fields: Default::default(),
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
    let mut canvas_notes = crate::model::import_canvas_notes(file, &mut notes);
    crate::import::spread(&mut layout, &mut canvas_notes);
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
            canvas_notes,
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
        ActionKind::Mail(m) => {
            g(&mut m.server);
            g(&mut m.port);
            g(&mut m.from);
            g(&mut m.to);
            g(&mut m.subject);
            g(&mut m.body);
            let optional = [
                &mut m.user,
                &mut m.password,
                &mut m.from_name,
                &mut m.cc,
                &mut m.bcc,
                &mut m.reply_to,
            ];
            for x in optional.into_iter().flatten() {
                g(x);
            }
        }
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
#[path = "../tests/unit/import_wf_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../tests/unit/import_wf_import_tests.rs"]
mod import_tests;
