//! Pipeline unit tests: run a pipeline and compare the rows of chosen steps
//! with expected rows in CSV files (Apache Hop's pipeline unit tests with
//! golden data sets). Input steps can be fed from CSV files instead.
//!
//! ```toml
//! format = 1
//! name = "sales by month"
//! pipeline = "sales.hoppin.toml"
//!
//! [parameters]
//! YM = "202611"
//!
//! [[expect]]
//! step = "by month"
//! file = "expected/by-month.csv"
//! # step column = file column, when they differ
//! columns = { amount = "total" }
//! # compare in this order (both sides are sorted); omit to keep row order
//! order = ["month"]
//!
//! [[input]]
//! step = "orders"
//! file = "data/orders.csv"
//! ```
//!
//! Paths are relative to the test file. The pipeline runs as usual (its
//! outputs are written) with the rows of each `expect` step captured on
//! the side.

use std::path::{Path, PathBuf};

use toml::{Table, Value};

use crate::definition::{self, HopDef, PipelineDef, Route, StepDef, StepKind};
use crate::runner::RunOptions;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct TestDef {
    pub name: String,
    pub pipeline: String,
    pub parameters: Vec<(String, String)>,
    pub expect: Vec<DataSet>,
    pub input: Vec<DataSet>,
}

/// A CSV file (with a header row) for one step.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DataSet {
    pub step: String,
    pub file: String,
    /// Step column = file column, where they differ.
    pub columns: Vec<(String, String)>,
    /// Columns (step names) to sort both sides by before comparing.
    pub order: Vec<String>,
}

/// Whether a definition file is a test (it has `pipeline` and `expect`).
pub fn is_test(src: &str) -> bool {
    src.parse::<Table>()
        .map(|t| t.contains_key("pipeline") && t.contains_key("expect"))
        .unwrap_or(false)
}

fn text(v: &Value, what: &str) -> Result<String, String> {
    v.as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("{what} must be text in quotes"))
}

fn data_set(v: &Value, what: &str, expect: bool) -> Result<DataSet, String> {
    let t = v
        .as_table()
        .ok_or_else(|| format!("{what} must be a table ([[{what}]])"))?;
    let allowed: &[&str] = if expect {
        &["step", "file", "columns", "order"]
    } else {
        &["step", "file", "columns"]
    };
    for k in t.keys() {
        if !allowed.contains(&k.as_str()) {
            return Err(format!(
                "unknown setting `{k}` in {what} (settings: {})",
                allowed.join(", ")
            ));
        }
    }
    let get = |k: &str| -> Result<String, String> {
        t.get(k)
            .ok_or_else(|| format!("{what}: `{k}` is missing"))
            .and_then(|v| text(v, &format!("{what}.{k}")))
    };
    let columns = match t.get("columns") {
        None => Vec::new(),
        Some(Value::Table(c)) => c
            .iter()
            .map(|(k, v)| Ok((k.clone(), text(v, &format!("{what}.columns.{k}"))?)))
            .collect::<Result<_, String>>()?,
        Some(_) => {
            return Err(format!(
                "{what}.columns must be a table, for example {{ amount = \"total\" }} (step column = file column)"
            ));
        }
    };
    let order = match t.get("order") {
        None => Vec::new(),
        Some(Value::Array(a)) => a
            .iter()
            .map(|v| text(v, &format!("{what}.order")))
            .collect::<Result<_, String>>()?,
        Some(_) => return Err(format!("{what}.order must be a list of column names")),
    };
    Ok(DataSet {
        step: get("step")?,
        file: get("file")?,
        columns,
        order,
    })
}

pub fn parse(src: &str) -> Result<TestDef, String> {
    let root: Table = src
        .parse()
        .map_err(|e: toml::de::Error| format!("not a valid test file: {}", e.to_string().trim()))?;
    const TOP: &[&str] = &[
        "format",
        "name",
        "pipeline",
        "parameters",
        "expect",
        "input",
    ];
    for k in root.keys() {
        if !TOP.contains(&k.as_str()) {
            return Err(format!(
                "unknown setting `{k}` in the test file (settings: {})",
                TOP.join(", ")
            ));
        }
    }
    let pipeline = root
        .get("pipeline")
        .ok_or_else(|| {
            "`pipeline` is missing: the pipeline to test, for example pipeline = \"sales.hoppin.toml\"".to_string()
        })
        .and_then(|v| text(v, "pipeline"))?;
    let parameters = match root.get("parameters") {
        None => Vec::new(),
        Some(Value::Table(t)) => t
            .iter()
            .map(|(k, v)| Ok((k.clone(), text(v, &format!("parameters.{k}"))?)))
            .collect::<Result<_, String>>()?,
        Some(_) => return Err("[parameters] must be a table".into()),
    };
    let list = |k: &str, expect: bool| -> Result<Vec<DataSet>, String> {
        match root.get(k) {
            None => Ok(Vec::new()),
            Some(Value::Array(a)) => a.iter().map(|v| data_set(v, k, expect)).collect(),
            Some(_) => Err(format!("`{k}` must be written [[{k}]]")),
        }
    };
    let expect = list("expect", true)?;
    if expect.is_empty() {
        return Err(
            "the test expects nothing: add [[expect]] with the `step` and the `file` of expected rows"
                .into(),
        );
    }
    Ok(TestDef {
        name: root
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        pipeline,
        parameters,
        expect,
        input: list("input", false)?,
    })
}

pub fn read(path: &Path) -> Result<TestDef, String> {
    let src = std::fs::read_to_string(path)
        .map_err(|e| format!("{}: cannot read the file: {e}", path.display()))?;
    let mut def = parse(&src).map_err(|e| format!("{}: {e}", path.display()))?;
    if def.name.is_empty() {
        def.name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
    }
    Ok(def)
}

/// Writes a test definition.
pub fn to_toml(t: &TestDef) -> String {
    let q = |s: &str| toml::Value::String(s.to_string()).to_string();
    let key = |s: &str| {
        if !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            s.to_string()
        } else {
            q(s)
        }
    };
    let mut o = String::from(
        "# Hoppin pipeline test (run it with `hoppin test <this file>`)\nformat = 1\n",
    );
    o.push_str(&format!(
        "name = {}\npipeline = {}\n",
        q(&t.name),
        q(&t.pipeline)
    ));
    if !t.parameters.is_empty() {
        o.push_str("\n[parameters]\n");
        for (k, v) in &t.parameters {
            o.push_str(&format!("{} = {}\n", key(k), q(v)));
        }
    }
    for (what, sets) in [("expect", &t.expect), ("input", &t.input)] {
        for s in sets {
            o.push_str(&format!(
                "\n[[{what}]]\nstep = {}\nfile = {}\n",
                q(&s.step),
                q(&s.file)
            ));
            if !s.columns.is_empty() {
                let items: Vec<String> = s
                    .columns
                    .iter()
                    .map(|(a, b)| format!("{} = {}", key(a), q(b)))
                    .collect();
                o.push_str(&format!("columns = {{ {} }}\n", items.join(", ")));
            }
            if !s.order.is_empty() {
                let items: Vec<String> = s.order.iter().map(|c| q(c)).collect();
                o.push_str(&format!("order = [{}]\n", items.join(", ")));
            }
        }
    }
    o
}

/// The outcome of one test.
#[derive(Debug, Clone)]
pub struct TestReport {
    pub name: String,
    pub ok: bool,
    /// What differs (empty when the test passed).
    pub failures: Vec<String>,
    pub elapsed: std::time::Duration,
}

/// A CSV file: header and rows (RFC 4180 quoting, UTF-8, BOM skipped).
fn read_csv(path: &Path) -> Result<(Vec<String>, Vec<Vec<String>>), String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("{}: cannot read the file: {e}", path.display()))?;
    let text = text.trim_start_matches('\u{feff}');
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    let mut any = false;
    while let Some(c) = chars.next() {
        any = true;
        if quoted {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    quoted = false;
                }
            } else {
                field.push(c);
            }
            continue;
        }
        match c {
            '"' => quoted = true,
            ',' => row.push(std::mem::take(&mut field)),
            '\r' => {}
            '\n' => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
                any = false;
            }
            c => field.push(c),
        }
    }
    if any {
        row.push(field);
        rows.push(row);
    }
    let mut it = rows.into_iter();
    let header = it.next().ok_or_else(|| {
        format!(
            "{}: the file is empty (it needs a header row)",
            path.display()
        )
    })?;
    Ok((
        header,
        it.filter(|r| !(r.len() == 1 && r[0].is_empty())).collect(),
    ))
}

fn resolve(base: &Path, f: &str) -> PathBuf {
    let p = PathBuf::from(f);
    if p.is_absolute() { p } else { base.join(p) }
}

/// One value as text for comparing: NULL is empty, booleans `true` /
/// `false`.
fn json_text(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::Null => String::new(),
        serde_json::Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Whether an actual value matches an expected one: equal text, the same
/// number (`48` and `48.0`), the same truth value (`Y` and `true`), or the
/// same date written another way (`2026/11/01` and `2026-11-01`).
fn same(actual: &str, expected: &str) -> bool {
    if actual == expected {
        return true;
    }
    let truth = |s: &str| match s.to_ascii_lowercase().as_str() {
        "y" | "true" => Some(true),
        "n" | "false" => Some(false),
        _ => None,
    };
    if let (Some(a), Some(b)) = (truth(actual), truth(expected)) {
        return a == b;
    }
    // Numbers, also with thousands separators as Hop formats them
    // (`444,444`).
    let num = |s: &str| {
        let t = s.trim();
        let grouped = t.contains(',')
            && t.trim_start_matches('-')
                .split('.')
                .next()
                .is_some_and(|int| {
                    let g: Vec<&str> = int.split(',').collect();
                    !g[0].is_empty()
                        && g[0].len() <= 3
                        && g[1..].iter().all(|p| p.len() == 3)
                        && g.iter().all(|p| p.bytes().all(|b| b.is_ascii_digit()))
                });
        let t = if grouped {
            t.replace(',', "")
        } else {
            t.to_string()
        };
        t.parse::<rust_decimal::Decimal>().ok()
    };
    if let (Some(a), Some(b)) = (num(actual), num(expected)) {
        return a == b;
    }
    // Dates and times written another way: 2026-11-01, 2026/11/01,
    // 01/11/2026, 11/01/2026 (any order that gives the same date), with
    // the same time (missing parts and zero fractions count as zero).
    if let (Some(a), Some(b)) = (date_parts(actual), date_parts(expected)) {
        return a.iter().any(|x| b.contains(x));
    }
    false
}

/// The readings of a date or time as (year, month, day, time digits).
fn date_parts(s: &str) -> Option<Vec<(u32, u32, u32, String)>> {
    let groups: Vec<&str> = s
        .split(|c: char| !c.is_ascii_digit())
        .filter(|g| !g.is_empty())
        .collect();
    if groups.len() < 3 || s.chars().any(|c| c.is_alphabetic() && c != 'T') {
        return None;
    }
    let n = |g: &str| g.parse::<u32>().ok();
    let time: String = groups[3..].concat();
    let time = time.trim_end_matches('0').to_string();
    let (a, b, c) = (n(groups[0])?, n(groups[1])?, n(groups[2])?);
    let mut out = Vec::new();
    let ok = |y: u32, m: u32, d: u32| (1..=12).contains(&m) && (1..=31).contains(&d) && y >= 100;
    if groups[0].len() == 4 && ok(a, b, c) {
        out.push((a, b, c, time.clone()));
    }
    if groups[2].len() == 4 {
        if ok(c, b, a) {
            out.push((c, b, a, time.clone()));
        }
        if ok(c, a, b) {
            out.push((c, a, b, time.clone()));
        }
    }
    (!out.is_empty()).then_some(out)
}

/// Runs the test in `path`. `extra`: values from the command line
/// (`--param`), over the test's `[parameters]`.
pub fn run_file(
    path: &Path,
    extra: &[(String, String)],
    env_file: &[(String, String)],
) -> TestReport {
    let started = std::time::Instant::now();
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    match read(path).and_then(|t| {
        let failures = run(&t, path, extra, env_file)?;
        Ok((t.name, failures))
    }) {
        Ok((n, failures)) => TestReport {
            name: n,
            ok: failures.is_empty(),
            failures,
            elapsed: started.elapsed(),
        },
        Err(e) => TestReport {
            name,
            ok: false,
            failures: vec![e],
            elapsed: started.elapsed(),
        },
    }
}

/// Runs a test; returns what differs (empty: passed). An error means the
/// test could not run (or the pipeline failed).
pub fn run(
    t: &TestDef,
    path: &Path,
    extra: &[(String, String)],
    env_file: &[(String, String)],
) -> Result<Vec<String>, String> {
    let base = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let pipe_path = resolve(&base, &t.pipeline);
    let mut def = definition::read(&pipe_path)?;
    let scratch = std::env::temp_dir().join(format!(
        "hoppin-test-{}-{}",
        std::process::id(),
        SCRATCH.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&scratch).map_err(|e| format!("{}: {e}", scratch.display()))?;
    let result = (|| {
        let captures = prepare(&mut def, t, &base, &scratch)?;
        // Parameters the pipeline takes.
        let mut wanted: Vec<String> = def.parameters.iter().map(|(k, _)| k.clone()).collect();
        for n in crate::runner::referenced(&def) {
            if !wanted.contains(&n) {
                wanted.push(n);
            }
        }
        let mut params: Vec<(String, String)> = Vec::new();
        for (k, v) in t.parameters.iter().chain(extra) {
            if wanted.contains(k) {
                params.retain(|(p, _)| p != k);
                params.push((k.clone(), v.clone()));
            }
        }
        let opts = RunOptions {
            base_dir: pipe_path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(".")),
            params,
            use_env: true,
            env_file: env_file.to_vec(),
            state_file: None,
            full: false,
            progress: None,
            cancel: None,
            reject_file: None,
            resume_from: None,
        };
        let r = crate::runner::run(&def, &opts)
            .map_err(|e| format!("the pipeline {} failed: {e}", pipe_path.display()))?;
        let mut failures = Vec::new();
        for (set, file) in t.expect.iter().zip(&captures) {
            compare(set, &base, file, &mut failures)?;
        }
        // Rejected rows often explain missing ones.
        if !failures.is_empty()
            && let Some(first) = r.report.rejects.first()
        {
            failures.push(format!(
                "the run rejected {} row(s); the first: {}: {}",
                r.report.rejected, first.location, first.reason
            ));
        }
        Ok(failures)
    })();
    let _ = std::fs::remove_dir_all(&scratch);
    result
}

static SCRATCH: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Feeds the `input` steps from their files and sends the rows of each
/// `expect` step to a JSON Lines file; returns those files.
fn prepare(
    def: &mut PipelineDef,
    t: &TestDef,
    base: &Path,
    scratch: &Path,
) -> Result<Vec<PathBuf>, String> {
    let names: Vec<String> = def.steps.iter().map(|s| s.name.clone()).collect();
    let find = |step: &str, what: &str| -> Result<(), String> {
        if names.iter().any(|n| n == step) {
            return Ok(());
        }
        let hint = crate::suggest::closest(step, names.iter().map(String::as_str))
            .map(|c| format!(" (did you mean `{c}`?)"))
            .unwrap_or_default();
        Err(format!("{what}: the pipeline has no step `{step}`{hint}"))
    };
    let mut links = def.links();
    for (i, set) in t.input.iter().enumerate() {
        find(&set.step, "[[input]]")?;
        let (header, rows) = read_csv(&resolve(base, &set.file))?;
        // Rename file columns to step columns.
        let header: Vec<String> = header
            .into_iter()
            .map(|h| {
                set.columns
                    .iter()
                    .find(|(_, f)| *f == h)
                    .map_or(h, |(s, _)| s.clone())
            })
            .collect();
        let tmp = scratch.join(format!("input_{i}.csv"));
        let mut out = String::new();
        let line = |r: &[String]| -> String {
            r.iter()
                .map(|v| {
                    if v.contains([',', '"', '\n', '\r']) {
                        format!("\"{}\"", v.replace('"', "\"\""))
                    } else {
                        v.clone()
                    }
                })
                .collect::<Vec<_>>()
                .join(",")
        };
        out.push_str(&line(&header));
        out.push('\n');
        for r in &rows {
            out.push_str(&line(r));
            out.push('\n');
        }
        std::fs::write(&tmp, out).map_err(|e| format!("{}: {e}", tmp.display()))?;
        let step = def
            .steps
            .iter_mut()
            .find(|s| s.name == set.step)
            .expect("found");
        step.kind = StepKind::CsvInput {
            headers: Vec::new(),
            file: tmp.display().to_string(),
            encoding: Some("UTF-8".into()),
            delimiter: Some(",".into()),
            header: Some(true),
        };
        // An input step gets no rows.
        links.retain(|h| h.to != set.step);
    }
    let mut files = Vec::new();
    for (i, set) in t.expect.iter().enumerate() {
        find(&set.step, "[[expect]]")?;
        let step = def
            .steps
            .iter()
            .find(|s| s.name == set.step)
            .expect("found");
        // An output's rows are the rows it gets.
        let sources: Vec<(String, Route)> = if step.kind.is_output() {
            links
                .iter()
                .filter(|h| h.to == set.step)
                .map(|h| (h.from.clone(), h.when))
                .collect()
        } else {
            vec![(set.step.clone(), Route::Rows)]
        };
        let file = scratch.join(format!("expect_{i}.jsonl"));
        let name = format!("{} (test {})", set.step, i + 1);
        def.steps.push(StepDef {
            name: name.clone(),
            kind: StepKind::JsonOutput {
                file: file.display().to_string(),
                format: Some("lines".into()),
            },
            note: None,
        });
        for (from, when) in sources {
            def.distribute.remove(&from);
            links.push(HopDef {
                from,
                to: name.clone(),
                when,
            });
        }
        files.push(file);
    }
    // Steps cut off by an input data set (nothing reaches them any more)
    // are left out.
    def.hops = links;
    loop {
        let reach: Vec<String> = def.hops.iter().map(|h| h.to.clone()).collect();
        let dead: Vec<String> = def
            .steps
            .iter()
            .filter(|s| !s.kind.is_input() && !reach.contains(&s.name))
            .map(|s| s.name.clone())
            .collect();
        if dead.is_empty() {
            break;
        }
        def.steps.retain(|s| !dead.contains(&s.name));
        def.hops.retain(|h| !dead.contains(&h.from));
    }
    Ok(files)
}

fn compare(
    set: &DataSet,
    base: &Path,
    actual: &Path,
    failures: &mut Vec<String>,
) -> Result<(), String> {
    let file = resolve(base, &set.file);
    let (header, mut expected) = read_csv(&file)?;
    // Step column for each file column.
    let step_cols: Vec<String> = header
        .iter()
        .map(|h| {
            set.columns
                .iter()
                .find(|(_, f)| f == h)
                .map_or(h.clone(), |(s, _)| s.clone())
        })
        .collect();
    let text = std::fs::read_to_string(actual).unwrap_or_default();
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut missing: Vec<String> = Vec::new();
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let obj: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(line).map_err(|e| format!("reading captured rows: {e}"))?;
        if rows.is_empty() {
            for c in &step_cols {
                if !obj.contains_key(c) {
                    missing.push(c.clone());
                }
            }
        }
        rows.push(
            step_cols
                .iter()
                .map(|c| obj.get(c).map(json_text).unwrap_or_default())
                .collect(),
        );
    }
    let what = format!("step `{}` vs {}", set.step, set.file);
    if !missing.is_empty() {
        failures.push(format!(
            "{what}: the step has no column {} (map it with columns = {{ step_column = \"{}\" }})",
            missing.join(", "),
            missing[0]
        ));
        return Ok(());
    }
    if !set.order.is_empty() {
        let mut idx = Vec::new();
        for o in &set.order {
            let i = step_cols.iter().position(|c| c == o).ok_or_else(|| {
                format!("{what}: `order` names {o}, which is not a column of the file")
            })?;
            idx.push(i);
        }
        let key = |r: &Vec<String>| idx.iter().map(|&i| r[i].clone()).collect::<Vec<_>>();
        rows.sort_by_key(key);
        expected.sort_by_key(key);
    }
    if rows.len() != expected.len() {
        failures.push(format!(
            "{what}: {} rows, expected {}",
            rows.len(),
            expected.len()
        ));
    }
    let mut shown = 0;
    for (n, (a, e)) in rows.iter().zip(&expected).enumerate() {
        for (c, col) in step_cols.iter().enumerate() {
            let ev = e.get(c).map(String::as_str).unwrap_or("");
            if !same(&a[c], ev) {
                if shown < 10 {
                    failures.push(format!(
                        "{what}: row {}, column {col}: got {:?}, expected {:?}",
                        n + 1,
                        a[c],
                        ev
                    ));
                }
                shown += 1;
            }
        }
    }
    if shown > 10 {
        failures.push(format!("{what}: {} more differences", shown - 10));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_that_match() {
        assert!(same("48", "48.0"));
        assert!(same("true", "Y"));
        assert!(same("false", "N"));
        assert!(same("2026-11-01", "2026/11/01"));
        assert!(same("2026-11-01T00:00:00", "2026/11/01 00:00:00.000"));
        assert!(same("2021-05-13", "13/05/2021"));
        assert!(same("444444", "444,444"));
        assert!(same("-1234.5", "-1,234.50"));
        assert!(!same("12345", "12,34,5"));
        assert!(same("2021-05-10T17:38:07", "2021/05/10 17:38:07.000"));
        assert!(!same("2021-05-10T17:38:07", "2021/05/10 17:38:08"));
        assert!(same("", ""));
        assert!(!same("001", "1x"));
        assert!(!same("a", "b"));
        assert!(!same("2026-11-01", "2026/11/02"));
    }

    #[test]
    fn parse_and_write() {
        let src = r#"
name = "t"
pipeline = "p.hoppin.toml"
[parameters]
YM = "202611"
[[expect]]
step = "out"
file = "e.csv"
columns = { amount = "total" }
order = ["month"]
[[input]]
step = "in"
file = "i.csv"
"#;
        let t = parse(src).unwrap();
        assert_eq!(t.expect[0].columns, vec![("amount".into(), "total".into())]);
        assert_eq!(parse(&to_toml(&t)).unwrap(), t);
        assert!(
            parse("pipeline = \"p\"\n")
                .unwrap_err()
                .contains("expects nothing")
        );
        assert!(
            parse("pipeline = \"p\"\n[[expect]]\nstep = \"a\"\nfile = \"b\"\nsort = 1\n")
                .unwrap_err()
                .contains("unknown setting `sort`")
        );
    }

    #[test]
    fn csv_with_quotes() {
        let dir = std::env::temp_dir().join(format!("hoppin-ut-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("a.csv");
        std::fs::write(&f, "\u{feff}a,b\r\n\"x,1\",\"say \"\"hi\"\"\"\n2,\n").unwrap();
        let (h, r) = read_csv(&f).unwrap();
        assert_eq!(h, ["a", "b"]);
        assert_eq!(
            r,
            vec![
                vec!["x,1".to_string(), "say \"hi\"".into()],
                vec!["2".into(), "".into()]
            ]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
