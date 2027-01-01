//! Reading file inputs and outputs.

use super::*;

pub(super) fn step(f: &Fields) -> Result<StepKind, String> {
    let get = |k: &str| f.get(k);
    let opt = |k: &str| f.opt(k);
    let file = || f.file();
    let file_headers = || f.file_headers();
    let what = &f.what;
    Ok(match f.ty.as_str() {
        "csv-input" => csv_input_step(f)?,
        "excel-input" => excel_input_step(f)?,
        "csv-output" => csv_output_step(f)?,
        "excel-output" => StepKind::ExcelOutput { file: file()? },
        "json-input" => json_input_step(f)?,
        "json-output" => json_output_step(f)?,
        "json-group-output" => json_group_output_step(f)?,
        "json-block-output" => json_block_output_step(f)?,
        "xml-output" => xml_output_step(f)?,
        "xml-input" => xml_input_step(f)?,
        "parquet-input" => StepKind::ParquetInput {
            file: file()?,
            columns: match get("columns") {
                None => Vec::new(),
                Some(v) => list(v, "columns").map_err(|e| format!("{what}: {e}"))?,
            },
            headers: file_headers()?,
            range: match get("range") {
                None => None,
                Some(v) => Some(
                    v.clone()
                        .try_into()
                        .map_err(|e| format!("{what}: `range`: {e}"))?,
                ),
            },
        },
        "parquet-output" => {
            let compression = opt("compression")?;
            crate::parquet::ParquetCompression::parse(compression.as_deref())
                .map_err(|e| format!("{what}: {e}"))?;
            let file = file()?;
            let rows_per_file = match get("rows-per-file") {
                None => None,
                Some(v) => Some(
                    v.as_integer()
                        .and_then(|n| u64::try_from(n).ok())
                        .filter(|n| *n > 0)
                        .ok_or_else(|| {
                            format!("{what}: `rows-per-file` must be a whole number above 0")
                        })?,
                ),
            };
            if rows_per_file.is_some() && !file.contains("{split}") {
                return Err(format!(
                    "{what}: `rows-per-file` needs `{{split}}` in `file` for the file number"
                ));
            }
            StepKind::ParquetOutput {
                file,
                compression,
                rows_per_file,
            }
        }
        "data-grid" => data_grid_step(f)?,
        "properties-input" => StepKind::PropertiesInput {
            file: file()?,
            required: match get("required") {
                None => true,
                Some(Value::Boolean(b)) => *b,
                Some(_) => return Err(format!("{what}: `required` must be true or false")),
            },
        },
        "file-list" => file_list_step(f)?,
        other => unreachable!("`{other}` is read elsewhere"),
    })
}

fn csv_input_step(f: &Fields) -> Result<StepKind, String> {
    let get = |k: &str| f.get(k);
    let opt = |k: &str| f.opt(k);
    let file = || f.file();
    let file_headers = || f.file_headers();
    let what = &f.what;
    let enclosure = opt("enclosure")?;
    if !enclosure.as_deref().is_some_and(|s| s.contains("${")) {
        csv_enclosure(enclosure.as_deref()).map_err(|e| format!("{what}: {e}"))?;
    }
    let skip_records = |key: &str| -> Result<usize, String> {
        match get(key) {
            None => Ok(0),
            Some(Value::Integer(n)) => usize::try_from(*n)
                .map_err(|_| format!("{what}: `{key}` must be a nonnegative integer")),
            Some(_) => Err(format!("{what}: `{key}` must be a nonnegative integer")),
        }
    };
    let missing_columns = get("missing-columns")
        .map(|v| list(v, "missing-columns"))
        .transpose()?;
    if let Some(columns) = &missing_columns {
        let unique: std::collections::BTreeSet<_> = columns.iter().collect();
        if columns.is_empty()
            || columns.iter().any(String::is_empty)
            || unique.len() != columns.len()
        {
            return Err(format!(
                "{what}: `missing-columns` must contain distinct nonempty names"
            ));
        }
    }
    let report = match opt("structure")? {
        None => {
            if get("header-join").is_some() || get("skip-total-rows").is_some() {
                return Err(format!(
                    "{what}: `header-join` and `skip-total-rows` need `structure`"
                ));
            }
            None
        }
        Some(structure) => {
            let skip_total_rows = match get("skip-total-rows") {
                None => false,
                Some(Value::Boolean(b)) => *b,
                Some(_) => return Err(format!("{what}: `skip-total-rows` must be true or false")),
            };
            if let Some(key) = [
                "missing-columns",
                "blank-row-columns",
                "quoted-empty",
                "expected-sha256",
                "expected-bytes",
                "ignore-extra-fields",
                "header",
                "skip-leading",
                "skip-trailing",
            ]
            .into_iter()
            .find(|key| get(key).is_some())
            {
                return Err(format!("{what}: `{key}` cannot be used with `structure`"));
            }
            Some(Box::new(ReportLayout {
                structure,
                header_join: opt("header-join")?,
                skip_total_rows,
            }))
        }
    };
    Ok(StepKind::CsvInput {
        report,
        window: RecordWindow {
            skip_leading: skip_records("skip-leading")?,
            skip_trailing: skip_records("skip-trailing")?,
        },
        file: file()?,
        encoding: opt("encoding")?,
        delimiter: opt("delimiter")?,
        enclosure,
        null_values: get("null-values")
            .map(|v| list(v, "null-values"))
            .transpose()?,
        missing_columns,
        blank_row_columns: match get("blank-row-columns") {
            None => None,
            Some(Value::Integer(n)) if *n > 0 => Some(*n as u64),
            _ => {
                return Err(format!(
                    "{what}: `blank-row-columns` must be a positive integer"
                ));
            }
        },
        file_row_number: opt("file-row-number")?,
        file_name_column: opt("file-name-column")?,
        refuse_text: opt("refuse-text")?,
        exclude_files: opt("exclude-files")?,
        ignore_extra_fields: match get("ignore-extra-fields") {
            None => false,
            Some(Value::Boolean(b)) => *b,
            Some(_) => {
                return Err(format!(
                    "{what}: `ignore-extra-fields` must be true or false"
                ));
            }
        },
        quoted_empty: opt("quoted-empty")?,
        min_modified_unix: opt("min-modified-unix")?,
        expected_sha256: get("expected-sha256")
            .map(|v| {
                let table = v.as_table().ok_or("`expected-sha256` must be a table")?;
                table
                    .iter()
                    .map(|(name, value)| {
                        validate_expected_file_name(name)?;
                        let digest = value
                            .as_str()
                            .ok_or("expected-sha256 values must be strings")?;
                        if !digest.contains("${") {
                            parse_sha256(digest)?;
                        }
                        Ok((name.clone(), digest.to_string()))
                    })
                    .collect::<Result<Vec<_>, String>>()
            })
            .transpose()?,
        expected_bytes: get("expected-bytes")
            .map(|v| {
                let table = v.as_table().ok_or("`expected-bytes` must be a table")?;
                table
                    .iter()
                    .map(|(name, value)| {
                        validate_expected_file_name(name)?;
                        let n = value
                            .as_integer()
                            .filter(|n| *n >= 0)
                            .ok_or("expected-bytes values must be nonnegative integers")?;
                        Ok((name.clone(), n as u64))
                    })
                    .collect::<Result<Vec<_>, String>>()
            })
            .transpose()?,
        expected_files: get("expected-files")
            .map(|v| {
                let table = v.as_table().ok_or(
                    "`expected-files` must be a table of file names and positive row counts",
                )?;
                if table.is_empty() {
                    return Err("`expected-files` must not be empty".to_string());
                }
                table
                    .iter()
                    .map(|(name, value)| {
                        validate_expected_file_name(name)?;
                        match value.as_integer() {
                            Some(n) if n > 0 => Ok((name.clone(), n as u64)),
                            _ => Err(format!(
                                "`expected-files` count for {name:?} must be a positive integer"
                            )),
                        }
                    })
                    .collect::<Result<Vec<_>, String>>()
            })
            .transpose()?,
        min_file_rows: match get("min-file-rows") {
            None => 0,
            Some(Value::Integer(n)) if *n >= 0 => *n as u64,
            _ => {
                return Err(format!(
                    "{what}: `min-file-rows` must be a nonnegative integer"
                ));
            }
        },
        header: match get("header") {
            None => None,
            Some(Value::Boolean(b)) => Some(*b),
            Some(_) => return Err(format!("{what}: `header` must be true or false")),
        },
        headers: file_headers()?,
    })
}

fn excel_input_step(f: &Fields) -> Result<StepKind, String> {
    let get = |k: &str| f.get(k);
    let opt = |k: &str| f.opt(k);
    let file = || f.file();
    let file_headers = || f.file_headers();
    let what = &f.what;
    Ok(StepKind::ExcelInput {
        file: file()?,
        xlsx_calamine: match opt("xlsx-reader")?.as_deref() {
            None | Some("auto") => false,
            Some("calamine") => true,
            Some(_) => return Err(format!("{what}: xlsx-reader must be auto or calamine")),
        },
        sheet: opt("sheet")?,
        header_row: match get("header-row") {
            None => None,
            Some(Value::Integer(i)) if *i >= 0 => Some(*i as u32),
            Some(_) => {
                return Err(format!(
                    "{what}: `header-row` must be a row number (0: no header)"
                ));
            }
        },
        range: opt("range")?,
        headers: file_headers()?,
        columns: match get("columns") {
            None => Vec::new(),
            Some(v) => super::list(v, &format!("{what}: `columns`"))?,
        },
        text_columns: match get("text-columns") {
            None => Vec::new(),
            Some(v) => super::list(v, &format!("{what}: `text-columns`"))?,
        },
    })
}

fn csv_output_step(f: &Fields) -> Result<StepKind, String> {
    let get = |k: &str| f.get(k);
    let opt = |k: &str| f.opt(k);
    let file = || f.file();
    let what = &f.what;
    let file_column = opt("file-column")?;
    if file_column.is_some() {
        if !file()?.contains("{value}") || file()?.contains("://") {
            return Err(format!(
                "{what}: with `file-column`, `file` must be a local name with `{{value}}` where the column's value goes"
            ));
        }
        if matches!(get("footer"), Some(Value::Boolean(true))) {
            return Err(format!(
                "{what}: `footer` cannot be used with `file-column`"
            ));
        }
    }
    Ok(StepKind::CsvOutput {
        file: file()?,
        header: match get("header") {
            None => true,
            Some(Value::Boolean(b)) => *b,
            Some(_) => return Err(format!("{what}: `header` must be true or false")),
        },
        footer: match get("footer") {
            None => false,
            Some(Value::Boolean(b)) => *b,
            Some(_) => return Err(format!("{what}: `footer` must be true or false")),
        },
        line_ending: opt("line-ending")?
            .map(|v| {
                if matches!(v.as_str(), "lf" | "crlf" | "cr" | "none" | "native") {
                    Ok(v)
                } else {
                    Err(format!(
                        "{what}: `line-ending` must be lf, crlf, cr, none or native"
                    ))
                }
            })
            .transpose()?,
        ending_line: opt("ending-line")?,
        enclosure: {
            let value = opt("enclosure")?;
            if !value.as_deref().is_some_and(|s| s.contains("${")) {
                let quote = csv_enclosure(value.as_deref()).map_err(|e| format!("{what}: {e}"))?;
                if quote == b'\r' || quote == b'\n' {
                    return Err(format!("{what}: enclosure cannot be a newline"));
                }
            }
            value
        },
        trim_columns: match get("trim-columns") {
            None => Vec::new(),
            Some(value) => {
                let entries = pairs(value, "trim-columns").map_err(|e| format!("{what}: {e}"))?;
                if entries.iter().any(|(column, mode)| {
                    column.is_empty() || !matches!(mode.as_str(), "left" | "right" | "both")
                }) {
                    return Err(format!(
                        "{what}: trim-columns needs named columns with left, right or both"
                    ));
                }
                entries
            }
        },
        null_tokens: match get("null-tokens") {
            None => Vec::new(),
            Some(value) => {
                if get("null-token").is_some() {
                    return Err(format!("{what}: use null-token or null-tokens, not both"));
                }
                let entries = pairs(value, "null-tokens").map_err(|e| format!("{what}: {e}"))?;
                if entries
                    .iter()
                    .any(|(column, token)| column.is_empty() || token.is_empty())
                {
                    return Err(format!(
                        "{what}: null-tokens needs named columns and nonempty tokens"
                    ));
                }
                entries
            }
        },
        hop_compat: match get("hop-compat") {
            None => false,
            Some(Value::Boolean(b)) => *b,
            Some(_) => return Err(format!("{what}: `hop-compat` must be true or false")),
        },
        hop_enclosure_fix_disabled: match get("hop-enclosure-fix-disabled") {
            None => false,
            Some(Value::Boolean(b)) => *b,
            Some(_) => {
                return Err(format!(
                    "{what}: `hop-enclosure-fix-disabled` must be true or false"
                ));
            }
        },
        header_when_empty: match get("header-when-empty") {
            None => false,
            Some(Value::Boolean(b)) => *b,
            Some(_) => return Err(format!("{what}: `header-when-empty` must be true or false")),
        },
        validate_csv: match get("validate-csv") {
            None => false,
            Some(Value::Boolean(b)) => *b,
            Some(_) => return Err(format!("{what}: `validate-csv` must be true or false")),
        },
        min_rows: match get("min-rows") {
            None => 0,
            Some(v) => v
                .as_integer()
                .and_then(|n| u64::try_from(n).ok())
                .ok_or_else(|| format!("{what}: `min-rows` must be a non-negative integer"))?,
        },
        quote_all: match get("quote-all") {
            None => false,
            Some(Value::Boolean(b)) => *b,
            Some(_) => return Err(format!("{what}: `quote-all` must be true or false")),
        },
        null_token: opt("null-token")?
            .map(|v| {
                if v.is_empty() || v.trim() != v {
                    Err(format!(
                        "{what}: `null-token` must be nonempty and have no surrounding whitespace"
                    ))
                } else {
                    Ok(v)
                }
            })
            .transpose()?,
        encoding: opt("encoding")?,
        delimiter: opt("delimiter")?,
        file_column,
    })
}

fn json_input_step(f: &Fields) -> Result<StepKind, String> {
    let get = |k: &str| f.get(k);
    let opt = |k: &str| f.opt(k);
    let file = || f.file();
    let file_headers = || f.file_headers();
    let explode = || f.explode();
    let what = &f.what;
    let format = opt("format")?;
    crate::json::JsonFormat::parse(format.as_deref()).map_err(|e| format!("{what}: {e}"))?;
    Ok(StepKind::JsonInput {
        file: file()?,
        format,
        path: opt("path")?,
        columns: match get("columns") {
            None => Vec::new(),
            Some(v) => list(v, "columns").map_err(|e| format!("{what}: {e}"))?,
        },
        explode: explode()?,
        headers: file_headers()?,
    })
}

fn json_output_step(f: &Fields) -> Result<StepKind, String> {
    let opt = |k: &str| f.opt(k);
    let file = || f.file();
    let what = &f.what;
    let format = opt("format")?;
    if matches!(
        crate::json::JsonFormat::parse(format.as_deref()).map_err(|e| format!("{what}: {e}"))?,
        Some(crate::json::JsonFormat::Yaml | crate::json::JsonFormat::HopYaml)
    ) {
        return Err(format!(
            "{what}: json-output writes JSON; format is \"lines\" or \"array\""
        ));
    }
    Ok(StepKind::JsonOutput {
        file: file()?,
        format,
    })
}

fn json_group_output_step(f: &Fields) -> Result<StepKind, String> {
    let get = |k: &str| f.get(k);
    let req = |k: &str| f.req(k);
    let file = || f.file();
    let what = &f.what;
    let config: crate::json_group::JsonGroupConfig = req("config")?
        .clone()
        .try_into()
        .map_err(|e| format!("{what}: invalid JSON group config: {e}"))?;
    let key_elements = match get("key-elements") {
        Some(v) => list(v, "key-elements").map_err(|e| format!("{what}: {e}"))?,
        None => config.keys.clone(),
    };
    let newline = match get("newline") {
        None => false,
        Some(Value::Boolean(v)) => *v,
        _ => return Err(format!("{what}: newline must be true or false")),
    };
    let create_empty = match get("create-empty") {
        None => false,
        Some(Value::Boolean(v)) => *v,
        _ => return Err(format!("{what}: create-empty must be true or false")),
    };
    if key_elements.len() != config.keys.len() {
        return Err(format!("{what}: key-elements must match the group keys"));
    }
    Ok(StepKind::JsonGroupFile {
        file: file()?,
        config: Box::new(config),
        key_elements,
        newline,
        create_empty,
    })
}

fn json_block_output_step(f: &Fields) -> Result<StepKind, String> {
    let what = &f.what;
    let mut table = toml::map::Map::new();
    for key in ["fields", "key", "size"] {
        if let Some(v) = f.get(key) {
            table.insert(key.into(), v.clone());
        }
    }
    let options: crate::reliability::JsonBlockOptions = toml::Value::Table(table)
        .try_into()
        .map_err(|e| format!("{what}: invalid JSON block settings: {e}"))?;
    let create_empty = match f.get("create-empty") {
        None => false,
        Some(Value::Boolean(v)) => *v,
        _ => return Err(format!("{what}: create-empty must be true or false")),
    };
    Ok(StepKind::JsonBlockFile {
        file: f.file()?,
        options: Box::new(options),
        create_empty,
    })
}

fn xml_output_step(f: &Fields) -> Result<StepKind, String> {
    let get = |k: &str| f.get(k);
    let opt = |k: &str| f.opt(k);
    let file = || f.file();
    let what = &f.what;
    let flag = |k: &str, default: bool| -> Result<bool, String> {
        match get(k) {
            None => Ok(default),
            Some(Value::Boolean(b)) => Ok(*b),
            Some(_) => Err(format!("{what}: `{k}` must be true or false")),
        }
    };
    let Some(template) = opt("template")? else {
        return Err(format!(
            "{what}: `template` is missing: the XML to write, with {{column}} for values and hoppin:each=\"row\" on the element made for each row, for example template = '<orders><order hoppin:each=\"row\" id=\"{{id}}\"/></orders>'"
        ));
    };
    crate::xml_out::Template::parse(&template).map_err(|e| format!("{what}: `template`: {e}"))?;
    Ok(StepKind::XmlOutput {
        file: file()?,
        template,
        compact: flag("compact", false)?,
        empty_elements: flag("empty-elements", true)?,
    })
}

fn xml_input_step(f: &Fields) -> Result<StepKind, String> {
    let get = |k: &str| f.get(k);
    let opt = |k: &str| f.opt(k);
    let file = || f.file();
    let file_headers = || f.file_headers();
    let what = &f.what;
    let Some(lp) = opt("loop")? else {
        return Err(format!(
            "{what}: `loop` is missing: the path of the element that makes one row, for example loop = \"/orders/order\""
        ));
    };
    let fields = match get("fields") {
        None => Vec::new(),
        Some(v) => pairs(v, "fields").map_err(|e| format!("{what}: {e}"))?,
    };
    crate::xml::check(&lp, &fields).map_err(|e| format!("{what}: {e}"))?;
    Ok(StepKind::XmlInput {
        file: file()?,
        r#loop: lp,
        fields,
        headers: file_headers()?,
    })
}

fn data_grid_step(f: &Fields) -> Result<StepKind, String> {
    let get = |k: &str| f.get(k);
    let columns_list = || f.columns_list();
    let what = &f.what;
    // No columns: rows that only trigger the next step.
    let columns = match get("columns") {
        Some(toml::Value::Array(v)) if v.is_empty() => Vec::new(),
        _ => columns_list()?,
    };
    let rows = match get("rows") {
        None => Vec::new(),
        Some(Value::Array(rows)) => rows
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let Value::Array(r) = r else {
                    return Err(format!(
                        "{what}: row {} must be a list of values, for example [\"1\", \"東京\"]",
                        i + 1
                    ));
                };
                if r.len() != columns.len() {
                    return Err(format!(
                        "{what}: row {} has {} values, but there are {} columns ({})",
                        i + 1,
                        r.len(),
                        columns.len(),
                        columns.join(", ")
                    ));
                }
                r.iter()
                    .map(|v| match v {
                        Value::String(s) => Ok(s.clone()),
                        Value::Integer(n) => Ok(n.to_string()),
                        Value::Float(f) => Ok(f.to_string()),
                        Value::Boolean(b) => Ok(b.to_string()),
                        _ => Err(format!(
                            "{what}: row {}: values are text, numbers or true / false",
                            i + 1
                        )),
                    })
                    .collect::<Result<Vec<_>, _>>()
            })
            .collect::<Result<_, _>>()?,
        Some(_) => {
            return Err(format!(
                "{what}: `rows` is a list of rows, for example rows = [[\"1\", \"東京\"]]"
            ));
        }
    };
    let repeat = match get("repeat") {
        None => 1,
        Some(Value::Integer(n)) if *n >= 0 => *n as u64,
        Some(_) => {
            return Err(format!(
                "{what}: `repeat` must be a whole number, 0 or more"
            ));
        }
    };
    Ok(StepKind::DataGrid {
        columns,
        rows,
        repeat,
    })
}

fn file_list_step(f: &Fields) -> Result<StepKind, String> {
    let get = |k: &str| f.get(k);
    let req = |k: &str| f.req(k);
    let opt = |k: &str| f.opt(k);
    let what = &f.what;
    let flag = |k: &str| -> Result<bool, String> {
        match get(k) {
            None => Ok(false),
            Some(Value::Boolean(b)) => Ok(*b),
            Some(_) => Err(format!("{what}: `{k}` must be true or false")),
        }
    };
    Ok(StepKind::FileList {
        folder: text(req("folder")?, "folder").map_err(|e| format!("{what}: {e}"))?,
        regex: match opt("regex")? {
            None => None,
            Some(r) => {
                if get("pattern").is_some() {
                    return Err(format!(
                        "{what}: give `pattern` (with * and ?) or `regex`, not both"
                    ));
                }
                regex::Regex::new(&r).map_err(|e| {
                    format!("{what}: `regex` is not a valid regular expression: {e}")
                })?;
                Some(r)
            }
        },
        pattern: opt("pattern")?.unwrap_or_else(|| "*".into()),
        exclude_regex: match opt("exclude-regex")? {
            None => None,
            Some(r) => {
                if !r.contains("${") {
                    regex::Regex::new(&format!(r"\A(?:{r})\z")).map_err(|e| {
                        format!("{what}: `exclude-regex` is not a valid regular expression: {e}")
                    })?;
                }
                Some(r)
            }
        },
        subfolders: flag("subfolders")?,
        types: match opt("types")? {
            None => crate::flow::ListTypes::Files,
            Some(t) => crate::flow::ListTypes::parse(&t).map_err(|e| format!("{what}: {e}"))?,
        },
        fail_if_none: flag("fail-if-none")?,
        content: flag("content")?,
        hop_columns: flag("hop-columns")?,
    })
}
