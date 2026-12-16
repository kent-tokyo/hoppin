//! `hoppin replace-plan`: pick monthly files for a period and print the
//! Snowflake replace ("洗い替え") SQL without running it.

use hoppin_core::period::{current_month, missing_months, select_files};
use hoppin_core::{Period, PeriodSpec};
use hoppin_snowflake::{PeriodColumn, ReplaceTarget, plan_replace};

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

Options:
  --history-table NAME    load history table (default: <DB.SCHEMA>.HOPPIN_LOAD_HISTORY)
  --tz-offset +09:00      time zone for relative periods (default: +00:00, or HOPPIN_TZ_OFFSET)
  --today YYYYMM          pretend this is the current month (for testing schedules)
  --load-id ID            id recorded in the history table (default: hoppin-<period>)
  --allow-missing         replace months even if no file covers them (deletes their rows)
";

#[derive(Default)]
struct Args {
    table: Option<String>,
    month_column: Option<String>,
    date_column: Option<String>,
    columns: Vec<String>,
    period: Option<String>,
    history_table: Option<String>,
    tz_offset: Option<String>,
    today: Option<String>,
    load_id: Option<String>,
    allow_missing: bool,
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
        match arg.as_str() {
            "-h" | "--help" => return Ok(None),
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
            "--history-table" => a.history_table = Some(val(arg)?),
            "--tz-offset" => a.tz_offset = Some(val(arg)?),
            "--today" => a.today = Some(val(arg)?),
            "--load-id" => a.load_id = Some(val(arg)?),
            "--allow-missing" => a.allow_missing = true,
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

pub fn run(raw: &[String]) -> Result<String, String> {
    let Some(a) = parse_args(raw)? else {
        return Ok(HELP.to_string());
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
                .unwrap_or(0);
            current_month(off)
        }
    };
    let months = spec.resolve(today);

    let (picked, unknown) = select_files(a.files.iter().map(String::as_str), &months);
    let missing = missing_months(&months, &picked);
    if !missing.is_empty() && !a.allow_missing {
        let list: Vec<String> = missing.iter().map(|m| m.key()).collect();
        return Err(format!(
            "no file for month(s) {} — replacing them would delete their rows. \
             Add the files or pass --allow-missing.",
            list.join(", ")
        ));
    }

    let history_table = a
        .history_table
        .unwrap_or_else(|| match table.rsplit_once('.') {
            Some((prefix, _)) => format!("{prefix}.HOPPIN_LOAD_HISTORY"),
            None => "HOPPIN_LOAD_HISTORY".into(),
        });
    let target = ReplaceTarget {
        table,
        period_column,
        columns: a.columns,
        history_table,
    };
    let load_id = a
        .load_id
        .unwrap_or_else(|| format!("hoppin-{}", months.label()));
    let files: Vec<String> = picked.iter().map(|f| f.path.clone()).collect();
    let plan = plan_replace(&target, &months, &load_id, &files).map_err(|e| e.to_string())?;

    let mut out = format!(
        "-- months: {} (run month {:04}{:02})\n",
        months.label(),
        today.0,
        today.1
    );
    for f in &picked {
        out.push_str(&format!("-- file: {} ({})\n", f.path, f.month));
    }
    for f in &unknown {
        out.push_str(&format!("-- skipped (no YYYYMM in name): {f}\n"));
    }
    for m in &missing {
        out.push_str(&format!(
            "-- WARNING: no file for {m}; its rows will be deleted\n"
        ));
    }
    out.push_str(&plan.to_sql_script());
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
    fn missing_month_is_an_error_unless_allowed() {
        let mut a = args(&BASE);
        a.extend(args(&["--period", "2026", "売上明細表_202611.xlsx"]));
        let err = run(&a).unwrap_err();
        assert!(err.contains("202601"), "{err}");
        a.push("--allow-missing".into());
        assert!(run(&a).unwrap().contains("WARNING: no file for 202601"));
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
