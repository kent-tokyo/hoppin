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

pub(crate) const UNDECLARED_CSV_FIELDS: &str = "CSV input declares no fields: Hop emits no input columns, but Hoppin infers them; declare fields and verify the output before migration";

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

pub fn import_with_year_guards(
    path: &Path,
    env_files: &[std::path::PathBuf],
    generator_values: bool,
    guards: &[YearGuardOverride],
) -> Result<Imported, String> {
    let mut file = HopFile::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if file.kind != Kind::Pipeline {
        return Err(format!(
            "{} is a workflow; workflows come with the workflow engine (roadmap Phase 4). Import its pipelines one by one",
            path.display()
        ));
    }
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
    let mut notes = Vec::new();
    if generator_values {
        for step in &mut file.steps {
            if step.type_id != "RowGenerator" {
                continue;
            }
            let Some(fields) = step
                .element
                .children
                .iter_mut()
                .find(|e| e.name == "fields")
            else {
                continue;
            };
            for field in fields.children.iter_mut().filter(|e| e.name == "field") {
                let Some(value) = field.raw_text_of("value").map(str::to_owned) else {
                    continue;
                };
                let name = field.text_of("name").unwrap_or("(unnamed)").to_owned();
                if !matches!(field.text_of("type"), None | Some("String") | Some("None")) {
                    return Err(format!(
                        "{}: field `{name}` uses value with a non-string type; review the source",
                        step.name
                    ));
                }
                let explicit_empty = field.text_of("set_empty_string").is_some_and(|v| {
                    matches!(v.to_ascii_lowercase().as_str(), "y" | "yes" | "true")
                });
                let existing = field.raw_text_of("nullif");
                if explicit_empty || existing.is_some_and(|v| v != value) {
                    return Err(format!(
                        "{}: field `{name}` has conflicting value, nullif or set_empty_string settings; review the source",
                        step.name
                    ));
                }
                if existing.is_none() {
                    if let Some(nullif) = field.children.iter_mut().find(|e| e.name == "nullif") {
                        nullif.text = value;
                    } else {
                        field.children.push(Element {
                            name: "nullif".into(),
                            text: value,
                            ..Default::default()
                        });
                    }
                    notes.push(format!(
                        "{}: field `{name}` uses the legacy value element",
                        step.name
                    ));
                }
                field.children.retain(|e| e.name != "value");
            }
        }
    }
    validate_year_guards(&file, guards)?;
    let mut imported = convert_with_year_guards(&file, &project, &folder, &env_vars, guards)?;
    imported.notes.extend(notes);
    Ok(imported)
}

/// Return only the fingerprint of the reviewed row script; never its contents.
pub fn year_guard_fingerprint(file: &HopFile, step_name: &str) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let steps: Vec<_> = file
        .steps
        .iter()
        .filter(|step| step.name == step_name)
        .collect();
    if steps.len() != 1 || steps[0].type_id != "ScriptValueMod" {
        return Err(format!(
            "{}: year guard needs exactly one ScriptValueMod",
            step_name
        ));
    }
    if file.steps.len() > 1
        && !file
            .enabled_hops()
            .any(|hop| hop.from == step_name || hop.to == step_name)
    {
        return Err(format!(
            "{}: year guard targets an unconnected step",
            step_name
        ));
    }
    let step = steps[0];
    if step.element.children_named("jsScripts").count() != 1
        || step.element.children_named("fields").count() > 1
    {
        return Err(format!(
            "{}: year guard needs unique script and field sections",
            step_name
        ));
    }
    if !step.element.child("fields").is_none_or(|fields| {
        fields.children_named("field").all(|field| {
            let name = field.text_of("name");
            ["name", "type", "replace", "rename", "length", "precision"]
                .iter()
                .all(|key| field.children_named(key).count() <= 1)
                && name.is_some()
                && ["length", "precision"]
                    .iter()
                    .all(|key| field.text_of(key).is_none_or(|value| value == "-1"))
                && yes(field, "replace") == Some(true)
                && field
                    .text_of("rename")
                    .is_none_or(|rename| Some(rename) == name)
                && matches!(field.text_of("type"), None | Some("String") | Some("None"))
        })
    }) {
        return Err(format!(
            "{}: year guard does not support field additions, renames or casts",
            step_name
        ));
    }
    if step
        .element
        .child("jsScripts")
        .is_some_and(|group| group.children.iter().any(|child| child.name != "jsScript"))
    {
        return Err(format!(
            "{}: year guard has an unknown script entry",
            step_name
        ));
    }
    let scripts: Vec<_> = step
        .element
        .child("jsScripts")
        .into_iter()
        .flat_map(|group| group.children_named("jsScript"))
        .collect();
    let rows: Vec<_> = scripts
        .iter()
        .filter(|script| script.text_of("jsScript_type") == Some("0"))
        .collect();
    if rows.len() != 1
        || scripts.iter().any(|script| {
            script.children_named("jsScript_type").count() != 1
                || script.children_named("jsScript_script").count() > 1
                || script
                    .child("jsScript_script")
                    .is_some_and(|node| !node.children.is_empty())
                || !matches!(script.text_of("jsScript_type"), Some("0" | "1" | "2"))
                || (matches!(script.text_of("jsScript_type"), Some("1" | "2"))
                    && script
                        .raw_text_of("jsScript_script")
                        .is_some_and(|text| !text.trim().is_empty()))
        })
    {
        return Err(format!(
            "{}: year guard needs one row script and no start/end scripts",
            step_name
        ));
    }
    let script = rows[0]
        .raw_text_of("jsScript_script")
        .ok_or_else(|| format!("{}: year guard row script is empty", step_name))?;
    let digest = Sha256::digest(script.as_bytes());
    let digest: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    Ok(digest)
}

fn validate_year_guards(file: &HopFile, guards: &[YearGuardOverride]) -> Result<(), String> {
    let mut names = std::collections::BTreeSet::new();
    for guard in guards {
        if !names.insert(&guard.step) {
            return Err("duplicate year guard step".into());
        }
        let digest = year_guard_fingerprint(file, &guard.step)?;
        if !digest.eq_ignore_ascii_case(&guard.script_sha256) {
            return Err(format!(
                "{}: year guard script fingerprint does not match",
                guard.step
            ));
        }
        if guard.field.is_empty() || guard.field.contains("${") {
            return Err("year guard field must be a fixed column name".into());
        }
        hoppin_engine::hop_year_guard::validate_year_spec(&guard.year)?;
        let unique: std::collections::BTreeSet<_> = guard.footer_values.iter().collect();
        if unique.len() != guard.footer_values.len()
            || guard
                .footer_values
                .iter()
                .any(|v| v.is_empty() || v.contains("${"))
        {
            return Err("year guard footer values must be distinct nonempty literals".into());
        }
    }
    Ok(())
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
        mapping_paths: Vec::new(),
    };
    let mut hops: Vec<HopDef> = Vec::new();
    let mut layout = Vec::new();
    for s in order {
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
                let replaces_empty_row = s.type_id == "SystemInfo"
                    && s.element.child("fields").is_some_and(|fields| {
                        fields
                            .children_named("field")
                            .any(|field| field.text_of("name") == Some("row"))
                    });
                if adds_columns(&s.type_id)
                    && fed_only_by_empty_rows(file, &s.name)
                    && !replaces_empty_row
                {
                    // Hop's empty rows have no `row` column: drop the one
                    // Hoppin added once this step has columns of its own.
                    v.push(StepDef {
                        name: named(&s.name, "without row"),
                        kind: StepKind::Remove {
                            columns: vec!["row".into()],
                        },
                        note: None,
                    });
                }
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
    let _ = folder;

    Ok(Imported {
        definition: PipelineDef {
            name: file.name.clone(),
            description: None,
            fail_on_rejected: false,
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

/// Hop's output transforms pass their rows on to the transforms after them;
/// Hoppin's outputs end a branch. The rows that reach an output also go
/// (copied) to the steps after it: the rows as they reached the Hop
/// transform, before the steps it became.
fn pass_rows_on(
    steps: &[StepDef],
    hops: &mut Vec<HopDef>,
    distribute: &BTreeSet<String>,
    spans: &HashMap<&str, (String, String, String)>,
) {
    let writes = |n: &str| steps.iter().any(|d| d.name == n && d.kind.is_output());
    // Outputs after outputs: repeat until no hop starts at one.
    for _ in 0..steps.len() {
        let Some(i) = hops.iter().position(|h| writes(&h.from)) else {
            return;
        };
        let after = hops.remove(i);
        let first = spans
            .values()
            .find(|(_, _, last)| *last == after.from)
            .map_or(after.from.clone(), |(first, _, _)| first.clone());
        let before: Vec<HopDef> = hops.iter().filter(|g| g.to == first).cloned().collect();
        for g in before {
            if distribute.contains(&g.from) {
                // Dealt out in turn: the rows of the output are not all of
                // the rows; leave it to the definition check.
                hops.push(after.clone());
                return;
            }
            let hop = HopDef {
                from: g.from,
                to: after.to.clone(),
                when: g.when,
            };
            if !hops.contains(&hop) {
                hops.push(hop);
            }
        }
    }
}

/// A Hop transform whose rows go nowhere drops them; in Hoppin a branch
/// ends at an output or a step that may end it, so a `pass` step is added.
fn end_branches(steps: &mut Vec<StepDef>, hops: &mut Vec<HopDef>) {
    let open: Vec<String> = steps
        .iter()
        .filter(|d| !d.kind.is_output() && !d.kind.may_end_branch())
        .filter(|d| {
            !hops
                .iter()
                .any(|h| h.from == d.name && matches!(h.when, Route::Rows | Route::True))
        })
        .filter(|d| !used_as_second_input(steps, &d.name))
        .map(|d| d.name.clone())
        .collect();
    for name in open {
        let end = named(&name, "end");
        hops.push(HopDef {
            from: name,
            to: end.clone(),
            when: Route::Rows,
        });
        steps.push(StepDef {
            name: end,
            kind: StepKind::Pass,
            note: None,
        });
    }
}

/// A step read as the other input of a join, lookup, append or diff.
fn used_as_second_input(steps: &[StepDef], name: &str) -> bool {
    steps.iter().any(|d| match &d.kind {
        StepKind::Join { left, right, .. } => left == name || right == name,
        StepKind::Lookup { from, .. } => from == name,
        StepKind::Append { head, tail, .. } => head == name || tail == name,
        StepKind::Diff {
            reference, compare, ..
        } => reference == name || compare == name,
        _ => false,
    })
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

/// Database connections met while converting, as `${NAME_URL}` parameters.
/// Hop's Data set input: the data set's CSV file (read by position, as
/// Hop does) with the data set's field names and types.
/// A Hop data set's CSV file and its fields (name, Hop type, format).
type DataSetFile = (std::path::PathBuf, Vec<(String, i64, String)>);

/// Hop's Mask fields: each field names a masking pattern in the project
/// metadata (`metadata/masking-pattern/<name>.json`).
fn enhanced_json(s: &Step) -> Result<hoppin_engine::json_group::JsonGroupConfig, String> {
    use hoppin_engine::json_group::{JsonField, JsonGroupConfig};
    let e = &s.element;
    if yes(e, "json_prittified") == Some(true) {
        return Err("pretty-printed Enhanced JSON Output is not supported yet".into());
    }
    let output = e
        .text_of("outputValue")
        .ok_or("no JSON output value name")?
        .to_string();
    let keys: Vec<String> = e
        .child("key_fields")
        .map(|v| {
            v.children_named("key_field")
                .map(|f| {
                    f.text_of("key_field_name")
                        .map(str::to_string)
                        .ok_or("a JSON group key has no name")
                })
                .collect()
        })
        .transpose()?
        .unwrap_or_default();
    let fields: Vec<JsonField> = e
        .child("fields")
        .map(|v| {
            v.children_named("field")
                .map(|f| {
                    let column = f
                        .text_of("name")
                        .ok_or("a JSON field has no name")?
                        .to_string();
                    Ok(JsonField {
                        element: f.text_of("element").unwrap_or(&column).to_string(),
                        column,
                        fragment: yes(f, "json_fragment") == Some(true),
                        without_enclosing: yes(f, "is_without_enclosing") == Some(true),
                        remove_if_blank: yes(f, "remove_if_blank") == Some(true),
                    })
                })
                .collect::<Result<Vec<_>, String>>()
        })
        .transpose()?
        .unwrap_or_default();
    let size = e
        .child("additional_fields")
        .and_then(|a| a.text_of("json_size_field"))
        .map(str::to_string);
    if keys.contains(&output)
        || size
            .as_ref()
            .is_some_and(|size| size == &output || keys.contains(size))
    {
        return Err("JSON output and size columns must differ from group keys".into());
    }
    let single_item = yes(e, "use_single_item_per_group") == Some(true);
    if single_item {
        let mut names = std::collections::HashSet::new();
        if fields.iter().any(|field| !names.insert(&field.element)) {
            return Err("duplicate JSON elements in a single group item are not supported".into());
        }
    }
    if fields.iter().any(|f| f.without_enclosing && !f.fragment) {
        return Err("unwrapped JSON fields must be fragments".into());
    }
    if single_item && fields.iter().any(|f| f.without_enclosing) {
        return Err("unwrapped JSON fragments in a single group item are not supported yet".into());
    }
    Ok(JsonGroupConfig {
        output,
        keys,
        fields,
        block: e.text_of("jsonBloc").unwrap_or("").to_string(),
        array_single: yes(e, "use_arrays_with_single_instance") == Some(true),
        single_item,
        size,
    })
}

fn mask_fields(s: &Step, db: &DbCtx) -> Result<Vec<hoppin_engine::mask::MaskColumn>, String> {
    use hoppin_engine::mask::{MaskColumn, MaskValue};
    let mut out = Vec::new();
    for f in s
        .element
        .child("fields")
        .map(|f| f.children_named("field").collect::<Vec<_>>())
        .unwrap_or_default()
    {
        let (Some(field), Some(pattern)) = (f.text_of("name"), f.text_of("pattern")) else {
            // No pattern: Hop leaves the field as it is.
            continue;
        };
        let path = db
            .project
            .metadata_folder
            .join("masking-pattern")
            .join(format!("{pattern}.json"));
        let text = std::fs::read_to_string(&path).map_err(|_| {
            format!(
                "masking pattern `{pattern}` was not found ({})",
                path.display()
            )
        })?;
        let meta: serde_json::Value = serde_json::from_str(&text)
            .map_err(|e| format!("masking pattern `{pattern}`: not valid JSON: {e}"))?;
        let get = |k: &str| meta.get(k).and_then(|x| x.as_str()).unwrap_or("");
        let flag = |k: &str| meta.get(k).and_then(|x| x.as_bool()).unwrap_or(false);
        let mut c = MaskColumn::new(field);
        c.prefix = get("prefix").to_string();
        c.suffix = get("suffix").to_string();
        c.start = match get("sequenceStart") {
            "" => 1,
            n => n.trim().parse().map_err(|_| {
                format!("masking pattern `{pattern}`: sequence start `{n}` is not a whole number")
            })?,
        };
        c.value = match get("valueSource") {
            "" | "SYNTHETIC" => MaskValue::Synthetic,
            "SET_NULL" => MaskValue::Null,
            "SET_EMPTY" => MaskValue::Empty,
            o => {
                return Err(format!(
                    "masking pattern `{pattern}`: value source {o} is not supported"
                ));
            }
        };
        c.uuid = match get("token") {
            "" | "SEQUENCE" => false,
            "UUID" => true,
            o => {
                return Err(format!(
                    "masking pattern `{pattern}`: token {o} is not supported"
                ));
            }
        };
        c.remember = match get("storage") {
            "" | "NONE" => false,
            "MEMORY" => true,
            "DATABASE" => {
                return Err(format!(
                    "masking pattern `{pattern}` keeps its values in a database table; not supported yet (patterns kept in memory are)"
                ));
            }
            o => {
                return Err(format!(
                    "masking pattern `{pattern}`: storage {o} is not supported"
                ));
            }
        };
        c.trim = flag("trimKey");
        c.ignore_case = flag("ignoreCase");
        if c.remember {
            c.pattern = Some(pattern.to_string());
        }
        out.push(c);
    }
    if out.is_empty() {
        return Err("no field has a masking pattern".into());
    }
    Ok(out)
}

fn data_set_file(s: &Step, db: &DbCtx) -> Result<DataSetFile, String> {
    let name = s
        .element
        .text_of("dataSetName")
        .ok_or("no data set is named")?;
    let project = db.project;
    let meta_path = project
        .metadata_folder
        .join("dataset")
        .join(format!("{name}.json"));
    let text = std::fs::read_to_string(&meta_path)
        .map_err(|_| format!("data set `{name}` was not found ({})", meta_path.display()))?;
    let meta: serde_json::Value = serde_json::from_str(&text)
        .map_err(|e| format!("data set `{name}`: not valid JSON: {e}"))?;
    let get = |v: &serde_json::Value, k: &str| -> String {
        v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
    };
    let file = get(&meta, "base_filename");
    if file.is_empty() {
        return Err(format!("data set `{name}` has no CSV file name"));
    }
    let config = std::fs::read_to_string(project.root.join("project-config.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok());
    let folder = match get(&meta, "folder_name").as_str() {
        "" | "${HOP_DATASETS_FOLDER}" => config
            .as_ref()
            .and_then(|c| c.get("dataSetsCsvFolder"))
            .and_then(|f| f.as_str())
            .and_then(|f| project.resolve_path(f, &project.root))
            .unwrap_or_else(|| project.root.join("datasets")),
        f => project.resolve_path(f, &project.root).ok_or_else(|| {
            format!("data set `{name}`: the folder {f} uses a variable without a value")
        })?,
    };
    let path = folder.join(&file);
    let fields: Vec<(String, i64, String)> = meta
        .get("dataset_fields")
        .and_then(|f| f.as_array())
        .into_iter()
        .flatten()
        .map(|f| {
            (
                get(f, "field_name"),
                f.get("field_type").and_then(|t| t.as_i64()).unwrap_or(2),
                get(f, "field_format"),
            )
        })
        .collect();
    if fields.is_empty() {
        return Err(format!("data set `{name}` has no fields"));
    }
    Ok((path, fields))
}

/// Hop's Data set output: the data set's fields, in its order, written to
/// its CSV file.
fn data_set_output(s: &Step, db: &DbCtx) -> Result<Vec<StepDef>, String> {
    let (path, fields) = data_set_file(s, db)?;
    let rel = crate::import_test::relative(db.folder, &path);
    Ok(vec![
        StepDef {
            name: named(&s.name, "columns"),
            kind: StepKind::Select {
                columns: fields.into_iter().map(|f| f.0).collect(),
                keep_unspecified: false,
            },
            note: None,
        },
        StepDef {
            name: s.name.clone(),
            kind: StepKind::CsvOutput {
                header: true,
                footer: false,
                line_ending: None,
                ending_line: None,
                enclosure: None,
                trim_columns: Vec::new(),
                null_tokens: Vec::new(),
                hop_compat: false,
                hop_enclosure_fix_disabled: false,
                validate_csv: false,
                quote_all: false,
                null_token: None,
                min_rows: 0,
                file: rel.to_string_lossy().replace('\\', "/"),
                encoding: Some("utf-8".into()),
                delimiter: Some(",".into()),
            },
            note: None,
        },
    ])
}

fn data_set_input(s: &Step, db: &DbCtx) -> Result<Vec<StepDef>, String> {
    let (path, fields) = data_set_file(s, db)?;
    let rel = crate::import_test::relative(db.folder, &path);
    let mut out = vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::CsvInput {
            blank_row_columns: None,
            file_row_number: None,
            quoted_empty: None,
            window: Default::default(),
            null_values: None,
            missing_columns: None,
            min_file_rows: 0,
            expected_files: None,
            expected_sha256: None,
            expected_bytes: None,
            min_modified_unix: None,
            file: rel.to_string_lossy().replace('\\', "/"),
            encoding: Some("utf-8".into()),
            delimiter: Some(",".into()),
            enclosure: None,
            header: Some(true),
            headers: Vec::new(),
        },
        note: None,
    }];
    // The file's header names may differ: Hop goes by position.
    let header = crate::import_test::csv_header(&path).unwrap_or_default();
    if header.len() == fields.len() {
        let renames: Vec<(String, String)> = header
            .iter()
            .zip(&fields)
            .filter(|(h, f)| **h != f.0)
            .map(|(h, f)| (h.clone(), f.0.clone()))
            .collect();
        if !renames.is_empty() {
            out.push(StepDef {
                name: format!("{} (names)", s.name),
                kind: StepKind::Rename { columns: renames },
                note: None,
            });
        }
    }
    // Hop types: 1 Number, 5 Integer, 6 BigNumber, 3 Date, 4 Boolean.
    let mut casts = Vec::new();
    for (n, t, format) in &fields {
        let ty = match t {
            5 => "integer".to_string(),
            1 | 6 => match format.split_once('.') {
                Some((_, d)) if !d.is_empty() => format!("decimal(38,{})", d.len()),
                _ => "double".to_string(),
            },
            4 => "boolean".to_string(),
            3 if format.contains('H') => "timestamp".to_string(),
            3 => "date".to_string(),
            _ => continue,
        };
        casts.push((n.clone(), hoppin_engine::definition::parse_type(&ty)?));
    }
    if !casts.is_empty() {
        out.push(StepDef {
            name: format!("{} (types)", s.name),
            kind: StepKind::Cast { columns: casts },
            note: None,
        });
    }
    Ok(out)
}

pub(crate) struct DbCtx<'a> {
    pub(crate) project: &'a Project,
    /// The folder the definition is written to.
    pub(crate) folder: &'a Path,
    /// (parameter, default URL) in the order met.
    pub(crate) urls: Vec<(String, String)>,
    pub(crate) connection_variables: Vec<(String, String)>,
    /// Transforms with an incoming hop.
    pub(crate) fed: std::collections::HashSet<String>,
    pub(crate) once_triggers: std::collections::HashSet<String>,
    /// The transforms each transform reads from, in hop order.
    pub(crate) incoming: std::collections::HashMap<String, Vec<String>>,
    /// Fields an input of the pipeline declares as Integer (Hop's group
    /// by averages them as integers).
    pub(crate) integer_fields: std::collections::BTreeSet<String>,
    /// Canonical paths of mappings currently being expanded.
    pub(crate) mapping_paths: Vec<std::path::PathBuf>,
}

pub(crate) fn connection_parameter(name: &str) -> String {
    let param: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect::<String>()
        .trim_matches('_')
        .to_string();
    if param.is_empty() {
        "DB_URL".to_string()
    } else {
        format!("{param}_URL")
    }
}

impl DbCtx<'_> {
    /// The `${..._URL}` parameter for Hop connection `name`; its default is
    /// built from `metadata/rdbms/<name>.json`, without a password unless the
    /// password is itself a variable.
    pub(crate) fn url(&mut self, name: &str, notes: &mut Vec<String>) -> Result<String, String> {
        let param = connection_parameter(name);
        if self.urls.iter().any(|(p, _)| *p == param) {
            return Ok(format!("${{{param}}}"));
        }
        if self
            .connection_variables
            .iter()
            .find(|(key, _)| key == &param)
            .is_some_and(|(_, value)| value == "snowflake://")
        {
            self.urls.push((param.clone(), "snowflake://".into()));
            return Ok(format!("${{{param}}}"));
        }
        let resolved = hoppin_engine::definition::substitute(name, &|key| {
            self.connection_variables
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, value)| value.clone())
        })
        .unwrap_or_else(|_| name.to_string());
        let conn = self.project.connections.iter().find(|c| c.name == resolved);
        let Some(conn) = conn else {
            notes.push(format!(
                "connection `{name}` was not found under metadata/rdbms; set {param} (for example postgres://user:password@host:5432/db)"
            ));
            self.urls.push((param.clone(), String::new()));
            return Ok(format!("${{{param}}}"));
        };
        if conn.database.eq_ignore_ascii_case("snowflake") {
            self.urls.push((param.clone(), "snowflake://".into()));
            return Ok(format!("${{{param}}}"));
        }
        let json: serde_json::Value = std::fs::read_to_string(&conn.file)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        let settings = json
            .get("rdbms")
            .and_then(|r| r.as_object())
            .and_then(|o| o.values().next())
            .cloned()
            .unwrap_or_default();
        let get = |k: &str| {
            settings
                .get(k)
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string()
        };
        let scheme = match conn.database.as_str() {
            "POSTGRESQL" | "REDSHIFT" | "GREENPLUM" => "postgres",
            "CRATEDB" => {
                notes.push(format!(
                    "connection `{name}` (CrateDB): Hoppin connects with the PostgreSQL protocol, which CrateDB speaks; CrateDB has no transactions, so a failed load can leave rows behind"
                ));
                "postgres"
            }
            "MYSQL" => "mysql",
            "MARIADB" => "mariadb",
            "MSSQL" | "MSSQLNATIVE" => "sqlserver",
            "ORACLE" => "oracle",
            "SQLITE" => "sqlite",
            other => {
                return Err(format!(
                    "connection `{name}` is {other}; Hoppin connects to PostgreSQL, MySQL, MariaDB, SQL Server, Oracle and SQLite; export the data to CSV or Parquet, or tell us which database you need"
                ));
            }
        };
        if scheme == "sqlserver" {
            notes.push(format!(
                "connection `{name}` (SQL Server): if the server uses a self-signed certificate, add ?trust_server_certificate=true to {param}"
            ));
        }
        if scheme == "oracle" {
            notes.push(format!(
                "connection `{name}` (Oracle): Hoppin connects by service name; if `{}` is a SID, put the service name in {param}",
                get("databaseName").trim_start_matches('/')
            ));
        }
        if !get("manualUrl").is_empty() {
            notes.push(format!(
                "connection `{name}` uses a manual JDBC URL; check the default of {param}"
            ));
        }
        // Hop writes Oracle service names as `/SERVICE`.
        let db = get("databaseName").trim_start_matches('/').to_string();
        let url = if scheme == "sqlite" {
            format!("sqlite://{db}")
        } else {
            let user = get("username");
            let password = get("password");
            let password = if password.starts_with("${") && password.ends_with('}') {
                format!(":{password}")
            } else {
                if !password.is_empty() {
                    notes.push(format!(
                        "connection `{name}`: the password is not written to the file; set {param} with the password, for example {scheme}://{user}:PASSWORD@host/{db}"
                    ));
                }
                String::new()
            };
            let port = get("port");
            let port = if port.is_empty() {
                String::new()
            } else {
                format!(":{port}")
            };
            let at = if user.is_empty() {
                String::new()
            } else {
                format!("{user}{password}@")
            };
            format!("{scheme}://{at}{}{port}/{db}", get("hostname"))
        };
        self.urls.push((param.clone(), url));
        Ok(format!("${{{param}}}"))
    }
}

fn replace_text(k: &mut StepKind, f: &dyn Fn(&str) -> String) {
    match k {
        StepKind::CsvInput { file, .. }
        | StepKind::ExcelInput { file, .. }
        | StepKind::CsvOutput { file, .. }
        | StepKind::ExcelOutput { file }
        | StepKind::JsonInput { file, .. }
        | StepKind::JsonOutput { file, .. }
        | StepKind::JsonGroupFile { file, .. }
        | StepKind::XmlOutput { file, .. }
        | StepKind::PropertiesInput { file, .. }
        | StepKind::ParquetInput { file, .. }
        | StepKind::ParquetOutput { file, .. } => *file = f(file),
        StepKind::RunEach(r) => {
            r.file = f(&r.file);
            for (_, v) in &mut r.values {
                *v = f(v);
            }
        }
        StepKind::XmlInput { file, r#loop, .. } => {
            *file = f(file);
            *r#loop = f(r#loop);
        }
        StepKind::FileList { folder, .. } => *folder = f(folder),
        StepKind::DataGrid { rows, .. } => {
            for v in rows.iter_mut().flatten() {
                *v = f(v);
            }
        }
        StepKind::Constant { columns } => {
            for (_, v) in columns {
                *v = f(v);
            }
        }
        _ => {}
    }
}

/// Steps in the order rows flow; hops left out when they only say "in the
/// order written".
/// Where Hop drew a transform (`<GUI><xloc>`, `<yloc>`): the steps it
/// became are placed there for the web UI's editor, side by side when
/// there are several. Hop's icons are small, the editor's steps are cards
/// with names, so the canvas is spread out a little.
fn place(s: &Step, made: &[StepDef], layout: &mut hoppin_engine::definition::Layout) {
    let Some(gui) = s.element.child("GUI") else {
        return;
    };
    let num = |k: &str| gui.text_of(k).and_then(|t| t.trim().parse::<i64>().ok());
    let (Some(x), Some(y)) = (num("xloc"), num("yloc")) else {
        return;
    };
    let (x, y) = (x * 2, y * 3 / 2);
    let main = made.iter().position(|d| d.name == s.name).unwrap_or(0) as i64;
    for (i, d) in made.iter().enumerate() {
        layout.push((d.name.clone(), (x + (i as i64 - main) * 256, y)));
    }
}

fn tidy(mut imported: Imported) -> Result<Imported, String> {
    let def = &mut imported.definition;
    let order: Vec<String> = def
        .order()
        .map_err(|e| format!("cannot import: {e}"))?
        .iter()
        .map(|s| s.name.clone())
        .collect();
    def.steps
        .sort_by_key(|s| order.iter().position(|n| *n == s.name));
    let simple = def.hops.len() + 1 == def.steps.len()
        && def.steps.windows(2).all(|w| {
            def.hops
                .iter()
                .any(|h| h.from == w[0].name && h.to == w[1].name && h.when == Route::Rows)
        });
    if simple {
        def.hops.clear();
    }
    Ok(imported)
}

/// Inputs that read the files named in a field of their incoming rows
/// (Text file input "accept file names", Parquet file input), where those
/// rows come from a Get file names (through Select values or Dummy
/// transforms only) or a Generate rows with the name written in it: the
/// input reads the files itself, and the transforms that only named the
/// files are left out.
fn fold_file_names(file: &HopFile, notes: &mut Vec<String>) -> HopFile {
    let mut out = file.clone();
    let incoming = |f: &HopFile, n: &str| -> Vec<String> {
        f.enabled_hops()
            .filter(|h| h.to == n)
            .map(|h| h.from.clone())
            .collect()
    };
    let outgoing = |f: &HopFile, n: &str| f.enabled_hops().filter(|h| h.from == n).count();
    for s in &file.steps {
        let e = &s.element;
        let field = match s.type_id.as_str() {
            "ParquetFileInput" => e.text_of("filename_field"),
            "TextFileInput" | "TextFileInput2" if yes(e, "accept_filenames") == Some(true) => {
                e.text_of("accept_field")
            }
            "JsonInput"
                if yes(e, "IsInFields") == Some(true)
                    && yes(e, "IsAFile") == Some(true)
                    && yes(e, "readurl") != Some(true) =>
            {
                e.text_of("valueField")
            }
            _ => None,
        };
        let Some(field) = field.map(str::trim).filter(|f| !f.is_empty()) else {
            continue;
        };
        // Walk up through pass-through transforms.
        let mut chain: Vec<String> = Vec::new();
        let mut cur = s.name.clone();
        let source = loop {
            let ins = incoming(&out, &cur);
            let [prev] = ins.as_slice() else {
                break None;
            };
            let Some(p) = out.step(prev) else { break None };
            if outgoing(&out, prev) != 1 {
                break None;
            }
            chain.push(prev.clone());
            match p.type_id.as_str() {
                "SelectValues" | "Dummy" => cur = prev.clone(),
                "GetFileNames" | "RowGenerator" if incoming(&out, prev).is_empty() => {
                    break names_from(p, field);
                }
                // Get variables fed by one Generate rows of one row (or
                // by nothing).
                "GetVariable" => {
                    let feeds = incoming(&out, prev);
                    match feeds.as_slice() {
                        [] => {}
                        [g] if out.step(g).is_some_and(|g| {
                            g.type_id == "RowGenerator"
                                && g.element.text_of("limit").map(str::trim) == Some("1")
                        }) && incoming(&out, g).is_empty()
                            && outgoing(&out, g) == 1 =>
                        {
                            chain.push(g.clone());
                        }
                        _ => break None,
                    }
                    break p
                        .element
                        .child("fields")
                        .and_then(|f| {
                            f.children_named("field")
                                .find(|x| x.text_of("name").map(str::trim) == Some(field))
                        })
                        .and_then(|x| x.text_of("variable"))
                        .map(|v| v.trim().to_string())
                        .filter(|v| !v.is_empty());
                }
                _ => break None,
            }
        };
        let Some(glob) = source else { continue };
        let descriptions: Vec<(String, String)> = chain
            .iter()
            .filter_map(|name| {
                let step = out.step(name)?;
                let text = step
                    .element
                    .raw_text_of("description")
                    .filter(|text| !text.trim().is_empty())?;
                Some((name.clone(), text.to_string()))
            })
            .collect();
        let Some(target) = out
            .steps
            .iter_mut()
            .find(|step| step.name == s.name)
            .map(|step| &mut step.element)
        else {
            continue;
        };
        if !descriptions.is_empty() {
            let mut description = target
                .raw_text_of("description")
                .unwrap_or_default()
                .to_string();
            for (name, text) in &descriptions {
                if !description.is_empty() {
                    description.push_str("\n\n");
                }
                description.push_str(&format!("{name}:\n{text}"));
            }
            if let Some(existing) = target
                .children
                .iter_mut()
                .find(|child| child.name == "description")
            {
                existing.text = description;
                existing.children.clear();
            } else {
                target.children.push(Element {
                    name: "description".into(),
                    text: description,
                    ..Element::default()
                });
            }
            notes.push(format!(
                "{}: descriptions from folded transforms were added to this step",
                s.name
            ));
        }
        target.children.retain(|c| {
            !matches!(
                c.name.as_str(),
                "file"
                    | "files"
                    | "accept_filenames"
                    | "filename_field"
                    | "hoppin_file"
                    | "IsInFields"
                    | "valueField"
            )
        });
        target.children.push(Element {
            name: "hoppin_file".into(),
            text: glob.clone(),
            children: Vec::new(),
            attrs: Vec::new(),
        });
        target.children.push(Element {
            name: "file".into(),
            text: String::new(),
            children: vec![Element {
                name: "name".into(),
                text: glob.clone(),
                children: Vec::new(),
                attrs: Vec::new(),
            }],
            attrs: Vec::new(),
        });
        out.steps.retain(|x| !chain.contains(&x.name));
        out.hops
            .retain(|h| !chain.contains(&h.from) && !chain.contains(&h.to));
        notes.push(format!(
            "{}: reads {glob} itself; the transforms that only named the files are left out ({})",
            s.name,
            chain.join(", ")
        ));
    }
    out
}

/// The files a Get file names (one folder or file, with a mask) or a
/// one-row Generate rows (`field` written in it) names, as a path with
/// `*` / `?`.
fn names_from(p: &Step, field: &str) -> Option<String> {
    let e = &p.element;
    if p.type_id == "RowGenerator" {
        if e.text_of("limit").map(str::trim) != Some("1") {
            return None;
        }
        return e
            .child("fields")?
            .children_named("field")
            .find(|f| f.text_of("name").map(str::trim) == Some(field))
            .and_then(|f| f.text_of("nullif"))
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());
    }
    if field != "filename" || yes(e, "filefield") == Some(true) {
        return None;
    }
    let files: Vec<&Element> = e.children_named("file").collect();
    let [f] = files.as_slice() else { return None };
    let name = f.text_of("name").map(str::trim).filter(|n| !n.is_empty())?;
    let mask = f.text_of("filemask").map(str::trim).unwrap_or("");
    if f.text_of("exclude_filemask")
        .is_some_and(|m| !m.trim().is_empty())
        || f.text_of("include_subfolders")
            .is_some_and(|v| v.trim() == "Y")
    {
        return None;
    }
    if mask.is_empty() {
        // A file, or every file of a folder.
        let last = name.rsplit(['/', '\\']).next().unwrap_or(name);
        return Some(if last.contains(['.', '*', '?']) {
            name.to_string()
        } else {
            format!("{}/*", name.trim_end_matches(['/', '\\']))
        });
    }
    let glob = crate::import_wf::regex_to_glob(mask)?;
    Some(format!("{}/{glob}", name.trim_end_matches(['/', '\\'])))
}

fn yes(e: &Element, name: &str) -> Option<bool> {
    e.text_of(name).map(|v| matches!(v, "Y" | "y" | "true"))
}

/// Hop transforms that add columns to their input rows.
fn adds_columns(type_id: &str) -> bool {
    matches!(
        type_id,
        "Sequence" | "Constant" | "Calculator" | "Formula" | "GetVariable" | "SystemInfo"
    )
}

/// Every hop into `name` comes from a Generate rows with no fields.
fn fed_only_by_empty_rows(file: &HopFile, name: &str) -> bool {
    let mut from = file.enabled_hops().filter(|h| h.to == name).peekable();
    from.peek().is_some()
        && from.all(|h| {
            file.step(&h.from).is_some_and(|s| {
                s.type_id == "RowGenerator"
                    && s.element
                        .child("fields")
                        .is_none_or(|f| f.children_named("field").next().is_none())
            })
        })
}

pub(crate) fn named(name: &str, suffix: &str) -> String {
    if suffix.is_empty() {
        name.to_string()
    } else {
        format!("{name} ({suffix})")
    }
}

pub(crate) fn file_name(e: &Element) -> Option<String> {
    let f = e.child("file")?;
    let name = f.text_of("name")?.to_string();
    let mut name = match f
        .text_of("extention")
        .or_else(|| f.text_of("extension"))
        .filter(|ext| !ext.is_empty())
    {
        Some(ext) => format!("{name}.{ext}"),
        None => name,
    };
    // Hop adds this to the names it compresses.
    if gzip_output(e) {
        name.push_str(".gz");
    }
    Some(name)
}

fn gzip_output(e: &Element) -> bool {
    e.text_of("compression")
        .is_some_and(|c| c.eq_ignore_ascii_case("GZip"))
}

/// A `calc` that sets the same column twice (Hop applies its changes one
/// after another, such as two replacements in one field) becomes several
/// `calc` steps in a row.
fn split_repeated(steps: Vec<StepDef>) -> Vec<StepDef> {
    let mut out = Vec::new();
    for st in steps {
        let StepKind::Calc { columns } = &st.kind else {
            out.push(st);
            continue;
        };
        let mut parts: Vec<Vec<(String, String)>> = vec![Vec::new()];
        for (k, v) in columns {
            if parts.last().expect("one").iter().any(|(p, _)| p == k) {
                parts.push(Vec::new());
            }
            parts.last_mut().expect("one").push((k.clone(), v.clone()));
        }
        if parts.len() == 1 {
            out.push(st);
            continue;
        }
        for (i, p) in parts.into_iter().enumerate() {
            out.push(StepDef {
                name: if i == 0 {
                    st.name.clone()
                } else {
                    named(&st.name, &(i + 1).to_string())
                },
                kind: StepKind::Calc { columns: p },
                note: if i == 0 { st.note.clone() } else { None },
            });
        }
    }
    out
}

/// Hop's type names → Hoppin types.
pub(crate) fn hop_type(t: &str, length: Option<&str>, precision: Option<&str>) -> Option<String> {
    Some(match t {
        "String" => "string".into(),
        "Integer" => "integer".into(),
        "Number" => "float".into(),
        "BigNumber" => match (
            length
                .and_then(|l| l.parse::<i32>().ok())
                .filter(|l| *l > 0),
            precision
                .and_then(|p| p.parse::<i32>().ok())
                .filter(|p| *p >= 0),
        ) {
            (Some(l), Some(p)) if l <= 38 && p <= l => format!("decimal({l},{p})"),
            _ => "decimal".into(),
        },
        "Boolean" => "boolean".into(),
        // Hoppin keeps UUIDs, IP addresses, JSON documents and vectors
        // (`[0.1,0.2]`, which pgvector and others accept as text) as text.
        "UUID" | "Internet Address" | "JSON" | "Vector" => "string".into(),
        "Date" => "date".into(),
        "Timestamp" => "timestamp".into(),
        _ => return None,
    })
}

/// Fields that a step without an incoming hop (an input) declares with
/// Hop type Integer.
fn integer_fields(file: &HopFile) -> std::collections::BTreeSet<String> {
    let fed: HashSet<&str> = file.enabled_hops().map(|h| h.to.as_str()).collect();
    let mut out = std::collections::BTreeSet::new();
    for s in file.steps.iter().filter(|s| !fed.contains(s.name.as_str())) {
        for f in s
            .element
            .child("fields")
            .map(|f| f.children_named("field"))
            .into_iter()
            .flatten()
        {
            if f.text_of("type").map(str::trim) == Some("Integer")
                && let Some(n) = f.text_of("name")
            {
                out.insert(n.trim().to_string());
            }
        }
    }
    out
}

#[cfg(test)]
#[path = "csv_enclosure_tests.rs"]
mod csv_enclosure_tests;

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
        "CSVInput" | "CsvInput" => {
            let file = e.text_of("filename").ok_or("no file name")?.to_string();
            if e.text_of("filename_field").is_some() {
                return Err("reads file names from a field; not supported yet".into());
            }
            let header = yes(e, "header").unwrap_or(true);
            let enclosure = e.child("enclosure").map(|v| v.text.clone());
            if !enclosure.as_deref().is_some_and(|s| s.contains("${")) {
                hoppin_engine::definition::csv_enclosure(enclosure.as_deref())?;
            }
            let mut steps = with_field_names(
                s,
                StepKind::CsvInput {
                    blank_row_columns: None,
                    file_row_number: None,
                    quoted_empty: None,
                    window: Default::default(),
                    null_values: None,
                    missing_columns: None,
                    min_file_rows: 0,
                    expected_files: None,
                    expected_sha256: None,
                    expected_bytes: None,
                    min_modified_unix: None,
                    headers: Vec::new(),
                    file,
                    encoding: e.text_of("encoding").map(str::to_string),
                    delimiter: e.text_of("separator").map(str::to_string),
                    enclosure,
                    header: Some(header),
                },
                true,
            )?;
            let mut casts = Vec::new();
            let mut unsupported = Vec::new();
            if e.child("fields")
                .is_none_or(|fields| fields.children_named("field").next().is_none())
            {
                note(UNDECLARED_CSV_FIELDS.into());
            }
            if let Some(fields) = e.child("fields") {
                for field in fields.children_named("field") {
                    let Some(name) = field.text_of("name") else {
                        continue;
                    };
                    let name = name.trim().trim_start_matches('\u{feff}');
                    let ty = field.text_of("type").unwrap_or("String");
                    if ty == "String" {
                        continue;
                    }
                    let formatted = ["format", "currency", "decimal", "group"]
                        .iter()
                        .any(|key| field.text_of(key).is_some());
                    let native = if formatted {
                        None
                    } else {
                        match ty {
                            "Integer" => Some("integer"),
                            "Number" => Some("float"),
                            "Boolean" => Some("boolean"),
                            _ => None,
                        }
                    };
                    match native {
                        Some(ty) => casts
                            .push((name.to_string(), hoppin_engine::definition::parse_type(ty)?)),
                        None => unsupported.push(name.to_string()),
                    }
                }
            }
            if !casts.is_empty() {
                steps.push(StepDef {
                    name: named(&s.name, "types"),
                    kind: StepKind::Cast { columns: casts },
                    note: None,
                });
            }
            if !unsupported.is_empty() {
                note(format!(
                    "field types or formats for {} are not applied; verify them and add conversions",
                    unsupported.join(", ")
                ));
            }
            note("CSV NULL markers, duplicate headers, invalid rows and locale-specific conversions may differ from Hop; verify the input".into());
            Ok(steps)
        }
        "TextFileInput" | "TextFileInput2" => {
            validate_text_file_input(e)?;
            let file = input_file(e)?;
            if file.contains("/**/") {
                note("recursive input is local and sorted by path; symbolic links are skipped, no matches are an error, and Hop's ordering may differ".into());
            }
            if let Some(escape) = e.raw_text_of("escapechar") {
                let encoding = e.text_of("encoding").unwrap_or("");
                if escape == "␛" && encoding.eq_ignore_ascii_case("Windows-31J") {
                    note("the configured escape character U+241B cannot occur in Windows-31J input; quoted records use the standard CSV rules".into());
                } else {
                    return Err("TextFileInput escapechar is not carried over; verify the escape character and quoted records".into());
                }
            }
            let record_count = |key: &str| -> Result<usize, String> {
                e.text_of(key).map_or(Ok(1), |value| {
                    value
                        .trim()
                        .parse()
                        .map_err(|_| format!("TextFileInput {key} must be a nonnegative integer"))
                })
            };
            let mut header = Some(yes(e, "header").unwrap_or(false));
            let skip_leading = if header == Some(true) {
                let count = record_count("nr_headerlines")?;
                header = Some(count != 0);
                count.saturating_sub(1)
            } else {
                0
            };
            let skip_trailing = if yes(e, "footer") == Some(true) {
                record_count("nr_footerlines")?
            } else {
                0
            };
            if skip_leading != 0 || skip_trailing != 0 {
                note("header and footer counts apply to parsed CSV records; check multiline metadata".into());
            }
            let enclosure = Some(e.raw_text_of("enclosure").unwrap_or("").to_string());
            if !enclosure.as_deref().is_some_and(|s| s.contains("${")) {
                hoppin_engine::definition::csv_enclosure(enclosure.as_deref())?;
            }
            if yes(e, "enclosure_breaks") == Some(false) {
                note(
                    "Hoppin accepts quoted newlines; check the Hop enclosure_breaks setting".into(),
                );
            }
            if file.contains('*') || file.contains('?') {
                note("file masks are expanded locally in sorted path order; check matching files and order".into());
            }
            if e.text_of("encoding").is_none() {
                note("TextFileInput encoding was not specified; Hoppin detects it while Hop uses its runtime default, so verify the file encoding".into());
            }
            let mut steps = with_field_names(
                s,
                StepKind::CsvInput {
                    blank_row_columns: (yes(e, "noempty") == Some(false)).then(|| {
                        e.child("fields")
                            .map_or(0, |f| f.children_named("field").count().max(1))
                            as u64
                    }),
                    quoted_empty: quoted_empty_kept(e).then(|| QUOTED_EMPTY.to_string()),
                    file_row_number: rows_numbered_per_file(e)
                        .then(|| e.text_of("rownum_field").map(str::to_string))
                        .flatten(),
                    window: RecordWindow {
                        skip_leading,
                        skip_trailing,
                    },
                    null_values: Some(Vec::new()),
                    missing_columns: if text_input_optional(e) {
                        let count = e
                            .child("fields")
                            .map_or(0, |f| f.children_named("field").count());
                        Some((1..=count).map(|i| format!("column_{i}")).collect())
                    } else {
                        None
                    },
                    min_file_rows: 0,
                    expected_files: None,
                    expected_sha256: None,
                    expected_bytes: None,
                    min_modified_unix: None,
                    headers: Vec::new(),
                    file: file.clone(),
                    encoding: e.text_of("encoding").map(str::to_string),
                    delimiter: e.raw_text_of("separator").map(str::to_string),
                    enclosure,
                    header,
                },
                true,
            )?;
            // Text File Input uses the fields in their XML order, independent
            // of the header names. CSV File Input uses different matching rules.
            let per_file = rows_numbered_per_file(e)
                .then(|| e.text_of("rownum_field"))
                .flatten();
            if let Some(StepDef {
                kind: StepKind::CsvFields { columns, header },
                ..
            }) = steps.get_mut(1)
            {
                *header = false;
                if let Some(number) = per_file {
                    columns.insert(0, number.to_string());
                }
            }
            let fields: Vec<_> = e
                .child("fields")
                .into_iter()
                .flat_map(|f| f.children_named("field"))
                .collect();
            if fields.is_empty() {
                return Err(
                    "TextFileInput has no declared fields; an explicit field list is required"
                        .into(),
                );
            }
            // The dedicated function follows Hop's String NULL/default/trim
            // order. Remove the generic trim emitted by with_field_names.
            let trim_step = named(&s.name, "trim");
            steps.retain(|step| step.name != trim_step);
            let mut columns = Vec::new();
            let mut repeated = Vec::new();
            let mut casts = Vec::new();
            let mut mask_fields = Vec::new();
            for field in fields {
                let name = field
                    .text_of("name")
                    .ok_or("TextFileInput field has no name")?
                    .trim()
                    .trim_start_matches('\u{feff}');
                let nullif = field.raw_text_of("nullif").unwrap_or("");
                let ifnull = field.raw_text_of("ifnull").unwrap_or("");
                let trim = field.text_of("trim_type").unwrap_or("none");
                let mut value = format!(
                    "hop_text_input_string({}, {}, {}, {})",
                    column(name),
                    literal(nullif, "String"),
                    literal(ifnull, "String"),
                    literal(trim, "String")
                );
                // Unless the file is Unix only, Hop drops the CR of a CR LF
                // inside an enclosed value.
                if e.raw_text_of("enclosure").is_some_and(|q| !q.is_empty())
                    && !e
                        .text_of("format")
                        .is_some_and(|f| f.eq_ignore_ascii_case("Unix"))
                {
                    value = format!(
                        "replace({value}, {}, {})",
                        literal("\r\n", "String"),
                        literal("\n", "String")
                    );
                }
                let typed = text_input_type(field, name)?;
                if let Some(cast) = typed.cast {
                    value = format!("hop_empty_to_null({value})");
                    if let Some(group) = &typed.group {
                        value = format!("replace({value}, {}, '')", literal(group, "String"));
                    }
                    if let Some(decimal) = &typed.decimal {
                        value = format!("replace({value}, {}, '.')", literal(decimal, "String"));
                    }
                    if typed.date_pattern.is_none()
                        && matches!(
                            cast,
                            hoppin_core::data::DataType::Integer
                                | hoppin_core::data::DataType::Float
                        )
                    {
                        // Hop reads "007" as 7; the strict cast rejects it.
                        value = format!(
                            "regex_replace({value}, {}, {})",
                            literal("^([+-]?)0+([0-9])", "String"),
                            literal("$1$2", "String")
                        );
                    }
                    if let Some(pattern) = &typed.date_pattern {
                        let func = if cast == hoppin_core::data::DataType::Date {
                            "to_date"
                        } else {
                            "to_timestamp"
                        };
                        value = format!("{func}({value}, {})", literal(pattern, "String"));
                    } else {
                        casts.push((name.to_string(), cast));
                    }
                    if typed.mask_affects_output {
                        mask_fields.push(name.to_string());
                    }
                }
                if quoted_empty_kept(e) {
                    // Typed values are NULL either way.
                    let empty = if typed.cast.is_some() { "null" } else { "''" };
                    value = format!(
                        "if({} = {}, {empty}, {value})",
                        column(name),
                        literal(QUOTED_EMPTY, "String")
                    );
                }
                columns.push((name.to_string(), value));
                if yes(field, "repeat") == Some(true) {
                    repeated.push(hoppin_engine::repeat::RepeatColumn {
                        to: name.to_string(),
                        from: name.to_string(),
                        take: hoppin_engine::repeat::Take::NotNull,
                    });
                }
            }
            steps.push(StepDef {
                name: named(&s.name, "string values"),
                kind: StepKind::Calc { columns },
                note: None,
            });
            if !casts.is_empty() {
                steps.push(StepDef {
                    name: named(&s.name, "types"),
                    kind: StepKind::Cast { columns: casts },
                    note: None,
                });
            }
            if !mask_fields.is_empty() {
                note(format!(
                    "TextFileInput format masks for {} are used to read the values; outputs without a format of their own write them in Hoppin's default format",
                    mask_fields.join(", ")
                ));
            }
            if !repeated.is_empty() {
                steps.push(StepDef {
                    name: named(&s.name, "repeat fields"),
                    kind: StepKind::Repeat {
                        group: Vec::new(),
                        columns: repeated,
                    },
                    note: None,
                });
            }
            if let Some(number) = per_file {
                // Hop puts the row number after the fields.
                let mut columns: Vec<String> = e
                    .child("fields")
                    .into_iter()
                    .flat_map(|f| f.children_named("field"))
                    .filter_map(|f| f.text_of("name"))
                    .map(|name| name.trim().trim_start_matches('\u{feff}').to_string())
                    .collect();
                columns.push(number.to_string());
                steps.push(StepDef {
                    name: named(&s.name, "row number"),
                    kind: StepKind::Select {
                        columns,
                        keep_unspecified: false,
                    },
                    note: None,
                });
            } else if yes(e, "rownum") == Some(true)
                && let Some(column) = e.text_of("rownum_field")
            {
                steps.push(StepDef {
                    name: named(&s.name, "row number"),
                    kind: StepKind::Sequence {
                        column: column.to_string(),
                        start: 1,
                        increment: 1,
                        max: None,
                        reset: Vec::new(),
                    },
                    note: None,
                });
            }
            let limit = e
                .text_of("limit")
                .and_then(|v| v.parse::<i64>().ok())
                .filter(|n| *n > 0);
            if let Some(limit) = limit {
                const COUNTER: &str = "__hop_row_limit";
                steps.push(StepDef {
                    name: named(&s.name, "row count"),
                    kind: StepKind::Sequence {
                        column: COUNTER.to_string(),
                        start: 1,
                        increment: 1,
                        max: None,
                        reset: Vec::new(),
                    },
                    note: None,
                });
                steps.push(StepDef {
                    name: named(&s.name, "row limit"),
                    kind: StepKind::Filter {
                        condition: format!("{COUNTER} <= {limit}"),
                    },
                    note: None,
                });
                steps.push(StepDef {
                    name: named(&s.name, "drop row count"),
                    kind: StepKind::Remove {
                        columns: vec![COUNTER.to_string()],
                    },
                    note: None,
                });
            }
            if text_input_optional(e) {
                note("TextFileInput optional local paths produce zero rows when absent; without guarded output a downstream output may replace earlier data".into());
            }
            note("TextFileInput applies declared String fields in order using Hop's default empty-string setting. Short or long rows are rejected; verify other Hop settings and Unicode NULL marker case behavior".into());
            Ok(steps)
        }
        "JsonInput" | "YamlInput" => {
            let yaml = s.type_id == "YamlInput";
            if yaml && yes(e, "IsInFields") == Some(true) {
                return yaml_in_field(s, &mut note);
            }
            if yes(e, "IsInFields") == Some(true)
                && yes(e, "IsAFile") != Some(true)
                && yes(e, "readurl") != Some(true)
            {
                return json_in_field(s, &mut note);
            }
            if yes(e, "IsInFields") == Some(true) || yes(e, "readurl") == Some(true) {
                return Err("reads JSON from a field or a URL; only files for now".into());
            }
            let file = input_file(e)?;
            if file.contains("/**/") {
                note("recursive input is local and sorted by path; symbolic links are skipped, no matches are an error, and Hop's ordering may differ".into());
            }
            // `$.data.items[*].customer.name` → path `data.items`, column
            // `customer.name` (renamed to the Hop field name).
            let mut root: Option<String> = None;
            let mut explode: Option<String> = None;
            let mut keep = Vec::new();
            let mut rename = Vec::new();
            for fld in e
                .child("fields")
                .map(|f| f.children_named("field"))
                .into_iter()
                .flatten()
            {
                let name = fld.text_of("name").unwrap_or("").trim().to_string();
                let path = fld.text_of("path").unwrap_or("").trim();
                // YAML input: a plain key is read from each row (document
                // or list item).
                let plain;
                let path = if yaml && !path.starts_with('$') {
                    if path.is_empty() || path.contains(['[', ']', '*', '?', '(', '@']) {
                        return Err(format!("field {name}: path {path:?} is not supported"));
                    }
                    plain = format!("$[*].{path}");
                    plain.as_str()
                } else {
                    path
                };
                let (prefix, inner, column) = json_path(path).ok_or_else(|| {
                    format!(
                        "JSONPath {path:?} of field {name}: only paths like $.items[*].name, \
                         $[*].name or $.orders[*].lines[*].sku are supported"
                    )
                })?;
                if let Some(x) = inner {
                    match &explode {
                        None => explode = Some(x),
                        Some(e) if *e != x => {
                            return Err(format!(
                                "fields read from two arrays inside each row ({e} and {x}); one per step"
                            ));
                        }
                        _ => {}
                    }
                }
                match &root {
                    None => root = Some(prefix),
                    Some(r) if *r != prefix => {
                        return Err(format!(
                            "fields read from two arrays ({r} and {prefix}); one array per step"
                        ));
                    }
                    _ => {}
                }
                if column != name {
                    rename.push((column.clone(), name));
                }
                keep.push(column);
            }
            if keep.is_empty() {
                return Err("no fields are set".into());
            }
            if let Some(x) = &explode {
                note(format!(
                    "one row per element of `{x}`; a row whose `{x}` is empty stays as one row with empty values (explode-empty = \"drop\" leaves it out)"
                ));
            }
            if e.text_of("limit").is_some_and(|l| l.trim() != "0") {
                note("the row limit is not carried over".into());
            }
            if e.child("fields").is_some_and(|f| {
                f.children_named("field")
                    .any(|x| x.text_of("type").is_some_and(|t| t != "String"))
            }) {
                note(
                    "field types come from the JSON values; add a cast step where a type matters"
                        .into(),
                );
            }
            let yaml_format = if yaml && explode.is_none() {
                "hop-yaml"
            } else {
                "yaml"
            };
            let mut out = vec![StepDef {
                name: s.name.clone(),
                kind: StepKind::JsonInput {
                    headers: Vec::new(),
                    file: file.clone(),
                    format: yaml.then(|| yaml_format.to_string()),
                    path: root.filter(|r| !r.is_empty()),
                    columns: keep,
                    explode: hoppin_engine::json::Explode {
                        paths: explode.into_iter().collect(),
                        index: Vec::new(),
                        keep_empty: true,
                    },
                },
                note: None,
            }];
            if !rename.is_empty() {
                out.push(StepDef {
                    name: named(&s.name, "field names"),
                    kind: StepKind::Rename { columns: rename },
                    note: None,
                });
            }
            Ok(out)
        }
        "JsonNormalizeInput" => {
            if yes(e, "IsInFields") == Some(true) || yes(e, "readurl") == Some(true) {
                return Err("reads JSON from a field or a URL; only files for now".into());
            }
            let t = |k: &str| e.text_of(k).map(str::trim).unwrap_or("");
            if !matches!(t("fieldSeparator"), "" | ".") {
                return Err(format!(
                    "the field separator `{}` is not supported (only `.`)",
                    t("fieldSeparator")
                ));
            }
            if !matches!(t("maxFlattenDepth"), "" | "-1") {
                return Err("a flatten depth limit is not supported yet".into());
            }
            if !matches!(t("arrayHandling"), "" | "STRINGIFY") {
                return Err(format!(
                    "array handling {} is not supported yet (arrays stay JSON text)",
                    t("arrayHandling")
                ));
            }
            let file = input_file(e)?;
            if file.contains("/**/") {
                note("recursive input is local and sorted by path; symbolic links are skipped, no matches are an error, and Hop's ordering may differ".into());
            }
            let path = match t("recordPath") {
                "$" => Some("$".to_string()),
                "" | "$[*]" => None,
                p => {
                    let inner = p
                        .strip_prefix("$.")
                        .and_then(|r| r.strip_suffix("[*]"))
                        .filter(|r| !r.is_empty() && !r.contains(['[', ']', '*', '?', '(', '@']))
                        .ok_or_else(|| {
                            format!("record path {p:?}: only $, $[*] and paths like $.a.b[*] are supported")
                        })?;
                    Some(inner.to_string())
                }
            };
            let mut keep = Vec::new();
            let mut rename = Vec::new();
            for fld in e
                .child("fields")
                .map(|f| f.children_named("field"))
                .into_iter()
                .flatten()
            {
                let name = fld.text_of("name").unwrap_or("").trim().to_string();
                let column = fld.text_of("path").unwrap_or("").trim().to_string();
                if name.is_empty() || column.is_empty() {
                    return Err("a field without a name or path".into());
                }
                if column.contains(['[', ']', '*', '$']) {
                    return Err(format!("field {name}: path {column:?} is not a dotted key"));
                }
                if column != name {
                    rename.push((column.clone(), name));
                }
                keep.push(column);
            }
            if keep.is_empty() {
                return Err("no fields are set".into());
            }
            if e.child("fields").is_some_and(|f| {
                f.children_named("field")
                    .any(|x| x.text_of("type").is_some_and(|t| t != "String"))
            }) {
                note(
                    "field types come from the JSON values; add a cast step where a type matters"
                        .into(),
                );
            }
            let mut out = vec![StepDef {
                name: s.name.clone(),
                kind: StepKind::JsonInput {
                    headers: Vec::new(),
                    file,
                    format: Some("array".into()),
                    path,
                    columns: keep,
                    explode: Default::default(),
                },
                note: None,
            }];
            if !rename.is_empty() {
                out.push(StepDef {
                    name: named(&s.name, "field names"),
                    kind: StepKind::Rename { columns: rename },
                    note: None,
                });
            }
            Ok(out)
        }
        "ExcelInput" => {
            let file = input_file(e)?;
            if file.contains("/**/") {
                note("recursive input is local and sorted by path; symbolic links are skipped, no matches are an error, and Hop's ordering may differ".into());
            }
            let engine = e
                .text_of("spreadsheet_type")
                .or_else(|| e.text_of("excel_type"));
            let xlsx_calamine = engine == Some("POI");
            if let Some(engine) = engine {
                note(format!(
                    "Excel reader {engine}: XLSX uses {}; other Excel formats use Hoppin's format-specific reader; compare results with Hop",
                    if xlsx_calamine {
                        "Calamine"
                    } else {
                        "the default row reader with Calamine fallback"
                    }
                ));
            }
            if yes(e, "stop_on_empty") == Some(true) {
                note("Excel stop_on_empty is not reproduced; the reader can continue after blank rows".into());
            }
            let sheets: Vec<&Element> = e
                .child("sheets")
                .map(|s| s.children_named("sheet").collect())
                .unwrap_or_default();
            if sheets.len() > 1 {
                return Err("reads several sheets; one sheet per pipeline for now".into());
            }
            let sheet = sheets
                .first()
                .and_then(|s| s.text_of("name"))
                .map(str::to_string);
            // Hop's sheet coordinates are zero-based; the engine uses a
            // one-based, open-ended cell range. Preserve the row offset even
            // when the sheet has no header.
            let offset = |key: &str| -> Result<u32, String> {
                match sheets.first().and_then(|s| s.text_of(key)) {
                    None => Ok(0),
                    Some(value) => value.parse::<u32>().map_err(|_| {
                        format!("Excel sheet `{key}` must be a non-negative integer, not `{value}`")
                    }),
                }
            };
            let start = offset("startrow")?;
            let column = offset("startcol")?;
            if column >= 16_384 {
                return Err(format!(
                    "Excel sheet startcol `{column}` exceeds the last Excel column"
                ));
            }
            let row = start
                .checked_add(1)
                .ok_or("Excel sheet startrow is too large")?;
            let header = yes(e, "header").unwrap_or(true);
            if start != 0 || column != 0 {
                note("Excel start row and column are applied; Hop field metadata and empty-row stopping are not fully reproduced, so verify output columns and rows".into());
            }
            let range = if start == 0 && column == 0 {
                None
            } else {
                Some(format!("{}{row}:", excel_column_name(column)))
            };
            one(StepKind::ExcelInput {
                headers: Vec::new(),
                file,
                xlsx_calamine,
                sheet,
                header_row: Some(if header { row } else { 0 }),
                range,
            })
        }
        "TextFileOutput" => {
            if yes(e, "fileNameInField") == Some(true) {
                return Err(
                    "TextFileOutput fileNameInField: output paths from rows are not supported"
                        .into(),
                );
            }
            let file = file_name(e).ok_or("no file name")?;
            let f = e.child("file").expect("file_name found it");
            for (flag, what) in [
                ("append", "appending"),
                ("split", "splitting"),
                ("add_date", "a date in the file name"),
                ("add_time", "a time in the file name"),
                ("haspartno", "part numbers"),
            ] {
                if yes(f, flag) == Some(true) {
                    return Err(format!("{what} is not supported yet"));
                }
            }
            let quote_all =
                yes(e, "enclosure_forced") == Some(true) || yes(e, "force_enclosure") == Some(true);
            let hop_enclosure_fix_disabled = yes(e, "enclosure_fix_disabled").unwrap_or(true);
            if yes(f, "fast_dump") == Some(true) {
                return Err(
                    "TextFileOutput fast_dump formatting cannot be reproduced by csv-output".into(),
                );
            }
            let header = yes(e, "header").unwrap_or(false);
            let footer = yes(e, "footer") == Some(true);
            if e.text_of("encoding").is_some_and(|value| {
                let normalized = value.replace(['-', '_'], "").to_ascii_lowercase();
                matches!(
                    normalized.as_str(),
                    "utf16" | "utf16le" | "utf16be" | "unicode"
                )
            }) {
                return Err("TextFileOutput UTF-16 BOM handling is not supported".into());
            }

            let enclosure = Some(
                e.child("enclosure")
                    .map_or_else(String::new, |value| value.text.clone()),
            );
            if !enclosure
                .as_deref()
                .is_some_and(|value| value.contains("${"))
            {
                let quote = hoppin_engine::definition::csv_enclosure(enclosure.as_deref())?;
                if quote == b'\r' || quote == b'\n' {
                    return Err("TextFileOutput enclosure cannot be a newline".into());
                }
            }
            let line_ending = match e.text_of("format").map(str::to_ascii_uppercase).as_deref() {
                None => Some("native".to_string()),
                Some("UNIX") => None,
                Some("DOS") => Some("crlf".to_string()),
                Some("CR") => Some("cr".to_string()),
                Some("NONE") => Some("none".to_string()),
                _ => return Err("TextFileOutput format is not UNIX, DOS, CR or None".into()),
            };
            let compression = e.text_of("compression");
            if compression.is_some_and(|value| {
                !value.eq_ignore_ascii_case("None") && !value.eq_ignore_ascii_case("GZip")
            }) || (compression.is_none() && yes(f, "zipped") == Some(true))
            {
                return Err("TextFileOutput compression is not supported by csv-output".into());
            }
            let ending_line = e.raw_text_of("endedLine").map(str::to_string);
            if yes(f, "pad") == Some(true) {
                return Err("TextFileOutput padded output is not supported by csv-output".into());
            }
            if yes(e, "ignore_fields") == Some(true) {
                return Err("TextFileOutput schema_definition fields are not supported".into());
            }
            if f.text_of("splitevery")
                .is_some_and(|v| v.parse::<i64>().map_or(true, |n| n > 0))
            {
                return Err("TextFileOutput splitevery cannot be reproduced by csv-output".into());
            }
            let mut null_tokens = Vec::new();
            let mut trim_columns = Vec::new();
            let mut formats = Vec::new();
            for field in e
                .child("fields")
                .into_iter()
                .flat_map(|fields| fields.children_named("field"))
            {
                let name = field.text_of("name").unwrap_or("(unnamed)");
                if let Some(marker) = field.raw_text_of("nullif") {
                    if field.text_of("name").is_none()
                        || null_tokens.iter().any(|(column, _)| column == name)
                    {
                        return Err("TextFileOutput nullif needs a unique named field".into());
                    }
                    null_tokens.push((name.to_string(), marker.to_string()));
                }
                if let Some(trim) = field.text_of("trim_type") {
                    let mode = trim.to_ascii_lowercase();
                    if mode != "none" {
                        if !matches!(mode.as_str(), "left" | "right" | "both")
                            || field.text_of("name").is_none()
                            || trim_columns.iter().any(|(column, _)| column == name)
                        {
                            return Err(format!(
                                "TextFileOutput field {name:?}: trim_type is not supported"
                            ));
                        }
                        trim_columns.push((name.to_string(), mode));
                    }
                }
                let formatted = field.text_of("format").is_some();
                if formatted {
                    if let Some(expr) = text_output_format(field, name)? {
                        formats.push((name.to_string(), expr));
                    }
                } else if field.text_of("type").map_or("String", str::trim) == "String" {
                    // Hop cuts a String to the field length and, unless "Do not
                    // right-pad fields" is checked, pads it with spaces to it.
                    let length = field
                        .text_of("length")
                        .map(|v| v.parse::<i64>())
                        .transpose()
                        .map_err(|_| {
                            format!("TextFileOutput field {name:?}: length is not supported")
                        })?
                        .filter(|n| *n >= 0);
                    if let Some(length) = length {
                        if field
                            .text_of("trim_type")
                            .is_some_and(|t| !t.eq_ignore_ascii_case("none"))
                            || length > 1_000_000
                        {
                            return Err(format!(
                                "TextFileOutput field {name:?}: length with trimming or above 1000000 is not supported"
                            ));
                        }
                        let value = column(name);
                        let cut = if yes(f, "do_not_right_pad") == Some(true) || length == 0 {
                            format!("substr({value}, 1, {length})")
                        } else {
                            format!(
                                "substr(hop_pad_right(concat({value}, \" \"), {length}, \" \"), 1, {length})"
                            )
                        };
                        formats.push((
                            name.to_string(),
                            format!("if({value} is null, null, {cut})"),
                        ));
                        note(format!(
                            "output field {name:?} is cut to {length} characters{} as Hop does",
                            if yes(f, "do_not_right_pad") == Some(true) {
                                ""
                            } else {
                                " and padded with spaces"
                            }
                        ));
                    }
                } else {
                    for option in ["length", "precision"] {
                        if field
                            .text_of(option)
                            .is_some_and(|value| value.parse::<i64>().map_or(true, |n| n >= 0))
                        {
                            return Err(format!(
                                "TextFileOutput field {name:?}: {option} is not supported"
                            ));
                        }
                    }
                }
            }
            if !quote_all || enclosure.as_deref() == Some("") {
                note("Hop output may leave delimiters, quotes or line breaks unquoted; use --guard-csv to reject ambiguous records".into());
            }
            if !null_tokens.is_empty() {
                note("a non-NULL value colliding with a configured NULL token is rejected".into());
            }
            let mut out = Vec::new();
            let fields: Vec<String> = e
                .child("fields")
                .map(|f| {
                    f.children_named("field")
                        .filter_map(|x| x.text_of("name").map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            if !fields.is_empty() {
                note(
                    "fields without an output format of their own are written as read or cast"
                        .into(),
                );
                out.push(StepDef {
                    name: named(&s.name, "columns"),
                    kind: StepKind::Select {
                        columns: fields,
                        keep_unspecified: false,
                    },
                    note: None,
                });
            }
            if !formats.is_empty() {
                out.push(StepDef {
                    name: named(&s.name, "formats"),
                    kind: StepKind::Calc { columns: formats },
                    note: None,
                });
            }
            out.push(StepDef {
                name: s.name.clone(),
                kind: StepKind::CsvOutput {
                    header,
                    footer,
                    line_ending,
                    ending_line,
                    enclosure,
                    trim_columns,
                    null_tokens,
                    hop_compat: true,
                    hop_enclosure_fix_disabled,
                    validate_csv: false,
                    quote_all,
                    null_token: None,
                    min_rows: 0,
                    file,
                    encoding: e.text_of("encoding").map(str::to_string),
                    delimiter: Some(
                        e.child("separator")
                            .map_or_else(String::new, |value| value.text.clone()),
                    ),
                },
                note: None,
            });
            Ok(out)
        }
        "ParquetFileOutput" => {
            let base = e
                .text_of("filename_base")
                .map(str::trim)
                .filter(|b| !b.is_empty())
                .ok_or("no file name")?;
            let ext = e
                .text_of("filename_ext")
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .unwrap_or("parquet");
            // Hop adds the codec's extension (parquet's
            // CompressionCodecName.getExtension) after the file extension,
            // or before it with filename_compression_before_extension.
            let codec_ext = match e
                .text_of("compression_codec")
                .unwrap_or("")
                .trim()
                .to_ascii_uppercase()
                .as_str()
            {
                "" | "SNAPPY" => ".snappy",
                "GZIP" => ".gz",
                "LZO" => ".lzo",
                "BROTLI" => ".br",
                "LZ4" => ".lz4hadoop",
                "ZSTD" => ".zstd",
                "LZ4_RAW" => ".lz4raw",
                _ => "",
            };
            let ext = ext.trim_start_matches('.');
            let file = if yes(e, "filename_compression_before_extension") == Some(true) {
                format!("{base}{codec_ext}.{ext}")
            } else {
                format!("{base}.{ext}{codec_ext}")
            };
            for (flag, what) in [
                ("filename_include_date", "a date in the file name"),
                ("filename_include_time", "a time in the file name"),
                (
                    "filename_include_datetime",
                    "a date and time in the file name",
                ),
                ("filename_include_copy", "copy numbers in the file name"),
                ("filename_include_split", "splitting into several files"),
            ] {
                if yes(e, flag) == Some(true) {
                    return Err(format!("{what} is not supported yet"));
                }
            }
            if e.child("partition_fields")
                .is_some_and(|p| p.children_named("partition_field").next().is_some())
            {
                return Err(
                    "partitioned output (one folder per value) is not supported yet".into(),
                );
            }
            let codec = e.text_of("compression_codec").unwrap_or("").trim();
            let compression = match codec.to_ascii_uppercase().as_str() {
                "" | "SNAPPY" => None,
                "ZSTD" => Some("zstd".to_string()),
                "UNCOMPRESSED" => Some("none".to_string()),
                other => {
                    note(format!(
                        "compression {other} is written as Snappy (Hoppin writes Snappy, ZSTD or uncompressed)"
                    ));
                    None
                }
            };
            let mut out = Vec::new();
            let mut keep = Vec::new();
            let mut rename = Vec::new();
            for fld in e
                .child("fields")
                .map(|f| f.children_named("field"))
                .into_iter()
                .flatten()
            {
                let source = fld.text_of("source_field").unwrap_or("").trim().to_string();
                if source.is_empty() {
                    continue;
                }
                let target = fld.text_of("target_field").unwrap_or("").trim().to_string();
                if !target.is_empty() && target != source {
                    rename.push((source.clone(), target));
                }
                keep.push(source);
            }
            if !keep.is_empty() {
                note("Parquet column types follow Hoppin's types (decimal, integer, date, ...); add a cast step to change one".into());
                out.push(StepDef {
                    name: named(&s.name, "columns"),
                    kind: StepKind::Select {
                        columns: keep,
                        keep_unspecified: false,
                    },
                    note: None,
                });
            }
            if !rename.is_empty() {
                out.push(StepDef {
                    name: named(&s.name, "field names"),
                    kind: StepKind::Rename { columns: rename },
                    note: None,
                });
            }
            out.push(StepDef {
                name: s.name.clone(),
                kind: StepKind::ParquetOutput { file, compression },
                note: None,
            });
            Ok(out)
        }
        "ParquetFileInput" => {
            let Some(file) = e.text_of("hoppin_file") else {
                return Err(format!(
                    "Hop reads the file names from field `{}` of the incoming rows; replace it with a parquet-input step and set its `file`",
                    e.text_of("filename_field").unwrap_or("?").trim()
                ));
            };
            let mut columns = Vec::new();
            let mut rename = Vec::new();
            for f in e
                .child("fields")
                .map(|f| f.children_named("field").collect::<Vec<_>>())
                .unwrap_or_default()
            {
                let src = f.text_of("source_field").map(str::trim).unwrap_or("");
                if src.is_empty() {
                    continue;
                }
                let to = f.text_of("target_field").map(str::trim).unwrap_or(src);
                if !to.is_empty() && to != src {
                    rename.push((src.to_string(), to.to_string()));
                }
                columns.push(src.to_string());
            }
            let mut out = vec![StepDef {
                name: s.name.clone(),
                kind: StepKind::ParquetInput {
                    file: file.to_string(),
                    columns,
                    headers: Vec::new(),
                },
                note: None,
            }];
            if !rename.is_empty() {
                out.push(StepDef {
                    name: named(&s.name, "names"),
                    kind: StepKind::Rename { columns: rename },
                    note: None,
                });
            }
            note("Hop's target types are not applied; Hoppin keeps the file's types".into());
            Ok(out)
        }
        "TypeExitExcelWriterTransform" => {
            let file = file_name(e).ok_or("no file name")?;
            if !file.to_ascii_lowercase().ends_with(".xlsx") {
                return Err(format!("{file}: Hoppin writes .xlsx files only"));
            }
            note("templates, sheet names, cell positions and styles are not applied (Hoppin writes a new workbook)".into());
            one(StepKind::ExcelOutput { file })
        }
        "SelectValues" => select_values(s, notes),
        "JoinRows" => join_rows(s, db),
        "AdvancedXMLOutput" => crate::import_xml::advanced(s, notes),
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
        "Constant" => {
            let mut columns = Vec::new();
            let mut casts = Vec::new();
            for f in e
                .child("fields")
                .map(|f| f.children_named("field").collect::<Vec<_>>())
                .unwrap_or_default()
            {
                let name = f
                    .text_of("name")
                    .ok_or("a field without a name")?
                    .to_string();
                let value = f.text_of("nullif").unwrap_or("").to_string();
                if let Some(t) = f.text_of("type").filter(|t| *t != "String") {
                    let ty = hop_type(t, f.text_of("length"), f.text_of("precision"))
                        .ok_or_else(|| format!("type {t} is not supported"))?;
                    casts.push((name.clone(), parse_type(&ty)?));
                }
                columns.push((name, value));
            }
            let mut out = vec![StepDef {
                name: s.name.clone(),
                kind: StepKind::Constant { columns },
                note: None,
            }];
            if !casts.is_empty() {
                out.push(StepDef {
                    name: named(&s.name, "types"),
                    kind: StepKind::Cast { columns: casts },
                    note: None,
                });
            }
            Ok(out)
        }
        "Delay" => {
            let timeout_field = e
                .text_of("timeout_field")
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_owned);
            let scale_field = if yes(e, "scaletime_from_field") == Some(true) {
                Some(
                    e.text_of("scaletime_field")
                        .map(str::trim)
                        .filter(|v| !v.is_empty())
                        .ok_or("delay scale field is missing")?
                        .to_owned(),
                )
            } else {
                None
            };
            let raw = e.text_of("timeout").unwrap_or("0").trim();
            if raw.contains("${") {
                return Err("delay timeout variables are not supported".into());
            }
            // Hop's static timeout parser falls back to zero and clamps
            // negative values to zero.
            let amount = raw.parse::<i64>().unwrap_or(0).max(0) as u64;
            // Hop DelayMeta recognises these exact static codes and falls
            // back to seconds for every other value. Row scale fields have
            // a separate, more permissive set of aliases.
            let multiplier = match e.text_of("scaletime").unwrap_or("seconds") {
                "milliseconds" => 1,
                "minutes" => 60_000,
                "hours" => 3_600_000,
                _ => 1000,
            };
            if timeout_field.is_some() || scale_field.is_some() {
                one(StepKind::DynamicDelay {
                    amount,
                    scale: multiplier,
                    timeout_field,
                    scale_field,
                })
            } else {
                let millis = amount
                    .checked_mul(multiplier)
                    .filter(|n| *n <= i64::MAX as u64)
                    .ok_or("delay timeout is too large")?;
                one(StepKind::Delay { millis })
            }
        }
        "Dummy" => one(StepKind::Pass),
        "GetVariable" => get_variable(s, db.fed.contains(&s.name)),
        "SystemInfo" => system_info(s, db.fed.contains(&s.name), &mut note),
        "GetFileNames" => get_file_names(s, &mut note),
        "Rest" => rest(s, &mut note),
        "Http" | "HttpPost" => http_client(s, s.type_id == "HttpPost", &mut note),
        "SetVariable" => set_variable(s, &mut note),
        "getXMLData" => get_xml_data(s, &mut note),
        "PipelineExecutor" | "WorkflowExecutor" => executor(s, &mut note),
        "KafkaConsumer" => kafka_consumer(s, db, &mut note),
        "KafkaProducerOutput" => {
            let t = |k: &str| e.text_of(k).map(str::trim).filter(|x| !x.is_empty());
            kafka_security(e)?;
            let topic_column = if yes(e, "topicInField") == Some(true) {
                Some(
                    t("topicField")
                        .ok_or("the topic comes from a field, but no field is named")?
                        .to_string(),
                )
            } else {
                None
            };
            let servers = t("directBootstrapServers")
                .ok_or("the Kafka servers come from a cluster in metadata; write them in the transform (bootstrap servers)")?;
            one(StepKind::KafkaOutput(Box::new(
                hoppin_engine::kafka::KafkaOutputOptions {
                    servers: servers.to_string(),
                    topic: match &topic_column {
                        Some(_) => String::new(),
                        None => t("topic").ok_or("no topic is set")?.to_string(),
                    },
                    topic_column,
                    key: t("keyField").map(str::to_string),
                    message: t("messageField")
                        .ok_or("no message field is set")?
                        .to_string(),
                },
            )))
        }
        "ScriptValueMod" => script_values(s, &mut note),
        "DataSetInput" => data_set_input(s, db),
        "DataSetOutput" => data_set_output(s, db),
        "TableInput" => {
            let conn = s
                .connection
                .as_deref()
                .ok_or("no database connection is set")?;
            let sql = e.text_of("sql").unwrap_or("").trim().to_string();
            if sql.is_empty() {
                return Err("the SQL is empty".into());
            }
            if e.text_of("lookup").is_some_and(|l| !l.trim().is_empty()) {
                if yes(e, "execute_each_row") != Some(true) {
                    note("the query runs once per incoming row (Hop reads one row for the `?` values)".into());
                }
                if yes(e, "variables_active") == Some(false) && sql.contains("${") {
                    note("Hop did not replace variables in this query, Hoppin does".into());
                }
                let url = db.url(conn, notes)?;
                return one(StepKind::DbQuery(Box::new(
                    hoppin_engine::db_query::DbQueryOptions {
                        url,
                        query: sql,
                        params: vec!["*".into()],
                        drop_input: true,
                        ..Default::default()
                    },
                )));
            }
            if let Some(l) = e.text_of("limit").filter(|l| !matches!(*l, "" | "0")) {
                note(format!(
                    "the row limit ({l}) is not carried over; add LIMIT to the query"
                ));
            }
            if yes(e, "variables_active") == Some(false) && sql.contains("${") {
                note("Hop did not replace variables in this query, Hoppin does".into());
            }
            let url = db.url(conn, notes)?;
            one(StepKind::DbInput {
                url,
                query: Some(sql),
                table: None,
                incremental: None,
                incremental_key: Vec::new(),
                lookback: None,
                nulls_every_run: false,
            })
        }
        "DBJoin" => {
            let conn = s
                .connection
                .as_deref()
                .ok_or("no database connection is set")?;
            if e.text_of("sql_from_file")
                .is_some_and(|f| !f.trim().is_empty())
            {
                return Err("SQL read from a file is not supported yet; paste the query".into());
            }
            let sql = e.text_of("sql").unwrap_or("").trim().to_string();
            if sql.is_empty() {
                return Err("the SQL is empty".into());
            }
            let params = e
                .child("parameter")
                .map(|p| {
                    p.children_named("field")
                        .filter_map(|f| f.text_of("name").map(|n| n.trim().to_string()))
                        .filter(|n| !n.is_empty())
                        .collect()
                })
                .unwrap_or_default();
            if let Some(l) = e
                .text_of("rowlimit")
                .filter(|l| !matches!(l.trim(), "" | "0"))
            {
                note(format!(
                    "the row limit ({l}) is not carried over; add LIMIT to the query"
                ));
            }
            if yes(e, "replace_vars") == Some(false) && sql.contains("${") {
                note("Hop did not replace variables in this query, Hoppin does".into());
            }
            let url = db.url(conn, notes)?;
            one(StepKind::DbQuery(Box::new(
                hoppin_engine::db_query::DbQueryOptions {
                    url,
                    query: sql,
                    params,
                    outer: yes(e, "outer_join") == Some(true),
                    ..Default::default()
                },
            )))
        }
        "ExecSql" | "ExecSQL" => {
            let each = yes(e, "execute_each_row") == Some(true);
            let conn = s
                .connection
                .as_deref()
                .ok_or("no database connection is set")?;
            let sql = match e
                .text_of("sql_from_file")
                .map(str::trim)
                .filter(|f| !f.is_empty())
            {
                Some(f) => {
                    let path = db.project.resolve_path(f, db.folder).ok_or_else(|| {
                        format!("the SQL file {f} uses a variable without a value")
                    })?;
                    let text = std::fs::read_to_string(&path).map_err(|err| {
                        format!("cannot read the SQL file {}: {err}", path.display())
                    })?;
                    note(format!(
                        "the SQL was copied from {f}; edit `query` when the file changes"
                    ));
                    text
                }
                None => e.raw_text_of("sql").unwrap_or("").to_string(),
            };
            if sql.trim().is_empty() {
                return Err("the SQL is empty".into());
            }
            let truncate = regex::Regex::new(
                r#"(?i)^\s*TRUNCATE\s+(?:TABLE\s+)?((?:"(?:[^"]|"")+"|[a-z_][\w$]*)(?:\.(?:"(?:[^"]|"")+"|[a-z_][\w$]*))*)\s*;?\s*$"#,
            ).expect("static TRUNCATE recognizer");
            if let Some(target) = truncate.captures(&sql).and_then(|captures| captures.get(1)) {
                note(format!(
                    "standalone TRUNCATE clears every row of {}",
                    target.as_str()
                ));
            }
            let params: Vec<String> = e
                .child("arguments")
                .map(|p| {
                    p.children_named("argument")
                        .filter_map(|f| f.text_of("name").map(|n| n.trim().to_string()))
                        .filter(|n| !n.is_empty())
                        .collect()
                })
                .unwrap_or_default();
            if yes(e, "set_params") != Some(true) && !params.is_empty() {
                return Err("arguments written into the SQL as text (not as `?` values) are not supported yet".into());
            }
            let count = |k: &str| {
                e.text_of(k)
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(str::to_string)
            };
            let url = db.url(conn, notes)?;
            let snowflake = db
                .urls
                .iter()
                .any(|(key, value)| value == "snowflake://" && url == format!("${{{key}}}"));
            let single_statement = yes(e, "single_statement") == Some(true);
            if single_statement && !snowflake && sql.contains("$$") {
                return Err("dollar-quoted ExecSQL needs a resolved Snowflake connection".into());
            }
            if snowflake
                && (!params.is_empty() && single_statement
                    || ["insert_field", "update_field", "delete_field", "read_field"]
                        .iter()
                        .any(|key| count(key).is_some()))
            {
                return Err("Snowflake ExecSQL cannot import bound arguments in single-statement mode or row-count columns".into());
            }
            let mut o = hoppin_engine::db_query::DbQueryOptions {
                url,
                query: sql,
                params,
                execute: true,
                single_statement: snowflake && single_statement,
                literal_sql: yes(e, "replace_variables")
                    .or_else(|| yes(e, "variable_substitution"))
                    .is_some_and(|replace| !replace),
                inserted: count("insert_field"),
                updated: count("update_field"),
                deleted: count("delete_field"),
                read: count("read_field"),
                ..Default::default()
            };
            if each {
                return one(StepKind::DbQuery(Box::new(o)));
            }
            // Once, before any row: Hop sends one row with the counts.
            if !o.params.is_empty() {
                return Err("arguments need “execute for each row”".into());
            }
            o.drop_input = true;
            if db.fed.contains(&s.name) {
                if !db.once_triggers.contains(&s.name) {
                    return Err("one-time ExecSQL needs a single un-fed RowGenerator with no fields and limit = 1".into());
                }
                return one(StepKind::DbQuery(Box::new(o)));
            }
            Ok(vec![
                StepDef {
                    name: named(&s.name, "start"),
                    kind: StepKind::DataGrid {
                        columns: vec!["start".into()],
                        rows: vec![vec!["1".into()]],
                        repeat: 1,
                    },
                    note: None,
                },
                StepDef {
                    name: s.name.clone(),
                    kind: StepKind::DbQuery(Box::new(o)),
                    note: None,
                },
            ])
        }
        "ExecSqlRow" => {
            let conn = s
                .connection
                .as_deref()
                .ok_or("no database connection is set")?;
            let column = e
                .text_of("sql_field")
                .map(str::trim)
                .filter(|f| !f.is_empty())
                .ok_or("no field with the SQL is set")?;
            if yes(e, "sqlFromfile") == Some(true) {
                return Err("the field holds SQL file names; not supported yet".into());
            }
            let count = |k: &str| {
                e.text_of(k)
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(str::to_string)
            };
            if e.text_of("commit")
                .is_some_and(|c| !matches!(c.trim(), "" | "0" | "1"))
            {
                note("the commit size is not used: each row's SQL is committed on its own".into());
            }
            let url = db.url(conn, notes)?;
            one(StepKind::DbQuery(Box::new(
                hoppin_engine::db_query::DbQueryOptions {
                    url,
                    query_column: Some(column.to_string()),
                    execute: true,
                    inserted: count("insert_field"),
                    updated: count("update_field"),
                    deleted: count("delete_field"),
                    read: count("read_field"),
                    ..Default::default()
                },
            )))
        }
        "DBLookup" => {
            let conn = s
                .connection
                .as_deref()
                .ok_or("no database connection is set")?;
            let l = e.child("lookup").ok_or("no lookup settings")?;
            let t = |k: &str| l.text_of(k).map(str::trim).filter(|x| !x.is_empty());
            let drop_missing = yes(l, "eat_row_on_failure") == Some(true);
            let mut keys = Vec::new();
            for k in l.children_named("key") {
                let kt = |n: &str| k.text_of(n).map(str::trim).filter(|x| !x.is_empty());
                let cond = kt("condition").unwrap_or("=");
                if cond != "=" {
                    return Err(format!(
                        "lookup condition `{cond}` is not supported yet (only =)"
                    ));
                }
                let main = kt("name").ok_or("a key without a field")?;
                let field = kt("field").ok_or("a key without a table column")?;
                keys.push((main.to_string(), field.to_string()));
            }
            let mut values = Vec::new();
            let mut defaults = Vec::new();
            for v in l.children_named("value") {
                let vt = |n: &str| v.text_of(n).map(str::trim).filter(|x| !x.is_empty());
                let name = vt("name").ok_or("a return value without a column")?;
                let to = vt("rename").unwrap_or(name);
                values.push((name.to_string(), to.to_string()));
                if let Some(d) = vt("default") {
                    defaults.push((to.to_string(), d.to_string()));
                }
            }
            if keys.is_empty() || values.is_empty() {
                return Err("a database lookup needs at least one key and one return value".into());
            }
            let table = t("table").ok_or("no table")?;
            let table = match t("schema") {
                Some(schema) => format!("{schema}.{table}"),
                None => table.to_string(),
            };
            if yes(l, "fail_on_multiple") == Some(true) {
                note("“fail on multiple results” is not carried over: the first row of a key is used".into());
            }
            note("the table is read once at the start, not queried per row (cache settings are not needed)".into());
            let query = t("orderby").map(|o| format!("SELECT * FROM {table} ORDER BY {o}"));
            let url = db.url(conn, notes)?;
            // “Do not pass the row if the lookup fails”: the key column is
            // looked up too and rows without it are dropped.
            let mut found = "_hoppin_lookup_found".to_string();
            let mut added = false;
            if drop_missing {
                let k = keys.first().ok_or("no lookup keys")?.1.clone();
                match values.iter().find(|(c, _)| *c == k) {
                    Some((_, to)) => found = to.clone(),
                    None => {
                        values.push((k, found.clone()));
                        added = true;
                    }
                }
            }
            let mut out = vec![StepDef {
                name: s.name.clone(),
                kind: StepKind::DbLookup {
                    url,
                    table: query.is_none().then_some(table),
                    query,
                    keys,
                    values,
                    defaults,
                    memory: None,
                },
                note: None,
            }];
            if drop_missing {
                out.push(StepDef {
                    name: named(&s.name, "found"),
                    kind: StepKind::Filter {
                        condition: format!("{} is not null", column(&found)),
                    },
                    note: None,
                });
            }
            if added {
                out.push(StepDef {
                    name: named(&s.name, "found column"),
                    kind: StepKind::Remove {
                        columns: vec![found],
                    },
                    note: None,
                });
            }
            Ok(out)
        }
        "DimensionLookup" => {
            let conn = s
                .connection
                .as_deref()
                .ok_or("no database connection is set")?;
            let t = |k: &str| e.text_of(k).map(str::trim).filter(|x| !x.is_empty());
            if yes(e, "update") != Some(true) {
                return Err("lookup only (no update) is not supported yet; use a db-lookup step on the dimension table".into());
            }
            if yes(e, "use_start_date_alternative") == Some(true) {
                return Err("an alternative start date is not supported yet".into());
            }
            let f = e.child("fields").ok_or("no fields")?;
            let ft = |el: &crate::xml::Element, n: &str| {
                el.text_of(n)
                    .map(str::trim)
                    .filter(|x| !x.is_empty())
                    .map(str::to_string)
            };
            let mut keys = Vec::new();
            for k in f.children_named("key") {
                let stream = ft(k, "name").ok_or("a key without a stream field")?;
                let column = ft(k, "lookup").unwrap_or_else(|| stream.clone());
                keys.push((stream, column));
            }
            if keys.is_empty() {
                return Err("no key fields".into());
            }
            let (mut fields, mut update, mut update_all) = (Vec::new(), Vec::new(), Vec::new());
            for fl in f.children_named("field") {
                let column = ft(fl, "lookup")
                    .or_else(|| ft(fl, "name"))
                    .ok_or("a field without a name")?;
                let stream = ft(fl, "name").unwrap_or_else(|| column.clone());
                let kind = ft(fl, "update").unwrap_or_else(|| "Insert".into());
                match kind.to_ascii_lowercase().replace(' ', "").as_str() {
                    "insert" | "y" => fields.push((stream, column)),
                    "update" | "n" => update.push((stream, column)),
                    "punchthrough" => update_all.push((stream, column)),
                    _ => {
                        return Err(format!(
                            "field `{column}`: update type `{kind}` is not supported yet"
                        ));
                    }
                }
            }
            let d = f.child("date");
            let r = f.child("return").ok_or("no technical key")?;
            let key = ft(r, "name").ok_or("no technical key field")?;
            let method = ft(r, "creation_method").unwrap_or_else(|| "tablemax".into());
            if !method.eq_ignore_ascii_case("tablemax") || yes(r, "use_autoinc") == Some(true) {
                return Err(format!(
                    "technical key creation `{method}` is not supported yet (only “use table maximum + 1”)"
                ));
            }
            let year = |k: &str| t(k).and_then(|y| y.parse::<u32>().ok());
            let table = t("table").ok_or("no table")?;
            let table = match t("schema") {
                Some(schema) => format!("{schema}.{table}"),
                None => table.to_string(),
            };
            if t("commit").is_some() {
                note("the changes are written in one transaction at the end of the run (the commit size is not used)".into());
            }
            let url = db.url(conn, notes)?;
            one(StepKind::Dimension(Box::new(
                hoppin_engine::dimension::DimensionSpec {
                    url,
                    table,
                    keys,
                    fields,
                    update,
                    update_all,
                    output: ft(r, "rename").filter(|n| *n != key),
                    key,
                    version: ft(r, "version"),
                    valid_from: d
                        .and_then(|d| ft(d, "from"))
                        .unwrap_or_else(|| "date_from".into()),
                    valid_to: d
                        .and_then(|d| ft(d, "to"))
                        .unwrap_or_else(|| "date_to".into()),
                    date: d.and_then(|d| ft(d, "name")),
                    start: year("min_year").map_or_else(
                        || hoppin_engine::dimension::START.into(),
                        |y| format!("{y:04}-01-01 00:00:00"),
                    ),
                    end: year("max_year").map_or_else(
                        || hoppin_engine::dimension::END.into(),
                        |y| format!("{y:04}-12-31 23:59:59"),
                    ),
                },
            )))
        }
        "TableOutput" => {
            let conn = s
                .connection
                .as_deref()
                .ok_or("no database connection is set")?;
            if yes(e, "tablename_in_field") == Some(true) {
                return Err(
                    "the table name comes from a field; write one table per pipeline".into(),
                );
            }
            if yes(e, "partitioning_enabled") == Some(true) {
                return Err("partitioning over several tables is not supported".into());
            }
            let table = e.text_of("table").unwrap_or("").trim();
            if table.is_empty() {
                return Err("no target table is set".into());
            }
            let table = match e.text_of("schema").map(str::trim).filter(|x| !x.is_empty()) {
                Some(schema) => format!("{schema}.{table}"),
                None => table.to_string(),
            };
            if yes(e, "ignore_errors") == Some(true) {
                note("Hop ignored insert errors; Hoppin loads all rows or none".into());
            }
            if yes(e, "return_keys") == Some(true) {
                note("returning generated keys is not carried over".into());
            }
            let mut out = Vec::new();
            if yes(e, "specify_fields") == Some(true) {
                let mut keep = Vec::new();
                let mut rename = Vec::new();
                for f in e
                    .child("fields")
                    .map(|f| f.children_named("field"))
                    .into_iter()
                    .flatten()
                {
                    let column = f.text_of("column_name").unwrap_or("").to_string();
                    let stream = f.text_of("stream_name").unwrap_or(&column).to_string();
                    if column.is_empty() {
                        continue;
                    }
                    if stream != column {
                        rename.push((stream.clone(), column));
                    }
                    keep.push(stream);
                }
                if !keep.is_empty() {
                    out.push(StepDef {
                        name: named(&s.name, "fields"),
                        kind: StepKind::Select {
                            columns: keep,
                            keep_unspecified: false,
                        },
                        note: None,
                    });
                }
                if !rename.is_empty() {
                    out.push(StepDef {
                        name: named(&s.name, "column names"),
                        kind: StepKind::Rename { columns: rename },
                        note: None,
                    });
                }
            }
            out.push(StepDef {
                name: s.name.clone(),
                kind: StepKind::DbOutput {
                    stage: None,
                    stage_url: None,
                    url: db.url(conn, notes)?,
                    table,
                    min_rows: 0,
                    work_table: None,
                    truncate: yes(e, "truncate") == Some(true),
                    mode: None,
                    keys: Vec::new(),
                    update: Vec::new(),
                },
                note: None,
            });
            Ok(out)
        }
        "PGBulkLoader" | "MySqlBulkLoader" | "MsSqlServerBulkLoader" => {
            let conn = s
                .connection
                .as_deref()
                .ok_or("no database connection is set")?;
            let table = e.text_of("table").unwrap_or("").trim();
            if table.is_empty() {
                return Err("no target table is set".into());
            }
            let table = match e.text_of("schema").map(str::trim).filter(|x| !x.is_empty()) {
                Some(schema) => format!("{schema}.{table}"),
                None => table.to_string(),
            };
            let (truncate, mode) = if s.type_id == "MsSqlServerBulkLoader" {
                (yes(e, "truncate") == Some(true), None)
            } else if s.type_id == "PGBulkLoader" {
                match e.text_of("load_action").map(str::trim).unwrap_or("INSERT") {
                    "" | "INSERT" => (false, None),
                    "TRUNCATE" => (true, None),
                    other => return Err(format!("load action {other:?} is not supported")),
                }
            } else if yes(e, "replace") == Some(true) {
                // LOAD DATA … REPLACE: a row whose key exists replaces it.
                note(
                    "REPLACE became mode = \"upsert\" on the table's primary key: \
                      existing rows are updated in place instead of deleted and inserted again; \
                      two rows with the same key in the file stop the load (MySQL kept the last)"
                        .into(),
                );
                (false, Some(MergeMode::Upsert))
            } else if yes(e, "ignore") == Some(true) {
                // LOAD DATA … IGNORE: a row whose key exists is skipped.
                note(
                    "IGNORE became mode = \"insert-new\" on the table's primary key; \
                      Hop also kept the first of two rows with the same key in the file, \
                      Hoppin stops on such rows instead (add a unique step to keep one)"
                        .into(),
                );
                (false, Some(MergeMode::InsertNew))
            } else {
                (false, None)
            };
            note(
                "bulk loads use db-output: COPY on PostgreSQL, batched inserts on MySQL \
                  and SQL Server, in one transaction"
                    .into(),
            );
            let mut keep = Vec::new();
            let mut rename = Vec::new();
            let mssql = s.type_id == "MsSqlServerBulkLoader";
            let mappings: Vec<&Element> = if mssql {
                if yes(e, "specify_fields") == Some(true) {
                    e.child("fields")
                        .map(|f| f.children_named("field").collect())
                        .unwrap_or_default()
                } else {
                    Vec::new()
                }
            } else {
                e.children_named("mapping").collect()
            };
            let (table_key, stream_key) = if mssql {
                ("table_field", "stream_field")
            } else {
                ("field_name", "stream_name")
            };
            for m in mappings {
                let column = m.text_of(table_key).unwrap_or("").trim().to_string();
                let stream = m
                    .text_of(stream_key)
                    .map(str::trim)
                    .filter(|x| !x.is_empty())
                    .unwrap_or(&column)
                    .to_string();
                if column.is_empty() {
                    continue;
                }
                if stream != column {
                    rename.push((stream.clone(), column));
                }
                keep.push(stream);
            }
            let mut out = Vec::new();
            if !keep.is_empty() {
                out.push(StepDef {
                    name: named(&s.name, "fields"),
                    kind: StepKind::Select {
                        columns: keep,
                        keep_unspecified: false,
                    },
                    note: None,
                });
            }
            if !rename.is_empty() {
                out.push(StepDef {
                    name: named(&s.name, "column names"),
                    kind: StepKind::Rename { columns: rename },
                    note: None,
                });
            }
            out.push(StepDef {
                name: s.name.clone(),
                kind: StepKind::DbOutput {
                    stage: None,
                    stage_url: None,
                    url: db.url(conn, notes)?,
                    table,
                    min_rows: 0,
                    work_table: None,
                    truncate,
                    mode,
                    keys: Vec::new(),
                    update: Vec::new(),
                },
                note: None,
            });
            Ok(out)
        }
        "InsertUpdate" | "Update" | "Delete" | "SynchronizeAfterMerge" => {
            let sync = s.type_id == "SynchronizeAfterMerge";
            if sync && yes(e, "tablename_in_field") == Some(true) {
                return Err("the table name comes from a field; Hoppin writes to one table".into());
            }
            let flag = if sync {
                Some(
                    e.text_of("operation_order_field")
                        .map(str::trim)
                        .filter(|f| !f.is_empty())
                        .ok_or("no operation field is set")?
                        .to_string(),
                )
            } else {
                None
            };
            let conn = s
                .connection
                .as_deref()
                .ok_or("no database connection is set")?;
            let lookup = e.child("lookup").ok_or("no target table is set")?;
            let table = lookup.text_of("table").unwrap_or("").trim();
            if table.is_empty() {
                return Err("no target table is set".into());
            }
            let table = match lookup
                .text_of("schema")
                .map(str::trim)
                .filter(|x| !x.is_empty())
            {
                Some(schema) => format!("{schema}.{table}"),
                None => table.to_string(),
            };
            // (stream field, table column) pairs: keys, then values.
            let mut keys = Vec::new();
            for k in lookup.children_named("key") {
                let stream = k.text_of("name").unwrap_or("").trim().to_string();
                let column = k.text_of("field").unwrap_or("").trim().to_string();
                let cond = k.text_of("condition").unwrap_or("=").trim();
                if cond != "=" {
                    return Err(format!(
                        "key condition {cond:?} on {column}: only = keys are supported"
                    ));
                }
                if stream.is_empty() || column.is_empty() {
                    continue;
                }
                keys.push((stream, column));
            }
            if keys.is_empty() {
                return Err("no key fields are set".into());
            }
            let mut values = Vec::new();
            let mut update = Vec::new();
            if s.type_id != "Delete" {
                for v in lookup.children_named("value") {
                    let column = v.text_of("name").unwrap_or("").trim().to_string();
                    let stream = v
                        .text_of("rename")
                        .map(str::trim)
                        .filter(|x| !x.is_empty())
                        .unwrap_or(&column)
                        .to_string();
                    if column.is_empty() {
                        continue;
                    }
                    if s.type_id == "Update" || yes(v, "update") != Some(false) {
                        update.push(column.clone());
                    }
                    values.push((stream, column));
                }
            }
            let mode = match s.type_id.as_str() {
                "SynchronizeAfterMerge" => MergeMode::Upsert,
                "InsertUpdate" => {
                    if yes(e, "update_bypassed") == Some(true) || update.is_empty() {
                        // No updates: rows whose key exists are left alone.
                        MergeMode::InsertNew
                    } else {
                        MergeMode::Upsert
                    }
                }
                "Update" => {
                    if yes(e, "error_ignored") == Some(true) {
                        note(
                            "Hop ignored rows with no matching key; Hoppin stops before \
                              changing anything when a key is missing"
                                .into(),
                        );
                    }
                    if update.is_empty() {
                        return Err("no fields to update are set".into());
                    }
                    MergeMode::Update
                }
                _ => MergeMode::Delete,
            };
            if sync {
                note(
                    "inserts, updates and deletes by key, each in its own transaction, committed \
                     together at the end; a key that appears twice in the input stops the load"
                        .into(),
                );
            } else {
                note(format!(
                    "{} by key in one transaction; a key that appears twice in the input stops \
                     the load",
                    mode.name()
                ));
            }
            let mut keep = Vec::new();
            let mut rename = Vec::new();
            for (stream, column) in keys.iter().chain(&values) {
                if keep.contains(stream) {
                    if rename
                        .iter()
                        .any(|(st, c): &(String, String)| st == stream && c != column)
                    {
                        return Err(format!(
                            "field {stream} is written to two columns; Hoppin writes each field once"
                        ));
                    }
                    continue;
                }
                if stream != column {
                    rename.push((stream.clone(), column.clone()));
                }
                keep.push(stream.clone());
            }
            if let Some(f) = &flag
                && !keep.contains(f)
            {
                keep.push(f.clone());
            }
            let mut out = vec![StepDef {
                name: named(&s.name, "fields"),
                kind: StepKind::Select {
                    columns: keep,
                    keep_unspecified: false,
                },
                note: None,
            }];
            if !rename.is_empty() {
                out.push(StepDef {
                    name: named(&s.name, "column names"),
                    kind: StepKind::Rename { columns: rename },
                    note: None,
                });
            }
            let all_values_updated = values.iter().all(|(_, c)| update.contains(c));
            if let Some(flag) = flag {
                let when = |k: &str, d: &str| {
                    e.text_of(k)
                        .map(str::trim)
                        .filter(|v| !v.is_empty())
                        .unwrap_or(d)
                        .to_string()
                };
                out.push(StepDef {
                    name: s.name.clone(),
                    kind: StepKind::DbSync {
                        url: db.url(conn, notes)?,
                        table,
                        keys: keys.into_iter().map(|(_, c)| c).collect(),
                        update: if all_values_updated {
                            Vec::new()
                        } else {
                            update
                        },
                        flag,
                        insert_when: when("order_insert", "new"),
                        update_when: when("order_update", "changed"),
                        delete_when: when("order_delete", "deleted"),
                    },
                    note: None,
                });
                return Ok(out);
            }
            out.push(StepDef {
                name: s.name.clone(),
                kind: StepKind::DbOutput {
                    stage: None,
                    stage_url: None,
                    url: db.url(conn, notes)?,
                    table,
                    min_rows: 0,
                    work_table: None,
                    truncate: false,
                    mode: Some(mode),
                    keys: keys.into_iter().map(|(_, c)| c).collect(),
                    update: if mode == MergeMode::Delete || all_values_updated {
                        Vec::new()
                    } else {
                        update
                    },
                },
                note: None,
            });
            Ok(out)
        }
        other => Err(match crate::catalog::transform(other).ready_after() {
            Some(p) if p > 1 => format!("planned for roadmap Phase {p}"),
            None => crate::catalog::transform(other).label(),
            _ => "not supported by import yet".into(),
        }),
    }
}

/// A JSONPath of the form `$.a.b[*].c.d` (or `$[*].c`): (`a.b`, `c.d`).
fn json_path(path: &str) -> Option<(String, Option<String>, String)> {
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

/// Excel's zero-based column number in A1 notation (0 => A).
fn excel_column_name(mut column: u32) -> String {
    let mut letters = Vec::new();
    loop {
        letters.push(char::from(b'A' + (column % 26) as u8));
        if column < 26 {
            break;
        }
        column = column / 26 - 1;
    }
    letters.into_iter().rev().collect()
}

/// Refuse Text File Input options whose omission could change rows or failures.
#[cfg(test)]
#[path = "text_input_safety_tests.rs"]
mod text_input_safety_tests;

fn text_input_optional(e: &Element) -> bool {
    let files: Vec<_> = match e.child("files") {
        Some(fs) => fs.children_named("file").collect(),
        None => e.child("file").into_iter().collect(),
    };
    files
        .iter()
        .flat_map(|file| file.children_named("file_required"))
        .any(|node| node.text.trim().eq_ignore_ascii_case("N"))
}

/// Stands for `""` while the text fields are converted.
const QUOTED_EMPTY: &str = "\u{1e}";

/// `null_if_not_enclosed`: `""` stays an empty string while an empty
/// unquoted value is NULL.
fn quoted_empty_kept(e: &Element) -> bool {
    yes(e, "null_if_not_enclosed") == Some(true)
        && e.raw_text_of("enclosure").is_some_and(|q| !q.is_empty())
}

/// Whether the row number starts again in each of several files.
fn rows_numbered_per_file(e: &Element) -> bool {
    yes(e, "rownum") == Some(true)
        && yes(e, "rownumByFile") == Some(true)
        && input_file(e)
            .is_ok_and(|file| file.contains('*') || file.contains('?') || file.contains(';'))
}

fn validate_text_file_input(e: &Element) -> Result<(), String> {
    let enabled = |name| yes(e, name) == Some(true);
    let nonempty = |node: &Element, name| node.text_of(name).is_some();
    let separator = e
        .raw_text_of("separator")
        .ok_or("TextFileInput requires an explicit separator")?;
    if separator.chars().count() > 1 {
        // Split on the text as written; only possible without quoting.
        if separator.contains("${")
            || separator.starts_with("$[")
            || separator.contains(['\r', '\n', '\u{1f}'])
            || matches!(separator, "\\t" | "tab" | "auto")
        {
            return Err("TextFileInput separator must be a fixed text".into());
        }
        if e.raw_text_of("enclosure").is_some_and(|q| !q.is_empty()) {
            return Err(
                "TextFileInput separators of several characters are supported only without an enclosure"
                    .into(),
            );
        }
    } else if separator.len() != 1
        || !separator.is_ascii()
        || matches!(separator.as_bytes()[0], 0 | b'\r' | b'\n')
    {
        return Err("TextFileInput separator must be fixed ASCII or a longer text".into());
    }
    if e.raw_text_of("enclosure") == Some(separator) {
        return Err("TextFileInput separator and enclosure cannot be the same character".into());
    }
    let files: Vec<_> = match e.child("files") {
        Some(fs) => fs.children_named("file").collect(),
        None => e.child("file").into_iter().collect(),
    };
    if enabled("accept_filenames") || enabled("passing_through_fields") {
        return Err(
            "TextFileInput filenames or fields from previous rows are not supported".into(),
        );
    }
    if e.child("filters")
        .is_some_and(|f| f.children_named("filter").next().is_some())
        || nonempty(e, "filter")
    {
        return Err("TextFileInput row filters are not supported".into());
    }
    if enabled("line_wrapped") || enabled("layout_paged") {
        return Err("TextFileInput wrapped or paged layouts are not supported".into());
    }
    if enabled("include")
        || enabled("prependFileName")
        || [
            "shortFileFieldName",
            "pathFieldName",
            "hiddenFieldName",
            "lastModificationTimeFieldName",
            "uriNameFieldName",
            "rootUriNameFieldName",
            "extensionFieldName",
            "sizeFieldName",
        ]
        .iter()
        .any(|name| nonempty(e, name))
    {
        return Err(
            "TextFileInput filename or filename-prefixed output fields are not supported".into(),
        );
    }
    if ["error_ignored", "skip_bad_files", "error_line_skipped"]
        .iter()
        .any(|flag| enabled(flag))
        || [
            "file_error_field",
            "file_error_message_field",
            "error_count_field",
            "error_fields_field",
            "error_text_field",
        ]
        .iter()
        .any(|name| nonempty(e, name))
    {
        return Err(
            "TextFileInput error suppression or error output fields are not supported".into(),
        );
    }
    if ["schema_definition", "ignore_fields"]
        .iter()
        .any(|name| nonempty(e, name) && (*name != "ignore_fields" || enabled(name)))
    {
        return Err("TextFileInput external schema definitions are not supported".into());
    }
    if let Some(limit) = e.text_of("limit") {
        limit
            .parse::<i64>()
            .map_err(|_| "TextFileInput row limit must be a fixed integer")?;
    }
    if enabled("rownum") {
        if e.text_of("rownum_field").is_none() {
            return Err("TextFileInput row-number column has no name".into());
        }
        if rows_numbered_per_file(e) && text_input_optional(e) {
            return Err(
                "TextFileInput row numbers that restart per file need required files".into(),
            );
        }
    }
    if let (Some(a), Some(b)) = (
        e.text_of("file_type"),
        e.child("file").and_then(|f| f.text_of("type")),
    ) && !a.eq_ignore_ascii_case(b)
    {
        return Err("TextFileInput has conflicting file types".into());
    }
    if let Some(ty) = e
        .text_of("file_type")
        .or_else(|| e.child("file").and_then(|f| f.text_of("type")))
        && !ty.eq_ignore_ascii_case("CSV")
    {
        return Err("TextFileInput non-CSV file type is not supported".into());
    }
    for f in files {
        if let Some(ty) = f.text_of("type")
            && (!ty.eq_ignore_ascii_case("CSV")
                || e.text_of("file_type")
                    .is_some_and(|root| !root.eq_ignore_ascii_case(ty)))
        {
            return Err("TextFileInput non-CSV or conflicting file type is not supported".into());
        }
        if f.children_named("exclude_filemask")
            .any(|n| !n.text.trim().is_empty())
        {
            return Err("TextFileInput exclusion masks are not supported".into());
        }
        if f.children_named("file_required").any(|n| {
            !n.text.trim().is_empty()
                && !n.text.trim().eq_ignore_ascii_case("Y")
                && !n.text.trim().eq_ignore_ascii_case("N")
        }) {
            return Err("TextFileInput dynamic or unknown file_required is not supported".into());
        }
        if f.text_of("compression")
            .is_some_and(|c| !c.eq_ignore_ascii_case("None") && !c.eq_ignore_ascii_case("GZip"))
            || yes(f, "zipped") == Some(true)
        {
            return Err("TextFileInput explicit compression is not supported".into());
        }
    }
    for field in e
        .child("fields")
        .into_iter()
        .flat_map(|f| f.children_named("field"))
    {
        let name = field
            .text_of("name")
            .ok_or("TextFileInput field has no name")?;
        text_input_type(field, name)?;
        if let Some(marker) = field.raw_text_of("nullif")
            && (!hoppin_engine::funcs::supports_hop_text_null_marker(marker)
                || marker.contains("${"))
        {
            return Err(format!(
                "TextFileInput field {name:?}: NULL marker must be fixed and have supported case behavior"
            ));
        }
        if field
            .raw_text_of("ifnull")
            .is_some_and(|value| value.contains("${"))
        {
            return Err(format!(
                "TextFileInput field {name:?}: variable default is not supported"
            ));
        }
        if field
            .text_of("trim_type")
            .is_some_and(|v| !matches!(v, "none" | "left" | "right" | "both"))
        {
            return Err(format!(
                "TextFileInput field {name:?}: trim type is not supported"
            ));
        }
    }
    Ok(())
}

/// What a declared Text File Input field converts its text to.
struct TextInputType {
    /// `None` keeps the string.
    cast: Option<hoppin_core::data::DataType>,
    /// Grouping and decimal symbols to normalize before the cast.
    group: Option<String>,
    decimal: Option<String>,
    /// Pattern for dates and timestamps.
    date_pattern: Option<String>,
    /// Hop would format this value differently when written without an
    /// output format of its own.
    mask_affects_output: bool,
}

fn text_input_type(field: &Element, name: &str) -> Result<TextInputType, String> {
    let mask = field.text_of("format").unwrap_or("");
    let ty = field.text_of("type").map_or("String", str::trim);
    let unsupported_mask = || {
        Err(format!(
            "TextFileInput field {name:?}: format mask {mask:?} is not supported for type {ty}"
        ))
    };
    let mut out = TextInputType {
        cast: None,
        group: None,
        decimal: None,
        date_pattern: None,
        mask_affects_output: false,
    };
    let cast = match ty {
        "" | "None" | "String" => {
            if !mask.is_empty() {
                return Err(format!(
                    "TextFileInput field {name:?}: formatted string conversion is not supported"
                ));
            }
            return Ok(out);
        }
        "Integer" => {
            if !mask.chars().all(|c| matches!(c, '#' | '0' | ',')) {
                return unsupported_mask();
            }
            out.mask_affects_output = !matches!(mask, "" | "#" | "0");
            "integer"
        }
        "Number" => {
            if !mask.chars().all(|c| matches!(c, '#' | '0' | ',' | '.')) {
                return unsupported_mask();
            }
            out.mask_affects_output = !mask.is_empty();
            "float"
        }
        "Boolean" => {
            if !matches!(mask, "" | "Y/N" | "1/0" | "true/false" | "yes/no") {
                return unsupported_mask();
            }
            out.mask_affects_output = !mask.is_empty();
            "boolean"
        }
        "Date" | "Timestamp" => {
            let pattern = if mask.is_empty() {
                "yyyy/MM/dd HH:mm:ss.SSS"
            } else {
                mask
            };
            if !pattern
                .chars()
                .all(|c| "yMdHmsS".contains(c) || !c.is_ascii_alphabetic())
            {
                return unsupported_mask();
            }
            out.date_pattern = Some(pattern.to_string());
            out.mask_affects_output = true;
            if ty == "Date" && !pattern.contains('H') {
                "date"
            } else {
                "timestamp"
            }
        }
        _ => {
            return Err(format!(
                "TextFileInput field {name:?}: type {ty} is not supported"
            ));
        }
    };
    if matches!(ty, "Integer" | "Number") {
        let group = field.raw_text_of("group").filter(|v| !v.is_empty());
        let decimal = field.raw_text_of("decimal").filter(|v| !v.is_empty());
        out.group = Some(group.unwrap_or(",").to_string());
        out.decimal = decimal.filter(|d| *d != ".").map(str::to_string);
    }
    out.cast = Some(hoppin_engine::definition::parse_type(cast)?);
    Ok(out)
}

/// The expression that writes a field as Text File Output's format mask
/// does, or `None` when the value already prints that way.
fn text_output_format(field: &Element, name: &str) -> Result<Option<String>, String> {
    let mask = field.text_of("format").unwrap_or("");
    let ty = field.text_of("type").map_or("String", str::trim);
    let value = column(name);
    let unsupported = || {
        Err(format!(
            "TextFileOutput field {name:?}: format mask is not supported"
        ))
    };
    let text = |s: &str| literal(s, "String");
    let expr = match ty {
        "Integer" if matches!(mask, "#" | "0") => return Ok(None),
        "Integer" | "Number" | "BigNumber" if hoppin_engine::supports_hop_number_mask(mask) => {
            let symbol = |key: &str, default: &str| {
                text(
                    field
                        .raw_text_of(key)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(default),
                )
            };
            format!(
                "hop_number_format({value}, {}, {}, {})",
                text(mask),
                symbol("decimal", "."),
                symbol("group", ",")
            )
        }
        "Date" | "Timestamp"
            if mask
                .chars()
                .all(|c| "yMdHmsS".contains(c) || !c.is_ascii_alphabetic()) =>
        {
            format!("format_date({value}, {})", text(mask))
        }
        "Boolean" => {
            let Some((yes, no)) = mask.split_once('/') else {
                return unsupported();
            };
            format!(
                "if({value} is null, null, if({value}, {}, {}))",
                text(yes),
                text(no)
            )
        }
        _ => return unsupported(),
    };
    Ok(Some(expr))
}

fn input_file(e: &Element) -> Result<String, String> {
    // Older files list `<file><name>..</name><filemask>..</filemask></file>`
    // once; Hop 2 writes one `<file>` per entry inside `<files>`.
    let entries: Vec<&Element> = match e.child("files") {
        Some(fs) => fs.children_named("file").collect(),
        None => e.child("file").into_iter().collect(),
    };
    fn text<'a>(f: &'a Element, k: &'a str) -> Vec<&'a str> {
        f.children_named(k)
            .map(|n| n.text.trim())
            .filter(|n| !n.is_empty())
            .collect()
    }
    let names: Vec<&str> = entries.iter().flat_map(|f| text(f, "name")).collect();
    let masks: Vec<&str> = entries.iter().flat_map(|f| text(f, "filemask")).collect();
    let recursive = entries.iter().any(|f| {
        f.text_of("include_subfolders")
            .is_some_and(|v| v.eq_ignore_ascii_case("Y"))
    });
    if recursive && names.iter().any(|name| name.contains("://")) {
        return Err("recursive inputs support local paths only".into());
    }
    if recursive
        && entries
            .iter()
            .any(|f| f.text_of("exclude_filemask").is_some())
    {
        return Err("recursive inputs with an exclude file mask are not supported yet".into());
    }
    match (names.as_slice(), masks.as_slice()) {
        ([name], []) => {
            if recursive {
                Ok(format!("{}/**/*", name.trim_end_matches(['/', '\\'])))
            } else {
                Ok(name.to_string())
            }
        }
        ([folder], [mask]) => {
            let glob = crate::import_wf::regex_to_glob(mask).ok_or_else(|| {
                format!(
                    "the file mask `{mask}` is a regular expression Hoppin cannot turn into `*` and `?`; write the pattern with `*` and `?`"
                )
            })?;
            let root = folder.trim_end_matches(['/', '\\']);
            Ok(if recursive {
                format!("{root}/**/{glob}")
            } else {
                format!("{root}/{glob}")
            })
        }
        ([], _) => Err("no file".into()),
        _ => {
            Err("reads several files or folders; one file or one folder with a mask for now".into())
        }
    }
}

fn select_values(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let mut out = Vec::new();
    let fields_el = e.child("fields");
    let mut select = Vec::new();
    let mut selected_fields = Vec::new();
    let mut rename = Vec::new();
    let mut remove = Vec::new();
    let mut casts = Vec::new();
    let mut dates = Vec::new();
    let mut unspecified = false;
    if let Some(fe) = fields_el {
        unspecified = yes(fe, "select_unspecified").unwrap_or(false);
        for f in fe.children_named("field") {
            let name = f
                .text_of("name")
                .ok_or("a field without a name")?
                .to_string();
            let target = f
                .text_of("rename")
                .filter(|r| *r != name)
                .map(str::to_string);
            if let Some(r) = &target {
                rename.push((name.clone(), r.clone()));
            }
            selected_fields.push((name.clone(), target));
            if f.text_of("length").is_some_and(|l| l != "-2" && l != "-1") {
                notes.push(format!("{}: field lengths are not applied", s.name));
            }
            select.push(name);
        }
        for r in fe.children_named("remove") {
            if let Some(n) = r.text_of("name") {
                remove.push(n.to_string());
            }
        }
        for m in fe.children_named("meta") {
            let name = m
                .text_of("rename")
                .or_else(|| m.text_of("name"))
                .ok_or("a type change without a name")?;
            // The meta tab can rename a field too.
            if let (Some(from), Some(to)) = (m.text_of("name"), m.text_of("rename"))
                && from != to
                && !to.trim().is_empty()
                && !rename.iter().any(|(_, t)| t == to)
            {
                rename.push((from.to_string(), to.to_string()));
            }
            if let Some(t) = m.text_of("type") {
                let ty = hop_type(t, m.text_of("length"), m.text_of("precision"))
                    .ok_or_else(|| format!("type {t} is not supported"))?;
                // A vector: written the way Hop does ([1.0,2.0]).
                if t == "Vector" {
                    dates.push((name.to_string(), format!("vector_text({})", column(name))));
                    continue;
                }
                // Text to a date with a format mask: read with that pattern.
                if let ("Date" | "Timestamp", Some(mask)) = (t, m.text_of("conversion_mask"))
                    && hoppin_engine::funcs::check_date_pattern(mask).is_ok()
                {
                    let timed = t == "Timestamp" || mask.contains(['H', 'm', 's']);
                    if t == "Timestamp" {
                        notes.push(format!("{}: JDBC timestamps with ordinary one- or two-digit fields are accepted before the mask; Java overflow normalization, unusual numeric fields and time-zone behavior may differ", s.name));
                    }
                    dates.push((
                        name.to_string(),
                        format!(
                            "{}({}, '{}')",
                            if t == "Timestamp" {
                                "hop_to_timestamp"
                            } else if timed {
                                "to_timestamp"
                            } else {
                                "to_date"
                            },
                            column(name),
                            mask.replace('\'', "''")
                        ),
                    ));
                    continue;
                }
                // A number to text with fixed decimals (`#.0`, `0.00`):
                // round as Hop's rounding type says, then write it.
                // The positive pattern only (`0.0;-0.0`); `0` or `#` alone
                // is a whole number.
                let places = m
                    .text_of("conversion_mask")
                    .filter(|_| t == "String")
                    .map(|mask| mask.split(';').next().unwrap_or(mask))
                    .and_then(|mask| {
                        let (int, frac) = mask.split_once('.').unwrap_or((mask, ""));
                        let ok = !int.is_empty()
                            && int.chars().all(|c| "#0".contains(c))
                            && (mask.contains('.') != frac.is_empty())
                            && frac.chars().all(|c| c == '0');
                        ok.then_some(frac.len())
                    });
                let func = match m.text_of("roundingType").unwrap_or("half_even") {
                    "half_even" => Some("round_half_even"),
                    "half_up" => Some("round"),
                    "up" => Some("round_up"),
                    "down" => Some("round_down"),
                    _ => None,
                };
                if let (Some(n), Some(func)) = (places, func) {
                    dates.push((
                        name.to_string(),
                        // With exactly n decimals, as Hop writes them (60.0).
                        format!("to_text({func}({}, {n}), {n})", column(name)),
                    ));
                    continue;
                }
                if m.text_of("conversion_mask").is_some() {
                    notes.push(format!(
                        "{}: format masks of type changes are not applied ({name})",
                        s.name
                    ));
                }
                casts.push((name.to_string(), parse_type(&ty)?));
            }
        }
    }
    let mut push = |suffix: &str, kind: StepKind| {
        out.push(StepDef {
            name: named(&s.name, suffix),
            kind,
            note: None,
        });
    };
    let copies = !unspecified
        && select
            .iter()
            .enumerate()
            .any(|(i, n)| select[..i].contains(n));
    if copies {
        // A copy writes its target before the final select. Refuse collisions
        // that would overwrite another selected source or duplicate a name.
        let mut output_names = std::collections::BTreeSet::new();
        for (name, target) in &selected_fields {
            let output = target.as_ref().unwrap_or(name);
            if !output_names.insert(output) {
                return Err(format!(
                    "selecting multiple fields as `{output}` is not supported"
                ));
            }
            if target
                .as_ref()
                .is_some_and(|target| select.contains(target))
            {
                return Err(format!(
                    "copy target `{output}` would overwrite a selected source field"
                ));
            }
        }
        // A field selected more than once (each time under another name):
        // copy it with `calc`, then select the new names.
        let mut targets = Vec::new();
        let mut calc = Vec::new();
        for (name, target) in &selected_fields {
            if let Some(target) = target {
                calc.push((target.clone(), column(name)));
                targets.push(target.clone());
                // Field renames are handled by the copy; keep metadata renames.
                if let Some(i) = rename
                    .iter()
                    .position(|(from, to)| from == name && to == target)
                {
                    rename.remove(i);
                }
            } else {
                targets.push(name.clone());
            }
        }
        push("copies", StepKind::Calc { columns: calc });
        push(
            "select",
            StepKind::Select {
                columns: targets,
                keep_unspecified: false,
            },
        );
    } else if !select.is_empty() {
        push(
            "",
            StepKind::Select {
                columns: select,
                keep_unspecified: unspecified,
            },
        );
    }
    if !remove.is_empty() {
        push("remove", StepKind::Remove { columns: remove });
    }
    if !rename.is_empty() {
        push("rename", StepKind::Rename { columns: rename });
    }
    if !casts.is_empty() {
        push("types", StepKind::Cast { columns: casts });
    }
    if !dates.is_empty() {
        push("dates", StepKind::Calc { columns: dates });
    }
    // Give the first step the transform's own name.
    if let Some(first) = out.first_mut() {
        first.name = s.name.clone();
    }
    if out.is_empty() {
        out.push(StepDef {
            name: s.name.clone(),
            kind: StepKind::Pass,
            note: None,
        });
    }
    Ok(out)
}

/// A Hop condition (`<condition>`) → a Hoppin condition expression.
/// Hop's Join rows: every row of one input with every row of the other
/// (`join` with `how = "cross"`), then the optional condition as a filter.
fn join_rows(s: &Step, db: &DbCtx) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let mut inputs = db.incoming.get(&s.name).cloned().unwrap_or_default();
    if inputs.len() < 2 {
        return Err(format!(
            "joins {} input(s); Join rows needs at least two",
            inputs.len()
        ));
    }
    // The main step's rows come first.
    let main = e.text_of("main").map(str::trim).filter(|m| !m.is_empty());
    if let Some(m) = main
        && let Some(i) = inputs.iter().position(|x| x == m)
    {
        let m = inputs.remove(i);
        inputs.insert(0, m);
    }
    let condition = match e.child("compare").and_then(|c| c.child("condition")) {
        Some(c)
            if c.text_of("leftvalue").is_some()
                || c.text_of("function") == Some("TRUE")
                || c.child("conditions")
                    .is_some_and(|l| !l.children.is_empty()) =>
        {
            Some(condition(c)?)
        }
        _ => None,
    };
    // Two inputs: one join; more: a chain, each adding the next input.
    let mut out = Vec::new();
    let mut left = inputs[0].clone();
    let last = inputs.len() - 1;
    for (i, right) in inputs.iter().enumerate().skip(1) {
        let name = if i < last {
            format!("{} (pairs {i})", s.name)
        } else if condition.is_some() {
            format!("{} (pairs)", s.name)
        } else {
            s.name.clone()
        };
        out.push(StepDef {
            name: name.clone(),
            kind: StepKind::Join {
                left: left.clone(),
                right: right.clone(),
                keys: Vec::new(),
                right_keys: Vec::new(),
                how: "cross".into(),
                memory: None,
            },
            note: None,
        });
        left = name;
    }
    if let Some(condition) = condition {
        out.push(StepDef {
            name: s.name.clone(),
            kind: StepKind::Filter { condition },
            note: None,
        });
    }
    Ok(out)
}

#[cfg(test)]
#[path = "condition_order_tests.rs"]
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
        match func {
            "=" | "<>" | "<" | "<=" | ">" | ">=" => format!("{l} {func} {right}"),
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

/// A CSV / text input; without a header row, Hop names the columns after
/// its fields, so a `rename` follows (`column_1` → the first field).
fn with_field_names(s: &Step, kind: StepKind, csv_fields: bool) -> Result<Vec<StepDef>, String> {
    let no_header = matches!(
        kind,
        StepKind::CsvInput {
            header: Some(false),
            ..
        }
    );
    let mut out = vec![StepDef {
        name: s.name.clone(),
        kind,
        note: None,
    }];
    if csv_fields {
        let names: Vec<String> = s
            .element
            .child("fields")
            .map(|f| {
                f.children_named("field")
                    .map(|field| {
                        field
                            .text_of("name")
                            .map(|name| name.trim().trim_start_matches('\u{feff}').to_string())
                            .ok_or("a CSV field has no name")
                    })
                    .collect::<Result<Vec<_>, _>>()
            })
            .transpose()?
            .unwrap_or_default();
        let unique: std::collections::BTreeSet<_> = names.iter().collect();
        if unique.len() != names.len() {
            return Err("duplicate CSV field names are not supported yet".into());
        }
        if !names.is_empty() {
            out.push(StepDef {
                name: named(&s.name, "fields"),
                kind: StepKind::CsvFields {
                    columns: names,
                    header: !no_header,
                },
                note: None,
            });
        }
    } else if no_header {
        let columns: Vec<(String, String)> = s
            .element
            .child("fields")
            .map(|f| f.children_named("field").collect::<Vec<_>>())
            .unwrap_or_default()
            .iter()
            .enumerate()
            .filter_map(|(i, f)| {
                let n = f.text_of("name")?.trim().trim_start_matches('\u{feff}');
                (!n.is_empty()).then(|| (format!("column_{}", i + 1), n.to_string()))
            })
            .collect();
        if !columns.is_empty() {
            out.push(StepDef {
                name: named(&s.name, "field names"),
                kind: StepKind::Rename { columns },
                note: None,
            });
        }
    }
    let trims: Vec<(String, String)> = s
        .element
        .child("fields")
        .map(|f| f.children_named("field").collect::<Vec<_>>())
        .unwrap_or_default()
        .iter()
        .filter_map(|f| {
            let n = f.text_of("name")?.trim().trim_start_matches('\u{feff}');
            let mut expr = column(n);
            if let Some(func) = match f.text_of("trim_type").map(str::trim) {
                Some("left") => Some("ltrim"),
                Some("right") => Some("rtrim"),
                Some("both") => Some("trim"),
                _ => None,
            } {
                expr = format!("{func}({expr})");
            }
            // A vector field: Hop writes it back as floats ([1.0,2.0]).
            if f.text_of("type").map(str::trim) == Some("Vector") {
                expr = format!("vector_text({expr})");
            }
            (!n.is_empty() && expr != column(n)).then(|| (n.to_string(), expr))
        })
        .collect();
    if !trims.is_empty() {
        out.push(StepDef {
            name: named(&s.name, "trim"),
            kind: StepKind::Calc { columns: trims },
            note: None,
        });
    }
    Ok(out)
}

/// YAML input from a field preserves the input row and appends extracted fields.
fn yaml_in_field(s: &Step, note: &mut impl FnMut(String)) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    if yes(e, "IsAFile") == Some(true)
        || yes(e, "include") == Some(true)
        || yes(e, "rownum") == Some(true)
    {
        return Err("YAML file paths and filename or row-number columns in field mode are not supported yet".into());
    }
    if e.text_of("limit").is_some_and(|l| l != "0") {
        return Err("YAML field mode with a row limit is not supported yet".into());
    }
    let column = e
        .text_of("YamlField")
        .ok_or("YAML field is not set")?
        .to_string();
    let mut fields = Vec::new();
    let mut casts = Vec::new();
    for f in e
        .child("fields")
        .map(|f| f.children_named("field").collect::<Vec<_>>())
        .unwrap_or_default()
    {
        let name = f
            .text_of("name")
            .ok_or("a YAML field has no name")?
            .to_string();
        let path = f
            .text_of("path")
            .ok_or("a YAML field has no path")?
            .to_string();
        if let Some(t) = f
            .text_of("type")
            .filter(|t| !matches!(*t, "String" | "None"))
        {
            let ty = hop_type(t, f.text_of("length"), f.text_of("precision"))
                .ok_or_else(|| format!("field `{name}`: type {t} is not supported"))?;
            casts.push((name.clone(), parse_type(&ty)?));
        }
        fields.push((name, path));
    }
    hoppin_engine::json::YamlFields::new(column.clone(), fields.clone())?;
    note("YAML field input: verify type conversions and malformed, NULL or empty documents against Hop".into());
    let mut out = vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::YamlFields { column, fields },
        note: None,
    }];
    if !casts.is_empty() {
        out.push(StepDef {
            name: named(&s.name, "types"),
            kind: StepKind::Cast { columns: casts },
            note: None,
        });
    }
    Ok(out)
}

/// JSON input reading a field: one value per path for each row (a `calc`
/// with `json_value`), then a `cast` for typed fields. Paths that give
/// several values (`[*]`, `..`, functions) make more rows in Hop and are
/// not converted.
fn json_in_field(s: &Step, note: &mut impl FnMut(String)) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let source = e
        .text_of("valueField")
        .map(str::trim)
        .filter(|f| !f.is_empty())
        .ok_or("reads JSON from a field, but the field is not set")?;
    if let Some(out) = json_in_field_rows(s, source, note)? {
        return Ok(out);
    }
    let mut columns = Vec::new();
    let mut casts = Vec::new();
    for f in e
        .child("fields")
        .map(|f| f.children_named("field").collect::<Vec<_>>())
        .unwrap_or_default()
    {
        let name = f
            .text_of("name")
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .ok_or("a field without a name")?
            .to_string();
        let path = f.text_of("path").unwrap_or("").trim();
        if path.contains(['*', '(', '?']) || path.contains("..") {
            return Err(format!(
                "field `{name}`: path {path} gives several values (one row each in Hop); only paths to one value are converted"
            ));
        }
        columns.push((
            name.clone(),
            format!(
                "json_value({}, '{}')",
                column(source),
                path.replace('\'', "''")
            ),
        ));
        if let Some(t) = f
            .text_of("type")
            .map(str::trim)
            .filter(|t| !t.is_empty() && *t != "String" && *t != "None")
        {
            let ty = hop_type(t, f.text_of("length"), f.text_of("precision"))
                .ok_or_else(|| format!("field `{name}`: type {t} is not supported"))?;
            casts.push((name, parse_type(&ty)?));
        }
    }
    if columns.is_empty() {
        return Err("no fields are set".into());
    }
    if e.text_of("defaultPathLeafToNull")
        .is_some_and(|t| t.trim() == "N")
        || e.text_of("ignoreMissingPath")
            .is_some_and(|t| t.trim() == "N")
    {
        note("a missing path gives an empty value; Hop stops on it with these settings".into());
    }
    let mut out = vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::Calc { columns },
        note: None,
    }];
    if !casts.is_empty() {
        out.push(StepDef {
            name: named(&s.name, "types"),
            kind: StepKind::Cast { columns: casts },
            note: None,
        });
    }
    if yes(e, "removeSourceField") == Some(true) {
        out.push(StepDef {
            name: named(&s.name, "remove source"),
            kind: StepKind::Remove {
                columns: vec![source.to_string()],
            },
            note: None,
        });
    }
    Ok(out)
}

/// JSON input from a field whose paths name every element of one array
/// (`$.items[*].sku`): a `json-explode` step, one row per element.
fn json_in_field_rows(
    s: &Step,
    source: &str,
    note: &mut impl FnMut(String),
) -> Result<Option<Vec<StepDef>>, String> {
    let e = &s.element;
    let fields: Vec<&Element> = e
        .child("fields")
        .map(|f| f.children_named("field").collect())
        .unwrap_or_default();
    if !fields
        .iter()
        .any(|f| f.text_of("path").unwrap_or("").contains("[*]"))
    {
        return Ok(None);
    }
    let mut root: Option<&str> = None;
    let mut pairs = Vec::new();
    let mut casts = Vec::new();
    for f in &fields {
        let name = f
            .text_of("name")
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .ok_or("a field without a name")?
            .to_string();
        let path = f.text_of("path").unwrap_or("").trim();
        let split = path
            .strip_prefix('$')
            .and_then(|p| p.split_once("[*]"))
            .filter(|(pre, rest)| {
                !rest.contains(['*', '(', '?'])
                    && !rest.contains("..")
                    && !pre.contains(['*', '(', '?'])
            });
        let Some((prefix, rest)) = split else {
            return Err(format!(
                "field `{name}`: path {path}: with one row per array element, every field reads the same array, like $.items[*].sku"
            ));
        };
        match root {
            None => root = Some(prefix),
            Some(r) if r != prefix => {
                return Err(format!(
                    "fields read from two arrays (${r}[*] and ${prefix}[*]); one array per step"
                ));
            }
            _ => {}
        }
        pairs.push((name.clone(), format!("${rest}")));
        if let Some(t) = f
            .text_of("type")
            .map(str::trim)
            .filter(|t| !t.is_empty() && *t != "String" && *t != "None")
        {
            let ty = hop_type(t, f.text_of("length"), f.text_of("precision"))
                .ok_or_else(|| format!("field `{name}`: type {t} is not supported"))?;
            casts.push((name, parse_type(&ty)?));
        }
    }
    let root = root.unwrap_or("");
    note(
        "one row per array element; a row whose array is empty stays as one row with empty values (keep-empty = false leaves it out)"
            .into(),
    );
    let mut out = vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::JsonExplode {
            column: source.to_string(),
            path: (!root.is_empty()).then(|| format!("${root}")),
            fields: pairs,
            number: None,
            keep_empty: true,
            keep: yes(e, "removeSourceField") != Some(true),
        },
        note: None,
    }];
    if !casts.is_empty() {
        out.push(StepDef {
            name: named(&s.name, "types"),
            kind: StepKind::Cast { columns: casts },
            note: None,
        });
    }
    Ok(Some(out))
}

/// Hop SystemInfo date values are local civil timestamps. Unimplemented
/// values are rejected rather than approximating pipeline start or JVM state.
fn system_info(s: &Step, fed: bool, note: &mut dyn FnMut(String)) -> Result<Vec<StepDef>, String> {
    let mut columns = Vec::new();
    let fields = s
        .element
        .child("fields")
        .ok_or("no system information fields")?;
    for field in fields.children_named("field") {
        let name = field
            .text_of("name")
            .ok_or("a system information field has no name")?
            .to_string();
        if columns.iter().any(|(existing, _)| existing == &name) {
            return Err(format!("duplicate system information field `{name}`"));
        }
        let kind = field
            .text_of("type")
            .ok_or_else(|| format!("field `{name}` has no system information type"))?;
        let date = match kind {
            "yesterday start" | "yesterday end" => Some("add_days(today(), -1)"),
            "today start" | "today end" => Some("today()"),
            "tomorrow start" | "tomorrow end" => Some("add_days(today(), 1)"),
            "last month start" | "last month end" => Some("add_months(today(), -1)"),
            "this month start" | "this month end" => Some("today()"),
            "next month start" | "next month end" => Some("add_months(today(), 1)"),
            "system date (variable)" => None,
            other => {
                return Err(format!(
                    "system information type `{other}` is not supported yet"
                ));
            }
        };
        let pattern = "yyyy-MM-dd HH:mm:ss.SSS";
        let expression = if let Some(date) = date {
            let day = if kind.contains("month start") {
                format!("first_day({date})")
            } else if kind.contains("month end") {
                format!("last_day({date})")
            } else {
                date.to_string()
            };
            if kind.ends_with(" end") {
                format!(
                    "to_timestamp(concat(format_date({day}, 'yyyy-MM-dd'), ' 23:59:59.999'), '{pattern}')"
                )
            } else {
                format!("to_timestamp({day})")
            }
        } else {
            format!("to_timestamp(format_date(now(), '{pattern}'), '{pattern}')")
        };
        columns.push((name, expression));
    }
    if columns.is_empty() {
        return Err("no system information fields".into());
    }
    note("SystemInfo uses Hoppin local time; verify the Hop JVM time zone and daylight-saving boundaries".into());
    if fed {
        note("SystemInfo fields replace input columns with the same name in Hoppin; check for duplicate names".into());
        return Ok(vec![StepDef {
            name: s.name.clone(),
            kind: StepKind::Calc { columns },
            note: None,
        }]);
    }
    let mut seed = "__hoppin_system_seed".to_string();
    while columns
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case(&seed))
    {
        seed.push('_');
    }
    Ok(vec![
        StepDef {
            name: named(&s.name, "seed"),
            kind: StepKind::DataGrid {
                columns: vec![seed.clone()],
                rows: vec![vec!["1".into()]],
                repeat: 1,
            },
            note: None,
        },
        StepDef {
            name: s.name.clone(),
            kind: StepKind::Calc { columns },
            note: None,
        },
        StepDef {
            name: named(&s.name, "remove seed"),
            kind: StepKind::Remove {
                columns: vec![seed],
            },
            note: None,
        },
    ])
}

/// Get variables: one row of `${...}` values when nothing feeds it (a
/// `data-grid`), the values added to each row otherwise (a `constant`);
/// then a `cast` for typed fields.
fn get_variable(s: &Step, fed: bool) -> Result<Vec<StepDef>, String> {
    let mut columns = Vec::new();
    let mut casts = Vec::new();
    for f in s
        .element
        .child("fields")
        .map(|f| f.children_named("field").collect::<Vec<_>>())
        .unwrap_or_default()
    {
        let name = f
            .text_of("name")
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .ok_or("a field without a name")?
            .to_string();
        let value = f.text_of("variable").unwrap_or("").trim().to_string();
        if let Some(t) = f
            .text_of("type")
            .map(str::trim)
            .filter(|t| !t.is_empty() && *t != "String" && *t != "None")
        {
            let ty = hop_type(t, f.text_of("length"), f.text_of("precision"))
                .ok_or_else(|| format!("field `{name}`: type {t} is not supported"))?;
            casts.push((name.clone(), parse_type(&ty)?));
        }
        columns.push((name, value));
    }
    if columns.is_empty() {
        return Err("no fields are set".into());
    }
    let kind = if fed {
        StepKind::Constant { columns }
    } else {
        StepKind::DataGrid {
            rows: vec![columns.iter().map(|(_, v)| v.clone()).collect()],
            columns: columns.into_iter().map(|(n, _)| n).collect(),
            repeat: 1,
        }
    };
    let mut out = vec![StepDef {
        name: s.name.clone(),
        kind,
        note: None,
    }];
    if !casts.is_empty() {
        out.push(StepDef {
            name: named(&s.name, "types"),
            kind: StepKind::Cast { columns: casts },
            note: None,
        });
    }
    Ok(out)
}

/// Simple mapping: the sub-pipeline's transforms between its Mapping input
/// and Mapping output, placed inline (a straight line of transforms only),
/// with renames for the mapped field names.
fn simple_mapping(
    s: &Step,
    notes: &mut Vec<String>,
    db: &mut DbCtx,
) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let file = e
        .text_of("filename")
        .map(str::trim)
        .filter(|f| !f.is_empty())
        .ok_or("no sub-pipeline file is set")?;
    let path = db
        .project
        .resolve_path(file, db.folder)
        .ok_or_else(|| format!("the sub-pipeline {file} uses a variable without a value"))?;
    let canonical = hoppin_core::paths::canonicalize(&path)
        .map_err(|err| format!("sub-pipeline {}: {err}", path.display()))?;
    if db.mapping_paths.contains(&canonical) {
        return Err(format!(
            "sub-pipeline {}: recursive Simple mapping",
            path.display()
        ));
    }
    let child =
        HopFile::read(&path).map_err(|err| format!("sub-pipeline {}: {err}", path.display()))?;
    let maps = e.child("mappings");
    let side = |k: &str| -> Vec<&Element> {
        maps.and_then(|m| m.child(k))
            .map(|x| x.children_named("mapping").collect())
            .unwrap_or_default()
    };
    let (inputs, outputs) = (side("input"), side("output"));
    if inputs.len() > 1 || outputs.len() > 1 {
        return Err("several input or output mappings; one of each for now".into());
    }
    if maps
        .and_then(|m| m.child("parameters"))
        .is_some_and(|p| p.children_named("variablemapping").next().is_some())
    {
        return Err("passes parameters to the sub-pipeline; not supported yet".into());
    }
    let pairs = |m: Option<&&Element>| -> Vec<(String, String)> {
        m.map(|m| {
            m.children_named("connector")
                .filter_map(|c| {
                    let p = c.text_of("parent")?.trim().to_string();
                    let k = c.text_of("child")?.trim().to_string();
                    (!p.is_empty() && !k.is_empty() && p != k).then_some((p, k))
                })
                .collect()
        })
        .unwrap_or_default()
    };
    // The straight line from Mapping input to Mapping output.
    let hops: Vec<_> = child.enabled_hops().collect();
    let start = child
        .steps
        .iter()
        .filter(|x| x.type_id == "MappingInput")
        .collect::<Vec<_>>();
    let [start] = start.as_slice() else {
        return Err(format!("sub-pipeline {file}: one Mapping input is needed"));
    };
    let mut line = Vec::new();
    let mut at = start.name.clone();
    loop {
        let next: Vec<_> = hops.iter().filter(|h| h.from == at).collect();
        let [h] = next.as_slice() else {
            return Err(format!(
                "sub-pipeline {file}: `{at}` sends rows to {} transforms; only a straight line of transforms is placed inline",
                next.len()
            ));
        };
        if hops.iter().filter(|x| x.to == h.to).count() > 1 {
            return Err(format!(
                "sub-pipeline {file}: `{}` reads from several transforms; only a straight line is placed inline",
                h.to
            ));
        }
        let t = child.step(&h.to).ok_or("a hop to a missing transform")?;
        if t.type_id == "MappingOutput" {
            break;
        }
        if line.len() > child.steps.len() {
            return Err(format!("sub-pipeline {file}: the hops go round in a loop"));
        }
        line.push(t);
        at = t.name.clone();
    }
    let folder = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let mut sub = DbCtx {
        project: db.project,
        folder: &folder,
        urls: std::mem::take(&mut db.urls),
        connection_variables: db.connection_variables.clone(),
        fed: hops.iter().map(|h| h.to.clone()).collect(),
        once_triggers: Default::default(),
        incoming: Default::default(),
        integer_fields: db.integer_fields.clone(),
        mapping_paths: {
            let mut paths = db.mapping_paths.clone();
            paths.push(canonical);
            paths
        },
    };
    let mut out = Vec::new();
    let into = pairs(inputs.first());
    if !into.is_empty() {
        out.push(StepDef {
            name: named(&s.name, "input names"),
            kind: StepKind::Rename {
                columns: into.clone(),
            },
            note: None,
        });
    }
    let mut problems = Vec::new();
    for t in line {
        let mut child_notes = Vec::new();
        match step(t, &mut child_notes, &mut sub) {
            Ok(v) => out.extend(v.into_iter().map(|mut d| {
                d.name = format!("{} / {}", s.name, d.name);
                d
            })),
            Err(err) => problems.push(format!("{} ({}): {err}", t.name, t.type_id)),
        }
        notes.extend(child_notes.into_iter().map(|n| format!("{} / {n}", s.name)));
    }
    db.urls = sub.urls;
    if !problems.is_empty() {
        return Err(format!("in sub-pipeline {file}: {}", problems.join("; ")));
    }
    let mut back: Vec<(String, String)> = pairs(outputs.first())
        .into_iter()
        .map(|(p, k)| (k, p))
        .collect();
    let rename_back = inputs.first().is_some_and(|m| {
        m.text_of("rename_on_output")
            .is_some_and(|v| v.trim() == "Y")
    });
    if rename_back {
        for (p, k) in into {
            if !back.iter().any(|(from, _)| *from == k) {
                back.push((k, p));
            }
        }
    }
    if !back.is_empty() {
        out.push(StepDef {
            name: named(&s.name, "output names"),
            kind: StepKind::Rename { columns: back },
            note: None,
        });
    }
    if out.is_empty() {
        out.push(StepDef {
            name: s.name.clone(),
            kind: StepKind::Pass,
            note: None,
        });
    }
    notes.push(format!(
        "{}: the sub-pipeline {file} is placed inline",
        s.name
    ));
    for p in &child.parameters {
        if let Some(d) = p.default.as_deref().filter(|d| !d.is_empty()) {
            notes.push(format!(
                "{}: the sub-pipeline's parameter {} (default {d}) is now this pipeline's ${{{}}}; give it that default here if it has none",
                s.name, p.name, p.name
            ));
        }
    }
    Ok(out)
}

/// Pipeline executor and Workflow executor (one row per run) as
/// `run-each`.
fn executor(s: &Step, note: &mut dyn FnMut(String)) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let text = |k: &str| e.text_of(k).map(str::trim).filter(|t| !t.is_empty());
    let file_column = if text("filenameInField").is_some_and(|t| t.eq_ignore_ascii_case("y")) {
        Some(
            text("filenameField")
                .ok_or("takes the file name from a field, but names no field")?
                .to_string(),
        )
    } else {
        None
    };
    let file = match &file_column {
        Some(_) => "",
        None => text("filename").ok_or("no file is set")?,
    };
    if text("group_time").is_some_and(|g| g != "0") {
        return Err("runs once per time window; not supported yet".into());
    }
    let group_size = match text("group_size") {
        None | Some("1") => None,
        Some(g) => Some(
            g.parse::<usize>()
                .map_err(|_| format!("the group size `{g}` is not a number of rows"))?,
        ),
    };
    let group: Vec<String> = text("group_field")
        .map(|g| vec![g.to_string()])
        .unwrap_or_default();
    let mut params = Vec::new();
    let mut values = Vec::new();
    for m in e
        .child("parameters")
        .map(|p| p.children_named("variablemapping").collect::<Vec<_>>())
        .unwrap_or_default()
    {
        let Some(var) = m
            .text_of("variable")
            .map(str::trim)
            .filter(|v| !v.is_empty())
        else {
            continue;
        };
        match (
            m.text_of("field").map(str::trim).filter(|v| !v.is_empty()),
            m.text_of("input").map(str::trim),
        ) {
            (Some(f), _) => params.push((var.to_string(), f.to_string())),
            (None, v) => values.push((var.to_string(), v.unwrap_or("").to_string())),
        }
    }
    if e.child("parameters")
        .and_then(|p| p.text_of("inherit_all_vars"))
        .is_some_and(|t| t.trim() == "N")
    {
        note("\"inherit all variables\" is off in Hop; Hoppin still passes this pipeline's values for the names the child uses".into());
    }
    let (mut result, mut errors) = (None, None);
    // The rows the child hands back, typed as Hop lists them.
    let mut results = Vec::new();
    if text("result_rows_target_transform").is_some() {
        for f in e.children_named("result_rows_field") {
            let Some(n) = f.text_of("name").map(str::trim).filter(|n| !n.is_empty()) else {
                continue;
            };
            let ty = hop_type(f.text_of("type").unwrap_or("String"), None, None)
                .unwrap_or_else(|| "string".into());
            results.push((n.to_string(), parse_type(&ty)?));
        }
        if results.is_empty() {
            note("no result field is listed, so no result rows are sent on".into());
        }
    }
    if !results.is_empty() {
        if text("execution_result_target_transform").is_some() {
            note("the execution results are not sent on; only the child's result rows".into());
        }
    } else if text("execution_result_target_transform").is_some() {
        result = Some(
            text("execution_result_field")
                .unwrap_or("ExecutionResult")
                .to_string(),
        );
        errors = Some(
            text("execution_errors_field")
                .unwrap_or("ExecutionNrErrors")
                .to_string(),
        );
        note(format!(
            "the execution results come as columns {} and {} added to the input rows; other result fields (time, line counts, log) are not produced",
            result.as_deref().unwrap_or_default(),
            errors.as_deref().unwrap_or_default()
        ));
    }
    if results.is_empty()
        && (text("result_files_target_transform").is_some()
            || text("executors_output_transform").is_some())
    {
        note("the child's result files are not passed back; its target transforms get the input rows".into());
    }
    if (group_size.is_some() || !group.is_empty()) && results.is_empty() {
        note(
            "each group's input rows go on (with the outcome columns), not one row per run".into(),
        );
    }
    if text("run_configuration").is_some_and(|r| r != "local") {
        note("the run configuration is not carried over; the child runs locally".into());
    }
    let child = if file_column.is_some() {
        note(format!(
            "runs the files named in `{}`; import each of them too (hoppin hop import)",
            file_column.as_deref().unwrap_or_default()
        ));
        String::new()
    } else {
        let child = crate::import_wf::imported_name(file);
        let short = |f: &str| f.rsplit(['/', '\\']).next().unwrap_or(f).to_string();
        note(format!(
            "runs {}: import {} too (hoppin hop import)",
            short(&child),
            short(file)
        ));
        child
    };
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::RunEach(Box::new(hoppin_engine::run_each::RunEachOptions {
            file: child,
            file_column,
            params,
            values,
            result,
            errors,
            group,
            group_size,
            results,
            ..Default::default()
        })),
        note: None,
    }])
}

/// TLS and SASL settings of a Kafka transform stop the import.
fn kafka_security(e: &Element) -> Result<(), String> {
    for o in e
        .child("advancedConfig")
        .map(|a| a.children_named("option").collect::<Vec<_>>())
        .unwrap_or_default()
    {
        let (Some(k), Some(v)) = (o.attr("property"), o.attr("value")) else {
            continue;
        };
        if !v.trim().is_empty()
            && (k.starts_with("ssl.") || k.starts_with("sasl.") || k == "security.protocol")
        {
            return Err(format!(
                "Kafka setting `{k}` (TLS / SASL) is not supported yet; Hoppin connects in plain text"
            ));
        }
    }
    Ok(())
}

/// Kafka consumer as `kafka-input`, when its sub-pipeline only passes the
/// records on (Get records from stream, then Dummy transforms to the one
/// whose rows the consumer outputs).
fn kafka_consumer(
    s: &Step,
    db: &DbCtx,
    note: &mut dyn FnMut(String),
) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let t = |k: &str| e.text_of(k).map(str::trim).filter(|x| !x.is_empty());
    kafka_security(e)?;
    let topics: Vec<&str> = e
        .children_named("topic")
        .map(|x| x.text.trim())
        .filter(|x| !x.is_empty())
        .collect();
    let topic = match topics.as_slice() {
        [t] => t.to_string(),
        [] => return Err("no topic is set".into()),
        _ => return Err("reads several topics; one per step for now".into()),
    };
    let servers = t("directBootstrapServers").ok_or(
        "the Kafka servers come from a cluster in metadata; write them in the transform (bootstrap servers)",
    )?;
    let sub = t("subTransform").ok_or("no transform of the sub-pipeline returns the records")?;
    let path = t("pipelinePath").ok_or("no sub-pipeline is set")?;
    let file = db
        .project
        .resolve_path(path, db.folder)
        .ok_or_else(|| format!("the sub-pipeline {path} names a variable without a value"))?;
    let child = crate::model::HopFile::read(&file)
        .map_err(|e| format!("cannot read the sub-pipeline {}: {e}", file.display()))?;
    // From the transform the consumer reads, back to the injector.
    let mut cur = sub.to_string();
    loop {
        let st = child
            .step(&cur)
            .ok_or_else(|| format!("the sub-pipeline has no transform `{cur}`"))?;
        match st.type_id.as_str() {
            "Injector" | "RecordsFromStream" => break,
            "Dummy" => {}
            other => {
                return Err(format!(
                    "the sub-pipeline does more than pass the records on (`{cur}` is {other}); not supported yet"
                ));
            }
        }
        let ins: Vec<&str> = child
            .enabled_hops()
            .filter(|h| h.to == cur)
            .map(|h| h.from.as_str())
            .collect();
        let [prev] = ins.as_slice() else {
            return Err(format!(
                "the sub-pipeline does more than pass the records on (`{cur}` has {} inputs); not supported yet",
                ins.len()
            ));
        };
        cur = prev.to_string();
    }
    let mut latest = false;
    for o in e
        .child("advancedConfig")
        .map(|a| a.children_named("option").collect::<Vec<_>>())
        .unwrap_or_default()
    {
        if o.attr("property") == Some("auto.offset.reset") && o.attr("value") == Some("latest") {
            latest = true;
        }
    }
    if t("consumerGroup").is_some() {
        note("there is no consumer group: every run reads from the earliest records and commits nothing".into());
    }
    if yes(e, "stopWhenIdle") != Some(true) {
        note("Hop keeps reading until it is stopped; Hoppin stops when no record came for the idle time".into());
    }
    let idle_ms = t("maxIdleTimeMs")
        .and_then(|m| m.parse::<u64>().ok())
        .filter(|m| *m > 0)
        .unwrap_or(5_000);
    // Hop's output field names for key, message, topic, ...
    let mut rename = Vec::new();
    let mut keep = Vec::new();
    for f in e.children_named("OutputField") {
        let (Some(k), n) = (f.attr("kafkaName"), f.text.trim()) else {
            continue;
        };
        if n.is_empty() {
            continue;
        }
        if !hoppin_engine::kafka::COLUMNS.iter().any(|(c, _)| *c == k) {
            return Err(format!("Kafka field `{k}` is not supported yet"));
        }
        keep.push(k.to_string());
        if k != n {
            rename.push((k.to_string(), n.to_string()));
        }
    }
    let mut out = vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::KafkaInput(Box::new(hoppin_engine::kafka::KafkaInputOptions {
            servers: servers.to_string(),
            topic,
            latest,
            idle_ms,
            max_ms: None,
            max_rows: None,
        })),
        note: None,
    }];
    let unused: Vec<String> = hoppin_engine::kafka::COLUMNS
        .iter()
        .map(|(c, _)| c.to_string())
        .filter(|c| !keep.contains(c))
        .collect();
    if !keep.is_empty() && !unused.is_empty() {
        out.push(StepDef {
            name: named(&s.name, "fields"),
            kind: StepKind::Remove { columns: unused },
            note: None,
        });
    }
    if !rename.is_empty() {
        out.push(StepDef {
            name: named(&s.name, "field names"),
            kind: StepKind::Rename { columns: rename },
            note: None,
        });
    }
    Ok(out)
}

/// Get data from XML (one file) as `xml-input`, then a `cast` for typed
/// fields.
fn get_xml_data(s: &Step, note: &mut dyn FnMut(String)) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let yes = |k: &str| {
        e.text_of(k)
            .is_some_and(|t| t.trim().eq_ignore_ascii_case("y"))
    };
    if yes("IsInFields") || yes("readurl") {
        return Err("reads XML from a field or a URL; only files for now".into());
    }
    // One file, or a folder and a mask (read one after the other).
    let file = input_file(e)?;
    if file.contains("/**/") {
        note("recursive input is local and sorted by path; symbolic links are skipped, no matches are an error, and Hop's ordering may differ".into());
    }
    let lp = e
        .text_of("loopxpath")
        .map(str::trim)
        .ok_or("no loop XPath is set")?
        .to_string();
    let mut fields = Vec::new();
    let mut casts = Vec::new();
    for fld in e
        .child("fields")
        .map(|f| f.children_named("field").collect::<Vec<_>>())
        .unwrap_or_default()
    {
        let name = fld
            .text_of("name")
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .ok_or("a field without a name")?
            .to_string();
        let mut path = fld.text_of("xPath").unwrap_or("").trim().to_string();
        let attribute = fld
            .text_of("element_type")
            .is_some_and(|t| t.trim().to_ascii_lowercase().starts_with("attr"));
        if attribute && !path.contains('@') {
            path = match path.rsplit_once('/') {
                Some((head, last)) => format!("{head}/@{last}"),
                None => format!("@{path}"),
            };
        }
        if fld.text_of("trim_type").is_some_and(|t| t.trim() != "none") {
            note(format!(
                "field `{name}` is trimmed in Hop; add a calc step with trim() if it matters"
            ));
        }
        if fld.text_of("repeat").is_some_and(|t| t.trim() == "Y") {
            note(format!(
                "field `{name}` repeats the previous value when empty in Hop; this is not carried over"
            ));
        }
        if let Some(t) = fld
            .text_of("type")
            .map(str::trim)
            .filter(|t| !t.is_empty() && *t != "String" && *t != "None")
        {
            let ty = hop_type(t, fld.text_of("length"), fld.text_of("precision"))
                .ok_or_else(|| format!("field `{name}`: type {t} is not supported"))?;
            casts.push((name.clone(), parse_type(&ty)?));
        }
        fields.push((name, path));
    }
    hoppin_engine::xml::check(&lp, &fields)?;
    if e.text_of("limit").is_some_and(|l| l.trim() != "0") {
        note("the row limit is not carried over".into());
    }
    if yes("rownum") || yes("include") {
        note("the row number and file name fields are not carried over".into());
    }
    let mut out = vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::XmlInput {
            headers: Vec::new(),
            file,
            r#loop: lp,
            fields,
        },
        note: None,
    }];
    if !casts.is_empty() {
        out.push(StepDef {
            name: named(&s.name, "types"),
            kind: StepKind::Cast { columns: casts },
            note: None,
        });
    }
    Ok(out)
}

/// Get file names (one folder, files listed in the transform) as `file-list`.
/// A Hop file mask (a Java regular expression) as a `file-list` pattern
/// with `*` and `?` when it can be one, else as `regex`.
fn name_match(mask: &str) -> Result<(String, Option<String>), String> {
    if mask.is_empty() {
        return Ok(("*".into(), None));
    }
    if let Some(glob) = crate::import_wf::regex_to_glob(mask) {
        return Ok((glob, None));
    }
    regex::Regex::new(mask).map_err(|e| {
        format!("the file mask `{mask}` is not a regular expression Hoppin reads: {e}")
    })?;
    Ok(("*".into(), Some(mask.to_string())))
}

/// Properties input (`.properties` files): `properties-input`, then the
/// key and value columns kept and renamed as Hop's fields say.
fn property_input(s: &Step) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let t = |k: &str| e.text_of(k).map(str::trim).filter(|v| !v.is_empty());
    let yes = |k: &str| t(k).is_some_and(|v| v.eq_ignore_ascii_case("y"));
    if t("file_type").is_some_and(|f| !f.eq_ignore_ascii_case("property")) {
        return Err("reads .ini files; only .properties files for now".into());
    }
    if yes("filefield") {
        return Err("reads the files named in an incoming field; not supported yet".into());
    }
    for (k, what) in [
        ("include", "adds the file name"),
        ("rownum", "adds a row number"),
        ("resolvevaluevariable", "resolves variables in the values"),
    ] {
        if yes(k) {
            return Err(format!("{what}; not supported yet"));
        }
    }
    let entries: Vec<&Element> = match e.child("files") {
        Some(fs) => fs.children_named("file").collect(),
        None => e.child("file").into_iter().collect(),
    };
    let [file] = entries[..] else {
        return Err(format!("{} file entries; one file for now", entries.len()));
    };
    if file
        .text_of("filemask")
        .is_some_and(|m| !m.trim().is_empty())
    {
        return Err("reads files by a mask; one file for now".into());
    }
    let name = file
        .text_of("name")
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .ok_or("no file")?;
    let mut cols = Vec::new();
    let mut renames = Vec::new();
    for f in e
        .child("fields")
        .map(|f| f.children_named("field").collect::<Vec<_>>())
        .unwrap_or_default()
    {
        let fname = f
            .text_of("name")
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .ok_or("a field without a name")?;
        let col = match f.text_of("column").map(str::trim).unwrap_or("key") {
            "value" => "value",
            "key" => "key",
            other => return Err(format!("field {fname} reads {other}; only key and value")),
        };
        if cols.contains(&col.to_string()) {
            return Err(format!("two fields read the {col}; not supported yet"));
        }
        if f.text_of("type").is_some_and(|ty| ty.trim() != "String") {
            return Err(format!(
                "field {fname} is not a String; add a cast after it"
            ));
        }
        cols.push(col.to_string());
        if col != fname {
            renames.push((col.to_string(), fname.to_string()));
        }
    }
    if cols.is_empty() {
        return Err("no fields are read".into());
    }
    let mut out = vec![StepDef {
        name: named(&s.name, "file"),
        kind: StepKind::PropertiesInput {
            file: name.to_string(),
            required: file
                .text_of("file_required")
                .is_none_or(|v| v.trim() == "Y"),
        },
        note: None,
    }];
    out.push(StepDef {
        name: if renames.is_empty() {
            s.name.clone()
        } else {
            named(&s.name, "columns")
        },
        kind: StepKind::Select {
            columns: cols,
            keep_unspecified: false,
        },
        note: None,
    });
    if !renames.is_empty() {
        out.push(StepDef {
            name: s.name.clone(),
            kind: StepKind::Rename { columns: renames },
            note: None,
        });
    }
    Ok(out)
}

/// Load file content in memory: a `file-list` with `content`, keeping and
/// renaming the columns Hop's fields ask for.
fn load_file_input(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let t = |k: &str| e.text_of(k).map(str::trim).filter(|v| !v.is_empty());
    let yes = |k: &str| t(k).is_some_and(|v| v.eq_ignore_ascii_case("y"));
    if yes("IsInFields") {
        return Err("reads the files named in an incoming field; not supported yet".into());
    }
    if yes("rownum") {
        return Err("adds a row number; not supported yet".into());
    }
    if let Some(enc) = t("encoding")
        && !enc.eq_ignore_ascii_case("UTF-8")
    {
        return Err(format!(
            "encoding {enc}: Hoppin reads file content as UTF-8 only"
        ));
    }
    let entries: Vec<&Element> = match e.child("files") {
        Some(fs) => fs.children_named("file").collect(),
        None => e.child("file").into_iter().collect(),
    };
    let [file] = entries[..] else {
        return Err(format!(
            "{} file entries; one file or one folder with a mask for now",
            entries.len()
        ));
    };
    let name = file
        .text_of("name")
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .ok_or("no file")?;
    if name.contains("://") || name.contains(":${") || name.starts_with("zip:") {
        return Err(format!(
            "{name}: files inside archives or at URLs are not supported yet"
        ));
    }
    let mask = file
        .text_of("filemask")
        .map(str::trim)
        .filter(|m| !m.is_empty());
    let (folder, pattern, regex) = match mask {
        Some(mask) => {
            let (pattern, regex) = name_match(mask)?;
            (
                name.trim_end_matches(['/', '\\']).to_string(),
                pattern,
                regex,
            )
        }
        None => match name.rsplit_once(['/', '\\']) {
            Some((dir, f)) => (dir.to_string(), f.to_string(), None),
            None => (".".to_string(), name.to_string(), None),
        },
    };
    if file
        .text_of("exclude_filemask")
        .is_some_and(|m| !m.trim().is_empty())
    {
        return Err("an exclude mask is set; not supported yet".into());
    }
    // (Hoppin column, Hop field name), in Hop's order.
    let mut keep: Vec<(&str, String)> = Vec::new();
    for f in e
        .child("fields")
        .map(|f| f.children_named("field").collect::<Vec<_>>())
        .unwrap_or_default()
    {
        let fname = f
            .text_of("name")
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .ok_or("a field without a name")?;
        if f.text_of("type").is_some_and(|ty| ty.trim() == "Binary") {
            return Err(format!(
                "field {fname} reads the file as binary; Hoppin reads file content as text only"
            ));
        }
        let col = match f
            .text_of("element_type")
            .map(str::trim)
            .unwrap_or("content")
        {
            "size" => "size",
            _ => "content",
        };
        keep.push((col, fname.to_string()));
    }
    if yes("include")
        && let Some(f) = t("include_field")
    {
        keep.push(("filename", f.to_string()));
    }
    for (k, col) in [
        ("shortFileFieldName", "short_filename"),
        ("extensionFieldName", "extension"),
        ("pathFieldName", "path"),
        ("lastModificationTimeFieldName", "lastmodifiedtime"),
    ] {
        if let Some(f) = t(k) {
            keep.push((col, f.to_string()));
        }
    }
    for k in [
        "hiddenFieldName",
        "uriNameFieldName",
        "rootUriNameFieldName",
    ] {
        if let Some(f) = t(k) {
            notes.push(format!("{}: field {f} ({k}) is not added", s.name));
        }
    }
    let mut out = vec![StepDef {
        name: named(&s.name, "files"),
        kind: StepKind::FileList {
            folder,
            pattern,
            regex,
            exclude_regex: None,
            subfolders: file
                .text_of("include_subfolders")
                .is_some_and(|v| v.trim() == "Y"),
            types: hoppin_engine::flow::ListTypes::Files,
            fail_if_none: file
                .text_of("file_required")
                .is_some_and(|v| v.trim() == "Y"),
            content: true,
        },
        note: None,
    }];
    if keep.is_empty() {
        return Err("no fields are read (add a content field)".into());
    }
    let mut cols: Vec<String> = Vec::new();
    let mut renames = Vec::new();
    for (col, hop) in &keep {
        if cols.iter().any(|c| c == col) {
            return Err(format!("two fields read the same {col}; not supported yet"));
        }
        cols.push(col.to_string());
        if col != hop {
            renames.push((col.to_string(), hop.clone()));
        }
    }
    out.push(StepDef {
        name: if renames.is_empty() {
            s.name.clone()
        } else {
            named(&s.name, "columns")
        },
        kind: StepKind::Select {
            columns: cols,
            keep_unspecified: false,
        },
        note: None,
    });
    if !renames.is_empty() {
        out.push(StepDef {
            name: s.name.clone(),
            kind: StepKind::Rename { columns: renames },
            note: None,
        });
    }
    Ok(out)
}

fn get_file_names(s: &Step, note: &mut dyn FnMut(String)) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let yes = |e: &crate::xml::Element, k: &str| {
        matches!(
            e.text_of(k)
                .map(|t| t.trim().to_ascii_uppercase())
                .as_deref(),
            Some("Y" | "YES" | "TRUE")
        )
    };
    if yes(e, "filefield") {
        return Err(
            "the folder names come from an incoming field; Hoppin lists folders written in the definition only"
                .into(),
        );
    }
    let files: Vec<_> = e.children_named("file").collect();
    let file = match files.as_slice() {
        [f] => *f,
        [] => return Err("no folder is set".into()),
        _ => {
            return Err(format!(
                "{} folders are listed; Hoppin lists one folder per step (use one file-list step per folder and an append step)",
                files.len()
            ));
        }
    };
    let folder = file
        .text_of("name")
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .ok_or("no folder is set")?
        .to_string();
    let mask = file.text_of("filemask").map(str::trim).unwrap_or("");
    let (pattern, regex) = name_match(mask)?;
    let exclude_regex = file
        .text_of("exclude_filemask")
        .filter(|m| !m.is_empty())
        .map(|m| {
            if !m.contains("${") {
                regex::Regex::new(&format!(r"\A(?:{m})\z")).map_err(|e| {
                    format!("the exclude mask `{m}` is not a regular expression Hoppin reads: {e}")
                })?;
            }
            Ok::<String, String>(m.to_string())
        })
        .transpose()?;
    let types = match e
        .child("filter")
        .and_then(|f| f.text_of("filterfiletype"))
        .map(str::trim)
    {
        Some("only_folders") => hoppin_engine::flow::ListTypes::Folders,
        Some("all_files") => hoppin_engine::flow::ListTypes::All,
        _ => hoppin_engine::flow::ListTypes::Files,
    };
    if yes(e, "rownum") {
        note("the row number field is not added; add a `sequence` step after it".into());
    }
    if e.text_of("limit")
        .map(str::trim)
        .is_some_and(|l| !l.is_empty() && l != "0")
    {
        note("the row limit is not applied; all matching files are listed".into());
    }
    note(
        "columns are filename, short_filename, path, type, size, lastmodifiedtime and extension (Hop's exists/ishidden/isreadable/iswriteable/uri/rooturi are not added)"
            .into(),
    );
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::FileList {
            folder,
            pattern,
            regex,
            exclude_regex,
            subfolders: yes(file, "include_subfolders"),
            types,
            fail_if_none: yes(e, "raiseAnExceptionIfNoFile") || yes(file, "file_required"),
            content: false,
        },
        note: None,
    }])
}

/// REST client as an `http` step.
fn rest(s: &Step, note: &mut dyn FnMut(String)) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let t = |e: &crate::xml::Element, k: &str| {
        e.text_of(k)
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };
    let yes = |e: &crate::xml::Element, k: &str| {
        matches!(
            e.text_of(k)
                .map(|v| v.trim().to_ascii_uppercase())
                .as_deref(),
            Some("Y" | "YES" | "TRUE")
        )
    };
    let pairs = |list: &str, item: &str| -> Vec<(String, String)> {
        e.child(list)
            .map(|l| {
                l.children_named(item)
                    .filter_map(|p| Some((t(p, "name")?, t(p, "field")?)))
                    .collect()
            })
            .unwrap_or_default()
    };
    if !pairs("matrixParameters", "matrixParameter").is_empty() {
        return Err("matrix parameters are set; put them in the URL column instead".into());
    }
    let (url, url_column) = if yes(e, "urlInField") {
        (
            None,
            Some(t(e, "urlField").ok_or("the URL comes from a field, but no field is set")?),
        )
    } else {
        (Some(t(e, "url").ok_or("no URL is set")?), None)
    };
    let (method, method_column) = if yes(e, "dynamicMethod") {
        (
            None,
            Some(
                t(e, "methodFieldName")
                    .ok_or("the method comes from a field, but no field is set")?,
            ),
        )
    } else {
        (t(e, "method").filter(|m| m != "GET"), None)
    };
    if let Some(m) = &method
        && !hoppin_engine::http::is_method(m)
    {
        return Err(format!("the method {m} is not a valid HTTP method"));
    }
    let content_type = match t(e, "applicationType").as_deref() {
        None | Some("JSON") => None,
        Some("TEXT PLAIN") => Some("text/plain; charset=utf-8".to_string()),
        Some("XML") => Some("application/xml".to_string()),
        Some("TEXT XML") => Some("text/xml".to_string()),
        Some("XHTML") => Some("application/xhtml+xml".to_string()),
        Some("FORM URLENCODED") => Some("application/x-www-form-urlencoded".to_string()),
        Some("OCTET STREAM") => Some("application/octet-stream".to_string()),
        Some("ATOM XML") => Some("application/atom+xml".to_string()),
        Some("SVG XML") => Some("application/svg+xml".to_string()),
        Some("TEXT HTML") => Some("text/html".to_string()),
        Some(other) => {
            note(format!(
                "application type {other} is sent as application/json"
            ));
            None
        }
    };
    if t(e, "httpLogin").is_some() {
        note("the HTTP login and password are not carried over; send them in `headers`, for example headers = { Authorization = \"Basic ${API_BASIC}\" }".into());
    }
    if t(e, "proxyHost").is_some() {
        note("the proxy is not carried over; set HTTPS_PROXY in the environment".into());
    }
    if t(e, "trustStoreFile").is_some() || yes(e, "ignoreSsl") {
        note("trust store and ignore-SSL settings are not carried over; Hoppin checks certificates against the system's".into());
    }
    let r = e.child("result");
    let rt = |k: &str| r.and_then(|r| t(r, k));
    if r.is_some_and(|r| yes(r, "binary")) {
        note("the response is read as text, not binary".into());
    }
    let timeout = |key: &str| -> Result<Option<u64>, String> {
        Ok(Some(match t(e, key) {
            Some(value) => value
                .parse::<u64>()
                .ok()
                .filter(|ms| *ms <= i64::MAX as u64)
                .ok_or_else(|| format!("{key} must be a literal non-negative millisecond value"))?,
            None => 10_000,
        }))
    };
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::Http(Box::new(hoppin_engine::http::HttpOptions {
            url,
            url_column,
            method,
            method_column,
            headers: Vec::new(),
            header_columns: pairs("headers", "header"),
            params: pairs("parameters", "parameter"),
            body_column: t(e, "bodyField"),
            content_type,
            result: rt("fieldname")
                .or_else(|| rt("name"))
                .filter(|n| n != "result"),
            status: rt("code"),
            time: rt("response_time"),
            response_headers: rt("response_header"),
            connect_timeout_ms: timeout("connectionTimeout")?,
            read_timeout_ms: timeout("readTimeout")?,
            no_retry: true,
            hide_endpoint: true,
            fail_on_error: false,
            require_body: false,
        })),
        note: None,
    }])
}

/// Set variables as `set-variables`: the values reach the actions after
/// the pipeline in its workflow.
fn set_variable(s: &Step, note: &mut dyn FnMut(String)) -> Result<Vec<StepDef>, String> {
    let mut columns = Vec::new();
    let mut defaults = Vec::new();
    let mut scopes = Vec::new();
    for f in s
        .element
        .child("fields")
        .map(|f| f.children_named("field").collect::<Vec<_>>())
        .unwrap_or_default()
    {
        let t = |k: &str| {
            f.text_of(k)
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_string)
        };
        let field = t("field_name").ok_or("a variable without a field")?;
        let var =
            t("variable_name").ok_or_else(|| format!("field `{field}` has no variable name"))?;
        if let Some(d) = t("default_value") {
            defaults.push((var.clone(), d));
        }
        if let Some(scope) = t("variable_type")
            && !matches!(scope.as_str(), "PARENT_WORKFLOW" | "CURRENT_WORKFLOW")
            && !scopes.contains(&scope)
        {
            scopes.push(scope);
        }
        columns.push((field, var));
    }
    if columns.is_empty() {
        return Err("no variables are set".into());
    }
    if !scopes.is_empty() {
        note(format!(
            "variable scope {} becomes the workflow that runs the pipeline",
            scopes.join(", ")
        ));
    }
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::SetVariables { columns, defaults },
        note: None,
    }])
}

/// Hop's older HTTP client (GET) and HTTP post transforms as `http`.
fn http_client(s: &Step, post: bool, note: &mut dyn FnMut(String)) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let t = |e: &crate::xml::Element, k: &str| {
        e.text_of(k)
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };
    let (url, url_column) = if yes(e, "urlInField") == Some(true) {
        (
            None,
            Some(t(e, "urlField").ok_or("the URL comes from a field, but no field is set")?),
        )
    } else {
        (Some(t(e, "url").ok_or("no URL is set")?), None)
    };
    let mut params = Vec::new();
    let mut header_columns = Vec::new();
    if let Some(l) = e.child("lookup") {
        for a in l.children_named("arg") {
            let (Some(field), Some(name)) = (t(a, "name"), t(a, "parameter")) else {
                continue;
            };
            if yes(a, "header") == Some(true) {
                header_columns.push((name, field));
            } else if post {
                return Err(format!(
                    "body parameter {name} (from field {field}) is not supported yet; build the body in a calc column and send it as the request body"
                ));
            } else {
                params.push((name, field));
            }
        }
        for q in l.children_named("query") {
            if let (Some(field), Some(name)) = (t(q, "name"), t(q, "parameter")) {
                params.push((name, field));
            }
        }
    }
    if post && yes(e, "postafile") == Some(true) {
        return Err("posts a file named in a field; not supported yet".into());
    }
    if t(e, "httpLogin").is_some() {
        note("the HTTP login and password are not carried over; send them in `headers`, for example headers = { Authorization = \"Basic ${API_BASIC}\" }".into());
    }
    if t(e, "proxyHost").is_some() {
        note("the proxy is not carried over; set HTTPS_PROXY in the environment".into());
    }
    if yes(e, "ignoreSsl") == Some(true) {
        note(
            "ignore-SSL is not carried over; Hoppin checks certificates against the system's"
                .into(),
        );
    }
    let r = e.child("result");
    let rt = |k: &str| r.and_then(|r| t(r, k));
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::Http(Box::new(hoppin_engine::http::HttpOptions {
            url,
            url_column,
            method: post.then(|| "POST".to_string()),
            method_column: None,
            headers: Vec::new(),
            header_columns,
            params,
            body_column: if post { t(e, "requestEntity") } else { None },
            content_type: None,
            result: rt("name").filter(|n| n != "result"),
            status: rt("code"),
            time: rt("response_time"),
            response_headers: rt("response_header"),
            ..Default::default()
        })),
        note: None,
    }])
}

/// Modified JavaScript value with plain assignments as `calc` (+ `cast`).
fn script_values(s: &Step, note: &mut dyn FnMut(String)) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let mut script = None;
    for js in e
        .child("jsScripts")
        .map(|j| j.children_named("jsScript").collect::<Vec<_>>())
        .unwrap_or_default()
    {
        let text = js.text_of("jsScript_script").unwrap_or("");
        match js.text_of("jsScript_type").map(str::trim) {
            Some("0") => script = Some(text.to_string()),
            Some("1" | "2") if !text.trim().is_empty() => {
                return Err(
                    "has a start or end script; rewrite it (Hoppin translates only the row script)"
                        .into(),
                );
            }
            _ => {}
        }
    }
    let script = script.ok_or("no script is set")?;
    if let Some(control) = crate::js::row_status(&script)? {
        if !e.child("fields").is_none_or(|fields| {
            fields.children_named("field").all(|field| {
                let name = field.text_of("name");
                yes(field, "replace") == Some(true)
                    && field
                        .text_of("rename")
                        .is_none_or(|rename| Some(rename) == name)
                    && matches!(field.text_of("type"), None | Some("String") | Some("None"))
            })
        }) {
            return Err(
                "row status script with field additions, renames or casts is not translated".into(),
            );
        }
        return Ok(vec![StepDef {
            name: s.name.clone(),
            kind: StepKind::HopRowStatus {
                cases: control.cases,
                otherwise: control.otherwise,
                string_fields: control.string_fields,
            },
            note: None,
        }]);
    }
    let (assignments, notes) = crate::js::translate(&script)?;
    for n in notes {
        note(n);
    }
    let mut columns = Vec::new();
    let mut casts = Vec::new();
    for f in e
        .child("fields")
        .map(|f| f.children_named("field").collect::<Vec<_>>())
        .unwrap_or_default()
    {
        let var = f.text_of("name").map(str::trim).unwrap_or("");
        if var.is_empty() {
            continue;
        }
        let out = f
            .text_of("rename")
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .unwrap_or(var)
            .to_string();
        let replace = f.text_of("replace").map(str::trim) == Some("Y");
        let expr = match assignments.iter().find(|a| a.name == var) {
            Some(a) => Some(a.expr.clone()),
            // Not assigned and replacing a field: Hop leaves the field as
            // it is.
            None if replace => None,
            // Not assigned: the input field, under its new name.
            None if out != var => Some(format!("`{var}`")),
            None => None,
        };
        if let Some(t) = f
            .text_of("type")
            .map(str::trim)
            .filter(|t| !t.is_empty() && *t != "String" && *t != "None")
        {
            let ty = hop_type(t, f.text_of("length"), f.text_of("precision"))
                .ok_or_else(|| format!("field `{out}`: type {t} is not supported"))?;
            casts.push((out.clone(), parse_type(&ty)?));
            // Hop rounds a number it turns into an Integer.
            if t == "Integer" {
                let v = expr.clone().unwrap_or_else(|| column(&out));
                columns.push((out, format!("round(to_number({v}), 0)")));
                continue;
            }
        }
        if let Some(expr) = expr {
            columns.push((out, expr));
        }
    }
    note("the JavaScript was translated into calc expressions; compare the results with `hoppin hop compare`".into());
    let mut v = vec![StepDef {
        name: s.name.clone(),
        kind: if columns.is_empty() {
            StepKind::Pass
        } else {
            StepKind::Calc { columns }
        },
        note: None,
    }];
    if !casts.is_empty() {
        v.push(StepDef {
            name: named(&s.name, "types"),
            kind: StepKind::Cast { columns: casts },
            note: None,
        });
    }
    Ok(v)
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
        assert!(imported.notes.iter().any(|n| n.contains("canvas note")));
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
        assert!(toml.contains(r#"condition = "x > lo""#), "{toml}");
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
        assert!(toml.contains(r#"h = "sha256(id, doc)""#), "{toml}");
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
        let formatted = import(&path, &[]).unwrap();
        assert!(
            formatted
                .notes
                .iter()
                .any(|note| note.contains("code") && note.contains("not applied"))
        );
        assert!(!formatted.definition.steps.iter().any(|step| matches!(&step.kind, StepKind::Cast { columns } if columns.iter().any(|(name, _)| name == "code"))));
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
        assert!(csv.contains("東京,false"), "{csv}");
        assert!(csv.contains("大阪,true"), "{csv}");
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
        assert!(csv.contains("false,123,12.34,246"), "{csv}");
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
        assert!(csv.contains("東京,false,0"), "{csv}");
        assert!(csv.contains("東京,true,1"), "{csv}");
        assert!(csv.contains("東京,true,2"), "{csv}");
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
        assert!(csv.contains("日本語.txt,true,file"), "{csv}");
        assert!(csv.contains("folder,true,folder"), "{csv}");
        assert!(csv.contains("missing,false,"), "{csv}");
        assert!(csv.contains(",false,"), "{csv}");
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
            r#"(((count <> 1) or (not (`status code` in ("200", "201")))) and (備考 is not null))"#
        );
        hoppin_engine::expr::parse(&text).unwrap();
        let bad = xml::parse(
            b"<condition><leftvalue>a</leftvalue><function>REGEXP</function></condition>",
        )
        .unwrap();
        assert!(condition(&bad).unwrap_err().contains("REGEXP"));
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
