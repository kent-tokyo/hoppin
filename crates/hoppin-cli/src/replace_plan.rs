//! `hoppin replace-plan` / `hoppin replace`: pick monthly files for a period
//! and build the Snowflake replace ("洗い替え") plan. `replace-plan` prints it;
//! `replace --execute` runs it (see `replace_exec`).

use std::path::Path;

use hoppin_core::MonthSet;
use hoppin_core::notify::NotifyConfig;
use hoppin_core::period::{current_month, missing_months, select_files};
use hoppin_core::{Period, PeriodSpec};
use hoppin_snowflake::{LoadMeta, PeriodColumn, ReplacePlan, ReplaceTarget, plan_replace};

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

Run it (hoppin replace … --execute):
  --execute               connect to Snowflake and run the plan (default: print it).
                          Connection settings come from HOPPIN_SNOWFLAKE_* variables.
  --job NAME              job name used in notifications
  --skip-unchanged        do nothing if the last successful load into the table
                          replaced the same months from files with the same content
                          (SHA-256, recorded in the load history)
  --notify URL / --notify-success URL / --notify-failure URL
                          webhook for the result (Slack / Teams compatible)

Options:
  --sum-columns A,B       numeric columns whose totals must match after the load
                          (row counts are always checked)
  --history-table NAME    load history table (default: <DB.SCHEMA>.HOPPIN_LOAD_HISTORY)
  --tz-offset +09:00      time zone for relative periods
                          (default: HOPPIN_TZ_OFFSET, else this computer's time zone)
  --today YYYYMM          pretend this is the current month (for testing schedules)
  --load-id ID            id recorded in the history table
                          (default: unique per run, e.g. hoppin-202611-20261216T073500Z-1a2b3c4d)
  --skip-unrecognized     ignore files with no YYYYMM in their name (default: stop)
  --allow-delete-all      allow a run that only deletes (every selected month has no file;
                          needed with --on-missing delete)
  --on-missing MODE       what to do with a month that has no file:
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
    execute: bool,
    skip_unchanged: bool,
    job: Option<String>,
    notify: NotifyConfig,
    table: Option<String>,
    month_column: Option<String>,
    date_column: Option<String>,
    columns: Vec<String>,
    sum_columns: Vec<String>,
    period: Option<String>,
    history_table: Option<String>,
    tz_offset: Option<String>,
    today: Option<String>,
    load_id: Option<String>,
    skip_unrecognized: bool,
    allow_delete_all: bool,
    on_missing: OnMissing,
    same_month: SameMonth,
    files: Vec<String>,
}

fn parse_args(raw: &[String]) -> Result<Option<Args>, String> {
    let mut a = Args::default();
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
            "--job" => a.job = Some(val(arg)?),
            "--table" => a.table = Some(val(arg)?),
            "--month-column" => a.month_column = Some(val(arg)?),
            "--date-column" => a.date_column = Some(val(arg)?),
            "--columns" => {
                a.columns = val(arg)?
                    .split(',')
                    .map(|c| c.trim().to_string())
                    .filter(|c| !c.is_empty())
                    .collect()
            }
            "--period" => a.period = Some(val(arg)?),
            "--sum-columns" => {
                a.sum_columns = val(arg)?
                    .split(',')
                    .map(|c| c.trim().to_string())
                    .filter(|c| !c.is_empty())
                    .collect()
            }
            "--history-table" => a.history_table = Some(val(arg)?),
            "--tz-offset" => a.tz_offset = Some(val(arg)?),
            "--today" => a.today = Some(val(arg)?),
            "--load-id" => a.load_id = Some(val(arg)?),
            "--allow-missing" => a.on_missing = OnMissing::Delete,
            "--skip-unrecognized" => a.skip_unrecognized = true,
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

/// Parse `+09:00`, `-05:30`, `+9` into minutes.
fn parse_offset(s: &str) -> Result<i32, String> {
    let err = || format!("invalid --tz-offset {s:?} (expected like +09:00)");
    let (sign, rest) = match s.as_bytes().first() {
        Some(b'+') => (1, &s[1..]),
        Some(b'-') => (-1, &s[1..]),
        _ => (1, s),
    };
    let (h, m) = rest.split_once(':').unwrap_or((rest, "0"));
    let h: i32 = h.parse().map_err(|_| err())?;
    let m: i32 = m.parse().map_err(|_| err())?;
    if !(0..=14).contains(&h) || !(0..60).contains(&m) {
        return Err(err());
    }
    Ok(sign * (h * 60 + m))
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

/// Everything needed to print or execute a replace load.
pub struct Prepared {
    /// Dry-run report and SQL.
    pub text: String,
    /// `None` when there is nothing to do.
    pub plan: Option<ReplacePlan>,
    pub table: String,
    /// Columns to read from each file, in load order.
    pub columns: Vec<String>,
    /// Source files to load, oldest month first.
    pub files: Vec<String>,
    pub skipped: Vec<String>,
    pub execute: bool,
    pub skip_unchanged: bool,
    pub job: Option<String>,
    pub notify: NotifyConfig,
}

/// `hoppin replace-plan`: the dry-run text.
pub fn run(raw: &[String]) -> Result<String, String> {
    prepare(raw).map(|p| p.text)
}

/// Parse arguments, pick files and build the plan. `Ok(None)` for `--help`.
pub fn prepare(raw: &[String]) -> Result<Prepared, String> {
    let Some(a) = parse_args(raw)? else {
        return Ok(Prepared {
            text: HELP.to_string(),
            plan: None,
            table: String::new(),
            columns: Vec::new(),
            files: Vec::new(),
            skipped: Vec::new(),
            execute: false,
            skip_unchanged: false,
            job: None,
            notify: NotifyConfig::default(),
        });
    };
    let table = a.table.ok_or("--table is required")?;
    let period_column = match (a.month_column, a.date_column) {
        (Some(c), None) => PeriodColumn::YearMonthText(c),
        (None, Some(c)) => PeriodColumn::Date(c),
        _ => return Err("give exactly one of --month-column or --date-column".into()),
    };
    let spec =
        PeriodSpec::parse(&a.period.ok_or("--period is required")?).map_err(|e| e.to_string())?;
    let today = match a.today {
        Some(t) => match Period::parse(&t).map_err(|e| e.to_string())? {
            Period::Month { year, month } => (year, month),
            Period::Year(_) => return Err("--today must be a month (YYYYMM)".into()),
        },
        None => {
            let off = a
                .tz_offset
                .or_else(|| std::env::var("HOPPIN_TZ_OFFSET").ok())
                .map(|s| parse_offset(&s))
                .transpose()?
                .unwrap_or_else(local_offset_minutes);
            current_month(off)
        }
    };
    let months = spec.resolve(today);

    // The same file given twice (e.g. by overlapping globs) is loaded once.
    let mut files: Vec<String> = Vec::new();
    // HashSet: O(n) for many files (a Vec was O(n²)).
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut duplicates: Vec<String> = Vec::new();
    for f in &a.files {
        if seen.insert(normalize_path(f)) {
            files.push(f.clone());
        } else {
            duplicates.push(f.clone());
        }
    }

    let (picked, unknown) = select_files(files.iter().map(String::as_str), &months);
    // A file whose month can't be read is not the same as a missing file:
    // treating it as missing could delete that month's rows.
    if !unknown.is_empty() {
        if unknown.len() == files.len() {
            return Err(format!(
                "cannot read a YYYYMM month from any input file name ({}) — stopping. \
                 Rename the files, e.g. 売上明細表_202611.xlsx.",
                unknown.join(", ")
            ));
        }
        if !a.skip_unrecognized {
            return Err(format!(
                "cannot read a YYYYMM month from file name(s): {} — stopping. \
                 Rename them, or pass --skip-unrecognized to ignore them.",
                unknown.join(", ")
            ));
        }
    }
    let missing = missing_months(&months, &picked);
    let list = |ms: &[Period]| ms.iter().map(|m| m.key()).collect::<Vec<_>>().join(", ");
    let (load_months, skipped) = match a.on_missing {
        _ if missing.is_empty() => (months.clone(), Vec::new()),
        OnMissing::Error => {
            return Err(format!(
                "no file for month(s) {} — stopping without loading. \
                 Use --on-missing skip to load the other months.",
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

    let mut out = format!(
        "-- months: {} (run month {:04}{:02})\n",
        months.label(),
        today.0,
        today.1
    );
    for f in &picked {
        out.push_str(&format!("-- file: {} ({})\n", f.path, f.month));
    }
    for f in &duplicates {
        out.push_str(&format!(
            "-- duplicate input ignored (same file given twice): {f}\n"
        ));
    }
    for f in &unknown {
        out.push_str(&format!("-- skipped (no YYYYMM in name): {f}\n"));
    }
    if !skipped.is_empty() {
        out.push_str(&format!(
            "-- skipped month(s) with no file, left unchanged: {}\n",
            list(&skipped)
        ));
    }
    if a.on_missing == OnMissing::Delete {
        for m in &missing {
            out.push_str(&format!(
                "-- WARNING: no file for {m}; its rows will be deleted\n"
            ));
        }
    }
    for (m, v) in &multi {
        out.push_str(&format!("-- {m}: {} files loaded together\n", v.len()));
    }
    let skipped_keys: Vec<String> = skipped.iter().map(|m| m.key()).collect();
    if load_months.is_empty() && cleared.is_empty() {
        out.push_str("-- nothing to load: no file for any selected month\n");
        return Ok(Prepared {
            text: out,
            plan: None,
            table,
            columns: a.columns,
            files: Vec::new(),
            skipped: skipped_keys,
            execute: a.execute,
            skip_unchanged: a.skip_unchanged,
            job: a.job,
            notify: a.notify,
        });
    }
    if load_months.is_empty() && !a.allow_delete_all {
        return Err(format!(
            "no file for any selected month ({}) — with --on-missing delete this would only \
             delete data. Pass --allow-delete-all if that is intended.",
            months.label()
        ));
    }

    let history_table = a
        .history_table
        .unwrap_or_else(|| match table.rsplit_once('.') {
            Some((prefix, _)) => format!("{prefix}.HOPPIN_LOAD_HISTORY"),
            None => "HOPPIN_LOAD_HISTORY".into(),
        });
    let target = ReplaceTarget {
        table: table.clone(),
        period_column,
        columns: a.columns.clone(),
        history_table,
        sum_columns: a.sum_columns,
    };
    let load_id = a.load_id.unwrap_or_else(|| new_run_id(&months.label()));
    let source_files: Vec<String> = picked.iter().map(|f| f.path.clone()).collect();
    let source_hashes = hash_files(&source_files)?;
    let meta = LoadMeta {
        load_id,
        source_hashes,
        source_files,
        skipped,
        cleared,
    };
    let plan = plan_replace(&target, &load_months, &meta).map_err(|e| e.to_string())?;
    out.push_str(&plan.to_sql_script());
    Ok(Prepared {
        text: out,
        plan: Some(plan),
        table,
        columns: a.columns,
        files: meta.source_files,
        skipped: skipped_keys,
        execute: a.execute,
        skip_unchanged: a.skip_unchanged,
        job: a.job,
        notify: a.notify,
    })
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

fn sha256_file(path: &Path) -> std::io::Result<String> {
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
mod tests {
    use super::*;

    fn args(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| x.to_string()).collect()
    }

    const BASE: [&str; 6] = [
        "--table",
        "DB.S.売上明細",
        "--month-column",
        "対象月",
        "--columns",
        "対象月,金額",
    ];

    #[test]
    fn daily_job_this_and_last_month() {
        let mut a = args(&BASE);
        a.extend(args(&[
            "--period",
            "this-month,last-month",
            "--today",
            "202701",
            "売上明細表_202611.xlsx",
            "売上明細表_202612.xlsx",
            "売上明細表_202701.xlsx",
        ]));
        let out = run(&a).unwrap();
        assert!(out.contains("-- months: 202612-202701"));
        assert!(out.contains("-- file: 売上明細表_202612.xlsx"));
        assert!(!out.contains("-- file: 売上明細表_202611.xlsx"));
        assert!(out.contains(r#"WHERE "対象月" IN ('202612', '202701')"#));
    }

    #[test]
    fn missing_months_skip_error_or_delete() {
        let mut a = args(&BASE);
        a.extend(args(&[
            "--period",
            "this-month,last-month",
            "--today",
            "202612",
            "売上明細表_202611.xlsx",
        ]));
        // Default: skip this month (no file yet), still load last month.
        let out = run(&a).unwrap();
        assert!(out.contains("left unchanged: 202612"), "{out}");
        assert!(out.contains(r#"DELETE FROM "DB"."S"."売上明細" WHERE "対象月" = '202611'"#));
        assert!(!out.contains("'202612')"));

        let mut e = a.clone();
        e.extend(args(&["--on-missing", "error"]));
        assert!(run(&e).unwrap_err().contains("202612"));

        let mut d = a.clone();
        d.push("--allow-missing".into());
        let out = run(&d).unwrap();
        assert!(out.contains("WARNING: no file for 202612"));
        assert!(
            out.contains(
                r#"DELETE FROM "DB"."S"."売上明細" WHERE "対象月" IN ('202611', '202612')"#
            )
        );
        // The cleared month is not required in the stage checks.
        assert!(out.contains(r#"NOT ("対象月" = '202611')"#), "{out}");
        assert!(out.contains("(VALUES ('202611'))"));

        // Only a cleared month: refused unless --allow-delete-all.
        let mut only = args(&BASE);
        only.extend(args(&["--period", "202610", "--on-missing", "delete"]));
        assert!(run(&only).unwrap_err().contains("--allow-delete-all"));
        only.push("--allow-delete-all".into());
        let out = run(&only).unwrap();
        assert!(out.contains(r#"WHERE "対象月" = '202610'"#));
        assert!(!out.contains("HOPPIN_STAGE"));
    }

    #[test]
    fn several_files_for_one_month() {
        let mut a = args(&BASE);
        a.extend(args(&[
            "--period",
            "202611",
            "本店_売上_202611.xlsx",
            "支店_売上_202611.xlsx",
        ]));
        let out = run(&a).unwrap();
        assert!(out.contains("202611: 2 files loaded together"));
        assert!(out.contains("支店_売上_202611.xlsx\n本店_売上_202611.xlsx"));
        a.extend(args(&["--same-month", "error"]));
        let err = run(&a).unwrap_err();
        assert!(
            err.contains("支店_売上_202611.xlsx, 本店_売上_202611.xlsx"),
            "{err}"
        );
    }

    #[test]
    fn chinese_names() {
        let a = args(&[
            "--table",
            "数据库.销售.銷售明細",
            "--date-column",
            "销售日期",
            "--columns",
            "销售日期,金額",
            "--period",
            "202611",
            "--load-id",
            "hoppin-202611",
            "销售明细_202611.xlsx",
        ]);
        let out = run(&a).unwrap();
        assert!(out.contains(r#"DELETE FROM "数据库"."销售"."銷售明細" WHERE "销售日期" >= '2026-11-01' AND "销售日期" < '2026-12-01'"#), "{out}");
        assert!(out.contains(r#""数据库"."销售"."HOPPIN_STAGE_銷售明細_hoppin_202611""#));
        assert!(out.contains(r#""数据库"."销售"."HOPPIN_LOAD_HISTORY""#));
    }

    #[test]
    fn unrecognized_file_names_are_not_missing_files() {
        // All inputs unreadable: always stop, even with delete mode.
        let mut a = args(&BASE);
        a.extend(args(&[
            "--period",
            "202610,202611",
            "--on-missing",
            "delete",
            "--allow-delete-all",
            "--skip-unrecognized",
            "売上.xlsx",
        ]));
        let err = run(&a).unwrap_err();
        assert!(err.contains("any input file"), "{err}");

        // Some unreadable: stop unless --skip-unrecognized.
        let mut b = args(&BASE);
        b.extend(args(&[
            "--period",
            "202611",
            "売上_202611.xlsx",
            "売上（最新）.xlsx",
        ]));
        assert!(run(&b).unwrap_err().contains("--skip-unrecognized"));
        b.push("--skip-unrecognized".into());
        assert!(
            run(&b)
                .unwrap()
                .contains("-- skipped (no YYYYMM in name): 売上（最新）.xlsx")
        );
    }

    #[test]
    fn same_file_twice_is_loaded_once() {
        let mut a = args(&BASE);
        a.extend(args(&[
            "--period",
            "202611",
            "data/売上_202611.csv",
            "./data//売上_202611.csv",
            "data\\売上_202611.csv",
        ]));
        let out = run(&a).unwrap();
        assert_eq!(out.matches("-- file: ").count(), 1, "{out}");
        assert_eq!(out.matches("duplicate input ignored").count(), 2);
        assert!(!out.contains("files loaded together"));
    }

    #[test]
    fn period_column_must_be_loaded() {
        let a = args(&[
            "--table",
            "DB.S.売上",
            "--month-column",
            "年月",
            "--columns",
            "金額",
            "--period",
            "202611",
            "売上_202611.xlsx",
        ]);
        assert!(run(&a).unwrap_err().contains("年月"));
    }

    #[test]
    fn run_ids_are_unique() {
        let a = new_run_id("202611");
        let b = new_run_id("202611");
        assert!(a.starts_with("hoppin-202611-"), "{a}");
        assert_ne!(a, b);
        assert_eq!(normalize_path("./a//b/./c.csv"), "a/b/c.csv");
    }

    #[test]
    fn local_offset_is_sane() {
        assert!((-12 * 60..=14 * 60).contains(&local_offset_minutes()));
    }

    #[test]
    fn no_files_at_all_loads_nothing() {
        let mut a = args(&BASE);
        a.extend(args(&["--period", "202611"]));
        let out = run(&a).unwrap();
        assert!(out.contains("nothing to load"));
        assert!(!out.contains("DELETE"));
    }

    #[test]
    fn offsets() {
        assert_eq!(parse_offset("+09:00"), Ok(540));
        assert_eq!(parse_offset("-05:30"), Ok(-330));
        assert_eq!(parse_offset("9"), Ok(540));
        assert!(parse_offset("+25:00").is_err());
    }

    #[test]
    fn help_and_errors() {
        assert!(run(&args(&["--help"])).unwrap().contains("Period SPEC"));
        assert!(run(&args(&["--table", "T"])).is_err());
    }
}
