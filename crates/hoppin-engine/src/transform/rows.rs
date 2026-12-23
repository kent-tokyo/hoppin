//! Steps that number, split, repeat and check rows.

use super::*;

/// Adds a column with 1, 2, 3, ... (`start`, `increment`). With `max`,
/// the next number after it starts over at `start`. With `reset`, the
/// count starts over whenever those columns change from the row before
/// (as Apache Hop's "add value fields changing sequence").
pub struct Sequence {
    pub(super) column: String,
    pub(super) start: i64,
    pub(super) increment: i64,
    pub(super) max: Option<i64>,
    pub(super) reset: Vec<String>,
    pub(super) reset_idx: Vec<usize>,
    pub(super) next: i64,
    pub(super) last: Option<Vec<Value>>,
}

impl Sequence {
    pub fn new(
        column: String,
        start: i64,
        increment: i64,
        max: Option<i64>,
        reset: Vec<String>,
    ) -> Sequence {
        Sequence {
            column,
            start,
            increment,
            max,
            reset,
            reset_idx: Vec::new(),
            next: start,
            last: None,
        }
    }
}

impl Transform for Sequence {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        if input.index_of(&self.column).is_some() {
            return Err(DataError::new(
                Location::default(),
                format!(
                    "the rows already have a column `{}`; give the sequence another name",
                    self.column
                ),
            ));
        }
        self.reset_idx = self
            .reset
            .iter()
            .map(|n| input.index_of(n).ok_or_else(|| missing(n, input)))
            .collect::<Result<_, _>>()?;
        let mut fields = input.fields.clone();
        fields.push(Field::new(self.column.clone(), DataType::Integer));
        Ok(Schema::new(fields))
    }

    fn apply(&mut self, mut row: Row) -> Result<Outcome, DataError> {
        if !self.reset_idx.is_empty() {
            let now: Vec<Value> = self
                .reset_idx
                .iter()
                .map(|&i| row.values[i].clone())
                .collect();
            if self.last.as_ref().is_some_and(|l| *l != now) {
                self.next = self.start;
            }
            self.last = Some(now);
        }
        let v = self.next;
        let mut n = v.saturating_add(self.increment);
        if let Some(max) = self.max {
            let over = if self.increment > 0 { n > max } else { n < max };
            if over {
                n = self.start;
            }
        }
        self.next = n;
        row.values.push(Value::Int(v));
        Ok(Outcome::Keep(row))
    }
}

/// How a value is cut: at a separator text, or at matches of a regular
/// expression.
pub enum Separator {
    Text(String),
    Pattern(regex::Regex),
    /// Text with parts that may be enclosed in a character (`"a, b",c`).
    Enclosed(String, char),
}

impl Separator {
    pub(super) fn split<'a>(&'a self, s: &'a str) -> Vec<std::borrow::Cow<'a, str>> {
        use std::borrow::Cow;
        match self {
            Separator::Text(t) => s.split(t.as_str()).map(Cow::Borrowed).collect(),
            Separator::Pattern(p) => p.split(s).map(Cow::Borrowed).collect(),
            Separator::Enclosed(sep, q) => split_enclosed(s, sep, *q)
                .into_iter()
                .map(Cow::Owned)
                .collect(),
        }
    }
}

/// Splits `s` at `sep` outside the enclosure `q`; enclosures are removed
/// and `qq` inside one is a single `q` (as Hop's Split field to rows).
pub(super) fn split_enclosed(s: &str, sep: &str, q: char) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut inside = false;
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        if c == q {
            let after = &rest[c.len_utf8()..];
            if inside && after.starts_with(q) {
                cur.push(q);
                rest = &after[q.len_utf8()..];
            } else {
                inside = !inside;
                rest = after;
            }
            continue;
        }
        if !inside && !sep.is_empty() && rest.starts_with(sep) {
            parts.push(std::mem::take(&mut cur));
            rest = &rest[sep.len()..];
            continue;
        }
        cur.push(c);
        rest = &rest[c.len_utf8()..];
    }
    parts.push(cur);
    parts
}

pub(super) fn text_of(v: &Value) -> Option<String> {
    match v {
        Value::Null => None,
        Value::Text(t) => Some(t.clone()),
        other => Some(other.to_string()),
    }
}

/// Splits a column into several text columns (`東京都 千代田区` → `都道府県`,
/// `市区町村`), in the column's place; missing parts are empty, extra parts
/// are left out. With `keep`, the column stays and the new ones follow it.
pub struct Split {
    pub(super) column: String,
    pub(super) separator: Separator,
    pub(super) into: Vec<String>,
    pub(super) keep: bool,
    pub(super) append: bool,
    pub(super) index: usize,
}

impl Split {
    pub fn new(column: String, separator: Separator, into: Vec<String>, keep: bool) -> Split {
        Split {
            column,
            separator,
            into,
            keep,
            append: false,
            index: 0,
        }
    }

    pub fn append_kept(mut self, append: bool) -> Self {
        self.append = append;
        self
    }
}

impl Transform for Split {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.index = input
            .index_of(&self.column)
            .ok_or_else(|| missing(&self.column, input))?;
        let mut fields = input.fields.clone();
        let at = if self.keep {
            if self.append {
                fields.len()
            } else {
                self.index + 1
            }
        } else {
            fields.remove(self.index);
            self.index
        };
        for (k, n) in self.into.iter().enumerate() {
            if fields.iter().any(|f| f.name == *n) {
                return Err(DataError::new(
                    Location::default(),
                    format!("the rows already have a column `{n}`; split into other names"),
                ));
            }
            fields.insert(at + k, Field::new(n.clone(), DataType::String));
        }
        Ok(Schema::new(fields))
    }

    fn apply(&mut self, mut row: Row) -> Result<Outcome, DataError> {
        let text = text_of(&row.values[self.index]);
        let mut parts: Vec<Value> = match &text {
            Some(t) => self
                .separator
                .split(t)
                .into_iter()
                .take(self.into.len())
                .map(|p| Value::Text(p.to_string()))
                .collect(),
            None => Vec::new(),
        };
        parts.resize(self.into.len(), Value::Null);
        let at = if self.keep {
            if self.append {
                row.values.len()
            } else {
                self.index + 1
            }
        } else {
            row.values.remove(self.index);
            self.index
        };
        row.values.splice(at..at, parts);
        Ok(Outcome::Keep(row))
    }
}

/// Adds a marker to the last input row, keeping at most one row in memory.
pub struct DetectLastRow {
    pub(super) column: Option<String>,
    pub(super) pending: Option<Row>,
}

impl DetectLastRow {
    pub fn new(column: Option<String>) -> Self {
        Self {
            column,
            pending: None,
        }
    }

    pub(super) fn mark(&self, mut row: Row, last: bool) -> Row {
        if self.column.is_some() {
            row.values.push(Value::Bool(last));
        }
        row
    }
}

impl Transform for DetectLastRow {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        let mut fields = input.fields.clone();
        if let Some(name) = &self.column {
            if input.index_of(name).is_some() {
                return Err(DataError::new(
                    Location::default(),
                    format!("the rows already have a column `{name}`"),
                ));
            }
            fields.push(Field::new(name.clone(), DataType::Boolean));
        }
        Ok(Schema::new(fields))
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        Ok(match self.pending.replace(row) {
            Some(previous) => Outcome::Keep(self.mark(previous, false)),
            None => Outcome::Hold,
        })
    }

    fn finish(&mut self) -> Result<Rows<'_>, DataError> {
        let row = self.pending.take().map(|row| self.mark(row, true));
        Ok(Box::new(row.into_iter().map(Ok)))
    }
}

/// Checks local filesystem paths supplied in an input column.
pub struct FileExists {
    pub(super) column: String,
    pub(super) result: String,
    pub(super) file_type: Option<String>,
    pub(super) base_dir: std::path::PathBuf,
    pub(super) index: Option<usize>,
}

impl FileExists {
    pub fn new(
        column: String,
        result: String,
        file_type: Option<String>,
        base_dir: std::path::PathBuf,
    ) -> Self {
        Self {
            column,
            result,
            file_type,
            base_dir,
            index: None,
        }
    }
}

impl Transform for FileExists {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.index = Some(
            input
                .index_of(&self.column)
                .ok_or_else(|| missing(&self.column, input))?,
        );
        let mut fields = input.fields.clone();
        fields.push(Field::new(self.result.clone(), DataType::Boolean));
        if let Some(name) = &self.file_type {
            fields.push(Field::new(name.clone(), DataType::String));
        }
        let mut seen = std::collections::HashSet::new();
        if let Some(field) = fields
            .iter()
            .find(|field| !seen.insert(field.name.as_str()))
        {
            return Err(DataError::new(
                Location::default(),
                format!("the rows already have a column `{}`", field.name),
            ));
        }
        Ok(Schema::new(fields))
    }

    fn apply(&mut self, mut row: Row) -> Result<Outcome, DataError> {
        let value = &row.values[self.index.expect("schema initialized")];
        let filename = match value {
            Value::Null => String::new(),
            Value::Text(text) => text.clone(),
            _ => {
                return Ok(Outcome::Reject {
                    row,
                    reason: "file-exists requires a text path".into(),
                    column: Some(self.column.clone()),
                });
            }
        };
        let scheme = filename.split_once(':').is_some_and(|(prefix, _)| {
            !prefix.is_empty()
                && prefix.as_bytes()[0].is_ascii_alphabetic()
                && prefix
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
                && !(cfg!(windows) && prefix.len() == 1)
        });
        if scheme || filename.contains("${") {
            return Ok(Outcome::Reject {
                row,
                reason: "file-exists supports local paths without unresolved variables".into(),
                column: Some(self.column.clone()),
            });
        }
        let metadata = if filename.is_empty() {
            None
        } else {
            let path = crate::definition::resolve_path(&filename, &self.base_dir);
            match std::fs::metadata(path) {
                Ok(metadata) => Some(metadata),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => {
                    return Ok(Outcome::Reject {
                        row,
                        reason: format!("cannot check path: {e}"),
                        column: Some(self.column.clone()),
                    });
                }
            }
        };
        if self.file_type.is_some()
            && metadata
                .as_ref()
                .is_some_and(|m| !m.is_file() && !m.is_dir())
        {
            return Ok(Outcome::Reject {
                row,
                reason: "file-exists cannot identify this filesystem object type".into(),
                column: Some(self.column.clone()),
            });
        }
        row.values.push(Value::Bool(metadata.is_some()));
        if self.file_type.is_some() {
            row.values.push(match metadata {
                Some(m) if m.is_file() => Value::Text("file".into()),
                Some(m) if m.is_dir() => Value::Text("folder".into()),
                _ => Value::Null,
            });
        }
        Ok(Outcome::Keep(row))
    }
}

/// Emits the input row followed by the requested number of copies.
pub struct CloneRows {
    pub(super) count: i64,
    pub(super) count_column: Option<String>,
    pub(super) index: Option<usize>,
    pub(super) flag: Option<String>,
    pub(super) number: Option<String>,
}

impl CloneRows {
    pub fn new(
        count: i64,
        count_column: Option<String>,
        flag: Option<String>,
        number: Option<String>,
    ) -> Self {
        Self {
            count,
            count_column,
            index: None,
            flag,
            number,
        }
    }
}

impl Transform for CloneRows {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.index = self
            .count_column
            .as_ref()
            .map(|name| input.index_of(name).ok_or_else(|| missing(name, input)))
            .transpose()?;
        let mut fields = input.fields.clone();
        if let Some(name) = &self.flag {
            fields.push(Field::new(name.clone(), DataType::Boolean));
        }
        if let Some(name) = &self.number {
            fields.push(Field::new(name.clone(), DataType::Integer));
        }
        let mut seen = std::collections::HashSet::new();
        if let Some(duplicate) = fields
            .iter()
            .find(|field| !seen.insert(field.name.as_str()))
        {
            return Err(DataError::new(
                Location::default(),
                format!("the rows already have a column `{}`", duplicate.name),
            ));
        }
        Ok(Schema::new(fields))
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        let count = if let Some(index) = self.index {
            let value = &row.values[index];
            let parsed = match value {
                Value::Int(n) => Some(*n),
                Value::Text(s) => s.trim().parse::<i64>().ok(),
                Value::Decimal(s) => s
                    .trim()
                    .split('.')
                    .next()
                    .and_then(|v| v.parse::<i64>().ok()),
                Value::Float(n) => Some((n + 0.5).floor() as i64),
                Value::Bool(b) => Some(i64::from(*b)),
                _ => None,
            };
            let Some(count) = parsed else {
                return Ok(Outcome::Reject {
                    row,
                    reason: "clone count must be a non-null integer".into(),
                    column: self.count_column.clone(),
                });
            };
            count
        } else {
            self.count
        };
        Ok(Outcome::Clones {
            row,
            count: count.max(0),
            flag: self.flag.is_some(),
            number: self.number.is_some(),
        })
    }
}

/// One row per part of a column (`A;B;C` → three rows). The part goes to
/// `to` (a new column at the end) or replaces the column; `number` adds the
/// part's position (1, 2, ...). An empty value gives one row with an empty
/// part.
pub struct SplitRows {
    pub(super) column: String,
    pub(super) separator: Separator,
    pub(super) to: Option<String>,
    pub(super) number: Option<String>,
    pub(super) index: usize,
}

impl SplitRows {
    pub fn new(
        column: String,
        separator: Separator,
        to: Option<String>,
        number: Option<String>,
    ) -> SplitRows {
        SplitRows {
            column,
            separator,
            to,
            number,
            index: 0,
        }
    }
}

impl Transform for SplitRows {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.index = input
            .index_of(&self.column)
            .ok_or_else(|| missing(&self.column, input))?;
        let mut fields = input.fields.clone();
        match &self.to {
            Some(n) => fields.push(Field::new(n.clone(), DataType::String)),
            None => fields[self.index].ty = DataType::String,
        }
        if let Some(n) = &self.number {
            fields.push(Field::new(n.clone(), DataType::Integer));
        }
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

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        let text = text_of(&row.values[self.index]);
        let parts: Vec<Value> = match &text {
            Some(t) => self
                .separator
                .split(t)
                .into_iter()
                .map(|p| Value::Text(p.into_owned()))
                .collect(),
            None => vec![Value::Null],
        };
        let rows = parts
            .into_iter()
            .enumerate()
            .map(|(k, part)| {
                let mut values = row.values.clone();
                match &self.to {
                    Some(_) => values.push(part),
                    None => values[self.index] = part,
                }
                if self.number.is_some() {
                    values.push(Value::Int(k as i64 + 1));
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
