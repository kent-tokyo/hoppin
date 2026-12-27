//! Reading JSON, JSON Lines and YAML files as rows.

use super::*;

use serde::de::{DeserializeSeed, Deserializer, MapAccess, Visitor};
use std::borrow::Cow;

/// Rows looked at to choose the columns and their types.
pub(super) const SAMPLE: usize = 1000;

/// Records with their arrays made into rows.
pub(super) struct Reader {
    pub(super) records: Records,
    pub(super) explode: Explode,
    pub(super) pending: std::collections::VecDeque<Record>,
    /// Per level: keys of the first record seen, and whether any record had
    /// the array, for a helpful message when the name is wrong.
    pub(super) seen: Vec<(Option<Vec<String>>, bool)>,
}

impl Reader {
    pub(super) fn new(records: Records, explode: Explode) -> Reader {
        let seen = vec![(None, false); explode.paths.len()];
        Reader {
            records,
            explode,
            pending: std::collections::VecDeque::new(),
            seen,
        }
    }

    pub(super) fn next(&mut self) -> Result<Option<Record>, String> {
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
    pub(super) fn check_names(&self) -> Result<(), String> {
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
pub(super) fn has_object(m: &Map<String, J>, path: &str) -> bool {
    m.keys()
        .any(|k| k.len() > path.len() && k.starts_with(path) && k[path.len()..].starts_with('.'))
}

/// One row per element of the array at key `path` in `m`.
pub(super) fn explode_one(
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

pub(super) enum Records {
    Lines {
        reader: Box<dyn BufRead + Send>,
        line: u64,
        /// The current line, reused.
        buf: Vec<u8>,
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

/// The last text value of a document, in document order.
pub(super) fn last_text(v: &mut J) -> Option<&mut String> {
    match v {
        J::String(s) => Some(s),
        J::Array(a) => a.last_mut().and_then(last_text),
        J::Object(m) => m.values_mut().next_back().and_then(last_text),
        _ => None,
    }
}

/// A record's line or position, and its flattened object or why it is not one.
pub(super) type Record = (u64, Result<Map<String, J>, String>);

pub struct JsonSource {
    pub(super) name: String,
    pub(super) schema: Schema,
    /// Rows read for the sample, handed out first.
    pub(super) buffered: std::collections::VecDeque<Record>,
    pub(super) records: Reader,
    /// JSON Lines rows after the sample can be read straight into the
    /// columns (nothing to explode, and no column name twice).
    pub(super) direct: bool,
    /// Rows of the lines read ahead and parsed together.
    ready: std::collections::VecDeque<Item>,
    /// Why the reading ahead stopped, reported after the rows before it.
    failed: Option<DataError>,
    /// Keys first seen after the rows the columns were taken from, with the
    /// row of each; `None` when every key is known or `columns` names them.
    unseen: Option<Vec<(String, u64)>>,
}

/// Late keys named in the warning; more would not help.
const UNSEEN_NAMED: usize = 20;

/// Lines read ahead to be parsed on several threads, and their size.
const BLOCK_LINES: usize = 4096;
const BLOCK_BYTES: usize = 1 << 20;
/// Fewer lines than this are not worth a thread.
const PER_THREAD: usize = 512;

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
                Records::Lines {
                    reader,
                    line: 0,
                    buf: Vec::new(),
                }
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

    pub(super) fn start(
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
        let direct = records.explode.is_empty()
            && schema
                .fields
                .iter()
                .enumerate()
                .all(|(i, f)| schema.fields[..i].iter().all(|g| g.name != f.name));
        let unseen = (columns.is_empty() && buffered.len() >= SAMPLE).then(Vec::new);
        Ok(JsonSource {
            unseen,
            ready: std::collections::VecDeque::new(),
            failed: None,
            direct,
            name,
            schema,
            buffered,
            records,
        })
    }
}

/// The next line that is not blank, without surrounding space; `line` counts
/// every line read.
fn next_line<'a>(
    reader: &mut Box<dyn BufRead + Send>,
    line: &mut u64,
    buf: &'a mut Vec<u8>,
) -> Result<Option<&'a str>, String> {
    loop {
        buf.clear();
        let read = reader
            .read_until(b'\n', buf)
            .map_err(|e| format!("line {}: {e}", *line + 1))?;
        if read == 0 {
            return Ok(None);
        }
        // Checked with SIMD: `read_line`'s check is a large share of the
        // parsing time.
        let text = simdutf8::basic::from_utf8(buf)
            .map_err(|_| format!("line {}: stream did not contain valid UTF-8", *line + 1))?;
        *line += 1;
        if !text.trim().trim_start_matches('\u{feff}').is_empty() {
            break;
        }
    }
    let text = simdutf8::basic::from_utf8(buf).expect("checked above");
    Ok(Some(text.trim().trim_start_matches('\u{feff}')))
}

/// An object's values by column, parsed without building a map for the row.
/// The flag: an object with a key that is no column is read the general way.
struct Columns<'s>(&'s [Field], bool);

impl<'de> DeserializeSeed<'de> for Columns<'_> {
    /// `None`: the object has to be read the general way.
    type Value = Option<Vec<Option<J>>>;

    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        d.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for Columns<'_> {
    type Value = Option<Vec<Option<J>>>;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("an object")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let Columns(fields, every_key) = self;
        let mut slots: Vec<Option<J>> =
            std::iter::repeat_with(|| None).take(fields.len()).collect();
        let mut general = false;
        // Records mostly list their keys in the columns' order.
        let mut next = 0;
        while let Some(key) = map.next_key::<Cow<'de, str>>()? {
            // Every value is read in full, so that what is not valid JSON is
            // rejected also in a key that is not a column.
            let value: J = map.next_value()?;
            // Nested objects are flattened, and serde_json gives some keys a
            // meaning of their own.
            general |=
                matches!(&value, J::Object(o) if !o.is_empty()) || key.starts_with("$serde_json::");
            let at = match fields.get(next) {
                Some(f) if f.name == key => Some(next),
                _ => fields.iter().position(|f| f.name == key),
            };
            if let Some(at) = at {
                slots[at] = Some(value);
                next = at + 1;
            } else {
                general |= every_key && !value.is_null();
            }
        }
        Ok((!general).then_some(slots))
    }
}

/// `t` read into the columns; `None` when it is not a flat, valid object.
fn columns_of(t: &str, fields: &[Field], every_key: bool) -> Option<Vec<Option<J>>> {
    if !t.starts_with('{') {
        return None;
    }
    let mut de = serde_json::Deserializer::from_str(t);
    let slots = Columns(fields, every_key).deserialize(&mut de).ok()?;
    de.end().ok()?;
    slots
}

/// The next object (flattened) or the reason a record is not one.
pub(super) fn next_record(records: &mut Records) -> Result<Option<Record>, String> {
    let (n, v) = match records {
        Records::Lines { reader, line, buf } => {
            let Some(t) = next_line(reader, line, buf)? else {
                return Ok(None);
            };
            match serde_json::from_str::<J>(t) {
                Ok(v) => (*line, v),
                Err(e) => return Ok(Some((*line, Err(format!("not valid JSON: {e}"))))),
            }
        }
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
    Ok(Some((n, flat_record(v))))
}

/// A record with its nested objects flattened, or why it is not one.
fn flat_record(v: J) -> Result<Map<String, J>, String> {
    match v {
        // Nothing nested: the map is already what flattening makes.
        J::Object(m)
            if !m
                .values()
                .any(|v| matches!(v, J::Object(o) if !o.is_empty())) =>
        {
            Ok(m)
        }
        J::Object(m) => {
            let mut flat = Map::new();
            flatten("", m, &mut flat);
            Ok(flat)
        }
        other => Err(format!("not an object (got {})", kind_name(&other))),
    }
}

pub(super) fn flatten(prefix: &str, m: Map<String, J>, out: &mut Map<String, J>) {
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

pub(super) fn kind_name(v: &J) -> &'static str {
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
pub(super) fn infer(sample: &std::collections::VecDeque<Record>, columns: &[String]) -> Schema {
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
pub(super) fn value(v: &J) -> Value {
    match v {
        J::Null => Value::Null,
        J::Bool(b) => Value::Bool(*b),
        J::Number(n) => {
            if let Some(i) = n.as_i64() {
                Value::Int(i)
            } else {
                let s = n.to_string();
                Value::decimal(&s).unwrap_or_else(|| match n.as_f64() {
                    // Too large or too small for a float: keep the digits
                    // rather than make NaN or 0 of them.
                    Some(f) if f.is_finite() && (f != 0.0 || is_zero(&s)) => Value::Float(f),
                    _ => Value::Text(s),
                })
            }
        }
        J::String(s) => Value::Text(s.clone()),
        other => Value::Text(other.to_string()),
    }
}

/// Whether a JSON number is zero as written (`0.0e999`).
fn is_zero(number: &str) -> bool {
    let digits = number.split(['e', 'E']).next().unwrap_or(number);
    digits.bytes().all(|b| !matches!(b, b'1'..=b'9'))
}

/// `v` as a value of column type `ty`, or why it does not fit.
pub(super) fn fit(v: &J, ty: DataType) -> Result<Value, String> {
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
        (ty, Value::Text(s)) if v.is_number() => {
            return Err(format!("{s} is out of range for {ty}"));
        }
        (ty, _) => {
            return Err(format!("{} where the column is {ty}", kind_name(v)));
        }
    })
}

/// A record's values, in the columns' order, as a row, or why one does not
/// fit its column.
fn row_of(schema: &Schema, name: &str, n: u64, slots: impl IntoIterator<Item = Option<J>>) -> Item {
    let mut values = Vec::with_capacity(schema.len());
    for (f, v) in schema.fields.iter().zip(slots) {
        let x = match v {
            None => Value::Null,
            Some(J::String(s)) if f.ty == DataType::String => Value::Text(s),
            Some(v) => match fit(&v, f.ty) {
                Ok(x) => x,
                Err(e) => {
                    return Item::Rejected(Rejected {
                        location: Location::file(name).with_row(n).with_column(&f.name),
                        reason: format!(
                            "{e} (the type comes from the first {SAMPLE} rows; set it with a cast step after converting to text)"
                        ),
                        raw: vec![v.to_string()],
                    });
                }
            },
        };
        values.push(x);
    }
    Item::Row(Row { row: n, values })
}

impl JsonSource {
    /// Reads the next lines and makes their rows, on several threads.
    fn read_block(&mut self) {
        let Records::Lines { reader, line, buf } = &mut self.records.records else {
            return;
        };
        let mut text = String::new();
        let mut lines: Vec<(u64, std::ops::Range<usize>)> = Vec::new();
        while lines.len() < BLOCK_LINES && text.len() < BLOCK_BYTES {
            match next_line(reader, line, buf) {
                Ok(Some(t)) => {
                    let start = text.len();
                    text.push_str(t);
                    lines.push((*line, start..text.len()));
                }
                Ok(None) => break,
                Err(e) => {
                    self.failed = Some(DataError::new(Location::file(&self.name), e));
                    break;
                }
            }
        }
        let (schema, name, text) = (&self.schema, self.name.as_str(), text.as_str());
        let every_key = self.unseen.is_some();
        // `None`: the line has to be read the general way.
        let parse = |part: &[(u64, std::ops::Range<usize>)]| -> Vec<Option<Item>> {
            part.iter()
                .map(|(n, at)| {
                    columns_of(&text[at.clone()], &schema.fields, every_key)
                        .map(|slots| row_of(schema, name, *n, slots))
                })
                .collect()
        };
        let threads = std::thread::available_parallelism()
            .map_or(1, |n| n.get())
            .min(4)
            .min(lines.len() / PER_THREAD)
            .max(1);
        let parsed: Vec<Vec<Option<Item>>> = if threads == 1 {
            vec![parse(&lines)]
        } else {
            std::thread::scope(|scope| {
                let mut parts = lines.chunks(lines.len().div_ceil(threads));
                let own = parts.next().unwrap_or_default();
                let others: Vec<_> = parts.map(|p| scope.spawn(move || parse(p))).collect();
                let mut all = vec![parse(own)];
                for other in others {
                    all.push(
                        other
                            .join()
                            .unwrap_or_else(|e| std::panic::resume_unwind(e)),
                    );
                }
                all
            })
        };
        for ((n, at), item) in lines.iter().zip(parsed.into_iter().flatten()) {
            let item = item.unwrap_or_else(|| {
                let rec = match serde_json::from_str::<J>(&text[at.clone()]) {
                    Ok(v) => {
                        // Nested records would each be parsed twice.
                        if matches!(&v, J::Object(m) if m.values().any(J::is_object)) {
                            self.direct = false;
                        }
                        flat_record(v)
                    }
                    Err(e) => Err(format!("not valid JSON: {e}")),
                };
                self.item(*n, rec)
            });
            self.ready.push_back(item);
        }
    }

    /// Notes the keys of a row that no column takes.
    fn note_unseen(&mut self, n: u64, m: &Map<String, J>) {
        let Some(unseen) = &mut self.unseen else {
            return;
        };
        for (key, value) in m {
            if unseen.len() < UNSEEN_NAMED
                && !value.is_null()
                && !self.schema.fields.iter().any(|f| f.name == *key)
                && !unseen.iter().any(|(k, _)| k == key)
            {
                unseen.push((key.clone(), n));
            }
        }
    }

    /// Says which keys were left out, once the input has been read.
    fn warn_unseen(&mut self) {
        let Some(unseen) = self.unseen.take().filter(|u| !u.is_empty()) else {
            return;
        };
        let keys: Vec<String> = unseen
            .iter()
            .map(|(k, n)| format!("`{k}` (first in row {n})"))
            .collect();
        eprintln!(
            "warning: {}: values of {} were left out, as the columns are the keys of the first \
             {SAMPLE} rows; name every column with `columns`",
            self.name,
            keys.join(", ")
        );
    }

    fn item(&mut self, n: u64, rec: Result<Map<String, J>, String>) -> Item {
        let mut m = match rec {
            Ok(m) => m,
            Err(reason) => {
                return Item::Rejected(Rejected {
                    location: Location::file(&self.name).with_row(n),
                    reason,
                    raw: vec![String::new()],
                });
            }
        };
        self.note_unseen(n, &m);
        // Column names are not repeated here unless `columns` repeats one,
        // so a value can be moved out of the record.
        if !self.direct {
            let slots = self.schema.fields.iter().map(|f| m.get(&f.name).cloned());
            return row_of(&self.schema, &self.name, n, slots);
        }
        let slots = self
            .schema
            .fields
            .iter()
            .map(|f| m.get_mut(&f.name).map(std::mem::take));
        row_of(&self.schema, &self.name, n, slots)
    }
}

impl RecordSource for JsonSource {
    fn schema(&self) -> &Schema {
        &self.schema
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        loop {
            if let Some(item) = self.ready.pop_front() {
                return Ok(Some(item));
            }
            if let Some(e) = self.failed.take() {
                return Err(e);
            }
            if !(self.direct && self.buffered.is_empty() && self.records.pending.is_empty()) {
                break;
            }
            let Records::Lines { .. } = self.records.records else {
                break;
            };
            self.read_block();
            if self.ready.is_empty() && self.failed.is_none() {
                self.warn_unseen();
                return Ok(None);
            }
        }
        let next = match self.buffered.pop_front() {
            Some(r) => Some(r),
            None => self
                .records
                .next()
                .map_err(|e| DataError::new(Location::file(&self.name), e))?,
        };
        if next.is_none() {
            self.warn_unseen();
        }
        Ok(next.map(|(n, rec)| self.item(n, rec)))
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}
