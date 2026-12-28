//! `hoppin profile-trend`: how profiles of the same data change from run to run.

use serde_json::{Value, json};

const HELP: &str = "\
hoppin profile-trend: compare the reports of the profile step across runs

Usage:
  hoppin profile-trend [--max-null-increase RATE] [--max-row-change RATE] [--json] REPORT REPORT...

Give the reports oldest first. Each is the output of a pipeline that ends in a
`profile` step, written as CSV or JSON. Rates are fractions: 0.05 is 5%.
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
        let record = csv
            .records()
            .next()
            .ok_or_else(|| fail("no report".into()))?
            .map_err(|e| fail(e.to_string()))?;
        Value::String(record.get(column).unwrap_or_default().into())
    };
    if let Value::Array(rows) = value {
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

struct Limits {
    null_increase: Option<f64>,
    row_change: Option<f64>,
}

/// What changed beyond the limits between each run and the one before it.
fn exceeded(files: &[String], reports: &[Value], limits: &Limits) -> Vec<String> {
    let mut found = Vec::new();
    for i in 1..reports.len() {
        let (before, after, file) = (&reports[i - 1], &reports[i], &files[i]);
        if let Some(limit) = limits.row_change {
            let a = before["rows_seen"].as_u64().unwrap_or(0) as f64;
            let b = after["rows_seen"].as_u64().unwrap_or(0) as f64;
            let change = if a == 0.0 {
                if b == 0.0 { 0.0 } else { f64::INFINITY }
            } else {
                (b - a).abs() / a
            };
            if change > limit {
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
                let a = c["null_rate"].as_f64().unwrap_or(0.0);
                let b = now["null_rate"].as_f64().unwrap_or(0.0);
                if b - a > limit {
                    found.push(format!(
                        "{file}: column `{name}` NULL rate rose from {:.2}% to {:.2}%",
                        a * 100.0,
                        b * 100.0
                    ));
                }
            }
        }
    }
    found
}

pub fn run(args: &[String]) -> Result<u8, String> {
    let mut limits = Limits {
        null_increase: None,
        row_change: None,
    };
    let mut as_json = false;
    let mut files = Vec::new();
    let mut args = args.iter();
    while let Some(a) = args.next() {
        let mut rate = || {
            args.next()
                .and_then(|v| v.parse::<f64>().ok())
                .filter(|v| v.is_finite() && *v >= 0.0)
                .ok_or_else(|| format!("{a} needs a rate such as 0.05"))
        };
        match a.as_str() {
            "-h" | "--help" => {
                println!("{HELP}");
                return Ok(0);
            }
            "--max-null-increase" => limits.null_increase = Some(rate()?),
            "--max-row-change" => limits.row_change = Some(rate()?),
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
    let found = exceeded(&files, &reports, &limits);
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
        println!("{}", json!({"runs": runs, "exceeded": found}));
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
                        "  {file}: {}, NULL {:.2}%, distinct {:.2}%",
                        c["inferred_type"].as_str().unwrap_or("?"),
                        c["null_rate"].as_f64().unwrap_or(0.0) * 100.0,
                        c["unique_rate"].as_f64().unwrap_or(0.0) * 100.0,
                    ),
                    None => println!("  {file}: not there"),
                }
            }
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
