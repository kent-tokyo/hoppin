//! `hoppin replace-plan` / `hoppin replace`: pick monthly files for a period
//! and build the Snowflake replace ("洗い替え") plan. `replace-plan` prints it;
//! `replace --execute` runs it (see `replace_exec`).

use hoppin_core::rowfilter::{RowFilter, Rule};
use hoppin_core::unpivot::{LabelFormat, Unpivot};
use std::collections::HashSet;

use hoppin_csv::CsvOptions;
use hoppin_excel::ExcelOptions;
use std::path::Path;

use hoppin_core::MonthSet;
use hoppin_core::notify::NotifyConfig;
use hoppin_core::period::{
    Granularity, NameRule, PeriodFile, current_date, missing_months, select_files_by,
};
use hoppin_core::{Period, PeriodSpec};
use hoppin_snowflake::replace::plan_replace_existing;
use hoppin_snowflake::{LoadMeta, PeriodColumn, ReplacePlan, ReplaceTarget, plan_replace};

use crate::load_columns::{AddColumn, Resolved};

pub const HELP: &str = "\
hoppin replace-plan: show what a period replace load would do (dry run)

Usage:
  hoppin replace-plan --table DB.SCHEMA.TABLE (--month-column COL | --date-column COL)
                      --columns A,B,C --period SPEC [options] <files...>

Period SPEC (comma-separated):
  202611 / 2026-11        one month
  2026                    one year
  this-month, last-month  relative to today (daily jobs)
  this-year, last-year
  last-N-months           this month and the N-1 months before it
  20261216 / 2026-12-16   one day (needs --date-column; files named with YYYYMMDD)
  today, yesterday        relative to today
  last-N-days             today and the N-1 days before it
  Days and months cannot be mixed in one SPEC.

Run it (hoppin replace … --execute):
  --profile               print Snowflake timing data as JSON to stderr.
  --profile-output PATH   also save timing data to PATH.
  --existing-work-table DB.SCHEMA.TABLE   use precreated work and history tables without DDL.
  --execute               connect to Snowflake and run the plan (default: print it).
                          Connection settings come from HOPPIN_SNOWFLAKE_* variables.
  --connection NAME       use the HOPPIN_SNOWFLAKE_NAME_* variables instead
  --job NAME              job name used in notifications
  --skip-unchanged        do nothing if the last successful load into the table
                          replaced the same months from files with the same content
                          (SHA-256, recorded in the load history)
  --notify URL / --notify-success URL / --notify-failure URL
                          webhook for the result (Slack / Teams compatible)
  --stage @DB.SCHEMA.STAGE --stage-url s3://bucket/folder
                          bulk load: write the rows as gzip CSV files to the
                          folder behind this external stage and load them with
                          COPY INTO (much faster than INSERT for large files).
                          The files are deleted afterwards. The folder is
                          s3:// (AWS_* variables), az://container/folder
                          (AZURE_STORAGE_* variables) or gs://bucket/folder
                          (GOOGLE_APPLICATION_CREDENTIALS).

CSV / TSV files (plain or .gz):
  --encoding ENC          utf-8, cp932, gb18030, big5, cp949, windows-1250, ... (default: detect)
  --null VALUE            text read as NULL; repeat for several
                          (default: empty, NULL, null, \\N)
  --decimal, --date-order, --locale
                          European number and date formats (1.234,56,
                          16.12.2026; `hoppin db load` only, see `hoppin inspect --help`)

Excel files (.xlsx, .xlsm, .xlsb, .xls, .ods) are read like `hoppin inspect`:
  --sheet NAME|N          sheet to read (default: the first)
  --header-row auto|none|N  row with the column names (default auto: skips title rows)
  --header-rows N         the header has N rows; names are joined with _
  --data-start N          first data row
  --range B3:F200         read only these cells
  --merged keep|fill      fill merged cells with their value
  --skip-hidden           leave out hidden rows and columns
  --xls-codepage N        code page of old .xls files (932, 936, 949, 950)
  --password-env VAR      password of an encrypted workbook, from the environment
  --max-cells N / --max-memory SIZE   limits for very large workbooks

Columns (--columns, comma-separated, in the target's names):
  A,B,C                   read each from the file column with the same name;
                          the order of the file's columns does not matter
  sales_no=売上番号       read the target column sales_no from the file column 売上番号
  sales_no=#2             read it from the file's 2nd column
  --match-columns MODE    name (default): match columns by header name
                          position: column N of --columns is the file's column N
                          (TARGET=FILE_COLUMN entries still match by name)
  --sum-columns, --month-column and --date-column use the target's names.

Options:
  --add-column NAME=VALUE add a column that is not in the files; every row gets the
                          value (repeat for several). VALUE is one of:
                            now / now(ZONE)        time of the run, 2026-12-17 08:30:00
                            now-tz / now-tz(ZONE)  the same with its offset,
                                                   2026-12-17 08:30:00 +08:00
                                                   (for TIMESTAMP_TZ columns)
                            today / today(ZONE)    date of the run, 2026-12-17
                            file                   source file name (売上_202611.xlsx)
                            path                   source file path as given
                            sheet                  sheet name (NULL for CSV files)
                            load-id                the run's load id (see --load-id)
                            text:VALUE             a fixed text, e.g. text:東京支店
                          ZONE is like --tz: Asia/Shanghai, 北京时间, JST, UTC,
                          +08:00 (default: --tz / HOPPIN_TZ, else this computer's
                          time zone). One run gives every row the same time.
  --sum-columns A,B       numeric columns whose totals must match: the exact total
                          read from the files = the stage = the target after the
                          load (row counts are always checked). Amounts written as
                          1,234 / ▲234 / (234) / ¥1,234 load as numbers; any
                          other text in these columns stops the load
  --skip-rows RULE        leave out rows while reading the files (repeatable):
                            店舗=合計       the value is 合計
                            区分=返品|テスト one of several values
                            売上番号=       the value is empty (total lines often
                                            have no code)
                            品名~小計       the value contains 小計
                          the column may be one that is not loaded
  --skip-total-rows       leave out total and subtotal lines of reports: any cell
                          that is, or ends with, 合計 / 小計 / 総計 / 計, 合计 / 小计 /
                          总计 / 總計, 합계 / 소계 / 총계, Total / Subtotal
                          (【小計】, 東京都 小計 and 11月合計 too). Skipped rows are
                          counted, and the first few are listed after the load
  --unpivot COLS          turn columns into rows, for reports with one column per
                          month: COLS is a list (4月,5月,6月) or a range in the
                          file's order (2026年4月..2027年3月)
  --unpivot-to NAME,VALUE the two new columns: one for the column names, one for
                          the values (--unpivot-to 対象月,金額). When NAME is the
                          --month-column (or --date-column), names such as
                          2026年4月, 令和8年4月, 2026/04 or 2026년 4월 become 202604
                          (or 2026-04-01), and only the months being loaded are
                          kept, so a report that also shows earlier months
                          replaces just this month. --columns names the columns
                          after the unpivot (店舗,対象月,金額)
  --unpivot-keep-empty    load empty cells as NULL rows (default: leave them out,
                          counted)
  --max-change PCT        before deleting anything, compare each month with the rows
                          already in the table: stop when its row count (or a
                          --sum-columns total) differs by more than PCT percent,
                          e.g. --max-change 30 stops when 12,000 rows would become
                          3,000. Catches truncated files and files from another
                          month. Months not in the table yet are not compared.
  --history-table NAME    load history table (default: <DB.SCHEMA>.HOPPIN_LOAD_HISTORY)
  --tz ZONE               time zone for relative periods (today, this-month, ...):
                          Asia/Tokyo, Asia/Shanghai, Asia/Taipei, Asia/Seoul, JST,
                          日本時間, 北京时间, or an offset like +09:00
                          (default: HOPPIN_TZ, else this computer's time zone;
                          --tz-offset / HOPPIN_TZ_OFFSET are the same)
  --today YYYYMM[DD]      pretend this is the current month or day (for testing schedules)
  --load-id ID            id recorded in the history table
                          (default: unique per run, e.g. hoppin-202611-20261216T073500Z-1a2b3c4d)
  --period-from-name RULE file names with several months (売上_202610_修正202611.csv):
                          strict (default: stop), first, last, or
                          pattern:<name>, e.g. pattern:売上_{YYYYMM}_*.csv
                          (pattern:売上_{YYYYMMDD}_*.csv for days)
  --skip-unrecognized     ignore files with no YYYYMM (YYYYMMDD for days) in their
                          name (default: stop)
  --allow-delete-all      allow a run that only deletes (every selected month has no file;
                          needed with --on-missing delete), and an --execute run that
                          deletes months with no file after --skip-unrecognized
                          excluded files
  --on-missing MODE       what to do with a month (or day) that has no file:
                            skip   (default) leave that month as it is, load the others
                            error  stop without loading anything
                            delete delete that month's rows (--allow-missing is the same)
  --same-month MODE       several files for one month (e.g. one per store):
                            all    (default) load them together
                            error  stop
";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum OnMissing {
    #[default]
    Skip,
    Error,
    Delete,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum SameMonth {
    #[default]
    All,
    Error,
}

#[derive(Default)]
struct Args {
    /// How to read Excel source files (`--sheet`, `--header-row`, ...).
    excel: ExcelOptions,
    /// How to read CSV / TSV source files (`--encoding`, `--null`).
    csv: CsvOptions,
    /// `--null` was given (it replaces the default NULL markers).
    nulls_given: bool,
    execute: bool,
    skip_unchanged: bool,
    profile: bool,
    profile_output: Option<String>,
    stage: Option<String>,
    stage_url: Option<String>,
    connection: Option<String>,
    job: Option<String>,
    notify: NotifyConfig,
    table: Option<String>,
    month_column: Option<String>,
    date_column: Option<String>,
    columns: Vec<String>,
    sum_columns: Vec<String>,
    max_change: Option<u32>,
    /// `--skip-rows` / `--skip-total-rows`.
    skip_rules: Vec<Rule>,
    unpivot_cols: Option<String>,
    unpivot_to: Option<String>,
    unpivot_keep_empty: bool,
    period: Option<String>,
    history_table: Option<String>,
    existing_work_table: Option<String>,
    tz_offset: Option<String>,
    today: Option<String>,
    load_id: Option<String>,
    skip_unrecognized: bool,
    name_rule: NameRule,
    allow_delete_all: bool,
    on_missing: OnMissing,
    same_month: SameMonth,
    /// `--match-columns position`.
    by_position: bool,
    /// `--columns` with the file column of each target column.
    column_map: crate::load_columns::ColumnMap,
    /// `--add-column NAME=VALUE`, in order.
    add_columns: Vec<AddColumn>,
    files: Vec<String>,
}

/// `--unpivot COLS --unpivot-to NAME,VALUE [--unpivot-keep-empty]`.
pub(crate) fn build_unpivot(
    cols: Option<&str>,
    to: Option<&str>,
    keep_empty: bool,
) -> Result<Option<Unpivot>, String> {
    match (cols, to) {
        (None, None) if !keep_empty => Ok(None),
        (None, _) => Err(
            "--unpivot-to and --unpivot-keep-empty go with --unpivot COLUMNS, \
             which names the columns to turn into rows (for example \
             --unpivot 2026年4月..2027年3月 --unpivot-to 対象月,金額)"
                .into(),
        ),
        (Some(c), t) => {
            let mut u = Unpivot::parse(c, t)?;
            u.keep_empty = keep_empty;
            Ok(Some(u))
        }
    }
}

/// `--max-change 30` or `30%`.
pub(crate) fn parse_max_change(v: &str) -> Result<u32, String> {
    let n = v.trim().trim_end_matches('%').trim();
    n.parse::<u32>().map_err(|_| {
        format!(
            "--max-change takes a whole percentage, such as --max-change 30 (stop when a month \
             changes by more than 30%); got {v:?}"
        )
    })
}

fn parse_args(raw: &[String]) -> Result<Option<Args>, String> {
    let mut a = Args {
        excel: crate::excel_cmd::default_options(),
        csv: crate::replace_exec::read_options(),
        ..Args::default()
    };
    let mut it = raw.iter();
    while let Some(arg) = it.next() {
        let mut val = |name: &str| {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{name} needs a value"))
        };
        if crate::notify::parse_flag(&mut a.notify, arg, || val(arg))? {
            continue;
        }
        match arg.as_str() {
            "-h" | "--help" => return Ok(None),
            "--execute" => a.execute = true,
            "--skip-unchanged" => a.skip_unchanged = true,
            "--profile" => a.profile = true,
            "--profile-output" => {
                a.profile = true;
                a.profile_output = Some(val(arg)?);
            }
            "--stage" => a.stage = Some(val(arg)?),
            "--stage-url" => a.stage_url = Some(val(arg)?),
            "--connection" => a.connection = Some(val(arg)?),
            "--skip-hidden" => a.excel.skip_hidden = true,
            "--password-env" => {
                a.excel.password = Some(crate::excel_cmd::password_from(&val(arg)?, |v| {
                    std::env::var(v).ok()
                })?)
            }
            s if crate::excel_cmd::is_excel_value_option(s) => {
                crate::excel_cmd::parse_excel_option(s, &val(arg)?, &mut a.excel)?;
            }
            "--encoding" => {
                let v = val(arg)?;
                a.csv.encoding = if v == "auto" {
                    None
                } else {
                    Some(v.parse().map_err(|e| format!("{arg}: {e}"))?)
                };
            }
            "--null" => {
                let v = val(arg)?;
                if !a.nulls_given {
                    a.csv.null_values.clear();
                    a.nulls_given = true;
                }
                a.csv.null_values.push(v);
            }
            s if crate::format_opts::is_format_option(s) => {
                crate::format_opts::apply(s, &val(arg)?, &mut a.csv.format)?;
            }
            "--job" => a.job = Some(val(arg)?),
            "--table" => a.table = Some(val(arg)?),
            "--month-column" => a.month_column = Some(val(arg)?),
            "--date-column" => a.date_column = Some(val(arg)?),
            "--columns" => {
                let map = crate::load_columns::ColumnMap::parse(&val(arg)?)?;
                a.columns = map.targets.clone();
                a.column_map = map;
            }
            "--period" => a.period = Some(val(arg)?),
            "--sum-columns" => {
                a.sum_columns = val(arg)?
                    .split(',')
                    .map(|c| c.trim().to_string())
                    .filter(|c| !c.is_empty())
                    .collect()
            }
            "--max-change" => a.max_change = Some(parse_max_change(&val(arg)?)?),
            "--history-table" => a.history_table = Some(val(arg)?),
            "--existing-work-table" => a.existing_work_table = Some(val(arg)?),
            "--tz" | "--tz-offset" => a.tz_offset = Some(val(arg)?),
            "--today" => a.today = Some(val(arg)?),
            "--match-columns" => a.by_position = crate::load_columns::parse_match(&val(arg)?)?,
            "--add-column" => a.add_columns.push(crate::load_columns::parse(&val(arg)?)?),
            "--load-id" => a.load_id = Some(val(arg)?),
            "--allow-missing" => a.on_missing = OnMissing::Delete,
            "--skip-unrecognized" => a.skip_unrecognized = true,
            "--skip-rows" => a.skip_rules.push(Rule::parse(&val(arg)?)?),
            "--unpivot" => a.unpivot_cols = Some(val(arg)?),
            "--unpivot-to" => a.unpivot_to = Some(val(arg)?),
            "--unpivot-keep-empty" => a.unpivot_keep_empty = true,
            "--skip-total-rows" => {
                if !a.skip_rules.contains(&Rule::Totals) {
                    a.skip_rules.push(Rule::Totals);
                }
            }
            "--period-from-name" => {
                a.name_rule = NameRule::parse(&val(arg)?).map_err(|e| format!("{arg}: {e}"))?
            }
            "--allow-delete-all" => a.allow_delete_all = true,
            "--same-month" => {
                a.same_month = match val(arg)?.as_str() {
                    "all" => SameMonth::All,
                    "error" => SameMonth::Error,
                    v => return Err(format!("--same-month must be all or error (got {v})")),
                }
            }
            "--on-missing" => {
                a.on_missing = match val(arg)?.as_str() {
                    "skip" => OnMissing::Skip,
                    "error" => OnMissing::Error,
                    "delete" => OnMissing::Delete,
                    v => {
                        return Err(format!(
                            "--on-missing must be skip, error or delete (got {v})"
                        ));
                    }
                }
            }
            s if s.starts_with("--") => return Err(format!("unknown option {s}")),
            _ => a.files.push(arg.clone()),
        }
    }
    Ok(Some(a))
}

/// Unique id for one run: `hoppin-<periods>-<UTC time>-<random>`.
fn new_run_id(label: &str) -> String {
    use std::hash::BuildHasher;
    let now = chrono::Utc::now();
    let salt = std::collections::hash_map::RandomState::new()
        .hash_one((now.timestamp_nanos_opt(), std::process::id()));
    format!(
        "hoppin-{label}-{}-{:08x}",
        now.format("%Y%m%dT%H%M%SZ"),
        salt & 0xffff_ffff
    )
}

/// Normalize a path for duplicate detection: the real path when the file
/// exists, otherwise a cleaned-up spelling (separators, `.` segments).
fn normalize_path(p: &str) -> String {
    if let Ok(real) = std::fs::canonicalize(p) {
        return real.to_string_lossy().into_owned();
    }
    let unified = p.replace('\\', "/");
    let absolute = unified.starts_with('/');
    let parts: Vec<&str> = unified
        .split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .collect();
    let joined = parts.join("/");
    if absolute {
        format!("/{joined}")
    } else {
        joined
    }
}

/// This computer's current UTC offset in minutes.
fn local_offset_minutes() -> i32 {
    chrono::Local::now().offset().local_minus_utc() / 60
}

/// An external stage and the S3 folder it reads (`--stage`, `--stage-url`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageTarget {
    /// `@DB.SCHEMA.STAGE`, optionally with a folder of the stage.
    pub stage: String,
    /// `s3://bucket/folder`, `az://container/folder` or `gs://bucket/folder`,
    /// the same place as the stage's URL (and folder).
    pub url: String,
}

/// `--stage` and `--stage-url` go together.
fn stage_target(stage: Option<&str>, url: Option<&str>) -> Result<Option<StageTarget>, String> {
    let example = "--stage @SALES.PUBLIC.HOPPIN_STAGE --stage-url s3://my-bucket/hoppin";
    match (stage, url) {
        (None, None) => Ok(None),
        (Some(_), None) | (None, Some(_)) => Err(format!(
            "--stage and --stage-url go together: the external stage, and the storage folder \
             its URL points at (for example {example})"
        )),
        (Some(stage), Some(url)) => {
            let stage = stage.trim().trim_end_matches('/');
            let url = url.trim().trim_end_matches('/');
            if !stage.starts_with('@') || stage.len() < 2 {
                return Err(format!(
                    "--stage {stage:?}: write the stage name with @, for example {example}"
                ));
            }
            if stage.contains(['\'', ' ', ';']) {
                return Err(format!(
                    "--stage {stage:?}: a stage name has no quotes, spaces or semicolons"
                ));
            }
            let known = ["s3://", "az://", "gs://"].iter().any(|scheme| {
                url.strip_prefix(scheme)
                    .is_some_and(|rest| !rest.is_empty())
            });
            if !known {
                return Err(format!(
                    "--stage-url {url:?}: give the folder of the stage as s3://, az:// or gs://, \
                     for example {example}"
                ));
            }
            Ok(Some(StageTarget {
                stage: stage.to_string(),
                url: url.to_string(),
            }))
        }
    }
}

/// What the plan decided, for screens that show it (the web UI).
#[derive(Debug, Default, Clone)]
pub struct Review {
    /// Every selected month (`YYYYMM`), oldest first.
    pub months: Vec<String>,
    /// `YYYYMM` of the run.
    pub run_month: String,
    /// Files to load with their month.
    pub picked: Vec<(String, String)>,
    /// Files without a month in the name, excluded.
    pub unknown: Vec<String>,
    /// Months deleted without new data (`--on-missing delete`).
    pub cleared: Vec<String>,
    /// The same file given twice, ignored.
    pub duplicates: Vec<String>,
}

/// Everything needed to print or execute a replace load.
pub struct Prepared {
    pub review: Review,
    /// Dry-run report and SQL.
    pub text: String,
    /// `None` when there is nothing to do.
    pub plan: Option<ReplacePlan>,
    pub table: String,
    /// Target columns read from the files, in load order.
    pub columns: Vec<String>,
    /// The file column (header name) of each of `columns`.
    pub sources: Vec<String>,
    /// Columns added to every row (`--add-column`), loaded after `columns`.
    pub added: Vec<Resolved>,
    /// Source files to load, oldest month first.
    pub files: Vec<String>,
    pub skipped: Vec<String>,
    pub execute: bool,
    pub skip_unchanged: bool,
    pub profile: bool,
    pub profile_output: Option<String>,
    /// `--stage` and `--stage-url`: load through this external stage.
    pub stage: Option<StageTarget>,
    /// `--connection`: the named Snowflake connection to run on.
    pub connection: Option<String>,
    pub job: Option<String>,
    pub notify: NotifyConfig,
    /// How to read Excel source files.
    pub excel: ExcelOptions,
    /// How to read CSV / TSV source files.
    pub csv: CsvOptions,
    /// Rows left out of the files (`--skip-rows`, `--skip-total-rows`).
    pub row_filter: RowFilter,
    /// Columns turned into rows (`--unpivot`).
    pub unpivot: Option<Unpivot>,
    /// The plan's inputs, so other databases can build their own plan
    /// (`hoppin db load`). `None` when there is nothing to do.
    pub inputs: Option<PlanInputs>,
    /// The dry-run report without the SQL.
    pub header: String,
}

/// What [`prepare`] decided: the target, the months to load and the run's
/// metadata.
#[derive(Debug, Clone)]
pub struct PlanInputs {
    pub target: ReplaceTarget,
    pub months: MonthSet,
    pub meta: LoadMeta,
    /// `--history-table` was given (otherwise the Snowflake default name).
    pub history_given: bool,
    pub existing_tables: bool,
}

/// `hoppin replace-plan`: the dry-run text.
pub fn run(raw: &[String]) -> Result<String, String> {
    prepare(raw).map(|p| p.text)
}

/// Parse arguments, pick files and build the plan. `Ok(None)` for `--help`.
pub fn prepare(raw: &[String]) -> Result<Prepared, String> {
    let Some(mut a) = parse_args(raw)? else {
        return Ok(Prepared {
            review: Review::default(),
            text: HELP.to_string(),
            plan: None,
            table: String::new(),
            columns: Vec::new(),
            sources: Vec::new(),
            added: Vec::new(),
            files: Vec::new(),
            skipped: Vec::new(),
            execute: false,
            skip_unchanged: false,
            profile: false,
            profile_output: None,
            stage: None,
            connection: None,
            job: None,
            notify: NotifyConfig::default(),
            excel: ExcelOptions::default(),
            csv: CsvOptions::default(),
            row_filter: RowFilter::default(),
            unpivot: None,
            inputs: None,
            header: HELP.to_string(),
        });
    };
    if a.by_position {
        a.column_map = std::mem::take(&mut a.column_map).by_position();
    }
    let table = a.table.ok_or("--table is required")?;
    let stage = stage_target(a.stage.as_deref(), a.stage_url.as_deref())?;
    let period_column = match (a.month_column, a.date_column) {
        (Some(c), None) => PeriodColumn::YearMonthText(c),
        (None, Some(c)) => PeriodColumn::Date(c),
        _ => return Err("give exactly one of --month-column or --date-column".into()),
    };
    let spec =
        PeriodSpec::parse(&a.period.ok_or("--period is required")?).map_err(|e| e.to_string())?;
    let granularity = spec.granularity();
    let days = granularity == Granularity::Day;
    if days && let PeriodColumn::YearMonthText(c) = &period_column {
        return Err(format!(
            "--period selects days: replacing single days needs --date-column; \
             --month-column {c} holds YYYYMM months"
        ));
    }
    if let Some(g) = a.name_rule.granularity()
        && g != granularity
    {
        return Err(format!(
            "--period-from-name: the pattern reads {{{}}} but --period selects {}s \
             (use {{{}}} in the pattern)",
            g.token(),
            granularity.name(),
            granularity.token()
        ));
    }
    // The time zone for relative periods, also the default for --add-column now.
    let given = match a.tz_offset.clone() {
        Some(v) => Some(("--tz", v)),
        None => ["HOPPIN_TZ", "HOPPIN_TZ_OFFSET"]
            .into_iter()
            .find_map(|k| std::env::var(k).ok().map(|v| (k, v))),
    };
    let zone = given
        .map(|(from, v)| crate::tz::parse_zone(&v).map_err(|e| format!("{from}: {e}")))
        .transpose()?;
    let run_date = run_date(a.today.as_deref(), days, zone)?;
    let months = spec.resolve_on(run_date);
    // Words for messages: "month" / "YYYYMM" or "day" / "YYYYMMDD".
    let unit = granularity.name();

    for (flag, list) in [("--columns", &a.columns), ("--sum-columns", &a.sum_columns)] {
        let mut seen = HashSet::new();
        if let Some(c) = list.iter().find(|c| !seen.insert(c.as_str())) {
            return Err(format!("{flag}: column {c:?} is listed more than once"));
        }
    }
    let period_name = match &period_column {
        PeriodColumn::YearMonthText(c) | PeriodColumn::Date(c) => c.as_str(),
    };
    crate::load_columns::check(
        &a.add_columns,
        &a.columns,
        &a.sum_columns,
        Some(period_name),
    )?;

    let Selected {
        picked,
        unknown,
        duplicates,
    } = choose_files(
        &crate::csv_cmd::expand_patterns(&a.files, false)?,
        &months,
        &a.name_rule,
        a.skip_unrecognized,
        days,
    )?;
    let missing = missing_months(&months, &picked);
    let list = |ms: &[Period]| ms.iter().map(|m| m.key()).collect::<Vec<_>>().join(", ");
    let (load_months, skipped) = match a.on_missing {
        _ if missing.is_empty() => (months.clone(), Vec::new()),
        OnMissing::Error => {
            return Err(format!(
                "no file for {unit}(s) {} — stopping without loading. \
                 Use --on-missing skip to load the other {unit}s.",
                list(&missing)
            ));
        }
        OnMissing::Skip => (
            MonthSet::new(
                months
                    .months()
                    .iter()
                    .copied()
                    .filter(|m| !missing.contains(m)),
            ),
            missing.clone(),
        ),
        OnMissing::Delete => (
            MonthSet::new(
                months
                    .months()
                    .iter()
                    .copied()
                    .filter(|m| !missing.contains(m)),
            ),
            Vec::new(),
        ),
    };
    let cleared = if a.on_missing == OnMissing::Delete {
        missing.clone()
    } else {
        Vec::new()
    };

    let review = Review {
        months: months.months().iter().map(|m| m.key()).collect(),
        run_month: format!("{:04}{:02}", run_date.0, run_date.1),
        picked: picked
            .iter()
            .map(|f| (f.path.clone(), f.month.key()))
            .collect(),
        unknown: unknown.clone(),
        cleared: cleared.iter().map(|m| m.key()).collect(),
        duplicates: duplicates.clone(),
    };

    // Several files for one month (for example one per store) are loaded
    // together, unless --same-month error asks to stop.
    let mut per_month: Vec<(Period, Vec<&str>)> = Vec::new();
    for f in &picked {
        match per_month.iter_mut().find(|(m, _)| *m == f.month) {
            Some((_, v)) => v.push(&f.path),
            None => per_month.push((f.month, vec![&f.path])),
        }
    }
    let multi: Vec<&(Period, Vec<&str>)> = per_month.iter().filter(|(_, v)| v.len() > 1).collect();
    if a.same_month == SameMonth::Error && !multi.is_empty() {
        let detail: Vec<String> = multi
            .iter()
            .map(|(m, v)| format!("{m}: {}", v.join(", ")))
            .collect();
        return Err(format!(
            "several files for the same month ({}) — stopping. \
             Use --same-month all to load them together.",
            detail.join("; ")
        ));
    }

    let mut out = dry_run_header(&Header {
        skip_rules: &a.skip_rules,
        on_missing: a.on_missing,
        execute: a.execute,
        allow_delete_all: a.allow_delete_all,
        months: &months,
        run_date,
        days,
        picked: &picked,
        duplicates: &duplicates,
        unknown: &unknown,
        skipped: &skipped,
        missing: &missing,
        cleared: &cleared,
        multi: &multi,
    })?;
    let skipped_keys: Vec<String> = skipped.iter().map(|m| m.key()).collect();
    if load_months.is_empty() && cleared.is_empty() {
        out.push_str(&format!(
            "-- nothing to load: no file for any selected {unit}\n"
        ));
        return Ok(Prepared {
            review,
            header: out.clone(),
            inputs: None,
            text: out,
            plan: None,
            table,
            columns: a.columns,
            sources: a.column_map.sources,
            added: Vec::new(),
            files: Vec::new(),
            skipped: skipped_keys,
            execute: a.execute,
            skip_unchanged: a.skip_unchanged,
            profile: a.profile,
            profile_output: a.profile_output,
            stage: stage.clone(),
            connection: a.connection,
            job: a.job,
            notify: a.notify,
            excel: a.excel.clone(),
            csv: a.csv.clone(),
            row_filter: RowFilter::new(a.skip_rules.clone()),
            unpivot: None,
        });
    }
    if load_months.is_empty() && !a.allow_delete_all {
        return Err(format!(
            "no file for any selected {unit} ({}) — with --on-missing delete this would only \
             delete data. Pass --allow-delete-all if that is intended.",
            months.label()
        ));
    }

    let unpivot = unpivot_for_load(
        build_unpivot(
            a.unpivot_cols.as_deref(),
            a.unpivot_to.as_deref(),
            a.unpivot_keep_empty,
        )?,
        &period_column,
        days,
        &load_months,
    )?;
    if let Some(u) = &unpivot {
        out.push_str(&unpivot_note(u));
    }
    let history_given = a.history_table.is_some();
    let history_table = a
        .history_table
        .unwrap_or_else(|| match table.rsplit_once('.') {
            Some((prefix, _)) => format!("{prefix}.HOPPIN_LOAD_HISTORY"),
            None => "HOPPIN_LOAD_HISTORY".into(),
        });
    let target = ReplaceTarget {
        table: table.clone(),
        period_column,
        // Columns read from the files, then the added ones.
        columns: a
            .columns
            .iter()
            .cloned()
            .chain(a.add_columns.iter().map(|c| c.name.clone()))
            .collect(),
        history_table,
        sum_columns: a.sum_columns,
        max_change: a.max_change,
    };
    let load_id = a.load_id.unwrap_or_else(|| new_run_id(&months.label()));
    let source_files: Vec<String> = picked.iter().map(|f| f.path.clone()).collect();
    // --skip-unchanged must know the hashes before the run. Otherwise they
    // are computed while the files are read for loading (one read, not two),
    // and dry runs don't read the files at all.
    let source_hashes = if a.execute && a.skip_unchanged {
        hash_files(&source_files)?
    } else {
        Vec::new()
    };
    let meta = LoadMeta {
        load_id,
        source_hashes,
        source_files,
        read_options: crate::replace_exec::read_options_label(
            &a.csv,
            &a.excel,
            &a.skip_rules,
            unpivot.as_ref(),
        ) + &a.column_map.label()
            + &crate::load_columns::label(&a.add_columns),
        skipped,
        cleared,
    };
    let plan = match &a.existing_work_table {
        Some(work) => plan_replace_existing(&target, &load_months, &meta, work),
        None => plan_replace(&target, &load_months, &meta),
    }
    .map_err(|e| e.to_string())?;
    // Every row of this run gets the same time.
    let added =
        crate::load_columns::resolve(&a.add_columns, chrono::Utc::now(), zone, &meta.load_id);
    out.push_str(&a.column_map.report());
    out.push_str(&crate::load_columns::report(&added));
    let header = out.clone();
    out.push_str(&match &stage {
        Some(t) => format!(
            "-- load: rows written as gzip CSV files to {}/<folder of this run>/, loaded with \
             COPY INTO through {} and deleted afterwards\n",
            t.url, t.stage
        ),
        None => "-- load: INSERT statements (--stage and --stage-url load large files faster \
                 with COPY INTO)\n"
            .to_string(),
    });
    out.push_str(&plan.to_sql_script());
    let inputs = PlanInputs {
        target,
        months: load_months,
        meta: meta.clone(),
        history_given,
        existing_tables: a.existing_work_table.is_some(),
    };
    Ok(Prepared {
        review,
        header,
        inputs: Some(inputs),
        text: out,
        plan: Some(plan),
        table,
        columns: a.columns,
        sources: a.column_map.sources,
        added,
        files: meta.source_files,
        skipped: skipped_keys,
        execute: a.execute,
        skip_unchanged: a.skip_unchanged,
        profile: a.profile,
        profile_output: a.profile_output,
        stage,
        connection: a.connection,
        job: a.job,
        notify: a.notify,
        excel: a.excel,
        csv: a.csv,
        row_filter: RowFilter::new(a.skip_rules),
        unpivot,
    })
}

/// The day the run counts as today (`--today`, or the clock in `zone`).
fn run_date(
    today: Option<&str>,
    days: bool,
    zone: Option<crate::tz::Zone>,
) -> Result<(u16, u8, u8), String> {
    Ok(match today {
        Some(t) => match Period::parse(t).map_err(|e| e.to_string())? {
            Period::Day { year, month, day } => (year, month, day),
            Period::Month { year, month } if !days => (year, month, 1),
            _ if days => return Err("--today must be a day (YYYYMMDD) for day periods".into()),
            Period::Year(_) | Period::Month { .. } => {
                return Err("--today must be a month (YYYYMM) or a day (YYYYMMDD)".into());
            }
        },
        None => current_date(zone.map_or_else(local_offset_minutes, |z| z.offset_minutes_now())),
    })
}

/// The input files of a run, sorted out by the period in their names.
struct Selected {
    picked: Vec<PeriodFile>,
    unknown: Vec<String>,
    duplicates: Vec<String>,
}

fn choose_files(
    all: &[String],
    months: &MonthSet,
    name_rule: &NameRule,
    skip_unrecognized: bool,
    days: bool,
) -> Result<Selected, String> {
    let (unit, tok) = if days {
        (Granularity::Day.name(), Granularity::Day.token())
    } else {
        (Granularity::Month.name(), Granularity::Month.token())
    };
    // The same file given twice (e.g. by overlapping globs) is loaded once.
    let mut files: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::with_capacity(all.len());
    let mut duplicates: Vec<String> = Vec::new();
    for f in all {
        if seen.insert(normalize_path(f)) {
            files.push(f.clone());
        } else {
            duplicates.push(f.clone());
        }
    }

    let sel = select_files_by(files.iter().map(String::as_str), months, name_rule);
    if !sel.ambiguous.is_empty() {
        let detail: Vec<String> = sel
            .ambiguous
            .iter()
            .map(|(f, ms)| {
                let ms: Vec<String> = ms.iter().map(|m| m.key()).collect();
                format!("{f} ({})", ms.join(", "))
            })
            .collect();
        return Err(format!(
            "file name(s) with more than one {unit}: {} — stopping. Choose how to read them \
             with --period-from-name first | last | pattern:<name with {{{tok}}}>.",
            detail.join("; ")
        ));
    }
    let (picked, unknown) = (sel.picked, sel.unknown);
    // A file whose month can't be read is not the same as a missing file:
    // treating it as missing could delete that month's rows.
    if !unknown.is_empty() {
        if unknown.len() == files.len() {
            return Err(format!(
                "cannot read a {tok} {unit} from any input file name ({}) — stopping. \
                 Rename the files, e.g. {}.",
                unknown.join(", "),
                if days {
                    "売上明細表_20261216.xlsx"
                } else {
                    "売上明細表_202611.xlsx"
                }
            ));
        }
        if !skip_unrecognized {
            return Err(format!(
                "cannot read a {tok} {unit} from file name(s): {} — stopping. \
                 Rename them, or pass --skip-unrecognized to ignore them.",
                unknown.join(", ")
            ));
        }
    }
    Ok(Selected {
        picked,
        unknown,
        duplicates,
    })
}

/// What the report at the top of a dry run tells about.
struct Header<'a> {
    skip_rules: &'a [Rule],
    on_missing: OnMissing,
    execute: bool,
    allow_delete_all: bool,
    months: &'a MonthSet,
    run_date: (u16, u8, u8),
    days: bool,
    picked: &'a [PeriodFile],
    duplicates: &'a [String],
    unknown: &'a [String],
    skipped: &'a [Period],
    missing: &'a [Period],
    cleared: &'a [Period],
    multi: &'a [&'a (Period, Vec<&'a str>)],
}

fn dry_run_header(h: &Header) -> Result<String, String> {
    let &Header {
        skip_rules,
        on_missing,
        execute,
        allow_delete_all,
        months,
        run_date,
        days,
        picked,
        duplicates,
        unknown,
        skipped,
        missing,
        cleared,
        multi,
    } = h;
    let (unit, tok) = if days {
        (Granularity::Day.name(), Granularity::Day.token())
    } else {
        (Granularity::Month.name(), Granularity::Month.token())
    };
    let list = |ms: &[Period]| ms.iter().map(|m| m.key()).collect::<Vec<_>>().join(", ");
    let mut out = if days {
        format!(
            "-- days: {} (run date {:04}{:02}{:02})\n",
            months.label(),
            run_date.0,
            run_date.1,
            run_date.2
        )
    } else {
        format!(
            "-- months: {} (run month {:04}{:02})\n",
            months.label(),
            run_date.0,
            run_date.1
        )
    };
    for f in picked {
        out.push_str(&format!("-- file: {} ({})\n", f.path, f.month));
    }
    if !skip_rules.is_empty() {
        let rules: Vec<String> = skip_rules.iter().map(|r| r.to_string()).collect();
        out.push_str(&format!(
            "-- rows skipped while reading: {} (counted and listed after the load)\n",
            rules.join("; ")
        ));
    }
    for f in duplicates {
        out.push_str(&format!(
            "-- duplicate input ignored (same file given twice): {f}\n"
        ));
    }
    for f in unknown {
        out.push_str(&format!("-- skipped (no {tok} in name): {f}\n"));
    }
    if !skipped.is_empty() {
        out.push_str(&format!(
            "-- skipped {unit}(s) with no file, left unchanged: {}\n",
            list(skipped)
        ));
    }
    if on_missing == OnMissing::Delete {
        for m in missing {
            out.push_str(&format!(
                "-- WARNING: no file for {m}; its rows will be deleted\n"
            ));
        }
    }
    for (m, v) in multi {
        out.push_str(&format!("-- {m}: {} files loaded together\n", v.len()));
    }
    // An excluded file may be the missing month's file: deleting that month
    // could then remove data the user meant to load.
    if !unknown.is_empty() && !cleared.is_empty() {
        out.push_str(&format!(
            "-- CHECK BEFORE RUNNING:\n\
             --   excluded (no month in the name): {}\n\
             --   deleted without new data: {}\n\
             --   If an excluded file holds data for a deleted month, rename it or use \
             --period-from-name.\n",
            unknown.join(", "),
            list(cleared)
        ));
        if execute && !allow_delete_all {
            return Err(format!(
                "files were excluded ({}) and {unit}(s) {} would be deleted without new data \
                 — stopping. Check the dry run, then pass --allow-delete-all to run it.",
                unknown.join(", "),
                list(cleared)
            ));
        }
        if !execute {
            out.push_str("--   --execute will require --allow-delete-all for this run.\n");
        }
    }
    Ok(out)
}

/// `--unpivot`, set up so that column names that are months become the
/// period column of the months being loaded.
fn unpivot_for_load(
    mut unpivot: Option<Unpivot>,
    period_column: &PeriodColumn,
    days: bool,
    load_months: &MonthSet,
) -> Result<Option<Unpivot>, String> {
    if let Some(u) = &mut unpivot {
        let period_name = match period_column {
            PeriodColumn::YearMonthText(c) | PeriodColumn::Date(c) => c,
        };
        if &u.name_column == period_name {
            if days {
                return Err(format!(
                    "--unpivot-to {}: the unpivoted columns become months, but --period \
                     selects days; use months in --period (for example this-month)",
                    u.name_column
                ));
            }
            u.labels = match period_column {
                PeriodColumn::YearMonthText(_) => LabelFormat::YearMonth,
                PeriodColumn::Date(_) => LabelFormat::FirstDay,
            };
            // A report that also shows earlier months: only the months
            // being replaced are loaded.
            u.only = Some(
                load_months
                    .months()
                    .iter()
                    .map(|m| match (u.labels, m) {
                        (LabelFormat::FirstDay, Period::Month { year, month }) => {
                            format!("{year:04}-{month:02}-01")
                        }
                        _ => m.to_string(),
                    })
                    .collect(),
            );
        }
    }
    Ok(unpivot)
}

fn unpivot_note(u: &Unpivot) -> String {
    format!(
        "-- unpivot: {} → rows of {}, {}{}\n",
        match &u.columns {
            hoppin_core::unpivot::Columns::List(l) => l.join(", "),
            hoppin_core::unpivot::Columns::Range(x, y) => format!("{x}..{y}"),
        },
        u.name_column,
        u.value_column,
        if u.only.is_some() {
            " (only the months being loaded)"
        } else {
            ""
        }
    )
}

/// SHA-256 of each file (`sha256:<hex>`), for the load history and
/// `--skip-unchanged`. Empty when any file does not exist (dry runs of
/// planned file names); a file that exists but can't be read is an error.
fn hash_files(files: &[String]) -> Result<Vec<String>, String> {
    if !files.iter().all(|f| Path::new(f).is_file()) {
        return Ok(Vec::new());
    }
    files
        .iter()
        .map(|f| sha256_file(Path::new(f)).map_err(|e| format!("{f}: {e}")))
        .collect()
}

pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let mut out = String::from("sha256:");
    for b in hasher.finalize().iter() {
        out.push_str(&format!("{b:02x}"));
    }
    Ok(out)
}

#[cfg(test)]
#[path = "../tests/unit/replace_plan_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../tests/unit/replace_plan_formal_test.rs"]
mod formal_tests;
