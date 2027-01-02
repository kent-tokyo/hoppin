//! `${NAME}` substitution in every setting of every step.

use super::*;

/// Parameter values: `--param`, then the environment, then the default in
/// the file. A default may use other values, such as
/// `DWH_URL = "postgres://etl:${DWH_PASSWORD}@${DWH_HOST}/dwh"`.
pub(super) struct Values<'a> {
    pub(super) def: &'a PipelineDef,
    pub(super) opts: &'a RunOptions,
    /// Names used inside defaults that have no value.
    pub(super) missing: std::cell::RefCell<Vec<String>>,
    pub(super) started_utc: String,
}

/// Every `${NAME}` the definition's steps and parameter defaults use.
pub(crate) fn referenced(def: &PipelineDef) -> Vec<String> {
    let names = std::cell::RefCell::new(Vec::<String>::new());
    let note = |n: &str| {
        let mut v = names.borrow_mut();
        if !v.iter().any(|x| x == n) {
            v.push(n.to_string());
        }
        None
    };
    let mut scan = |t: &str| {
        let _ = substitute(t, &note);
        t.to_string()
    };
    for s in &def.steps {
        let _ = map_text(&s.kind, &mut scan);
    }
    for (_, v) in def.parameters.iter().chain(&def.functions) {
        scan(v);
    }
    for file in &def.function_files {
        scan(file);
    }
    names.into_inner()
}

impl Values<'_> {
    pub(super) fn get(&self, name: &str, depth: usize) -> Option<String> {
        if name == "HOPPIN_RUN_STARTED_UTC" {
            return Some(self.started_utc.clone());
        }
        if let Some((v, _)) = self.opts.given(name) {
            return Some(v);
        }
        let default = self
            .def
            .parameters
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.clone())?;
        if depth >= 8 {
            return Some(default);
        }
        Some(
            substitute(&default, &|n| self.get(n, depth + 1)).unwrap_or_else(|m| {
                let mut missing = self.missing.borrow_mut();
                for n in m {
                    if !missing.contains(&n) {
                        missing.push(n);
                    }
                }
                default
            }),
        )
    }
}

pub(super) fn explode_with(
    e: &crate::json::Explode,
    f: &mut impl FnMut(&str) -> String,
) -> crate::json::Explode {
    crate::json::Explode {
        paths: e.paths.iter().map(|p| f(p)).collect(),
        index: e.index.iter().map(|p| f(p)).collect(),
        keep_empty: e.keep_empty,
    }
}

pub(super) fn map_pairs(
    v: &[(String, String)],
    f: &mut impl FnMut(&str) -> String,
) -> Vec<(String, String)> {
    v.iter().map(|(k, v)| (k.clone(), f(v))).collect()
}

pub(super) fn map_text(k: &StepKind, f: &mut impl FnMut(&str) -> String) -> StepKind {
    let o = |v: &Option<String>, f: &mut dyn FnMut(&str) -> String| v.as_deref().map(f);
    match k {
        StepKind::CsvInput {
            file,
            encoding,
            delimiter,
            enclosure,
            null_values,
            missing_columns,
            blank_row_columns,
            file_row_number,
            file_name_column,
            refuse_text,
            ignore_extra_fields,
            exclude_files,
            quoted_empty,
            min_file_rows,
            expected_files,
            expected_sha256,
            expected_bytes,
            min_modified_unix,
            header,
            window,
            headers,
            report,
        } => StepKind::CsvInput {
            report: report.as_ref().map(|r| {
                Box::new(crate::definition::ReportLayout {
                    structure: f(&r.structure),
                    header_join: r.header_join.clone(),
                    skip_total_rows: r.skip_total_rows,
                })
            }),
            window: *window,
            blank_row_columns: *blank_row_columns,
            file_row_number: file_row_number.clone(),
            file_name_column: file_name_column.clone(),
            refuse_text: refuse_text.clone(),
            ignore_extra_fields: *ignore_extra_fields,
            exclude_files: exclude_files.clone(),
            quoted_empty: quoted_empty.clone(),
            file: f(file),
            encoding: o(encoding, f),
            delimiter: o(delimiter, f),
            enclosure: o(enclosure, f),
            null_values: null_values.clone(),
            missing_columns: missing_columns.clone(),
            min_file_rows: *min_file_rows,
            min_modified_unix: o(min_modified_unix, f),
            expected_sha256: expected_sha256.as_ref().map(|items| {
                items
                    .iter()
                    .map(|(name, digest)| (f(name), f(digest)))
                    .collect()
            }),
            expected_bytes: expected_bytes.as_ref().map(|items| {
                items
                    .iter()
                    .map(|(name, count)| (f(name), *count))
                    .collect()
            }),
            expected_files: expected_files.as_ref().map(|items| {
                items
                    .iter()
                    .map(|(name, count)| (f(name), *count))
                    .collect()
            }),
            header: *header,
            headers: map_pairs(headers, f),
        },
        StepKind::ExcelInput {
            file,
            xlsx_calamine,
            sheet,
            header_row,
            range,
            headers,
            columns,
            text_columns,
        } => StepKind::ExcelInput {
            columns: columns.clone(),
            text_columns: text_columns.clone(),
            file: f(file),
            xlsx_calamine: *xlsx_calamine,
            sheet: o(sheet, f),
            header_row: *header_row,
            range: o(range, f),
            headers: map_pairs(headers, f),
        },
        StepKind::CsvOutput {
            file,
            header,
            footer,
            line_ending,
            ending_line,
            enclosure,
            trim_columns,
            null_tokens,
            hop_compat,
            hop_enclosure_fix_disabled,
            header_when_empty,
            validate_csv,
            quote_all,
            min_rows,
            null_token,
            encoding,
            delimiter,
            file_column,
        } => StepKind::CsvOutput {
            file: f(file),
            file_column: file_column.clone(),
            header: *header,
            footer: *footer,
            line_ending: line_ending.clone(),
            ending_line: o(ending_line, f),
            enclosure: o(enclosure, f),
            trim_columns: trim_columns.clone(),
            null_tokens: null_tokens.clone(),
            hop_compat: *hop_compat,
            hop_enclosure_fix_disabled: *hop_enclosure_fix_disabled,
            header_when_empty: *header_when_empty,
            validate_csv: *validate_csv,
            quote_all: *quote_all,
            min_rows: *min_rows,
            null_token: null_token.clone(),
            encoding: o(encoding, f),
            delimiter: o(delimiter, f),
        },
        StepKind::ExcelOutput { file } => StepKind::ExcelOutput { file: f(file) },
        StepKind::JsonInput {
            file,
            format,
            path,
            columns,
            explode,
            headers,
        } => StepKind::JsonInput {
            file: f(file),
            format: o(format, f),
            path: o(path, f),
            columns: columns.iter().map(|c| f(c)).collect(),
            explode: explode_with(explode, f),
            headers: map_pairs(headers, f),
        },
        StepKind::JsonOutput { file, format } => StepKind::JsonOutput {
            file: f(file),
            format: o(format, f),
        },
        StepKind::JsonBlockFile {
            file,
            options,
            create_empty,
        } => StepKind::JsonBlockFile {
            file: f(file),
            options: options.clone(),
            create_empty: *create_empty,
        },
        StepKind::JsonGroupFile {
            file,
            config,
            key_elements,
            newline,
            create_empty,
        } => StepKind::JsonGroupFile {
            file: f(file),
            config: Box::new(crate::json_group::JsonGroupConfig {
                output: f(&config.output),
                keys: config.keys.iter().map(|key| f(key)).collect(),
                fields: config
                    .fields
                    .iter()
                    .map(|field| crate::json_group::JsonField {
                        column: f(&field.column),
                        element: f(&field.element),
                        ..field.clone()
                    })
                    .collect(),
                block: f(&config.block),
                size: config.size.as_deref().map(&mut *f),
                ..config.as_ref().clone()
            }),
            key_elements: key_elements.iter().map(|key| f(key)).collect(),
            newline: *newline,
            create_empty: *create_empty,
        },
        StepKind::XmlOutput {
            file,
            template,
            compact,
            empty_elements,
        } => StepKind::XmlOutput {
            file: f(file),
            template: f(template),
            compact: *compact,
            empty_elements: *empty_elements,
        },
        StepKind::XmlInput {
            file,
            r#loop,
            fields,
            headers,
        } => StepKind::XmlInput {
            file: f(file),
            r#loop: f(r#loop),
            fields: fields.iter().map(|(a, b)| (a.clone(), f(b))).collect(),
            headers: map_pairs(headers, f),
        },
        StepKind::ParquetInput {
            file,
            columns,
            headers,
            range,
        } => StepKind::ParquetInput {
            file: f(file),
            columns: columns.iter().map(|c| f(c)).collect(),
            headers: map_pairs(headers, f),
            range: range.as_ref().map(|r| crate::parquet::ParquetRange {
                column: f(&r.column),
                from: r.from.as_deref().map(&mut *f),
                to: r.to.as_deref().map(&mut *f),
            }),
        },
        StepKind::FormatInput(i) => {
            let mut i = i.clone();
            i.file = f(&i.file);
            i.headers = map_pairs(&i.headers, f);
            match &mut i.format {
                crate::formats::InputFormat::FixedWidth(r) => {
                    r.encoding = o(&r.encoding, f);
                    r.starts_with = o(&r.starts_with, f);
                    r.copybook = o(&r.copybook, f);
                    r.record = o(&r.record, f);
                }
                crate::formats::InputFormat::GeoJson(r) => {
                    r.columns = r.columns.iter().map(|c| f(c)).collect();
                }
                crate::formats::InputFormat::GeoPackage(r) => {
                    r.table = o(&r.table, f);
                    r.columns = r.columns.iter().map(|c| f(c)).collect();
                }
                crate::formats::InputFormat::Ltsv(r) => {
                    r.encoding = o(&r.encoding, f);
                    r.columns = r.columns.iter().map(|c| f(c)).collect();
                }
                crate::formats::InputFormat::Dbf(r) => {
                    r.encoding = o(&r.encoding, f);
                    r.columns = r.columns.iter().map(|c| f(c)).collect();
                }
                crate::formats::InputFormat::Avro { columns } => {
                    *columns = columns.iter().map(|c| f(c)).collect();
                }
                crate::formats::InputFormat::Access(r) => {
                    r.table = f(&r.table);
                    r.columns = r.columns.iter().map(|c| f(c)).collect();
                    r.password = o(&r.password, f);
                }
                crate::formats::InputFormat::Arrow { columns } => {
                    *columns = columns.iter().map(|c| f(c)).collect();
                }
                crate::formats::InputFormat::Regex(r) => {
                    r.pattern = f(&r.pattern);
                    r.encoding = o(&r.encoding, f);
                }
                crate::formats::InputFormat::Spss(crate::formats::spss::ReadOptions {
                    columns,
                    encoding,
                })
                | crate::formats::InputFormat::Stata(crate::formats::stata::ReadOptions {
                    columns,
                    encoding,
                })
                | crate::formats::InputFormat::Shapefile(
                    crate::formats::shapefile::ReadOptions { columns, encoding },
                ) => {
                    *columns = columns.iter().map(|c| f(c)).collect();
                    *encoding = o(encoding, f);
                }
                crate::formats::InputFormat::Sas(r) => {
                    r.columns = r.columns.iter().map(|c| f(c)).collect();
                    r.encoding = o(&r.encoding, f);
                }
            }
            StepKind::FormatInput(i)
        }
        StepKind::FormatOutput(out) => {
            let mut out = out.clone();
            out.file = f(&out.file);
            match &mut out.format {
                crate::formats::OutputFormat::Ltsv(w) => w.encoding = o(&w.encoding, f),
                crate::formats::OutputFormat::Dbf(w) => w.encoding = o(&w.encoding, f),
                crate::formats::OutputFormat::Ods(w) => w.sheet = o(&w.sheet, f),
                crate::formats::OutputFormat::FixedWidth(w) => w.encoding = o(&w.encoding, f),
                crate::formats::OutputFormat::Avro { compression }
                | crate::formats::OutputFormat::Arrow { compression } => {
                    *compression = o(compression, f)
                }
            }
            StepKind::FormatOutput(out)
        }
        StepKind::ParquetOutput {
            file,
            compression,
            rows_per_file,
        } => StepKind::ParquetOutput {
            file: f(file),
            compression: o(compression, f),
            rows_per_file: *rows_per_file,
        },
        StepKind::RestInput {
            url,
            method,
            headers,
            body,
            path,
            columns,
            explode,
            next,
            cursor_param,
            page_param,
            page_start,
            max_pages,
        } => StepKind::RestInput {
            url: f(url),
            method: o(method, f),
            headers: headers.iter().map(|(k, v)| (k.clone(), f(v))).collect(),
            body: o(body, f),
            path: o(path, f),
            columns: columns.iter().map(|c| f(c)).collect(),
            explode: explode_with(explode, f),
            next: o(next, f),
            cursor_param: o(cursor_param, f),
            page_param: o(page_param, f),
            page_start: *page_start,
            max_pages: *max_pages,
        },
        StepKind::DbInput {
            url,
            query,
            table,
            incremental,
            incremental_key,
            lookback,
            nulls_every_run,
        } => StepKind::DbInput {
            url: f(url),
            query: o(query, f),
            table: o(table, f),
            incremental: o(incremental, f),
            incremental_key: incremental_key.iter().map(|c| f(c)).collect(),
            lookback: o(lookback, f),
            nulls_every_run: *nulls_every_run,
        },
        StepKind::DbSync {
            url,
            table,
            keys,
            update,
            flag,
            insert_when,
            update_when,
            delete_when,
        } => StepKind::DbSync {
            url: f(url),
            table: f(table),
            keys: keys.clone(),
            update: update.clone(),
            flag: flag.clone(),
            insert_when: f(insert_when),
            update_when: f(update_when),
            delete_when: f(delete_when),
        },
        StepKind::DbOutput {
            sum_columns,
            url,
            table,
            truncate,
            min_rows,
            work_table,
            mode,
            keys,
            update,
            replace_by,
            stage,
            stage_url,
        } => StepKind::DbOutput {
            sum_columns: sum_columns.iter().map(|v| f(v)).collect(),
            url: f(url),
            table: f(table),
            truncate: *truncate,
            min_rows: *min_rows,
            work_table: work_table.as_ref().map(|s| f(s)),
            mode: *mode,
            keys: keys.iter().map(|c| f(c)).collect(),
            update: update.iter().map(|c| f(c)).collect(),
            replace_by: replace_by.iter().map(|c| f(c)).collect(),
            stage: stage.as_ref().map(|s| f(s)),
            stage_url: stage_url.as_ref().map(|s| f(s)),
        },
        StepKind::Select {
            columns,
            keep_unspecified,
        } => StepKind::Select {
            keep_unspecified: *keep_unspecified,
            columns: columns.iter().map(|c| f(c)).collect(),
        },
        StepKind::Remove { columns } => StepKind::Remove {
            columns: columns.iter().map(|c| f(c)).collect(),
        },
        StepKind::CopyField { from, to } => StepKind::CopyField {
            from: f(from),
            to: f(to),
        },
        StepKind::SetConstant {
            column,
            value,
            resolve,
        } => StepKind::SetConstant {
            column: f(column),
            value: if *resolve { o(value, f) } else { value.clone() },
            resolve: *resolve,
        },
        StepKind::Rename { columns } => StepKind::Rename {
            columns: columns.iter().map(|(a, b)| (f(a), f(b))).collect(),
        },
        StepKind::Constant { columns } => StepKind::Constant {
            columns: columns.iter().map(|(a, b)| (f(a), f(b))).collect(),
        },
        StepKind::Cast { columns } => StepKind::Cast {
            columns: columns.iter().map(|(a, t)| (f(a), *t)).collect(),
        },
        StepKind::Filter { condition } => StepKind::Filter {
            condition: f(condition),
        },
        StepKind::HopRowStatus {
            cases,
            otherwise,
            string_fields,
        } => StepKind::HopRowStatus {
            cases: cases
                .iter()
                .map(|(condition, status)| (f(condition), status.clone()))
                .collect(),
            otherwise: otherwise.clone(),
            string_fields: string_fields.clone(),
        },
        StepKind::HopYearGuard {
            field,
            year,
            footer_values,
        } => StepKind::HopYearGuard {
            field: field.clone(),
            year: f(year),
            footer_values: footer_values.clone(),
        },
        StepKind::Calc { columns } => StepKind::Calc {
            columns: columns.iter().map(|(a, b)| (f(a), f(b))).collect(),
        },
        StepKind::Map {
            column,
            to,
            values,
            default,
        } => StepKind::Map {
            column: f(column),
            to: o(to, f),
            values: values.iter().map(|(a, b)| (f(a), f(b))).collect(),
            default: o(default, f),
        },
        StepKind::IfNull { columns, all } => StepKind::IfNull {
            columns: columns.iter().map(|(a, b)| (f(a), f(b))).collect(),
            all: o(all, f),
        },
        StepKind::Sort { columns, memory } => StepKind::Sort {
            columns: columns.iter().map(|c| f(c)).collect(),
            memory: o(memory, f),
        },
        StepKind::GroupBy {
            group,
            aggregates,
            memory,
            ignore_field,
        } => StepKind::GroupBy {
            group: group.iter().map(|c| f(c)).collect(),
            aggregates: aggregates.iter().map(|(a, b)| (f(a), f(b))).collect(),
            memory: o(memory, f),
            ignore_field: o(ignore_field, f),
        },
        StepKind::GroupByAll {
            group,
            aggregates,
            memory,
            line_number,
            ignore_field,
        } => StepKind::GroupByAll {
            group: group.iter().map(|c| f(c)).collect(),
            aggregates: aggregates.iter().map(|(a, b)| (f(a), f(b))).collect(),
            memory: o(memory, f),
            line_number: o(line_number, f),
            ignore_field: o(ignore_field, f),
        },
        StepKind::Unique { columns } => StepKind::Unique {
            columns: columns.iter().map(|c| f(c)).collect(),
        },
        StepKind::UniqueConsecutive {
            columns,
            count,
            ignore_case,
        } => StepKind::UniqueConsecutive {
            columns: columns.iter().map(|c| f(c)).collect(),
            count: o(count, f),
            ignore_case: ignore_case.iter().map(|c| f(c)).collect(),
        },
        StepKind::Join {
            left,
            right,
            keys,
            right_keys,
            how,
            memory,
        } => StepKind::Join {
            left: f(left),
            right: f(right),
            keys: keys.iter().map(|c| f(c)).collect(),
            right_keys: right_keys.iter().map(|c| f(c)).collect(),
            how: f(how),
            memory: o(memory, f),
        },
        StepKind::ReferenceInput(c) => {
            let mut c = (*c).clone();
            c.file = f(&c.file);
            c.reference = f(&c.reference);
            c.version = f(&c.version);
            c.sha256 = f(&c.sha256);
            StepKind::ReferenceInput(c)
        }
        StepKind::ReferenceOutput(c) => {
            let mut c = (*c).clone();
            c.file = f(&c.file);
            c.reference = f(&c.reference);
            c.version = f(&c.version);
            StepKind::ReferenceOutput(c)
        }
        StepKind::Reliability(c) => StepKind::Reliability(Box::new(c.substitute(f))),
        StepKind::Lookup {
            from,
            keys,
            values,
            defaults,
            first,
            options,
            memory,
        } => StepKind::Lookup {
            options: options.substitute(f),
            first: *first,
            from: f(from),
            keys: keys.iter().map(|(a, b)| (f(a), f(b))).collect(),
            values: values.iter().map(|(a, b)| (f(a), f(b))).collect(),
            defaults: defaults.iter().map(|(a, b)| (f(a), f(b))).collect(),
            memory: o(memory, f),
        },
        StepKind::Switch {
            column,
            cases,
            default,
            contains,
        } => StepKind::Switch {
            column: f(column),
            cases: cases.iter().map(|(a, b)| (f(a), f(b))).collect(),
            default: o(default, f),
            contains: *contains,
        },
        StepKind::Sql(s) => StepKind::Sql(Box::new(crate::sql_step::SqlOptions {
            sql: f(&s.sql),
            with: o(&s.with, f),
            memory: o(&s.memory, f),
            functions: s.functions.clone(),
        })),
        StepKind::Append { head, tail, memory } => StepKind::Append {
            head: f(head),
            tail: f(tail),
            memory: o(memory, f),
        },
        StepKind::DbLookup {
            url,
            table,
            query,
            keys,
            values,
            defaults,
            memory,
        } => StepKind::DbLookup {
            url: f(url),
            table: o(table, f),
            query: o(query, f),
            keys: keys.iter().map(|(a, b)| (f(a), f(b))).collect(),
            values: values.iter().map(|(a, b)| (f(a), f(b))).collect(),
            defaults: defaults.iter().map(|(a, b)| (f(a), f(b))).collect(),
            memory: o(memory, f),
        },
        StepKind::Split {
            column,
            separator,
            regex,
            into,
            keep,
            append,
        } => StepKind::Split {
            column: f(column),
            separator: f(separator),
            regex: *regex,
            into: into.iter().map(|c| f(c)).collect(),
            keep: *keep,
            append: *append,
        },
        StepKind::Flatten { column, into } => StepKind::Flatten {
            column: f(column),
            into: into.iter().map(|c| f(c)).collect(),
        },
        StepKind::JsonExplode {
            column,
            path,
            fields,
            number,
            keep_empty,
            keep,
        } => StepKind::JsonExplode {
            column: f(column),
            path: o(path, f),
            fields: fields.iter().map(|(a, b)| (a.clone(), f(b))).collect(),
            number: o(number, f),
            keep_empty: *keep_empty,
            keep: *keep,
        },
        StepKind::XmlExplode {
            column,
            r#loop,
            fields,
            from_file,
        } => StepKind::XmlExplode {
            column: f(column),
            r#loop: f(r#loop),
            fields: fields.iter().map(|(a, b)| (a.clone(), f(b))).collect(),
            from_file: *from_file,
        },
        StepKind::YamlFields { column, fields } => StepKind::YamlFields {
            column: f(column),
            fields: fields
                .iter()
                .map(|(name, path)| (name.clone(), f(path)))
                .collect(),
        },
        StepKind::DetectLastRow { column } => StepKind::DetectLastRow {
            column: o(column, f),
        },
        StepKind::FileExists {
            column,
            result,
            file_type,
        } => StepKind::FileExists {
            column: f(column),
            result: f(result),
            file_type: o(file_type, f),
        },
        StepKind::CloneRows {
            count,
            count_column,
            flag,
            number,
        } => StepKind::CloneRows {
            count: *count,
            count_column: o(count_column, f),
            flag: o(flag, f),
            number: o(number, f),
        },
        StepKind::SplitRows {
            column,
            separator,
            regex,
            to,
            number,
            enclosure,
        } => StepKind::SplitRows {
            column: f(column),
            separator: f(separator),
            regex: *regex,
            to: o(to, f),
            number: o(number, f),
            enclosure: enclosure.clone(),
        },
        StepKind::HopFieldSplit {
            column,
            separator,
            enclosure,
            escape,
            into,
            keep,
        } => StepKind::HopFieldSplit {
            column: f(column),
            separator: f(separator),
            enclosure: f(enclosure),
            escape: o(escape, f),
            into: into.iter().map(|v| f(v)).collect(),
            keep: *keep,
        },
        StepKind::CsvFields { columns, header } => StepKind::CsvFields {
            columns: columns.iter().map(|v| f(v)).collect(),
            header: *header,
        },
        // A script keeps its `${...}` as written.
        StepKind::JavaScript(config) => StepKind::JavaScript(config.clone()),
        StepKind::JsonGroup(config) => {
            StepKind::JsonGroup(Box::new(crate::json_group::JsonGroupConfig {
                output: f(&config.output),
                keys: config.keys.iter().map(|key| f(key)).collect(),
                fields: config
                    .fields
                    .iter()
                    .map(|field| crate::json_group::JsonField {
                        column: f(&field.column),
                        element: f(&field.element),
                        ..field.clone()
                    })
                    .collect(),
                block: f(&config.block),
                size: config.size.as_deref().map(&mut *f),
                ..config.as_ref().clone()
            }))
        }
        StepKind::Mask(columns) => StepKind::Mask(Box::new(
            columns
                .iter()
                .map(|c| crate::mask::MaskColumn {
                    column: f(&c.column),
                    pattern: c.pattern.as_deref().map(&mut *f),
                    prefix: f(&c.prefix),
                    suffix: f(&c.suffix),
                    ..c.clone()
                })
                .collect(),
        )),
        StepKind::Sequence {
            column,
            start,
            increment,
            max,
            reset,
        } => StepKind::Sequence {
            column: f(column),
            start: *start,
            increment: *increment,
            max: *max,
            reset: reset.iter().map(|c| f(c)).collect(),
        },
        StepKind::Pivot {
            key,
            group,
            columns,
            memory,
        } => StepKind::Pivot {
            key: f(key),
            group: group.iter().map(|c| f(c)).collect(),
            columns: columns
                .iter()
                .map(|c| crate::definition::PivotColumn {
                    name: f(&c.name),
                    key: f(&c.key),
                    value: f(&c.value),
                    aggregate: f(&c.aggregate),
                })
                .collect(),
            memory: o(memory, f),
        },
        StepKind::HopPivot {
            key,
            group,
            columns,
            memory,
        } => StepKind::HopPivot {
            key: f(key),
            group: group.iter().map(|c| f(c)).collect(),
            columns: columns
                .iter()
                .map(|c| crate::definition::PivotColumn {
                    name: f(&c.name),
                    key: f(&c.key),
                    value: f(&c.value),
                    aggregate: f(&c.aggregate),
                })
                .collect(),
            memory: o(memory, f),
        },
        StepKind::Diff {
            reference,
            compare,
            keys,
            values,
            flag,
            changes,
            keep,
            align,
            memory,
        } => StepKind::Diff {
            reference: f(reference),
            compare: f(compare),
            keys: keys.iter().map(|c| f(c)).collect(),
            values: values.iter().map(|c| f(c)).collect(),
            flag: f(flag),
            changes: o(changes, f),
            keep: keep.iter().map(|(a, b)| (f(a), f(b))).collect(),
            align: *align,
            memory: o(memory, f),
        },
        StepKind::Dimension(d) => {
            let mut p = |v: &[(String, String)]| -> Vec<(String, String)> {
                v.iter().map(|(a, b)| (f(a), f(b))).collect()
            };
            let (keys, fields, update, update_all) =
                (p(&d.keys), p(&d.fields), p(&d.update), p(&d.update_all));
            StepKind::Dimension(Box::new(crate::dimension::DimensionSpec {
                url: f(&d.url),
                table: f(&d.table),
                keys,
                fields,
                update,
                update_all,
                key: f(&d.key),
                new_key: d.new_key.clone(),
                output: o(&d.output, f),
                version: o(&d.version, f),
                valid_from: f(&d.valid_from),
                valid_to: f(&d.valid_to),
                date: o(&d.date, f),
                start: f(&d.start),
                end: f(&d.end),
                trim: d.trim,
            }))
        }
        StepKind::Window { group, columns } => StepKind::Window {
            group: group.iter().map(|c| f(c)).collect(),
            columns: columns.iter().map(|(a, b)| (f(a), f(b))).collect(),
        },
        StepKind::KafkaInput(k) => {
            StepKind::KafkaInput(Box::new(crate::kafka::KafkaInputOptions {
                servers: f(&k.servers),
                topic: f(&k.topic),
                ..(**k).clone()
            }))
        }
        StepKind::KafkaOutput(k) => {
            StepKind::KafkaOutput(Box::new(crate::kafka::KafkaOutputOptions {
                servers: f(&k.servers),
                topic: f(&k.topic),
                ..(**k).clone()
            }))
        }
        StepKind::LdapInput(l) => StepKind::LdapInput(Box::new(crate::ldap::LdapInputOptions {
            url: f(&l.url),
            user: f(&l.user),
            password: f(&l.password),
            base: f(&l.base),
            filter: f(&l.filter),
            ..(**l).clone()
        })),
        StepKind::LdapOutput(l) => StepKind::LdapOutput(Box::new(crate::ldap::LdapOutputOptions {
            url: f(&l.url),
            user: f(&l.user),
            password: f(&l.password),
            ..(**l).clone()
        })),
        StepKind::Neo4jCsv(o) => StepKind::Neo4jCsv(Box::new(crate::neo4j_csv::Neo4jCsvOptions {
            folder: f(&o.folder),
            prefix: f(&o.prefix),
            ..(**o).clone()
        })),
        StepKind::MongoInput(m) => {
            StepKind::MongoInput(Box::new(crate::mongo::MongoInputOptions {
                target: mongo_target(&m.target, f),
                query: f(&m.query),
                projection: f(&m.projection),
                ..(**m).clone()
            }))
        }
        StepKind::MongoOutput(m) => {
            StepKind::MongoOutput(Box::new(crate::mongo::MongoOutputOptions {
                target: mongo_target(&m.target, f),
                ..(**m).clone()
            }))
        }
        StepKind::ClickHouseInput(c) => {
            StepKind::ClickHouseInput(Box::new(crate::clickhouse::ClickHouseOptions {
                url: f(&c.url),
                query: c.query.as_deref().map(&mut *f),
                table: c.table.as_deref().map(&mut *f),
            }))
        }
        StepKind::ClickHouseOutput(c) => {
            StepKind::ClickHouseOutput(Box::new(crate::clickhouse::ClickHouseOptions {
                url: f(&c.url),
                query: None,
                table: c.table.as_deref().map(&mut *f),
            }))
        }
        StepKind::FirebirdInput(c) => {
            StepKind::FirebirdInput(Box::new(crate::firebird::FirebirdOptions {
                url: f(&c.url),
                query: c.query.as_deref().map(&mut *f),
                table: c.table.as_deref().map(&mut *f),
            }))
        }
        StepKind::FirebirdOutput(c) => {
            StepKind::FirebirdOutput(Box::new(crate::firebird::FirebirdOptions {
                url: f(&c.url),
                query: None,
                table: c.table.as_deref().map(&mut *f),
            }))
        }
        StepKind::CassandraInput(c) => {
            StepKind::CassandraInput(Box::new(crate::cassandra::CassandraOptions {
                url: f(&c.url),
                query: c.query.as_deref().map(&mut *f),
                table: c.table.as_deref().map(&mut *f),
            }))
        }
        StepKind::CassandraOutput(c) => {
            StepKind::CassandraOutput(Box::new(crate::cassandra::CassandraOptions {
                url: f(&c.url),
                query: None,
                table: c.table.as_deref().map(&mut *f),
            }))
        }
        StepKind::DynamoInput(c) => {
            StepKind::DynamoInput(Box::new(crate::dynamodb::DynamoOptions {
                url: f(&c.url),
                table: c.table.as_deref().map(&mut *f),
            }))
        }
        StepKind::DynamoOutput(c) => {
            StepKind::DynamoOutput(Box::new(crate::dynamodb::DynamoOptions {
                url: f(&c.url),
                table: c.table.as_deref().map(&mut *f),
            }))
        }
        StepKind::ElasticInput(e) | StepKind::ElasticOutput(e) => {
            let options = Box::new(crate::elasticsearch::ElasticOptions {
                url: f(&e.url),
                index: f(&e.index),
                query: e.query.as_deref().map(&mut *f),
                columns: e.columns.iter().map(|c| f(c)).collect(),
                id_column: e.id_column.as_deref().map(&mut *f),
            });
            if matches!(k, StepKind::ElasticInput(_)) {
                StepKind::ElasticInput(options)
            } else {
                StepKind::ElasticOutput(options)
            }
        }
        StepKind::TrinoInput(t) => StepKind::TrinoInput(Box::new(crate::trino::TrinoOptions {
            url: f(&t.url),
            query: t.query.as_deref().map(&mut *f),
            table: t.table.as_deref().map(&mut *f),
        })),
        StepKind::MongoDelete(m) => {
            StepKind::MongoDelete(Box::new(crate::mongo::MongoDeleteOptions {
                target: mongo_target(&m.target, f),
                query: f(&m.query),
                ..(**m).clone()
            }))
        }
        StepKind::Cypher(c) => StepKind::Cypher(Box::new(crate::neo4j::CypherOptions {
            url: f(&c.url),
            query: f(&c.query),
            ..(**c).clone()
        })),
        StepKind::DbQuery(d) => StepKind::DbQuery(Box::new(crate::db_query::DbQueryOptions {
            url: f(&d.url),
            copy_expected_rows: o(&d.copy_expected_rows, f),
            query: if d.literal_sql {
                d.query.clone()
            } else {
                f(&d.query)
            },
            ..(**d).clone()
        })),
        StepKind::IfNullType { values } => StepKind::IfNullType {
            values: values.iter().map(|(k, v)| (k.clone(), f(v))).collect(),
        },
        StepKind::Repeat { group, columns } => StepKind::Repeat {
            group: group.iter().map(|c| f(c)).collect(),
            columns: columns
                .iter()
                .map(|c| crate::repeat::RepeatColumn {
                    to: f(&c.to),
                    from: f(&c.from),
                    take: match &c.take {
                        crate::repeat::Take::When(w) => crate::repeat::Take::When(f(w)),
                        crate::repeat::Take::HopWhen { indicator, value } => {
                            crate::repeat::Take::HopWhen {
                                indicator: f(indicator),
                                value: value.clone(),
                            }
                        }
                        t => t.clone(),
                    },
                })
                .collect(),
        },
        StepKind::Unpivot { key, columns } => StepKind::Unpivot {
            key: f(key),
            columns: columns.iter().map(|(a, b, c)| (f(a), f(b), f(c))).collect(),
        },
        StepKind::Validate { rules, all } => StepKind::Validate {
            rules: rules
                .iter()
                .map(|r| crate::validate::Rule {
                    column: f(&r.column),
                    min: o(&r.min, f),
                    max: o(&r.max, f),
                    pattern: o(&r.pattern, f),
                    not_pattern: o(&r.not_pattern, f),
                    not_starts_with: o(&r.not_starts_with, f),
                    not_ends_with: o(&r.not_ends_with, f),
                    message: o(&r.message, f),
                    allowed: r.allowed.iter().map(|a| f(a)).collect(),
                    ..r.clone()
                })
                .collect(),
            all: *all,
        },
        StepKind::Pass => StepKind::Pass,
        StepKind::Delay { millis } => StepKind::Delay { millis: *millis },
        StepKind::DynamicDelay {
            amount,
            scale,
            timeout_field,
            scale_field,
        } => StepKind::DynamicDelay {
            amount: *amount,
            scale: *scale,
            timeout_field: timeout_field.as_ref().map(|s| f(s)),
            scale_field: scale_field.as_ref().map(|s| f(s)),
        },
        StepKind::DetectEmpty => StepKind::DetectEmpty,
        StepKind::ToResult => StepKind::ToResult,
        StepKind::FromResult { columns } => StepKind::FromResult {
            columns: columns.clone(),
        },
        StepKind::SetVariables { columns, defaults } => StepKind::SetVariables {
            columns: columns.clone(),
            defaults: defaults.iter().map(|(k, v)| (k.clone(), f(v))).collect(),
        },
        StepKind::SftpUpload(u) => {
            StepKind::SftpUpload(Box::new(crate::sftp_upload::SftpUploadOptions {
                host: f(&u.host),
                port: f(&u.port),
                user: f(&u.user),
                password: u.password.as_deref().map(&mut *f),
                ..(**u).clone()
            }))
        }
        StepKind::ParquetRead {
            file_column,
            columns,
            base_dir,
        } => StepKind::ParquetRead {
            file_column: file_column.clone(),
            columns: columns.clone(),
            base_dir: base_dir.clone(),
        },
        StepKind::RunEach(r) => StepKind::RunEach(Box::new(crate::run_each::RunEachOptions {
            file: f(&r.file),
            values: r.values.iter().map(|(a, b)| (a.clone(), f(b))).collect(),
            ..(**r).clone()
        })),
        StepKind::Http(h) => {
            let url = h.url.as_deref().map(&mut *f);
            let method = h.method.as_deref().map(&mut *f);
            let content_type = h.content_type.as_deref().map(&mut *f);
            let headers = h.headers.iter().map(|(a, b)| (a.clone(), f(b))).collect();
            StepKind::Http(Box::new(crate::http::HttpOptions {
                url,
                url_column: h.url_column.clone(),
                method,
                method_column: h.method_column.clone(),
                headers,
                header_columns: h.header_columns.clone(),
                form_columns: h.form_columns.clone(),
                params: h.params.clone(),
                body_column: h.body_column.clone(),
                content_type,
                result: h.result.clone(),
                status: h.status.clone(),
                time: h.time.clone(),
                response_headers: h.response_headers.clone(),
                ..(**h).clone()
            }))
        }
        StepKind::PropertiesInput { file, required } => StepKind::PropertiesInput {
            file: f(file),
            required: *required,
        },
        StepKind::FileList {
            folder,
            pattern,
            regex,
            exclude_regex,
            subfolders,
            types,
            fail_if_none,
            content,
            hop_columns,
        } => StepKind::FileList {
            folder: f(folder),
            pattern: f(pattern),
            regex: o(regex, f),
            exclude_regex: o(exclude_regex, f),
            subfolders: *subfolders,
            types: *types,
            fail_if_none: *fail_if_none,
            content: *content,
            hop_columns: *hop_columns,
        },
        StepKind::DataGrid {
            columns,
            rows,
            repeat,
        } => StepKind::DataGrid {
            columns: columns.clone(),
            rows: rows
                .iter()
                .map(|r| r.iter().map(|v| f(v)).collect())
                .collect(),
            repeat: *repeat,
        },
        StepKind::Abort { threshold, message } => StepKind::Abort {
            threshold: *threshold,
            message: o(message, f),
        },
        StepKind::Log {
            columns,
            limit,
            message,
        } => StepKind::Log {
            columns: columns.clone(),
            limit: *limit,
            message: o(message, f),
        },
    }
}

fn mongo_target(
    t: &crate::mongo::MongoTarget,
    f: &mut impl FnMut(&str) -> String,
) -> crate::mongo::MongoTarget {
    crate::mongo::MongoTarget {
        url: f(&t.url),
        user: f(&t.user),
        password: f(&t.password),
        auth_database: f(&t.auth_database),
        database: f(&t.database),
        collection: f(&t.collection),
    }
}

#[cfg(test)]
#[path = "../../tests/unit/substitute_tests.rs"]
mod tests;
