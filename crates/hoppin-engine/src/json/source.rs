//! Reading JSON, JSON Lines and YAML files as rows.

use super::*;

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
        Ok(JsonSource {
            name,
            schema,
            buffered,
            records,
        })
    }
}

/// The next object (flattened) or the reason a record is not one.
pub(super) fn next_record(records: &mut Records) -> Result<Option<Record>, String> {
    let (n, v) = match records {
        Records::Lines { reader, line, buf } => loop {
            buf.clear();
            let read = reader
                .read_until(b'\n', buf)
                .map_err(|e| format!("line {}: {e}", *line + 1))?;
            // Checked with SIMD: `read_line`'s check is a large share of
            // the parsing time.
            let s = simdutf8::basic::from_utf8(buf)
                .map_err(|_| format!("line {}: stream did not contain valid UTF-8", *line + 1))?;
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
        },
    )))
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
                Value::decimal(&s).unwrap_or_else(|| Value::Float(n.as_f64().unwrap_or(f64::NAN)))
            }
        }
        J::String(s) => Value::Text(s.clone()),
        other => Value::Text(other.to_string()),
    }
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
        // Records mostly list their keys in the columns' order: try the
        // next key before hashing the name.
        let mut in_order = m.iter();
        for f in &self.schema.fields {
            let v = match in_order.next() {
                Some((k, v)) if *k == f.name => Some(v),
                _ => m.get(&f.name),
            };
            match v {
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
