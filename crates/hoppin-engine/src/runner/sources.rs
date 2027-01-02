//! Opening the files a run reads.

use super::*;

/// Leaves out the files whose whole name matches `exclude-files`.
fn without_excluded(step: &StepDef, files: Vec<PathBuf>) -> Result<Vec<PathBuf>, String> {
    let StepKind::CsvInput {
        exclude_files: Some(mask),
        ..
    } = &step.kind
    else {
        return Ok(files);
    };
    let exclude = regex::Regex::new(&format!(r"\A(?:{mask})\z"))
        .map_err(|e| format!("step `{}`: bad `exclude-files`: {e}", step.name))?;
    Ok(files
        .into_iter()
        .filter(|f| {
            f.file_name()
                .and_then(|n| n.to_str())
                .is_none_or(|n| !exclude.is_match(n))
        })
        .collect())
}

pub(super) fn encoding(
    name: &Option<String>,
    step: &StepDef,
) -> Result<Option<TextEncoding>, String> {
    match name.as_deref() {
        None | Some("" | "auto") => Ok(None),
        Some(e) => e
            .parse::<TextEncoding>()
            .map(Some)
            .map_err(|_| format!("step `{}`: unknown encoding `{e}` (for example UTF-8, Shift_JIS, CP932, EUC-JP, GB18030, Big5, EUC-KR)", step.name)),
    }
}

pub(super) fn delimiter(d: &Option<String>, step: &StepDef) -> Result<Option<u8>, String> {
    match d.as_deref() {
        None | Some("" | "auto") => Ok(None),
        Some("\\t" | "tab" | "\t") => Ok(Some(b'\t')),
        Some(s) if s.len() == 1 && s.is_ascii() => Ok(Some(s.as_bytes()[0])),
        Some(s) => Err(format!(
            "step `{}`: the delimiter must be one character (`,`, `;`, `|` or tab), not `{s}`",
            step.name
        )),
    }
}

/// Up to this many input files are opened before the first row is read.
const OPEN_TOGETHER: usize = 16;

pub(crate) fn open_source(
    step: &StepDef,
    input: &Endpoint,
    point: Option<crate::checkpoint::Point>,
) -> Result<Box<dyn RecordSource>, String> {
    if let StepKind::ReferenceInput(c) = &step.kind {
        return crate::reference::Source::open(
            input.path().ok_or("reference input needs a local path")?,
            c,
        )
        .map(|s| Box::new(s) as Box<dyn RecordSource>);
    }
    if let StepKind::DbInput {
        url, query, table, ..
    } = &step.kind
    {
        return crate::db_step::open_source(url, query.as_deref(), table.as_deref(), point)
            .map_err(|e| format!("step `{}`: {e}", step.name));
    }
    if let StepKind::DataGrid {
        columns,
        rows,
        repeat,
    } = &step.kind
    {
        return Ok(Box::new(crate::flow::GridSource::new(
            &step.name,
            columns,
            rows.clone(),
            *repeat,
        )));
    }
    if let StepKind::LdapInput(l) = &step.kind {
        let rows = crate::ldap::read(l).map_err(|e| format!("step `{}`: {e}", step.name))?;
        let columns: Vec<String> = l.attributes.iter().map(|(c, _)| c.clone()).collect();
        return Ok(Box::new(crate::flow::GridSource::new(
            &step.name, &columns, rows, 1,
        )));
    }
    if let StepKind::ElasticInput(e) = &step.kind {
        let source = crate::elasticsearch::Source::open(e)
            .map_err(|e| format!("step `{}`: {e}", step.name))?;
        return Ok(Box::new(source));
    }
    if let StepKind::TrinoInput(t) = &step.kind {
        let source =
            crate::trino::Source::open(t).map_err(|e| format!("step `{}`: {e}", step.name))?;
        return Ok(Box::new(source));
    }
    if let StepKind::ClickHouseInput(c) = &step.kind {
        let source =
            crate::clickhouse::Source::open(c).map_err(|e| format!("step `{}`: {e}", step.name))?;
        return Ok(Box::new(source));
    }
    if let StepKind::FirebirdInput(c) = &step.kind {
        let source =
            crate::firebird::Source::open(c).map_err(|e| format!("step `{}`: {e}", step.name))?;
        return Ok(Box::new(source));
    }
    if let StepKind::CassandraInput(c) = &step.kind {
        let source =
            crate::cassandra::Source::open(c).map_err(|e| format!("step `{}`: {e}", step.name))?;
        return Ok(Box::new(source));
    }
    if let StepKind::DynamoInput(c) = &step.kind {
        let source =
            crate::dynamodb::Source::open(c).map_err(|e| format!("step `{}`: {e}", step.name))?;
        return Ok(Box::new(source));
    }
    if let StepKind::MongoInput(m) = &step.kind {
        let rows = crate::mongo::read(m).map_err(|e| format!("step `{}`: {e}", step.name))?;
        let mut columns: Vec<String> = m.columns.iter().map(|(c, _)| c.clone()).collect();
        if !m.document.is_empty() {
            columns.push(m.document.clone());
        }
        return Ok(Box::new(crate::flow::GridSource::new(
            &step.name, &columns, rows, 1,
        )));
    }
    if let StepKind::KafkaInput(k) = &step.kind {
        return Ok(Box::new(
            crate::kafka::KafkaSource::open(&step.name, (**k).clone())
                .map_err(|e| format!("step `{}`: {e}", step.name))?,
        ));
    }
    if let StepKind::PropertiesInput { required, .. } = &step.kind {
        let file = input.path().expect("a file");
        return Ok(Box::new(
            crate::flow::PropertiesSource::open(file, *required)
                .map_err(|e| format!("step `{}`: {e}", step.name))?,
        ));
    }
    if let StepKind::FileList {
        pattern,
        regex,
        exclude_regex,
        subfolders,
        types,
        fail_if_none,
        content,
        hop_columns,
        ..
    } = &step.kind
    {
        let folder = input.path().expect("a folder");
        let err = |e: String| format!("step `{}`: {e}", step.name);
        let re = match regex {
            Some(r) => Some(regex::Regex::new(r).map_err(|e| err(format!("`regex`: {e}")))?),
            None => None,
        };
        let exclude = exclude_regex
            .as_ref()
            .map(|r| regex::Regex::new(&format!(r"\A(?:{r})\z")))
            .transpose()
            .map_err(|e| err(format!("`exclude-regex`: {e}")))?;
        let mut source = crate::flow::FileListSource::open_excluding(
            folder,
            pattern,
            re.as_ref(),
            exclude.as_ref(),
            *subfolders,
            *types,
            *fail_if_none,
        )
        .map_err(err)?;
        if *hop_columns {
            source = source.with_hop_columns();
        }
        if *content {
            source = source.with_content();
        }
        return Ok(Box::new(source));
    }
    if let StepKind::RestInput {
        columns, explode, ..
    } = &step.kind
    {
        let o = step.kind.rest_options().expect("a rest-input step");
        let err = |e: String| format!("step `{}`: {e}", step.name);
        let mut pager = crate::rest::Pager::new(o).map_err(err)?;
        let name = input.display();
        return Ok(Box::new(
            crate::json::JsonSource::from_pages(
                name,
                Box::new(move || pager.next_page()),
                columns,
                explode,
            )
            .map_err(err)?,
        ));
    }
    let path = input.path().expect("a file input");
    let (missing_columns, minimum, expected_files, min_modified) = match &step.kind {
        StepKind::CsvInput {
            missing_columns,
            min_file_rows,
            expected_files,
            min_modified_unix,
            ..
        } => (
            missing_columns.as_ref(),
            *min_file_rows,
            expected_files.as_ref(),
            min_modified_unix.as_ref(),
        ),
        _ => (None, 0, None, None),
    };
    if let StepKind::CsvInput {
        expected_sha256,
        expected_bytes,
        ..
    } = &step.kind
    {
        let required: std::collections::BTreeSet<_> = expected_files
            .into_iter()
            .flatten()
            .map(|(name, _)| name.as_str())
            .collect();
        if let Some(hashes) = expected_sha256 {
            let names: std::collections::BTreeSet<_> =
                hashes.iter().map(|(name, _)| name.as_str()).collect();
            if required.is_empty() || names.len() != hashes.len() || names != required {
                return Err("expected-sha256 must contain exactly the expected file names".into());
            }
            for (_, hash) in hashes {
                crate::definition::parse_sha256(hash)?;
            }
        }
        if let Some(sizes) = expected_bytes {
            if expected_sha256.is_none() {
                return Err("expected-bytes requires expected-sha256".into());
            }
            let names: std::collections::BTreeSet<_> =
                sizes.iter().map(|(name, _)| name.as_str()).collect();
            if names.len() != sizes.len() || !names.is_subset(&required) {
                return Err("expected-bytes must name distinct expected files".into());
            }
        }
    }
    let cutoff = min_modified
        .map(|value| -> Result<_, String> {
            if expected_files.is_none() {
                return Err("min-modified-unix requires expected-files".into());
            }
            let seconds = value
                .parse::<u64>()
                .map_err(|_| "min-modified-unix must resolve to positive Unix seconds")?;
            if seconds == 0 {
                return Err("min-modified-unix must resolve to positive Unix seconds".into());
            }
            std::time::UNIX_EPOCH
                .checked_add(std::time::Duration::from_secs(seconds))
                .ok_or_else(|| "min-modified-unix is out of range".into())
        })
        .transpose()?;
    let check_modified = |file: &Path| -> Result<(), String> {
        if let Some(cutoff) = cutoff {
            let modified = std::fs::metadata(file)
                .and_then(|m| m.modified())
                .map_err(|e| {
                    format!(
                        "step `{}`: cannot inspect modification time of {}: {e}",
                        step.name,
                        file.display()
                    )
                })?;
            if modified < cutoff {
                return Err(format!(
                    "step `{}`: {} is older than min-modified-unix",
                    step.name,
                    file.display()
                ));
            }
        }
        Ok(())
    };
    if let Some(expected) = expected_files {
        let mut names = std::collections::BTreeSet::new();
        for (name, count) in expected {
            crate::definition::validate_expected_file_name(name)?;
            if name.contains("${") || !names.insert(name) {
                return Err(format!(
                    "step `{}`: expected file names must resolve to distinct basenames",
                    step.name
                ));
            }
            if *count < minimum {
                return Err(format!(
                    "step `{}`: expected count is below min-file-rows",
                    step.name
                ));
            }
        }
        if expected.is_empty() {
            return Err(format!(
                "step `{}`: expected-files cannot be empty",
                step.name
            ));
        }
    }
    let empty = || -> Result<Box<dyn RecordSource>, String> {
        if minimum > 0 {
            return Err(format!(
                "step `{}`: no input file arrived; at least {minimum} data rows per file required",
                step.name
            ));
        }
        let mut columns = missing_columns.expect("optional schema").clone();
        if let StepKind::CsvInput {
            file_name_column: Some(name),
            ..
        } = &step.kind
        {
            columns.insert(0, name.clone());
        }
        Ok(Box::new(crate::flow::GridSource::new(
            &step.name,
            &columns,
            Vec::new(),
            0,
        )))
    };
    let wrap = |source: Box<dyn RecordSource>, expected: Option<u64>| -> Box<dyn RecordSource> {
        if let Some(count) = expected {
            Box::new(crate::multi::MinimumRowsSource::exact(
                source, minimum, count,
            ))
        } else if minimum == 0 {
            source
        } else {
            Box::new(crate::multi::MinimumRowsSource::new(source, minimum))
        }
    };
    if !path.is_file() && crate::multi::is_pattern(path) {
        let files = if missing_columns.is_some() || expected_files.is_some() {
            crate::multi::matching_optional(path)
        } else {
            crate::multi::matching(path)
        }
        .map_err(|e| format!("step `{}`: {e}", step.name))?;
        let files = without_excluded(step, files)?;
        if let Some(expected) = expected_files {
            let actual: std::collections::BTreeSet<_> = files
                .iter()
                .map(|file| {
                    file.file_name()
                        .and_then(|name| name.to_str())
                        .ok_or("CSV file name must be UTF-8")
                })
                .collect::<Result<_, _>>()?;
            let required: std::collections::BTreeSet<_> =
                expected.iter().map(|(name, _)| name.as_str()).collect();
            if actual.len() != files.len() {
                return Err(format!(
                    "step `{}`: CSV files have duplicate basenames",
                    step.name
                ));
            }
            if actual != required {
                let missing = required.difference(&actual).copied().collect::<Vec<_>>();
                let unexpected = actual.difference(&required).copied().collect::<Vec<_>>();
                return Err(format!(
                    "step `{}`: CSV file set differs; missing: {}; unexpected: {}",
                    step.name,
                    missing.join(", "),
                    unexpected.join(", ")
                ));
            }
        }
        if files.is_empty() {
            return empty();
        }
        let mut sources = Vec::new();
        // Many CSV files are not all held open: each open one keeps buffers
        // and reader threads.
        let one_at_a_time =
            files.len() > OPEN_TOGETHER && matches!(step.kind, StepKind::CsvInput { .. });
        for file in &files {
            check_modified(file)?;
            let source: Box<dyn RecordSource> = if one_at_a_time {
                let (step, file) = (step.clone(), file.clone());
                Box::new(crate::multi::LazySource::new(Box::new(move || {
                    open_file(&step, &file)
                }))?)
            } else {
                open_file(step, file)?
            };
            if (minimum > 0 || expected_files.is_some()) && source.schema().fields.is_empty() {
                return Err(format!(
                    "step `{}`: {} has no columns or data rows",
                    step.name,
                    file.display()
                ));
            }
            let expected = expected_files.and_then(|items| {
                file.file_name()
                    .and_then(|name| name.to_str())
                    .and_then(|name| {
                        items
                            .iter()
                            .find(|(item, _)| item == name)
                            .map(|(_, count)| *count)
                    })
            });
            sources.push(wrap(source, expected));
        }
        return Ok(Box::new(
            crate::multi::MultiSource::new(sources)
                .map_err(|e| format!("step `{}`: {e}", step.name))?,
        ));
    }
    if let Some(expected) = expected_files {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or("CSV file name must be UTF-8")?;
        if expected.len() != 1 || expected[0].0 != name {
            return Err(format!(
                "step `{}`: CSV input file does not match expected-files",
                step.name
            ));
        }
        if !crate::workflow::checked_files(path, false)
            .map_err(|e| format!("step `{}`: {e}", step.name))?
        {
            return Err(format!(
                "step `{}`: required CSV file is missing: {name}",
                step.name
            ));
        }
    }
    if missing_columns.is_some()
        && !crate::workflow::checked_files(path, false)
            .map_err(|e| format!("step `{}`: {e}", step.name))?
    {
        return empty();
    }
    check_modified(path)?;
    let source = open_file(step, path)?;
    if expected_files.is_some() && source.schema().fields.is_empty() {
        return Err(format!(
            "step `{}`: {} has no columns or data rows",
            step.name,
            path.display()
        ));
    }
    Ok(wrap(source, expected_files.map(|files| files[0].1)))
}

/// A file input step reading `path`.
pub(super) fn open_file(step: &StepDef, path: &Path) -> Result<Box<dyn RecordSource>, String> {
    let csv = matches!(step.kind, StepKind::CsvInput { .. });
    if !crate::archive::needs_unpacking(path, csv) {
        return open_plain(step, path);
    }
    let shown = |m: String| format!("step `{}`: {}: {m}", step.name, path.display());
    if let StepKind::CsvInput {
        expected_sha256: Some(_),
        ..
    } = &step.kind
    {
        return Err(shown(
            "expected-sha256 checks the file as read; give the unpacked file".into(),
        ));
    }
    let file = crate::archive::unpack(path).map_err(shown)?;
    // Messages name the file the user gave, not the temporary one.
    let inner = open_plain(step, &file.path).map_err(|e| {
        e.replace(
            &file.path.display().to_string(),
            &path.display().to_string(),
        )
    })?;
    Ok(Box::new(crate::archive::UnpackedSource {
        inner,
        _file: file,
    }))
}

fn open_plain(step: &StepDef, path: &Path) -> Result<Box<dyn RecordSource>, String> {
    let err = |e: String| format!("step `{}`: {}: {e}", step.name, path.display());
    if !path.is_file() {
        return Err(err("the file does not exist".into()));
    }
    Ok(match &step.kind {
        StepKind::CsvInput {
            encoding: enc,
            delimiter: del,
            enclosure,
            null_values,
            expected_sha256,
            expected_bytes,
            header,
            window,
            blank_row_columns,
            file_row_number,
            file_name_column,
            refuse_text,
            ignore_extra_fields,
            quoted_empty,
            report,
            ..
        } => {
            let quote = crate::definition::csv_enclosure(enclosure.as_deref()).map_err(err)?;
            let mut options = CsvOptions {
                quote,
                encoding: encoding(enc, step)?,
                delimiter: match del.as_deref() {
                    Some(s) if s.chars().count() > 1 && !matches!(s, "\\t" | "tab" | "auto") => {
                        None
                    }
                    _ => delimiter(del, step)?,
                },
                separator_text: del.clone().filter(|s| {
                    s.chars().count() > 1 && !matches!(s.as_str(), "\\t" | "tab" | "auto")
                }),
                blank_row_fields: blank_row_columns.map(|n| n as usize),
                quoted_empty: quoted_empty.clone(),
                ignore_extra_fields: *ignore_extra_fields,
                header: match header {
                    None => HeaderMode::Auto,
                    Some(true) => HeaderMode::Yes,
                    Some(false) => HeaderMode::No,
                },
                ..CsvOptions::default()
            };
            if let Some(values) = null_values {
                options.null_values.clone_from(values);
            }
            let source: Box<dyn RecordSource> = if let Some(report) = report {
                if options.separator_text.is_some() {
                    return Err(err("`structure` takes a one-character delimiter".into()));
                }
                let rules = match report.structure.as_str() {
                    "auto" => None,
                    file => Some(
                        std::fs::read_to_string(file)
                            .map_err(|e| e.to_string())
                            .and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string()))
                            .map_err(|e| err(format!("`structure` {file}: {e}")))?,
                    ),
                };
                Box::new(
                    StructuredSource::open(
                        path,
                        options,
                        rules,
                        report.header_join.as_deref(),
                        report.skip_total_rows,
                    )
                    .map_err(|e| err(e.message))?,
                )
            } else if let Some(hashes) = expected_sha256 {
                let name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .ok_or_else(|| err("CSV filename is not UTF-8".into()))?;
                let digest = hashes
                    .iter()
                    .find(|(key, _)| key == name)
                    .ok_or_else(|| err("missing expected digest".into()))?;
                let digest = crate::definition::parse_sha256(&digest.1).map_err(err)?;
                let size = expected_bytes
                    .as_ref()
                    .and_then(|sizes| sizes.iter().find(|(key, _)| key == name).map(|(_, n)| *n));
                Box::new(
                    CsvSource::open_verified_window(path, options, *window, digest, size)
                        .map_err(|e| err(e.message))?,
                )
            } else {
                Box::new(
                    CsvSource::open_window(path, options, *window).map_err(|e| err(e.message))?,
                )
            };
            let source: Box<dyn RecordSource> = match refuse_text {
                Some(text) => Box::new(crate::multi::RefusingSource::new(source, text)),
                None => source,
            };
            let source: Box<dyn RecordSource> = match file_row_number {
                Some(column) => {
                    Box::new(crate::multi::NumberedSource::new(source, column).map_err(err)?)
                }
                None => source,
            };
            match file_name_column {
                Some(column) => {
                    Box::new(crate::multi::FileNameSource::new(source, column, path).map_err(err)?)
                }
                None => source,
            }
        }
        StepKind::ExcelInput {
            sheet,
            xlsx_calamine,
            header_row,
            range,
            columns,
            text_columns,
            ..
        } => {
            let number_text = text_columns
                .iter()
                .map(|t| {
                    columns.iter().position(|c| c == t).ok_or_else(|| {
                        err(format!("`text-columns`: `{t}` is not one of `columns`"))
                    })
                })
                .collect::<Result<Vec<_>, _>>()?;
            let range = range
                .as_deref()
                .map(str::parse)
                .transpose()
                .map_err(|e: String| err(format!("`range`: {e}")))?;
            // `*` cannot be a sheet's name: every sheet, one after another.
            let every = sheet.as_deref() == Some("*");
            let options = ExcelOptions {
                range,
                xlsx_calamine: *xlsx_calamine,
                sheet: sheet.clone().filter(|_| !every).map(SheetRef::Name),
                header: match header_row {
                    None => HeaderRow::Auto,
                    Some(0) => HeaderRow::None,
                    Some(n) => HeaderRow::Row(*n),
                },
                number_text,
                ..ExcelOptions::default()
            };
            let source = if every {
                ExcelSource::open_sheets(path, options, &SheetSelection::All, None)
            } else {
                ExcelSource::open(path, options)
            };
            let source: Box<dyn RecordSource> = Box::new(source.map_err(|e| err(e.to_string()))?);
            if columns.is_empty() {
                source
            } else {
                Box::new(crate::multi::NamedSource::new(source, columns).map_err(err)?)
            }
        }
        StepKind::JsonInput {
            format,
            path: at,
            columns,
            explode,
            ..
        } => {
            let format = crate::json::JsonFormat::parse(format.as_deref())
                .map_err(|e| format!("step `{}`: {e}", step.name))?;
            Box::new(
                crate::json::JsonSource::open(path, format, at.as_deref(), columns, explode)
                    .map_err(err)?,
            )
        }
        StepKind::ParquetInput { columns, range, .. } => Box::new(
            crate::parquet::ParquetSource::open_range(path, columns, range.as_ref())
                .map_err(err)?,
        ),
        StepKind::FormatInput(i) => i.format.open(path).map_err(err)?,
        StepKind::XmlInput { r#loop, fields, .. } => {
            Box::new(crate::xml::XmlSource::open(path, r#loop, fields).map_err(err)?)
        }
        _ => unreachable!("checked"),
    })
}

/// Opens a file that an output step wrote, for reading back (`hoppin hop
/// compare`): the same encoding and delimiter, a header row.
pub fn read_output(step: &StepDef, path: &Path) -> Result<Box<dyn RecordSource>, String> {
    if matches!(&step.kind, StepKind::CsvOutput { null_tokens, .. } if !null_tokens.is_empty())
        || matches!(
            &step.kind,
            StepKind::CsvOutput {
                file_column: Some(_),
                ..
            }
        )
        || matches!(&step.kind, StepKind::CsvOutput { line_ending: Some(ending), .. } if ending == "none")
        || matches!(
            &step.kind,
            StepKind::CsvOutput { header: false, .. }
                | StepKind::CsvOutput { footer: true, .. }
                | StepKind::CsvOutput {
                    ending_line: Some(_),
                    ..
                }
        )
    {
        return Err(format!(
            "step `{}`: automatic output comparison requires a CSV header, record terminator and no footer, ending line or per-field null tokens",
            step.name
        ));
    }
    let kind = match &step.kind {
        StepKind::CsvOutput {
            null_token,
            encoding,
            delimiter,
            enclosure,
            header,
            ..
        } => StepKind::CsvInput {
            window: Default::default(),
            report: None,
            missing_columns: None,
            blank_row_columns: None,
            file_row_number: None,
            file_name_column: None,
            refuse_text: None,
            ignore_extra_fields: false,
            exclude_files: None,
            quoted_empty: None,
            min_file_rows: 0,
            expected_files: None,
            expected_sha256: None,
            expected_bytes: None,
            min_modified_unix: None,
            headers: Vec::new(),
            file: String::new(),
            encoding: encoding.clone(),
            delimiter: delimiter.clone().or_else(|| Some(",".into())),
            enclosure: enclosure.clone(),
            null_values: null_token.as_ref().map(|token| vec![token.clone()]),
            header: Some(*header),
        },
        StepKind::ExcelOutput { .. } => StepKind::ExcelInput {
            headers: Vec::new(),
            columns: Vec::new(),
            file: String::new(),
            text_columns: Vec::new(),
            xlsx_calamine: false,
            sheet: None,
            header_row: Some(1),
            range: None,
        },
        StepKind::JsonOutput { format, .. } => StepKind::JsonInput {
            headers: Vec::new(),
            file: String::new(),
            format: format.clone(),
            path: None,
            columns: Vec::new(),
            explode: Default::default(),
        },
        StepKind::ParquetOutput { .. } => StepKind::ParquetInput {
            headers: Vec::new(),
            file: String::new(),
            columns: Vec::new(),
            range: None,
        },
        other => {
            return Err(format!(
                "step `{}`: reading back a {} step is not supported",
                step.name,
                other.type_name()
            ));
        }
    };
    let reader = StepDef {
        name: step.name.clone(),
        kind,
        note: None,
    };
    open_source(&reader, &Endpoint::File(path.to_path_buf()), None)
}

/// The same definition writing to `path` instead (its one file output).
pub fn with_output_file(def: &PipelineDef, path: &Path) -> Result<PipelineDef, String> {
    let mut def = def.clone();
    let outputs: Vec<usize> = (0..def.steps.len())
        .filter(|&i| def.steps[i].kind.is_output())
        .collect();
    let [i] = outputs[..] else {
        return Err(format!(
            "the pipeline has {} outputs; comparing needs exactly one",
            outputs.len()
        ));
    };
    let step = &mut def.steps[i];
    if let StepKind::CsvOutput {
        file_column: Some(_),
        ..
    } = step.kind
    {
        return Err(format!(
            "step `{}`: an output with `file-column` writes several files and cannot be redirected",
            step.name
        ));
    }
    match &mut step.kind {
        StepKind::CsvOutput { file, .. }
        | StepKind::ExcelOutput { file }
        | StepKind::JsonOutput { file, .. }
        | StepKind::JsonGroupFile { file, .. }
        | StepKind::JsonBlockFile { file, .. }
        | StepKind::XmlOutput { file, .. }
        | StepKind::ParquetOutput { file, .. } => {
            *file = path.to_string_lossy().into_owned();
            Ok(def)
        }
        StepKind::FormatOutput(o) => {
            o.file = path.to_string_lossy().into_owned();
            Ok(def)
        }
        other => Err(format!(
            "the output step (`{}`) is {}; only file outputs can be redirected",
            step.name,
            other.type_name()
        )),
    }
}
