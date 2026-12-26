//! Compare previously captured execution reports without running their definitions.
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::PathBuf};

const HELP: &str = "\
hoppin compare-runs [--json] BEFORE.json AFTER.json\n\
Compare captured hoppin run --json workflow or pipeline reports without executing them.\n\
An optional envelope {\"exit_code\": N, \"report\": {...}} preserves the actual process exit code.\n\
Exit status: 0 equal, 2 different, 3 incomplete, 1 invalid input or I/O error.\n\
Messages, values, endpoints, timing, and run IDs are neither compared nor printed.";

struct Record {
    report: Value,
    exit_code: i64,
    explicit_exit: bool,
}

fn read(path: &PathBuf) -> Result<Record, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    // PowerShell 5 writes a UTF-8 BOM with Set-Content -Encoding UTF8.
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
    let input: Value = serde_json::from_slice(bytes)
        .map_err(|e| format!("invalid JSON in {}: {e}", path.display()))?;
    let (report, exit_code, explicit_exit) = if input.get("report").is_some() {
        let exit = input
            .get("exit_code")
            .and_then(Value::as_i64)
            .filter(|n| (0..=255).contains(n))
            .ok_or("envelope requires an exit_code between 0 and 255")?;
        (
            input
                .get("report")
                .cloned()
                .ok_or("envelope requires report")?,
            exit,
            true,
        )
    } else {
        let status = input
            .get("status")
            .and_then(Value::as_str)
            .ok_or("record requires status or an explicit exit_code envelope")?;
        let exit = match status {
            "success" => 0,
            "failed" => 1,
            "rejected_rows" => 2,
            _ => return Err("record has an unknown status; use an exit_code envelope".into()),
        };
        (input, exit, false)
    };
    if !report.is_object() {
        return Err("report must be a JSON object".into());
    }
    Ok(Record {
        report,
        exit_code,
        explicit_exit,
    })
}

#[derive(Default)]
struct ResultReport {
    differences: Vec<String>,
    unavailable: Vec<String>,
}
impl ResultReport {
    fn compare(&mut self, path: &str, a: Option<&Value>, b: Option<&Value>) {
        match (a, b) {
            (Some(a), Some(b)) if a == b => {}
            (Some(_), Some(_)) => self.differences.push(path.into()),
            _ => self.unavailable.push(path.into()),
        }
    }
    fn required_bool(&mut self, path: &str, a: Option<&Value>, b: Option<&Value>) {
        self.compare(
            path,
            a.filter(|v| v.is_boolean()),
            b.filter(|v| v.is_boolean()),
        );
    }
    fn required_num(&mut self, path: &str, a: Option<&Value>, b: Option<&Value>) {
        self.compare(
            path,
            a.filter(|v| v.as_u64().is_some()),
            b.filter(|v| v.as_u64().is_some()),
        );
    }
    fn required_str(&mut self, path: &str, a: Option<&Value>, b: Option<&Value>) {
        self.compare(
            path,
            a.filter(|v| v.as_str().is_some_and(|s| !s.is_empty())),
            b.filter(|v| v.as_str().is_some_and(|s| !s.is_empty())),
        );
    }
}

fn compare_array(r: &mut ResultReport, a: &Value, b: &Value, key: &str, fields: &[(&str, char)]) {
    let (Some(left), Some(right)) = (
        a.get(key).and_then(Value::as_array),
        b.get(key).and_then(Value::as_array),
    ) else {
        r.unavailable.push(key.into());
        return;
    };
    if left.len() != right.len() {
        r.differences.push(format!("{key}.length"));
    }
    // Preserve repeated actions and execution order; no positional entry is silently paired by name.
    for (i, (x, y)) in left.iter().zip(right).enumerate() {
        for &(field, ty) in fields {
            let path = format!("{key}[{i}].{field}");
            match ty {
                's' => r.required_str(&path, x.get(field), y.get(field)),
                'b' => r.required_bool(&path, x.get(field), y.get(field)),
                'n' => r.required_num(&path, x.get(field), y.get(field)),
                _ => unreachable!(),
            }
        }
        if key == "actions" {
            let (lx, rx) = (
                x.get("type").and_then(Value::as_str),
                y.get("type").and_then(Value::as_str),
            );
            if lx == Some("pipeline") || rx == Some("pipeline") {
                for field in ["read", "output_rows", "excluded", "rejected"] {
                    r.required_num(
                        &format!("actions[{i}].counts.{field}"),
                        x.get("counts").and_then(|v| v.get(field)),
                        y.get("counts").and_then(|v| v.get(field)),
                    );
                }
            }
        }
    }
    // Compare action occurrence counts separately, including unmatched suffixes.
    if key == "actions" {
        let occurrence = |items: &[Value]| -> Option<BTreeMap<(String, u64), u64>> {
            let mut counts = BTreeMap::new();
            for item in items {
                let name = item.get("name")?.as_str()?;
                let depth = item.get("depth")?.as_u64()?;
                *counts.entry((name.to_owned(), depth)).or_insert(0) += 1;
            }
            Some(counts)
        };
        match (occurrence(left), occurrence(right)) {
            (Some(x), Some(y)) if x != y => r.differences.push("actions.occurrences".into()),
            (None, _) | (_, None) => r.unavailable.push("actions.occurrences".into()),
            _ => {}
        }
    }
}

fn compare(a: &Record, b: &Record) -> ResultReport {
    let mut r = ResultReport::default();
    if a.exit_code != b.exit_code {
        r.differences.push("exit_code".into());
    }
    if !a.explicit_exit || !b.explicit_exit {
        r.unavailable.push("observed_exit_code".into());
    }
    r.required_bool("ok", a.report.get("ok"), b.report.get("ok"));
    r.required_str("kind", a.report.get("kind"), b.report.get("kind"));
    r.required_str("status", a.report.get("status"), b.report.get("status"));
    for (side, rec) in [("before", a), ("after", b)] {
        let valid = matches!(
            (
                rec.report.get("kind").and_then(Value::as_str),
                rec.report.get("status").and_then(Value::as_str),
                rec.report.get("ok").and_then(Value::as_bool),
            ),
            (Some("workflow"), Some("success"), Some(true))
                | (Some("workflow"), Some("failed"), Some(false))
                | (
                    Some("pipeline"),
                    Some("success" | "rejected_rows"),
                    Some(true)
                )
        );
        if !valid {
            r.unavailable.push(format!("{side}.report_consistency"));
        }
        let expected = match rec.report.get("status").and_then(Value::as_str) {
            Some("success") => Some(0),
            Some("failed") => Some(1),
            Some("rejected_rows") => Some(2),
            _ => None,
        };
        if rec.explicit_exit && expected.is_some_and(|code| code != rec.exit_code) {
            r.unavailable
                .push(format!("{side}.exit_report_consistency"));
        }
    }

    let kinds = (
        a.report.get("kind").and_then(Value::as_str),
        b.report.get("kind").and_then(Value::as_str),
    );
    match kinds {
        (Some("workflow"), Some("workflow")) => compare_array(
            &mut r,
            &a.report,
            &b.report,
            "actions",
            &[
                ("name", 's'),
                ("type", 's'),
                ("depth", 'n'),
                ("ok", 'b'),
                ("missing", 'b'),
                ("data_failure", 'b'),
            ],
        ),
        (Some("pipeline"), Some("pipeline")) => {
            for field in [
                "rows_read",
                "rows_written",
                "rows_left_out",
                "rows_rejected",
            ] {
                r.required_num(field, a.report.get(field), b.report.get(field));
            }
            compare_array(
                &mut r,
                &a.report,
                &b.report,
                "steps",
                &[
                    ("name", 's'),
                    ("type", 's'),
                    ("rows_in", 'n'),
                    ("rows_out", 'n'),
                    ("left_out", 'n'),
                    ("to_false_route", 'n'),
                    ("to_error_route", 'n'),
                    ("rejected", 'n'),
                ],
            );
        }
        (Some("workflow" | "pipeline"), Some("workflow" | "pipeline")) => {
            r.unavailable.push("incompatible_report_kinds".into());
        }
        _ => r.unavailable.push("supported_report_kind".into()),
    }
    r
}

pub fn run(args: &[String]) -> Result<u8, String> {
    let mut json_output = false;
    let mut files = Vec::new();
    let mut literal = false;
    for arg in args {
        if !literal && arg == "--" {
            literal = true;
        } else if !literal && (arg == "--help" || arg == "-h") {
            println!("{HELP}");
            return Ok(0);
        } else if !literal && arg == "--json" {
            json_output = true;
        } else if !literal && arg.starts_with('-') {
            return Err(format!("unknown option {arg:?}"));
        } else {
            files.push(PathBuf::from(arg));
        }
    }
    if files.len() != 2 {
        return Err("give exactly two saved JSON records; see compare-runs --help".into());
    }
    let a = read(&files[0])?;
    let b = read(&files[1])?;
    let r = compare(&a, &b);
    let code = if !r.differences.is_empty() {
        2
    } else if !r.unavailable.is_empty() {
        3
    } else {
        0
    };
    let status = match code {
        0 => "equal",
        2 => "different",
        _ => "incomplete",
    };
    if json_output {
        println!(
            "{}",
            serde_json::to_string_pretty(
                &json!({"status":status,"differences":r.differences,"unavailable":r.unavailable})
            )
            .map_err(|e| e.to_string())?
        );
    } else {
        println!(
            "{status}: {} differences, {} unavailable comparisons",
            r.differences.len(),
            r.unavailable.len()
        );
        for path in &r.differences {
            println!("different: {path}");
        }
        for path in &r.unavailable {
            println!("unavailable: {path}");
        }
    }
    Ok(code)
}

#[cfg(test)]
#[path = "../tests/unit/compare_runs_tests.rs"]
mod tests;
