//! The test definition and its TOML file.

use super::*;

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

pub(super) fn text(v: &Value, what: &str) -> Result<String, String> {
    v.as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("{what} must be text in quotes"))
}

pub(super) fn data_set(v: &Value, what: &str, expect: bool) -> Result<DataSet, String> {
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
