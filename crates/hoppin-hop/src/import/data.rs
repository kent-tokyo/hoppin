//! JSON output, masking and data set steps.

use super::*;

/// Database connections met while converting, as `${NAME_URL}` parameters.
/// Hop's Data set input: the data set's CSV file (read by position, as
/// Hop does) with the data set's field names and types.
/// A Hop data set's CSV file and its fields (name, Hop type, format).
pub(super) type DataSetFile = (std::path::PathBuf, Vec<(String, i64, String)>);

/// Hop's Mask fields: each field names a masking pattern in the project
/// metadata (`metadata/masking-pattern/<name>.json`).
pub(super) fn enhanced_json(
    s: &Step,
) -> Result<hoppin_engine::json_group::JsonGroupConfig, String> {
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

pub(super) fn mask_fields(
    s: &Step,
    db: &DbCtx,
) -> Result<Vec<hoppin_engine::mask::MaskColumn>, String> {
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

pub(super) fn data_set_file(s: &Step, db: &DbCtx) -> Result<DataSetFile, String> {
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
pub(super) fn data_set_output(s: &Step, db: &DbCtx) -> Result<Vec<StepDef>, String> {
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
                header_when_empty: false,
                file_column: None,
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

pub(super) fn data_set_input(s: &Step, db: &DbCtx) -> Result<Vec<StepDef>, String> {
    let (path, fields) = data_set_file(s, db)?;
    let rel = crate::import_test::relative(db.folder, &path);
    let mut out = vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::CsvInput {
            report: None,
            blank_row_columns: None,
            file_row_number: None,
            file_name_column: None,
            refuse_text: None,
            ignore_extra_fields: false,
            exclude_files: None,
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
