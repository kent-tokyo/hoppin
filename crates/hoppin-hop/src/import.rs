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
mod case;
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
mod wiring;
use wiring::{connect_hops, db_context, dealt_out, feed_from_last_steps, local_paths};
pub(crate) mod text;
use context::replace_text;
pub(crate) use context::{DbCtx, HopTypes, connection_parameter};
use data::{data_set_input, data_set_output, enhanced_json, mask_fields};
pub(crate) use finish::spread;
use finish::{
    bignumber_fields, declared_types, end_branches, fold_file_names, integer_fields, pass_rows_on,
    place, split_repeated, tidy, typed_fields, yes,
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
    let (folded, listed) = case::canonical(&folded);
    let file = &folded;
    let marked = case::marked_headers(file);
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
            let note = if without_effect(&s.type_id) {
                LEFT_OUT_UNUSED
            } else {
                ": not connected to any hop; left out"
            };
            notes.push(format!("{}{note}", s.name));
            continue;
        }
        order.push(s);
    }
    let config = project_values(project);
    let mut db = db_context(file, project, folder, env_values, &config);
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
        } else if does_nothing_unfed(file, s) {
            notes.push(format!(
                "{}: no hop leads to it, so Hop passes no rows through it; it does nothing here",
                s.name
            ));
            Ok(vec![StepDef {
                name: s.name.clone(),
                kind: no_rows(),
                note: None,
            }])
        } else {
            step(s, &mut notes, &mut db).map(|mut v| {
                v.extend(group_order(file, s));
                if let Some(renames) = listed.get(&s.name) {
                    v.insert(
                        0,
                        StepDef {
                            name: named(&s.name, "names"),
                            kind: StepKind::Rename {
                                columns: renames.clone(),
                            },
                            note: None,
                        },
                    );
                }
                if let Some(renames) = marked.get(&s.name) {
                    v.insert(
                        v.len() - 1,
                        StepDef {
                            name: named(&s.name, "byte order mark"),
                            kind: StepKind::Rename {
                                columns: renames.clone(),
                            },
                            note: None,
                        },
                    );
                }
                v
            })
        };
        // A Dummy that nothing leads to passes on no rows in Hop. Here a
        // step that passes rows needs an input, so it becomes a source of
        // none.
        let converted = converted.map(|mut v| {
            if s.type_id == "Dummy" && unfed(file, &s.name) {
                notes.push(format!(
                    "{}: no hop leads to this Dummy, so no rows come from it",
                    s.name
                ));
                if let Some(step) = v.iter_mut().find(|d| d.name == s.name) {
                    step.kind = no_rows();
                }
            }
            v
        });
        // Hop's REST and HTTP clients with no hop leading to them make
        // their request once, against an empty row.
        let converted = converted.map(|mut v| {
            if matches!(s.type_id.as_str(), "Rest" | "Http") && unfed(file, &s.name) {
                let seed = StepDef {
                    name: format!("{} (once)", s.name),
                    kind: StepKind::DataGrid {
                        columns: vec!["nothing".into()],
                        rows: vec![vec![String::new()]],
                        repeat: 1,
                    },
                    note: None,
                };
                v.insert(0, seed);
                v.push(StepDef {
                    name: format!("{} (result)", s.name),
                    kind: StepKind::Remove {
                        columns: vec!["nothing".into()],
                    },
                    note: None,
                });
            }
            v
        });
        // In a draft, a placeholder stands for what cannot be converted.
        let converted = converted.or_else(|e| {
            if !file.draft {
                return Err(e);
            }
            notes.push(format!("{} ({}): not converted: {e}", s.name, s.type_id));
            Ok(vec![StepDef {
                name: s.name.clone(),
                kind: StepKind::Pass,
                note: Some(format!("{}{e}", crate::draft::UNCONVERTED)),
            }])
        });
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
                    // Sources take no rows, and an append names its two inputs.
                    if matches!(
                        w[1].kind,
                        StepKind::FileList { .. } | StepKind::Append { .. }
                    ) && v.len() > 1
                    {
                        continue;
                    }
                    hops.push(HopDef {
                        from: w[0].name.clone(),
                        to: w[1].name.clone(),
                        when: Route::Rows,
                    });
                }
                for d in &v {
                    // Only an append of this transform's own steps: a Hop
                    // Append names other transforms, wired by their hops.
                    if let StepKind::Append { head, tail, .. } = &d.kind
                        && v.iter().any(|x| x.name == *head)
                    {
                        for from in [head, tail] {
                            hops.push(HopDef {
                                from: from.clone(),
                                to: d.name.clone(),
                                when: Route::Rows,
                            });
                        }
                    }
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

    // Hop runs a pipeline with no transforms and does nothing; a definition
    // needs a step, so it gets one that makes no rows.
    if steps.is_empty() {
        notes.push(if file.steps.is_empty() {
            "the pipeline has no transforms; it does nothing".into()
        } else {
            "no hop connects the transforms, so no rows move; it does nothing".to_string()
        });
        steps.push(StepDef {
            name: "nothing".into(),
            kind: no_rows(),
            note: None,
        });
    }

    feed_from_last_steps(&mut steps, &spans);

    connect_hops(file, &spans, &mut steps, &mut hops, &mut notes);
    let mut distribute = std::collections::BTreeSet::new();
    distribute.extend(dealt_out(file, &spans, &mut notes));
    pass_rows_on(&steps, &mut hops, &distribute, &spans);
    end_branches(&mut steps, &mut hops);
    let parameters = parameters(
        file, project, folder, &config, env_values, &db.urls, &mut notes,
    );
    local_paths(&mut steps, &mut notes);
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
            functions: Vec::new(),
            function_files: Vec::new(),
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
    // A draft does not run, so its placeholders need no input.
    .and_then(|i| if file.draft { Ok(i) } else { tidy(i) })
    .map(|mut i| {
        spread(&mut i.definition.layout, &mut i.definition.canvas_notes);
        i
    })
}

pub(crate) const LEFT_OUT_UNUSED: &str =
    ": not connected to any hop; left out (it changes nothing in Hop either)";
pub(crate) const UNQUOTED_NOTE: &str = ": Hop output may leave delimiters, quotes or line breaks unquoted; use --guard-csv to reject ambiguous records";

/// Transforms that change nothing outside the pipeline when no hop touches
/// them: they only make or shape rows that go nowhere.
fn without_effect(type_id: &str) -> bool {
    matches!(
        type_id,
        "Dummy"
            | "SelectValues"
            | "Calculator"
            | "SortRows"
            | "FilterRows"
            | "Formula"
            | "Constant"
            | "StringOperations"
            | "RowGenerator"
            | "DataGrid"
            | "CSVInput"
            | "TextFileInput2"
            | "ExcelInput"
            | "TableInput"
    )
}

/// A source that makes no rows.
fn no_rows() -> StepKind {
    StepKind::DataGrid {
        columns: vec!["nothing".into()],
        rows: Vec::new(),
        repeat: 1,
    }
}

/// A transform left without an incoming hop that Hop runs without any effect:
/// it gets no rows, writes nothing, and changes no table.
fn does_nothing_unfed(file: &HopFile, s: &Step) -> bool {
    let flag = |name| s.element.text_of(name).is_some_and(|v| v == "Y");
    let leads_on = file.enabled_hops().any(|h| h.from == s.name)
        || file.error_routes.iter().any(|(from, _)| *from == s.name);
    // Only a leftover beside a connected pipeline: a file without hops is
    // converted step by step.
    unfed(file, &s.name)
        && file.enabled_hops().next().is_some()
        && match s.type_id.as_str() {
            // These pass rows on, so no rows is all a later step would see.
            "SortRows"
            | "SelectValues"
            | "Calculator"
            | "StringOperations"
            | "IfNull"
            | "BlockingTransform"
            | "BlockUntilTransformsFinish"
            | "DBLookup" => true,
            // XML taken from a field has no rows to take it from.
            "getXMLData" => flag("IsInFields"),
            "MemoryGroupBy" => !flag("give_back_row"),
            // Filter rows chooses between targets; only a dangling one goes.
            "FilterRows" | "InsertUpdate" => !leads_on,
            // Hop empties the table even without rows, unless told not to.
            "TableOutput" => !leads_on && (!flag("truncate") || flag("only_when_have_rows")),
            _ => false,
        }
}

/// Whether no enabled hop and no error route leads to the step.
fn unfed(file: &HopFile, name: &str) -> bool {
    !file.enabled_hops().any(|h| h.to == name)
        && !file.error_routes.iter().any(|(_, to)| to == name)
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

/// Hop's Group by gives its groups as they arrive, Hoppin's `group-by` by
/// the keys, ascending: after a Sort rows that orders a key the other way,
/// the groups are sorted that way again.
fn group_order(file: &HopFile, s: &Step) -> Option<StepDef> {
    let all_rows = s.element.text_of("all_rows").map(str::trim) == Some("Y");
    if s.type_id != "GroupBy" || all_rows {
        return None;
    }
    let mut sources = file.enabled_hops().filter(|h| h.to == s.name);
    let source = sources.next().filter(|_| sources.next().is_none())?;
    let sort = file.steps.iter().find(|x| x.name == source.from)?;
    if sort.type_id != "SortRows" {
        return None;
    }
    let children = |e: &Element, list: &str| -> Vec<Element> {
        e.child(list)
            .into_iter()
            .flat_map(|l| l.children_named("field"))
            .cloned()
            .collect()
    };
    let keys = children(&s.element, "group");
    let sorted = children(&sort.element, "fields");
    let mut columns = Vec::new();
    let mut differs = false;
    for key in &keys {
        let name = key.text_of("name")?.trim();
        // The last entry of a repeated column is the one Hop follows.
        let entry = sorted
            .iter()
            .rfind(|f| f.text_of("name").map(str::trim) == Some(name))?;
        let mut column = name.to_string();
        if entry.text_of("ascending").map(str::trim) == Some("N") {
            column.push_str(" desc");
            differs = true;
        }
        if entry.text_of("case_sensitive").map(str::trim) == Some("N") {
            column.push_str(" ignore-case");
            differs = true;
        }
        columns.push(column);
    }
    differs.then(|| StepDef {
        name: format!("{} (order)", s.name),
        kind: StepKind::Sort {
            columns,
            memory: None,
        },
        note: None,
    })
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
        return crate::import_std::group_by(s, &db.integer_fields, &db.bignumber_fields, notes);
    }
    if s.type_id == "ConcatFields" {
        return crate::import_std::concat_fields(s, notes, db.formats.get(&s.name));
    }
    if s.type_id == "Sequence" && yes(e, "use_database") == Some(true) {
        return database::step(s, notes, db);
    }
    if s.type_id == "Janino" {
        return crate::import_std::java_expression(s, &db.declared);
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
            text::step(
                s,
                notes,
                db.formats.get(&s.name),
                db.lengths.get(&s.name).map(Vec::as_slice),
            )
        }
        "JsonInput"
        | "YamlInput"
        | "JsonNormalizeInput"
        | "ExcelInput"
        | "ParquetFileOutput"
        | "ParquetFileInput"
        | "AvroFileInput"
        | "AvroDecode"
        | "AvroOutput"
        | "TypeExitExcelWriterTransform" => files::step(s, notes),
        "Constant" | "Delay" | "KafkaProducerOutput" => other::step(s),
        "TableInput"
        | "DBJoin"
        | "ExecSql"
        | "ExecSQL"
        | "ExecSqlRow"
        | "PgVectorUpsert"
        | "CrateDBBulkLoader"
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
        "GraphVectorSearch" => graph::vector_search(s, notes, db),
        "Neo4jCypherBuilder" => graph::builder(s, notes, db),
        "Neo4JOutput" => graph::output(s, notes, db),
        "Neo4jLoad" => graph::generate_csv(s, db),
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
    // `['First name']` is the key `.First name`.
    let dotted = dot_keys(path)?;
    let path = dotted.as_str();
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

/// `a.['b c']` and `a['b c']` written as `a.b c`; `None` for a key that
/// cannot be written that way.
fn dot_keys(path: &str) -> Option<String> {
    let mut out = String::new();
    let mut rest = path;
    while let Some((before, after)) = rest.split_once("['") {
        let (key, after) = after.split_once("']")?;
        if key.is_empty() || key.contains(['.', '[', ']', '*', '?', '(', '@', '\'', '\\']) {
            return None;
        }
        out.push_str(before.strip_suffix('.').unwrap_or(before));
        out.push('.');
        out.push_str(key);
        rest = after;
    }
    out.push_str(rest);
    Some(out)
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
                let text = v.and_then(|v| v.raw_text_of("text")).unwrap_or("");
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

#[cfg(test)]
mod dot_keys_tests {
    use super::dot_keys;

    #[test]
    fn quoted_keys_become_dotted() {
        assert_eq!(
            dot_keys("$.c.*.['First name']").as_deref(),
            Some("$.c.*.First name")
        );
        assert_eq!(dot_keys("$['a b'].x").as_deref(), Some("$.a b.x"));
        assert_eq!(dot_keys("$.c.['a.b']"), None);
    }
}
