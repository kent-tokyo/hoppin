//! Run the execution-report and CSV comparisons of a migration together and
//! give one verdict.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Deserialize;
use serde_json::{Value, json};

const HELP: &str = "\
hoppin verify-migration [--json] CHECKS.toml\n\
Compare the saved run reports and every listed CSV output of a migration and give one verdict.\n\
Nothing in the pipelines or workflows is run again. Paths are relative to CHECKS.toml.\n\
Exit status: 0 passed, 2 different, 3 incomplete, 1 invalid input or I/O error.";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Checks {
    runs: Runs,
    #[serde(default)]
    csv: Vec<Csv>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Runs {
    before: PathBuf,
    after: PathBuf,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Csv {
    before: PathBuf,
    after: PathBuf,
    /// Extra `compare-csv` options, such as `["--key", "id"]`.
    #[serde(default)]
    options: Vec<String>,
}

pub fn run(args: &[String]) -> Result<u8, String> {
    let mut json_output = false;
    let mut file = None;
    for arg in args {
        match arg.as_str() {
            "--help" | "-h" => {
                println!("{HELP}");
                return Ok(0);
            }
            "--json" => json_output = true,
            s if s.starts_with('-') => return Err(format!("unknown option `{s}`")),
            s if file.is_none() => file = Some(PathBuf::from(s)),
            _ => return Err("give one checks file; see hoppin verify-migration --help".into()),
        }
    }
    let file = file.ok_or("give a checks file; see hoppin verify-migration --help")?;
    let text = std::fs::read_to_string(&file)
        .map_err(|e| format!("cannot read {}: {e}", file.display()))?;
    let checks: Checks =
        toml::from_str(&text).map_err(|e| format!("invalid {}: {e}", file.display()))?;
    // Equal row counts say nothing about values, so at least one output is required.
    if checks.csv.is_empty() {
        return Err("list at least one [[csv]] output to compare".into());
    }
    let base = file.parent().unwrap_or(Path::new("."));
    let path = |p: &Path| base.join(p).display().to_string();

    let mut results = vec![check(
        "runs",
        "compare-runs",
        &[],
        &path(&checks.runs.before),
        &path(&checks.runs.after),
    )?];
    for (i, csv) in checks.csv.iter().enumerate() {
        let mut options = csv.options.clone();
        // Values stay out of the report unless the checks ask for details.
        if !options.iter().any(|o| o == "--max-details") {
            options.push("--summary-only".into());
        }
        results.push(check(
            &format!("csv[{i}]"),
            "compare-csv",
            &options,
            &path(&csv.before),
            &path(&csv.after),
        )?);
    }

    // An error outranks a difference, which outranks a missing record.
    let code = [1, 2, 3]
        .into_iter()
        .find(|c| results.iter().any(|r| r.code == *c))
        .unwrap_or(0);
    let verdict = |code| match code {
        0 => "passed",
        2 => "different",
        3 => "incomplete",
        _ => "error",
    };
    if json_output {
        let report = json!({
            "verdict": verdict(code),
            "checks": results.iter().map(|r| json!({
                "name": r.name,
                "command": r.command,
                "verdict": verdict(r.code),
                "report": r.report,
                "error": r.error,
            })).collect::<Vec<_>>(),
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?
        );
    } else {
        for r in &results {
            println!("{}: {} ({})", r.name, verdict(r.code), r.command);
            if let Some(error) = &r.error {
                println!("  {error}");
            }
        }
        println!("Verdict: {}", verdict(code));
    }
    Ok(code)
}

struct Outcome {
    name: String,
    command: &'static str,
    code: u8,
    report: Value,
    error: Option<String>,
}

fn check(
    name: &str,
    command: &'static str,
    options: &[String],
    before: &str,
    after: &str,
) -> Result<Outcome, String> {
    let exe = std::env::current_exe().map_err(|e| format!("cannot find hoppin: {e}"))?;
    let out = Command::new(exe)
        .arg(command)
        .arg("--json")
        .args(options)
        .args(["--", before, after])
        .output()
        .map_err(|e| format!("cannot run {command}: {e}"))?;
    let code = match out.status.code() {
        Some(c @ (0 | 2 | 3)) => c as u8,
        _ => 1,
    };
    let report = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
    let error = (code == 1).then(|| String::from_utf8_lossy(&out.stderr).trim().to_string());
    Ok(Outcome {
        name: name.into(),
        command,
        code,
        report,
        error,
    })
}
