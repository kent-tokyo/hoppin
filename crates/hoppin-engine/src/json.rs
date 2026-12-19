//! JSON and JSON Lines files: `json-input` and `json-output` steps.
//!
//! Input: an array of objects (optionally found under a dotted `path`, such
//! as `data.items`) or one object per line. Nested objects become columns
//! named with dots (`customer.name`); arrays stay JSON text. Column types
//! come from the first rows: integers, exact decimals, booleans, text.
//!
//! `explode` turns an array inside each record (order lines inside an
//! order) into one row per element: the record's other columns repeat and
//! the element's keys become columns named after the array (`lines.sku`).
//!
//! Output: one object per line (JSON Lines) or one array.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;

use hoppin_core::data::{
    DataError, DataType, Field, Item, Location, RecordSource, Rejected, Row, Schema, Value,
};
use hoppin_core::output::OutputFile;
use serde_json::{Map, Value as J};

/// Rows looked at to choose the columns and their types.
const SAMPLE: usize = 1000;

/// `format` of a JSON step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JsonFormat {
    /// One object per line.
    Lines,
    /// Internal test capture: preserve non-finite floats as strings.
    TestLines,
    /// One array of objects.
    Array,
    /// YAML (input only): a list, one mapping, or several documents
    /// (`---`), each document one row.
    Yaml,
    /// Hop YAML input: selected lists are aligned by position.
    HopYaml,
}

impl JsonFormat {
    /// `lines`, `jsonl`, `ndjson`, `array`, `json`; `None`/`auto`: `None`.
    pub fn parse(s: Option<&str>) -> Result<Option<JsonFormat>, String> {
        Ok(match s.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
            None | Some("" | "auto") => None,
            Some("lines" | "jsonl" | "ndjson" | "json-lines") => Some(JsonFormat::Lines),
            Some("__test_lines") => Some(JsonFormat::TestLines),
            Some("array" | "json") => Some(JsonFormat::Array),
            Some("yaml" | "yml") => Some(JsonFormat::Yaml),
            Some("hop-yaml") => Some(JsonFormat::HopYaml),
            Some(other) => {
                return Err(format!(
                    "format `{other}` is not known; write format = \"lines\" (one object per line), format = \"array\" or format = \"yaml\""
                ));
            }
        })
    }
}

/// `explode` of a JSON step: arrays inside each record made into rows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Explode {
    /// Column names of the arrays (as the record flattens: `order.lines`),
    /// one level after another (`lines`, then `lines.serials`).
    pub paths: Vec<String>,
    /// Column for each level's element position (1, 2, ...), in the order
    /// of `paths`.
    pub index: Vec<String>,
    /// Keep a record whose array is empty or missing, as one row with empty
    /// element columns (default), instead of dropping it.
    pub keep_empty: bool,
}

impl Explode {
    /// Nothing to explode.
    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }

    /// Checks the settings; `what` names the step in messages.
    pub fn check(&self) -> Result<(), String> {
        if self.index.len() > self.paths.len() {
            return Err(format!(
                "`explode-index` names {} columns for {} arrays in `explode`; give one name per array",
                self.index.len(),
                self.paths.len()
            ));
        }
        for p in &self.paths {
            if p.trim().is_empty() || p.contains(['[', ']', '*']) {
                return Err(format!(
                    "explode `{p}`: name the array by its key, with dots for nested keys, for example explode = \"lines\" or \"order.lines\""
                ));
            }
        }
        Ok(())
    }
}

/// Records with their arrays made into rows.
struct Reader {
    records: Records,
    explode: Explode,
    pending: std::collections::VecDeque<Record>,
    /// Per level: keys of the first record seen, and whether any record had
    /// the array, for a helpful message when the name is wrong.
    seen: Vec<(Option<Vec<String>>, bool)>,
}

impl Reader {
    fn new(records: Records, explode: Explode) -> Reader {
        let seen = vec![(None, false); explode.paths.len()];
        Reader {
            records,
            explode,
            pending: std::collections::VecDeque::new(),
            seen,
        }
    }

    fn next(&mut self) -> Result<Option<Record>, String> {
        loop {
            if let Some(r) = self.pending.pop_front() {
                return Ok(Some(r));
            }
            let Some((n, rec)) = next_record(&mut self.records)? else {
                return Ok(None);
            };
            let m = match rec {
                Ok(m) if !self.explode.is_empty() => m,
                other => return Ok(Some((n, other))),
            };
            let mut rows = vec![m];
            for (level, path) in self.explode.paths.iter().enumerate() {
                let index = self.explode.index.get(level).map(String::as_str);
                let seen = &mut self.seen[level];
                let mut out = Vec::with_capacity(rows.len());
                for m in rows {
                    if seen.0.is_none() {
                        seen.0 = Some(m.keys().cloned().collect());
                    }
                    if m.contains_key(path) || has_object(&m, path) {
                        seen.1 = true;
                    }
                    explode_one(m, path, index, self.explode.keep_empty, &mut out);
                }
                rows = out;
            }
            self.pending.extend(rows.into_iter().map(|m| (n, Ok(m))));
        }
    }

    /// After the sample: an array name no record has is most likely a typo.
    fn check_names(&self) -> Result<(), String> {
        for (path, (keys, found)) in self.explode.paths.iter().zip(&self.seen) {
            let Some(keys) = keys else { continue };
            if *found {
                continue;
            }
            let arrays: Vec<&str> = keys.iter().map(String::as_str).collect();
            let hint = crate::suggest::closest(path, arrays.iter().copied())
                .map(|c| format!("did you mean `{c}`? "))
                .unwrap_or_default();
            return Err(format!(
                "explode `{path}`: no record has this key ({hint}keys: {})",
                arrays.join(", ")
            ));
        }
        Ok(())
    }
}

/// Whether `m` has columns flattened from an object at `path`.
fn has_object(m: &Map<String, J>, path: &str) -> bool {
    m.keys()
        .any(|k| k.len() > path.len() && k.starts_with(path) && k[path.len()..].starts_with('.'))
}

/// One row per element of the array at key `path` in `m`.
fn explode_one(
    mut m: Map<String, J>,
    path: &str,
    index: Option<&str>,
    keep_empty: bool,
    out: &mut Vec<Map<String, J>>,
) {
    let items = match m.remove(path) {
        None if has_object(&m, path) => {
            // A single object where the others have a list: it is already
            // flattened into `path.x` columns, one element.
            if let Some(ix) = index {
                m.insert(ix.to_string(), J::from(1u64));
            }
            out.push(m);
            return;
        }
        None | Some(J::Null) => Vec::new(),
        Some(J::Array(a)) => a,
        // One value where the others have a list: one element.
        Some(other) => vec![other],
    };
    if items.is_empty() {
        if keep_empty {
            out.push(m);
        }
        return;
    }
    let last = items.len() - 1;
    for (k, item) in items.into_iter().enumerate() {
        let mut r = if k == last {
            std::mem::take(&mut m)
        } else {
            m.clone()
        };
        if let Some(ix) = index {
            r.insert(ix.to_string(), J::from(k as u64 + 1));
        }
        match item {
            J::Object(o) if !o.is_empty() => flatten(path, o, &mut r),
            other => {
                r.insert(path.to_string(), other);
            }
        }
        out.push(r);
    }
}

enum Records {
    Lines {
        reader: Box<dyn BufRead + Send>,
        line: u64,
    },
    Array(std::vec::IntoIter<(u64, J)>),
    /// Pages fetched one after another (`rest-input`); rows numbered across
    /// pages.
    Pages {
        fetch: Box<dyn FnMut() -> Result<Option<Vec<J>>, String> + Send>,
        page: std::vec::IntoIter<J>,
        n: u64,
    },
}

/// The array of rows at dotted path `at` inside `doc` (the document itself
/// when `at` is `None`).
pub(crate) fn items_at(doc: J, at: Option<&str>) -> Result<Vec<J>, String> {
    // `$`: the whole document is one row.
    if at == Some("$") {
        return Ok(vec![doc]);
    }
    let mut node = doc;
    if let Some(p) = at {
        for part in p.split('.').filter(|s| !s.is_empty()) {
            node = match node {
                J::Object(mut m) => match m.remove(part) {
                    Some(v) => v,
                    None => {
                        let keys: Vec<&str> = m.keys().map(String::as_str).collect();
                        let hint = crate::suggest::closest(part, keys.iter().copied())
                            .map(|c| format!("did you mean `{c}`? "))
                            .unwrap_or_default();
                        return Err(format!(
                            "path `{p}`: no key `{part}` ({hint}keys: {})",
                            keys.join(", ")
                        ));
                    }
                },
                _ => {
                    return Err(format!("path `{p}`: `{part}` is not inside an object"));
                }
            };
        }
    }
    match node {
        J::Array(a) => Ok(a),
        J::Object(_) => Err(match first_array(&node, "") {
            None => "the document is an object, not an array of rows".to_string(),
            Some(p) => format!(
                "the document is an object; name the array of rows with path, for example path = \"{p}\""
            ),
        }),
        _ => Err("the document is not an array of rows".into()),
    }
}

/// The last text value of a document, in document order.
fn last_text(v: &mut J) -> Option<&mut String> {
    match v {
        J::String(s) => Some(s),
        J::Array(a) => a.last_mut().and_then(last_text),
        J::Object(m) => m.values_mut().next_back().and_then(last_text),
        _ => None,
    }
}

/// The rows of a YAML text: the documents (one row each), or the items
/// of the one document's list (or the list at `at`). A plain value in a
/// list becomes a row with it in the only column asked for (`value` when
/// none or several are).
fn yaml_documents(text: &str) -> Result<Vec<J>, String> {
    let mut docs: Vec<J> =
        serde_saphyr::from_multiple(text).map_err(|e| format!("not valid YAML: {e}"))?;
    docs.retain(|d| !d.is_null());
    if !text.ends_with('\n')
        && let Some(last) = docs.last_mut().and_then(last_text)
    {
        // A block scalar (`|`) ending the file without a line break has
        // none (the YAML reader adds one).
        let body = last.trim_end_matches('\n');
        if last.ends_with('\n')
            && body
                .lines()
                .last()
                .is_some_and(|l| text.trim_end().ends_with(l.trim()))
        {
            last.pop();
        }
    }
    Ok(docs)
}

fn yaml_items(text: &str, at: Option<&str>, columns: &[String]) -> Result<Vec<J>, String> {
    let mut docs = yaml_documents(text)?;
    let doc = match docs.len() {
        0 => return Ok(Vec::new()),
        1 => docs.pop().expect("one"),
        _ => J::Array(docs),
    };
    let doc = match (at, doc) {
        (None, J::Object(m)) => J::Array(vec![J::Object(m)]),
        (_, d) => d,
    };
    let key = match columns {
        [one] => one.clone(),
        _ => "value".to_string(),
    };
    Ok(items_at(doc, at)?
        .into_iter()
        .map(|v| match v {
            J::Object(m) => J::Object(m),
            other => {
                let mut m = Map::new();
                m.insert(key.clone(), other);
                J::Object(m)
            }
        })
        .collect())
}

/// Match Hop's map value rendering for string fields (in insertion order).
fn hop_yaml_text(v: &J) -> String {
    match v {
        J::Null => "null".into(),
        J::String(s) => s.clone(),
        J::Object(m) => format!(
            "{{{}}}",
            m.iter()
                .map(|(k, v)| format!("{k}:  {}", hop_yaml_text(v)))
                .collect::<Vec<_>>()
                .join(",")
        ),
        J::Array(a) => format!(
            "[{}]",
            a.iter().map(hop_yaml_text).collect::<Vec<_>>().join(", ")
        ),
        other => other.to_string(),
    }
}

fn contains_nested_array(v: &J) -> bool {
    match v {
        J::Array(_) => true,
        J::Object(m) => m.values().any(contains_nested_array),
        _ => false,
    }
}

/// Dotted keys and array wildcards; filters and recursive descent are refused.
fn hop_yaml_path(path: &str) -> Result<Vec<Vec<crate::funcs::JsonStep>>, String> {
    let p = path.trim().strip_prefix('$').unwrap_or(path.trim());
    if p.is_empty() {
        return Err("a YAML field path is required".into());
    }
    let mut parts = Vec::new();
    for part in p.split("[*]") {
        if part.contains(['[', ']', '*', '?', '(', ')', '@', '$'])
            || part.contains("..")
            || part.ends_with('.')
        {
            return Err("only dotted keys and [*] array wildcards are supported".into());
        }
        parts.push(crate::funcs::json_path(part)?);
    }
    if parts.iter().all(Vec::is_empty) {
        return Err("a YAML field path is required".into());
    }
    Ok(parts)
}

fn hop_yaml_values<'a>(doc: &'a J, path: &str, list_element: bool) -> Vec<&'a J> {
    let path = if list_element {
        path.strip_prefix("$[*]").unwrap_or(path)
    } else {
        path
    };
    let Ok(parts) = hop_yaml_path(path) else {
        return Vec::new();
    };
    let mut current = vec![doc];
    for (i, part) in parts.iter().enumerate() {
        if i > 0 {
            current = current
                .into_iter()
                .flat_map(|v| match v {
                    J::Array(a) => a.iter().collect::<Vec<_>>(),
                    J::Object(m) => m.values().collect(),
                    _ => Vec::new(),
                })
                .collect();
        }
        current = current
            .into_iter()
            .map(|v| crate::funcs::json_follow(v, part).unwrap_or(&J::Null))
            .collect();
    }
    current
        .into_iter()
        .flat_map(|v| match v {
            J::Array(a) => a.iter().collect::<Vec<_>>(),
            _ => vec![v],
        })
        .collect()
}

/// Hop reads each selected field as a list, zips the lists to the longest,
/// broadcasts singleton values, and fills missing positions with nulls.
fn hop_yaml_items(text: &str, at: Option<&str>, columns: &[String]) -> Result<Vec<J>, String> {
    if columns.is_empty() {
        return Err("hop-yaml requires explicit columns".into());
    }
    for path in columns {
        hop_yaml_path(path)?;
    }
    let docs = yaml_documents(text)?;
    let mut rows = Vec::new();
    for document in docs {
        let list_document = at.is_none() && document.is_array();
        let items = if at.is_some() {
            items_at(document, at)?
        } else {
            match document {
                J::Array(a) => a,
                other => vec![other],
            }
        };
        for doc in items {
            let doc = match doc {
                J::Object(_) => doc,
                other => {
                    let mut map = Map::new();
                    map.insert(
                        if columns.len() == 1 {
                            columns[0].clone()
                        } else {
                            "value".into()
                        },
                        other,
                    );
                    J::Object(map)
                }
            };
            let fields: Vec<Vec<J>> = columns
                .iter()
                .map(|path| {
                    let values = hop_yaml_values(&doc, path, list_document);
                    if values.is_empty() {
                        vec![J::Null]
                    } else {
                        values.into_iter().cloned().collect()
                    }
                })
                .collect();
            let count = fields.iter().map(Vec::len).max().unwrap_or(1);
            for index in 0..count {
                let mut row = Map::new();
                for (name, values) in columns.iter().zip(&fields) {
                    let v = if values.len() == 1 {
                        &values[0]
                    } else {
                        values.get(index).unwrap_or(&J::Null)
                    };
                    if contains_nested_array(v) {
                        return Err("hop-yaml nested list values are not supported yet".into());
                    }
                    let v = if v.is_object() {
                        J::String(hop_yaml_text(v))
                    } else {
                        v.clone()
                    };
                    row.insert(name.clone(), v);
                }
                rows.push(J::Object(row));
            }
        }
    }
    Ok(rows)
}

/// The value at dotted path `at` inside `doc`, if there is one.
pub(crate) fn value_at<'a>(doc: &'a J, at: &str) -> Option<&'a J> {
    let mut node = doc;
    for part in at.split('.').filter(|s| !s.is_empty()) {
        node = node.as_object()?.get(part)?;
    }
    Some(node)
}

/// Dotted path of the first array of objects inside `v`, depth first.
fn first_array(v: &J, prefix: &str) -> Option<String> {
    let J::Object(m) = v else { return None };
    for (k, child) in m {
        let here = if prefix.is_empty() {
            k.clone()
        } else {
            format!("{prefix}.{k}")
        };
        match child {
            J::Array(_) => return Some(here),
            J::Object(_) => {
                if let Some(p) = first_array(child, &here) {
                    return Some(p);
                }
            }
            _ => {}
        }
    }
    None
}

/// A record's line or position, and its flattened object or why it is not one.
type Record = (u64, Result<Map<String, J>, String>);

pub struct JsonSource {
    name: String,
    schema: Schema,
    /// Rows read for the sample, handed out first.
    buffered: std::collections::VecDeque<Record>,
    records: Reader,
}

impl JsonSource {
    pub fn open(
        path: &Path,
        format: Option<JsonFormat>,
        at: Option<&str>,
        columns: &[String],
        explode: &Explode,
    ) -> Result<JsonSource, String> {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let mut reader: Box<dyn BufRead + Send> = Box::new(BufReader::new(file));
        let yaml_name = path
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("yaml") || x.eq_ignore_ascii_case("yml"));
        let format = match format {
            Some(f) => f,
            None if yaml_name => JsonFormat::Yaml,
            None => {
                // The first character that is not a space or a BOM.
                let buf = reader.fill_buf().map_err(|e| e.to_string())?;
                let first = String::from_utf8_lossy(&buf[..buf.len().min(4096)])
                    .trim_start_matches(['\u{feff}', ' ', '\t', '\r', '\n'])
                    .chars()
                    .next();
                if first == Some('[') || at.is_some() {
                    JsonFormat::Array
                } else {
                    JsonFormat::Lines
                }
            }
        };
        let records = match format {
            JsonFormat::Lines | JsonFormat::TestLines => {
                if at.is_some() {
                    return Err(
                        "`path` finds an array inside one document; it does not apply to JSON Lines (format = \"lines\")"
                            .into(),
                    );
                }
                Records::Lines { reader, line: 0 }
            }
            JsonFormat::Yaml | JsonFormat::HopYaml => {
                let mut text = String::new();
                reader
                    .read_to_string(&mut text)
                    .map_err(|e| format!("not UTF-8 text: {e}"))?;
                let text = text.trim_start_matches('\u{feff}');
                let items = if format == JsonFormat::HopYaml {
                    hop_yaml_items(text, at, columns)?
                } else {
                    yaml_items(text, at, columns)?
                };
                Records::Array(
                    items
                        .into_iter()
                        .enumerate()
                        .map(|(i, v)| (i as u64 + 1, v))
                        .collect::<Vec<_>>()
                        .into_iter(),
                )
            }
            JsonFormat::Array => {
                let mut text = String::new();
                reader
                    .read_to_string(&mut text)
                    .map_err(|e| format!("not UTF-8 text: {e}"))?;
                let doc: J = serde_json::from_str(text.trim_start_matches('\u{feff}'))
                    .map_err(|e| format!("not valid JSON: {e}"))?;
                let items = items_at(doc, at)?;
                Records::Array(
                    items
                        .into_iter()
                        .enumerate()
                        .map(|(i, v)| (i as u64 + 1, v))
                        .collect::<Vec<_>>()
                        .into_iter(),
                )
            }
        };
        JsonSource::start(name, records, columns, explode)
    }

    /// Rows from pages that `fetch` returns one at a time (`None`: no more
    /// pages).
    pub fn from_pages(
        name: String,
        fetch: Box<dyn FnMut() -> Result<Option<Vec<J>>, String> + Send>,
        columns: &[String],
        explode: &Explode,
    ) -> Result<JsonSource, String> {
        let records = Records::Pages {
            fetch,
            page: Vec::new().into_iter(),
            n: 0,
        };
        JsonSource::start(name, records, columns, explode)
    }

    fn start(
        name: String,
        records: Records,
        columns: &[String],
        explode: &Explode,
    ) -> Result<JsonSource, String> {
        explode.check()?;
        let mut records = Reader::new(records, explode.clone());
        let mut buffered = std::collections::VecDeque::new();
        while buffered.len() < SAMPLE {
            match records.next()? {
                Some(r) => buffered.push_back(r),
                None => break,
            }
        }
        records.check_names()?;
        let schema = infer(&buffered, columns);
        Ok(JsonSource {
            name,
            schema,
            buffered,
            records,
        })
    }
}

/// The next object (flattened) or the reason a record is not one.
fn next_record(records: &mut Records) -> Result<Option<Record>, String> {
    let (n, v) = match records {
        Records::Lines { reader, line } => loop {
            let mut s = String::new();
            let read = reader
                .read_line(&mut s)
                .map_err(|e| format!("line {}: {e}", *line + 1))?;
            if read == 0 {
                return Ok(None);
            }
            *line += 1;
            let t = s.trim().trim_start_matches('\u{feff}');
            if t.is_empty() {
                continue;
            }
            match serde_json::from_str::<J>(t) {
                Ok(v) => break (*line, v),
                Err(e) => return Ok(Some((*line, Err(format!("not valid JSON: {e}"))))),
            }
        },
        Records::Array(it) => match it.next() {
            Some(x) => x,
            None => return Ok(None),
        },
        Records::Pages { fetch, page, n } => loop {
            if let Some(v) = page.next() {
                *n += 1;
                break (*n, v);
            }
            match fetch()? {
                Some(items) => *page = items.into_iter(),
                None => return Ok(None),
            }
        },
    };
    Ok(Some((
        n,
        match v {
            J::Object(m) => {
                let mut flat = Map::new();
                flatten("", m, &mut flat);
                Ok(flat)
            }
            other => Err(format!("not an object (got {})", kind_name(&other))),
        },
    )))
}

fn flatten(prefix: &str, m: Map<String, J>, out: &mut Map<String, J>) {
    for (k, v) in m {
        let key = if prefix.is_empty() {
            k
        } else {
            format!("{prefix}.{k}")
        };
        match v {
            J::Object(inner) if !inner.is_empty() => flatten(&key, inner, out),
            other => {
                out.insert(key, other);
            }
        }
    }
}

fn kind_name(v: &J) -> &'static str {
    match v {
        J::Null => "null",
        J::Bool(_) => "true / false",
        J::Number(_) => "a number",
        J::String(_) => "text",
        J::Array(_) => "an array",
        J::Object(_) => "an object",
    }
}

/// Columns in order of first appearance (or `columns`), typed from the
/// sample.
fn infer(sample: &std::collections::VecDeque<Record>, columns: &[String]) -> Schema {
    let mut names: Vec<String> = columns.to_vec();
    if names.is_empty() {
        for (_, r) in sample {
            if let Ok(m) = r {
                for k in m.keys() {
                    if !names.contains(k) {
                        names.push(k.clone());
                    }
                }
            }
        }
    }
    let fields = names
        .into_iter()
        .map(|name| {
            let mut ty: Option<DataType> = None;
            for (_, r) in sample {
                let Ok(m) = r else { continue };
                let Some(v) = m.get(&name) else { continue };
                let t = match value(v) {
                    Value::Null => continue,
                    x => x.data_type().expect("not null"),
                };
                ty = Some(match (ty, t) {
                    (None, t) => t,
                    (Some(a), b) if a == b => a,
                    (Some(DataType::Integer), DataType::Decimal { precision, scale })
                    | (Some(DataType::Decimal { precision, scale }), DataType::Integer) => {
                        DataType::Decimal {
                            precision: precision.clamp(19, 38),
                            scale,
                        }
                    }
                    (
                        Some(DataType::Decimal {
                            precision: p1,
                            scale: s1,
                        }),
                        DataType::Decimal {
                            precision: p2,
                            scale: s2,
                        },
                    ) => {
                        let scale = s1.max(s2);
                        let int = (p1 - s1).max(p2 - s2);
                        DataType::Decimal {
                            precision: (int + scale).min(38),
                            scale,
                        }
                    }
                    _ => DataType::String,
                });
            }
            Field::new(name, ty.unwrap_or(DataType::String))
        })
        .collect();
    Schema::new(fields)
}

/// A JSON value as a Hoppin value: numbers exact where JSON wrote them
/// plainly, objects and arrays as JSON text.
fn value(v: &J) -> Value {
    match v {
        J::Null => Value::Null,
        J::Bool(b) => Value::Bool(*b),
        J::Number(n) => {
            if let Some(i) = n.as_i64() {
                Value::Int(i)
            } else {
                let s = n.to_string();
                Value::decimal(&s).unwrap_or_else(|| Value::Float(n.as_f64().unwrap_or(f64::NAN)))
            }
        }
        J::String(s) => Value::Text(s.clone()),
        other => Value::Text(other.to_string()),
    }
}

/// `v` as a value of column type `ty`, or why it does not fit.
fn fit(v: &J, ty: DataType) -> Result<Value, String> {
    let x = value(v);
    if x.is_null() {
        return Ok(x);
    }
    Ok(match (ty, x) {
        (DataType::String, Value::Text(s)) => Value::Text(s),
        (DataType::String, other) => Value::Text(match v {
            J::String(s) => s.clone(),
            _ => other.to_string(),
        }),
        (DataType::Integer, Value::Int(i)) => Value::Int(i),
        (DataType::Decimal { .. }, Value::Int(i)) => Value::Decimal(i.to_string()),
        (DataType::Decimal { .. }, d @ Value::Decimal(_)) => d,
        (DataType::Boolean, b @ Value::Bool(_)) => b,
        (DataType::Float, f @ Value::Float(_)) => f,
        (DataType::Float, Value::Int(i)) => Value::Float(i as f64),
        (ty, _) => {
            return Err(format!("{} where the column is {ty}", kind_name(v)));
        }
    })
}

impl RecordSource for JsonSource {
    fn schema(&self) -> &Schema {
        &self.schema
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        let next = match self.buffered.pop_front() {
            Some(r) => Some(r),
            None => self
                .records
                .next()
                .map_err(|e| DataError::new(Location::file(&self.name), e))?,
        };
        let Some((n, rec)) = next else {
            return Ok(None);
        };
        let loc = Location::file(&self.name).with_row(n);
        let reject = |loc: Location, reason: String, raw: String| {
            Ok(Some(Item::Rejected(Rejected {
                location: loc,
                reason,
                raw: vec![raw],
            })))
        };
        let m = match rec {
            Ok(m) => m,
            Err(e) => return reject(loc, e, String::new()),
        };
        let mut values = Vec::with_capacity(self.schema.len());
        for f in &self.schema.fields {
            match m.get(&f.name) {
                None => values.push(Value::Null),
                Some(v) => match fit(v, f.ty) {
                    Ok(x) => values.push(x),
                    Err(e) => {
                        return reject(
                            loc.with_column(&f.name),
                            format!(
                                "{e} (the type comes from the first {SAMPLE} rows; set it with a cast step after converting to text)"
                            ),
                            v.to_string(),
                        );
                    }
                },
            }
        }
        Ok(Some(Item::Row(Row { row: n, values })))
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}

/// Writes rows as JSON objects.
pub struct JsonWriter {
    file: Option<OutputFile>,
    format: JsonFormat,
    names: Vec<String>,
    rows: u64,
}

impl JsonWriter {
    pub fn new(file: OutputFile, format: JsonFormat) -> JsonWriter {
        JsonWriter {
            file: Some(file),
            format,
            names: Vec::new(),
            rows: 0,
        }
    }

    pub fn begin(&mut self, schema: &Schema) -> std::io::Result<()> {
        self.names = schema
            .fields
            .iter()
            .map(|f| serde_json::to_string(&f.name).expect("a string"))
            .collect();
        if self.format == JsonFormat::Array {
            self.file.as_mut().expect("open").write_all(b"[")?;
        }
        Ok(())
    }

    pub fn write(&mut self, row: &Row) -> std::io::Result<()> {
        let mut s = String::with_capacity(64);
        if self.format == JsonFormat::Array {
            s.push_str(if self.rows == 0 { "\n  " } else { ",\n  " });
        }
        s.push('{');
        for (i, (k, v)) in self.names.iter().zip(&row.values).enumerate() {
            if i > 0 {
                s.push(',');
            }
            s.push_str(k);
            s.push(':');
            json_value(v, &mut s, self.format == JsonFormat::TestLines);
        }
        s.push('}');
        if matches!(self.format, JsonFormat::Lines | JsonFormat::TestLines) {
            s.push('\n');
        }
        self.rows += 1;
        self.file.as_mut().expect("open").write_all(s.as_bytes())
    }

    pub fn finish(&mut self) -> std::io::Result<()> {
        let f = self.file.as_mut().expect("open");
        if self.format == JsonFormat::Array {
            f.write_all(if self.rows == 0 { b"]\n" } else { b"\n]\n" })?;
        }
        f.flush()
    }

    pub fn into_file(&mut self) -> Option<OutputFile> {
        self.file.take()
    }
}

fn json_value(v: &Value, s: &mut String, test_capture: bool) {
    match v {
        Value::Null => s.push_str("null"),
        Value::Bool(b) => s.push_str(if *b { "true" } else { "false" }),
        Value::Int(i) => s.push_str(&i.to_string()),
        Value::Decimal(d) => s.push_str(d),
        Value::Float(f) if f.is_finite() => s.push_str(&f.to_string()),
        Value::Float(f) if test_capture => {
            s.push_str(&serde_json::to_string(&f.to_string()).expect("a string"))
        }
        Value::Float(_) => s.push_str("null"),
        Value::Text(t) => s.push_str(&serde_json::to_string(t).expect("a string")),
        Value::Date(_) | Value::Timestamp(_) => {
            s.push_str(&serde_json::to_string(&v.to_string()).expect("a string"))
        }
    }
}

/// `json-explode`: one row per element of a JSON array held as text in a
/// column (`[{"sku":"A"},{"sku":"B"}]` → two rows). `path` finds the array
/// inside the text; `fields` take values out of each element (text columns,
/// in place of the JSON column); without `fields` the element itself
/// replaces the column. `number` adds the element's position (1, 2, ...).
/// `keep` keeps the JSON column, the new columns following it.
pub struct JsonExplode {
    column: String,
    keep: bool,
    path: Vec<crate::funcs::JsonStep>,
    fields: Vec<(String, Vec<crate::funcs::JsonStep>)>,
    number: Option<String>,
    keep_empty: bool,
    index: usize,
}

impl JsonExplode {
    /// `path` and the field paths: `$.items`, `items`, `$.items[*]`.
    pub fn new(
        column: String,
        path: Option<&str>,
        fields: &[(String, String)],
        number: Option<String>,
        keep_empty: bool,
        keep: bool,
    ) -> Result<JsonExplode, String> {
        if keep && fields.is_empty() {
            return Err(
                "`keep` keeps the JSON column next to the values that `fields` take out; set `fields` too, for example fields = { sku = \"sku\" }"
                    .into(),
            );
        }
        let path = match path {
            None => Vec::new(),
            Some(p) => {
                let p = p.trim();
                let p = p.strip_suffix("[*]").unwrap_or(p);
                crate::funcs::json_path(p).map_err(|e| format!("`path`: {e}"))?
            }
        };
        let fields = fields
            .iter()
            .map(|(name, p)| {
                // `$[*].sku` (Hop) is `sku` inside each element.
                let p = p.trim();
                let p = p.strip_prefix("$[*]").unwrap_or(p);
                crate::funcs::json_path(p)
                    .map(|steps| (name.clone(), steps))
                    .map_err(|e| format!("field `{name}`: {e}"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(JsonExplode {
            column,
            keep,
            path,
            fields,
            number,
            keep_empty,
            index: 0,
        })
    }
}

impl JsonExplode {
    /// The columns the new ones take the place of: the JSON column, or
    /// none just after it (`keep`).
    fn replaced(&self) -> std::ops::Range<usize> {
        if self.keep {
            self.index + 1..self.index + 1
        } else {
            self.index..self.index + 1
        }
    }
}

/// A JSON value as column text: strings as they are, the rest as JSON.
fn text_value(v: Option<&J>) -> Value {
    match v {
        None | Some(J::Null) => Value::Null,
        Some(J::String(s)) => Value::Text(s.clone()),
        Some(other) => Value::Text(other.to_string()),
    }
}

impl crate::transform::Transform for JsonExplode {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.index = input.index_of(&self.column).ok_or_else(|| {
            DataError::new(
                Location::default(),
                crate::suggest::unknown_column(&self.column, input),
            )
        })?;
        let mut new = Vec::new();
        if let Some(n) = &self.number {
            new.push(Field::new(n.clone(), DataType::Integer));
        }
        if self.fields.is_empty() {
            new.push(Field::new(self.column.clone(), DataType::String));
        } else {
            new.extend(
                self.fields
                    .iter()
                    .map(|(n, _)| Field::new(n.clone(), DataType::String)),
            );
        }
        let mut fields = input.fields.clone();
        fields.splice(self.replaced(), new);
        let mut seen = std::collections::HashSet::new();
        if let Some(dup) = fields.iter().find(|f| !seen.insert(f.name.as_str())) {
            return Err(DataError::new(
                Location::default(),
                format!(
                    "the rows already have a column `{}`; use another name",
                    dup.name
                ),
            ));
        }
        Ok(Schema::new(fields))
    }

    fn apply(&mut self, row: Row) -> Result<crate::transform::Outcome, DataError> {
        use crate::transform::Outcome;
        let doc = match &row.values[self.index] {
            Value::Null => None,
            Value::Text(t) if t.trim().is_empty() => None,
            Value::Text(t) => match serde_json::from_str::<J>(t) {
                Ok(v) => Some(v),
                Err(e) => {
                    return Ok(Outcome::Reject {
                        row,
                        reason: format!("not valid JSON: {e}"),
                        column: Some(self.column.clone()),
                    });
                }
            },
            other => {
                return Ok(Outcome::Reject {
                    reason: format!(
                        "{} is not JSON text",
                        other.data_type().map(|t| t.to_string()).unwrap_or_default()
                    ),
                    row,
                    column: Some(self.column.clone()),
                });
            }
        };
        let items: Vec<J> = match doc
            .as_ref()
            .and_then(|d| crate::funcs::json_follow(d, &self.path))
        {
            None | Some(J::Null) => Vec::new(),
            Some(J::Array(a)) => a.clone(),
            Some(other) => vec![other.clone()],
        };
        let width = self.number.is_some() as usize + self.fields.len().max(1);
        let make = |k: Option<usize>, item: Option<&J>| {
            let mut new = Vec::with_capacity(width);
            if self.number.is_some() {
                new.push(k.map_or(Value::Null, |k| Value::Int(k as i64 + 1)));
            }
            if self.fields.is_empty() {
                new.push(text_value(item));
            } else {
                for (_, steps) in &self.fields {
                    new.push(text_value(
                        item.and_then(|i| crate::funcs::json_follow(i, steps)),
                    ));
                }
            }
            let mut values = row.values.clone();
            values.splice(self.replaced(), new);
            Row {
                row: row.row,
                values,
            }
        };
        if items.is_empty() {
            return Ok(if self.keep_empty {
                Outcome::Keep(make(None, None))
            } else {
                Outcome::Skip
            });
        }
        Ok(Outcome::Many(
            items
                .iter()
                .enumerate()
                .map(|(k, item)| make(Some(k), Some(item)))
                .collect(),
        ))
    }
}

/// Parse YAML in an input column and append the selected fields. Input rows
/// are retained for every output row, matching Hop's field-input mode.
pub struct YamlFields {
    column: String,
    fields: Vec<(String, String)>,
    index: usize,
}

impl YamlFields {
    pub fn new(column: String, fields: Vec<(String, String)>) -> Result<Self, String> {
        if column.trim().is_empty() || fields.is_empty() {
            return Err("yaml-fields needs a column and at least one field".into());
        }
        let mut names = std::collections::HashSet::new();
        let mut normalized = Vec::new();
        for (name, path) in fields {
            if name.trim().is_empty() || !names.insert(name.clone()) {
                return Err("yaml-fields output names must be nonempty and unique".into());
            }
            let path = path.trim().strip_prefix("$.").unwrap_or(path.trim());
            hop_yaml_path(path).map_err(|e| format!("yaml-fields path for `{name}`: {e}"))?;
            normalized.push((name, path.to_string()));
        }
        Ok(Self {
            column,
            fields: normalized,
            index: 0,
        })
    }
}

impl crate::transform::Transform for YamlFields {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.index = input.index_of(&self.column).ok_or_else(|| {
            DataError::new(
                Location::default(),
                crate::suggest::unknown_column(&self.column, input),
            )
        })?;
        let mut fields = input.fields.clone();
        for (name, _) in &self.fields {
            if fields.iter().any(|f| &f.name == name) {
                return Err(DataError::new(
                    Location::default(),
                    format!("the rows already have a column `{name}`"),
                ));
            }
            fields.push(Field::new(name.clone(), DataType::String));
        }
        Ok(Schema::new(fields))
    }

    fn apply(&mut self, row: Row) -> Result<crate::transform::Outcome, DataError> {
        use crate::transform::Outcome;
        let text = match &row.values[self.index] {
            Value::Text(s) if !s.trim().is_empty() => s,
            Value::Null | Value::Text(_) => return Ok(Outcome::Skip),
            _ => {
                return Ok(Outcome::Reject {
                    row,
                    reason: "the YAML field is not text".into(),
                    column: Some(self.column.clone()),
                });
            }
        };
        let columns: Vec<String> = self.fields.iter().map(|(_, path)| path.clone()).collect();
        let parsed = match hop_yaml_items(text, None, &columns) {
            Ok(parsed) => parsed,
            Err(error) => {
                return Ok(Outcome::Reject {
                    row,
                    reason: error,
                    column: Some(self.column.clone()),
                });
            }
        };
        let rows = parsed
            .into_iter()
            .map(|item| {
                let mut values = row.values.clone();
                for (_, path) in &self.fields {
                    values.push(text_value(item.get(path)));
                }
                Row {
                    row: row.row,
                    values,
                }
            })
            .collect();
        Ok(Outcome::Many(rows))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nonfinite_test_capture_preserves_value_without_changing_json_output() {
        let mut standard = String::new();
        json_value(&Value::Float(f64::NAN), &mut standard, false);
        assert_eq!(standard, "null");
        let mut captured = String::new();
        json_value(&Value::Float(f64::NAN), &mut captured, true);
        assert_eq!(captured, "\"NaN\"");
        let mut empty = String::new();
        json_value(&Value::Null, &mut empty, true);
        assert_eq!(empty, "null");
    }

    fn read(text: &str, format: Option<JsonFormat>, at: Option<&str>) -> (Schema, Vec<Item>) {
        let dir = std::env::temp_dir().join(format!("hoppin-json-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(format!("{}.json", text.len()));
        std::fs::write(&p, text).unwrap();
        let mut s = JsonSource::open(&p, format, at, &[], &Explode::default()).unwrap();
        let mut items = Vec::new();
        while let Some(i) = s.next_item().unwrap() {
            items.push(i);
        }
        (s.schema().clone(), items)
    }

    #[test]
    fn lines_and_arrays() {
        let (schema, items) = read(
            "{\"id\":1,\"amount\":12.50,\"customer\":{\"name\":\"山田\"},\"tags\":[1,2]}\n\n{\"id\":2,\"amount\":3,\"ok\":true}\n[1]\n",
            None,
            None,
        );
        let names: Vec<&str> = schema.names().collect();
        assert_eq!(names, ["id", "amount", "customer.name", "tags", "ok"]);
        assert_eq!(schema.fields[0].ty, DataType::Integer);
        assert!(matches!(
            schema.fields[1].ty,
            DataType::Decimal { scale: 2, .. }
        ));
        let Item::Row(r) = &items[0] else { panic!() };
        assert_eq!(r.values[2], Value::Text("山田".into()));
        assert_eq!(r.values[3], Value::Text("[1,2]".into()));
        let Item::Row(r) = &items[1] else { panic!() };
        assert_eq!(r.values[1], Value::Decimal("3".into()));
        assert!(matches!(&items[2], Item::Rejected(x) if x.location.row == Some(4)));

        let (schema, items) = read(
            "{\"data\":{\"items\":[{\"a\":\"x\"},{\"a\":\"y\"}]}}",
            None,
            Some("data.items"),
        );
        assert_eq!(schema.names().collect::<Vec<_>>(), ["a"]);
        assert_eq!(items.len(), 2);
    }

    fn explode_read(text: &str, explode: Explode) -> Result<(Schema, Vec<Row>), String> {
        let dir = std::env::temp_dir().join(format!("hoppin-json-x-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(format!("{}-{}.json", text.len(), explode.paths.join("_")));
        std::fs::write(&p, text).unwrap();
        let mut s = JsonSource::open(&p, None, None, &[], &explode)?;
        let mut rows = Vec::new();
        while let Some(i) = s.next_item().unwrap() {
            let Item::Row(r) = i else { panic!("{i:?}") };
            rows.push(r);
        }
        Ok((s.schema().clone(), rows))
    }

    #[test]
    fn explode_arrays() {
        let orders = r#"[
            {"id": 1, "customer": {"name": "山田"}, "lines": [{"sku": "A", "qty": 2, "tags": ["x", "y"]}, {"sku": "B", "qty": 1, "tags": []}]},
            {"id": 2, "customer": {"name": "李"}, "lines": []},
            {"id": 3, "customer": {"name": "Kim"}, "lines": {"sku": "C", "qty": 5}}
        ]"#;
        let (schema, rows) = explode_read(
            orders,
            Explode {
                paths: vec!["lines".into()],
                index: vec!["line_no".into()],
                keep_empty: true,
            },
        )
        .unwrap();
        let names: Vec<&str> = schema.names().collect();
        assert_eq!(
            names,
            [
                "id",
                "customer.name",
                "line_no",
                "lines.sku",
                "lines.qty",
                "lines.tags"
            ]
        );
        let v = |r: &Row| {
            r.values
                .iter()
                .map(|v| v.to_string())
                .collect::<Vec<_>>()
                .join("|")
        };
        assert_eq!(
            rows.iter().map(v).collect::<Vec<_>>(),
            [
                "1|山田|1|A|2|[\"x\",\"y\"]",
                "1|山田|2|B|1|[]",
                "2|李||||",
                "3|Kim|1|C|5|",
            ]
        );
        assert_eq!(rows[1].row, 1, "the record's position");

        // Two levels; empty arrays dropped.
        let (schema, rows) = explode_read(
            orders,
            Explode {
                paths: vec!["lines".into(), "lines.tags".into()],
                index: vec![],
                keep_empty: false,
            },
        )
        .unwrap();
        assert_eq!(
            schema.names().collect::<Vec<_>>(),
            [
                "id",
                "customer.name",
                "lines.sku",
                "lines.qty",
                "lines.tags"
            ]
        );
        assert_eq!(
            rows.iter().map(v).collect::<Vec<_>>(),
            ["1|山田|A|2|x", "1|山田|A|2|y"]
        );

        let e = explode_read(
            orders,
            Explode {
                paths: vec!["line".into()],
                ..Explode::default()
            },
        )
        .unwrap_err();
        assert!(e.contains("did you mean `lines`"), "{e}");
        let e = Explode {
            paths: vec!["$.lines[*]".into()],
            ..Explode::default()
        }
        .check()
        .unwrap_err();
        assert!(e.contains("explode = \"lines\""), "{e}");
    }

    #[test]
    fn json_explode_step() {
        use crate::transform::{Outcome, Transform};
        let input = Schema::new(vec![
            Field::new("id", DataType::Integer),
            Field::new("doc", DataType::String),
            Field::new("note", DataType::String),
        ]);
        let row = |doc: Value| Row {
            row: 1,
            values: vec![Value::Int(7), doc, Value::Text("n".into())],
        };
        let mut x = JsonExplode::new(
            "doc".into(),
            Some("$.data.items[*]"),
            &[
                ("sku".into(), "sku".into()),
                ("品名".into(), "$[*].product.name".into()),
            ],
            Some("line_no".into()),
            true,
            false,
        )
        .unwrap();
        let out = x.output_schema(&input).unwrap();
        assert_eq!(
            out.names().collect::<Vec<_>>(),
            ["id", "line_no", "sku", "品名", "note"]
        );
        let doc = r#"{"data":{"items":[{"sku":"A","product":{"name":"りんご"}},{"sku":2}]}}"#;
        let Outcome::Many(rows) = x.apply(row(Value::Text(doc.into()))).unwrap() else {
            panic!()
        };
        let texts: Vec<String> = rows
            .iter()
            .map(|r| {
                r.values
                    .iter()
                    .map(|v| v.to_string())
                    .collect::<Vec<_>>()
                    .join("|")
            })
            .collect();
        assert_eq!(texts, ["7|1|A|りんご|n", "7|2|2||n"]);
        let Outcome::Keep(r) = x.apply(row(Value::Text("{\"data\":{}}".into()))).unwrap() else {
            panic!()
        };
        assert_eq!(r.values[1], Value::Null);
        assert!(matches!(
            x.apply(row(Value::Text("{oops".into()))).unwrap(),
            Outcome::Reject { .. }
        ));

        // No fields: the element replaces the column; empty arrays dropped.
        let mut x = JsonExplode::new("doc".into(), None, &[], None, false, false).unwrap();
        x.output_schema(&input).unwrap();
        let Outcome::Many(rows) = x
            .apply(row(Value::Text(r#"["a", {"b": 1}]"#.into())))
            .unwrap()
        else {
            panic!()
        };
        assert_eq!(rows[0].values[1], Value::Text("a".into()));
        assert_eq!(rows[1].values[1], Value::Text("{\"b\":1}".into()));
        assert!(matches!(
            x.apply(row(Value::Text("[]".into()))).unwrap(),
            Outcome::Skip
        ));

        let mut x = JsonExplode::new("dco".into(), None, &[], None, true, false).unwrap();
        let e = x.output_schema(&input).err().unwrap();
        assert!(e.message.contains("doc"), "{}", e.message);

        let mut x = JsonExplode::new(
            "doc".into(),
            None,
            &[("v".into(), "$[*].v".into())],
            None,
            true,
            true,
        )
        .unwrap();
        assert_eq!(
            x.output_schema(&input).unwrap().names().collect::<Vec<_>>(),
            ["id", "doc", "v", "note"]
        );
        assert!(JsonExplode::new("doc".into(), None, &[], None, true, true).is_err());
    }

    #[test]
    fn helpful_errors() {
        let dir = std::env::temp_dir().join(format!("hoppin-json-e-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("doc.json");
        std::fs::write(&p, "{\"data\":{\"items\":[]}}").unwrap();
        let e = JsonSource::open(&p, None, Some("data.itms"), &[], &Explode::default())
            .err()
            .unwrap();
        assert!(e.contains("did you mean `items`"), "{e}");
        let e = JsonSource::open(&p, Some(JsonFormat::Array), None, &[], &Explode::default())
            .err()
            .unwrap();
        assert!(e.contains("path = \"data.items\""), "{e}");
    }

    #[test]
    fn hop_yaml_wildcards_and_multiple_list_documents() {
        let input = "title: fixed\ntables:\n  - {name: alpha, id: 1}\n  - {name: beta, id: 2}\n";
        let paths = ["title", "$.tables[*].name", "$.tables[*].id"].map(str::to_string);
        let rows = hop_yaml_items(input, None, &paths).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["title"], "fixed");
        assert_eq!(rows[1]["$.tables[*].name"], "beta");
        assert_eq!(rows[1]["$.tables[*].id"], 2);
        let missing = "tables: [{id: 1}, {id: 2, name: beta}]";
        let rows = hop_yaml_items(missing, None, &paths[1..]).unwrap();
        assert!(rows[0]["$.tables[*].name"].is_null());
        assert_eq!(rows[1]["$.tables[*].name"], "beta");
        let input = "- {name: Anna}\n- {name: Ben}\n---\n- {name: Chris}\n- {name: Dana}\n";
        let rows = hop_yaml_items(input, None, &["$[*].name".into()]).unwrap();
        assert_eq!(
            rows.iter()
                .map(|r| r["$[*].name"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["Anna", "Ben", "Chris", "Dana"]
        );
        assert!(hop_yaml_path("$.tables[?(@.name)].name").is_err());
        assert!(hop_yaml_path("$.tables..name").is_err());
        assert!(hop_yaml_path("$.tables.").is_err());
    }

    #[test]
    fn yaml_fields_preserves_input_and_aligns_lists() {
        use crate::transform::{Outcome, Transform};
        let mut parser = YamlFields::new(
            "yaml".into(),
            vec![
                ("name".into(), "$.name".into()),
                ("tag".into(), "tag".into()),
            ],
        )
        .unwrap();
        let input = Schema::new(vec![
            Field::new("id", DataType::Integer),
            Field::new("yaml", DataType::String),
            Field::new("tail", DataType::String),
        ]);
        let output = parser.output_schema(&input).unwrap();
        assert_eq!(
            output.names().collect::<Vec<_>>(),
            ["id", "yaml", "tail", "name", "tag"]
        );
        let original = Row {
            row: 9,
            values: vec![
                Value::Int(1),
                Value::Text("name: Tokyo\ntag: [one, two]".into()),
                Value::Text("kept".into()),
            ],
        };
        let Outcome::Many(rows) = parser.apply(original.clone()).unwrap() else {
            panic!("expected rows")
        };
        assert_eq!(rows.len(), 2);
        assert_eq!(&rows[0].values[..3], &original.values);
        assert_eq!(
            rows[0].values[3..],
            [Value::Text("Tokyo".into()), Value::Text("one".into())]
        );
        assert_eq!(
            rows[1].values[3..],
            [Value::Text("Tokyo".into()), Value::Text("two".into())]
        );
        let bad = Row {
            row: 10,
            values: vec![Value::Int(2), Value::Text("x: [".into()), Value::Null],
        };
        assert!(matches!(parser.apply(bad).unwrap(), Outcome::Reject { .. }));
        assert!(
            YamlFields::new(
                "yaml".into(),
                vec![("x".into(), "$.items[?(@.x)].x".into())]
            )
            .is_err()
        );
        let mut wildcard =
            YamlFields::new("yaml".into(), vec![("n".into(), "$.items[*].name".into())]).unwrap();
        wildcard.output_schema(&input).unwrap();
        let row = Row {
            row: 12,
            values: vec![
                Value::Int(3),
                Value::Text("items: [{name: A}, {name: B}]".into()),
                Value::Text("keep".into()),
            ],
        };
        let Outcome::Many(rows) = wildcard.apply(row).unwrap() else {
            panic!("expected rows")
        };
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].values[3], Value::Text("B".into()));
        let mut duplicate =
            YamlFields::new("yaml".into(), vec![("id".into(), "id".into())]).unwrap();
        assert!(duplicate.output_schema(&input).is_err());
    }

    #[test]
    fn hop_yaml_aligns_lists_and_renders_maps_without_changing_yaml_mode() {
        let text = "name: A\na: [one, two, three]\nb: [xx, yy]\nempty: []\ninfo: {first: 1, nested: {second: 2}}\n";
        let columns = ["name", "a", "b", "empty", "info"].map(str::to_string);
        let rows = hop_yaml_items(text, None, &columns).unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0]["a"], "one");
        assert_eq!(rows[1]["b"], "yy");
        assert!(rows[2]["b"].is_null());
        assert!(rows[0]["empty"].is_null());
        assert_eq!(rows[2]["name"], "A");
        assert_eq!(rows[0]["info"], "{first:  1,nested:  {second:  2}}");
        let standard = yaml_items(text, None, &columns).unwrap();
        assert_eq!(standard.len(), 1);
        assert!(standard[0]["a"].is_array());
        assert!(hop_yaml_items(text, None, &[]).is_err());
        assert!(
            hop_yaml_items("info: {nested: [x, y]}", None, &["info".into()])
                .unwrap_err()
                .contains("nested list")
        );
    }

    #[test]
    fn hop_yaml_handles_nested_path_and_multiple_documents() {
        let columns = ["name".to_string(), "values".to_string()];
        let rows = hop_yaml_items(
            "---\nname: a\nvalues: [1, 2]\n---\nname: b\nvalues: [3]\n",
            None,
            &columns,
        )
        .unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1]["values"], 2);
        assert_eq!(rows[2]["name"], "b");
        let rows = hop_yaml_items(
            "items:\n  - name: first\n    values: [1, 2]\n  - name: second\n    values: [3]\n",
            Some("items"),
            &columns,
        )
        .unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[2]["name"], "second");
    }

    #[test]
    fn yaml_block_at_the_end_without_a_line_break() {
        let rows = yaml_items("a: 1\nq: |\n  SELECT 1", None, &[]).unwrap();
        assert_eq!(rows[0]["q"], "SELECT 1");
        let rows = yaml_items("a: 1\nq: |\n  SELECT 1\n", None, &[]).unwrap();
        assert_eq!(rows[0]["q"], "SELECT 1\n");
        let rows = yaml_items("q: |\n  x\n  y\nb: z", None, &[]).unwrap();
        assert_eq!(rows[0]["q"], "x\ny\n");
    }
}
