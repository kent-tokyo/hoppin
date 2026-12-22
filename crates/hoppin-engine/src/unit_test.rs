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
//! # how values are compared: "typed" (default), "strict" or "compatible"
//! compare = "typed"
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
    /// How values are compared (expected rows only).
    pub compare: Compare,
    /// How the file writes some columns (step column = format): `#,##0`
    /// (numbers with thousands separators), `dd/MM/yyyy` (the order of day,
    /// month and year). Expected rows only.
    pub formats: Vec<(String, String)>,
    /// Columns the file holds as numbers (step column = `number`): text
    /// the step gives (" 70") is read as a number first. Columns the file
    /// holds as text (`text`): an empty field is NULL or empty text, as
    /// Apache Hop writes both. Expected rows only.
    pub types: Vec<(String, String)>,
}

/// How an expected value (text in a CSV file; an empty field without
/// quotes is NULL, `""` is empty text) matches a captured one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Compare {
    /// Same text, NULL only for NULL: `48` is not `48.0`.
    Strict,
    /// By the captured value's type: numbers by value (`48` = `48.0`),
    /// true / false also as `Y` / `N`, dates and times by value in an
    /// unambiguous form (`2026-11-01`, `2026/11/01 00:00:00.000`,
    /// `13/05/2021`); text exactly; NULL only for NULL.
    #[default]
    Typed,
    /// As Apache Hop writes values: also thousands separators (`444,444`),
    /// day and month in either order (`01/02/2026`), text that reads as a
    /// number, and NULL equal to empty text.
    Compatible,
}

impl Compare {
    pub fn name(self) -> &'static str {
        match self {
            Compare::Strict => "strict",
            Compare::Typed => "typed",
            Compare::Compatible => "compatible",
        }
    }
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
        &[
            "step", "file", "columns", "order", "compare", "formats", "types",
        ]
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
    let formats = match t.get("formats") {
        None => Vec::new(),
        Some(Value::Table(c)) => c
            .iter()
            .map(|(k, v)| Ok((k.clone(), text(v, &format!("{what}.formats.{k}"))?)))
            .collect::<Result<_, String>>()?,
        Some(_) => {
            return Err(format!(
                "{what}.formats must be a table, for example {{ amount = \"#,##0\", day = \"dd/MM/yyyy\" }}"
            ));
        }
    };
    let types = match t.get("types") {
        None => Vec::new(),
        Some(Value::Table(c)) => c
            .iter()
            .map(|(k, v)| {
                let ty = text(v, &format!("{what}.types.{k}"))?;
                if ty != "number" && ty != "text" {
                    return Err(format!(
                        "{what}.types.{k}: `{ty}` is not a type here (use \"number\" or \"text\")"
                    ));
                }
                Ok((k.clone(), ty))
            })
            .collect::<Result<_, String>>()?,
        Some(_) => {
            return Err(format!(
                "{what}.types must be a table, for example {{ id = \"number\" }}"
            ));
        }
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
    let compare = match t.get("compare") {
        None => Compare::default(),
        Some(v) => match text(v, &format!("{what}.compare"))?.as_str() {
            "strict" => Compare::Strict,
            "typed" => Compare::Typed,
            "compatible" => Compare::Compatible,
            other => {
                return Err(format!(
                    "{what}.compare: `{other}` is not a way to compare (use \"typed\", \"strict\" or \"compatible\")"
                ));
            }
        },
    };
    Ok(DataSet {
        step: get("step")?,
        file: get("file")?,
        columns,
        order,
        compare,
        formats,
        types,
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
            if what == "expect" && !s.order.is_empty() {
                let items: Vec<String> = s.order.iter().map(|c| q(c)).collect();
                o.push_str(&format!("order = [{}]\n", items.join(", ")));
            }
            if what == "expect" && !s.formats.is_empty() {
                let items: Vec<String> = s
                    .formats
                    .iter()
                    .map(|(a, b)| format!("{} = {}", key(a), q(b)))
                    .collect();
                o.push_str(&format!("formats = {{ {} }}\n", items.join(", ")));
            }
            if what == "expect" && !s.types.is_empty() {
                let items: Vec<String> = s
                    .types
                    .iter()
                    .map(|(a, b)| format!("{} = {}", key(a), q(b)))
                    .collect();
                o.push_str(&format!("types = {{ {} }}\n", items.join(", ")));
            }
            if what == "expect" && s.compare != Compare::default() {
                o.push_str(&format!("compare = {}\n", q(s.compare.name())));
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
/// An empty field without quotes is NULL (`None`), `""` empty text.
/// CSV rows; `None` is NULL (an empty field without quotes).
type Fields = Vec<Vec<Option<String>>>;

fn read_csv(path: &Path) -> Result<(Vec<String>, Fields), String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("{}: cannot read the file: {e}", path.display()))?;
    let text = text.trim_start_matches('\u{feff}');
    let mut rows: Vec<Vec<Option<String>>> = Vec::new();
    let mut row: Vec<Option<String>> = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    // The field had quotes (so an empty one is empty text, not NULL).
    let mut was_quoted = false;
    let take = |field: &mut String, was_quoted: &mut bool| {
        let f = std::mem::take(field);
        let q = std::mem::take(was_quoted);
        (q || !f.is_empty()).then_some(f)
    };
    let mut chars = text.chars().peekable();
    let mut any = false;
    // Line where the open quote started (for the message).
    let mut line = 1usize;
    let mut quote_line = 0usize;
    while let Some(c) = chars.next() {
        any = true;
        if c == '\n' {
            line += 1;
        }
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
            '"' => {
                quoted = true;
                was_quoted = true;
                quote_line = line;
            }
            ',' => row.push(take(&mut field, &mut was_quoted)),
            '\r' => {}
            '\n' => {
                row.push(take(&mut field, &mut was_quoted));
                rows.push(std::mem::take(&mut row));
                any = false;
            }
            c => field.push(c),
        }
    }
    if quoted {
        return Err(format!(
            "{}: line {quote_line}: a quote (\") is opened but never closed; close it, or write a quote inside a value as \"\"",
            path.display()
        ));
    }
    if any {
        row.push(take(&mut field, &mut was_quoted));
        rows.push(row);
    }
    let mut it = rows.into_iter();
    let header = it.next().ok_or_else(|| {
        format!(
            "{}: the file is empty (it needs a header row)",
            path.display()
        )
    })?;
    let header: Vec<String> = header.into_iter().map(Option::unwrap_or_default).collect();
    let mut out = Vec::new();
    for (n, r) in it.enumerate() {
        // With one column, an empty line is a row whose value is NULL;
        // with more, empty lines are left out.
        if header.len() > 1 && r.len() == 1 && r[0].is_none() {
            continue;
        }
        if r.len() != header.len() {
            return Err(format!(
                "{}: row {} has {} values but the header has {} columns ({}); every row needs one value per column (leave it empty for NULL)",
                path.display(),
                n + 1,
                r.len(),
                header.len(),
                header.join(", ")
            ));
        }
        out.push(r);
    }
    Ok((header, out))
}

fn resolve(base: &Path, f: &str) -> PathBuf {
    let p = PathBuf::from(f);
    if p.is_absolute() { p } else { base.join(p) }
}

/// A captured value as text (for sorting and messages): NULL is empty.
fn json_text(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::Null => String::new(),
        serde_json::Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// A captured value for a message: `NULL`, text in quotes, others as is.
fn shown(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::Null => "NULL".into(),
        other => other.to_string(),
    }
}

/// Whether a captured value matches an expected one (see [`Compare`]).
fn matches(
    how: Compare,
    format: Option<&str>,
    actual: &serde_json::Value,
    expected: Option<&str>,
) -> bool {
    use serde_json::Value as J;
    let Some(e) = expected else {
        return match actual {
            J::Null => true,
            J::String(s) => how == Compare::Compatible && s.is_empty(),
            _ => false,
        };
    };
    if how == Compare::Strict {
        return !actual.is_null() && json_text(actual) == e;
    }
    match actual {
        J::Null => how == Compare::Compatible && e.is_empty(),
        J::Bool(b) => truth(e) == Some(*b),
        J::Number(n) => {
            let n = n.to_string().parse::<rust_decimal::Decimal>().ok();
            let grouped = how == Compare::Compatible || format.is_some_and(|f| f.contains(','));
            let want = number(e, grouped);
            if n.is_some() && n == want {
                return true;
            }
            // A number format (`#,##0.0###`) shows at most so many
            // decimals: the expected value may be the value as written
            // with it (an expected value with more digits, read through
            // the format as Hop does, is compared as it is).
            match (n, format.and_then(decimals)) {
                (Some(v), Some(dp)) => {
                    want.is_some()
                        && Some(v.round_dp_with_strategy(
                            dp,
                            rust_decimal::RoundingStrategy::MidpointNearestEven,
                        )) == want
                }
                _ => false,
            }
        }
        J::String(s) => {
            if s == e {
                return true;
            }
            // A date or time from the engine (ISO): compare by value.
            if let Some(a) = iso_when(s) {
                let mut readings = whens(e);
                if let Some(order) = format.and_then(date_order) {
                    readings.retain(|w| fits(w, e, order));
                }
                return if how == Compare::Compatible {
                    readings.contains(&a)
                } else {
                    readings == [a]
                };
            }
            how == Compare::Compatible && compatible_text(s, e)
        }
        other => how == Compare::Compatible && json_text(other) == e,
    }
}

/// The most decimals a number format shows (`0.00`: 2, `#.0###`: 4);
/// `None` when it is not a number format with a decimal part.
fn decimals(format: &str) -> Option<u32> {
    let positive = format.split(';').next()?;
    let (_, frac) = positive.split_once('.')?;
    let n = frac.chars().take_while(|c| matches!(c, '0' | '#')).count();
    (n > 0).then_some(n as u32)
}

fn truth(s: &str) -> Option<bool> {
    match s.to_ascii_lowercase().as_str() {
        "y" | "true" => Some(true),
        "n" | "false" => Some(false),
        _ => None,
    }
}

/// A number; with `grouped`, also with thousands separators as Hop
/// formats them (`444,444`).
fn number(s: &str, grouped: bool) -> Option<rust_decimal::Decimal> {
    let t = s.trim();
    let is_grouped = grouped
        && t.contains(',')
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
    let t = if is_grouped {
        t.replace(',', "")
    } else {
        t.to_string()
    };
    t.parse::<rust_decimal::Decimal>().ok()
}

/// Text that Hop may write another way: the same number, truth value or
/// date (day and month in either order).
fn compatible_text(a: &str, e: &str) -> bool {
    if let (Some(x), Some(y)) = (truth(a), truth(e)) {
        return x == y;
    }
    if let (Some(x), Some(y)) = (number(a, true), number(e, true)) {
        return x == y;
    }
    let (x, y) = (whens(a), whens(e));
    !x.is_empty() && x.iter().any(|w| y.contains(w))
}

/// The order of day and month in a date format (`dd/MM/yyyy`: day first).
fn date_order(format: &str) -> Option<bool> {
    let (d, m) = (format.find('d')?, format.find('M')?);
    Some(d < m)
}

/// Whether a reading of `text` puts the day first (`day_first`) as the
/// format says: the first two number groups give day and month in order.
fn fits(w: &When, text: &str, day_first: bool) -> bool {
    let g: Vec<u32> = text
        .split(|c: char| !c.is_ascii_digit())
        .filter(|g| !g.is_empty())
        .take(3)
        .filter_map(|g| g.parse().ok())
        .collect();
    let [y, m, d] = [w.0[0], w.0[1], w.0[2]];
    match g.as_slice() {
        [a, b, c] if *a == y => [*b, *c] == if day_first { [d, m] } else { [m, d] },
        [a, b, _] => [*a, *b] == if day_first { [d, m] } else { [m, d] },
        _ => true,
    }
}

/// A date and time: year, month, day, hour, minute, second, nanoseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct When([u32; 7]);

/// The date the engine writes: `2026-11-01`, `2026-11-01T10:00:00(.5)`.
fn iso_when(s: &str) -> Option<When> {
    let b = s.as_bytes();
    let date_like = b.len() >= 10
        && b[4] == b'-'
        && b[7] == b'-'
        && (b.len() == 10 || b[10] == b'T' || b[10] == b' ');
    if !date_like {
        return None;
    }
    match whens(s).as_slice() {
        [w] => Some(*w),
        _ => None,
    }
}

/// The readings of a date or time (several when day and month could be
/// either way round, as in `01/02/2026`). Missing time parts are zero; the
/// fraction counts as nanoseconds (`.5` = `.500`).
fn whens(s: &str) -> Vec<When> {
    let groups: Vec<&str> = s
        .split(|c: char| !c.is_ascii_digit())
        .filter(|g| !g.is_empty())
        .collect();
    if groups.len() < 3 || groups.len() > 7 || s.chars().any(|c| c.is_alphabetic() && c != 'T') {
        return Vec::new();
    }
    let n = |g: &str| g.parse::<u32>().ok();
    let mut time = [0u32; 4];
    for (k, g) in groups[3..].iter().enumerate() {
        time[k] = if k == 3 {
            // Fraction of a second, as nanoseconds.
            let digits: String = g.chars().chain(std::iter::repeat('0')).take(9).collect();
            match n(&digits) {
                Some(v) => v,
                None => return Vec::new(),
            }
        } else {
            match n(g) {
                Some(v) => v,
                None => return Vec::new(),
            }
        };
    }
    if time[0] > 23 || time[1] > 59 || time[2] > 60 {
        return Vec::new();
    }
    let (Some(a), Some(b), Some(c)) = (n(groups[0]), n(groups[1]), n(groups[2])) else {
        return Vec::new();
    };
    let ok = |y: u32, m: u32, d: u32| (1..=12).contains(&m) && (1..=31).contains(&d) && y >= 100;
    let at = |y, m, d| When([y, m, d, time[0], time[1], time[2], time[3]]);
    let mut out = Vec::new();
    if groups[0].len() == 4 && ok(a, b, c) {
        out.push(at(a, b, c));
    }
    if groups[2].len() == 4 {
        for (m, d) in [(b, a), (a, b)] {
            if ok(c, m, d) && !out.contains(&at(c, m, d)) {
                out.push(at(c, m, d));
            }
        }
    }
    out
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
            result_rows: None,
            capture: None,
            fail_on_rejected: false,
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
        // NULL stays an empty field, empty text keeps its quotes.
        let line = |r: &[Option<String>]| -> String {
            r.iter()
                .map(|v| match v {
                    None => String::new(),
                    Some(v) if v.is_empty() || v.contains([',', '"', '\n', '\r']) => {
                        format!("\"{}\"", v.replace('"', "\"\""))
                    }
                    Some(v) => v.clone(),
                })
                .collect::<Vec<_>>()
                .join(",")
        };
        let names: Vec<Option<String>> = header.iter().cloned().map(Some).collect();
        out.push_str(&line(&names));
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
            window: Default::default(),
            null_values: None,
            missing_columns: None,
            blank_row_columns: None,
            file_row_number: None,
            quoted_empty: None,
            min_file_rows: 0,
            expected_files: None,
            expected_sha256: None,
            expected_bytes: None,
            min_modified_unix: None,
            headers: Vec::new(),
            file: tmp.display().to_string(),
            encoding: Some("UTF-8".into()),
            delimiter: Some(",".into()),
            enclosure: None,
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
                format: Some("__test_lines".into()),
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
    let what = format!("step `{}` vs {}", set.step, set.file);
    // The step's rows, as the run captured them: no file means the step
    // never passed on its rows (an error, not zero rows).
    let text = match std::fs::read_to_string(actual) {
        Ok(t) => t,
        Err(e) => {
            failures.push(format!(
                "{what}: the rows of the step were not captured ({e}); check that the step runs and that its rows reach no error route"
            ));
            return Ok(());
        }
    };
    let mut rows: Vec<Vec<serde_json::Value>> = Vec::new();
    let mut missing: Vec<String> = Vec::new();
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let obj: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(line).map_err(|e| format!("reading captured rows: {e}"))?;
        // A column missing from a row is not NULL: report it.
        for c in &step_cols {
            if !obj.contains_key(c) && !missing.contains(c) {
                missing.push(c.clone());
            }
        }
        rows.push(
            step_cols
                .iter()
                .map(|c| obj.get(c).cloned().unwrap_or(serde_json::Value::Null))
                .collect(),
        );
    }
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
        rows.sort_by_key(|r| idx.iter().map(|&i| json_text(&r[i])).collect::<Vec<_>>());
        expected.sort_by_key(|r| {
            idx.iter()
                .map(|&i| r.get(i).cloned().flatten().unwrap_or_default())
                .collect::<Vec<_>>()
        });
    }
    if rows.len() != expected.len() {
        failures.push(format!(
            "{what}: {} rows, expected {}",
            rows.len(),
            expected.len()
        ));
    }
    let mut count = 0;
    for (n, (a, e)) in rows.iter().zip(&expected).enumerate() {
        for (c, col) in step_cols.iter().enumerate() {
            let ev = e.get(c).and_then(Option::as_deref);
            let format = set
                .formats
                .iter()
                .find(|(k, _)| k == col)
                .map(|(_, f)| f.as_str());
            // Text the file holds as a number: " 70" is 70.
            let read;
            let actual = match &a[c] {
                serde_json::Value::String(t)
                    if set.compare != Compare::Strict
                        && set.types.iter().any(|(k, ty)| k == col && ty == "number") =>
                {
                    match t.trim().parse::<serde_json::Number>() {
                        Ok(n) => {
                            read = serde_json::Value::Number(n);
                            &read
                        }
                        Err(_) => &a[c],
                    }
                }
                v => v,
            };
            let empty_text = ev.is_none()
                && set.compare != Compare::Strict
                && actual.as_str() == Some("")
                && set.types.iter().any(|(k, ty)| k == col && ty == "text");
            if !empty_text && !matches(set.compare, format, actual, ev) {
                if count < 10 {
                    failures.push(format!(
                        "{what}: row {}, column {col}: got {}, expected {}",
                        n + 1,
                        shown(&a[c]),
                        ev.map_or("NULL (an empty field)".to_string(), |v| format!("{v:?}"))
                    ));
                }
                count += 1;
            }
        }
    }
    if count > 10 {
        failures.push(format!("{what}: {} more differences", count - 10));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn number_formats_round_to_their_decimals() {
        let n = |x: f64| serde_json::json!(x);
        let f = Some("####0.0#########;-####0.0#########");
        assert!(super::matches(
            Compare::Typed,
            f,
            &n(0.11560043689432174),
            Some("0.1156004369")
        ));
        assert!(!super::matches(
            Compare::Typed,
            None,
            &n(0.11560043689432174),
            Some("0.1156004369")
        ));
        assert!(super::matches(
            Compare::Typed,
            Some("#.000"),
            &n(1.2345),
            Some("1.234")
        ));
        // Hop reads the expected value through the format, keeping its
        // digits: 0.085 with `#.#` is 0.085.
        assert!(super::matches(
            Compare::Typed,
            Some("#.#"),
            &n(0.085),
            Some("0.085")
        ));
        assert!(!super::matches(
            Compare::Typed,
            Some("#.#"),
            &n(0.085),
            Some("0.08")
        ));
        assert_eq!(super::decimals("#,##0"), None);
        assert_eq!(super::decimals("0.00"), Some(2));
    }

    use super::*;

    fn m(how: Compare, actual: serde_json::Value, expected: Option<&str>) -> bool {
        matches(how, None, &actual, expected)
    }

    #[test]
    fn values_that_match() {
        use Compare::{Compatible as C, Strict as S, Typed as T};
        use serde_json::json;
        // Numbers and truth values by value when typed.
        assert!(m(T, json!(48), Some("48.0")));
        assert!(!m(S, json!(48), Some("48.0")));
        assert!(m(T, json!(true), Some("Y")) && m(T, json!(false), Some("N")));
        assert!(!m(T, json!(444444), Some("444,444")));
        assert!(m(C, json!(444444), Some("444,444")));
        assert!(m(C, json!(-1234.5), Some("-1,234.50")));
        assert!(!m(C, json!(12345), Some("12,34,5")));
        // Text is text: codes keep their zeros.
        assert!(!m(T, json!("001"), Some("1")));
        assert!(!m(T, json!("48.00"), Some("48")));
        assert!(!m(T, json!("Y"), Some("true")));
        assert!(m(C, json!("48.00"), Some("48")));
        assert!(!m(T, json!("a"), Some("b")));
        // NULL and empty text.
        assert!(m(T, json!(null), None) && m(S, json!(null), None));
        assert!(!m(T, json!(null), Some("")) && !m(T, json!(""), None));
        assert!(!m(S, json!(null), Some("")));
        assert!(m(C, json!(null), Some("")) && m(C, json!(""), None));
        // Dates and times by value.
        assert!(m(T, json!("2026-11-01"), Some("2026/11/01")));
        assert!(m(
            T,
            json!("2026-11-01T00:00:00"),
            Some("2026/11/01 00:00:00.000")
        ));
        assert!(m(T, json!("2021-05-13"), Some("13/05/2021")));
        assert!(m(
            T,
            json!("2021-05-10T17:38:07"),
            Some("2021/05/10 17:38:07.000")
        ));
        assert!(m(
            T,
            json!("2021-05-10T17:38:07.5"),
            Some("2021/05/10 17:38:07.500")
        ));
        assert!(!m(
            T,
            json!("2021-05-10T17:38:07"),
            Some("2021/05/10 17:38:08")
        ));
        assert!(!m(T, json!("2026-11-01"), Some("2026/11/02")));
        // Zero-padded parts are numbers, not digits run together.
        assert!(!m(
            T,
            json!("2026-01-02T10:00:00"),
            Some("2026-01-02 1:00:00")
        ));
        assert!(!m(
            T,
            json!("2026-01-02T01:00:00"),
            Some("2026-01-02 0:10:00")
        ));
        assert!(!m(
            C,
            json!("2026-01-02T10:00:00"),
            Some("2026-01-02 1:00:00")
        ));
        assert!(m(
            T,
            json!("2026-01-02T01:00:00"),
            Some("2026-01-02 1:00:00")
        ));
        // Day and month either way round only when compatible.
        assert!(!m(T, json!("2026-01-02"), Some("02/01/2026")));
        assert!(m(C, json!("2026-01-02"), Some("02/01/2026")));
        assert!(m(T, json!("2026-05-05"), Some("05/05/2026")));
        assert!(!m(C, json!("2026-01-02"), Some("2026-02-01")));
        // A column format settles separators and the order of day and month.
        assert!(matches(
            T,
            Some("###,###,##0"),
            &json!(444444),
            Some("444,444")
        ));
        assert!(matches(
            T,
            Some("dd/MM/yyyy"),
            &json!("2026-01-02"),
            Some("02/01/2026")
        ));
        assert!(!matches(
            T,
            Some("MM/dd/yyyy"),
            &json!("2026-01-02"),
            Some("02/01/2026")
        ));
        assert!(matches(
            T,
            Some("MM/dd/yyyy"),
            &json!("2026-02-01"),
            Some("02/01/2026")
        ));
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
compare = "compatible"
formats = { amount = "0,000", day = "dd/MM/yyyy" }
types = { id = "number" }
[[input]]
step = "in"
file = "i.csv"
"#;
        let t = parse(src).unwrap();
        assert_eq!(t.expect[0].columns, vec![("amount".into(), "total".into())]);
        assert_eq!(t.expect[0].compare, Compare::Compatible);
        assert_eq!(t.expect[0].types, vec![("id".into(), "number".into())]);
        assert_eq!(parse(&to_toml(&t)).unwrap(), t);
        assert!(
            parse("pipeline = \"p\"\n[[expect]]\nstep = \"a\"\nfile = \"b\"\ntypes = { id = \"date\" }\n")
                .unwrap_err()
                .contains("not a type here")
        );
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
                vec![Some("x,1".to_string()), Some("say \"hi\"".into())],
                vec![Some("2".into()), None]
            ]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A captured row without a column is reported, not read as NULL; no
    /// captured file is a failure, not zero rows.
    #[test]
    fn missing_keys_and_missing_capture() {
        let dir = std::env::temp_dir().join(format!("hoppin-ut-keys-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("e.csv"), "a,b\n1,\n2,\n").unwrap();
        let set = DataSet {
            step: "s".into(),
            file: "e.csv".into(),
            columns: Vec::new(),
            order: Vec::new(),
            compare: Compare::Typed,
            formats: Vec::new(),
            types: Vec::new(),
        };
        let cap = dir.join("cap.json");
        std::fs::write(&cap, "{\"a\":1,\"b\":null}\n{\"a\":2}\n").unwrap();
        let mut f = Vec::new();
        compare(&set, &dir, &cap, &mut f).unwrap();
        assert!(f.iter().any(|x| x.contains("no column b")), "{f:?}");
        let mut f = Vec::new();
        compare(&set, &dir, &dir.join("none.json"), &mut f).unwrap();
        assert!(f.iter().any(|x| x.contains("not captured")), "{f:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
