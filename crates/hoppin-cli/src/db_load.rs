//! `hoppin db load`: load CSV files into PostgreSQL / MySQL / MariaDB /
//! SQLite, by period replace (same options as `hoppin replace`) or append.

use hoppin_core::rowfilter::{RowFilter, Rule};
use hoppin_core::unpivot::Unpivot;
use std::time::Instant;

use hoppin_core::data::{
    DataError, DataType, Field, Item, Location, RecordSource, Rejected, Row, Schema, Value,
};
use hoppin_core::locale::ValueFormat;
use hoppin_core::notify::{JobReport, JobStatus, NotifyConfig};
use hoppin_core::sql::{
    self, ColumnType, Dialect, LoadMeta, PeriodColumn, Plan, RunOptions, Target, plan_append,
    plan_replace,
};
use hoppin_csv::CsvOptions;
use hoppin_db::{Db, dialect_of_url, redact_url};
use hoppin_snowflake::RowSource;

use crate::replace_exec::{CsvFiles, LoadDiagnostics, is_loadable, read_options_label};
use crate::replace_plan::{prepare, sha256_file};

/// SHA-256 of each file, recorded in the load history and part of the load
/// fingerprint (`--skip-unchanged`).
fn hash_files(files: &[String]) -> Result<Vec<String>, String> {
    files
        .iter()
        .map(|f| sha256_file(std::path::Path::new(f)).map_err(|e| format!("{f}: {e}")))
        .collect()
}

pub const HELP: &str = "\
hoppin db load: load CSV or Excel files into PostgreSQL / MySQL / MariaDB / SQLite

Usage:
  hoppin db load [--url URL] --table NAME (--month-column COL | --date-column COL)
                 --columns A,B,C --period SPEC [replace options] [--execute] <files...>
  hoppin db load [--url URL] --mode append --table NAME --columns A,B,C
                 [--sum-columns A,B] [--history-table NAME] [--load-id ID]
                 [--encoding ENC] [--null VALUE] [--add-column NAME=VALUE]
                 [--execute] <files...>

Period replace (default) takes the same options as `hoppin replace`
(see `hoppin replace-plan --help`): --period, --on-missing, --same-month,
--sum-columns, --max-change, --skip-unchanged, --period-from-name,
--notify, ...
It deletes the selected months and inserts the files' rows in one
transaction, with the same checks, reconciliation and load history.

Append inserts every row of the files in one transaction (nothing is
deleted). It takes --sum-columns, --encoding, --null, --add-column,
--match-columns, --skip-rows, --skip-total-rows and --unpivot too.
--columns sales_no=売上番号 loads a file column into a target column with
another name (sales_no=#2: the file's 2nd column).

--add-column NAME=VALUE loads a column that is not in the files, e.g.
LOADED_AT=now(Asia/Shanghai) (time of the run in China time), SRC=file
(source file name) or 店舗=text:東京支店 (see `hoppin replace-plan --help`).

CSV numbers and dates in European formats are read with --decimal comma,
--date-order dmy or --locale hu|de|fr|... (see `hoppin inspect --help`):
1.234,56 / 1 234,56 Ft become numbers, 16.12.2026 a date. Hungarian
dates (2026.12.16., 2026. 12. 16.) are always read.

Values are converted to the target's column types before loading: amounts
such as 1,234.00, ▲234, (234) or ¥1,234 become numbers; dates such as
2026/11/04, 20261104 or 令和8年11月4日 become dates. A value that does not
fit its column (not a number, more decimal places than the column keeps,
too many digits) stops the load with its file, row and column, before the
target is touched. Every digit counts: 12345678901234.560 loads as
12345678901234.56, 12345678901234.567 into DECIMAL(16,2) is refused, never
rounded. Excel number cells are read as Excel shows them (15 significant
digits). SQLite keeps DECIMAL as binary floating point, so a value it
would change (99999999999999.99) is refused there.

Without --execute the plan is printed and nothing is changed.
URL: --url or HOPPIN_DB_URL (postgres://, mysql://, mariadb://, sqlserver://, oracle://, sqlite://).
The load history table defaults to hoppin_load_history next to the target.
";

/// What to run, decided from the arguments.
pub(crate) struct Job {
    pub(crate) url: String,
    pub(crate) plan: Option<Plan>,
    header: String,
    pub(crate) table: String,
    columns: Vec<String>,
    /// The file column (header name) of each of `columns`.
    sources: Vec<String>,
    /// Columns added to every row (`--add-column`).
    added: Vec<crate::load_columns::Resolved>,
    pub(crate) files: Vec<String>,
    skipped: Vec<String>,
    execute: bool,
    skip_unchanged: bool,
    job: Option<String>,
    notify: NotifyConfig,
    /// How to read spreadsheet files.
    excel: hoppin_excel::ExcelOptions,
    /// How to read CSV / TSV files.
    csv: CsvOptions,
    /// Rows left out of the files (`--skip-rows`, `--skip-total-rows`).
    row_filter: RowFilter,
    /// Columns turned into rows (`--unpivot`).
    unpivot: Option<Unpivot>,
}

/// Splits off the arguments only `db load` knows.
fn own_args(raw: &[String]) -> Result<(Option<String>, bool, Vec<String>), String> {
    let mut url = None;
    let mut append = false;
    let mut rest = Vec::new();
    let mut it = raw.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--url" => url = Some(it.next().cloned().ok_or("--url needs a value")?),
            "--mode" => match it.next().map(String::as_str) {
                Some("append") => append = true,
                Some("replace") => append = false,
                other => {
                    return Err(format!(
                        "--mode must be replace or append (got {})",
                        other.unwrap_or("nothing")
                    ));
                }
            },
            _ => rest.push(a.clone()),
        }
    }
    Ok((url, append, rest))
}

fn default_history(table: &str) -> String {
    match table.rsplit_once('.') {
        Some((prefix, _)) => format!("{prefix}.hoppin_load_history"),
        None => "hoppin_load_history".into(),
    }
}

fn resolve_url(url: Option<String>) -> Result<String, String> {
    url.or_else(|| {
        std::env::var("HOPPIN_DB_URL")
            .ok()
            .filter(|u| !u.is_empty())
    })
    .ok_or_else(|| "give --url or set HOPPIN_DB_URL".to_string())
}

fn new_load_id() -> String {
    let now = chrono::Utc::now();
    format!(
        "hoppin-append-{}-{:08x}",
        now.format("%Y%m%dT%H%M%SZ"),
        now.timestamp_subsec_nanos() ^ std::process::id()
    )
}

/// `--mode append`: a few options of its own.
fn append_job(url: String, d: Dialect, raw: &[String]) -> Result<Option<Job>, String> {
    let mut table = None;
    let mut columns: Vec<String> = Vec::new();
    let mut sum_columns: Vec<String> = Vec::new();
    let mut csv = crate::replace_exec::read_options();
    let mut nulls_given = false;
    let mut history = None;
    let mut load_id = None;
    let mut execute = false;
    let mut skip_rules: Vec<Rule> = Vec::new();
    let mut unpivot_cols: Option<String> = None;
    let mut unpivot_to: Option<String> = None;
    let mut unpivot_keep_empty = false;
    let mut job = None;
    let mut notify = NotifyConfig::default();
    let mut files = Vec::new();
    let mut add_columns = Vec::new();
    let mut column_map = crate::load_columns::ColumnMap::default();
    let mut by_position = false;
    let mut it = raw.iter();
    while let Some(arg) = it.next() {
        let mut val = |name: &str| {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{name} needs a value"))
        };
        if crate::notify::parse_flag(&mut notify, arg, || val(arg))? {
            continue;
        }
        match arg.as_str() {
            "-h" | "--help" => return Ok(None),
            "--table" => table = Some(val(arg)?),
            "--columns" => {
                column_map = crate::load_columns::ColumnMap::parse(&val(arg)?)?;
                columns = column_map.targets.clone();
            }
            "--sum-columns" => {
                sum_columns = val(arg)?
                    .split(',')
                    .map(|c| c.trim().to_string())
                    .filter(|c| !c.is_empty())
                    .collect()
            }
            "--encoding" => {
                let v = val(arg)?;
                csv.encoding = if v == "auto" {
                    None
                } else {
                    Some(v.parse().map_err(|e| format!("{arg}: {e}"))?)
                };
            }
            "--null" => {
                let v = val(arg)?;
                if !nulls_given {
                    csv.null_values.clear();
                    nulls_given = true;
                }
                csv.null_values.push(v);
            }
            s if crate::format_opts::is_format_option(s) => {
                crate::format_opts::apply(s, &val(arg)?, &mut csv.format)?;
            }
            "--history-table" => history = Some(val(arg)?),
            "--load-id" => load_id = Some(val(arg)?),
            "--add-column" => add_columns.push(crate::load_columns::parse(&val(arg)?)?),
            "--match-columns" => by_position = crate::load_columns::parse_match(&val(arg)?)?,
            "--job" => job = Some(val(arg)?),
            "--execute" => execute = true,
            "--skip-rows" => skip_rules.push(Rule::parse(&val(arg)?)?),
            "--unpivot" => unpivot_cols = Some(val(arg)?),
            "--unpivot-to" => unpivot_to = Some(val(arg)?),
            "--unpivot-keep-empty" => unpivot_keep_empty = true,
            "--skip-total-rows" => {
                if !skip_rules.contains(&Rule::Totals) {
                    skip_rules.push(Rule::Totals);
                }
            }
            "--max-change" => {
                return Err(
                    "--max-change compares the months a period replace deletes with \
                     the new files; --mode append deletes nothing, so there is nothing to \
                     compare. Leave out --max-change, or load with period replace \
                     (--period ...) instead of --mode append"
                        .into(),
                );
            }
            s if s.starts_with("--") => {
                return Err(format!("unknown option {s} for --mode append"));
            }
            _ => files.push(arg.clone()),
        }
    }
    let unpivot = crate::replace_plan::build_unpivot(
        unpivot_cols.as_deref(),
        unpivot_to.as_deref(),
        unpivot_keep_empty,
    )?;
    let table = table.ok_or("--table is required")?;
    if files.is_empty() {
        return Err("no input files".into());
    }
    if by_position {
        column_map = column_map.by_position();
    }
    crate::load_columns::check(&add_columns, &columns, &sum_columns, None)?;
    let target = Target {
        history_table: history.unwrap_or_else(|| default_history(&table)),
        table: table.clone(),
        columns: columns
            .iter()
            .cloned()
            .chain(add_columns.iter().map(|c| c.name.clone()))
            .collect(),
        sum_columns,
        max_change: None,
    };
    let meta = LoadMeta {
        load_id: load_id.unwrap_or_else(new_load_id),
        source_hashes: if execute {
            hash_files(&files)?
        } else {
            Vec::new()
        },
        source_files: files.clone(),
        read_options: read_options_label(
            &csv,
            &crate::excel_cmd::default_options(),
            &skip_rules,
            unpivot.as_ref(),
        ) + &column_map.label()
            + &crate::load_columns::label(&add_columns),
        ..LoadMeta::default()
    };
    let plan = plan_append(d, &target, &meta).map_err(|e| e.to_string())?;
    // `now` without a zone: HOPPIN_TZ, else this computer's time zone.
    let zone = match std::env::var("HOPPIN_TZ").or_else(|_| std::env::var("HOPPIN_TZ_OFFSET")) {
        Ok(v) => Some(crate::tz::parse_zone(&v).map_err(|e| format!("HOPPIN_TZ: {e}"))?),
        Err(_) => None,
    };
    let added = crate::load_columns::resolve(&add_columns, chrono::Utc::now(), zone, &meta.load_id);
    let mut header = files
        .iter()
        .map(|f| format!("-- file: {f}\n"))
        .collect::<String>();
    header.push_str(&column_map.report());
    header.push_str(&crate::load_columns::report(&added));
    Ok(Some(Job {
        url,
        plan: Some(plan),
        header,
        table,
        columns,
        sources: column_map.sources,
        added,
        files,
        skipped: Vec::new(),
        execute,
        skip_unchanged: false,
        job,
        notify,
        excel: crate::excel_cmd::default_options(),
        csv,
        row_filter: RowFilter::new(skip_rules),
        unpivot,
    }))
}

/// Period replace: file selection and checks shared with `hoppin replace`.
fn replace_job(url: String, d: Dialect, raw: &[String]) -> Result<Option<Job>, String> {
    if raw.iter().any(|a| a == "-h" || a == "--help") {
        return Ok(None);
    }
    let p = prepare(raw)?;
    if p.connection.is_some() {
        return Err("--connection is only available for Snowflake replace (use --url)".into());
    }
    let plan = match &p.inputs {
        None => None,
        Some(i) => {
            if i.existing_tables {
                return Err("--existing-work-table is only available for Snowflake replace".into());
            }
            let t = &i.target;
            let target = Target {
                table: t.table.clone(),
                columns: t.columns.clone(),
                history_table: if i.history_given {
                    t.history_table.clone()
                } else {
                    default_history(&t.table)
                },
                sum_columns: t.sum_columns.clone(),
                max_change: t.max_change,
            };
            let period_column = match &t.period_column {
                hoppin_snowflake::PeriodColumn::YearMonthText(c) => {
                    PeriodColumn::YearMonthText(c.clone())
                }
                hoppin_snowflake::PeriodColumn::Date(c) => PeriodColumn::Date(c.clone()),
            };
            let source_hashes = if p.execute && i.meta.source_hashes.is_empty() {
                hash_files(&i.meta.source_files)?
            } else {
                i.meta.source_hashes.clone()
            };
            let meta = LoadMeta {
                load_id: i.meta.load_id.clone(),
                source_files: i.meta.source_files.clone(),
                source_hashes,
                skipped: i.meta.skipped.clone(),
                cleared: i.meta.cleared.clone(),
                read_options: i.meta.read_options.clone(),
            };
            Some(
                plan_replace(d, &target, &period_column, &i.months, &meta)
                    .map_err(|e| e.to_string())?,
            )
        }
    };
    Ok(Some(Job {
        url,
        plan,
        header: p.header,
        table: p.table,
        columns: p.columns,
        sources: p.sources,
        added: p.added,
        files: p.files,
        skipped: p.skipped,
        execute: p.execute,
        skip_unchanged: p.skip_unchanged,
        job: p.job,
        notify: p.notify,
        excel: p.excel,
        csv: p.csv,
        row_filter: p.row_filter,
        unpivot: p.unpivot,
    }))
}

/// Runs `hoppin db load`; returns the exit code.
pub(crate) fn prepare_job(raw: &[String]) -> Result<Option<Job>, String> {
    let (url, append, rest) = own_args(raw)?;
    if rest.iter().any(|a| a == "-h" || a == "--help") || rest.is_empty() {
        return Ok(None);
    }
    let url = resolve_url(url)?;
    let d = dialect_of_url(&url).ok_or_else(|| {
        format!(
            "unsupported database URL {}: use postgres://, mysql://, mariadb://, sqlserver://, oracle:// or sqlite://",
            redact_url(&url)
        )
    })?;
    if append {
        append_job(url, d, &rest)
    } else {
        replace_job(url, d, &rest)
    }
}

pub fn run(raw: &[String]) -> Result<u8, String> {
    let Some(job) = prepare_job(raw)? else {
        print!("{HELP}");
        return Ok(0);
    };
    if !job.execute {
        print!("{}", job.header);
        if let Some(plan) = &job.plan {
            print!("{}", plan.to_sql_script());
            println!("-- dry run: nothing was changed. Add --execute to run it.");
        }
        return Ok(0);
    }
    Ok(execute_and_report(&job))
}

fn execute_and_report(job: &Job) -> u8 {
    let name = job
        .job
        .clone()
        .unwrap_or_else(|| format!("db load {}", job.table));
    let started = Instant::now();
    let result = execute(job, &job.files, &mut LoadDiagnostics::default());
    let mut report = JobReport::new(
        name,
        if result.is_ok() {
            JobStatus::Success
        } else {
            JobStatus::Failure
        },
    );
    report.target = Some(job.table.clone());
    report.files = job.files.clone();
    report.skipped_periods = job.skipped.clone();
    if let Some(plan) = &job.plan {
        report.load_id = Some(plan.load_id.clone());
        if !plan.deleted.is_empty() {
            report.periods = Some(plan.deleted.label());
        }
    }
    report.duration_ms = Some(started.elapsed().as_millis() as u64);
    let code = match &result {
        Ok((rows, unchanged)) => {
            report.rows = Some(*rows);
            report.unchanged = *unchanged;
            println!("{}", report.summary());
            0
        }
        Err(e) => {
            report.error = Some(e.clone());
            eprintln!("error: {e}");
            1
        }
    };
    let deliveries = crate::notify::send(&job.notify, &report);
    crate::notify::report_deliveries(&deliveries);
    code
}

/// Connect and run the plan: (rows loaded, skipped as unchanged).
pub(crate) fn execute(
    job: &Job,
    input: &[String],
    diagnostics: &mut LoadDiagnostics,
) -> Result<(u64, bool), String> {
    let Some(plan) = &job.plan else {
        print!("{}", job.header);
        return Ok((0, false));
    };
    if job.skip_unchanged && job.files.is_empty() {
        return Err("--skip-unchanged needs source files to compare".into());
    }
    for f in &job.files {
        if !is_loadable(f) {
            return Err(format!(
                "{f}: not a file type db load can read (CSV / TSV / TXT, plain or .gz, or a spreadsheet)"
            ));
        }
    }
    let files = CsvFiles::new(input.to_vec(), job.columns.clone())
        .with_original_paths(input, &job.files)
        .with_source_names(job.sources.clone())
        .with_added(job.added.clone())
        .with_excel_options(job.excel.clone())
        .with_csv_options(job.csv.clone())
        .with_row_filter(job.row_filter.clone())
        .with_unpivot(job.unpivot.clone());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("cannot start the async runtime: {e}"))?;
    runtime.block_on(async {
        let mut db = Db::connect(&job.url)
            .await
            .map_err(|e| format!("cannot connect to {}: {e}", redact_url(&job.url)))?;
        // MySQL URLs may turn out to be MariaDB: same SQL, so the plan stands.
        if db.dialect().is_mysql_family() != plan.dialect.is_mysql_family()
            || (!plan.dialect.is_mysql_family() && db.dialect() != plan.dialect)
        {
            return Err(format!(
                "planned for {} but connected to {}",
                plan.dialect,
                db.dialect()
            ));
        }
        if job.skip_unchanged
            && sql::is_unchanged(&mut db, plan)
                .await
                .map_err(|e| format!("cannot read the load history: {e}"))?
        {
            return Ok((0, true));
        }
        let types = db
            .column_types(&job.table)
            .await
            .map_err(|e| format!("cannot read the columns of {}: {e}", job.table))?;
        if types.is_empty() {
            return Err(format!("table {} not found", job.table));
        }
        // Quoted names keep their case in PostgreSQL: "Amount" is not amount.
        let names: Vec<String> = types.iter().map(|(n, _)| n.clone()).collect();
        sql::check_columns(
            &job.table,
            files.columns(),
            &names,
            db.dialect() == Dialect::Postgres,
        )?;
        let mut source = CsvRecords::new(files, &types, job.csv.format)
            .binary_decimals(db.dialect() == Dialect::Sqlite);
        match sql::run_plan(&mut db, plan, &mut source, RunOptions::default()).await {
            Ok(r) => {
                diagnostics.rejected_rows = Some(r.rejected);
                if let Some(s) = source.files.row_filter().summary() {
                    println!("{s}");
                }
                if let Some(s) = source.files.unpivot_summary() {
                    println!("{s}");
                }
                print_comparisons(&r.comparisons);
                Ok((r.rows, false))
            }
            Err(e) => {
                let rejected = source.files.rejected_rows();
                let typed = matches!(&e.kind, sql::RunErrorKind::BadSource(message) if message.starts_with("rejected row at "));
                diagnostics.rejected_rows = Some(rejected + u64::from(typed));
                diagnostics.failed_plan_step = Some(e.step);
                Err(e.to_string())
            }
        }
    })
}

/// `--max-change`: how each period compared with the rows already there.
pub(crate) fn print_comparisons(comparisons: &[hoppin_core::sql::Comparison]) {
    if !comparisons.is_empty() {
        print!(
            "compared with the rows the table held before (old → new):\n{}",
            hoppin_core::sql::format_comparisons(comparisons)
        );
    }
}

/// Source rows converted to the target's column types: amounts such as
/// `1,234.00` or `▲234` become numbers, dates such as `令和8年11月4日`
/// become dates. A value that does not fit its column (not a number, more
/// decimal places than the column keeps, too many digits) is rejected with
/// its file, row and column, which stops the load before the target is
/// touched. Columns of other types (text, ...) are passed as text.
struct CsvRecords {
    files: CsvFiles,
    schema: Schema,
    types: Vec<ColumnType>,
    /// How numbers and dates are written in CSV files (`--locale`, ...).
    format: ValueFormat,
    row: u64,
    /// The database keeps DECIMAL values as binary doubles (SQLite), so a
    /// decimal it cannot hold exactly is refused.
    binary_decimals: bool,
}

impl CsvRecords {
    /// `table` lists the target's columns and types; a loaded column it
    /// does not name is passed as text.
    fn new(files: CsvFiles, table: &[(String, ColumnType)], format: ValueFormat) -> CsvRecords {
        let types = files
            .columns()
            .iter()
            .map(|c| {
                table
                    .iter()
                    .find(|(name, _)| name == c)
                    .or_else(|| table.iter().find(|(name, _)| name.eq_ignore_ascii_case(c)))
                    .map_or(ColumnType::Other, |(_, t)| *t)
            })
            .collect();
        let schema = Schema::new(
            files
                .columns()
                .iter()
                .map(|c| Field::new(c.clone(), DataType::String))
                .collect(),
        );
        CsvRecords {
            files,
            schema,
            types,
            format,
            row: 0,
            binary_decimals: false,
        }
    }

    /// Refuse decimals that a binary double would change (SQLite stores
    /// `DECIMAL` columns as REAL: `99999999999999.99` would be read back as
    /// `99999999999999.98`).
    fn binary_decimals(mut self, on: bool) -> CsvRecords {
        self.binary_decimals = on;
        self
    }
}

impl RecordSource for CsvRecords {
    fn schema(&self) -> &Schema {
        &self.schema
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        let Some(raw) = self
            .files
            .next_row()
            .map_err(|e| DataError::new(Location::default(), e))?
        else {
            return Ok(None);
        };
        self.row += 1;
        let mut values = Vec::with_capacity(raw.len());
        for (i, v) in raw.iter().enumerate() {
            let Some(text) = v else {
                values.push(Value::Null);
                continue;
            };
            // Spreadsheet cells come as plain numbers and ISO dates, so the
            // CSV format does not apply to them.
            let format = if self.files.reading_spreadsheet() {
                ValueFormat::default()
            } else {
                self.format
            };
            let coerced = format
                .coerce(self.types[i], text)
                .and_then(|value| match &value {
                    Value::Decimal(d)
                        if self.binary_decimals
                            && matches!(self.types[i], ColumnType::Decimal { .. }) =>
                    {
                        sql::check_binary_float(d).map(|()| value).map_err(|why| {
                            format!(
                                "{text:?}: {why}; SQLite keeps DECIMAL columns as binary \
                                 floating point (REAL)"
                            )
                        })
                    }
                    _ => Ok(value),
                });
            match coerced {
                Ok(value) => values.push(value),
                Err(why) => {
                    let column = &self.files.columns()[i];
                    let location = match self.files.position() {
                        Some((file, row)) => Location::file(file).with_row(row),
                        None => Location::default().with_row(self.row),
                    }
                    .with_column(column.clone());
                    return Ok(Some(Item::Rejected(Rejected {
                        location,
                        reason: why,
                        raw: raw.iter().map(|v| v.clone().unwrap_or_default()).collect(),
                    })));
                }
            }
        }
        Ok(Some(Item::Row(Row {
            row: self.row,
            values,
        })))
    }

    fn name(&self) -> String {
        "the source files".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn replace_dry_run_uses_the_database_dialect() {
        let raw = args(&[
            "--table",
            "sales.売上明細",
            "--month-column",
            "対象月",
            "--columns",
            "対象月,金額",
            "--period",
            "202611",
            "--today",
            "202612",
            "--load-id",
            "r1",
            "売上明細表_202611.csv",
        ]);
        let job = replace_job("mysql://h/db".into(), Dialect::MySql, &raw)
            .unwrap()
            .unwrap();
        let sql = job.plan.unwrap().to_sql_script();
        assert!(sql.contains("DELETE FROM `sales`.`売上明細` WHERE `対象月` = '202611'"));
        assert!(sql.contains("`sales`.`hoppin_load_history`"));
        assert!(
            job.header
                .contains("-- file: 売上明細表_202611.csv (202611)")
        );
    }

    #[test]
    fn append_and_args() {
        let (url, append, rest) = own_args(&args(&[
            "--url",
            "sqlite::memory:",
            "--mode",
            "append",
            "--table",
            "t",
        ]))
        .unwrap();
        assert_eq!(url.as_deref(), Some("sqlite::memory:"));
        assert!(append);
        assert_eq!(rest, ["--table", "t"]);
        assert!(own_args(&args(&["--mode", "upsert"])).is_err());

        let job = append_job(
            "postgres://h/db".into(),
            Dialect::Postgres,
            &args(&["--table", "s.t", "--columns", "a,b", "x.csv"]),
        )
        .unwrap()
        .unwrap();
        let sql = job.plan.unwrap().to_sql_script();
        assert!(sql.starts_with("-- Hoppin append (PostgreSQL)"));
        assert!(sql.contains(r#""s"."hoppin_load_history""#));
        assert!(append_job("x".into(), Dialect::Postgres, &args(&["--table", "t"])).is_err());
    }

    fn sqlite_rows(url: &str, sql: &str) -> Vec<Vec<Option<String>>> {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let mut db = Db::connect(url).await.unwrap();
                db.query_text(sql).await.unwrap()
            })
    }

    /// The amounts of the 0.1.1 review: SQLite used to store `1,234.00`
    /// and `▲234` as text and sum them as 1, and the load still succeeded.
    #[test]
    fn added_columns_are_loaded_on_sqlite() {
        let dir = std::env::temp_dir().join(format!("hoppin-dbadd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("売上.db");
        let _ = std::fs::remove_file(&db_path);
        let url = format!("sqlite://{}?mode=rwc", db_path.display());
        sqlite_rows(
            &url,
            "CREATE TABLE \"売上\" (\"店舗\" TEXT, \"SRC\" TEXT, \"年月\" TEXT, \
             \"amount\" DECIMAL(16,2), \"LOADED_AT\" TIMESTAMP)",
        );
        // The file's columns are in another order than the table's, and
        // 金額 is loaded into amount.
        let csv = dir.join("売上明細表_202611.csv");
        std::fs::write(&csv, "メモ,金額,年月\nx,100,202611\ny,200,202611\n").unwrap();
        let csv2 = dir.join("追加.csv");
        std::fs::write(&csv2, "年月,金額\n202611,1\n").unwrap();
        let common = [
            "--url",
            &url,
            "--table",
            "売上",
            "--columns",
            "年月,amount=金額",
            "--sum-columns",
            "amount",
            "--add-column",
            "LOADED_AT=now(Asia/Shanghai)",
            "--add-column",
            "SRC=file",
            "--add-column",
            "店舗=text:北京店",
            "--execute",
        ];
        let mut replace = args(&common);
        replace.extend(args(&[
            "--month-column",
            "年月",
            "--period",
            "202611",
            "--today",
            "202612",
            csv.to_str().unwrap(),
        ]));
        assert_eq!(run(&replace).unwrap(), 0);
        let mut append = args(&["--mode", "append"]);
        append.extend(args(&common));
        append.push(csv2.to_str().unwrap().into());
        assert_eq!(run(&append).unwrap(), 0);
        let rows = sqlite_rows(
            &url,
            "SELECT COUNT(*), COUNT(DISTINCT \"LOADED_AT\"), MAX(\"SRC\"), MIN(\"店舗\"), \
             MIN(length(\"LOADED_AT\")), SUM(\"amount\") FROM \"売上\"",
        );
        assert_eq!(rows[0][0].as_deref(), Some("3"));
        assert_eq!(rows[0][5].as_deref(), Some("301"), "{rows:?}");
        // One time per run (two runs, unless they fell in the same second).
        assert!(matches!(rows[0][1].as_deref(), Some("1" | "2")), "{rows:?}");
        assert_eq!(rows[0][2].as_deref(), Some("追加.csv"));
        assert_eq!(rows[0][3].as_deref(), Some("北京店"));
        assert_eq!(rows[0][4].as_deref(), Some("19"), "{rows:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn amounts_and_dates_are_converted_on_sqlite() {
        let dir = std::env::temp_dir().join(format!("hoppin-dbload-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("売上.db");
        let _ = std::fs::remove_file(&db_path);
        let url = format!("sqlite://{}?mode=rwc", db_path.display());
        sqlite_rows(
            &url,
            "CREATE TABLE \"売上\" (\"年月\" TEXT, \"店舗\" TEXT, \"金額\" DECIMAL(16,2), \
             \"番号\" TEXT, \"売上日\" DATE)",
        );
        let csv = dir.join("売上明細表_202611.csv");
        let load = |body: &str| {
            std::fs::write(&csv, body).unwrap();
            run(&args(&[
                "--url",
                &url,
                "--table",
                "売上",
                "--month-column",
                "年月",
                "--columns",
                "年月,店舗,金額,番号,売上日",
                "--sum-columns",
                "金額",
                "--period",
                "202611",
                "--today",
                "202612",
                "--encoding",
                "utf-8",
                "--null",
                "-",
                "--execute",
                csv.to_str().unwrap(),
            ]))
            .unwrap()
        };
        let total = || {
            sqlite_rows(&url, "SELECT printf('%.2f', SUM(\"金額\")) FROM \"売上\"")[0][0].clone()
        };
        for amounts in [
            ("1234.00", "-234"),
            ("\"1,234.00\"", "-234"),
            ("1234.00", "▲234"),
            ("\"1,234.00\"", "▲234"),
        ] {
            let body = format!(
                "年月,店舗,金額,番号,売上日\n\
                 202611,𠮷野家,{},0001,令和8年11月4日\n\
                 202611,서울,{},0002,2026/11/05\n\
                 202611,臺北,-,0003,-\n",
                amounts.0, amounts.1
            );
            assert_eq!(load(&body), 0, "{amounts:?}");
            assert_eq!(total().as_deref(), Some("1000.00"), "{amounts:?}");
        }
        let rows = sqlite_rows(
            &url,
            "SELECT \"番号\", \"売上日\", typeof(\"金額\") FROM \"売上\" ORDER BY 1",
        );
        assert_eq!(
            rows,
            [
                [
                    Some("0001".into()),
                    Some("2026-11-04".into()),
                    Some("integer".into())
                ],
                [
                    Some("0002".into()),
                    Some("2026-11-05".into()),
                    Some("integer".into())
                ],
                [Some("0003".into()), None, Some("null".into())],
            ]
        );
        // Not a number, rounded away, a bad date: the load stops and the
        // table keeps its rows.
        for bad in ["12円", "1.005", "1,23"] {
            let body = format!("年月,店舗,金額,番号,売上日\n202611,本店,{bad},0009,2026-11-01\n");
            assert_eq!(load(&body), 1, "{bad}");
            assert_eq!(total().as_deref(), Some("1000.00"), "{bad}");
        }
        assert_eq!(
            load("年月,店舗,金額,番号,売上日\n202611,本店,1,0009,11月1日\n"),
            1
        );
        assert_eq!(total().as_deref(), Some("1000.00"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The 0.1.2 review: high-precision amounts were rounded to 15
    /// significant digits when they had a trailing zero or an extra digit
    /// (`12345678901234.560` was stored as `12345678901234.6`), and the
    /// load still succeeded with --sum-columns.
    #[test]
    fn high_precision_amounts_are_exact_or_refused() {
        let dir = std::env::temp_dir().join(format!("hoppin-dbload-hp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("amounts.db");
        let _ = std::fs::remove_file(&db_path);
        let url = format!("sqlite://{}?mode=rwc", db_path.display());
        sqlite_rows(
            &url,
            "CREATE TABLE t (\"年月\" TEXT, \"金額\" DECIMAL(16,2))",
        );
        let csv = dir.join("t_202611.csv");
        let load = |amount: &str| {
            std::fs::write(&csv, format!("年月,金額\n202611,{amount}\n")).unwrap();
            run(&args(&[
                "--url",
                &url,
                "--table",
                "t",
                "--month-column",
                "年月",
                "--columns",
                "年月,金額",
                "--sum-columns",
                "金額",
                "--period",
                "202611",
                "--today",
                "202612",
                "--encoding",
                "utf-8",
                "--execute",
                csv.to_str().unwrap(),
            ]))
            .unwrap()
        };
        let stored = || {
            sqlite_rows(&url, "SELECT printf('%.2f', \"金額\") FROM t")[0][0]
                .clone()
                .unwrap()
        };
        for (amount, want) in [
            ("12345678901234.56", "12345678901234.56"),
            ("12345678901234.560", "12345678901234.56"),
            ("10000000000000.01", "10000000000000.01"),
            ("10000000000000.010", "10000000000000.01"),
            ("\"1,234.50\"", "1234.50"),
        ] {
            assert_eq!(load(amount), 0, "{amount}");
            assert_eq!(stored(), want, "{amount}");
        }
        // An extra significant digit, CSV float noise, and a value SQLite's
        // REAL cannot hold exactly: refused, the table keeps its row.
        for bad in [
            "12345678901234.567",
            "0.30000000000000004",
            "99999999999999.99",
        ] {
            assert_eq!(load(bad), 1, "{bad}");
            assert_eq!(stored(), "1234.50", "{bad}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
