//! `hoppin hop import` for workflows: converts a Hop workflow (`.hwf`) to
//! a Hoppin workflow definition ([`WorkflowDef`]).
//!
//! Pipelines and workflows that it runs are referred to by the name the
//! importer gives them (`<name>.hoppin.toml` next to the Hop file); the
//! CLI imports them too. Settings that Hoppin does not carry over are
//! listed as notes, never dropped silently.

use std::path::{Path, PathBuf};

use hoppin_engine::workflow::{ActionDef, ActionKind, When, WorkflowDef, WorkflowHop};

use crate::import::{DbCtx, environment_values, parameters, project_values};
use crate::model::{Condition, HopFile, Kind, Step};
use crate::project::Project;
use crate::xml::Element;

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
    for ext in [".hpl", ".hwf"] {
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
    let mut notes = Vec::new();
    let mut problems = Vec::new();
    let mut db = DbCtx {
        project,
        urls: Vec::new(),
    };
    let starts: Vec<&str> = file
        .steps
        .iter()
        .filter(|s| s.type_id == "SPECIAL")
        .map(|s| s.name.as_str())
        .collect();
    let mut actions = Vec::new();
    for s in &file.steps {
        if s.type_id == "SPECIAL" {
            if yes(&s.element, "repeat") {
                notes.push(format!(
                    "{}: the repeat schedule is not carried over; schedule `hoppin run` with cron or the Task Scheduler",
                    s.name
                ));
            }
            continue;
        }
        if yes(&s.element, "parallel") {
            notes.push(format!(
                "{}: Hop runs the next actions in parallel; Hoppin runs them one after the other",
                s.name
            ));
        }
        match action(s, &mut notes, &mut db) {
            Ok(kind) => actions.push(ActionDef {
                name: s.name.clone(),
                kind,
                note: None,
            }),
            Err(e) => problems.push(format!("{} ({}): {e}", s.name, s.type_id)),
        }
    }
    if !problems.is_empty() {
        return Err(format!(
            "cannot import yet:\n  {}\nRun `hoppin hop analyze` on the file for what each part needs.",
            problems.join("\n  ")
        ));
    }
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
    // Actions that only the start action led to run first; others that
    // nothing leads to (left unconnected in Hop) would run too.
    let started: Vec<&str> = file
        .enabled_hops()
        .filter(|h| starts.contains(&h.from.as_str()))
        .map(|h| h.to.as_str())
        .collect();
    let reached: Vec<&str> = hops.iter().map(|h| h.to.as_str()).collect();
    actions.retain(|a| {
        let keep = started.contains(&a.name.as_str()) || reached.contains(&a.name.as_str());
        if !keep {
            notes.push(format!(
                "{}: not reached from the start action; left out",
                a.name
            ));
        }
        keep
    });
    hops.retain(|h| actions.iter().any(|a| a.name == h.from));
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

    let config = project_values(project);
    let parameters = parameters(file, project, &config, env_values, &db.urls, &mut notes);
    let here = |s: &str| {
        let mut s = s.to_string();
        for v in [
            "${Internal.Entry.Current.Folder}",
            "${Internal.Workflow.Filename.Directory}",
        ] {
            s = s.replace(&format!("{v}/"), "").replace(v, ".");
        }
        s
    };
    let mut runs = Vec::new();
    for a in &mut actions {
        each_text(&mut a.kind, &here);
        if let ActionKind::Pipeline { file: f, .. } | ActionKind::Workflow { file: f, .. } =
            &mut a.kind
        {
            match resolve(f, &parameters) {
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
    }
    let _ = folder;
    Ok(ImportedWorkflow {
        definition: WorkflowDef {
            name: file.name.clone(),
            parameters,
            actions,
            hops,
        },
        notes,
        runs,
    })
}

fn yes(e: &Element, name: &str) -> bool {
    matches!(e.text_of(name), Some("Y" | "y" | "true"))
}

fn text(e: &Element, name: &str) -> String {
    e.text_of(name).unwrap_or_default().to_string()
}

fn required(e: &Element, name: &str) -> Result<String, String> {
    e.text_of(name)
        .map(str::to_string)
        .ok_or_else(|| format!("<{name}> is empty"))
}

fn action(s: &Step, notes: &mut Vec<String>, db: &mut DbCtx) -> Result<ActionKind, String> {
    let e = &s.element;
    let name = &s.name;
    Ok(match s.type_id.as_str() {
        "PIPELINE" | "WORKFLOW" => {
            let file = required(e, "filename")?;
            if yes(e, "exec_per_row") || yes(e, "params_from_previous") {
                return Err("runs once per result row; not supported yet".into());
            }
            if let Some(rc) = e.text_of("run_configuration")
                && !rc.eq_ignore_ascii_case("local")
            {
                notes.push(format!(
                    "{name}: run configuration `{rc}` is not carried over; Hoppin runs locally"
                ));
            }
            let mut params = Vec::new();
            if let Some(p) = e.child("parameters") {
                if p.text_of("pass_all_parameters") == Some("N") {
                    notes.push(format!(
                        "{name}: Hop passes only the listed parameters; Hoppin also passes the parameters the child declares"
                    ));
                }
                for x in p.children_named("parameter") {
                    let Some(n) = x.text_of("name") else { continue };
                    if let Some(field) = x.text_of("stream_name") {
                        return Err(format!(
                            "parameter {n} comes from the result field {field}; not supported yet"
                        ));
                    }
                    params.push((n.to_string(), text(x, "value")));
                }
            }
            if s.type_id == "PIPELINE" {
                ActionKind::Pipeline { file, params }
            } else {
                ActionKind::Workflow { file, params }
            }
        }
        "SQL" => {
            if yes(e, "sqlfromfile") {
                return Err(
                    "SQL from a file is not supported yet; paste the SQL into the action".into(),
                );
            }
            let conn = s
                .connection
                .as_deref()
                .ok_or("the action has no database connection")?;
            if e.text_of("useVariableSubstitution") == Some("F")
                || e.text_of("useVariableSubstitution") == Some("N")
            {
                notes.push(format!(
                    "{name}: Hoppin replaces ${{...}} in the SQL (Hop did not for this action)"
                ));
            }
            ActionKind::Sql {
                url: db.url(conn, notes)?,
                sql: required(e, "sql")?,
            }
        }
        "FILE_EXISTS" => ActionKind::FileExists {
            file: required(e, "filename")?,
        },
        "COPY_FILES" | "MOVE_FILES" => {
            let fields: Vec<&Element> = e
                .child("fields")
                .map(|f| f.children_named("field").collect())
                .unwrap_or_default();
            let [field] = fields.as_slice() else {
                return Err(format!(
                    "{} source folders; Hoppin takes one per action, split it into several actions",
                    fields.len()
                ));
            };
            if yes(e, "arg_from_previous") {
                return Err("takes the files from the previous result; not supported yet".into());
            }
            if yes(e, "include_subfolders") {
                notes.push(format!("{name}: subfolders are not included"));
            }
            if yes(e, "destination_is_a_file") {
                return Err("the destination is a file; Hoppin copies into a folder".into());
            }
            let src = required(field, "source_filefolder")?;
            let to = required(field, "destination_filefolder")?;
            let files = with_wildcard(&src, field.text_of("wildcard"))?;
            let moving = s.type_id == "MOVE_FILES";
            let overwrite = if moving {
                match e.text_of("if_file_exists").unwrap_or("do_nothing") {
                    "overwrite_file" => true,
                    "fail" => false,
                    other => {
                        notes.push(format!(
                            "{name}: when a file exists Hop does `{other}`; Hoppin fails (set overwrite = true to replace)"
                        ));
                        false
                    }
                }
            } else {
                yes(e, "overwrite_files")
            };
            if moving || yes(e, "remove_source_files") {
                ActionKind::MoveFiles {
                    files,
                    to,
                    overwrite,
                }
            } else {
                ActionKind::CopyFiles {
                    files,
                    to,
                    overwrite,
                }
            }
        }
        "DELETE_FILE" => {
            if yes(e, "fail_if_file_not_exists") {
                notes.push(format!("{name}: a missing file is not an error in Hoppin"));
            }
            ActionKind::DeleteFiles {
                files: required(e, "filename")?,
            }
        }
        "DELETE_FILES" => {
            if yes(e, "arg_from_previous") {
                return Err("takes the files from the previous result; not supported yet".into());
            }
            let fields: Vec<&Element> = e
                .child("fields")
                .map(|f| f.children_named("field").collect())
                .unwrap_or_default();
            let [field] = fields.as_slice() else {
                return Err(format!(
                    "{} paths; Hoppin takes one per action, split it into several actions",
                    fields.len()
                ));
            };
            if yes(e, "include_subfolders") {
                notes.push(format!("{name}: subfolders are not included"));
            }
            ActionKind::DeleteFiles {
                files: with_wildcard(&required(field, "name")?, field.text_of("filemask"))?,
            }
        }
        "CREATE_FOLDER" => {
            if yes(e, "fail_of_folder_exists") {
                notes.push(format!(
                    "{name}: an existing folder is not an error in Hoppin"
                ));
            }
            ActionKind::CreateFolder {
                folder: required(e, "foldername")?,
            }
        }
        "WRITE_TO_LOG" => {
            let subject = text(e, "logsubject");
            let message = text(e, "logmessage");
            ActionKind::Log {
                text: if subject.is_empty() {
                    message
                } else {
                    format!("{subject}: {message}")
                },
            }
        }
        "DUMMY" => ActionKind::Log {
            text: String::new(),
        },
        "DELAY" => {
            let n: u64 = text(e, "maximumTimeout")
                .parse()
                .map_err(|_| "the wait time is not a number".to_string())?;
            let scale = match e.text_of("scaletime").unwrap_or("0") {
                "1" => 60,
                "2" => 3600,
                _ => 1,
            };
            ActionKind::Wait { seconds: n * scale }
        }
        "SUCCESS" => ActionKind::Success,
        "ABORT" => ActionKind::Fail {
            message: e.text_of("message").map(str::to_string),
        },
        other => {
            return Err(match crate::catalog::action(other) {
                crate::catalog::Support::Planned { phase } => {
                    format!("not supported yet (roadmap Phase {phase})")
                }
                s => s.label(),
            });
        }
    })
}

/// `folder` + Hop's wildcard (a regular expression) as a Hoppin file
/// pattern (`*` and `?`).
fn with_wildcard(folder: &str, wildcard: Option<&str>) -> Result<String, String> {
    let Some(w) = wildcard else {
        return Ok(folder.to_string());
    };
    let glob = regex_to_glob(w).ok_or_else(|| {
        format!(
            "the wildcard `{w}` is a regular expression Hoppin cannot turn into `*` and `?`; write the pattern with `*` and `?`"
        )
    })?;
    Ok(format!("{}/{glob}", folder.trim_end_matches(['/', '\\'])))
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
fn resolve(file: &str, params: &[(String, String)]) -> Option<String> {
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
        })
        .ok()?;
    }
    None
}

fn each_text(k: &mut ActionKind, f: &dyn Fn(&str) -> String) {
    let g = |s: &mut String| *s = f(s);
    match k {
        ActionKind::Pipeline { file, params } | ActionKind::Workflow { file, params } => {
            g(file);
            for (_, v) in params {
                g(v);
            }
        }
        ActionKind::Sql { sql, .. } => g(sql),
        ActionKind::FileExists { file } => g(file),
        ActionKind::CopyFiles { files, to, .. } | ActionKind::MoveFiles { files, to, .. } => {
            g(files);
            g(to);
        }
        ActionKind::DeleteFiles { files } => g(files),
        ActionKind::CreateFolder { folder } => g(folder),
        ActionKind::Log { text } => g(text),
        ActionKind::Fail { message: Some(m) } => g(m),
        ActionKind::Wait { .. } | ActionKind::Success | ActionKind::Fail { message: None } => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
