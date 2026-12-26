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
pub(crate) use context::{DbCtx, HopTypes, connection_parameter};
use data::{data_set_input, data_set_output, enhanced_json, mask_fields};
use finish::{
    declared_types, end_branches, fold_file_names, integer_fields, pass_rows_on, place,
    split_repeated, tidy, typed_fields, yes,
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
        declared: declared_types(file),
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
#[path = "csv_enclosure_tests.rs"]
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
    if s.type_id == "Calculator" {
        return crate::import_std::calculator(s, notes, &db.declared);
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
        | "SnowflakeBulkLoader"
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
            let condition = condition_typed(c, &db.declared)?;
            one(StepKind::Filter { condition })
        }
        "Dummy" => one(StepKind::Pass),
        "SFTPPut" => sftp_put(s, notes, db),
        "GetVariable" => get_variable(s, db.fed.contains(&s.name)),
        "SystemInfo" => system_info(s, db.fed.contains(&s.name), &mut note),
        "GetFileNames" => get_file_names(s, &mut note),
        "Rest" => rest(s, db.project, &mut note),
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
#[path = "recursive_input_tests.rs"]
mod recursive_input_tests;

#[cfg(test)]
#[path = "excel_start_offset_tests.rs"]
mod excel_start_offset_tests;

/// Refuse Text File Input options whose omission could change rows or failures.
#[cfg(test)]
#[path = "text_input_safety_tests.rs"]
mod text_input_safety_tests;

#[cfg(test)]
#[path = "condition_order_tests.rs"]
mod condition_order_tests;

pub fn condition(c: &Element) -> Result<String, String> {
    condition_typed(c, &Default::default())
}

/// [`condition`] knowing the fields' declared types: Hop compares in the
/// type of the left field.
fn condition_typed(
    c: &Element,
    types: &std::collections::HashMap<String, String>,
) -> Result<String, String> {
    let negated = yes(c, "negated").unwrap_or(false);
    let inner = if let Some(list) = c.child("conditions").filter(|l| !l.children.is_empty()) {
        let mut text: Option<String> = None;
        for sub in list.children_named("condition") {
            let part = condition_typed(sub, types)?;
            text = Some(match text {
                None => format!("({part})"),
                Some(previous) if sub.text_of("operator") == Some("XOR") => {
                    format!("(({previous} or ({part})) and not ({previous} and ({part})))")
                }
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
        let is = |f: &str, t: &str| types.get(f).is_some_and(|x| x == t);
        let textual = is(left, "String");
        let right = match c.text_of("rightvalue") {
            // Text compared with an Integer field: its digits.
            Some(f) if textual && is(f, "Integer") => format!("to_text({})", column(f)),
            Some(f) => column(f),
            None => {
                let v = c.child("value");
                let text = v.and_then(|v| v.text_of("text")).unwrap_or("");
                let ty = v.and_then(|v| v.text_of("type")).unwrap_or("String");
                // The constant is stored as the text of its own type,
                // which is what a String field is compared with.
                literal(text, if textual { "String" } else { ty })
            }
        };
        let l = column(left);
        // Hop orders NULL below every value, and two NULLs are equal.
        let by_field = c.text_of("rightvalue").is_some();
        match func {
            "<>" if by_field => format!(
                "({l} <> {right} or ({l} is null and {right} is not null) or ({l} is not null and {right} is null))"
            ),
            // Hop reads an empty text value as no value, on either side.
            "<>" if right == "\"\"" => format!("({l} is not null and {l} <> {right})"),
            "=" if right == "\"\"" => format!("({l} is null or {l} = {right})"),
            "<>" => format!("({l} is null or {l} <> {right})"),
            "=" if by_field => format!("({l} = {right} or ({l} is null and {right} is null))"),
            ">" if by_field => format!("({l} > {right} or ({l} is not null and {right} is null))"),
            ">=" if by_field => format!("({l} >= {right} or {right} is null)"),
            "=" | "<" | "<=" | ">" | ">=" => format!("{l} {func} {right}"),
            // A regular expression that must match the whole value. LIKE
            // also reads `%` as any text and `?` as any one character.
            "LIKE" | "REGEXP" if by_field => {
                return Err(format!(
                    "condition function {func} against a field is not supported yet"
                ));
            }
            "LIKE" | "REGEXP" => {
                let mut pattern = c
                    .child("value")
                    .and_then(|v| v.text_of("text"))
                    .unwrap_or("")
                    .to_string();
                if func == "LIKE" {
                    pattern = pattern.replace('%', ".*").replace('?', ".");
                }
                format!(
                    "({l} is not null and regex_match({l}, {}))",
                    literal(&format!("^(?:{pattern})$"), "String")
                )
            }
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
#[path = "hop_text_output_formats_tests.rs"]
mod hop_text_output_formats_tests;

#[cfg(test)]
#[path = "hop_text_output_safety_tests.rs"]
mod hop_text_output_safety_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml;

    #[test]
    fn select_timestamp_formats_common_jdbc_errors_and_keeps_other_reasons() {
        use hoppin_core::data::Value;
        use hoppin_engine::runner::{self, Capture, RunOptions};
        use std::sync::Arc;
        let input = r#"<pipeline><info><name>select errors</name></info>
          <order><hop><from>input</from><to>convert</to><enabled>Y</enabled></hop><hop><from>convert</from><to>errors</to><enabled>Y</enabled></hop></order>
          <transform><name>input</name><type>DataGrid</type><fields><field><name>x</name><type>String</type></field></fields><data><line><item>I am not a timestamp</item></line><line><item>null</item></line><line><item>2026-99-99 99:99:99</item></line></data></transform>
          <transform><name>convert</name><type>SelectValues</type><fields><meta><name>x</name><rename>x</rename><type>Timestamp</type><conversion_mask>MM-dd-yyyy HH:mm:ss</conversion_mask></meta></fields></transform>
          <transform><name>errors</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>unused</name><extention>csv</extention></file></transform>
          <transform_error_handling><error><source_transform>convert</source_transform><target_transform>errors</target_transform><is_enabled>Y</is_enabled><nr_valuename>n</nr_valuename><descriptions_valuename>description</descriptions_valuename><fields_valuename>field</fields_valuename><codes_valuename>code</codes_valuename></error></transform_error_handling>
        </pipeline>"#;
        let file = HopFile::parse(input.as_bytes()).unwrap();
        assert!(
            hop_timestamp_error_description(file.step("convert").unwrap(), &file.error_fields[0])
                .is_some()
        );
        let renamed = HopFile::parse(
            input
                .replace("<rename>x</rename>", "<rename>renamed</rename>")
                .as_bytes(),
        )
        .unwrap();
        assert!(
            hop_timestamp_error_description(
                renamed.step("convert").unwrap(),
                &renamed.error_fields[0]
            )
            .is_none()
        );
        let collision = HopFile::parse(
            input
                .replace(
                    "<nr_valuename>n</nr_valuename>",
                    "<nr_valuename>x</nr_valuename>",
                )
                .as_bytes(),
        )
        .unwrap();
        assert!(
            hop_timestamp_error_description(
                collision.step("convert").unwrap(),
                &collision.error_fields[0]
            )
            .is_none()
        );
        let literal_year =
            HopFile::parse(input.replace("MM-dd-yyyy HH:mm:ss", "'yyyy'").as_bytes()).unwrap();
        assert!(
            hop_timestamp_error_description(
                literal_year.step("convert").unwrap(),
                &literal_year.error_fields[0]
            )
            .is_none()
        );
        let trimmed = HopFile::parse(
            input
                .replace(
                    "<type>Timestamp</type>",
                    "<type>Timestamp</type><trim_type>both</trim_type>",
                )
                .as_bytes(),
        )
        .unwrap();
        assert!(
            hop_timestamp_error_description(
                trimmed.step("convert").unwrap(),
                &trimmed.error_fields[0]
            )
            .is_none()
        );
        let folder = std::env::temp_dir();
        let imported = convert(&file, &Project::find(&folder), &folder, &[]).unwrap();
        let definition = hoppin_engine::definition::parse(&imported.definition.to_toml()).unwrap();
        let capture = Arc::new(Capture::new("errors"));
        runner::run(
            &definition,
            &RunOptions {
                base_dir: folder,
                capture: Some(capture.clone()),
                ..Default::default()
            },
        )
        .unwrap();
        let schema = capture.schema.lock().unwrap().clone().unwrap();
        let rows = capture.rows.lock().unwrap();
        assert_eq!(rows.len(), 3);
        let at = |row: usize, name| rows[row][schema.index_of(name).unwrap()].clone();
        let nl = if cfg!(windows) { "\r\n" } else { "\n" };
        for (i, text) in ["I am not a timestamp", "null"].iter().enumerate() {
            let expected = format!(
                "{nl}{nl}x Timestamp : couldn't convert string [{text}] to a timestamp, expecting format [yyyy-mm-dd hh:mm:ss.ffffff]{nl}Timestamp format must be yyyy-mm-dd hh:mm:ss[.fffffffff]{nl}{nl}"
            );
            assert_eq!(at(i, "description"), Value::Text(expected));
            assert_eq!(at(i, "field"), Value::Text("x".into()));
            assert_eq!(at(i, "code"), Value::Text("SELECT001".into()));
        }
        assert!(
            at(2, "description")
                .to_string()
                .contains("does not match the pattern")
        );
    }

    #[test]
    fn select_values_error_route_preserves_hop_error_code() {
        let input = r#"<pipeline><info><name>select errors</name></info>
          <order><hop><from>input</from><to>convert</to><enabled>Y</enabled></hop><hop><from>convert</from><to>errors</to><enabled>Y</enabled></hop></order>
          <transform><name>input</name><type>DataGrid</type><fields><field><name>x</name><type>String</type></field></fields><data><line><item>bad</item></line></data></transform>
          <transform><name>convert</name><type>SelectValues</type><fields><meta><name>x</name><rename>x</rename><type>Timestamp</type><conversion_mask>MM-dd-yyyy HH:mm:ss</conversion_mask></meta></fields></transform>
          <transform><name>errors</name><type>Dummy</type></transform>
          <transform_error_handling><error><source_transform>convert</source_transform><target_transform>errors</target_transform><is_enabled>Y</is_enabled><codes_valuename>error_codes</codes_valuename></error></transform_error_handling>
        </pipeline>"#;
        let file = HopFile::parse(input.as_bytes()).unwrap();
        let folder = std::env::temp_dir();
        let imported = convert(&file, &Project::find(&folder), &folder, &[]).unwrap();
        let toml = imported.definition.to_toml();
        assert!(toml.contains("SELECT001"), "{toml}");
        assert!(toml.contains("hop_to_timestamp"), "{toml}");
        assert!(
            imported
                .notes
                .iter()
                .any(|n| n.contains("Java overflow normalization"))
        );
        assert!(
            !imported
                .notes
                .iter()
                .any(|n| n.contains("error codes are not known"))
        );
    }

    #[test]
    fn pipeline_import_retains_canvas_notes() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/hop/convert/売上変換.hpl");
        let xml = std::fs::read_to_string(&path).unwrap().replace("<notepads>", "<notepads><notepad><note>確認\n明細</note><xloc>48</xloc><yloc>64</yloc><width>220</width><height>60</height><fontbold>Y</fontbold></notepad>");
        let file = HopFile::parse(xml.as_bytes()).unwrap();
        let imported = convert(&file, &Project::find(&path), path.parent().unwrap(), &[]).unwrap();
        assert_eq!(imported.definition.canvas_notes[0].text, "確認\n明細");
        // The web editor shows every setting of this note.
        assert!(!imported.notes.iter().any(|n| n.contains("canvas note")));
        let saved = imported.definition.to_toml();
        let reopened = hoppin_engine::definition::parse(&saved).unwrap();
        assert_eq!(reopened.canvas_notes, imported.definition.canvas_notes);
        assert!(
            reopened.canvas_notes[0]
                .hop_source
                .as_ref()
                .unwrap()
                .contains("fontbold")
        );
    }

    #[test]
    fn hop_step_description_survives_conversion() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/hop/convert/売上変換.hpl");
        let xml = std::fs::read_to_string(&path).unwrap().replacen("<description/>", "<description>全体</description>", 1)
            .replace("<name>売上CSV</name>\n    <type>CSVInput</type>\n    <description/>", "<name>売上CSV</name>\n    <type>CSVInput</type>\n    <description>説明\n二行目 &amp; 注意 </description>");
        let file = HopFile::parse(xml.as_bytes()).unwrap();
        let imported = convert(&file, &Project::find(&path), path.parent().unwrap(), &[]).unwrap();
        let result = hoppin_engine::definition::parse(&imported.definition.to_toml()).unwrap();
        let note = &result
            .steps
            .iter()
            .find(|step| step.name == "売上CSV")
            .unwrap()
            .note;
        assert_eq!(note.as_deref(), Some("説明\n二行目 & 注意 "));
    }

    #[test]
    fn system_info_import_runs_as_source_and_per_input_row() {
        use hoppin_core::data::Value;
        use std::sync::Arc;
        let dir = std::env::temp_dir().join(format!("hoppin-system-info-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("system.hpl");
        let fields = [
            ("day_start", "today start"),
            ("day_end", "today end"),
            ("tomorrow", "tomorrow start"),
            ("month_start", "this month start"),
            ("month_end", "this month end"),
            ("now", "system date (variable)"),
        ]
        .into_iter()
        .map(|(name, kind)| format!("<field><name>{name}</name><type>{kind}</type></field>"))
        .collect::<String>();
        let run = |input: &str, input_hop: &str, fields: &str| {
            let xml = format!(
                r#"<pipeline><info><name>system</name></info><order>{input_hop}
<hop><from>info</from><to>out</to><enabled>Y</enabled></hop></order>{input}
<transform><name>info</name><type>SystemInfo</type><fields>{fields}</fields></transform>
<transform><name>out</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>out</name><extention>csv</extention></file></transform></pipeline>"#
            );
            let file = HopFile::parse(xml.as_bytes()).unwrap();
            let imported = convert(&file, &Project::find(&path), &dir, &[]).unwrap();
            let definition =
                hoppin_engine::definition::parse(&imported.definition.to_toml()).unwrap();
            let capture = Arc::new(hoppin_engine::runner::Capture::new("out"));
            let options = hoppin_engine::runner::RunOptions {
                base_dir: dir.clone(),
                capture: Some(capture.clone()),
                ..Default::default()
            };
            hoppin_engine::runner::run(&definition, &options).unwrap();
            let schema = capture.schema.lock().unwrap().clone().unwrap();
            let rows = capture.rows.lock().unwrap().clone();
            (schema, rows)
        };
        let (schema, rows) = run("", "", &fields);
        assert_eq!(rows.len(), 1);
        assert_eq!(
            schema
                .fields
                .iter()
                .map(|f| f.name.as_str())
                .collect::<Vec<_>>(),
            [
                "day_start",
                "day_end",
                "tomorrow",
                "month_start",
                "month_end",
                "now"
            ]
        );
        let timestamps: Vec<_> = rows[0]
            .iter()
            .map(|value| match value {
                Value::Timestamp(t) => *t,
                other => panic!("expected timestamp, got {other:?}"),
            })
            .collect();
        assert_eq!(
            (
                timestamps[0].hour,
                timestamps[0].minute,
                timestamps[0].second,
                timestamps[0].nanos
            ),
            (0, 0, 0, 0)
        );
        assert_eq!(timestamps[0].date, timestamps[1].date);
        assert_eq!(
            (
                timestamps[1].hour,
                timestamps[1].minute,
                timestamps[1].second,
                timestamps[1].nanos
            ),
            (23, 59, 59, 999_000_000)
        );
        assert!(timestamps[2].date > timestamps[0].date);
        assert_eq!(timestamps[3].date.day, 1);
        assert_eq!(timestamps[3].date.month, timestamps[4].date.month);
        assert_eq!((timestamps[4].hour, timestamps[4].nanos), (23, 999_000_000));
        assert_eq!(timestamps[5].nanos % 1_000_000, 0);
        let month_fields = [
            "last month start",
            "last month end",
            "this month start",
            "this month end",
            "next month start",
            "next month end",
        ]
        .into_iter()
        .enumerate()
        .map(|(i, kind)| format!("<field><name>m{i}</name><type>{kind}</type></field>"))
        .collect::<String>();
        let (_, month_rows) = run("", "", &month_fields);
        let months: Vec<_> = month_rows[0]
            .iter()
            .map(|value| match value {
                Value::Timestamp(t) => *t,
                other => panic!("expected timestamp, got {other:?}"),
            })
            .collect();
        for pair in months.as_chunks::<2>().0 {
            assert_eq!(pair[0].date.day, 1);
            assert_eq!(
                (pair[0].date.year, pair[0].date.month),
                (pair[1].date.year, pair[1].date.month)
            );
            assert!(pair[0] < pair[1]);
            assert_eq!(
                (pair[1].hour, pair[1].minute, pair[1].second, pair[1].nanos),
                (23, 59, 59, 999_000_000)
            );
        }
        assert!(months[0] < months[2] && months[2] < months[4]);
        let input = r#"<transform><name>grid</name><type>DataGrid</type><fields><field><name>item</name><type>String</type></field></fields><data><line><item>A</item></line><line><item>B</item></line></data></transform>"#;
        let hop = "<hop><from>grid</from><to>info</to><enabled>Y</enabled></hop>";
        let (_, rows) = run(
            input,
            hop,
            "<field><name>date</name><type>today start</type></field>",
        );
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0][0], Value::Text("A".into()));
        assert_eq!(rows[1][0], Value::Text("B".into()));
        let empty =
            r#"<transform><name>grid</name><type>RowGenerator</type><limit>1</limit></transform>"#;
        let (schema, rows) = run(
            empty,
            hop,
            "<field><name>row</name><type>today start</type></field>",
        );
        assert_eq!(schema.fields.len(), 1);
        assert_eq!(schema.fields[0].name, "row");
        assert!(matches!(rows[0][0], Value::Timestamp(_)));
        let unsupported = HopFile::parse(b"<pipeline><info><name>x</name></info><transform><name>info</name><type>SystemInfo</type><fields><field><name>t</name><type>system date (fixed)</type></field></fields></transform></pipeline>").unwrap();
        assert!(
            convert(&unsupported, &Project::find(&path), &dir, &[])
                .unwrap_err()
                .contains("system date (fixed)")
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn hop_canvas_positions_become_the_layout() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/hop/convert/売上変換.hpl");
        let d = import(&path, &[]).unwrap().definition;
        assert!(!d.layout.is_empty());
        for s in &d.steps {
            assert!(
                d.layout.iter().any(|(n, _)| n == &s.name),
                "{} has no place",
                s.name
            );
        }
        assert!(d.to_toml().contains("[layout]"));
    }

    /// Fixes found when Hop's unit tests were compared by type: fixed
    /// decimals in a data grid, an empty mapped value is NULL, a forced
    /// enclosure, and rounding with a number-to-text mask.
    #[test]
    fn hop_value_formats() {
        let dir = std::env::temp_dir().join(format!("hoppin-fmt-imp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let hpl = dir.join("fmt.hpl");
        std::fs::write(
            &hpl,
            r#"<pipeline><info><name>fmt</name></info>
<order><hop><from>grid</from><to>map</to><enabled>Y</enabled></hop>
<hop><from>map</from><to>join</to><enabled>Y</enabled></hop>
<hop><from>join</from><to>mask</to><enabled>Y</enabled></hop>
<hop><from>mask</from><to>out</to><enabled>Y</enabled></hop></order>
<transform><name>out</name><type>Dummy</type></transform>
<transform><name>grid</name><type>DataGrid</type>
  <fields><field><name>code</name><type>String</type></field>
  <field><name>price</name><type>Number</type><format>0.00</format></field></fields>
  <data><line><item>A</item><item>2.50</item></line></data></transform>
<transform><name>map</name><type>ValueMapper</type>
  <field_to_use>code</field_to_use><target_field>label</target_field>
  <fields><field><source_value>A</source_value><target_value/></field>
  <field><source_value>B</source_value><target_value>b</target_value></field></fields></transform>
<transform><name>join</name><type>ConcatFields</type>
  <ConcatFields><targetFieldName>line</targetFieldName><removeSelectedFields>N</removeSelectedFields></ConcatFields>
  <enclosure>#</enclosure><force_enclosure>Y</force_enclosure><separator>;</separator>
  <fields><field><name>code</name><type>String</type></field></fields></transform>
<transform><name>mask</name><type>SelectValues</type>
  <fields><select_unspecified>Y</select_unspecified>
  <meta><name>price</name><rename>price</rename><type>String</type>
  <conversion_mask>#.0</conversion_mask><roundingType>up</roundingType></meta></fields></transform>
</pipeline>"#,
        )
        .unwrap();
        let toml = import(&hpl, &[]).unwrap().definition.to_toml();
        for want in [
            r#"price = "decimal(38,2)""#,
            r#"label = "null_if(label, '')""#,
            r###"replace(to_text(code), "#", "##")"###,
            r#"price = "to_text(round_up(price, 1), 1)""#,
        ] {
            assert!(toml.contains(want), "{want} missing in\n{toml}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Hop's outputs pass their rows on, and a transform whose rows go
    /// nowhere drops them: both import as a pipeline Hoppin runs.
    #[test]
    fn rows_after_outputs_and_dead_ends() {
        let dir = std::env::temp_dir().join(format!("hoppin-ends-imp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let hpl = dir.join("ends.hpl");
        std::fs::write(
            &hpl,
            r#"<pipeline><info><name>ends</name></info>
<order><hop><from>grid</from><to>out</to><enabled>Y</enabled></hop>
<hop><from>out</from><to>count</to><enabled>Y</enabled></hop>
<hop><from>grid</from><to>keep</to><enabled>Y</enabled></hop></order>
<transform><name>grid</name><type>DataGrid</type><distribute>N</distribute>
  <fields><field><name>code</name><type>String</type></field></fields>
  <data><line><item>A</item></line><line><item>B</item></line></data></transform>
<transform><name>out</name><type>TextFileOutput</type><separator>,</separator>
  <header>Y</header><file><name>out</name><extention>csv</extention></file>
  <fields><field><name>code</name><type>String</type></field></fields></transform>
<transform><name>count</name><type>GroupBy</type><all_rows>N</all_rows>
  <fields><field><aggregate>n</aggregate><subject>code</subject><type>COUNT_ALL</type></field></fields></transform>
<transform><name>keep</name><type>SelectValues</type>
  <fields><field><name>code</name></field></fields></transform>
</pipeline>"#,
        )
        .unwrap();
        let d = import(&hpl, &[]).unwrap().definition;
        d.order().unwrap();
        let hop = |a: &str, b: &str| d.links().iter().any(|h| h.from == a && h.to == b);
        assert!(
            hop("grid", "out (columns)") && hop("grid", "count"),
            "{:?}",
            d.links()
        );
        assert!(!d.links().iter().any(|h| h.from == "out"));
        // Without a group, `count` is followed by the steps that drop its row
        // for no input.
        assert!(
            hop("count (drop row count)", "count (drop row count) (end)")
                && hop("keep", "keep (end)")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An input that reads the files a Get file names lists reads them
    /// itself; the listing transforms are left out.
    #[test]
    fn file_names_from_get_file_names() {
        let dir = std::env::temp_dir().join(format!("hoppin-fold-imp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let hpl = dir.join("fold.hpl");
        std::fs::write(
            &hpl,
            r#"<pipeline><info><name>fold</name></info>
<order><hop><from>list</from><to>only name</to><enabled>Y</enabled></hop>
<hop><from>only name</from><to>read</to><enabled>Y</enabled></hop>
<hop><from>read</from><to>out</to><enabled>Y</enabled></hop></order>
<transform><name>list</name><type>GetFileNames</type><description>一覧の説明</description>
  <file><name>data</name><filemask>.*\.csv</filemask></file></transform>
<transform><name>only name</name><type>SelectValues</type><description>選択の説明</description>
  <fields><field><name>filename</name></field></fields></transform>
<transform><name>read</name><type>TextFileInput2</type><description>読込の説明</description>
  <accept_filenames>Y</accept_filenames><accept_field>filename</accept_field>
  <file_type>CSV</file_type><separator>;</separator><header>Y</header>
  <fields><field><name>a</name><type>String</type></field></fields></transform>
<transform><name>out</name><type>Dummy</type></transform>
</pipeline>"#,
        )
        .unwrap();
        let d = import(&hpl, &[]).unwrap().definition;
        let note = d
            .steps
            .iter()
            .find(|s| s.name == "read")
            .unwrap()
            .note
            .as_deref()
            .unwrap();
        assert!(note.contains("読込の説明"));
        assert!(note.contains("一覧の説明"));
        assert!(note.contains("選択の説明"));
        let toml = d.to_toml();
        assert!(toml.contains(r#"file = "data/*.csv""#), "{toml}");
        assert!(
            !d.steps
                .iter()
                .any(|s| s.name == "list" || s.name == "only name"),
            "{toml}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn join_rows_becomes_cross_join_and_filter() {
        let dir = std::env::temp_dir().join(format!("hoppin-joinrows-imp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let hpl = dir.join("jr.hpl");
        std::fs::write(
            &hpl,
            r#"<pipeline><info><name>jr</name></info>
<order><hop><from>a</from><to>j</to><enabled>Y</enabled></hop>
<hop><from>b</from><to>j</to><enabled>Y</enabled></hop>
<hop><from>j</from><to>out</to><enabled>Y</enabled></hop></order>
<transform><name>a</name><type>DataGrid</type>
  <fields><field><name>x</name><type>Integer</type></field></fields>
  <data><line><item>1</item></line><line><item>3</item></line></data></transform>
<transform><name>b</name><type>DataGrid</type>
  <fields><field><name>lo</name><type>Integer</type></field></fields>
  <data><line><item>2</item></line></data></transform>
<transform><name>j</name><type>JoinRows</type><main>b</main>
  <compare><condition><negated>N</negated><leftvalue>x</leftvalue><function>&gt;</function><rightvalue>lo</rightvalue><conditions/></condition></compare></transform>
<transform><name>out</name><type>Dummy</type></transform>
</pipeline>"#,
        )
        .unwrap();
        let d = import(&hpl, &[]).unwrap().definition;
        let toml = d.to_toml();
        assert!(toml.contains(r#"how = "cross""#), "{toml}");
        assert!(toml.contains(r#"left = "b (types)""#), "{toml}");
        assert!(
            toml.contains(r#"condition = "(x > lo or (x is not null and lo is null))""#),
            "{toml}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn checksum_and_text_types() {
        let dir = std::env::temp_dir().join(format!("hoppin-checksum-imp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let hpl = dir.join("cs.hpl");
        std::fs::write(
            &hpl,
            r#"<pipeline><info><name>cs</name></info>
<order><hop><from>a</from><to>sum</to><enabled>Y</enabled></hop>
<hop><from>sum</from><to>out</to><enabled>Y</enabled></hop></order>
<transform><name>a</name><type>DataGrid</type>
  <fields><field><name>id</name><type>UUID</type></field><field><name>doc</name><type>JSON</type></field></fields>
  <data><line><item>6f1c</item><item>{}</item></line></data></transform>
<transform><name>sum</name><type>CheckSum</type><checksumtype>SHA-256</checksumtype>
  <fields><field><name>id</name></field><field><name>doc</name></field></fields>
  <resultType>hexadecimal</resultType><resultfieldName>h</resultfieldName></transform>
<transform><name>out</name><type>Dummy</type></transform>
</pipeline>"#,
        )
        .unwrap();
        let d = import(&hpl, &[]).unwrap().definition;
        let toml = d.to_toml();
        assert!(
            toml.contains(r#"h = "sha256(hop_to_string(id, 'java'), hop_to_string(doc, 'java'))""#),
            "{toml}"
        );
        assert!(!toml.contains("uuid"), "{toml}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "requires HOPPIN_HOP_TRANSFORMS pointing to the pinned Hop transforms project"]
    fn enhanced_json_official_grouping_golden() {
        use hoppin_core::data::{DataType, Field, Row, Schema, Value};
        use hoppin_engine::{Outcome, Transform};
        let project = std::path::PathBuf::from(
            std::env::var_os("HOPPIN_HOP_TRANSFORMS").expect("set HOPPIN_HOP_TRANSFORMS"),
        );
        let source = crate::model::HopFile::read(
            &project.join("0068-enhanced-json-output-grouping-unit-testing.hpl"),
        )
        .unwrap();
        let input =
            std::fs::read_to_string(project.join("datasets/input-enhanced-json-test.csv")).unwrap();
        for (step, golden) in [
            (
                "json array of multiple results",
                "golden-json-grouped-output.csv",
            ),
            (
                "single json result with value array",
                "golden-json-grouped-single-item-output.csv",
            ),
        ] {
            let config = enhanced_json(source.step(step).unwrap()).unwrap();
            let mut t = hoppin_engine::json_group::JsonGroup::new(config);
            t.output_schema(&Schema::new(vec![
                Field::new("group", DataType::String),
                Field::new("value", DataType::Integer),
            ]))
            .unwrap();
            let mut actual = Vec::new();
            for (i, line) in input.lines().skip(1).enumerate() {
                let (group, value) = line.split_once(',').unwrap();
                let row = Row {
                    row: i as u64 + 1,
                    values: vec![
                        Value::Text(group.into()),
                        Value::Int(value.parse().unwrap()),
                    ],
                };
                if let Outcome::Keep(row) = t.apply(row).unwrap() {
                    actual.push(row);
                }
            }
            actual.extend(t.finish().unwrap().map(Result::unwrap));
            let expected = std::fs::read_to_string(project.join("datasets").join(golden)).unwrap();
            let expected: Vec<_> = expected
                .lines()
                .skip(1)
                .map(|line| {
                    let (group, json) = line.split_once(',').unwrap();
                    (
                        group.trim().to_string(),
                        serde_json::from_str::<serde_json::Value>(&json.replace(';', ",")).unwrap(),
                    )
                })
                .collect();
            assert_eq!(actual.len(), expected.len(), "{step}");
            for (row, (group, json)) in actual.iter().zip(expected) {
                assert_eq!(row.values[0], Value::Text(group));
                let Value::Text(text) = &row.values[1] else {
                    panic!("JSON output is not text")
                };
                assert_eq!(
                    serde_json::from_str::<serde_json::Value>(text).unwrap(),
                    json,
                    "{step}"
                );
            }
        }
    }

    #[test]
    fn enhanced_json_value_import_runs_and_rejects_file_mode() {
        let dir =
            std::env::temp_dir().join(format!("hoppin-json-group-import-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("json.hpl");
        let xml = r#"<pipeline><info><name>json</name></info>
<order><hop><from>source</from><to>json</to><enabled>Y</enabled></hop>
<hop><from>json</from><to>output</to><enabled>Y</enabled></hop></order>
<transform><name>source</name><type>DataGrid</type><fields>
<field><name>group</name><type>String</type></field><field><name>value</name><type>String</type></field>
</fields><data><line><item>a</item><item>東京</item></line><line><item>a</item><item>大阪</item></line>
<line><item>b</item><item>札幌</item></line></data></transform>
<transform><name>json</name><type>EnhancedJsonOutput</type><outputValue>result</outputValue>
<jsonBloc>result</jsonBloc><operation_type>outputvalue</operation_type><use_arrays_with_single_instance>N</use_arrays_with_single_instance>
<use_single_item_per_group>N</use_single_item_per_group><json_prittified>N</json_prittified>
<key_fields><key_field><key_field_name>group</key_field_name></key_field></key_fields>
<fields><field><name>value</name><element>value</element><json_fragment>N</json_fragment><remove_if_blank>N</remove_if_blank></field></fields></transform>
<transform><name>output</name><type>TextFileOutput</type><file><name>out</name><extention>csv</extention></file><separator>,</separator><enclosure>"</enclosure><enclosure_fix_disabled>N</enclosure_fix_disabled><header>Y</header></transform>
</pipeline>"#;
        std::fs::write(&path, xml).unwrap();
        let imported = import(&path, &[]).unwrap();
        let toml = imported.definition.to_toml();
        let definition =
            hoppin_engine::definition::parse(&toml).unwrap_or_else(|e| panic!("{e}\n{toml}"));
        let options = hoppin_engine::runner::RunOptions {
            base_dir: dir.clone(),
            ..Default::default()
        };
        let result = hoppin_engine::runner::run(&definition, &options).unwrap();
        assert_eq!(result.report.rejected, 0);
        let csv = std::fs::read_to_string(dir.join("out.csv")).unwrap();
        assert!(
            csv.contains(r#"a,"{""result"":[{""value"":""東京""},{""value"":""大阪""}]}""#),
            "{csv}"
        );
        assert!(
            csv.contains(r#"b,"{""result"":{""value"":""札幌""}}""#),
            "{csv}"
        );
        std::fs::write(
            &path,
            xml.replace(
                "<operation_type>outputvalue</operation_type>",
                "<operation_type>both</operation_type>",
            ),
        )
        .unwrap();
        assert!(
            import(&path, &[])
                .unwrap_err()
                .contains("combined output is not supported")
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn pentaho_group_by_import_runs_sorted_groups() {
        let dir = std::env::temp_dir().join(format!("hoppin-kettle-group-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let xml = br#"<transformation><info><name>groups</name></info>
<order><hop><from>source</from><to>group</to><enabled>Y</enabled></hop>
<hop><from>group</from><to>output</to><enabled>Y</enabled></hop></order>
<step><name>source</name><type>DataGrid</type><fields>
<field><name>city</name><type>String</type></field><field><name>amount</name><type>Integer</type></field>
</fields><data><line><item>Osaka</item><item>2</item></line><line><item>Osaka</item><item>4</item></line>
<line><item>Tokyo</item><item>3</item></line></data></step>
<step><name>group</name><type>GroupBy</type><all_rows>N</all_rows><ignore_aggregate>N</ignore_aggregate>
<add_linenr>N</add_linenr><give_back_row>N</give_back_row><group><field><name>city</name></field></group>
<fields><field><aggregate>total</aggregate><subject>amount</subject><type>SUM</type></field>
<field><aggregate>count</aggregate><type>COUNT_ANY</type></field></fields></step>
<step><name>output</name><type>TextFileOutput</type><file><name>out</name><extention>csv</extention></file>
<separator>,</separator><header>Y</header></step></transformation>"#;
        let file = HopFile::parse_kettle(xml).unwrap();
        let ignored = String::from_utf8(xml.to_vec()).unwrap().replace(
            "<ignore_aggregate>N</ignore_aggregate>",
            "<ignore_aggregate>Y</ignore_aggregate>",
        );
        assert!(
            HopFile::parse_kettle(ignored.as_bytes())
                .unwrap_err()
                .contains("ignore aggregate")
        );
        let project = Project::find(&dir.join("groups.ktr"));
        let imported = convert(&file, &project, &dir, &[]).unwrap();
        let definition = hoppin_engine::definition::parse(&imported.definition.to_toml()).unwrap();
        let options = hoppin_engine::runner::RunOptions {
            base_dir: dir.clone(),
            ..Default::default()
        };
        let result = hoppin_engine::runner::run(&definition, &options).unwrap();
        assert_eq!(result.report.rejected, 0);
        let csv = std::fs::read_to_string(dir.join("out.csv")).unwrap();
        assert!(csv.contains("Osaka,6,2"), "{csv}");
        assert!(csv.contains("Tokyo,3,1"), "{csv}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn hop_csv_without_declared_fields_is_partial() {
        let dir =
            std::env::temp_dir().join(format!("hoppin-hop-csv-no-fields-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("csv.hpl");
        for fields in ["", "<fields/>", "<fields></fields>"] {
            std::fs::write(&path, format!(r#"<pipeline><info><name>csv</name></info>
<order><hop><from>in</from><to>out</to><enabled>Y</enabled></hop></order>
<transform><name>in</name><type>CSVInput</type><filename>input.csv</filename>{fields}</transform>
<transform><name>out</name><type>TextFileOutput</type><file><name>out</name><extention>csv</extention></file></transform></pipeline>"#)).unwrap();
            let imported = import(&path, &[]).unwrap();
            assert!(
                imported
                    .notes
                    .iter()
                    .any(|note| note.contains(UNDECLARED_CSV_FIELDS))
            );
            let report = crate::analyze::analyze(&path, &[]).unwrap();
            assert_eq!(report.files[0].status, crate::analyze::Status::Partial);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn hop_csv_maps_headers_and_casts_plain_types() {
        let dir = std::env::temp_dir().join(format!("hoppin-hop-csv-types-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("input.csv"),
            "other,code,extra,city\nx,12,y,Tokyo\n",
        )
        .unwrap();
        let path = dir.join("csv.hpl");
        std::fs::write(&path, r#"<pipeline><info><name>csv</name></info>
<order><hop><from>in</from><to>out</to><enabled>Y</enabled></hop></order>
<transform><name>in</name><type>CSVInput</type><filename>input.csv</filename><separator>,</separator><header>Y</header>
<fields><field><name>city</name><type>String</type></field><field><name>code</name><type>Integer</type></field><field><name>fallback</name><type>String</type></field></fields></transform>
<transform><name>out</name><type>TextFileOutput</type><file><name>out</name><extention>csv</extention></file><separator>,</separator><header>Y</header></transform></pipeline>"#).unwrap();
        let imported = import(&path, &[]).unwrap();
        assert!(imported.notes.iter().any(|n| n.contains("NULL markers")));
        let toml = imported.definition.to_toml();
        let mut definition = hoppin_engine::definition::parse(&toml).unwrap();
        definition
            .steps
            .iter_mut()
            .find(|s| s.name == "out")
            .unwrap()
            .kind = StepKind::JsonOutput {
            file: "out.json".into(),
            format: Some("lines".into()),
        };
        let opts = hoppin_engine::runner::RunOptions {
            base_dir: dir.clone(),
            ..Default::default()
        };
        let result = hoppin_engine::runner::run(&definition, &opts).unwrap();
        assert_eq!(result.report.rejected, 0);
        let output = std::fs::read_to_string(dir.join("out.json")).unwrap();
        let row: serde_json::Value = serde_json::from_str(output.trim()).unwrap();
        assert_eq!(
            row,
            serde_json::json!({"city":"Tokyo","code":12,"fallback":"x"})
        );
        let original = std::fs::read_to_string(&path).unwrap();
        std::fs::write(
            &path,
            original.replacen("<header>Y</header>", "<header>N</header>", 1),
        )
        .unwrap();
        std::fs::write(dir.join("input.csv"), "Tokyo,12,x\n").unwrap();
        let no_header = import(&path, &[]).unwrap();
        let mut no_header =
            hoppin_engine::definition::parse(&no_header.definition.to_toml()).unwrap();
        no_header
            .steps
            .iter_mut()
            .find(|s| s.name == "out")
            .unwrap()
            .kind = StepKind::JsonOutput {
            file: "out.json".into(),
            format: Some("lines".into()),
        };
        let result = hoppin_engine::runner::run(&no_header, &opts).unwrap();
        assert_eq!(result.report.rejected, 0);
        let output = std::fs::read_to_string(dir.join("out.json")).unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(output.trim()).unwrap(),
            serde_json::json!({"city":"Tokyo","code":12,"fallback":"x"})
        );
        std::fs::write(&path, original).unwrap();
        let source = std::fs::read_to_string(&path).unwrap().replace(
            "<type>Integer</type>",
            "<type>Integer</type><format>0000</format>",
        );
        std::fs::write(&path, source).unwrap();
        // The format reads the field; it does not need a note.
        let formatted = import(&path, &[]).unwrap();
        assert!(!formatted.notes.iter().any(|n| n.contains("not applied")));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn pentaho_csv_input_maps_types_and_internal_directory() {
        let dir = std::env::temp_dir().join(format!("hoppin-kettle-csv-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("files")).unwrap();
        std::fs::write(
            dir.join("files/input.csv"),
            "other;id;name\nignored;12;東京\n",
        )
        .unwrap();
        let path = dir.join("source.ktr");
        let xml = r#"<transformation><info><name>csv</name></info>
<order><hop><from>input</from><to>output</to><enabled>Y</enabled></hop></order>
<step><name>input</name><type>CsvInput</type><filename>${Internal.Transformation.Filename.Directory}/files/input.csv</filename><separator>;</separator><enclosure>"</enclosure><header>Y</header>
<fields><field><name>name</name><type>String</type></field><field><name>id</name><type>Integer</type></field></fields></step>
<step><name>output</name><type>TextFileOutput</type><format>Unix</format><file><name>${Internal.Transformation.Filename.Directory}/result</name><extention>csv</extention></file><separator>,</separator><header>Y</header></step></transformation>"#;
        std::fs::write(&path, xml).unwrap();
        let source = HopFile::parse_kettle(xml.as_bytes()).unwrap();
        let project = Project::find(&path);
        let imported = convert(&source, &project, &dir, &[]).unwrap();
        let toml = imported.definition.to_toml();
        assert!(!toml.contains("Internal.Transformation.Filename.Directory"));
        assert!(toml.contains("${HOPPIN_DIR}"));
        let def = hoppin_engine::definition::parse(&toml).unwrap();
        let opts = hoppin_engine::runner::RunOptions {
            base_dir: dir.clone(),
            ..Default::default()
        };
        let result = hoppin_engine::runner::run(&def, &opts).unwrap();
        assert_eq!(result.report.rejected, 0);
        assert_eq!(
            std::fs::read_to_string(dir.join("result.csv")).unwrap(),
            "name,id\n東京,12\n"
        );
        for (bad, expected) in [
            (
                xml.replace(r#"<enclosure>"</enclosure>"#, "<enclosure>'</enclosure>"),
                "double-quote enclosure",
            ),
            (
                xml.replace(
                    "<header>Y</header>",
                    "<header>Y</header><rownum_field>row</rownum_field>",
                ),
                "rownum_field",
            ),
            (
                xml.replace(
                    "<header>Y</header>",
                    "<header>Y</header><include_filename>Y</include_filename>",
                ),
                "include_filename",
            ),
        ] {
            assert!(
                HopFile::parse_kettle(bad.as_bytes())
                    .unwrap_err()
                    .contains(expected)
            );
        }
        let literal = r#"<transformation><step><name>grid</name><type>DataGrid</type><fields><field><name>text</name><type>String</type></field></fields><data><line><item>${Internal.Transformation.Filename.Directory}</item></line></data></step></transformation>"#;
        let parsed = HopFile::parse_kettle(literal.as_bytes()).unwrap();
        assert_eq!(
            parsed.steps[0]
                .element
                .child("data")
                .unwrap()
                .child("line")
                .unwrap()
                .child("item")
                .unwrap()
                .text,
            "${Internal.Transformation.Filename.Directory}"
        );
        // Missing header is false in Pentaho's XML loader.
        let no_header = xml.replacen("<header>Y</header>", "", 1);
        std::fs::write(dir.join("files/input.csv"), "東京;12\n").unwrap();
        let source = HopFile::parse_kettle(no_header.as_bytes()).unwrap();
        let imported = convert(&source, &project, &dir, &[]).unwrap();
        let def = hoppin_engine::definition::parse(&imported.definition.to_toml()).unwrap();
        assert_eq!(
            hoppin_engine::runner::run(&def, &opts)
                .unwrap()
                .report
                .rejected,
            0
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("result.csv")).unwrap(),
            "name,id\n東京,12\n"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    #[ignore = "requires HOPPIN_HOP_JSON pointing to the pinned Hop JSON integration project"]
    fn enhanced_json_official_grouped_file_examples() {
        use hoppin_core::data::{DataType, Field, Row, Schema, Value};
        let project = std::path::PathBuf::from(
            std::env::var_os("HOPPIN_HOP_JSON").expect("set HOPPIN_HOP_JSON"),
        );
        let source = crate::model::HopFile::read(
            &project.join("0019-enhanced-json-output-grouped-file.hpl"),
        )
        .unwrap();
        let dir =
            std::env::temp_dir().join(format!("hoppin-json-file-golden-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let expected = r#"[{"group":"a","rows":[{"id":1,"name":"x1"},{"id":2,"name":"x2"}]},{"group":"b","rows":[{"id":3,"name":"x3"},{"id":4}]},{"group":"c","rows":{"id":5,"name":"x5"}}]"#;
        for (step, wrapped) in [
            ("write to file", false),
            ("write to file with a JSON block", true),
        ] {
            let config = enhanced_json(source.step(step).unwrap()).unwrap();
            let target = dir.join(if wrapped { "block.json" } else { "plain.json" });
            let mut writer = hoppin_engine::json_group::JsonFile::new(
                target.clone(),
                config,
                vec!["group".into()],
                false,
                true,
            )
            .unwrap();
            writer
                .begin(&Schema::new(vec![
                    Field::new("grp", DataType::String),
                    Field::new("id", DataType::Integer),
                    Field::new("name", DataType::String),
                ]))
                .unwrap();
            for (i, (group, name)) in [
                ("a", Some("x1")),
                ("a", Some("x2")),
                ("b", Some("x3")),
                ("b", None),
                ("c", Some("x5")),
            ]
            .into_iter()
            .enumerate()
            {
                writer
                    .write(&Row {
                        row: i as u64 + 1,
                        values: vec![
                            Value::Text(group.into()),
                            Value::Int(i as i64 + 1),
                            name.map(|s| Value::Text(s.into())).unwrap_or(Value::Null),
                        ],
                    })
                    .unwrap();
            }
            writer.finish().unwrap();
            writer.into_file().unwrap().commit().unwrap();
            let result = std::fs::read_to_string(target).unwrap();
            assert_eq!(
                result,
                if wrapped {
                    format!(r#"{{"data":{expected}}}"#)
                } else {
                    expected.into()
                }
            );
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn enhanced_json_file_import_writes_groups_and_forwards_rows() {
        let dir =
            std::env::temp_dir().join(format!("hoppin-json-file-import-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("json.hpl");
        std::fs::write(&path, r#"<pipeline><info><name>json</name></info>
<order><hop><from>source</from><to>json</to><enabled>Y</enabled></hop><hop><from>json</from><to>out</to><enabled>Y</enabled></hop></order>
<transform><name>source</name><type>DataGrid</type><fields><field><name>group</name><type>String</type></field><field><name>value</name><type>Integer</type></field></fields>
<data><line><item>a</item><item>1</item></line><line><item>a</item><item>2</item></line><line><item>b</item><item>3</item></line></data></transform>
<transform><name>json</name><type>EnhancedJsonOutput</type><outputValue>rows</outputValue><jsonBloc>data</jsonBloc><operation_type>writetofile</operation_type><encoding>UTF-8</encoding>
<file><name>grouped</name><extention>json</extention><split_output_after>0</split_output_after><create_parent_folder>Y</create_parent_folder></file>
<key_fields><key_field><key_field_name>group</key_field_name><key_field_element>category</key_field_element></key_field></key_fields>
<fields><field><name>value</name><element>value</element></field></fields></transform>
<transform><name>out</name><type>TextFileOutput</type><file><name>rows</name><extention>csv</extention></file><separator>,</separator><header>Y</header></transform></pipeline>"#).unwrap();
        let imported = import(&path, &[]).unwrap();
        let toml = imported.definition.to_toml();
        let definition =
            hoppin_engine::definition::parse(&toml).unwrap_or_else(|e| panic!("{e}\n{toml}"));
        let options = hoppin_engine::runner::RunOptions {
            base_dir: dir.clone(),
            ..Default::default()
        };
        let result = hoppin_engine::runner::run(&definition, &options).unwrap();
        assert_eq!(result.report.rejected, 0);
        let actual: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("grouped.json")).unwrap())
                .unwrap();
        let expected = serde_json::json!({"data":[{"category":"a","rows":[{"value":1},{"value":2}]},{"category":"b","rows":{"value":3}}]});
        assert_eq!(actual, expected);
        let csv = std::fs::read_to_string(dir.join("rows.csv")).unwrap();
        assert!(
            csv.contains("a,1") && csv.contains("a,2") && csv.contains("b,3"),
            "{csv}"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn detect_last_row_import_runs() {
        let dir =
            std::env::temp_dir().join(format!("hoppin-last-row-import-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let hpl = dir.join("last.hpl");
        std::fs::write(&hpl, r#"<pipeline><info><name>last</name></info>
<order><hop><from>source</from><to>last</to><enabled>Y</enabled></hop>
<hop><from>last</from><to>output</to><enabled>Y</enabled></hop></order>
<transform><name>source</name><type>DataGrid</type>
<fields><field><name>name</name><type>String</type></field></fields>
<data><line><item>東京</item></line><line><item>大阪</item></line></data></transform>
<transform><name>last</name><type>DetectLastRow</type><resultfieldname>last</resultfieldname></transform>
<transform><name>output</name><type>TextFileOutput</type>
<file><name>out</name><extention>csv</extention></file><separator>,</separator><header>Y</header></transform>
</pipeline>"#).unwrap();
        let imported = import(&hpl, &[]).unwrap();
        let definition = hoppin_engine::definition::parse(&imported.definition.to_toml()).unwrap();
        let options = hoppin_engine::runner::RunOptions {
            base_dir: dir.clone(),
            ..Default::default()
        };
        let result = hoppin_engine::runner::run(&definition, &options).unwrap();
        assert_eq!(result.report.rejected, 0);
        let csv = std::fs::read_to_string(dir.join("out.csv")).unwrap();
        assert!(csv.contains("東京,N"), "{csv}");
        assert!(csv.contains("大阪,Y"), "{csv}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn calculator_base64_decode_preserves_declared_types_and_dependencies() {
        let dir =
            std::env::temp_dir().join(format!("hoppin-calculator-types-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let hpl = dir.join("typed.hpl");
        std::fs::write(&hpl, r#"<pipeline><info><name>typed</name></info>
<order><hop><from>source</from><to>calc</to><enabled>Y</enabled></hop><hop><from>calc</from><to>output</to><enabled>Y</enabled></hop></order>
<transform><name>source</name><type>DataGrid</type><fields><field><name>b</name><type>String</type></field><field><name>i</name><type>String</type></field><field><name>n</name><type>String</type></field></fields><data><line><item>ZmFsc2U=</item><item>MTIz</item><item>MTIuMzQ=</item></line></data></transform>
<transform><name>calc</name><type>Calculator</type>
<calculation><calc_type>BASE64_DECODE</calc_type><field_name>flag</field_name><field_a>b</field_a><value_type>Boolean</value_type></calculation>
<calculation><calc_type>BASE64_DECODE</calc_type><field_name>count</field_name><field_a>i</field_a><value_type>Integer</value_type></calculation>
<calculation><calc_type>BASE64_DECODE</calc_type><field_name>amount</field_name><field_a>n</field_a><value_type>Number</value_type></calculation>
<calculation><calc_type>ADD</calc_type><field_name>double</field_name><field_a>count</field_a><field_b>count</field_b><value_type>Integer</value_type></calculation></transform>
<transform><name>output</name><type>TextFileOutput</type><file><name>out</name><extention>csv</extention></file><separator>,</separator><header>Y</header></transform></pipeline>"#).unwrap();
        let imported = import(&hpl, &[]).unwrap();
        let toml = imported.definition.to_toml();
        assert!(toml.contains("to_boolean(base64_decode(b))"));
        assert!(toml.contains("to_integer(base64_decode(i))"));
        assert!(toml.contains("to_float(base64_decode(n))"));
        let definition = hoppin_engine::definition::parse(&toml).unwrap();
        let options = hoppin_engine::runner::RunOptions {
            base_dir: dir.clone(),
            ..Default::default()
        };
        let result = hoppin_engine::runner::run(&definition, &options).unwrap();
        assert_eq!(result.report.rejected, 0);
        let csv = std::fs::read_to_string(dir.join("out.csv")).unwrap();
        assert!(csv.contains("N,123,12.34,246"), "{csv}");
        let xml = std::fs::read_to_string(&hpl).unwrap().replace(
            "<value_type>Boolean</value_type>",
            "<value_type>Binary</value_type>",
        );
        std::fs::write(&hpl, xml).unwrap();
        assert!(
            import(&hpl, &[])
                .unwrap_err()
                .contains("decoded type `Binary`")
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn clone_row_import_runs_with_flags_and_count() {
        let dir = std::env::temp_dir().join(format!("hoppin-clone-import-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let hpl = dir.join("clone.hpl");
        std::fs::write(&hpl, r#"<pipeline><info><name>clone</name></info>
<order><hop><from>source</from><to>clone</to><enabled>Y</enabled></hop>
<hop><from>clone</from><to>output</to><enabled>Y</enabled></hop></order>
<transform><name>source</name><type>DataGrid</type>
<fields><field><name>name</name><type>String</type></field></fields>
<data><line><item>東京</item></line></data></transform>
<transform><name>clone</name><type>CloneRow</type><nrcloneinfield>N</nrcloneinfield>
<nrclones>2</nrclones><addcloneflag>Y</addcloneflag><cloneflagfield>is_clone</cloneflagfield>
<addclonenum>Y</addclonenum><clonenumfield>copy_no</clonenumfield></transform>
<transform><name>output</name><type>TextFileOutput</type>
<file><name>out</name><extention>csv</extention></file><separator>,</separator><header>Y</header></transform>
</pipeline>"#).unwrap();
        let imported = import(&hpl, &[]).unwrap();
        let definition = hoppin_engine::definition::parse(&imported.definition.to_toml()).unwrap();
        let options = hoppin_engine::runner::RunOptions {
            base_dir: dir.clone(),
            ..Default::default()
        };
        let result = hoppin_engine::runner::run(&definition, &options).unwrap();
        assert_eq!(result.report.rejected, 0);
        let csv = std::fs::read_to_string(dir.join("out.csv")).unwrap();
        assert!(csv.contains("東京,N,0"), "{csv}");
        assert!(csv.contains("東京,Y,1"), "{csv}");
        assert!(csv.contains("東京,Y,2"), "{csv}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn file_exists_import_runs_and_retains_relative_paths_and_types() {
        let dir = std::env::temp_dir().join(format!("hoppin-file-exists-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("folder")).unwrap();
        std::fs::write(dir.join("日本語.txt"), "ok").unwrap();
        let hpl = dir.join("check.hpl");
        std::fs::write(&hpl, r#"<pipeline><info><name>check</name></info>
<order><hop><from>source</from><to>check</to><enabled>Y</enabled></hop><hop><from>check</from><to>output</to><enabled>Y</enabled></hop></order>
<transform><name>source</name><type>DataGrid</type><fields><field><name>path</name><type>String</type></field></fields>
<data><line><item>日本語.txt</item></line><line><item>folder</item></line><line><item>missing</item></line><line><item></item></line></data></transform>
<transform><name>check</name><type>FileExists</type><filenamefield>path</filenamefield><resultfieldname>exists</resultfieldname><includefiletype>Y</includefiletype><filetypefieldname>kind</filetypefieldname><addresultfilenames>N</addresultfilenames></transform>
<transform><name>output</name><type>TextFileOutput</type><file><name>out</name><extention>csv</extention></file><separator>,</separator><header>Y</header></transform></pipeline>"#).unwrap();
        let imported = import(&hpl, &[]).unwrap();
        assert!(
            imported
                .notes
                .iter()
                .any(|note| note.contains("only local"))
        );
        let toml = imported.definition.to_toml();
        let definition = hoppin_engine::definition::parse(&toml).unwrap();
        assert_eq!(definition.to_toml(), toml);
        let options = hoppin_engine::runner::RunOptions {
            base_dir: dir.clone(),
            ..Default::default()
        };
        let result = hoppin_engine::runner::run(&definition, &options).unwrap();
        assert_eq!(result.report.rejected, 0);
        let csv = std::fs::read_to_string(dir.join("out.csv")).unwrap();
        assert!(csv.contains("日本語.txt,Y,file"), "{csv}");
        assert!(csv.contains("folder,Y,folder"), "{csv}");
        assert!(csv.contains("missing,N,"), "{csv}");
        assert!(csv.contains(",N,"), "{csv}");
        let unsupported = std::fs::read_to_string(&hpl)
            .unwrap()
            .replace("<addresultfilenames>N", "<addresultfilenames>Y");
        std::fs::write(&hpl, unsupported).unwrap();
        assert!(import(&hpl, &[]).unwrap_err().contains("result filenames"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn simple_mapping_recursive_files_return_error() {
        let dir = std::env::temp_dir().join(format!("hoppin-mapping-cycle-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mapping = |child: &str| {
            format!(
                r#"<pipeline><info><name>mapping</name></info>
<order><hop><from>in</from><to>nested</to><enabled>Y</enabled></hop>
<hop><from>nested</from><to>out</to><enabled>Y</enabled></hop></order>
<transform><name>in</name><type>MappingInput</type></transform>
<transform><name>nested</name><type>SimpleMapping</type><filename>{child}</filename></transform>
<transform><name>out</name><type>MappingOutput</type></transform></pipeline>"#
            )
        };
        let a = dir.join("a.hpl");
        let b = dir.join("b.hpl");
        std::fs::write(&a, mapping("a.hpl")).unwrap();
        let error = import(&a, &[]).unwrap_err();
        assert!(error.contains("recursive Simple mapping"), "{error}");
        std::fs::write(&a, mapping("b.hpl")).unwrap();
        std::fs::write(&b, mapping("a.hpl")).unwrap();
        let error = import(&a, &[]).unwrap_err();
        assert!(error.contains("recursive Simple mapping"), "{error}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn properties_and_load_file_inputs() {
        let dir = std::env::temp_dir().join(format!("hoppin-props-imp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let hpl = dir.join("p.hpl");
        std::fs::write(
            &hpl,
            r#"<pipeline><info><name>p</name></info>
<order><hop><from>props</from><to>out</to><enabled>Y</enabled></hop>
<hop><from>load</from><to>out2</to><enabled>Y</enabled></hop></order>
<transform><name>props</name><type>PropertyInput</type><file_type>property</file_type>
  <file><name>conf/app.properties</name><filemask/><file_required>N</file_required></file>
  <fields><field><name>Key</name><column>key</column><type>String</type></field>
  <field><name>Value</name><column>value</column><type>String</type></field></fields></transform>
<transform><name>load</name><type>LoadFileInput</type><encoding>UTF-8</encoding>
  <include>Y</include><include_field>fn</include_field>
  <files><file><name>mail</name><filemask>name.*\.mail</filemask></file></files>
  <fields><field><name>body</name><type>String</type><element_type>content</element_type></field></fields></transform>
<transform><name>out</name><type>Dummy</type></transform>
<transform><name>out2</name><type>Dummy</type></transform>
</pipeline>"#,
        )
        .unwrap();
        let d = import(&hpl, &[]).unwrap().definition;
        let toml = d.to_toml();
        for want in [
            r#"type = "properties-input""#,
            "required = false",
            r#"columns = { key = "Key", value = "Value" }"#,
            r#"pattern = "name*.mail""#,
            "content = true",
            r#"columns = ["content", "filename"]"#,
            r#"columns = { content = "body", filename = "fn" }"#,
        ] {
            assert!(toml.contains(want), "{want}\n{toml}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn join_rows_with_three_inputs_chain_joins() {
        let dir = std::env::temp_dir().join(format!("hoppin-joinrows3-imp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let hpl = dir.join("j3.hpl");
        let grid = |n: &str, f: &str| {
            format!(
                "<transform><name>{n}</name><type>DataGrid</type><fields><field><name>{f}</name><type>String</type></field></fields><data><line><item>1</item></line></data></transform>"
            )
        };
        std::fs::write(
            &hpl,
            format!(
                r#"<pipeline><info><name>j3</name></info>
<order><hop><from>a</from><to>j</to><enabled>Y</enabled></hop>
<hop><from>b</from><to>j</to><enabled>Y</enabled></hop>
<hop><from>c</from><to>j</to><enabled>Y</enabled></hop>
<hop><from>j</from><to>out</to><enabled>Y</enabled></hop></order>
{}{}{}
<transform><name>j</name><type>JoinRows</type><main/><compare><condition><conditions/></condition></compare></transform>
<transform><name>out</name><type>Dummy</type></transform>
</pipeline>"#,
                grid("a", "x"),
                grid("b", "y"),
                grid("c", "z")
            ),
        )
        .unwrap();
        let d = import(&hpl, &[]).unwrap().definition;
        let toml = d.to_toml();
        assert!(toml.contains("name = \"j (pairs 1)\""), "{toml}");
        assert!(
            toml.contains("left = \"j (pairs 1)\"\nright = \"c\""),
            "{toml}"
        );
        assert!(
            toml.contains("[[hops]]\nfrom = \"c\"\nto = \"j\""),
            "{toml}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn http_client_and_post_become_http() {
        let dir = std::env::temp_dir().join(format!("hoppin-httpc-imp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let hpl = dir.join("api.hpl");
        std::fs::write(
            &hpl,
            r#"<pipeline><info><name>api</name></info>
<order><hop><from>ids</from><to>get</to><enabled>Y</enabled></hop>
<hop><from>get</from><to>post</to><enabled>Y</enabled></hop></order>
<transform><name>ids</name><type>DataGrid</type>
  <fields><field><name>code</name><type>String</type></field><field><name>token</name><type>String</type></field></fields>
  <data><line><item>A1</item><item>t</item></line></data></transform>
<transform><name>get</name><type>Http</type>
  <url>https://example.com/items</url><urlInField>N</urlInField>
  <lookup><arg><name>code</name><parameter>id</parameter></arg></lookup>
  <result><name>item</name><code>item_status</code><response_time/><response_header/></result>
</transform>
<transform><name>post</name><type>HttpPost</type>
  <url>https://example.com/post</url><urlInField>N</urlInField><postafile>N</postafile>
  <requestEntity>item</requestEntity>
  <lookup><arg><header>Y</header><name>token</name><parameter>X-Token</parameter></arg>
  <query><name>code</name><parameter>code</parameter></query></lookup>
  <result><name>answer</name><code/><response_time/><response_header/></result>
</transform></pipeline>"#,
        )
        .unwrap();
        let imported = import(&hpl, &[]).unwrap();
        let toml = imported.definition.to_toml();
        for want in [
            "url = \"https://example.com/items\"",
            "params = { id = \"code\" }",
            "result = \"item\"",
            "status = \"item_status\"",
            "method = \"POST\"",
            "header-columns = { X-Token = \"token\" }",
            "params = { code = \"code\" }",
            "body-column = \"item\"",
            "result = \"answer\"",
        ] {
            assert!(toml.contains(want), "{want} missing in\n{toml}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rest_client_becomes_http() {
        let dir = std::env::temp_dir().join(format!("hoppin-rest-imp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let hpl = dir.join("api.hpl");
        std::fs::write(
            &hpl,
            r#"<pipeline><info><name>api</name></info>
<order><hop><from>ids</from><to>call</to><enabled>Y</enabled></hop></order>
<transform><name>ids</name><type>DataGrid</type>
  <fields><field><name>url</name><type>String</type></field><field><name>token</name><type>String</type></field></fields>
  <data><line><item>https://example.com/a</item><item>t</item></line></data></transform>
<transform><name>call</name><type>Rest</type>
  <applicationType>TEXT PLAIN</applicationType><method>POST</method>
  <urlInField>Y</urlInField><urlField>url</urlField><dynamicMethod>N</dynamicMethod>
  <bodyField>token</bodyField><httpLogin>me</httpLogin><httpPassword>Encrypted 2be98</httpPassword>
  <headers><header><field>token</field><name>X-Token</name></header></headers>
  <parameters><parameter><field>token</field><name>t</name></parameter></parameters>
  <matrixParameters></matrixParameters>
  <result><name>body</name><code>result_status</code><response_time>ms</response_time><response_header/></result>
</transform></pipeline>"#,
        )
        .unwrap();
        let imported = import(&hpl, &[]).unwrap();
        let toml = imported.definition.to_toml();
        for want in [
            "type = \"http\"",
            "url-column = \"url\"",
            "method = \"POST\"",
            "header-columns = { X-Token = \"token\" }",
            "params = { t = \"token\" }",
            "body-column = \"token\"",
            "content-type = \"text/plain; charset=utf-8\"",
            "result = \"body\"",
            "status = \"result_status\"",
            "time = \"ms\"",
        ] {
            assert!(toml.contains(want), "{want} missing in\n{toml}");
        }
        assert!(
            !toml.contains("2be98") && !toml.contains("\"me\""),
            "{toml}"
        );
        assert!(
            imported.notes.iter().any(|n| n.contains("login")),
            "{:?}",
            imported.notes
        );
        hoppin_engine::definition::parse(&toml).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn synchronize_after_merge_becomes_db_sync() {
        let dir = std::env::temp_dir().join(format!("hoppin-sync-imp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let hpl = dir.join("sync.hpl");
        std::fs::write(
            &hpl,
            r#"<pipeline><info><name>sync</name></info>
<order><hop><from>rows</from><to>sync</to><enabled>Y</enabled></hop></order>
<transform><name>rows</name><type>DataGrid</type>
  <fields><field><name>id</name><type>String</type></field><field><name>v</name><type>String</type></field><field><name>op</name><type>String</type></field></fields>
  <data><line><item>1</item><item>a</item><item>ins</item></line></data></transform>
<transform><name>sync</name><type>SynchronizeAfterMerge</type><connection>dwh</connection>
  <tablename_in_field>N</tablename_in_field><operation_order_field>op</operation_order_field>
  <order_insert>ins</order_insert><order_update>upd</order_update><order_delete>del</order_delete>
  <lookup><schema/><table>t</table>
    <key><name>id</name><field>code</field><condition>=</condition></key>
    <value><name>val</name><rename>v</rename><update>Y</update></value>
  </lookup>
</transform></pipeline>"#,
        )
        .unwrap();
        let toml = import(&hpl, &[]).unwrap().definition.to_toml();
        for want in [
            "type = \"db-sync\"",
            "url = \"${DWH_URL}\"",
            "keys = [\"code\"]",
            "flag = \"op\"",
            "insert-when = \"ins\"",
            "update-when = \"upd\"",
            "delete-when = \"del\"",
            "columns = [\"id\", \"v\", \"op\"]",
            "columns = { id = \"code\", v = \"val\" }",
        ] {
            assert!(toml.contains(want), "{want} missing in\n{toml}");
        }
        crate::import::tests::parse_ok(&toml);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn parse_ok(toml: &str) {
        hoppin_engine::definition::parse(toml).unwrap();
    }

    #[test]
    fn execsql_imports_one_trigger_with_a_variable_snowflake_connection() {
        let sql = "EXECUTE IMMEDIATE $$ BEGIN RETURN 1; END; $$";
        let xml = format!(
            r#"<pipeline>
<info><name>execute_once</name></info>
<order><hop><from>trigger</from><to>sql</to><enabled>Y</enabled></hop></order>
<transform><name>trigger</name><type>RowGenerator</type><fields/><limit>1</limit></transform>
<transform><name>sql</name><type>ExecSQL</type><connection>${{CONN}}</connection>
<sql>{sql}</sql><execute_each_row>N</execute_each_row>
<single_statement>Y</single_statement><replace_variables>Y</replace_variables>
</transform></pipeline>"#
        );
        let parsed = HopFile::parse(xml.as_bytes()).unwrap();
        let project = Project {
            connections: vec![crate::project::Connection {
                name: "finance".into(),
                database: "SNOWFLAKE".into(),
                file: "unused.json".into(),
            }],
            ..Project::default()
        };
        let vars = [("CONN".into(), "finance".into())];
        let def = convert(&parsed, &project, Path::new(""), &vars)
            .unwrap()
            .definition;
        let def = hoppin_engine::definition::parse(&def.to_toml()).unwrap();
        assert!(
            def.parameters
                .contains(&("CONN_URL".into(), "snowflake://".into()))
        );
        assert_eq!(def.steps.len(), 2);
        assert!(matches!(&def.steps[1].kind, StepKind::DbQuery(opts)
            if opts.execute && opts.single_statement && opts.query == sql));
        let unsupported = HopFile::parse(xml.replace("<limit>1", "<limit>2").as_bytes()).unwrap();
        assert!(
            convert(&unsupported, &project, Path::new(""), &vars)
                .unwrap_err()
                .contains("limit = 1")
        );
    }

    #[test]
    fn oracle_connections_use_the_service_name() {
        let dir = std::env::temp_dir().join(format!("hoppin-ora-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("erp.json");
        std::fs::write(
            &file,
            r#"{"name":"erp","rdbms":{"ORACLE":{"hostname":"db.example","port":"1521",
               "databaseName":"/ORCLPDB1","username":"scott","password":"Encrypted 2be98afc86aa7f2e4cb79ce10df90acde"}}}"#,
        )
        .unwrap();
        let project = Project {
            connections: vec![crate::project::Connection {
                name: "erp".into(),
                database: "ORACLE".into(),
                file,
            }],
            ..Project::default()
        };
        let mut ctx = DbCtx {
            project: &project,
            folder: Path::new(""),
            urls: vec![],
            connection_variables: Vec::new(),
            fed: Default::default(),
            once_triggers: Default::default(),
            incoming: Default::default(),
            integer_fields: Default::default(),
            typed_fields: Default::default(),
            declared: Default::default(),
            formats: Default::default(),
            mapping_paths: Vec::new(),
        };
        let mut notes = vec![];
        assert_eq!(ctx.url("erp", &mut notes).unwrap(), "${ERP_URL}");
        assert_eq!(ctx.urls[0].1, "oracle://scott@db.example:1521/ORCLPDB1");
        assert!(
            notes.iter().any(|n| n.contains("service name")),
            "{notes:?}"
        );
        assert!(notes.iter().any(|n| n.contains("password")), "{notes:?}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn generic_connections_follow_their_jdbc_url() {
        let dir = std::env::temp_dir().join(format!("hoppin-generic-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("metadata/rdbms")).unwrap();
        std::fs::write(
            dir.join("metadata/rdbms/g.json"),
            r#"{"name":"g","rdbms":{"GENERIC":{"pluginId":"GENERIC","username":"${DB_USER}",
               "password":"${DB_PASSWORD}","manualUrl":"jdbc:postgresql://${DB_HOST}:5432/sales?ssl=true"}}}"#,
        )
        .unwrap();
        let project = Project::load(&dir);
        assert_eq!(project.connections[0].database, "POSTGRESQL");
        let mut ctx = DbCtx {
            project: &project,
            folder: Path::new(""),
            urls: vec![],
            connection_variables: Vec::new(),
            fed: Default::default(),
            once_triggers: Default::default(),
            incoming: Default::default(),
            integer_fields: Default::default(),
            typed_fields: Default::default(),
            declared: Default::default(),
            formats: Default::default(),
            mapping_paths: Vec::new(),
        };
        ctx.url("g", &mut vec![]).unwrap();
        assert_eq!(
            ctx.urls[0].1,
            "postgres://${DB_USER}:${DB_PASSWORD}@${DB_HOST}:5432/sales"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn sftp_passwords_stay_out() {
        assert_eq!(
            sftp_password("sftp://etl:p@ss@h:22/in/a.csv").as_deref(),
            Some("sftp://etl@h:22/in/a.csv")
        );
        assert_eq!(sftp_password("sftp://etl@h/a.csv"), None);
        assert_eq!(sftp_password("/data/a.csv"), None);
    }

    #[test]
    fn secrets_stay_out() {
        assert!(is_secret("DWH_PASSWORD") && is_secret("api_token") && is_secret("DB_PWD"));
        assert!(!is_secret("DB_FILE") && !is_secret("PROJECT_HOME"));
    }

    #[test]
    fn conditions() {
        let c = xml::parse(
            r#"<condition><negated>N</negated><conditions>
              <condition><negated>N</negated><leftvalue>count</leftvalue><function>&lt;&gt;</function><rightvalue/><value><type>Integer</type><text>1</text></value></condition>
              <condition><negated>Y</negated><operator>OR</operator><leftvalue>status code</leftvalue><function>IN LIST</function><value><type>String</type><text>200;201</text></value></condition>
              <condition><operator>AND</operator><leftvalue>備考</leftvalue><function>IS NOT NULL</function></condition>
            </conditions></condition>"#
                .as_bytes(),
        )
        .unwrap();
        let text = condition(&c).unwrap();
        assert_eq!(
            text,
            r#"((((count is null or count <> 1)) or (not (`status code` in ("200", "201")))) and (備考 is not null))"#
        );
        hoppin_engine::expr::parse(&text).unwrap();
        let bad = xml::parse(
            b"<condition><leftvalue>a</leftvalue><function>SOUNDS LIKE</function></condition>",
        )
        .unwrap();
        assert!(condition(&bad).unwrap_err().contains("SOUNDS LIKE"));
    }
}

#[cfg(test)]
#[path = "get_file_names_tests.rs"]
mod get_file_names_tests;

#[cfg(test)]
mod delay_import_tests {
    use super::*;

    #[test]
    fn field_delay_executes_rows_in_order() {
        let dir = std::env::temp_dir().join(format!("hoppin-delay-fields-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("delay.hpl");
        std::fs::write(&file, r#"<pipeline><info><name>delay</name></info>
<order><hop><from>grid</from><to>wait</to><enabled>Y</enabled></hop><hop><from>wait</from><to>out</to><enabled>Y</enabled></hop></order>
<transform><name>grid</name><type>DataGrid</type><fields><field><name>amount</name><type>String</type></field><field><name>scale</name><type>String</type></field></fields><data><line><item>1</item><item>ms</item></line><line><item>2</item><item>ms</item></line></data></transform>
<transform><name>wait</name><type>Delay</type><timeout_field>amount</timeout_field><scaletime_from_field>Y</scaletime_from_field><scaletime_field>scale</scaletime_field><scaletime>seconds</scaletime></transform><transform><name>out</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>delay-output</name><extention>csv</extention></file><fields><field><name>amount</name><type>String</type></field><field><name>scale</name><type>String</type></field></fields></transform></pipeline>"#).unwrap();
        let definition = import(&file, &[]).unwrap().definition;
        let capture = std::sync::Arc::new(hoppin_engine::runner::Capture::new("out"));
        let options = hoppin_engine::runner::RunOptions {
            base_dir: dir.clone(),
            capture: Some(capture.clone()),
            ..Default::default()
        };
        hoppin_engine::runner::run(&definition, &options).unwrap();
        let rows = capture.rows.lock().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows[0],
            vec![
                hoppin_core::data::Value::Text("1".into()),
                hoppin_core::data::Value::Text("ms".into())
            ]
        );
        assert_eq!(
            rows[1],
            vec![
                hoppin_core::data::Value::Text("2".into()),
                hoppin_core::data::Value::Text("ms".into())
            ]
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn fixed_and_field_delays_round_trip() {
        let dir = std::env::temp_dir().join(format!("hoppin-delay-import-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("delay.hpl");
        let xml = |settings: &str| {
            format!(
                r#"<pipeline><info><name>delay</name></info>
<order><hop><from>grid</from><to>wait</to><enabled>Y</enabled></hop></order>
<transform><name>grid</name><type>DataGrid</type><fields><field><name>a</name><type>String</type></field></fields><data><line><item>x</item></line></data></transform>
<transform><name>wait</name><type>Delay</type>{settings}</transform></pipeline>"#
            )
        };
        std::fs::write(
            &file,
            xml("<timeout>2</timeout><scaletime>seconds</scaletime>"),
        )
        .unwrap();
        let definition = import(&file, &[]).unwrap().definition;
        assert!(
            definition
                .steps
                .iter()
                .any(|s| matches!(s.kind, StepKind::Delay { millis: 2000 }))
        );
        assert_eq!(
            hoppin_engine::definition::parse(&definition.to_toml()).unwrap(),
            definition
        );
        for code in ["ms", "Milliseconds", "invalid", ""] {
            std::fs::write(
                &file,
                xml(&format!(
                    "<timeout>1</timeout><scaletime>{code}</scaletime>"
                )),
            )
            .unwrap();
            let parsed = import(&file, &[]).unwrap().definition;
            assert!(
                parsed
                    .steps
                    .iter()
                    .any(|s| matches!(s.kind, StepKind::Delay { millis: 1000 }))
            );
        }
        for value in ["-2", "invalid", ""] {
            std::fs::write(
                &file,
                xml(&format!(
                    "<timeout>{value}</timeout><scaletime>seconds</scaletime>"
                )),
            )
            .unwrap();
            let parsed = import(&file, &[]).unwrap().definition;
            assert!(
                parsed
                    .steps
                    .iter()
                    .any(|s| matches!(s.kind, StepKind::Delay { millis: 0 }))
            );
        }
        std::fs::write(
            &file,
            xml("<timeout_field>counter</timeout_field><scaletime>seconds</scaletime>"),
        )
        .unwrap();
        let dynamic = import(&file, &[]).unwrap().definition;
        assert!(dynamic.steps.iter().any(|step| matches!(&step.kind, StepKind::DynamicDelay { timeout_field: Some(field), .. } if field == "counter")));
        assert_eq!(
            hoppin_engine::definition::parse(&dynamic.to_toml()).unwrap(),
            dynamic
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
