//! `hoppin profile-trend`: how profiles of the same data change from run to run.

use serde_json::{Value, json};

const HELP: &str = "\
hoppin profile-trend: compare the reports of the profile step across runs

Usage:
  hoppin profile-trend [--max-null-increase RATE] [--max-row-change RATE]
                       [--fail-on-type-change] [--json] REPORT REPORT...

Give the reports oldest first. Each is the output of a pipeline that ends in a
`profile` step, written as CSV or JSON, one report per file. Rates are
fractions such as 0.05 (5%) and are compared exactly, from the counts.
Exit status: 0, 2 when a limit is exceeded, 1 invalid input.";

/// The report in a file the profile step's output was written to.
fn read_report(path: &str) -> Result<Value, String> {
    let fail = |e: String| format!("{path}: {e}");
    let text = std::fs::read_to_string(path).map_err(|e| fail(e.to_string()))?;
    let text = text.trim_start_matches('\u{feff}').trim();
    let mut value: Value = if text.starts_with(['{', '[']) {
        serde_json::from_str(text).map_err(|e| fail(e.to_string()))?
    } else {
        let mut csv = csv::Reader::from_reader(text.as_bytes());
        let column = csv
            .headers()
            .map_err(|e| fail(e.to_string()))?
            .iter()
            .position(|h| h == "profile")
            .ok_or_else(|| fail("no `profile` column".into()))?;
        let mut records = csv.records();
        let record = records
            .next()
            .ok_or_else(|| fail("no report".into()))?
            .map_err(|e| fail(e.to_string()))?;
        if records.next().is_some() {
            return Err(fail("holds more than one report".into()));
        }
        Value::String(record.get(column).unwrap_or_default().into())
    };
    if let Value::Array(rows) = value {
        if rows.len() > 1 {
            return Err(fail("holds more than one report".into()));
        }
        value = rows.into_iter().next().unwrap_or_default();
    }
    if let Some(inner) = value.get("profile") {
        value = inner.clone();
    }
    if let Value::String(s) = &value {
        value = serde_json::from_str(s).map_err(|e| fail(e.to_string()))?;
    }
    if value["rows_seen"].as_u64().is_none() || !value["columns"].is_array() {
        return Err(fail("not a profile report".into()));
    }
    Ok(value)
}

fn column<'a>(report: &'a Value, name: &str) -> Option<&'a Value> {
    report["columns"]
        .as_array()?
        .iter()
        .find(|c| c["column"] == name)
}

/// A limit as the decimal fraction written: `digits / scale`.
#[derive(Clone, Copy)]
struct Rate {
    digits: u128,
    scale: u128,
}

fn parse_rate(text: &str) -> Option<Rate> {
    let (whole, part) = text.split_once('.').unwrap_or((text, ""));
    let digits = format!("{whole}{part}");
    if digits.is_empty() || part.len() > 12 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(Rate {
        digits: digits.parse().ok().filter(|d| *d <= u128::from(u64::MAX))?,
        scale: 10u128.pow(part.len() as u32),
    })
}

/// `num / den` is more than the limit; a change from nothing is, too.
fn above(num: u128, den: u128, limit: Rate) -> bool {
    match (num.checked_mul(limit.scale), limit.digits.checked_mul(den)) {
        _ if num == 0 => false,
        _ if den == 0 => true,
        (Some(a), Some(b)) => a > b,
        (a, _) => a.is_none(),
    }
}

/// NULL values and sampled values of a column, when the report says both.
fn nulls(report: &Value, column: &Value) -> Option<(u128, u128)> {
    let nulls = column["null_count"].as_u64()?;
    let sampled = report["sampled_rows"].as_u64()?;
    (nulls <= sampled).then_some((u128::from(nulls), u128::from(sampled)))
}

fn percent(column: &Value) -> String {
    column["null_rate"]
        .as_f64()
        .map_or_else(|| "?".into(), |r| format!("{:.2}%", r * 100.0))
}

struct Limits {
    null_increase: Option<Rate>,
    row_change: Option<Rate>,
    type_change: bool,
}

/// What changed beyond the limits between each run and the one before it.
fn exceeded(files: &[String], reports: &[Value], limits: &Limits) -> Result<Vec<String>, String> {
    let mut found = Vec::new();
    for i in 1..reports.len() {
        let (before, after, file) = (&reports[i - 1], &reports[i], &files[i]);
        if let Some(limit) = limits.row_change {
            let a = before["rows_seen"].as_u64().unwrap_or(0);
            let b = after["rows_seen"].as_u64().unwrap_or(0);
            if above(u128::from(a.abs_diff(b)), u128::from(a), limit) {
                found.push(format!("{file}: rows changed from {a} to {b}"));
            }
        }
        for c in before["columns"].as_array().into_iter().flatten() {
            let name = c["column"].as_str().unwrap_or_default();
            let Some(now) = column(after, name) else {
                found.push(format!("{file}: column `{name}` is gone"));
                continue;
            };
            if let Some(limit) = limits.null_increase {
                let counts = |report, column, file: &str| {
                    nulls(report, column).ok_or_else(|| {
                        format!(
                            "{file}: no NULL count for column `{name}`, so it cannot be checked"
                        )
                    })
                };
                let (a, an) = counts(before, c, &files[i - 1])?;
                let (b, bn) = counts(after, now, file)?;
                // b/bn - a/an > limit, without rounding.
                if let Some(rise) = (b * an).checked_sub(a * bn)
                    && above(rise, an * bn, limit)
                {
                    found.push(format!(
                        "{file}: column `{name}` NULL rate rose from {} to {}",
                        percent(c),
                        percent(now)
                    ));
                }
            }
            if limits.type_change && c["inferred_type"] != now["inferred_type"] {
                found.push(format!(
                    "{file}: column `{name}` type changed from {} to {}",
                    c["inferred_type"].as_str().unwrap_or("?"),
                    now["inferred_type"].as_str().unwrap_or("?")
                ));
            }
        }
    }
    Ok(found)
}

/// Why the rates of two runs may not be comparable.
fn warnings(files: &[String], reports: &[Value]) -> Vec<String> {
    files
        .iter()
        .zip(reports)
        .filter(|(_, r)| r["complete"] != true)
        .map(|(f, _)| format!("{f}: rates are of a sample, not of all rows"))
        .collect()
}

pub fn run(args: &[String]) -> Result<u8, String> {
    let mut limits = Limits {
        null_increase: None,
        row_change: None,
        type_change: false,
    };
    let mut as_json = false;
    let mut files = Vec::new();
    let mut args = args.iter();
    while let Some(a) = args.next() {
        let mut rate = || {
            args.next()
                .and_then(|v| parse_rate(v))
                .ok_or_else(|| format!("{a} needs a rate such as 0.05"))
        };
        match a.as_str() {
            "-h" | "--help" => {
                println!("{HELP}");
                return Ok(0);
            }
            "--max-null-increase" => limits.null_increase = Some(rate()?),
            "--max-row-change" => limits.row_change = Some(rate()?),
            "--fail-on-type-change" => limits.type_change = true,
            "--json" => as_json = true,
            o if o.starts_with('-') => return Err(format!("unknown option {o}")),
            _ => files.push(a.clone()),
        }
    }
    if files.len() < 2 {
        return Err("give two or more reports, oldest first".into());
    }
    let reports: Vec<Value> = files
        .iter()
        .map(|f| read_report(f))
        .collect::<Result<_, _>>()?;
    let mut names: Vec<&str> = Vec::new();
    for c in reports
        .iter()
        .filter_map(|r| r["columns"].as_array())
        .flatten()
    {
        let name = c["column"].as_str().unwrap_or_default();
        if !names.contains(&name) {
            names.push(name);
        }
    }
    let found = exceeded(&files, &reports, &limits)?;
    let warnings = warnings(&files, &reports);
    if as_json {
        let runs: Vec<Value> = files
            .iter()
            .zip(&reports)
            .map(|(file, r)| {
                json!({"file": file, "rows": r["rows_seen"], "complete": r["complete"], "columns": r["columns"].as_array().into_iter().flatten().map(|c| json!({
                    "column": c["column"], "type": c["inferred_type"], "null_rate": c["null_rate"], "unique_rate": c["unique_rate"],
                })).collect::<Vec<_>>()})
            })
            .collect();
        println!(
            "{}",
            json!({"runs": runs, "exceeded": found, "warnings": warnings})
        );
    } else {
        for (file, r) in files.iter().zip(&reports) {
            let sampled = if r["complete"] == false {
                " (sampled)"
            } else {
                ""
            };
            println!("{file}: {} rows{sampled}", r["rows_seen"]);
        }
        for name in names {
            println!("\ncolumn `{name}`");
            for (file, r) in files.iter().zip(&reports) {
                match column(r, name) {
                    Some(c) => println!(
                        "  {file}: {}, NULL {}, distinct {:.2}%",
                        c["inferred_type"].as_str().unwrap_or("?"),
                        percent(c),
                        c["unique_rate"].as_f64().unwrap_or(0.0) * 100.0,
                    ),
                    None => println!("  {file}: not there"),
                }
            }
        }
        for line in &warnings {
            println!("\nwarning: {line}");
        }
        if !found.is_empty() {
            println!("\nbeyond the limits:");
            for line in &found {
                println!("  {line}");
            }
        }
    }
    Ok(if found.is_empty() { 0 } else { 2 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rise_equal_to_the_limit_is_within_it() {
        let report = |n: u64, total: u64| {
            json!({"rows_seen": total, "sampled_rows": total, "complete": true,
                   "columns": [{"column": "a", "null_count": n}]})
        };
        let files = ["a".to_string(), "b".to_string()];
        for limit in ["0.01", "0.05", "0.1", "0.2"] {
            let limits = Limits {
                null_increase: parse_rate(limit),
                row_change: None,
                type_change: false,
            };
            let step = (limit.parse::<f64>().unwrap() * 100.0).round() as u64;
            for from in 0..=100 - step {
                let at = [report(from, 100), report(from + step, 100)];
                assert!(
                    exceeded(&files, &at, &limits).unwrap().is_empty(),
                    "{limit} {from}"
                );
                if from + step < 100 {
                    let over = [report(from, 100), report(from + step + 1, 100)];
                    assert_eq!(exceeded(&files, &over, &limits).unwrap().len(), 1);
                }
            }
        }
    }

    #[test]
    fn a_missing_count_is_not_zero() {
        let report = json!({"rows_seen": 1, "columns": [{"column": "a"}]});
        let limits = Limits {
            null_increase: parse_rate("0.1"),
            row_change: None,
            type_change: false,
        };
        let files = ["a".to_string(), "b".to_string()];
        assert!(exceeded(&files, &[report.clone(), report], &limits).is_err());
    }
}
