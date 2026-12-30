//! Rows as JSON blocks, as Hop's JSON Output writes them into a field: every
//! `size` rows (0: all of them) give one row, the last of the block, with
//! `{"name": [{…}, …]}` added. Keys come in the order Java's `HashMap` holds
//! them and text is escaped as `json-simple` does.
use super::{JsonBlockOptions, add, column, err};
use crate::transform::{Outcome, Rows, Transform};
use hoppin_core::data::{DataError, DataType, Row, Schema, Value};
use std::fmt::Write as _;

/// How much of a block is gathered before it is written to its file.
const CHUNK: usize = 64 * 1024;

pub(super) struct JsonBlock {
    c: JsonBlockOptions,
    /// (`"element":`, input column), in the order they are written.
    fields: Vec<(String, usize)>,
    /// The block so far: `{"name":[`, then its objects.
    json: String,
    count: usize,
    last: Option<Row>,
}

impl JsonBlock {
    pub(super) fn new(c: JsonBlockOptions) -> Self {
        Self {
            c,
            fields: Vec::new(),
            json: String::new(),
            count: 0,
            last: None,
        }
    }

    /// Adds the row's object to the block.
    fn push(&mut self, row: &Row) -> Result<(), DataError> {
        if self.count == 0 {
            self.json.push('{');
            quote(&mut self.json, &self.c.key);
            self.json.push_str(":[");
        } else {
            self.json.push(',');
        }
        self.json.push('{');
        for (i, (key, at)) in self.fields.iter().enumerate() {
            if i > 0 {
                self.json.push(',');
            }
            self.json.push_str(key);
            match &row.values[*at] {
                Value::Null => self.json.push_str("null"),
                Value::Bool(b) => {
                    let _ = write!(self.json, "{b}");
                }
                Value::Int(n) => {
                    let _ = write!(self.json, "{n}");
                }
                Value::Decimal(d) => self.json.push_str(d),
                Value::Float(x) if x.is_finite() => self.json.push_str(&java_double(*x)),
                Value::Float(_) => self.json.push_str("null"),
                Value::Text(t) => quote(&mut self.json, t),
                Value::Date(_) | Value::Timestamp(_) => {
                    return Err(err(
                        "a date is written with its column's format in Hop; turn it into text first",
                    ));
                }
            }
        }
        self.json.push('}');
        self.count += 1;
        Ok(())
    }

    fn full(&self) -> bool {
        self.c.size > 0 && self.count == self.c.size
    }

    fn take(&mut self) -> Option<Row> {
        let mut row = self.last.take()?;
        self.json.push_str("]}");
        let json = std::mem::take(&mut self.json);
        self.count = 0;
        row.values.push(Value::Text(json));
        Some(row)
    }
}

/// `json-simple`'s text.
fn quote(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '/' => out.push_str("\\/"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}' | '\u{2000}'..='\u{20ff}' => {
                let _ = write!(out, "\\u{:04X}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Java's `Double.toString`.
pub(crate) fn java_double(x: f64) -> String {
    let a = x.abs();
    if x == 0.0 || (1e-3..1e7).contains(&a) {
        let mut s = format!("{x}");
        if !s.contains('.') {
            s.push_str(".0");
        }
        return s;
    }
    let s = format!("{x:e}");
    let (m, e) = s.split_once('e').unwrap_or((&s, "0"));
    let dot = if m.contains('.') { "" } else { ".0" };
    format!("{m}{dot}E{e}")
}

/// Where Java's `HashMap` puts each key: by bucket, then as inserted.
fn java_order(keys: &[&str]) -> Vec<usize> {
    let mut size = 16_usize;
    while keys.len() > size / 4 * 3 {
        size *= 2;
    }
    let bucket = |key: &str| {
        let h = key
            .encode_utf16()
            .fold(0_u32, |h, u| h.wrapping_mul(31).wrapping_add(u.into()));
        (h ^ (h >> 16)) as usize & (size - 1)
    };
    let mut order: Vec<usize> = (0..keys.len()).collect();
    order.sort_by_key(|&i| bucket(keys[i]));
    order
}

impl Transform for JsonBlock {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        // A key listed twice keeps its place and takes the later column.
        let mut pairs: Vec<(&str, usize)> = Vec::new();
        for f in &self.c.fields {
            let at = column(input, &f.column)?;
            match pairs.iter_mut().find(|p| p.0 == f.element) {
                Some(p) => p.1 = at,
                None => pairs.push((&f.element, at)),
            }
        }
        let keys: Vec<&str> = pairs.iter().map(|p| p.0).collect();
        self.fields = java_order(&keys)
            .into_iter()
            .map(|i| {
                let mut key = String::new();
                quote(&mut key, pairs[i].0);
                key.push(':');
                (key, pairs[i].1)
            })
            .collect();
        let mut s = input.clone();
        add(&mut s, &self.c.column, DataType::String)?;
        Ok(s)
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        self.push(&row)?;
        self.last = Some(row);
        match self.full().then(|| self.take()).flatten() {
            Some(row) => Ok(Outcome::Keep(row)),
            None => Ok(Outcome::Hold),
        }
    }

    fn finish(&mut self) -> Result<Rows<'_>, DataError> {
        Ok(Box::new(self.take().into_iter().map(Ok)))
    }
}

/// The blocks written to files, as Hop's JSON Output writes them: with a
/// block size, `name_0.json`, `name_1.json` and so on; without one, `file`.
pub struct BlockFile {
    block: JsonBlock,
    target: std::path::PathBuf,
    /// The file of the block being written, once some of it is.
    open: Option<hoppin_core::output::OutputFile>,
    files: Vec<hoppin_core::output::OutputFile>,
    written: usize,
    /// A file is made, empty, when there are no rows.
    create_empty: bool,
}

impl BlockFile {
    pub fn new(target: std::path::PathBuf, options: JsonBlockOptions, create_empty: bool) -> Self {
        Self {
            block: JsonBlock::new(options),
            target,
            open: None,
            files: Vec::new(),
            written: 0,
            create_empty,
        }
    }

    pub fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.block.output_schema(schema).map(|_| ())
    }

    /// Writes the block out as it grows, so it is never held whole.
    pub fn write(&mut self, row: &Row) -> Result<(), DataError> {
        self.block.push(row)?;
        if self.block.full() {
            self.close()?;
        } else if self.block.json.len() >= CHUNK {
            self.flush()?;
        }
        Ok(())
    }

    /// Writes what there is of the block, opening its file first.
    fn flush(&mut self) -> Result<(), DataError> {
        use std::io::Write;
        let file = match &mut self.open {
            Some(file) => file,
            open => {
                let target = if self.block.c.size > 0 {
                    numbered(&self.target, self.written)
                } else {
                    self.target.clone()
                };
                let file = hoppin_core::output::OutputFile::create(&target)
                    .map_err(|e| err(e.to_string()))?;
                open.insert(file)
            }
        };
        file.write_all(self.block.json.as_bytes())
            .map_err(|e| err(e.to_string()))?;
        self.block.json.clear();
        Ok(())
    }

    /// Ends the block's file.
    fn close(&mut self) -> Result<(), DataError> {
        if self.block.count > 0 {
            self.block.json.push_str("]}");
        }
        self.flush()?;
        self.files.extend(self.open.take());
        self.block.count = 0;
        self.written += 1;
        Ok(())
    }

    pub fn finish(&mut self) -> Result<(), DataError> {
        if self.block.count > 0 || (self.written == 0 && self.create_empty) {
            self.close()?;
        }
        Ok(())
    }

    pub fn take_files(&mut self) -> Vec<hoppin_core::output::OutputFile> {
        std::mem::take(&mut self.files)
    }
}

/// `out.json` -> `out_3.json`.
fn numbered(path: &std::path::Path, n: usize) -> std::path::PathBuf {
    let mut name = path.file_stem().unwrap_or_default().to_os_string();
    name.push(format!("_{n}"));
    if let Some(extension) = path.extension() {
        name.push(".");
        name.push(extension);
    }
    path.with_file_name(name)
}

#[cfg(test)]
mod tests {
    #[test]
    fn numbered_files_keep_the_extension() {
        let numbered = |p: &str| super::numbered(std::path::Path::new(p), 2);
        assert_eq!(numbered("a/out.json"), std::path::Path::new("a/out_2.json"));
        assert_eq!(
            numbered("out.js.json"),
            std::path::Path::new("out.js_2.json")
        );
        assert_eq!(numbered("out"), std::path::Path::new("out_2"));
    }
}
