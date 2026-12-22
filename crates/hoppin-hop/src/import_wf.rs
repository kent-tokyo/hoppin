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
    validate_workflow_graph(file)?;
    let mut problems = Vec::new();
    let mut db = DbCtx {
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
        match action(s, &mut notes, &mut db) {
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
                        note: if i == 0 {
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
    for (orig, parts) in &split {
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

    let config = project_values(project);
    let mut parameter_file = file.clone();
    let mut password_variables = std::collections::BTreeSet::new();
    for action in &actions {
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
        &db.urls,
        &mut notes,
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
    for a in &mut actions {
        each_text(&mut a.kind, &here);
        let f = match &mut a.kind {
            ActionKind::Pipeline { file: f, .. } | ActionKind::Workflow { file: f, .. } => Some(f),
            ActionKind::Repeat(r) => Some(&mut r.file),
            _ => None,
        };
        if let Some(f) = f {
            match resolve(f, &parameters, folder) {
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
    let _ = folder;
    Ok(ImportedWorkflow {
        definition: WorkflowDef {
            keep_failures: false,
            name: file.name.clone(),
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

fn sftp_action(s: &Step, notes: &mut Vec<String>, db: &DbCtx) -> Result<ActionKind, String> {
    let e = &s.element;
    let put = s.type_id == "SFTPPUT";
    if [
        "copyprevious",
        "copypreviousfiles",
        "remove",
        "usekeyfilename",
    ]
    .iter()
    .any(|k| yes(e, k))
    {
        return Err(
            "SFTP previous-result, source removal, or per-action key files are not supported yet"
                .into(),
        );
    }
    if put
        && e.text_of("aftersftpput")
            .is_some_and(|v| !v.eq_ignore_ascii_case("nothing"))
    {
        return Err("moving or deleting files after SFTP is not supported yet".into());
    }
    let metadata = if let Some(name) = e.text_of("connection") {
        let name_path = std::path::Path::new(name);
        if name_path.components().count() != 1
            || name == "."
            || name == ".."
            || name.contains(['/', '\\'])
        {
            return Err("invalid SFTP connection name".into());
        }
        let path = db
            .project
            .metadata_folder
            .join("sftp-connection")
            .join(format!("{name}.json"));
        let text = std::fs::read_to_string(&path)
            .map_err(|_| format!("SFTP connection `{name}` was not found"))?;
        Some(
            serde_json::from_str::<serde_json::Value>(&text)
                .map_err(|_| format!("SFTP connection `{name}` is not valid JSON"))?,
        )
    } else {
        None
    };
    let get = |legacy: &str, key: &str| -> Option<String> {
        match &metadata {
            Some(m) => m
                .get(key)
                .and_then(|v| v.as_str())
                .filter(|v| !v.is_empty())
                .map(str::to_string),
            None => e.text_of(legacy).map(str::to_string),
        }
    };
    if metadata
        .as_ref()
        .is_some_and(|m| m.get("userDirIsRoot").and_then(|v| v.as_bool()) == Some(true))
    {
        return Err("SFTP connection userDirIsRoot is not supported yet".into());
    }
    if metadata.as_ref().is_some_and(|m| {
        m.get("fileNameEncoding")
            .and_then(|v| v.as_str())
            .is_some_and(|v| !v.is_empty() && !v.eq_ignore_ascii_case("UTF-8"))
    }) {
        return Err("SFTP filename encodings other than UTF-8 are not supported yet".into());
    }
    if metadata.as_ref().is_some_and(|m| {
        [
            "connectionTimeout",
            "sessionTimeout",
            "preferredAuthentications",
        ]
        .iter()
        .any(|key| {
            m.get(key)
                .and_then(|v| v.as_str())
                .is_some_and(|v| !v.is_empty())
        })
    }) {
        notes.push(format!(
            "{}: connection-specific SFTP timeouts and authentication preferences are not applied",
            s.name
        ));
    }
    if metadata
        .as_ref()
        .is_some_and(|m| m.get("useKeyFile").and_then(|v| v.as_bool()) == Some(true))
    {
        return Err(
            "SFTP per-connection key files are not supported yet; use HOPPIN_SFTP_KEY".into(),
        );
    }
    for (legacy, key) in [
        ("proxyHost", "proxyHost"),
        ("proxyCommand", "proxyCommand"),
        ("keyExchangeAlgorithm", "keyExchangeAlgorithm"),
    ] {
        if get(legacy, key).is_some() {
            return Err(format!("SFTP setting {legacy} is not supported yet"));
        }
    }
    if get("proxyType", "proxyType")
        .is_some_and(|v| !matches!(v.to_ascii_lowercase().as_str(), "none" | "no" | "direct"))
    {
        return Err("SFTP proxy is not supported yet".into());
    }
    if get("compression", "compression").is_some_and(|v| !v.eq_ignore_ascii_case("none")) {
        return Err("SFTP compression setting is not supported yet".into());
    }
    if metadata.as_ref().is_some_and(|m| {
        m.get("knownHostsFile")
            .and_then(|v| v.as_str())
            .is_some_and(|v| !v.is_empty())
    }) {
        notes.push(format!(
            "{}: set HOPPIN_SFTP_KNOWN_HOSTS to the connection's known-hosts file",
            s.name
        ));
    }
    notes.push(format!("{}: Hoppin requires a verified host key in known_hosts; configure HOPPIN_SFTP_KNOWN_HOSTS when needed", s.name));
    notes.push(format!(
        "{}: only regular files are transferred; symbolic links and subfolders are skipped",
        s.name
    ));
    if yes(e, "isaddresult") || yes(e, "addFilenameResut") {
        notes.push(format!(
            "{}: transferred file names are not added to the workflow result",
            s.name
        ));
    }
    let password = match get("password", "password") {
        None => None,
        Some(p) if p == "Encrypted" || p.trim() == "Encrypted" => None,
        Some(p)
            if p.strip_prefix("${")
                .and_then(|v| v.strip_suffix('}'))
                .is_some_and(|v| {
                    !v.is_empty() && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                }) =>
        {
            Some(p)
        }
        Some(_) => {
            notes.push(format!(
                "{}: the SFTP password is not copied; set HOPPIN_SFTP_PASSWORD or use a key",
                s.name
            ));
            None
        }
    };
    let host = get("servername", "serverName").ok_or("SFTP server is missing")?;
    let user = get("username", "username").ok_or("SFTP user is missing")?;
    let port = get("serverport", "serverPort").unwrap_or_else(|| "22".into());
    let spec = Box::new(SftpAction {
        host,
        port,
        user,
        password,
        remote: required(e, "sftpdirectory")?,
        local: required(
            e,
            if put {
                "localdirectory"
            } else {
                "targetdirectory"
            },
        )?,
        pattern: e.text_of("wildcard").unwrap_or(".*").to_string(),
        preserve_time: yes(e, "preserveTargetFileTimestamp"),
        create_target: yes(
            e,
            if put {
                "createRemoteFolder"
            } else {
                "createtargetfolder"
            },
        ),
        fail_if_empty: put && !yes(e, "successWhenNoFile"),
    });
    Ok(if put {
        ActionKind::SftpPut(spec)
    } else {
        ActionKind::SftpGet(spec)
    })
}

fn action(s: &Step, notes: &mut Vec<String>, db: &mut DbCtx) -> Result<Vec<ActionKind>, String> {
    let e = &s.element;
    let name = &s.name;
    Ok(vec![match s.type_id.as_str() {
        "PIPELINE" | "WORKFLOW" => {
            let file = required(e, "filename")?;
            // Pentaho child jobs are normalized to these action types after their
            // own wait checks; Hop serializes absent wait flags as non-waiting.
            let kettle_child = file.ends_with(".ktr") || file.ends_with(".kjb");
            if !kettle_child && !yes(e, "wait_until_finished") {
                notes.push(format!("{name}: {ASYNC_CHILD_NOTE}"));
            }
            if e.text_of("wait_timeout").is_some_and(|timeout| {
                !timeout.trim().is_empty() && timeout.trim().parse::<u64>() != Ok(0)
            }) {
                notes.push(format!("{name}: {CHILD_TIMEOUT_NOTE}"));
            }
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
            let wait = if kettle_child || yes(e, "wait_until_finished") {
                match e.text_of("wait_timeout") {
                    Some(value) if !value.trim().is_empty() => {
                        ChildWait::Timeout(value.to_string())
                    }
                    _ => ChildWait::UntilFinished,
                }
            } else {
                ChildWait::Detached
            };
            if s.type_id == "PIPELINE" {
                ActionKind::Pipeline {
                    file,
                    params,
                    wait,
                    fail_on_rejected: false,
                    output_count_variable: None,
                    fallback_check: None,
                }
            } else {
                ActionKind::Workflow { file, params, wait }
            }
        }
        "SQL" => {
            let conn = s
                .connection
                .as_deref()
                .ok_or("the action has no database connection")?;
            let variables =
                matches!(e.text_of("useVariableSubstitution"), Some("F" | "N")).then(Vec::new);
            if yes(e, "sqlfromfile") {
                ActionKind::Sql {
                    url: db.url(conn, notes)?,
                    sql: String::new(),
                    file: Some(required(e, "sqlfilename")?),
                    variables,
                }
            } else {
                ActionKind::Sql {
                    url: db.url(conn, notes)?,
                    sql: required(e, "sql")?,
                    file: None,
                    variables,
                }
            }
        }
        "SFTP" | "SFTPPUT" => sftp_action(s, notes, db)?,
        "FILE_EXISTS" => ActionKind::FileExists {
            nonempty: false,
            allow_missing: false,
            file: required(e, "filename")?,
        },
        "EVAL_FILES_METRICS" => {
            if e.text_of("source_files").is_some_and(|v| v != "files") {
                return Err(
                    "file metrics from result rows or result filenames are not supported yet"
                        .into(),
                );
            }
            let sources = fields(e);
            let [source] = sources.as_slice() else {
                return Err("file metrics need exactly one explicit file or folder".into());
            };
            let source_path = required(source, "source_filefolder")?;
            if source_path.contains("://") {
                return Err("file metrics support local files only".into());
            }
            let regex = source
                .text_of("wildcard")
                .filter(|v| !v.is_empty())
                .map(str::to_string);
            if let Some(pattern) = &regex
                && !pattern.contains("${")
            {
                regex::Regex::new(&format!(r"\A(?:{pattern})\z"))
                    .map_err(|err| format!("unsupported file wildcard `{pattern}`: {err}"))?;
            }
            let size = match e.text_of("evaluation_type").unwrap_or("size") {
                "size" => true,
                "count" => false,
                other => return Err(format!("file metric `{other}` is not supported")),
            };
            let scale = if size {
                match e.text_of("scale").unwrap_or("bytes") {
                    "bytes" => 1,
                    "kbytes" => 1024,
                    "mbytes" => 1024 * 1024,
                    "gbytes" => 1024 * 1024 * 1024,
                    other => return Err(format!("file metric scale `{other}` is not supported")),
                }
            } else {
                1
            };
            let is = match e.text_of("successnumbercondition").unwrap_or("equal") {
                "equal" => Compare::Equal,
                "different" => Compare::NotEqual,
                "smaller" => Compare::Less,
                "smallequal" => Compare::LessOrEqual,
                "greater" => Compare::Greater,
                "greaterequal" => Compare::GreaterOrEqual,
                other => {
                    return Err(format!(
                        "file metric condition `{other}` is not supported yet"
                    ));
                }
            };
            notes.push(format!("{name}: file metrics support one local source only; symbolic links are unsupported, missing files fail, and comparison precision is limited"));
            if regex.is_some() {
                notes.push(format!("{name}: Java and Rust regex matching can differ for Unicode; verify the wildcard"));
            }
            ActionKind::FileMetrics {
                source: source_path,
                regex,
                subfolders: yes(source, "include_subFolders"),
                size,
                scale,
                is,
                value: required(e, "comparevalue")?,
            }
        }
        "FOLDER_IS_EMPTY" => {
            let folder = required(e, "foldername")?;
            if folder.contains("://") {
                return Err("folder-empty supports local folders only".into());
            }
            let regex = if yes(e, "specify_wildcard") {
                e.text_of("wildcard")
                    .filter(|v| !v.is_empty())
                    .map(str::to_string)
            } else {
                None
            };
            if let Some(pattern) = &regex
                && !pattern.contains("${")
            {
                regex::Regex::new(&format!(r"\A(?:{pattern})\z"))
                    .map_err(|err| format!("unsupported folder wildcard `{pattern}`: {err}"))?;
            }
            notes.push(format!(
                "{name}: folder-empty supports local folders only; symbolic links are not supported and Hop result folder counts are not propagated"
            ));
            if regex.is_some() {
                notes.push(format!("{name}: Java and Rust regex matching can differ for Unicode; verify the wildcard"));
            }
            ActionKind::FolderEmpty {
                folder,
                regex,
                subfolders: yes(e, "include_subfolders"),
            }
        }
        "COPY_FILES" | "MOVE_FILES" => {
            let fields: Vec<&Element> = e
                .child("fields")
                .map(|f| f.children_named("field").collect())
                .unwrap_or_default();
            if fields.is_empty() {
                return Err("no source folder or file".into());
            }
            if yes(e, "arg_from_previous") {
                return Err("takes the files from the previous result; not supported yet".into());
            }
            let moving = s.type_id == "MOVE_FILES" || yes(e, "remove_source_files");
            let if_exists = if s.type_id == "MOVE_FILES" {
                match e.text_of("if_file_exists").unwrap_or("do_nothing") {
                    "overwrite_file" => IfExists::Overwrite,
                    "unique_name" => IfExists::Rename,
                    "fail" => IfExists::Fail,
                    "do_nothing" => IfExists::Skip,
                    other => {
                        let what = match other {
                            "delete_file" => "deletes the source file".to_string(),
                            "move_file" => format!(
                                "moves the source file to {}",
                                e.text_of("destinationFolder").unwrap_or("another folder")
                            ),
                            o => format!("does `{o}`"),
                        };
                        notes.push(format!(
                            "{name}: when the target file exists Hop {what}; Hoppin leaves it where it is (if-exists = \"skip\")"
                        ));
                        IfExists::Skip
                    }
                }
            } else if yes(e, "overwrite_files") {
                IfExists::Overwrite
            } else {
                IfExists::Skip
            };
            let subfolders = yes(e, "include_subfolders");
            let to_file = yes(e, "destination_is_a_file");
            if subfolders && to_file {
                return Err("copies subfolders into one destination file; not supported".into());
            }
            let mut out = Vec::new();
            for field in fields {
                let src = required(field, "source_filefolder")?;
                let to = required(field, "destination_filefolder")?;
                let files = with_wildcard(&src, field.text_of("wildcard"))?;
                out.push(if moving {
                    ActionKind::MoveFiles {
                        files,
                        to,
                        if_exists,
                        subfolders,
                        to_file,
                    }
                } else {
                    ActionKind::CopyFiles {
                        files,
                        to,
                        if_exists,
                        subfolders,
                        to_file,
                    }
                });
            }
            return Ok(out);
        }
        "DELETE_FILE" => {
            if yes(e, "fail_if_file_not_exists") {
                notes.push(format!("{name}: a missing file is not an error in Hoppin"));
            }
            ActionKind::DeleteFiles {
                files: required(e, "filename")?,
                subfolders: false,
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
            if fields.is_empty() {
                return Err("no file or folder to delete".into());
            }
            let subfolders = yes(e, "include_subfolders");
            let mut out = Vec::new();
            for field in fields {
                out.push(ActionKind::DeleteFiles {
                    files: with_wildcard(&required(field, "name")?, field.text_of("filemask"))?,
                    subfolders,
                });
            }
            return Ok(out);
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
        "JOIN" => ActionKind::Join,
        "DELETE_FOLDERS" => {
            if yes(e, "arg_from_previous") {
                return Err("takes the folders from the previous result; not supported yet".into());
            }
            if e.text_of("success_condition")
                .is_some_and(|c| c != "success_if_no_errors")
            {
                notes.push(format!(
                    "{name}: succeeds only when every folder is deleted (Hop's success condition is not carried over)"
                ));
            }
            let out = fields(e)
                .into_iter()
                .map(|f| {
                    Ok(ActionKind::DeleteFolder {
                        folder: required(f, "name")?,
                    })
                })
                .collect::<Result<Vec<_>, String>>()?;
            if out.is_empty() {
                return Err("no folder to delete".into());
            }
            return Ok(out);
        }
        "FILES_EXIST" => {
            let mut out: Vec<ActionKind> = fields(e)
                .into_iter()
                .map(|f| {
                    Ok(ActionKind::FileExists {
                        nonempty: false,
                        allow_missing: false,
                        file: required(f, "name")?,
                    })
                })
                .collect::<Result<_, String>>()?;
            if let Some(f) = e.text_of("filename").filter(|f| !f.trim().is_empty()) {
                out.push(ActionKind::FileExists {
                    nonempty: false,
                    allow_missing: false,
                    file: f.to_string(),
                });
            }
            if out.is_empty() {
                return Err("no file to check".into());
            }
            return Ok(out);
        }
        "FILE_COMPARE" => ActionKind::CompareFiles {
            file: required(e, "filename1")?,
            other: required(e, "filename2")?,
        },
        "CREATE_FILE" => ActionKind::CreateFile {
            file: required(e, "filename")?,
            fail_if_exists: yes(e, "fail_if_file_exists"),
        },
        "Repeat" => {
            let file = required(e, "filename")?;
            if let Some(rc) = e.text_of("run_configuration")
                && !rc.eq_ignore_ascii_case("local")
            {
                notes.push(format!(
                    "{name}: run configuration `{rc}` is not carried over; Hoppin runs locally"
                ));
            }
            if yes(e, "keep_values") {
                notes.push(format!(
                    "{name}: values set by one run are not kept for the next"
                ));
            }
            if yes(e, "logfile_enabled") {
                notes.push(format!("{name}: the log file is not written"));
            }
            if e.text_of("pass_all_parameters") == Some("N") {
                notes.push(format!(
                    "{name}: Hop passes only the listed parameters; Hoppin also passes the parameters the child declares"
                ));
            }
            let mut params = Vec::new();
            if let Some(p) = e.child("parameters") {
                for x in p.children_named("parameter") {
                    let Some(n) = x.text_of("name") else { continue };
                    params.push((n.to_string(), text(x, "value")));
                }
            }
            let t = |k: &str| e.text_of(k).map(str::trim).filter(|x| !x.is_empty());
            let wait = match t("delay") {
                None => 0,
                Some(d) => d
                    .parse::<u64>()
                    .map_err(|_| format!("the delay `{d}` is not a whole number of seconds"))?,
            };
            ActionKind::Repeat(Box::new(hoppin_engine::workflow::Repeat {
                file,
                params,
                until: t("variable_name").map(str::to_string),
                until_value: t("variable_name")
                    .and(t("variable_value"))
                    .map(str::to_string),
                wait,
                max: None,
            }))
        }
        "EndRepeat" => ActionKind::EndRepeat,
        "HTTP" => {
            let t = |k: &str| e.text_of(k).map(str::trim).filter(|x| !x.is_empty());
            if yes(e, "run_every_row") {
                return Err("runs once per result row; not supported yet".into());
            }
            if t("uploadfilename").is_some() || t("upload_fieldname").is_some() {
                return Err("uploads a file; not supported yet".into());
            }
            if t("connection_name").is_some() {
                return Err(
                    "uses a REST connection; not supported yet (write the full URL)".into(),
                );
            }
            if yes(e, "date_time_added") || t("targetfilename_extension").is_some() {
                notes.push(format!(
                    "{name}: the date and time are not added to the file name"
                ));
            }
            if t("username").is_some() {
                notes.push(format!(
                    "{name}: the login is not carried over; add an Authorization header"
                ));
            }
            let mut headers = Vec::new();
            if let Some(h) = e.child("headers") {
                for x in h.children_named("header") {
                    if let Some(n) = x
                        .text_of("header_name")
                        .map(str::trim)
                        .filter(|n| !n.is_empty())
                    {
                        headers.push((n.to_string(), text(x, "header_value")));
                    }
                }
            }
            // A login written as ${VARIABLES} goes into the proxy URL; a
            // password written out is never copied.
            let login = match (t("proxy_username"), t("proxy_password")) {
                (Some(u), Some(p)) if p.starts_with("${") && p.ends_with('}') => {
                    format!("{u}:{p}@")
                }
                (Some(_), _) => {
                    notes.push(format!(
                        "{name}: the proxy login is not carried over; write it into `proxy` (http://user:${{PASSWORD}}@host:port)"
                    ));
                    String::new()
                }
                _ => String::new(),
            };
            let proxy = t("proxy_host").map(|h| match t("proxy_port") {
                Some(p) => format!("http://{login}{h}:{p}"),
                None => format!("http://{login}{h}"),
            });
            ActionKind::Download(Box::new(hoppin_engine::workflow::Download {
                url: required(e, "url")?,
                file: required(e, "targetfilename")?,
                headers,
                append: yes(e, "file_appended"),
                proxy,
                insecure: yes(e, "ignore_ssl"),
            }))
        }
        "WRITE_TO_FILE" => {
            if let Some(enc) = e.text_of("encoding")
                && !enc.trim().is_empty()
                && !enc.eq_ignore_ascii_case("UTF-8")
            {
                notes.push(format!("{name}: written as UTF-8, not {enc}"));
            }
            ActionKind::WriteFile {
                file: required(e, "filename")?,
                text: text(e, "content"),
                append: yes(e, "appendFile"),
            }
        }
        "SET_VARIABLES" => {
            if e.text_of("filename").is_some_and(|f| !f.trim().is_empty()) {
                return Err("reads variables from a properties file; not supported yet (write them in the action)".into());
            }
            if e.text_of("replacevars") == Some("N") {
                notes.push(format!(
                    "{name}: Hoppin replaces ${{...}} in the values (Hop did not for this action)"
                ));
            }
            let mut values = Vec::new();
            for f in fields(e) {
                let n = required(f, "variable_name")?;
                if f.text_of("variable_type")
                    .is_some_and(|t| t != "CURRENT_WORKFLOW")
                {
                    notes.push(format!(
                        "{name}: {n} is set for this workflow and what it runs, not for the workflows that run it"
                    ));
                }
                values.push((n, text(f, "variable_value")));
            }
            if values.is_empty() {
                return Err("no variable to set".into());
            }
            ActionKind::SetVariables { values }
        }
        "SIMPLE_EVAL" => return simple_eval(e),
        "EVAL_TABLE_CONTENT" => {
            let conn = s
                .connection
                .as_deref()
                .ok_or("the action has no database connection")?;
            if yes(e, "add_rows_result") {
                notes.push(format!(
                    "{name}: the rows are not passed on as a result; only the count is checked"
                ));
            }
            let (table, query) = if yes(e, "is_custom_sql") {
                (None, Some(required(e, "custom_sql")?))
            } else {
                let t = required(e, "tablename")?;
                (
                    Some(match e.text_of("schemaname").map(str::trim) {
                        Some(sc) if !sc.is_empty() => format!("{sc}.{t}"),
                        _ => t,
                    }),
                    None,
                )
            };
            let is = match e
                .text_of("success_condition")
                .unwrap_or("rows_count_greater")
            {
                "rows_count_equal" => Compare::Equal,
                "rows_count_different" => Compare::NotEqual,
                "rows_count_smaller" => Compare::Less,
                "rows_count_smaller_equal" => Compare::LessOrEqual,
                "rows_count_greater" => Compare::Greater,
                "rows_count_greater_equal" => Compare::GreaterOrEqual,
                other => return Err(format!("success condition {other} is not supported")),
            };
            let limit = text(e, "limit");
            ActionKind::RowCount {
                url: db.url(conn, notes)?,
                table,
                query,
                is,
                to: if limit.trim().is_empty() {
                    0
                } else {
                    limit.trim().parse().map_err(|_| {
                        format!("the row limit `{limit}` is not a whole number (variables are not supported here yet)")
                    })?
                },
            }
        }
        "CHECK_DB_CONNECTIONS" => {
            let names: Vec<String> = e
                .child("connections")
                .map(|c| {
                    c.children_named("connection")
                        .filter_map(|c| c.text_of("name").map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            if names.is_empty() {
                return Err("no connection to check".into());
            }
            let mut urls = Vec::new();
            for n in &names {
                urls.push(db.url(n, notes)?);
            }
            ActionKind::CheckDb { urls }
        }
        "RunPipelineTests" => {
            let names: Vec<String> = e
                .child("test_names")
                .map(|t| {
                    t.children_named("test_name")
                        .filter_map(|n| n.text_of("name").map(|s| s.trim().to_string()))
                        .collect()
                })
                .unwrap_or_default();
            if names.is_empty() {
                return Err("no test is selected".into());
            }
            if yes(e, "parallel") {
                notes.push("the tests run one after another, not in parallel".into());
            }
            // Test names for now; the import turns them into file names.
            ActionKind::RunTests { files: names }
        }
        "SHELL" => {
            if yes(e, "arg_from_previous") || yes(e, "exec_per_row") {
                return Err("runs once per result row; not supported yet".into());
            }
            if yes(e, "set_logfile") {
                notes.push(format!(
                    "{name}: the log file is not written; the output goes to the run's log"
                ));
            }
            let (command, program, arguments) = if yes(e, "insertScript") {
                notes.push(format!("{name}: the inline script uses sh or cmd"));
                (required(e, "script")?, None, Vec::new())
            } else {
                let arguments = e
                    .child("arguments")
                    .map(|items| {
                        items
                            .children_named("argument")
                            .map(|item| item.text.clone())
                            .collect()
                    })
                    .unwrap_or_default();
                (String::new(), Some(required(e, "filename")?), arguments)
            };
            ActionKind::Shell {
                command,
                program,
                arguments,
                folder: e
                    .text_of("work_directory")
                    .map(str::trim)
                    .filter(|d| !d.is_empty())
                    .map(str::to_string),
            }
        }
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
    }])
}

fn fields(e: &Element) -> Vec<&Element> {
    e.child("fields")
        .map(|f| f.children_named("field").collect())
        .unwrap_or_default()
}

/// Simple evaluation of a variable as `check` actions.
fn simple_eval(e: &Element) -> Result<Vec<ActionKind>, String> {
    if e.text_of("valuetype") == Some("field") {
        return Err("evaluates a field of the previous result; not supported yet".into());
    }
    let var = required(e, "variablename")?;
    let var = var.trim();
    let value = if var.contains("${") {
        var.to_string()
    } else {
        format!("${{{var}}}")
    };
    if yes(e, "successwhenvarset") {
        let name = value.trim_start_matches("${").trim_end_matches('}');
        return Ok(vec![ActionKind::Check {
            value: format!("${{{name}:-}}"),
            is: Compare::NotEmpty,
            to: None,
            numbers: false,
        }]);
    }
    let to = Some(text(e, "comparevalue"));
    let check = |is: Compare, to: Option<String>, numbers: bool| ActionKind::Check {
        value: value.clone(),
        is,
        to,
        numbers,
    };
    let field_type = e.text_of("fieldtype").unwrap_or("string");
    if field_type == "boolean" {
        let truthy = "Y,y,yes,Yes,YES,true,True,TRUE,1".to_string();
        let is = if e.text_of("successbooleancondition") == Some("true") {
            Compare::In
        } else {
            Compare::NotIn
        };
        return Ok(vec![check(is, Some(truthy), false)]);
    }
    let numbers = field_type == "number";
    if field_type == "string" {
        let is = match e.text_of("successcondition").unwrap_or("equal") {
            "equal" => Compare::Equal,
            "different" => Compare::NotEqual,
            "contains" => Compare::Contains,
            "notcontains" => Compare::NotContains,
            "startswith" => Compare::StartsWith,
            "endswith" => Compare::EndsWith,
            "inlist" => Compare::In,
            "notinlist" => Compare::NotIn,
            other => return Err(format!("the condition {other} is not supported yet")),
        };
        return Ok(vec![check(is, to, false)]);
    }
    // Numbers and dates (ISO dates compare as text).
    let is = match e.text_of("successnumbercondition").unwrap_or("equal") {
        "equal" => Compare::Equal,
        "different" => Compare::NotEqual,
        "smaller" => Compare::Less,
        "smallequal" => Compare::LessOrEqual,
        "greater" => Compare::Greater,
        "greaterequal" => Compare::GreaterOrEqual,
        "inlist" => Compare::In,
        "notinlist" => Compare::NotIn,
        "between" => {
            return Ok(vec![
                check(Compare::GreaterOrEqual, Some(text(e, "minvalue")), numbers),
                check(Compare::LessOrEqual, Some(text(e, "maxvalue")), numbers),
            ]);
        }
        other => return Err(format!("the condition {other} is not supported yet")),
    };
    Ok(vec![check(is, to, numbers)])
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
        } => {
            g(command);
            if let Some(program) = program {
                g(program);
            }
            for argument in arguments {
                g(argument);
            }
            if let Some(f) = folder {
                g(f);
            }
        }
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
    fn workflow_import_retains_canvas_notes() {
        let source = HWF.replace("</workflow>", "<notepads><notepad><note>工程\n確認</note><xloc>7</xloc><heigth>33</heigth><fontitalic>Y</fontitalic></notepad></notepads></workflow>");
        let file = HopFile::parse(source.as_bytes()).unwrap();
        let path = std::path::Path::new("/tmp/hoppin-notes-test/workflow.hwf");
        let imported = convert(&file, &Project::find(path), path.parent().unwrap(), &[]).unwrap();
        assert_eq!(imported.definition.canvas_notes[0].text, "工程\n確認");
        assert_eq!(imported.definition.canvas_notes[0].height, Some(49));
        assert!(imported.notes.iter().any(|n| n.contains("canvas note")));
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
