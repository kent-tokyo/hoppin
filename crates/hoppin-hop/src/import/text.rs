//! CSV and text file steps.

use super::*;

pub(super) fn step(
    s: &Step,
    notes: &mut Vec<String>,
    carried: Option<&super::formats::Formats>,
    lengths: Option<&[(String, u64)]>,
) -> Result<Vec<StepDef>, String> {
    match s.type_id.as_str() {
        "CSVInput" | "CsvInput" => csv_input_step(s, notes, carried),
        "TextFileInput" | "TextFileInput2" => text_file_input_step(s, notes),
        "TextFileOutput" => text_file_output_step(s, notes, carried, lengths),
        other => unreachable!("`{other}` is imported elsewhere"),
    }
}

fn csv_input_step(
    s: &Step,
    notes: &mut Vec<String>,
    carried: Option<&super::formats::Formats>,
) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let mut note = |text: String| notes.push(format!("{}: {text}", s.name));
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
            file_name_column: None,
            refuse_text: None,
            // Hop's CSV input reads its declared fields and leaves the rest.
            ignore_extra_fields: header,
            exclude_files: None,
            quoted_empty: None,
            window: Default::default(),
            null_values: Some(Vec::new()),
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
    // `carried` is only given here when every step after this one
    // passes its fields through unread.
    let keeps_text = yes(e, "lazy_conversion") == Some(true) && carried.is_some();
    let mut casts = Vec::new();
    let mut values = Vec::new();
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
            if field.text_of("type").unwrap_or("String") == "String" {
                continue;
            }
            // Lazy conversion keeps the bytes of the file, so a number or
            // date that only passes through to an output stays as
            // text. Hop rewrites numbers and integers, and a field that any
            // step reads has to be typed.
            let as_read = carried.and_then(|c| c.get(name)).is_some_and(|c| c.as_read);
            let trim_zeros = carried
                .and_then(|c| c.get(name))
                .is_some_and(|c| c.trim_zeros);
            if trim_zeros {
                values.push((name.to_string(), plain_decimal(&column(name))));
                continue;
            }
            let rewritten = matches!(
                field.text_of("type"),
                Some("Integer" | "Number" | "Date" | "Timestamp")
            );
            if keeps_text && (as_read || !rewritten) {
                continue;
            }
            match text_input_type(field, name) {
                Ok(typed) if typed.cast.is_some() => {
                    let (value, cast) = typed_value(column(name), &typed);
                    values.push((name.to_string(), value));
                    if let Some(cast) = cast {
                        casts.push((name.to_string(), cast));
                    }
                }
                _ => unsupported.push(name.to_string()),
            }
        }
    }
    if !values.is_empty() {
        steps.push(StepDef {
            name: named(&s.name, "values"),
            kind: StepKind::Calc { columns: values },
            note: None,
        });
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

/// The text of a BigNumber as Hop writes it: `007.50` is `7.5`, `2` is `2.0`.
/// Other text, such as one with an exponent, stays as it is.
fn plain_decimal(column: &str) -> String {
    let mut value = format!("replace({column}, ',', '')");
    for (pattern, with) in [
        (r"^\+?(-?)0+([0-9])", "$1$2"),
        (r"^(-?[0-9]+)$", "${1}.0"),
        (r"^(-?[0-9]+\.[0-9]*?[1-9])0+$", "$1"),
        (r"^(-?[0-9]+)\.0*$", "${1}.0"),
    ] {
        value = format!("regex_replace({value}, \"{pattern}\", \"{with}\")");
    }
    value
}

fn text_file_input_step(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let mut note = |text: String| notes.push(format!("{}: {text}", s.name));
    validate_text_file_input(e)?;
    let file = input_file(e)?;
    if file.contains("/**/") {
        note("recursive input is local and sorted by path; symbolic links are skipped, no matches are an error, and Hop's ordering may differ".into());
    }
    // An escape character only matters where the file holds it, so the run
    // stops there instead of reading the value differently from Hop.
    let mut escape = None;
    if let Some(text) = e.raw_text_of("escapechar").filter(|t| !t.is_empty()) {
        if text.contains("${") {
            return Err("TextFileInput escapechar from a variable is not supported".into());
        }
        if text == "␛"
            && e.text_of("encoding")
                .is_some_and(|c| c.eq_ignore_ascii_case("Windows-31J"))
        {
            note("the configured escape character U+241B cannot occur in Windows-31J input; quoted records use the standard CSV rules".into());
        } else {
            note(format!(
                "the escape character `{text}` is not read; the run stops at a value that holds it"
            ));
            escape = Some(text.to_string());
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
        note(
            "header and footer counts apply to parsed CSV records; check multiline metadata".into(),
        );
    }
    let enclosure = Some(e.raw_text_of("enclosure").unwrap_or("").to_string());
    if !enclosure.as_deref().is_some_and(|s| s.contains("${")) {
        hoppin_engine::definition::csv_enclosure(enclosure.as_deref())?;
    }
    if yes(e, "enclosure_breaks") == Some(false) {
        note("Hoppin accepts quoted newlines; check the Hop enclosure_breaks setting".into());
    }
    if file.contains('*') || file.contains('?') {
        note(
            "file masks are expanded locally in sorted path order; check matching files and order"
                .into(),
        );
    }
    if e.text_of("encoding").is_none() {
        note("TextFileInput encoding was not specified; Hoppin detects it while Hop uses its runtime default, so verify the file encoding".into());
    }
    let mut steps = with_field_names(
        s,
        StepKind::CsvInput {
            blank_row_columns: (yes(e, "noempty") == Some(false)).then(|| {
                e.child("fields")
                    .map_or(0, |f| f.children_named("field").count().max(1)) as u64
            }),
            quoted_empty: quoted_empty_kept(e).then(|| QUOTED_EMPTY.to_string()),
            file_row_number: rows_numbered_per_file(e)
                .then(|| e.text_of("rownum_field").map(str::to_string))
                .flatten(),
            file_name_column: included_file_name(e)
                .or_else(|| short_file_name(e).map(|_| FILE_PATH.to_string())),
            refuse_text: escape.clone(),
            ignore_extra_fields: false,
            exclude_files: exclude_mask(e),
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
        if let Some(name) =
            included_file_name(e).or_else(|| short_file_name(e).map(|_| FILE_PATH.to_string()))
        {
            columns.insert(0, name);
        }
    }
    let fields: Vec<_> = e
        .child("fields")
        .into_iter()
        .flat_map(|f| f.children_named("field"))
        .collect();
    if fields.is_empty() {
        return Err(
            "TextFileInput has no declared fields; an explicit field list is required".into(),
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
        if typed.cast.is_some() {
            let (converted, cast) = typed_value(value, &typed);
            value = converted;
            if let Some(cast) = cast {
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
    let file_name = included_file_name(e);
    let short_name = short_file_name(e);
    if let Some(short) = &short_name {
        let path = file_name.as_deref().unwrap_or(FILE_PATH);
        steps.push(StepDef {
            name: named(&s.name, "short file name"),
            kind: StepKind::Calc {
                columns: vec![(
                    short.clone(),
                    format!(r"regex_replace({}, '^.*[/\\]', '')", column(path)),
                )],
            },
            note: None,
        });
    }
    if per_file.is_some() || file_name.is_some() || short_name.is_some() {
        // Hop puts the file name and then the row number after the fields.
        let mut columns: Vec<String> = e
            .child("fields")
            .into_iter()
            .flat_map(|f| f.children_named("field"))
            .filter_map(|f| f.text_of("name"))
            .map(|name| name.trim().trim_start_matches('\u{feff}').to_string())
            .collect();
        columns.extend(file_name);
        columns.extend(per_file.map(str::to_string));
        columns.extend(short_name.clone());
        steps.push(StepDef {
            name: named(
                &s.name,
                if per_file.is_some() {
                    "row number"
                } else {
                    "file name"
                },
            ),
            kind: StepKind::Select {
                columns,
                keep_unspecified: false,
            },
            note: None,
        });
    }
    if per_file.is_none()
        && yes(e, "rownum") == Some(true)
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

/// A String cut to `length` characters and, with `pad`, padded with spaces to it.
fn fixed_length(name: &str, length: u64, pad: bool) -> (String, String) {
    let value = column(name);
    let cut = if pad && length > 0 {
        format!("substr(hop_pad_right(concat({value}, \" \"), {length}, \" \"), 1, {length})")
    } else {
        format!("substr({value}, 1, {length})")
    };
    (
        name.to_string(),
        format!("if({value} is null, null, {cut})"),
    )
}

fn text_file_output_step(
    s: &Step,
    notes: &mut Vec<String>,
    carried: Option<&super::formats::Formats>,
    lengths: Option<&[(String, u64)]>,
) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let mut note = |text: String| notes.push(format!("{}: {text}", s.name));
    // Each row names its file: the value, then the extension.
    let name_field = if yes(e, "fileNameInField") == Some(true) {
        Some(
            e.text_of("fileNameField")
                .filter(|v| !v.trim().is_empty())
                .ok_or("TextFileOutput fileNameInField without fileNameField")?
                .to_string(),
        )
    } else {
        None
    };
    let mut file = match name_field {
        None => file_name(e).ok_or("no file name")?,
        Some(_) => {
            let extension = e
                .child("file")
                .and_then(|f| f.text_of("extention").or_else(|| f.text_of("extension")))
                .unwrap_or_default();
            let gzip = e
                .text_of("compression")
                .is_some_and(|v| v.eq_ignore_ascii_case("GZip"));
            let mut name = "{value}".to_string();
            if !extension.is_empty() {
                name = format!("{name}.{extension}");
            }
            if gzip {
                name.push_str(".gz");
            }
            name
        }
    };
    let f = e.child("file").ok_or("no file settings")?;
    // "Include transform number in file name": a single copy is number 0.
    if yes(f, "split") == Some(true) {
        if e.text_of("copies").is_some_and(|n| n.trim() != "1") {
            return Err("one file per transform copy is not supported yet".into());
        }
        if yes(f, "add_date") == Some(true)
            || yes(f, "add_time") == Some(true)
            || yes(f, "haspartno") == Some(true)
        {
            return Err("a transform number with other name parts is not supported yet".into());
        }
        let name = match name_field {
            Some(_) => "{value}".len(),
            None => f.text_of("name").expect("file_name found it").len(),
        };
        file.insert_str(name, "_0");
    }
    for (flag, what) in [
        ("append", "appending"),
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
    // Hop creates the file when the pipeline starts, and writes the header
    // into it although no row came.
    let header_when_empty = header && yes(f, "do_not_open_newfile_init") != Some(true);
    let footer = yes(e, "footer") == Some(true);
    if name_field.is_some() && (footer || e.raw_text_of("endedLine").is_some_and(|v| !v.is_empty()))
    {
        return Err(
            "TextFileOutput fileNameInField with a footer or ending line is not supported".into(),
        );
    }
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
        } else if matches!(field.text_of("type"), Some("Number" | "BigNumber"))
            && let Some(decimal) = field
                .raw_text_of("decimal")
                .filter(|d| !d.is_empty() && *d != ".")
        {
            // Hop writes the field's decimal symbol also without a format.
            let value = column(name);
            let mask = carried
                .and_then(|c| c.get(name))
                .map_or("", |c| c.mask.as_str());
            let mask = if mask.is_empty() && field.text_of("type") == Some("Number") {
                "0.0#########"
            } else if mask.is_empty() {
                "0.0###################"
            } else {
                mask
            };
            let written = if mask.contains(',') {
                return Err(format!(
                    "TextFileOutput field {name:?}: a decimal symbol with a grouped incoming format is not supported"
                ));
            } else {
                format!("hop_to_string({value}, {})", literal(mask, "String"))
            };
            formats.push((
                name.to_string(),
                format!(
                    "if({value} is null, null, replace({written}, '.', {}))",
                    literal(decimal, "String")
                ),
            ));
        } else if field.text_of("type").map_or("String", str::trim) == "String" {
            // Hop cuts a String to the field length and, unless "Do not
            // right-pad fields" is checked, pads it with spaces to it.
            let length = field
                .text_of("length")
                .map(|v| v.parse::<i64>())
                .transpose()
                .map_err(|_| format!("TextFileOutput field {name:?}: length is not supported"))?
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
                formats.push(fixed_length(
                    name,
                    length as u64,
                    yes(f, "do_not_right_pad") != Some(true),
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
            // Without a length, Hop ignores a number's precision.
            let number = matches!(field.text_of("type"), Some("Number" | "BigNumber"));
            let no_length = field
                .text_of("length")
                .is_none_or(|v| v.parse::<i64>().is_ok_and(|n| n < 0));
            for option in ["length", "precision"] {
                if !(option == "precision" && number && no_length)
                    && field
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
    let fields_listed = fields.clone();
    // The name is taken before the fields are chosen or formatted.
    let name_column = name_field.map(|field| {
        let copy = "hoppin_file_name".to_string();
        out.push(StepDef {
            name: named(&s.name, "file name"),
            kind: StepKind::Calc {
                columns: vec![(copy.clone(), column(&field))],
            },
            note: None,
        });
        copy
    });
    let mut fields = fields;
    if !fields.is_empty() {
        fields.extend(name_column.clone());
        note("fields without an output format of their own are written as read or cast".into());
        out.push(StepDef {
            name: named(&s.name, "columns"),
            kind: StepKind::Select {
                columns: fields,
                keep_unspecified: false,
            },
            note: None,
        });
    }
    // A field without a format of its own is written as it came.
    let own: Vec<&str> = e
        .child("fields")
        .into_iter()
        .flat_map(|f| f.children_named("field"))
        .filter(|f| f.text_of("format").is_some())
        .filter_map(|f| f.text_of("name"))
        .collect();
    for (name, c) in carried.into_iter().flatten() {
        // Hop writes a Number without a format with at most ten decimals.
        if (c.mask.is_empty() && !c.number)
            || own.contains(&name.as_str())
            || formats.iter().any(|(n, _)| n == name)
            || (!fields_listed.is_empty() && !fields_listed.contains(name))
        {
            continue;
        }
        let value = column(name);
        let mask = if c.mask.is_empty() {
            "0.0#########"
        } else {
            &c.mask
        };
        let expr = format!("hop_to_string({value}, {})", literal(mask, "String"));
        formats.push((name.to_string(), expr));
    }
    // With no fields listed, Hop writes each String to the length it was
    // declared with.
    if let Some(lengths) = lengths.filter(|_| fields_listed.is_empty()) {
        let pad = yes(f, "do_not_right_pad") != Some(true);
        for (name, length) in lengths {
            if !formats.iter().any(|(n, _)| n == name) {
                formats.push(fixed_length(name, *length, pad));
            }
        }
        note(format!(
            "String fields with a length are cut to it{} as Hop does",
            if pad { " and padded with spaces" } else { "" }
        ));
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
            header_when_empty: header_when_empty && name_column.is_none(),
            file_column: name_column,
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

/// The expression that reads the text `value` as `typed`, and the type to
/// cast it to afterwards (none for dates, which the expression reads).
pub(crate) fn typed_value(
    value: String,
    typed: &TextInputType,
) -> (String, Option<hoppin_core::data::DataType>) {
    let Some(cast) = typed.cast else {
        return (value, None);
    };
    // Hop reads Y, TRUE, YES and 1 as true and any other text as false.
    if cast == hoppin_core::data::DataType::Boolean {
        let value = format!("hop_empty_to_null({value})");
        let yes = ["Y", "TRUE", "YES", "1"]
            .map(|t| format!("upper({value}) = '{t}'"))
            .join(" or ");
        return (format!("if({value} is null, null, {yes})"), None);
    }
    let mut value = format!("hop_empty_to_null({value})");
    if let Some(group) = &typed.group {
        value = format!("replace({value}, {}, '')", literal(group, "String"));
    }
    if let Some(decimal) = &typed.decimal {
        value = format!("replace({value}, {}, '.')", literal(decimal, "String"));
    }
    if typed.date_pattern.is_none()
        && matches!(
            cast,
            hoppin_core::data::DataType::Integer | hoppin_core::data::DataType::Float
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
        let value = format!("{func}({value}, {})", literal(pattern, "String"));
        (value, None)
    } else {
        (value, Some(cast))
    }
}

/// Excel's zero-based column number in A1 notation (0 => A).
pub(super) fn excel_column_name(mut column: u32) -> String {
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

pub(super) fn text_input_optional(e: &Element) -> bool {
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
pub(super) const QUOTED_EMPTY: &str = "\u{1e}";

/// `null_if_not_enclosed`: `""` stays an empty string while an empty
/// unquoted value is NULL.
pub(super) fn quoted_empty_kept(e: &Element) -> bool {
    yes(e, "null_if_not_enclosed") == Some(true)
        && e.raw_text_of("enclosure").is_some_and(|q| !q.is_empty())
}

/// Holds each row's path until the short name is taken from it.
const FILE_PATH: &str = "__hop_file";

fn short_file_name(e: &Element) -> Option<String> {
    e.text_of("shortFileFieldName")
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
}

/// The column Hop fills with each row's file, when asked to.
fn included_file_name(e: &Element) -> Option<String> {
    (yes(e, "include") == Some(true))
        .then(|| e.text_of("include_field").map(str::trim))
        .flatten()
        .filter(|name| !name.is_empty())
        .map(str::to_string)
}

/// Whether the row number starts again in each of several files.
pub(super) fn rows_numbered_per_file(e: &Element) -> bool {
    yes(e, "rownum") == Some(true)
        && yes(e, "rownumByFile") == Some(true)
        && input_file(e)
            .is_ok_and(|file| file.contains('*') || file.contains('?') || file.contains(';'))
}

/// The exclusion mask of the input's file entry.
fn exclude_mask(e: &Element) -> Option<String> {
    let entry = e
        .child("files")
        .and_then(|f| f.child("file"))
        .or_else(|| e.child("file"))?;
    entry
        .text_of("exclude_filemask")
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(str::to_string)
}

/// Whether Java and Hoppin read the pattern alike: no classes written with
/// a backslash letter, no class set operations, no variables.
fn plain_regex(pattern: &str) -> bool {
    let escapes_letter = pattern
        .split('\\')
        .skip(1)
        .any(|rest| rest.starts_with(|c: char| c.is_ascii_alphanumeric()));
    !escapes_letter && !pattern.contains("&&") && !pattern.contains("${")
}

pub(super) fn validate_text_file_input(e: &Element) -> Result<(), String> {
    let enabled = |name| yes(e, name) == Some(true);
    let nonempty = |node: &Element, name| node.text_of(name).is_some();
    let separator = e
        .raw_text_of("separator")
        .ok_or("TextFileInput requires an explicit separator")?;
    if separator.chars().count() > 1 {
        // Split on the text as written, outside enclosed values.
        if separator.contains("${")
            || separator.starts_with("$[")
            || separator.contains(['\r', '\n', '\u{1f}'])
            || matches!(separator, "\\t" | "tab" | "auto")
        {
            return Err("TextFileInput separator must be a fixed text".into());
        }
        if e.raw_text_of("enclosure")
            .is_some_and(|q| !q.is_empty() && separator.contains(q))
        {
            return Err("TextFileInput separator cannot contain the enclosure".into());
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
    if enabled("include") && included_file_name(e).is_none() {
        return Err("TextFileInput file name column has no name".into());
    }
    if enabled("prependFileName")
        || [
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
    for f in &files {
        if let Some(ty) = f.text_of("type")
            && (!ty.eq_ignore_ascii_case("CSV")
                || e.text_of("file_type")
                    .is_some_and(|root| !root.eq_ignore_ascii_case(ty)))
        {
            return Err("TextFileInput non-CSV or conflicting file type is not supported".into());
        }
        // One folder with a file mask: the exclusion filters its matches.
        if f.children_named("exclude_filemask")
            .any(|n| !n.text.trim().is_empty())
            && (files.len() != 1
                || f.text_of("filemask").is_none_or(|m| m.trim().is_empty())
                || f.children_named("name").count() != 1
                || !exclude_mask(e).is_some_and(|m| plain_regex(&m)))
        {
            return Err("TextFileInput exclusion masks are supported for one folder with a file mask and a simple pattern".into());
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
pub(crate) struct TextInputType {
    /// `None` keeps the string.
    pub(crate) cast: Option<hoppin_core::data::DataType>,
    /// Grouping and decimal symbols to normalize before the cast.
    group: Option<String>,
    decimal: Option<String>,
    /// Pattern for dates and timestamps.
    date_pattern: Option<String>,
    /// Hop would format this value differently when written without an
    /// output format of its own.
    mask_affects_output: bool,
}

pub(crate) fn text_input_type(field: &Element, name: &str) -> Result<TextInputType, String> {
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
        "BigNumber" => {
            if !mask.chars().all(|c| matches!(c, '#' | '0' | ',' | '.')) {
                return unsupported_mask();
            }
            out.mask_affects_output = !mask.is_empty();
            "decimal(38,10)"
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
                .all(|c| "yMdHmsShaE".contains(c) || !c.is_ascii_alphabetic())
            {
                return unsupported_mask();
            }
            out.date_pattern = Some(pattern.to_string());
            out.mask_affects_output = true;
            if ty == "Date" && !pattern.contains(['H', 'h', 'm', 's']) {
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
    if matches!(ty, "Integer" | "Number" | "BigNumber") {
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
pub(crate) fn text_output_format(field: &Element, name: &str) -> Result<Option<String>, String> {
    let mut mask = field.text_of("format").unwrap_or("");
    let ty = field.text_of("type").map_or("String", str::trim);
    // `P;-P` says what DecimalFormat does with `P` alone.
    if matches!(ty, "Integer" | "Number" | "BigNumber")
        && let Some((positive, negative)) = mask.split_once(';')
        && negative.strip_prefix('-') == Some(positive)
    {
        mask = positive;
    }
    let value = column(name);
    let unsupported = || {
        Err(format!(
            "TextFileOutput field {name:?}: format mask is not supported"
        ))
    };
    let text = |s: &str| literal(s, "String");
    let expr = match ty {
        "Integer" if matches!(mask, "#" | "0" | "####0") => return Ok(None),
        "String" if !mask.is_empty() => format!("hop_string_mask({value})"),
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

pub(super) fn input_file(e: &Element) -> Result<String, String> {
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

/// Converts the fields an input declares, the way Hop reads them. With
/// `from_json` the values arrive typed, so they are turned into text first.
pub(super) fn declared_conversions(
    step_name: &str,
    fields: &[&Element],
    from_json: bool,
) -> Result<Vec<StepDef>, String> {
    let mut values = Vec::new();
    let mut casts = Vec::new();
    for field in fields {
        let Some(name) = field.text_of("name").map(str::trim) else {
            continue;
        };
        let ty = field.text_of("type").map_or("String", str::trim);
        let mut value = column(name);
        if from_json {
            value = format!("to_text({value})");
        }
        let trim = match field.text_of("trim_type").map(str::trim) {
            Some("left") => Some("ltrim"),
            Some("right") => Some("rtrim"),
            Some("both") => Some("trim"),
            _ => None,
        };
        if let Some(trim) = trim {
            value = format!("{trim}({value})");
        }
        if matches!(ty, "" | "String" | "None") {
            if value != column(name) {
                values.push((name.to_string(), value));
            }
            continue;
        }
        let date = matches!(ty, "Date" | "Timestamp");
        let masked = field.text_of("format").is_some();
        // A number from JSON is exact as read. It is only converted to
        // apply a format, or for a BigNumber, and never through a float.
        if from_json && matches!(ty, "Integer" | "Number" | "BigNumber") {
            if ty == "BigNumber" || masked {
                let ty = if ty == "Integer" {
                    "integer"
                } else {
                    "decimal(38,10)"
                };
                casts.push((name.to_string(), hoppin_engine::definition::parse_type(ty)?));
            }
            continue;
        }
        // A date without a format, and a mask Hoppin does not read, are
        // left to the plain conversion.
        let typed = (ty != "BigNumber" && (!date || masked))
            .then(|| text_input_type(field, name).ok())
            .flatten()
            .filter(|t| t.cast.is_some());
        let cast = match typed {
            Some(typed) => {
                let (converted, cast) = typed_value(value, &typed);
                values.push((name.to_string(), converted));
                cast
            }
            None => {
                if value != column(name) {
                    values.push((name.to_string(), value));
                }
                let ty = hop_type(ty, field.text_of("length"), field.text_of("precision"))
                    .ok_or_else(|| format!("field `{name}`: type {ty} is not supported"))?;
                Some(hoppin_engine::definition::parse_type(&ty)?)
            }
        };
        if let Some(cast) = cast {
            casts.push((name.to_string(), cast));
        }
    }
    let mut steps = Vec::new();
    if !values.is_empty() {
        steps.push(StepDef {
            name: named(step_name, "values"),
            kind: StepKind::Calc { columns: values },
            note: None,
        });
    }
    if !casts.is_empty() {
        steps.push(StepDef {
            name: named(step_name, "types"),
            kind: StepKind::Cast { columns: casts },
            note: None,
        });
    }
    Ok(steps)
}
