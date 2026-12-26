//! `hoppin hop import`: converts a Hop pipeline (`.hpl`) to a Hoppin
//! pipeline definition ([`PipelineDef`]).
//!
//! Phase 1 covers pipelines that are one chain from one input to one
//! output, built from the transforms with a Hoppin equivalent. Settings
//! that Hoppin does not carry over are listed as notes, never dropped
//! silently.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

use hoppin_engine::definition::{
    HopDef, MergeMode, PipelineDef, RecordWindow, Route, StepDef, StepKind, parse_type,
};

use crate::model::{HopFile, Kind, Step};
use crate::project::Project;
use crate::xml::Element;

mod amounts;
mod context;
mod data;
mod database;
mod directory;
mod files;
mod finish;
mod formats;
pub(crate) mod graph;
pub(crate) use formats::Formats;
mod guards;
mod inject;
mod mapping;
mod mongo;
mod other;
mod services;
mod sources;
pub(crate) mod text;
use context::replace_text;
pub(crate) use context::{DbCtx, connection_parameter};
use data::{data_set_input, data_set_output, enhanced_json, mask_fields};
use finish::{
    end_branches, fold_file_names, integer_fields, pass_rows_on, place, split_repeated, tidy,
    typed_fields, yes,
};
pub(crate) use finish::{file_name, hop_type, named};
pub use guards::{import_with_year_guards, year_guard_fingerprint};
use mapping::{executor, join_rows, select_values, simple_mapping, with_field_names};
use services::{
    get_file_names, http_client, load_file_input, property_input, rest, script_values, set_variable,
};
use sources::{
    get_variable, get_xml_data, json_in_field, kafka_consumer, kafka_security, name_match,
    system_info, yaml_in_field,
};
pub(crate) use text::text_output_format;
use text::{excel_column_name, input_file};

pub(crate) const UNDECLARED_CSV_FIELDS: &str = "CSV input declares no fields: Hop emits no input columns, but Hoppin infers them; declare fields and verify the output before migration";

/// End of the note on a step this build cannot run.
pub(crate) const MISSING_FEATURE: &str = " [missing feature]";

/// The result of an import.
#[derive(Debug, Clone)]
pub struct Imported {
    pub definition: PipelineDef,
    /// Settings that were not carried over or that behave differently.
    pub notes: Vec<String>,
}

/// Explicit, fingerprinted replacement of one reviewed row script.
#[derive(Debug, Clone)]
pub struct YearGuardOverride {
    pub step: String,
    pub script_sha256: String,
    pub field: String,
    pub year: String,
    pub footer_values: Vec<String>,
}

/// Imports `path`. `env_files`: Hop environment files whose variables
/// become parameters (like the project's own variables).
pub fn import(path: &Path, env_files: &[std::path::PathBuf]) -> Result<Imported, String> {
    import_with_generator_values(path, env_files, false)
}

/// Import legacy generators whose string constants are stored in `value`.
pub fn import_with_generator_values(
    path: &Path,
    env_files: &[std::path::PathBuf],
    generator_values: bool,
) -> Result<Imported, String> {
    import_with_year_guards(path, env_files, generator_values, &[])
}

pub(crate) fn environment_values(path: &Path) -> Result<Vec<(String, String)>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let json: serde_json::Value = serde_json::from_str(&text)
        .map_err(|e| format!("{}: not valid JSON: {e}", path.display()))?;
    Ok(json
        .get("variables")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|v| {
                    Some((
                        v.get("name")?.as_str()?.to_string(),
                        v.get("value")
                            .and_then(|x| x.as_str())
                            .unwrap_or("")
                            .to_string(),
                    ))
                })
                .collect()
        })
        .unwrap_or_default())
}

/// Converts a parsed pipeline. `folder`: the `.hpl` file's folder (for the
/// current-folder variables).
/// Whether the Metadata Injection of `file` can be filled in while importing.
pub(crate) fn can_inject(file: &HopFile, project: &Project, folder: &Path) -> bool {
    inject::expand(file, project, folder).is_ok()
}

pub fn convert(
    file: &HopFile,
    project: &Project,
    folder: &Path,
    env_values: &[(String, String)],
) -> Result<Imported, String> {
    convert_with_year_guards(file, project, folder, env_values, &[])
}

fn convert_with_year_guards(
    file: &HopFile,
    project: &Project,
    folder: &Path,
    env_values: &[(String, String)],
    guards: &[YearGuardOverride],
) -> Result<Imported, String> {
    let mut notes = Vec::new();
    let expanded;
    let file = if inject::injects(file) {
        expanded = inject::expand(file, project, folder)?;
        notes.push(
            "Metadata Injection: the template was filled in from the Data Grid rows while importing; import again after changing them".into(),
        );
        if file.steps.iter().any(|s| {
            s.element
                .text_of("target_file")
                .is_some_and(|t| !t.trim().is_empty())
        }) {
            notes.push(
                "Metadata Injection: the filled template is not written to the target file".into(),
            );
        }
        &expanded
    } else {
        file
    };
    let folded = fold_file_names(file, &mut notes);
    let file = &folded;
    let mut problems = Vec::new();
    let mut steps = Vec::new();
    // Each Hop transform becomes one or more steps: (first, main, last).
    let mut spans: HashMap<&str, (String, String, String)> = HashMap::new();
    let connected: HashSet<&str> = file
        .enabled_hops()
        .flat_map(|h| [h.from.as_str(), h.to.as_str()])
        .chain(
            file.error_routes
                .iter()
                .flat_map(|(a, b)| [a.as_str(), b.as_str()]),
        )
        .collect();
    let mut order: Vec<&Step> = Vec::new();
    for s in &file.steps {
        if file.steps.len() > 1 && !connected.contains(s.name.as_str()) {
            notes.push(format!("{}: not connected to any hop; left out", s.name));
            continue;
        }
        order.push(s);
    }
    let config = project_values(project);
    let mut db = DbCtx {
        project,
        folder,
        connection_variables: env_values.iter().chain(&config).cloned().collect(),
        urls: Vec::new(),
        fed: file.enabled_hops().map(|h| h.to.clone()).collect(),
        incoming: {
            let mut m: std::collections::HashMap<String, Vec<String>> = Default::default();
            for h in file.enabled_hops() {
                let v = m.entry(h.to.clone()).or_default();
                if !v.contains(&h.from) {
                    v.push(h.from.clone());
                }
            }
            m
        },
        once_triggers: file
            .steps
            .iter()
            .filter_map(|step| {
                let mut incoming = file.enabled_hops().filter(|hop| hop.to == step.name);
                let source = file.step(&incoming.next()?.from)?;
                (incoming.next().is_none()
                    && file.enabled_hops().all(|hop| hop.to != source.name)
                    && source.type_id == "RowGenerator"
                    && yes(&source.element, "never_ending") != Some(true)
                    && source
                        .element
                        .text_of("limit")
                        .is_some_and(|v| v.trim() == "1")
                    && source
                        .element
                        .child("fields")
                        .is_none_or(|fields| fields.children_named("field").next().is_none()))
                .then(|| step.name.clone())
            })
            .collect(),
        integer_fields: integer_fields(file),
        typed_fields: typed_fields(file),
        formats: formats::incoming_formats(file),
        mapping_paths: Vec::new(),
    };
    let mut hops: Vec<HopDef> = Vec::new();
    let mut layout = Vec::new();
    for &s in &order {
        let converted = if let Some(guard) = guards.iter().find(|guard| guard.step == s.name) {
            notes.push(format!("{}: reviewed JavaScript is replaced by the selected strict year guard; field `{}`, year `{}`, {} footer markers; valid other years and listed footer rows are skipped, missing or invalid dates fail; verify changed behavior", s.name, guard.field, guard.year, guard.footer_values.len()));
            Ok(vec![StepDef {
                name: s.name.clone(),
                kind: StepKind::HopYearGuard {
                    field: guard.field.clone(),
                    year: guard.year.clone(),
                    footer_values: guard.footer_values.clone(),
                },
                note: None,
            }])
        } else {
            step(s, &mut notes, &mut db)
        };
        match converted.map(split_repeated) {
            Ok(mut v) => {
                place(s, &v, &mut layout);
                let first = v[0].name.clone();
                let last = v[v.len() - 1].name.clone();
                let main = v
                    .iter()
                    .find(|d| d.name == s.name)
                    .map_or(last.clone(), |d| d.name.clone());
                if let Some(description) = s
                    .element
                    .raw_text_of("description")
                    .filter(|text| !text.trim().is_empty())
                    && let Some(step) = v.iter_mut().find(|step| step.name == main)
                {
                    step.note = Some(match step.note.take() {
                        Some(note) if note != description => format!("{description}\n\n{note}"),
                        _ => description.to_string(),
                    });
                }
                for w in v.windows(2) {
                    hops.push(HopDef {
                        from: w[0].name.clone(),
                        to: w[1].name.clone(),
                        when: Route::Rows,
                    });
                }
                spans.insert(s.name.as_str(), (first, main, last));
                steps.append(&mut v);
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

    // Joins and lookups name the steps that feed them: the last step a
    // Hop transform became.
    for d in &mut steps {
        let last = |n: &mut String| {
            if let Some(span) = spans.get(n.as_str()) {
                *n = span.2.clone();
            }
        };
        match &mut d.kind {
            StepKind::Join { left, right, .. } => {
                last(left);
                last(right);
            }
            StepKind::Lookup { from, .. } => last(from),
            StepKind::Diff {
                reference, compare, ..
            } => {
                last(reference);
                last(compare);
            }
            StepKind::Append { head, tail, .. } => {
                last(head);
                last(tail);
            }
            StepKind::Switch { cases, default, .. } => {
                // Rows go to the first step a target became.
                let first = |n: &mut String| {
                    if let Some(span) = spans.get(n.as_str()) {
                        *n = span.0.clone();
                    }
                };
                for (_, t) in cases.iter_mut() {
                    first(t);
                }
                if let Some(d) = default {
                    first(d);
                }
            }
            _ => {}
        }
    }

    // Hops between transforms, with the filter and error routes.
    let mut distribute = std::collections::BTreeSet::new();
    for h in file.enabled_hops() {
        let (Some(from), Some(to)) = (spans.get(h.from.as_str()), spans.get(h.to.as_str())) else {
            continue;
        };
        let src = file.step(&h.from).expect("listed");
        let mut when = Route::Rows;
        let is_error = file
            .error_routes
            .iter()
            .any(|(a, b)| *a == h.from && *b == h.to);
        if is_error {
            // Hop's hop to the error target is the error route.
            when = Route::Error;
            let named = file.error_fields.iter().find(|e| e.source == h.from);
            let mut columns: Vec<(String, String)> = Vec::new();
            if let Some(n) = named {
                let timestamp_reason = hop_timestamp_error_description(src, n);
                for (name, expr) in [
                    (&n.count, "1"),
                    (&n.descriptions, ERROR_REASON),
                    (&n.fields, "error_column"),
                ] {
                    if let Some(name) = name {
                        columns.push((
                            name.clone(),
                            if expr == ERROR_REASON {
                                timestamp_reason.clone().unwrap_or_else(|| expr.to_string())
                            } else {
                                expr.to_string()
                            },
                        ));
                    }
                }
            }
            if columns.is_empty() && named.and_then(|n| n.codes.as_ref()).is_none() {
                notes.push(format!(
                    "{}: error rows go to {} with the columns error_step, error_column and error_reason",
                    h.from, h.to
                ));
                hops.push(HopDef {
                    from: from.1.clone(),
                    to: to.0.clone(),
                    when,
                });
                continue;
            }
            // Hop's error fields, from ours. A Data validator's codes come
            // from the description of the validation that failed.
            let calc = format!("{} (error fields)", h.from);
            let codes = format!("{} (error codes)", h.from);
            let remove = format!("{} (error fields 2)", h.from);
            let mut map = None;
            if let Some(name) = named.and_then(|n| n.codes.clone()) {
                let known = error_codes(src);
                if src.type_id == "SelectValues" {
                    // Hop SelectValues sends every routed error with SELECT001.
                    columns.push((name, "'SELECT001'".into()));
                } else if known.is_empty() {
                    notes.push(format!(
                        "{}: Hop's error codes are not known; `{name}` is empty",
                        h.from
                    ));
                    columns.push((name, "''".into()));
                } else {
                    map = Some(StepDef {
                        name: codes.clone(),
                        kind: StepKind::Map {
                            column: ERROR_REASON.into(),
                            to: Some(name),
                            values: known,
                            default: None,
                        },
                        note: None,
                    });
                }
            }
            let drop: Vec<String> = hoppin_engine::definition::ERROR_COLUMNS
                .iter()
                .filter(|c| !columns.iter().any(|(n, _)| n == *c))
                .map(|c| c.to_string())
                .collect();
            steps.push(StepDef {
                name: calc.clone(),
                kind: StepKind::Calc { columns },
                note: None,
            });
            let mut last = calc.clone();
            if let Some(m) = map {
                steps.push(m);
                hops.push(HopDef {
                    from: calc.clone(),
                    to: codes.clone(),
                    when: Route::Rows,
                });
                last = codes;
            }
            steps.push(StepDef {
                name: remove.clone(),
                kind: StepKind::Remove { columns: drop },
                note: None,
            });
            hops.push(HopDef {
                from: from.1.clone(),
                to: calc,
                when,
            });
            hops.push(HopDef {
                from: last,
                to: remove.clone(),
                when: Route::Rows,
            });
            hops.push(HopDef {
                from: remove,
                to: to.0.clone(),
                when: Route::Rows,
            });
            continue;
        }
        if src.type_id == "FilterRows" {
            if src.element.text_of("send_false_to") == Some(h.to.as_str()) {
                when = Route::False;
            } else if src.element.text_of("send_true_to") == Some(h.to.as_str()) {
                when = Route::True;
            }
        }
        hops.push(HopDef {
            from: from.2.clone(),
            to: to.0.clone(),
            when,
        });
    }
    // A Hop transform that became a chain of joins (Join rows with more
    // than two inputs): each input goes to the join that reads it.
    for h in &mut hops {
        let reads = |d: &StepDef| match &d.kind {
            StepKind::Join { left, right, .. } => *left == h.from || *right == h.from,
            _ => true,
        };
        if let Some(target) = steps.iter().find(|d| d.name == h.to)
            && !reads(target)
            && let Some(other) = steps
                .iter()
                .find(|d| matches!(&d.kind, StepKind::Join { right, .. } if *right == h.from))
        {
            h.to = other.name.clone();
        }
    }
    for s in &file.steps {
        let main_out = file
            .enabled_hops()
            .filter(|h| h.from == s.name)
            .filter(|h| {
                !file
                    .error_routes
                    .iter()
                    .any(|(a, b)| *a == h.from && *b == h.to)
            })
            .filter(|h| {
                s.type_id != "FilterRows"
                    || ![
                        s.element.text_of("send_false_to"),
                        s.element.text_of("send_true_to"),
                    ]
                    .contains(&Some(h.to.as_str()))
            })
            .count();
        if main_out > 1
            && s.type_id != "SwitchCase"
            && s.element.text_of("distribute").is_none_or(|d| d != "N")
            && let Some(span) = spans.get(s.name.as_str())
        {
            distribute.insert(span.2.clone());
            notes.push(format!(
                "{}: rows are dealt out in turn to the next transforms (Hop: distribute); write `send = \"copy\"` to send every row to each",
                s.name
            ));
        }
    }
    pass_rows_on(&steps, &mut hops, &distribute, &spans);
    end_branches(&mut steps, &mut hops);
    let parameters = parameters(
        file, project, folder, &config, env_values, &db.urls, &mut notes,
    );
    // Hop's current-folder variables: the definition is written next to the
    // .hpl file, and relative paths are relative to it.
    let here = |s: &str| {
        let mut s = s.to_string();
        for v in [
            "${Internal.Entry.Current.Folder}",
            "${Internal.Pipeline.Filename.Directory}",
        ] {
            s = s.replace(&format!("{v}/"), "").replace(v, ".");
        }
        // Java's temporary folder: the system's, as `${HOPPIN_TEMP}`.
        s.replace("${java.io.tmpdir}", "${HOPPIN_TEMP}")
    };
    for st in &mut steps {
        replace_text(&mut st.kind, &here);
    }
    // A password in an sftp:// file name stays out of the definition.
    let had_password = std::cell::Cell::new(false);
    let strip = |s: &str| match sftp_password(s) {
        Some(clean) => {
            had_password.set(true);
            clean
        }
        None => s.to_string(),
    };
    for st in &mut steps {
        replace_text(&mut st.kind, &strip);
    }
    if had_password.get() {
        notes.push(
            "an sftp:// file name had a password; it is not written to the file: set HOPPIN_SFTP_PASSWORD, or sign in with a key (HOPPIN_SFTP_KEY)".into(),
        );
    }
    notes.extend(order.iter().filter_map(|s| amounts::note(s)));
    for st in &steps {
        if let Some(feature) = st.kind.missing_feature() {
            notes.push(format!(
                "{}: this build of Hoppin cannot run it (install with `--features {feature}`){MISSING_FEATURE}",
                st.name
            ));
        }
    }
    let _ = folder;

    Ok(Imported {
        definition: PipelineDef {
            name: file.name.clone(),
            description: None,
            tags: Vec::new(),
            fail_on_rejected: false,
            accept_findings: Vec::new(),
            parameters,
            steps,
            hops,
            distribute,
            layout,
            canvas_notes: crate::model::import_canvas_notes(file, &mut notes),
            setting_notes: Vec::new(),
            source_comments: crate::model::import_source_comments(
                file, project, folder, &mut notes,
            ),
        },
        notes,
    })
    .and_then(tidy)
}

/// `sftp://user:secret@host/x` → `sftp://user@host/x`; `None` when there is
/// no password.
fn sftp_password(s: &str) -> Option<String> {
    let rest = s.strip_prefix("sftp://")?;
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    let (auth, host) = authority.rsplit_once('@')?;
    let (user, _) = auth.split_once(':')?;
    Some(format!("sftp://{user}@{host}/{path}"))
}

/// Parameters of an imported file: its own, then the connection URLs, then
/// the project and environment variables that its steps use (never
/// secrets), then PROJECT_HOME.
#[allow(clippy::too_many_arguments)]
pub(crate) fn parameters(
    file: &HopFile,
    project: &Project,
    folder: &Path,
    config: &[(String, String)],
    env_values: &[(String, String)],
    urls: &[(String, String)],
    notes: &mut Vec<String>,
) -> Vec<(String, String)> {
    let mut endpoints = BTreeSet::new();
    for step in &file.steps {
        if step.type_id == "Rest"
            && let Some(url) = step.element.text_of("url")
        {
            crate::model::variables_in(url, &mut endpoints);
        }
    }
    loop {
        let before = endpoints.len();
        for (name, value) in file
            .parameters
            .iter()
            .filter_map(|p| p.default.as_deref().map(|value| (p.name.as_str(), value)))
            .chain(
                config
                    .iter()
                    .chain(env_values)
                    .map(|(name, value)| (name.as_str(), value.as_str())),
            )
        {
            if endpoints.contains(name) {
                crate::model::variables_in(value, &mut endpoints);
            }
        }
        if endpoints.len() == before {
            break;
        }
    }
    let mut parameters: Vec<(String, String)> = file
        .parameters
        .iter()
        .map(|p| {
            let default = p.default.clone().unwrap_or_default();
            let late_reference = default.starts_with("${")
                && default.ends_with('}')
                && !default[2..default.len() - 1].contains(['{', '}', ':']);
            if endpoints.contains(&p.name) && !late_reference {
                (p.name.clone(), String::new())
            } else {
                (p.name.clone(), default)
            }
        })
        .collect();
    let mut used: HashSet<String> = file
        .steps
        .iter()
        .flat_map(|s| s.variables.iter().cloned())
        .collect();
    for (k, v) in urls {
        if !parameters.iter().any(|(p, _)| p == k) {
            parameters.push((k.clone(), v.clone()));
        }
        let mut vars = std::collections::BTreeSet::new();
        crate::model::variables_in(v, &mut vars);
        used.extend(vars);
    }
    // Values that use other values (DB_FILE = "${PROJECT_HOME}/sales.db").
    loop {
        let before = used.len();
        for (k, v) in config.iter().chain(env_values) {
            if used.contains(k) {
                let mut vars = std::collections::BTreeSet::new();
                crate::model::variables_in(v, &mut vars);
                used.extend(vars);
            }
        }
        if used.len() == before {
            break;
        }
    }
    let mut secrets = Vec::new();
    for (k, v) in config.iter().chain(env_values) {
        if used.contains(k) && !parameters.iter().any(|(p, _)| p == k) {
            if is_secret(k) || endpoints.contains(k) {
                // Never copied into the file: it is read from the
                // environment when the pipeline runs.
                if !secrets.contains(k) {
                    secrets.push(k.clone());
                }
                continue;
            }
            parameters.push((k.clone(), v.clone()));
        }
    }
    for k in secrets {
        notes.push(format!(
            "{k} is not written to the file; set the environment variable {k} before `hoppin run`"
        ));
    }
    if used.contains("PROJECT_HOME") {
        // The project folder relative to the definition's own folder
        // (`${HOPPIN_DIR}/..`), so the files can move together.
        let root = hoppin_core::paths::canonicalize(&project.root)
            .unwrap_or_else(|_| project.root.clone());
        match folder.strip_prefix(&root) {
            Ok(rel) if !folder.as_os_str().is_empty() => {
                let up = rel.components().count();
                parameters.push((
                    "PROJECT_HOME".into(),
                    format!("${{HOPPIN_DIR}}{}", "/..".repeat(up)),
                ));
            }
            _ => {
                parameters.push((
                    "PROJECT_HOME".into(),
                    project.root.to_string_lossy().into_owned(),
                ));
                notes.push(format!(
                    "PROJECT_HOME is set to {}; change it under [parameters] if the files move",
                    project.root.display()
                ));
            }
        }
    }
    parameters
}

pub(crate) fn project_values(project: &Project) -> Vec<(String, String)> {
    if !project.has_config {
        return Vec::new();
    }
    let path = project.root.join("project-config.json");
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Vec::new();
    };
    json.pointer("/config/variables")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|v| {
                    Some((
                        v.get("name")?.as_str()?.to_string(),
                        v.get("value")
                            .and_then(|x| x.as_str())
                            .unwrap_or("")
                            .to_string(),
                    ))
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn is_secret(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    ["PASS", "PWD", "SECRET", "TOKEN", "KEY", "CREDENTIAL"]
        .iter()
        .any(|w| n.contains(w))
}

#[cfg(test)]
#[path = "../tests/unit/csv_enclosure_tests.rs"]
mod csv_enclosure_tests;

/// SFTP Put as an `sftp-upload` step.
fn sftp_put(s: &Step, notes: &mut Vec<String>, db: &DbCtx) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let t = |k: &str| e.text_of(k).map(str::trim).filter(|v| !v.is_empty());
    let yes = |k: &str| t(k).is_some_and(|v| v.eq_ignore_ascii_case("Y"));
    if yes("inputIsStream") {
        return Err("sending a field's content rather than a file is not supported yet".into());
    }
    let server = crate::import_wf::sftp_server(s, notes, db)?;
    let after = match t("aftersftpput").unwrap_or("nothing") {
        v if v.eq_ignore_ascii_case("nothing") => hoppin_engine::sftp_upload::After::Keep,
        v if v.eq_ignore_ascii_case("delete") => hoppin_engine::sftp_upload::After::Delete,
        v if v.eq_ignore_ascii_case("move") => hoppin_engine::sftp_upload::After::MoveTo(
            t("destinationfolderFieldName")
                .ok_or("no field for the folder to move to")?
                .to_string(),
        ),
        other => return Err(format!("`{other}` after sending is not supported yet")),
    };
    if !yes("createRemoteFolder") {
        notes.push(format!(
            "{}: missing folders on the server are created",
            s.name
        ));
    }
    if yes("addFilenameToResult") {
        notes.push(format!(
            "{}: sent file names are not added to the workflow result",
            s.name
        ));
    }
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::SftpUpload(Box::new(hoppin_engine::sftp_upload::SftpUploadOptions {
            host: server.host,
            port: server.port,
            user: server.user,
            password: server.password,
            source: t("sourceFileFieldName")
                .ok_or("no field for the file to send")?
                .to_string(),
            folder: t("remoteDirectoryFieldName")
                .ok_or("no field for the folder on the server")?
                .to_string(),
            name: t("remoteFilenameFieldName").map(str::to_string),
            after,
        })),
        note: None,
    }])
}

fn step(s: &Step, notes: &mut Vec<String>, db: &mut DbCtx) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let one = |kind: StepKind| {
        Ok(vec![StepDef {
            name: s.name.clone(),
            kind,
            note: None,
        }])
    };
    if matches!(s.type_id.as_str(), "GroupBy" | "MemoryGroupBy") {
        return crate::import_std::group_by(s, &db.integer_fields, notes);
    }
    if s.type_id == "ConcatFields" {
        return crate::import_std::concat_fields(s, notes, db.formats.get(&s.name));
    }
    if let Some(r) = crate::import_std::standard(s, notes) {
        return r;
    }
    if s.type_id == "SimpleMapping" {
        return simple_mapping(s, notes, db);
    }
    if s.type_id == "EnhancedJsonOutput" {
        let config = enhanced_json(s)?;
        return match e.text_of("operation_type") {
            Some("outputvalue") => one(StepKind::JsonGroup(Box::new(config))),
            Some("writetofile") => {
                if yes(e, "addtoresult") == Some(true) { return Err("adding the JSON file to the result is not supported yet".into()); }
                if e.text_of("encoding").is_some_and(|enc| !enc.eq_ignore_ascii_case("UTF-8") && !enc.eq_ignore_ascii_case("UTF8")) {
                    return Err("JSON file output supports UTF-8 only".into());
                }
                if yes(e, "newline_delimited") == Some(true) && !e.text_of("encoding").is_some_and(|enc| enc.eq_ignore_ascii_case("UTF-8")) {
                    return Err("newline-delimited JSON in Hop requires explicit UTF-8 encoding".into());
                }
                let file = e.child("file").ok_or("no JSON file settings")?;
                for flag in ["append", "split", "haspartno", "add_date", "add_time"] {
                    if yes(file, flag) == Some(true) { return Err(format!("JSON file option {flag} is not supported yet")); }
                }
                if file.text_of("split_output_after").is_some_and(|n| n.trim() != "0") { return Err("splitting JSON files is not supported yet".into()); }
                let path = file_name(e).ok_or("no JSON file name")?;
                if yes(file, "create_parent_folder") != Some(true) {
                    notes.push(format!("{}: Hoppin creates the output folder if it is missing", s.name));
                }
                let key_elements = e.child("key_fields").map(|keys| keys.children_named("key_field").map(|k| {
                    k.text_of("key_field_element").or_else(|| k.text_of("key_field_name")).unwrap_or("").to_string()
                }).collect()).unwrap_or_default();
                one(StepKind::JsonGroupFile { file: path, config: Box::new(config), key_elements, newline: yes(e, "newline_delimited") == Some(true), create_empty: yes(file, "doNotOpenNewFileInit") != Some(true) })
            }
            _ => Err("Enhanced JSON Output supports output value or file output; combined output is not supported yet".into()),
        };
    }
    if s.type_id == "MaskFields" {
        return one(StepKind::Mask(Box::new(mask_fields(s, db)?)));
    }
    let mut note = |text: String| notes.push(format!("{}: {text}", s.name));
    match s.type_id.as_str() {
        "CSVInput" | "CsvInput" | "TextFileInput" | "TextFileInput2" | "TextFileOutput" => {
            text::step(s, notes, db.formats.get(&s.name))
        }
        "JsonInput"
        | "YamlInput"
        | "JsonNormalizeInput"
        | "ExcelInput"
        | "ParquetFileOutput"
        | "ParquetFileInput"
        | "TypeExitExcelWriterTransform" => files::step(s, notes),
        "Constant" | "Delay" | "KafkaProducerOutput" => other::step(s),
        "TableInput"
        | "DBJoin"
        | "ExecSql"
        | "ExecSQL"
        | "ExecSqlRow"
        | "DBLookup"
        | "DimensionLookup"
        | "CombinationLookup"
        | "TableOutput"
        | "PGBulkLoader"
        | "MySqlBulkLoader"
        | "MsSqlServerBulkLoader"
        | "InsertUpdate"
        | "Update"
        | "Delete"
        | "SynchronizeAfterMerge" => database::step(s, notes, db),
        "SelectValues" => select_values(s, notes, db.formats.get(&s.name), &db.typed_fields),
        "JoinRows" => join_rows(s, db),
        "AdvancedXMLOutput" => crate::import_xml::advanced(s, notes),
        "XMLOutput" => crate::import_xml::plain(s, notes),
        "Neo4jCypherOutput" => graph::cypher(s, notes, db),
        "Neo4jCypherBuilder" => graph::builder(s, notes, db),
        "Neo4JOutput" => graph::output(s, notes, db),
        "LDAPInput" => directory::input(s, notes),
        "LDAPOutput" => directory::output(s, notes, db),
        "MongoDbInput" => mongo::input(s, notes, db),
        "MongoDbOutput" => mongo::output(s, notes, db),
        "MongoDbDelete" => mongo::delete(s, notes, db),
        "Neo4jGraphOutput" => graph::graph_output(s, notes, db),
        "LoadFileInput" => load_file_input(s, notes),
        "PropertyInput" => property_input(s),
        "FilterRows" => {
            let c = e
                .child("compare")
                .and_then(|c| c.child("condition"))
                .ok_or("no condition")?;
            let condition = condition(c)?;
            one(StepKind::Filter { condition })
        }
        "Dummy" => one(StepKind::Pass),
        "SFTPPut" => sftp_put(s, notes, db),
        "GetVariable" => get_variable(s, db.fed.contains(&s.name)),
        "SystemInfo" => system_info(s, db.fed.contains(&s.name), &mut note),
        "GetFileNames" => get_file_names(s, &mut note),
        "Rest" => rest(s, &mut note),
        "Http" | "HttpPost" => http_client(s, s.type_id == "HttpPost", &mut note),
        "SetVariable" => set_variable(s, &mut note),
        "getXMLData" => get_xml_data(s, &mut note),
        "PipelineExecutor" | "WorkflowExecutor" => executor(s, db.project, &mut note),
        "KafkaConsumer" => kafka_consumer(s, db, &mut note),
        "ScriptValueMod" => script_values(s, &mut note),
        "DataSetInput" => data_set_input(s, db),
        "DataSetOutput" => data_set_output(s, db),
        other => Err(match crate::catalog::transform(other).ready_after() {
            Some(p) if p > 1 => format!("planned for roadmap Phase {p}"),
            None => crate::catalog::transform(other).label(),
            _ => "not supported by import yet".into(),
        }),
    }
}

/// A JSONPath of the form `$.a.b[*].c.d` (or `$[*].c`): (`a.b`, `c.d`).
fn json_path(path: &str) -> Option<(String, Option<String>, String)> {
    // `$.data.*.name` reads array elements, as `[*]`; over an object the
    // run stops with an error instead.
    let normal;
    let path = if path.contains(".*.") && !path.contains("..") {
        normal = path.replace(".*.", "[*].");
        &normal
    } else {
        path
    };
    let rest = path.strip_prefix('$')?;
    let Some((prefix, column)) = rest.split_once("[*]") else {
        // `$.headers.Test`: the document is one object, one row.
        let column = rest.strip_prefix('.')?;
        let ok = !column.is_empty()
            && !column.contains(['[', ']', '*', '?', '(', '@'])
            && !column.contains("..");
        return ok.then(|| ("$".to_string(), None, column.to_string()));
    };
    let prefix = prefix.strip_prefix('.').unwrap_or(prefix);
    let column = column.strip_prefix('.')?;
    let ok = |s: &str| {
        !s.contains(['[', ']', '*', '?', '(', '@']) && !s.contains("..") && !s.starts_with('.')
    };
    // `lines[*].sku` inside each row: one row per line (`explode`).
    let (explode, column) = match column.split_once("[*]") {
        Some((inner, col)) => {
            let col = col.strip_prefix('.')?;
            if !ok(inner) || inner.is_empty() || !ok(col) || col.is_empty() {
                return None;
            }
            (Some(inner.to_string()), format!("{inner}.{col}"))
        }
        None => (None, column.to_string()),
    };
    (ok(prefix) && ok(&column) && !column.is_empty()).then(|| (prefix.to_string(), explode, column))
}

/// The file a Hop file input reads: one file, or one folder with a file
/// mask (a regular expression, turned into `*` and `?`).
#[cfg(test)]
#[path = "../tests/unit/recursive_input_tests.rs"]
mod recursive_input_tests;

#[cfg(test)]
#[path = "../tests/unit/excel_start_offset_tests.rs"]
mod excel_start_offset_tests;

/// Refuse Text File Input options whose omission could change rows or failures.
#[cfg(test)]
#[path = "../tests/unit/text_input_safety_tests.rs"]
mod text_input_safety_tests;

#[cfg(test)]
#[path = "../tests/unit/condition_order_tests.rs"]
mod condition_order_tests;

pub fn condition(c: &Element) -> Result<String, String> {
    let negated = yes(c, "negated").unwrap_or(false);
    let inner = if let Some(list) = c.child("conditions").filter(|l| !l.children.is_empty()) {
        let mut text: Option<String> = None;
        for sub in list.children_named("condition") {
            let part = condition(sub)?;
            text = Some(match text {
                None => format!("({part})"),
                Some(previous) => {
                    let operator = match sub.text_of("operator").unwrap_or("AND") {
                        "AND" => "and",
                        "OR" => "or",
                        "AND NOT" => "and not",
                        "OR NOT" => "or not",
                        op => return Err(format!("condition operator {op} is not supported")),
                    };
                    format!("({previous} {operator} ({part}))")
                }
            });
        }
        text.ok_or("a condition group without conditions")?
    } else {
        let func = c.text_of("function").unwrap_or("=");
        if func == "TRUE" {
            return Ok(if negated {
                "false".into()
            } else {
                "true".into()
            });
        }
        let left = c
            .text_of("leftvalue")
            .ok_or("a condition without a field")?;
        let right = match c.text_of("rightvalue") {
            Some(f) => column(f),
            None => {
                let v = c.child("value");
                let text = v.and_then(|v| v.text_of("text")).unwrap_or("");
                let ty = v.and_then(|v| v.text_of("type")).unwrap_or("String");
                literal(text, ty)
            }
        };
        let l = column(left);
        // Hop orders NULL below every value, and two NULLs are equal.
        let by_field = c.text_of("rightvalue").is_some();
        match func {
            "<>" if by_field => format!(
                "({l} <> {right} or ({l} is null and {right} is not null) or ({l} is not null and {right} is null))"
            ),
            "<>" => format!("({l} is null or {l} <> {right})"),
            "=" if by_field => format!("({l} = {right} or ({l} is null and {right} is null))"),
            ">" if by_field => format!("({l} > {right} or ({l} is not null and {right} is null))"),
            ">=" if by_field => format!("({l} >= {right} or {right} is null)"),
            "=" | "<" | "<=" | ">" | ">=" => format!("{l} {func} {right}"),
            "IS NULL" => format!("{l} is null"),
            "IS NOT NULL" => format!("{l} is not null"),
            "CONTAINS" => format!("{l} contains {right}"),
            "STARTS WITH" => format!("{l} starts with {right}"),
            "ENDS WITH" => format!("{l} ends with {right}"),
            "IN LIST" => {
                let text = c
                    .child("value")
                    .and_then(|v| v.text_of("text"))
                    .unwrap_or("");
                let items: Vec<String> = text.split(';').map(|t| literal(t, "String")).collect();
                format!("{l} in ({})", items.join(", "))
            }
            other => return Err(format!("condition function {other} is not supported yet")),
        }
    };
    Ok(if negated {
        format!("not ({inner})")
    } else {
        inner
    })
}

pub(crate) fn column(name: &str) -> String {
    let plain = !name.is_empty()
        && !name
            .chars()
            .any(|c| c.is_whitespace() || "=<>!(),\"'`".contains(c))
        && !name.starts_with(['+', '-', '*', '/', '%', '|'])
        && ![
            "and", "or", "not", "is", "in", "null", "true", "false", "contains", "starts", "ends",
            "with", "case", "when", "then", "else", "end",
        ]
        .contains(&name.to_ascii_lowercase().as_str())
        && !name
            .chars()
            .all(|c| c.is_ascii_digit() || c == '.' || c == '-');
    if plain {
        name.to_string()
    } else {
        format!("`{}`", name.replace('`', "``"))
    }
}

pub(crate) fn literal(text: &str, ty: &str) -> String {
    let numeric =
        matches!(ty, "Integer" | "Number" | "BigNumber") && hoppin_core_decimal(text.trim());
    if numeric {
        text.trim().to_string()
    } else {
        format!("\"{}\"", text.replace('"', "\"\""))
    }
}

fn hoppin_core_decimal(s: &str) -> bool {
    let s = s.strip_prefix('-').unwrap_or(s);
    !s.is_empty()
        && s.chars().all(|c| c.is_ascii_digit() || c == '.')
        && s.chars().filter(|c| *c == '.').count() <= 1
}

const ERROR_REASON: &str = hoppin_engine::definition::ERROR_COLUMNS[2];

/// Reproduce the common Java JDBC-format error only when the generated
/// Select Values transform has a single unrenamed timestamp conversion.
/// Other errors keep their original Hoppin diagnostic.
fn hop_timestamp_error_description(s: &Step, fields: &crate::model::ErrorFields) -> Option<String> {
    if s.type_id != "SelectValues" || fields.descriptions.is_none() {
        return None;
    }
    let settings = s.element.child("fields")?;
    if settings.children_named("field").next().is_some()
        || settings.children_named("remove").next().is_some()
    {
        return None;
    }
    let mut metas = settings.children_named("meta");
    let meta = metas.next()?;
    if metas.next().is_some()
        || meta.text_of("type") != Some("Timestamp")
        || meta
            .text_of("trim_type")
            .is_some_and(|trim| !trim.eq_ignore_ascii_case("none"))
    {
        return None;
    }
    let mask = meta.text_of("conversion_mask")?;
    // A year outside quoted literals requires digits in Java's formatter;
    // without it, an alphabetic value could still parse with a literal mask.
    let mut quoted = false;
    let mut chars = mask.chars().peekable();
    let mut numeric_year = false;
    while let Some(c) = chars.next() {
        if c == '\'' {
            if chars.peek() == Some(&'\'') {
                chars.next();
            } else {
                quoted = !quoted;
            }
        } else if !quoted && c == 'y' {
            numeric_year = true;
        }
    }
    if !numeric_year || hoppin_engine::funcs::check_date_pattern(mask).is_err() {
        return None;
    }
    let name = meta.text_of("name")?.trim();
    if name.is_empty()
        || meta
            .text_of("rename")
            .is_some_and(|rename| !rename.trim().is_empty() && rename != name)
        || hoppin_engine::definition::ERROR_COLUMNS.contains(&name)
        || [
            &fields.count,
            &fields.descriptions,
            &fields.fields,
            &fields.codes,
        ]
        .iter()
        .any(|field| field.as_deref() == Some(name))
        || fields.count.as_deref() == Some(ERROR_REASON)
    {
        return None;
    }
    let value = column(name);
    let lit = |s: &str| literal(s, "String");
    let internal_prefix = lit(&format!("{name}: hop_to_timestamp(): column `{name}` is `"));
    let internal_suffix = lit("`, which does not match the pattern");
    // Hop's Const.CR uses the line separator of the JVM's host.
    let nl = if cfg!(windows) { "\r\n" } else { "\n" };
    let hop_prefix = lit(&format!(
        "{nl}{nl}{name} Timestamp : couldn't convert string ["
    ));
    let hop_suffix = lit(&format!(
        "] to a timestamp, expecting format [yyyy-mm-dd hh:mm:ss.ffffff]{nl}Timestamp format must be yyyy-mm-dd hh:mm:ss[.fffffffff]{nl}{nl}"
    ));
    Some(format!(
        "if(regex_match({value}, '^[A-Za-z ]+$') and {ERROR_REASON} = concat({internal_prefix}, {value}, {internal_suffix}), concat({hop_prefix}, {value}, {hop_suffix}), {ERROR_REASON})"
    ))
}

/// A Data validator's error codes by the description its validations give
/// (only validations with both).
fn error_codes(s: &Step) -> Vec<(String, String)> {
    if s.type_id != "Validator" {
        return Vec::new();
    }
    let mut out: Vec<(String, String)> = Vec::new();
    for v in s.element.children_named("validator_field") {
        let (Some(d), Some(c)) = (v.text_of("error_description"), v.text_of("error_code")) else {
            continue;
        };
        let (d, c) = (d.trim(), c.trim());
        if !d.is_empty() && !c.is_empty() && !out.iter().any(|(k, _)| k == d) {
            out.push((d.to_string(), c.to_string()));
        }
    }
    out
}

#[cfg(test)]
#[path = "../tests/unit/hop_text_output_formats_tests.rs"]
mod hop_text_output_formats_tests;

#[cfg(test)]
#[path = "../tests/unit/hop_text_output_safety_tests.rs"]
mod hop_text_output_safety_tests;

#[cfg(test)]
#[path = "../tests/unit/import_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../tests/unit/get_file_names_tests.rs"]
mod get_file_names_tests;

#[cfg(test)]
#[path = "../tests/unit/import_delay_import_tests.rs"]
mod delay_import_tests;
