//! Reading a definition from TOML.

use super::*;

mod external;
mod fields;
mod files;
mod formats;
mod rows;

pub(super) fn unknown_key(key: &str, allowed: &[&str], what: &str) -> String {
    match closest(key, allowed.iter().copied()) {
        Some(c) => format!("unknown setting `{key}` in {what} (did you mean `{c}`?)"),
        None => format!(
            "unknown setting `{key}` in {what} (settings: {})",
            allowed.join(", ")
        ),
    }
}

pub(super) fn text(v: &Value, what: &str) -> Result<String, String> {
    match v {
        Value::String(s) => Ok(s.clone()),
        Value::Integer(i) => Ok(i.to_string()),
        Value::Float(f) => Ok(f.to_string()),
        Value::Boolean(b) => Ok(b.to_string()),
        _ => Err(format!("{what} must be text, for example \"value\"")),
    }
}

pub(crate) fn list(v: &Value, what: &str) -> Result<Vec<String>, String> {
    match v {
        Value::Array(a) => a.iter().map(|x| text(x, what)).collect(),
        Value::String(s) => Ok(vec![s.clone()]),
        _ => Err(format!("{what} must be a list, for example [\"a\", \"b\"]")),
    }
}

/// `["a", "b"]` (the same name on both sides) or `{ "a" = "x" }`.
pub(super) fn list_or_pairs(v: &Value, what: &str) -> Result<Vec<(String, String)>, String> {
    match v {
        Value::Table(_) => pairs(v, what),
        _ => Ok(list(v, what)?.into_iter().map(|c| (c.clone(), c)).collect()),
    }
}

pub(super) fn pairs(v: &Value, what: &str) -> Result<Vec<(String, String)>, String> {
    match v {
        Value::Table(t) => t
            .iter()
            .map(|(k, v)| Ok((k.clone(), text(v, &format!("{what}.{k}"))?)))
            .collect(),
        _ => Err(format!(
            "{what} must be a table, for example {{ \"old\" = \"new\" }}"
        )),
    }
}

/// Most tags on one definition, and most characters in one.
const MAX_TAGS: usize = 20;
const MAX_TAG_CHARS: usize = 50;

/// Reads `accept-findings = ["retry-adds-again@load"]`.
pub fn parse_accept_findings(value: &Value) -> Result<Vec<String>, String> {
    let shape = "accept-findings must be a list like [\"retry-adds-again@load\"] (code@name, as \
                 `hoppin run --check` shows them)";
    value
        .as_array()
        .ok_or(shape)?
        .iter()
        .map(|v| {
            let v = v.as_str().ok_or(shape)?;
            match v.split_once('@') {
                Some((code, at)) if !code.is_empty() && !at.is_empty() => Ok(v.to_string()),
                _ => Err(format!("{shape}; `{v}` has no code@name")),
            }
        })
        .collect()
}

/// Reads `tags = ["monthly", "sales"]`: trimmed, each one once.
pub fn parse_tags(value: &Value) -> Result<Vec<String>, String> {
    let shape = "tags must be a list of texts, like tags = [\"monthly\", \"sales\"]";
    let Value::Array(items) = value else {
        return Err(shape.into());
    };
    let mut tags: Vec<String> = Vec::new();
    for item in items {
        let tag = item.as_str().ok_or(shape)?.trim();
        if tag.is_empty() {
            return Err("tags: a tag is empty".into());
        }
        if tag.chars().any(char::is_control) {
            return Err(format!(
                "tags: `{}` has a line break or control character",
                tag.escape_debug()
            ));
        }
        if tag.chars().count() > MAX_TAG_CHARS {
            return Err(format!(
                "tags: `{tag}` is longer than {MAX_TAG_CHARS} characters"
            ));
        }
        if !tags.iter().any(|t| t == tag) {
            tags.push(tag.to_string());
        }
    }
    if tags.len() > MAX_TAGS {
        return Err(format!("tags: {} tags; use up to {MAX_TAGS}", tags.len()));
    }
    Ok(tags)
}

/// Parses definition text.
pub fn parse(src: &str) -> Result<PipelineDef, String> {
    let root: Table = src.parse().map_err(|e: toml::de::Error| {
        let msg = e.to_string();
        let hint = if msg.contains("invalid unquoted key") {
            "\n(names with characters other than A-Z, 0-9, `-` and `_` need quotes: { \"金額\" = \"数量 * 単価\" })"
        } else {
            ""
        };
        format!("not a valid definition file: {}{hint}", msg.trim())
    })?;
    const TOP: &[&str] = &[
        "format",
        "name",
        "description",
        "tags",
        "fail-on-rejected",
        "accept-findings",
        "parameters",
        "functions",
        "function-files",
        "steps",
        "hops",
        "layout",
        "canvas_notes",
        "setting_notes",
        "source_comments",
    ];
    // Before the keys: a newer file may well have keys this release lacks.
    if let Some(f) = root.get("format")
        && f.as_integer() != Some(1)
    {
        return Err("this file needs a newer Hoppin (`format` is not 1)".into());
    }
    for k in root.keys() {
        if !TOP.contains(&k.as_str()) {
            return Err(unknown_key(k, TOP, "the file"));
        }
    }
    let name = root
        .get("name")
        .map(|v| text(v, "name"))
        .transpose()?
        .unwrap_or_default();
    let description = root
        .get("description")
        .map(|v| text(v, "description"))
        .transpose()?;
    let tags = root
        .get("tags")
        .map(parse_tags)
        .transpose()?
        .unwrap_or_default();
    let parameters = root
        .get("parameters")
        .map(|v| pairs(v, "parameters"))
        .transpose()?
        .unwrap_or_default();
    let functions = root
        .get("functions")
        .map(crate::user_functions::parse_table)
        .transpose()?
        .unwrap_or_default();
    let function_files = root
        .get("function-files")
        .map(|v| list(v, "function-files"))
        .transpose()?
        .unwrap_or_default();
    let known = crate::user_functions::Known::new(&functions, !function_files.is_empty())?;

    let steps_v = root.get("steps").ok_or(
        "no steps: add a [[steps]] section for each step (an input, transforms, an output)",
    )?;
    let Value::Array(steps_a) = steps_v else {
        return Err("`steps` must be [[steps]] sections".into());
    };
    let mut steps = Vec::new();
    let mut names = BTreeSet::new();
    let mut distribute = BTreeSet::new();
    for (i, s) in steps_a.iter().enumerate() {
        let Value::Table(t) = s else {
            return Err(format!("step {} is not a [[steps]] section", i + 1));
        };
        let step = parse_step(t, i + 1, &known)?;
        match t
            .get("send")
            .map(|v| text(v, "send"))
            .transpose()?
            .as_deref()
        {
            None | Some("copy") => {}
            Some("distribute") => {
                distribute.insert(step.name.clone());
            }
            Some(other) => {
                return Err(format!(
                    "step {} (`{}`): unknown `send = \"{other}\"` (copy: every next step gets every row; distribute: the rows are dealt out in turn)",
                    i + 1,
                    step.name
                ));
            }
        }
        if !names.insert(step.name.clone()) {
            return Err(format!(
                "step {} (`{}`): another step has the same name; step names must be unique",
                i + 1,
                step.name
            ));
        }
        steps.push(step);
    }
    let mut hops = Vec::new();
    if let Some(h) = root.get("hops") {
        let Value::Array(a) = h else {
            return Err("`hops` must be [[hops]] sections with `from` and `to`".into());
        };
        for (i, h) in a.iter().enumerate() {
            let t = h
                .as_table()
                .ok_or_else(|| format!("hop {} is not a [[hops]] section", i + 1))?;
            for k in t.keys() {
                if !["from", "to", "when"].contains(&k.as_str()) {
                    return Err(unknown_key(
                        k,
                        &["from", "to", "when"],
                        &format!("hop {}", i + 1),
                    ));
                }
            }
            let get = |k: &str| -> Result<String, String> {
                let v = t
                    .get(k)
                    .ok_or_else(|| format!("hop {} needs `{k}`", i + 1))?;
                let v = text(v, k)?;
                if !names.contains(&v) {
                    let hint = closest(&v, names.iter().map(String::as_str))
                        .map(|c| format!(" (did you mean `{c}`?)"))
                        .unwrap_or_default();
                    return Err(format!("hop {}: no step named `{v}`{hint}", i + 1));
                }
                Ok(v)
            };
            let when = match t.get("when").map(|v| text(v, "when")).transpose()? {
                None => Route::Rows,
                Some(w) => match w.to_ascii_lowercase().as_str() {
                    "rows" | "" => Route::Rows,
                    "true" => Route::True,
                    "false" => Route::False,
                    "error" | "errors" => Route::Error,
                    other => {
                        return Err(format!(
                            "hop {}: unknown `when = \"{other}\"` (rows, true, false or error)",
                            i + 1
                        ));
                    }
                },
            };
            hops.push(HopDef {
                from: get("from")?,
                to: get("to")?,
                when,
            });
        }
    }
    let layout = match root.get("layout") {
        None => Vec::new(),
        Some(v) => parse_layout(v)?,
    };
    Ok(PipelineDef {
        name,
        description,
        tags,
        accept_findings: root
            .get("accept-findings")
            .map(parse_accept_findings)
            .transpose()?
            .unwrap_or_default(),
        fail_on_rejected: root
            .get("fail-on-rejected")
            .map(|v| v.as_bool().ok_or("fail-on-rejected must be true or false"))
            .transpose()?
            .unwrap_or(false),
        parameters,
        functions,
        function_files,
        steps,
        hops,
        distribute,
        layout,
        canvas_notes: root
            .get("canvas_notes")
            .map(parse_canvas_notes)
            .transpose()?
            .unwrap_or_default(),
        setting_notes: root
            .get("setting_notes")
            .map(parse_setting_notes)
            .transpose()?
            .unwrap_or_default(),
        source_comments: root
            .get("source_comments")
            .map(parse_source_comments)
            .transpose()?
            .unwrap_or_default(),
    })
}

/// `[layout]`: `step name = [x, y]`. Names of steps that are gone are
/// kept but not written back.
pub(crate) fn parse_layout(v: &Value) -> Result<Layout, String> {
    let t = v
        .as_table()
        .ok_or("`layout` must be a [layout] section: step name = [x, y]")?;
    let num = |v: &Value| {
        v.as_integer()
            .or_else(|| v.as_float().map(|f| f.round() as i64))
    };
    t.iter()
        .map(|(k, v)| match v.as_array().map(|a| a.as_slice()) {
            Some([x, y]) => match (num(x), num(y)) {
                (Some(x), Some(y)) => Ok((k.clone(), (x, y))),
                _ => Err(format!("layout of `{k}`: [x, y] must be numbers")),
            },
            _ => Err(format!("layout of `{k}` must be [x, y]")),
        })
        .collect()
}

/// Expected file names are literal basenames, resolved within the input directory.
pub fn validate_expected_file_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\', '*', '?', '\0'])
    {
        return Err("expected file name must be a literal basename".into());
    }
    Ok(())
}

/// Parse a SHA-256 digest without including its value in diagnostics.
pub fn parse_sha256(value: &str) -> Result<[u8; 32], String> {
    if value.len() != 64 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("expected SHA-256 digest must be 64 hexadecimal characters".into());
    }
    let mut bytes = [0u8; 32];
    for (i, pair) in value.as_bytes().as_chunks::<2>().0.iter().enumerate() {
        let digit = |b: u8| (b as char).to_digit(16).unwrap_or_default() as u8;
        bytes[i] = digit(pair[0]) * 16 + digit(pair[1]);
    }
    Ok(bytes)
}

/// CSV quote byte; zero disables quoting. Input is decoded as UTF-8 first.
pub fn csv_enclosure(value: Option<&str>) -> Result<u8, String> {
    match value {
        None => Ok(b'"'),
        Some("") => Ok(0),
        Some(s) if s.len() == 1 && s.is_ascii() && s.as_bytes()[0] != 0 => Ok(s.as_bytes()[0]),
        Some(_) => Err("`enclosure` must be empty or one non-NUL ASCII character".into()),
    }
}

/// Checks a `memory` setting (`512MB`); `${...}` is checked when it runs.
pub(super) const RULE_KEYS: &[&str] = &[
    "column",
    "required",
    "only-null",
    "type",
    "min",
    "max",
    "min-length",
    "max-length",
    "pattern",
    "not-pattern",
    "not-starts-with",
    "not-ends-with",
    "allowed",
    "message",
];

pub(super) fn rule(v: &Value, what: &str) -> Result<crate::validate::Rule, String> {
    let Value::Table(t) = v else {
        return Err(format!(
            "{what} must be a table, for example {{ column = \"金額\", min = \"0\" }}"
        ));
    };
    for k in t.keys() {
        if !RULE_KEYS.contains(&k.replace('_', "-").as_str()) {
            return Err(format!("{what}: {}", unknown_key(k, RULE_KEYS, "a rule")));
        }
    }
    let get = |k: &str| t.get(k).or_else(|| t.get(&k.replace('-', "_")));
    let s = |k: &str| -> Result<Option<String>, String> {
        get(k)
            .map(|v| text(v, k))
            .transpose()
            .map_err(|e| format!("{what}: {e}"))
    };
    let n = |k: &str| -> Result<Option<usize>, String> {
        match get(k) {
            None => Ok(None),
            Some(Value::Integer(i)) if *i >= 0 => Ok(Some(*i as usize)),
            Some(_) => Err(format!(
                "{what}: `{k}` is a number of characters, for example {k} = 10"
            )),
        }
    };
    let column = s("column")?.ok_or_else(|| format!("{what} needs a `column`"))?;
    let ty = match s("type")? {
        Some(x) if !x.contains("${") => Some(parse_type(&x).map_err(|e| format!("{what}: {e}"))?),
        _ => None,
    };
    let required = match get("required") {
        None => false,
        Some(Value::Boolean(b)) => *b,
        Some(_) => return Err(format!("{what}: `required` is true or false")),
    };
    let only_null = match get("only-null") {
        None => false,
        Some(Value::Boolean(b)) => *b,
        Some(_) => return Err(format!("{what}: `only-null` is true or false")),
    };
    for k in ["pattern", "not-pattern"] {
        if let Some(p) = s(k)?
            && !p.contains("${")
        {
            regex::Regex::new(&p).map_err(|e| format!("{what}: {k} `{p}`: {e}"))?;
        }
    }
    let r = crate::validate::Rule {
        column,
        required,
        only_null,
        ty,
        min: s("min")?,
        max: s("max")?,
        min_length: n("min-length")?,
        max_length: n("max-length")?,
        pattern: s("pattern")?,
        not_pattern: s("not-pattern")?,
        not_starts_with: s("not-starts-with")?.filter(|x| !x.is_empty()),
        not_ends_with: s("not-ends-with")?.filter(|x| !x.is_empty()),
        allowed: match get("allowed") {
            Some(v) => list(v, "allowed").map_err(|e| format!("{what}: {e}"))?,
            None => Vec::new(),
        },
        message: s("message")?,
    };
    if r == (crate::validate::Rule {
        column: r.column.clone(),
        message: r.message.clone(),
        ..Default::default()
    }) {
        return Err(format!(
            "{what}: no rule for `{}` (required, only-null, type, min, max, min-length, max-length, pattern, not-pattern, not-starts-with, not-ends-with, allowed)",
            r.column
        ));
    }
    Ok(r)
}

pub(super) fn memory(m: Option<String>) -> Result<Option<String>, String> {
    if let Some(v) = &m
        && !v.contains("${")
    {
        crate::spill::parse_memory(v)?;
    }
    Ok(m)
}

/// The table of one step, with readers for its keys.
pub(super) struct Fields<'a> {
    t: &'a Table,
    /// "step 2 (`name`)", to start error messages with.
    what: String,
    /// The step type, lower case with `-`.
    ty: String,
    functions: &'a crate::user_functions::Known,
}

impl<'a> Fields<'a> {
    pub(super) fn get(&self, k: &str) -> Option<&'a Value> {
        let t = self.t;
        t.get(k).or_else(|| t.get(&k.replace('-', "_")))
    }

    pub(super) fn req(&self, k: &str) -> Result<&'a Value, String> {
        let get = |k: &str| self.get(k);
        let what = &self.what;
        let ty = &self.ty;
        get(k).ok_or_else(|| format!("{what}: a {ty} step needs `{k}`"))
    }

    pub(super) fn opt(&self, k: &str) -> Result<Option<String>, String> {
        let get = |k: &str| self.get(k);
        let what = &self.what;
        get(k)
            .map(|v| text(v, k))
            .transpose()
            .map_err(|e| format!("{what}: {e}"))
    }

    pub(super) fn file(&self) -> Result<String, String> {
        let req = |k: &str| self.req(k);
        let what = &self.what;
        text(req("file")?, "file").map_err(|e| format!("{what}: {e}"))
    }

    /// Request headers for a file at an https:// URL.
    pub(super) fn file_headers(&self) -> Result<Vec<(String, String)>, String> {
        let get = |k: &str| self.get(k);
        let what = &self.what;
        match get("headers") {
                None => Ok(Vec::new()),
                Some(v) => pairs(v, "headers").map_err(|e| {
                    format!("{what}: {e}; for example headers = {{ Authorization = \"Bearer ${{API_TOKEN}}\" }}")
                }),
            }
    }

    pub(super) fn columns_list(&self) -> Result<Vec<String>, String> {
        let req = |k: &str| self.req(k);
        let what = &self.what;
        let v = list(req("columns")?, "columns").map_err(|e| format!("{what}: {e}"))?;
        if v.is_empty() {
            return Err(format!("{what}: `columns` is empty"));
        }
        Ok(v)
    }

    pub(super) fn explode(&self) -> Result<crate::json::Explode, String> {
        let get = |k: &str| self.get(k);
        let opt = |k: &str| self.opt(k);
        let what = &self.what;
        let names = |k: &str| -> Result<Vec<String>, String> {
            match get(k) {
                None => Ok(Vec::new()),
                Some(v) => list(v, k).map_err(|e| format!("{what}: {e}")),
            }
        };
        let paths = names("explode")?;
        let index = names("explode-index")?;
        let keep_empty = match opt("explode-empty")?.as_deref().map(str::trim) {
            None | Some("keep") => true,
            Some("drop") => false,
            Some(other) => {
                return Err(format!(
                    "{what}: explode-empty = \"{other}\" is not known; write \"keep\" (a record with an empty array stays as one row) or \"drop\""
                ));
            }
        };
        if paths.is_empty() && (!index.is_empty() || get("explode-empty").is_some()) {
            return Err(format!(
                "{what}: `explode-index` and `explode-empty` go with `explode`, the array to make into rows, for example explode = \"lines\""
            ));
        }
        let e = crate::json::Explode {
            paths,
            index,
            keep_empty,
        };
        e.check().map_err(|m| format!("{what}: {m}"))?;
        Ok(e)
    }

    pub(super) fn columns_pairs(&self) -> Result<Vec<(String, String)>, String> {
        let req = |k: &str| self.req(k);
        let what = &self.what;
        let v = pairs(req("columns")?, "columns").map_err(|e| format!("{what}: {e}"))?;
        if v.is_empty() {
            return Err(format!("{what}: `columns` is empty"));
        }
        Ok(v)
    }
}

fn parse_step(
    t: &Table,
    n: usize,
    functions: &crate::user_functions::Known,
) -> Result<StepDef, String> {
    let name = match t.get("name") {
        Some(v) => text(v, "name")?,
        None => return Err(format!("step {n} needs a `name`")),
    };
    let what = format!("step {n} (`{name}`)");
    let ty = match t.get("type") {
        Some(v) => text(v, "type")?.replace('_', "-").to_ascii_lowercase(),
        None => {
            return Err(format!("{what} needs a `type` ({})", STEP_TYPES.join(", ")));
        }
    };
    if ty == "todo" {
        let why = t
            .get("note")
            .and_then(|v| v.as_str())
            .map(|n| format!(" ({n})"))
            .unwrap_or_default();
        return Err(format!(
            "{what}: this is a draft. Replace the `todo` step with Hoppin steps{why}"
        ));
    }
    let Some(allowed) = step_keys(&ty) else {
        let hint = closest(&ty, STEP_TYPES.iter().copied())
            .map(|c| format!("did you mean `{c}`? "))
            .unwrap_or_default();
        return Err(format!(
            "{what}: unknown type `{ty}` ({hint}types: {})",
            STEP_TYPES.join(", ")
        ));
    };
    for k in t.keys() {
        let k2 = k.replace('_', "-");
        if !["name", "type", "note", "send"].contains(&k.as_str())
            && !allowed.contains(&k2.as_str())
        {
            return Err(format!(
                "{what}: {}",
                unknown_key(k, allowed, &format!("a {ty} step"))
            ));
        }
    }
    let f = Fields {
        t,
        what,
        ty,
        functions,
    };
    let kind = match f.ty.as_str() {
        "csv-input" | "excel-input" | "csv-output" | "excel-output" | "json-input"
        | "json-output" | "json-group-output" | "json-block-output" | "xml-output"
        | "xml-input" | "parquet-input" | "parquet-output" | "data-grid" | "properties-input"
        | "file-list" => files::step(&f)?,
        "fixed-width-input" | "fixed-width-output" | "dbf-input" | "avro-input" | "avro-output"
        | "access-input" | "arrow-input" | "arrow-output" | "regex-input" | "sas-input"
        | "spss-input" | "stata-input" | "shapefile-input" | "geojson-input"
        | "geopackage-input" | "ltsv-input" | "ltsv-output" | "dbf-output" | "ods-output" => {
            formats::step(&f)?
        }
        "rest-input"
        | "db-input"
        | "db-output"
        | "db-sync"
        | "dimension"
        | "diff"
        | "kafka-input"
        | "kafka-output"
        | "db-query"
        | "neo4j-cypher"
        | "ldap-input"
        | "ldap-output"
        | "neo4j-csv"
        | "mongodb-input"
        | "mongodb-output"
        | "mongodb-delete"
        | "http"
        | "clickhouse-input"
        | "clickhouse-output"
        | "firebird-input"
        | "firebird-output"
        | "cassandra-input"
        | "cassandra-output"
        | "dynamodb-input"
        | "dynamodb-output"
        | "elasticsearch-input"
        | "elasticsearch-output"
        | "trino-input"
        | "run-each"
        | "parquet-read"
        | "sftp-upload" => external::step(&f)?,
        "select" | "remove" | "copy-field" | "set-constant" | "rename" | "constant" | "cast"
        | "calc" | "map" | "if-null" | "flatten" | "split" | "split-rows" | "file-exists"
        | "json-explode" | "xml-explode" | "yaml-fields" | "hop-field-split" | "csv-fields"
        | "json-group" | "javascript" | "mask" | "if-null-type" => fields::step(&f)?,
        "filter" | "hop-row-status" | "hop-year-guard" | "sort" | "group-by" | "group-by-all"
        | "unique" | "unique-consecutive" | "join" | "lookup" | "db-lookup" | "switch"
        | "append" | "detect-last-row" | "clone-rows" | "sequence" | "window" | "sql"
        | "repeat" | "pivot" | "hop-pivot" | "unpivot" | "validate" | "delay" | "delay-fields"
        | "abort" | "log" | "detect-empty" | "to-result" | "from-result" | "set-variables" => {
            rows::step(&f)?
        }
        "reference-input" | "reference-output" => {
            let mut table = Table::new();
            for key in super::step_keys(&f.ty).unwrap() {
                if let Some(v) = f.get(key) {
                    table.insert((*key).into(), v.clone());
                }
            }
            if f.ty == "reference-input" {
                let c: crate::reference::Input = Value::Table(table)
                    .try_into()
                    .map_err(|e| format!("{}: {e}", f.what))?;
                c.validate()?;
                StepKind::ReferenceInput(Box::new(c))
            } else {
                let c: crate::reference::Output = Value::Table(table)
                    .try_into()
                    .map_err(|e| format!("{}: {e}", f.what))?;
                c.validate()?;
                StepKind::ReferenceOutput(Box::new(c))
            }
        }
        "external-udf" | "profile" | "quality-gate" | "schema-contract" | "reconcile"
        | "unit-convert" | "hierarchy" | "fuzzy-cluster" | "fuzzy-lookup" | "text-chunk"
        | "json-block" => {
            let mut table = Table::new();
            table.insert("type".into(), Value::String(f.ty.clone()));
            for key in super::step_keys(&f.ty).unwrap() {
                if let Some(v) = f.get(key) {
                    table.insert((*key).into(), v.clone());
                }
            }
            let c: crate::reliability::Definition = Value::Table(table)
                .try_into()
                .map_err(|e| format!("{}: {e}", f.what))?;
            c.validate().map_err(|e| format!("{}: {e}", f.what))?;
            StepKind::Reliability(Box::new(c))
        }
        _ => StepKind::Pass,
    };
    Ok(StepDef {
        name,
        kind,
        note: f.opt("note")?,
    })
}
