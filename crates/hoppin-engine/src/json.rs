//! JSON and JSON Lines files: `json-input` and `json-output` steps.
//!
//! Input: an array of objects (optionally found under a dotted `path`, such
//! as `data.items`) or one object per line. Nested objects become columns
//! named with dots (`customer.name`); arrays stay JSON text. Column types
//! come from the first rows: integers, exact decimals, booleans, text.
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
    /// One array of objects.
    Array,
}

impl JsonFormat {
    /// `lines`, `jsonl`, `ndjson`, `array`, `json`; `None`/`auto`: `None`.
    pub fn parse(s: Option<&str>) -> Result<Option<JsonFormat>, String> {
        Ok(match s.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
            None | Some("" | "auto") => None,
            Some("lines" | "jsonl" | "ndjson" | "json-lines") => Some(JsonFormat::Lines),
            Some("array" | "json") => Some(JsonFormat::Array),
            Some(other) => {
                return Err(format!(
                    "format `{other}` is not known; write format = \"lines\" (one object per line) or format = \"array\""
                ));
            }
        })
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
    records: Records,
}

impl JsonSource {
    pub fn open(
        path: &Path,
        format: Option<JsonFormat>,
        at: Option<&str>,
        columns: &[String],
    ) -> Result<JsonSource, String> {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let mut reader: Box<dyn BufRead + Send> = Box::new(BufReader::new(file));
        let format = match format {
            Some(f) => f,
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
            JsonFormat::Lines => {
                if at.is_some() {
                    return Err(
                        "`path` finds an array inside one document; it does not apply to JSON Lines (format = \"lines\")"
                            .into(),
                    );
                }
                Records::Lines { reader, line: 0 }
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
        JsonSource::start(name, records, columns)
    }

    /// Rows from pages that `fetch` returns one at a time (`None`: no more
    /// pages).
    pub fn from_pages(
        name: String,
        fetch: Box<dyn FnMut() -> Result<Option<Vec<J>>, String> + Send>,
        columns: &[String],
    ) -> Result<JsonSource, String> {
        let records = Records::Pages {
            fetch,
            page: Vec::new().into_iter(),
            n: 0,
        };
        JsonSource::start(name, records, columns)
    }

    fn start(name: String, mut records: Records, columns: &[String]) -> Result<JsonSource, String> {
        let mut buffered = std::collections::VecDeque::new();
        while buffered.len() < SAMPLE {
            match next_record(&mut records)? {
                Some(r) => buffered.push_back(r),
                None => break,
            }
        }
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
            None => next_record(&mut self.records)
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
            json_value(v, &mut s);
        }
        s.push('}');
        if self.format == JsonFormat::Lines {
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

fn json_value(v: &Value, s: &mut String) {
    match v {
        Value::Null => s.push_str("null"),
        Value::Bool(b) => s.push_str(if *b { "true" } else { "false" }),
        Value::Int(i) => s.push_str(&i.to_string()),
        Value::Decimal(d) => s.push_str(d),
        Value::Float(f) if f.is_finite() => s.push_str(&f.to_string()),
        Value::Float(_) => s.push_str("null"),
        Value::Text(t) => s.push_str(&serde_json::to_string(t).expect("a string")),
        Value::Date(_) | Value::Timestamp(_) => {
            s.push_str(&serde_json::to_string(&v.to_string()).expect("a string"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str, format: Option<JsonFormat>, at: Option<&str>) -> (Schema, Vec<Item>) {
        let dir = std::env::temp_dir().join(format!("hoppin-json-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(format!("{}.json", text.len()));
        std::fs::write(&p, text).unwrap();
        let mut s = JsonSource::open(&p, format, at, &[]).unwrap();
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

    #[test]
    fn helpful_errors() {
        let dir = std::env::temp_dir().join(format!("hoppin-json-e-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("doc.json");
        std::fs::write(&p, "{\"data\":{\"items\":[]}}").unwrap();
        let e = JsonSource::open(&p, None, Some("data.itms"), &[])
            .err()
            .unwrap();
        assert!(e.contains("did you mean `items`"), "{e}");
        let e = JsonSource::open(&p, Some(JsonFormat::Array), None, &[])
            .err()
            .unwrap();
        assert!(e.contains("path = \"data.items\""), "{e}");
    }
}
