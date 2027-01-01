//! JSON, Excel and Parquet steps.

use super::*;

pub(super) fn step(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let one = |kind: StepKind| {
        Ok(vec![StepDef {
            name: s.name.clone(),
            kind,
            note: None,
        }])
    };
    let mut note = |text: String| notes.push(format!("{}: {text}", s.name));
    match s.type_id.as_str() {
        "JsonInput" | "YamlInput" => json_input_step(s, notes),
        "JsonNormalizeInput" => json_normalize_input_step(s, notes),
        "ExcelInput" => excel_input_step(s, notes),
        "ParquetFileOutput" => parquet_file_output_step(s, notes),
        "ParquetFileInput" => parquet_file_input_step(s, notes),
        "AvroFileInput" => avro_input_step(s),
        "AvroDecode" => avro_decode_step(s, notes),
        "AvroOutput" => avro_output_step(s, notes),
        "TypeExitExcelWriterTransform" => {
            let file = file_name(e).ok_or("no file name")?;
            if !file.to_ascii_lowercase().ends_with(".xlsx") {
                return Err(format!("{file}: Hoppin writes .xlsx files only"));
            }
            note("templates, sheet names, cell positions and styles are not applied (Hoppin writes a new workbook)".into());
            one(StepKind::ExcelOutput { file })
        }
        other => unreachable!("`{other}` is imported elsewhere"),
    }
}

fn json_input_step(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let mut note = |text: String| notes.push(format!("{}: {text}", s.name));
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
    let mut declared = Vec::new();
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
        declared.push(fld);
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
    out.extend(super::text::declared_conversions(
        &s.name, &declared, !yaml,
    )?);
    Ok(out)
}

fn json_normalize_input_step(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let mut note = |text: String| notes.push(format!("{}: {text}", s.name));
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
        note("field types come from the JSON values; add a cast step where a type matters".into());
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

fn excel_input_step(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let one = |kind: StepKind| -> Result<Vec<StepDef>, String> {
        Ok(vec![StepDef {
            name: s.name.clone(),
            kind,
            note: None,
        }])
    };
    let mut note = |text: String| notes.push(format!("{}: {text}", s.name));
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
        note(
            "Excel stop_on_empty is not reproduced; the reader can continue after blank rows"
                .into(),
        );
    }
    let sheets: Vec<&Element> = e
        .child("sheets")
        .map(|s| s.children_named("sheet").collect())
        .unwrap_or_default();
    if sheets.len() > 1 {
        return Err("reads several sheets; one sheet per pipeline for now".into());
    }
    // A sheet without a name stands for every sheet.
    let sheet = sheets.first().map(|s| {
        s.text_of("name")
            .filter(|n| !n.is_empty())
            .unwrap_or("*")
            .to_string()
    });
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
    // Hop names the columns by position from the step's field list.
    let columns: Vec<String> = e
        .child("fields")
        .map(|f| {
            f.children_named("field")
                .filter_map(|x| x.text_of("name"))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let numbers: Vec<_> = e
        .child("fields")
        .into_iter()
        .flat_map(|f| f.children_named("field"))
        .filter(|f| f.text_of("type").map(str::trim) == Some("Number"))
        .filter_map(|f| f.text_of("name"))
        .map(|n| (n.to_string(), hoppin_core::data::DataType::Float))
        .collect();
    let text_columns: Vec<String> = e
        .child("fields")
        .into_iter()
        .flat_map(|f| f.children_named("field"))
        .filter(|f| f.text_of("type").map(str::trim) == Some("String"))
        .filter(|f| f.text_of("format").is_none_or(|m| m.trim().is_empty()))
        .filter_map(|f| f.text_of("name"))
        .map(str::to_string)
        .filter(|n| columns.contains(n))
        .collect();
    let mut out = one(StepKind::ExcelInput {
        headers: Vec::new(),
        columns,
        text_columns,
        file,
        xlsx_calamine,
        sheet,
        header_row: Some(if header { row } else { 0 }),
        range,
    })?;
    if !numbers.is_empty() {
        out.push(StepDef {
            name: named(&s.name, "types"),
            kind: StepKind::Cast { columns: numbers },
            note: None,
        });
    }
    Ok(out)
}

fn parquet_file_output_step(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let mut note = |text: String| notes.push(format!("{}: {text}", s.name));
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
    // Hop adds the copy number ("-00" for one copy), then the split number.
    let mut base = base.to_string();
    if yes(e, "filename_include_copy") == Some(true) {
        if e.text_of("copies")
            .map(str::trim)
            .is_some_and(|c| !c.is_empty() && c != "1")
        {
            return Err("several copies write one file each; not supported yet".into());
        }
        base.push_str("-00");
    }
    let mut most_rows = None;
    if yes(e, "filename_include_split") == Some(true) {
        base.push_str("-0000");
        let size = e.text_of("filename_split_size").map_or("", str::trim);
        if size.contains("${") {
            return Err("the split size comes from a variable; not supported yet".into());
        }
        most_rows = size.parse::<u64>().ok().filter(|n| *n > 0);
    }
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
    ] {
        if yes(e, flag) == Some(true) {
            return Err(format!("{what} is not supported yet"));
        }
    }
    if e.child("partition_fields")
        .is_some_and(|p| p.children_named("partition_field").next().is_some())
    {
        return Err("partitioned output (one folder per value) is not supported yet".into());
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
    if let Some(threshold) = most_rows {
        note(format!(
            "Hop starts a second file after {threshold} rows; Hoppin writes one file, and stops with nothing written when there are more"
        ));
        out.push(StepDef {
            name: named(&s.name, "one file"),
            kind: StepKind::Abort {
                threshold,
                message: Some(format!(
                    "more than {threshold} rows: Hop would split the Parquet file here"
                )),
            },
            note: None,
        });
    }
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

fn parquet_file_input_step(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let mut note = |text: String| notes.push(format!("{}: {text}", s.name));
    let Some(file) = e.text_of("hoppin_file") else {
        return parquet_read_step(s);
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
            range: None,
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

/// Parquet File Input that reads the files the incoming rows name.
fn parquet_read_step(s: &Step) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let file_column = e
        .text_of("filename_field")
        .map(str::trim)
        .filter(|f| !f.is_empty())
        .ok_or("no field names the files")?
        .to_string();
    let mut columns = Vec::new();
    let mut rename = Vec::new();
    for f in e
        .child("fields")
        .into_iter()
        .flat_map(|f| f.children_named("field"))
    {
        let source = f
            .text_of("source_field")
            .filter(|v| !v.is_empty())
            .ok_or("a field without its name in the file")?;
        let ty = match f.text_of("target_type").map(str::trim) {
            Some("String") => "string",
            Some("Integer") => "integer",
            Some("Number") => "float",
            Some("Boolean") => "boolean",
            other => {
                return Err(format!(
                    "field `{source}`: the type {} of a Parquet field is not supported yet",
                    other.unwrap_or("(none)")
                ));
            }
        };
        columns.push((
            source.to_string(),
            hoppin_engine::definition::parse_type(ty)?,
        ));
        if let Some(target) = f.text_of("target_field").filter(|t| !t.is_empty())
            && target != source
        {
            rename.push((source.to_string(), target.to_string()));
        }
    }
    if columns.is_empty() {
        return Err("list the fields to read from the Parquet files".into());
    }
    let mut out = vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::ParquetRead {
            file_column,
            columns,
            base_dir: Default::default(),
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
    Ok(out)
}

/// Avro File Input names its files in a field; the folding step put them in
/// `hoppin_file`. Hop's one column holding the record becomes the record's
/// fields.
fn avro_input_step(s: &Step) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let Some(file) = e.text_of("hoppin_file") else {
        return Err(format!(
            "Hop reads the file names from field `{}` of the incoming rows; replace it with an avro-input step and set its `file`",
            e.text_of("data_filename_field").unwrap_or("?").trim()
        ));
    };
    if e.text_of("rows_limit")
        .is_some_and(|v| !matches!(v.trim(), "" | "0"))
    {
        return Err("a row limit is not supported yet".into());
    }
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::FormatInput(Box::new(hoppin_engine::formats::FormatInput {
            file: file.to_string(),
            headers: Vec::new(),
            format: hoppin_engine::formats::InputFormat::Avro {
                columns: Vec::new(),
            },
        })),
        note: None,
    }])
}

/// The record's fields taken out, converted and renamed.
fn avro_decode_step(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let mut calcs = Vec::new();
    let mut casts = Vec::new();
    let mut columns = Vec::new();
    for f in e
        .child("fields")
        .map(|f| f.children_named("field").collect::<Vec<_>>())
        .unwrap_or_default()
    {
        let get = |tag: &str| f.text_of(tag).map(str::trim).filter(|v| !v.is_empty());
        let source = get("source_field").ok_or("a field without a source")?;
        if source.contains(['.', '[']) {
            return Err(format!("the nested field `{source}` is not supported yet"));
        }
        let target = get("target_field_name").unwrap_or(source);
        let ty = get("target_type").unwrap_or("String");
        let element = |name: &str, text: &str| Element {
            name: name.into(),
            text: text.into(),
            children: Vec::new(),
            attrs: Vec::new(),
        };
        let from = get("source_avro_type").unwrap_or_default();
        if ty == "Internet Address" {
            notes.push(format!("{}: `{target}` stays text", s.name));
        } else if from == "String" && ty != "String" {
            let typed = Element {
                name: "field".into(),
                text: String::new(),
                children: vec![
                    element("type", ty),
                    element("format", get("target_format").unwrap_or_default()),
                ],
                attrs: Vec::new(),
            };
            let typed = crate::import::text::text_input_type(&typed, source)?;
            let (value, cast) = crate::import::text::typed_value(column(source), &typed);
            if value != column(source) {
                calcs.push((source.to_string(), value));
            }
            if let Some(cast) = cast {
                casts.push((source.to_string(), cast));
            }
        } else {
            // A union's type is only known from the file.
            let hop = hop_type(ty, None, None)
                .ok_or_else(|| format!("field `{target}`: type {ty} is not supported"))?;
            casts.push((
                source.to_string(),
                hoppin_engine::definition::parse_type(&hop)?,
            ));
        }
        columns.push((source.to_string(), target.to_string()));
    }
    if columns.is_empty() {
        return Err("no fields to decode".into());
    }
    if e.text_of("remove_source_field").map(str::trim) != Some("Y") {
        notes.push(format!(
            "{}: the column holding the whole record is not kept",
            s.name
        ));
    }
    let mut kinds = Vec::new();
    if !calcs.is_empty() {
        kinds.push(StepKind::Calc { columns: calcs });
    }
    if !casts.is_empty() {
        kinds.push(StepKind::Cast { columns: casts });
    }
    kinds.push(StepKind::Select {
        columns: columns.iter().map(|(a, _)| a.clone()).collect(),
        keep_unspecified: false,
    });
    let renames: Vec<_> = columns.into_iter().filter(|(a, b)| a != b).collect();
    if !renames.is_empty() {
        kinds.push(StepKind::Rename { columns: renames });
    }
    Ok(chain_of(&s.name, kinds))
}

fn avro_output_step(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let get = |tag: &str| e.text_of(tag).map(str::trim).filter(|v| !v.is_empty());
    if get("output_type").is_some_and(|t| t != "BinaryFile") {
        return Err("only Avro output to a file is supported".into());
    }
    for tag in [
        "split",
        "haspartno",
        "add_date",
        "add_time",
        "SpecifyFormat",
    ] {
        if get(tag) == Some("Y") {
            return Err(format!("`{tag}` in the file name is not supported yet"));
        }
    }
    let file = get("filename").ok_or("no file name")?.to_string();
    let file = if file.ends_with(".avro") {
        file
    } else {
        format!("{file}.avro")
    };
    let compression = match get("compressiontype") {
        None | Some("none") => None,
        Some(c @ ("deflate" | "snappy")) => Some(c.to_string()),
        Some(other) => return Err(format!("compression `{other}` is not supported")),
    };
    let mut casts = Vec::new();
    let mut columns = Vec::new();
    for f in e
        .child("fields")
        .map(|f| f.children_named("field").collect::<Vec<_>>())
        .unwrap_or_default()
    {
        let get = |tag: &str| f.text_of(tag).map(str::trim).filter(|v| !v.is_empty());
        let name = get("name").ok_or("a field without a name")?;
        let to = get("avroname").unwrap_or(name);
        let to = to.strip_prefix("$.").unwrap_or(to);
        if to.contains(['.', '[']) {
            return Err(format!("the nested field `{to}` is not supported yet"));
        }
        // Hop writes the type as its number.
        let cast = match get("avrotype") {
            Some("4" | "5" | "Int" | "Long") => Some("integer"),
            Some("2" | "3" | "Float" | "Double") => Some("number"),
            Some("6" | "String") => Some("string"),
            Some("1" | "Boolean") => Some("boolean"),
            None | Some("0") => None,
            Some(other) => return Err(format!("the Avro type `{other}` is not supported yet")),
        };
        if let Some(cast) = cast {
            casts.push((
                name.to_string(),
                hoppin_engine::definition::parse_type(cast)?,
            ));
        }
        columns.push((name.to_string(), to.to_string()));
    }
    if columns.is_empty() {
        return Err("no fields to write".into());
    }
    notes.push(format!(
        "{}: the schema follows the columns; a schema file's names and documentation are not written",
        s.name
    ));
    let mut kinds = vec![StepKind::Select {
        columns: columns.iter().map(|(a, _)| a.clone()).collect(),
        keep_unspecified: false,
    }];
    if !casts.is_empty() {
        kinds.push(StepKind::Cast { columns: casts });
    }
    let renames: Vec<_> = columns.into_iter().filter(|(a, b)| a != b).collect();
    if !renames.is_empty() {
        kinds.push(StepKind::Rename { columns: renames });
    }
    kinds.push(StepKind::FormatOutput(Box::new(
        hoppin_engine::formats::FormatOutput {
            file,
            format: hoppin_engine::formats::OutputFormat::Avro { compression },
        },
    )));
    Ok(chain_of(&s.name, kinds))
}

/// Several steps for one transform: the first takes its name.
fn chain_of(name: &str, kinds: Vec<StepKind>) -> Vec<StepDef> {
    kinds
        .into_iter()
        .enumerate()
        .map(|(i, kind)| StepDef {
            name: if i == 0 {
                name.to_string()
            } else {
                named(name, &i.to_string())
            },
            kind,
            note: None,
        })
        .collect()
}
