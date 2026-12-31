//! Run the execution-report and CSV comparisons of a migration together and
//! give one verdict.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use hoppin_core::output::OutputFile;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const HELP: &str = "\
hoppin verify-migration [--json] [--report FILE.md] CHECKS.toml\n\
Compare the saved run reports and every listed CSV file, workbook or database table of a migration\n\
and give one verdict. Nothing in the pipelines or workflows is run again; database checks\n\
only read. Paths are relative to CHECKS.toml.\n\
--report also writes the result as a Markdown document to keep or sign off, with\n\
row counts, difference counts and the SHA-256 of each compared file, no values.\n\
Exit status: 0 passed, 2 different, 3 incomplete, 1 invalid input or I/O error.";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Checks {
    runs: Runs,
    #[serde(default)]
    csv: Vec<Csv>,
    #[serde(default)]
    db: Vec<Db>,
    #[serde(default)]
    excel: Vec<Excel>,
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Excel {
    before: PathBuf,
    after: PathBuf,
    /// Sheets to compare; all of them when not given.
    #[serde(default)]
    sheets: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Db {
    before: Side,
    after: Side,
    /// Columns that identify a row; the database returns rows in no fixed order.
    key: Vec<String>,
    /// Extra `compare-csv` options, such as `["--numeric", "amount"]`.
    #[serde(default)]
    options: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Side {
    url: String,
    query: Option<String>,
    table: Option<String>,
}

/// Stands for NULL in the exported rows, so it never equals an empty string.
const NULL: &str = "\u{1e}NULL";

pub fn run(args: &[String]) -> Result<u8, String> {
    let mut json_output = false;
    let mut file = None;
    let mut report_file = None;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--help" | "-h" => {
                println!("{HELP}");
                return Ok(0);
            }
            "--json" => json_output = true,
            "--report" => {
                let path = args.next().ok_or("--report needs a file name")?;
                report_file = Some(PathBuf::from(path));
            }
            s if s.starts_with('-') => return Err(format!("unknown option `{s}`")),
            s if file.is_none() => file = Some(PathBuf::from(s)),
            _ => return Err("give one checks file; see hoppin verify-migration --help".into()),
        }
    }
    let file = file.ok_or("give a checks file; see hoppin verify-migration --help")?;
    if let Some(path) = &report_file {
        refuse_overwrite(path, &file)?;
    }
    let (code, report) = verify(&file)?;
    if let Some(path) = &report_file {
        let document = markdown(&file, &report)?;
        let write = || {
            let mut out = OutputFile::create(path)?;
            out.write_all(document.as_bytes())?;
            out.commit()
        };
        write().map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    }
    if json_output {
        println!(
            "{}",
            serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?
        );
    } else {
        for r in report["checks"].as_array().into_iter().flatten() {
            let text = |k: &str| r[k].as_str().unwrap_or_default().to_string();
            println!(
                "{}: {} ({})",
                text("name"),
                text("verdict"),
                text("command")
            );
            if let Some(error) = r["error"].as_str() {
                println!("  {error}");
            }
        }
        println!(
            "Verdict: {}",
            report["verdict"].as_str().unwrap_or_default()
        );
    }
    Ok(code)
}

/// The report may not replace the checks file or anything they compare.
fn refuse_overwrite(report: &Path, file: &Path) -> Result<(), String> {
    let checks = read(file)?;
    let base = file.parent().unwrap_or(Path::new("."));
    let mut inputs = vec![
        file.to_path_buf(),
        base.join(&checks.runs.before),
        base.join(&checks.runs.after),
    ];
    for (before, after) in checks.files() {
        inputs.push(base.join(before));
        inputs.push(base.join(after));
    }
    let inputs: Vec<&Path> = inputs.iter().map(PathBuf::as_path).collect();
    hoppin_core::output::check_paths(&inputs, &[report]).map_err(|e| e.to_string())
}

fn read(file: &Path) -> Result<Checks, String> {
    let text = std::fs::read_to_string(file)
        .map_err(|e| format!("cannot read {}: {e}", file.display()))?;
    toml::from_str(&text).map_err(|e| format!("invalid {}: {e}", file.display()))
}

impl Checks {
    /// The compared files: CSV first, then workbooks.
    fn files(&self) -> impl Iterator<Item = (&PathBuf, &PathBuf)> {
        let csv = self.csv.iter().map(|c| (&c.before, &c.after));
        csv.chain(self.excel.iter().map(|x| (&x.before, &x.after)))
    }
}

/// The result as a document: what was compared, the verdicts and counts.
/// No value of a row and no database URL is written.
fn markdown(file: &Path, report: &Value) -> Result<String, String> {
    let checks = read(file)?;
    let base = file.parent().unwrap_or(Path::new("."));
    let cell = |s: &str| s.replace('|', "\\|").replace(['\r', '\n'], " ");
    let digest = |p: &Path| -> String {
        let Ok(mut input) = std::fs::File::open(base.join(p)) else {
            return "not readable".into();
        };
        let mut hash = Sha256::new();
        let mut buffer = vec![0; 1 << 16];
        loop {
            match input.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => hash.update(&buffer[..n]),
                Err(_) => return "not readable".into(),
            }
        }
        hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
    };
    let database = |side: &Side| match (&side.table, &side.query) {
        (Some(table), _) => format!("table {table}"),
        (None, Some(query)) => format!("query {query}"),
        (None, None) => String::new(),
    };
    // What each check compared, in the order `verify` ran them.
    let mut compared = vec![(
        checks.runs.before.display().to_string(),
        checks.runs.after.display().to_string(),
    )];
    let shown = |p: &PathBuf| p.display().to_string();
    compared.extend(
        checks
            .csv
            .iter()
            .map(|c| (shown(&c.before), shown(&c.after))),
    );
    compared.extend(
        checks
            .db
            .iter()
            .map(|d| (database(&d.before), database(&d.after))),
    );
    compared.extend(
        checks
            .excel
            .iter()
            .map(|x| (shown(&x.before), shown(&x.after))),
    );

    let mut out = format!(
        "# Migration reconciliation report\n\n\
         - Verdict: **{}**\n- Checks: `{}`\n- Created: {}\n- Hoppin {}\n\n\
         | Check | Before | After | Verdict | Rows before | Rows after | Differences |\n\
         | --- | --- | --- | --- | --- | --- | --- |\n",
        report["verdict"].as_str().unwrap_or_default(),
        cell(&file.file_name().unwrap_or_default().to_string_lossy()),
        chrono::Utc::now().format("%Y-%m-%d %H:%M:%S UTC"),
        env!("CARGO_PKG_VERSION"),
    );
    let results = report["checks"].as_array().map_or(&[][..], Vec::as_slice);
    for (result, (before, after)) in results.iter().zip(&compared) {
        let found = &result["report"];
        let number = |key: &str| found[key].as_u64().map_or("-".into(), |n| n.to_string());
        let differences = found["differences"]
            .as_array()
            .map(|d| d.len().to_string())
            .or_else(|| found["different_cells"].as_u64().map(|n| n.to_string()))
            .unwrap_or_else(|| number("differences"));
        out += &format!(
            "| {} | {} | {} | {} | {} | {} | {differences} |\n",
            result["name"].as_str().unwrap_or_default(),
            cell(before),
            cell(after),
            result["verdict"].as_str().unwrap_or_default(),
            number("before_rows"),
            number("after_rows"),
        );
    }
    let errors: Vec<String> = results
        .iter()
        .filter_map(|r| {
            let error = r["error"].as_str()?;
            Some(format!("- {}: {}\n", r["name"].as_str()?, cell(error)))
        })
        .collect();
    if !errors.is_empty() {
        out += &format!("\n## Checks that could not run\n\n{}", errors.concat());
    }
    if checks.files().next().is_some() {
        out += "\n## Compared files\n\n| File | SHA-256 |\n| --- | --- |\n";
        for (before, after) in checks.files() {
            for p in [before, after] {
                out += &format!("| {} | {} |\n", cell(&shown(p)), digest(p));
            }
        }
    }
    out += "\n## Not checked\n\n\
            Only what the checks file lists was compared. No pipeline was run again, and \
            database rows are as they were when this report was made.\n\n\
            Approved by: ______________  Date: ______________\n";
    Ok(out)
}

/// Runs the checks in `file`: the exit code and the report that `--json`
/// prints.
pub fn verify(file: &Path) -> Result<(u8, Value), String> {
    let checks = read(file)?;
    // Equal row counts say nothing about values, so at least one output is required.
    if checks.csv.is_empty() && checks.db.is_empty() && checks.excel.is_empty() {
        return Err("list at least one [[csv]], [[db]] or [[excel]] output to compare".into());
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

    for (i, db) in checks.db.iter().enumerate() {
        results.push(check_db(&format!("db[{i}]"), db, base)?);
    }

    for (i, excel) in checks.excel.iter().enumerate() {
        let compared = crate::compare_excel::compare(
            &base.join(&excel.before),
            &base.join(&excel.after),
            &excel.sheets,
        );
        let (code, report, error) = match compared {
            Ok((different, report)) => (if different { 2 } else { 0 }, report, None),
            Err(error) => (1, Value::Null, Some(error)),
        };
        results.push(Outcome {
            name: format!("excel[{i}]"),
            command: "compare-excel",
            code,
            report,
            error,
        });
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
    Ok((code, report))
}

/// Reads both sides into temporary CSV files and compares them by key.
fn check_db(name: &str, db: &Db, base: &Path) -> Result<Outcome, String> {
    if db.key.is_empty() {
        return Err(format!("{name}: `key` names at least one column"));
    }
    // The rows may be private: the folder is removed when the check ends.
    let dir = tempfile::tempdir().map_err(|e| format!("cannot make a temporary folder: {e}"))?;
    let mut files = Vec::new();
    for (side, source) in [("before", &db.before), ("after", &db.after)] {
        let file = dir.path().join(format!("{side}.csv"));
        if let Err(error) = export(source, &file, dir.path(), base, &format!("{name}.{side}"))? {
            return Ok(Outcome {
                name: name.into(),
                command: "compare-csv",
                code: 1,
                report: Value::Null,
                error: Some(format!("{side}: {error}")),
            });
        }
        files.push(file.display().to_string());
    }
    let mut options = db.options.clone();
    for key in &db.key {
        options.extend(["--key".into(), key.clone()]);
    }
    options.extend(["--null-token".into(), NULL.into()]);
    if !options.iter().any(|o| o == "--max-details") {
        options.push("--summary-only".into());
    }
    check(name, "compare-csv", &options, &files[0], &files[1])
}

/// Writes one side's rows to `file`. The inner error is the failed read.
fn export(
    side: &Side,
    file: &Path,
    dir: &Path,
    base: &Path,
    what: &str,
) -> Result<Result<(), String>, String> {
    let text = |s: &str| toml::Value::String(s.into()).to_string();
    let source = match (&side.query, &side.table) {
        (Some(query), None) => {
            let word = query.split_whitespace().next().unwrap_or("");
            if !word.eq_ignore_ascii_case("select") && !word.eq_ignore_ascii_case("with") {
                return Err(format!("{what}: `query` must be a SELECT"));
            }
            format!("query = {}", text(query))
        }
        (None, Some(table)) => format!("table = {}", text(table)),
        _ => return Err(format!("{what} needs either `query` or `table`")),
    };
    // A relative SQLite path means relative to the checks file.
    let url = match side.url.strip_prefix("sqlite://") {
        Some(path) if !path.starts_with("${") => {
            let base = std::path::absolute(base).map_err(|e| e.to_string())?;
            format!("sqlite://{}", base.join(path).display())
        }
        _ => side.url.clone(),
    };
    let pipeline = dir.join("export.toml");
    let definition = format!(
        "[parameters]\nSOURCE_URL = {}\n\n\
         [[steps]]\nname = \"read\"\ntype = \"db-input\"\nurl = \"${{SOURCE_URL}}\"\n{source}\n\n\
         [[steps]]\nname = \"write\"\ntype = \"csv-output\"\nfile = {}\nnull-token = {}\n",
        text(&url),
        text(&file.display().to_string()),
        text(NULL),
    );
    std::fs::write(&pipeline, definition).map_err(|e| e.to_string())?;
    let exe = std::env::current_exe().map_err(|e| format!("cannot find hoppin: {e}"))?;
    let out = Command::new(exe)
        .arg("run")
        .arg(&pipeline)
        .output()
        .map_err(|e| format!("cannot run the read: {e}"))?;
    Ok(if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    })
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
