//! `hoppin db load`: load CSV files into PostgreSQL / MySQL / MariaDB /
//! SQLite, by period replace (same options as `hoppin replace`) or append.

use std::time::Instant;

use hoppin_core::data::{
    DataError, DataType, Field, Item, Location, RecordSource, Row, Schema, Value,
};
use hoppin_core::notify::{JobReport, JobStatus, NotifyConfig};
use hoppin_core::sql::{
    self, Dialect, LoadMeta, PeriodColumn, Plan, RunOptions, Target, plan_append, plan_replace,
};
use hoppin_db::{Db, dialect_of_url, redact_url};
use hoppin_snowflake::RowSource;

use crate::replace_exec::{CsvFiles, is_loadable, read_options_label};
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
                 [--history-table NAME] [--load-id ID] [--execute] <files...>

Period replace (default) takes the same options as `hoppin replace`
(see `hoppin replace-plan --help`): --period, --on-missing, --same-month,
--sum-columns, --skip-unchanged, --period-from-name, --notify, ...
It deletes the selected months and inserts the files' rows in one
transaction, with the same checks, reconciliation and load history.

Append inserts every row of the files in one transaction (nothing is
deleted).

Without --execute the plan is printed and nothing is changed.
URL: --url or HOPPIN_DB_URL (postgres://, mysql://, mariadb://, sqlite://).
The load history table defaults to hoppin_load_history next to the target.
";

/// What to run, decided from the arguments.
struct Job {
    url: String,
    plan: Option<Plan>,
    header: String,
    table: String,
    columns: Vec<String>,
    files: Vec<String>,
    skipped: Vec<String>,
    execute: bool,
    skip_unchanged: bool,
    job: Option<String>,
    notify: NotifyConfig,
    /// How to read spreadsheet files.
    excel: hoppin_excel::ExcelOptions,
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
    let mut history = None;
    let mut load_id = None;
    let mut execute = false;
    let mut job = None;
    let mut notify = NotifyConfig::default();
    let mut files = Vec::new();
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
                columns = val(arg)?
                    .split(',')
                    .map(|c| c.trim().to_string())
                    .filter(|c| !c.is_empty())
                    .collect()
            }
            "--history-table" => history = Some(val(arg)?),
            "--load-id" => load_id = Some(val(arg)?),
            "--job" => job = Some(val(arg)?),
            "--execute" => execute = true,
            s if s.starts_with("--") => {
                return Err(format!("unknown option {s} for --mode append"));
            }
            _ => files.push(arg.clone()),
        }
    }
    let table = table.ok_or("--table is required")?;
    if files.is_empty() {
        return Err("no input files".into());
    }
    let target = Target {
        history_table: history.unwrap_or_else(|| default_history(&table)),
        table: table.clone(),
        columns: columns.clone(),
        sum_columns: Vec::new(),
    };
    let meta = LoadMeta {
        load_id: load_id.unwrap_or_else(new_load_id),
        source_hashes: if execute {
            hash_files(&files)?
        } else {
            Vec::new()
        },
        source_files: files.clone(),
        read_options: read_options_label(&crate::excel_cmd::default_options()),
        ..LoadMeta::default()
    };
    let plan = plan_append(d, &target, &meta).map_err(|e| e.to_string())?;
    let header = files
        .iter()
        .map(|f| format!("-- file: {f}\n"))
        .collect::<String>();
    Ok(Some(Job {
        url,
        plan: Some(plan),
        header,
        table,
        columns,
        files,
        skipped: Vec::new(),
        execute,
        skip_unchanged: false,
        job,
        notify,
        excel: crate::excel_cmd::default_options(),
    }))
}

/// Period replace: file selection and checks shared with `hoppin replace`.
fn replace_job(url: String, d: Dialect, raw: &[String]) -> Result<Option<Job>, String> {
    if raw.iter().any(|a| a == "-h" || a == "--help") {
        return Ok(None);
    }
    let p = prepare(raw)?;
    let plan = match &p.inputs {
        None => None,
        Some(i) => {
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
        files: p.files,
        skipped: p.skipped,
        execute: p.execute,
        skip_unchanged: p.skip_unchanged,
        job: p.job,
        notify: p.notify,
        excel: p.excel,
    }))
}

/// Runs `hoppin db load`; returns the exit code.
pub fn run(raw: &[String]) -> Result<u8, String> {
    let (url, append, rest) = own_args(raw)?;
    if rest.iter().any(|a| a == "-h" || a == "--help") || rest.is_empty() {
        print!("{HELP}");
        return Ok(0);
    }
    let url = resolve_url(url)?;
    let d = dialect_of_url(&url).ok_or_else(|| {
        format!(
            "unsupported database URL {}: use postgres://, mysql://, mariadb:// or sqlite://",
            redact_url(&url)
        )
    })?;
    let job = if append {
        append_job(url, d, &rest)?
    } else {
        replace_job(url, d, &rest)?
    };
    let Some(job) = job else {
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
    let result = execute(job);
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
fn execute(job: &Job) -> Result<(u64, bool), String> {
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
    let mut source = CsvRecords::new(
        CsvFiles::new(job.files.clone(), job.columns.clone()).with_excel_options(job.excel.clone()),
    );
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
        sql::run_plan(&mut db, plan, &mut source, RunOptions::default())
            .await
            .map(|r| (r.rows, false))
            .map_err(|e| e.to_string())
    })
}

/// CSV rows as text values; the database converts them to the column types
/// (and rejects what does not fit, in strict mode).
struct CsvRecords {
    files: CsvFiles,
    schema: Schema,
    row: u64,
}

impl CsvRecords {
    fn new(files: CsvFiles) -> CsvRecords {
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
            row: 0,
        }
    }
}

impl RecordSource for CsvRecords {
    fn schema(&self) -> &Schema {
        &self.schema
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        let row = self
            .files
            .next_row()
            .map_err(|e| DataError::new(Location::default(), e))?;
        Ok(row.map(|values| {
            self.row += 1;
            Item::Row(Row {
                row: self.row,
                values: values
                    .into_iter()
                    .map(|v| v.map_or(Value::Null, Value::Text))
                    .collect(),
            })
        }))
    }

    fn name(&self) -> String {
        "CSV files".into()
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
}
