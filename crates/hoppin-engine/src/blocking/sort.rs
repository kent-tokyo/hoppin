//! Sorting rows and the text keys rows are compared by.

use super::*;

/// A sort column: name, descending, text without letter case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SortKey {
    pub name: String,
    pub desc: bool,
    pub ignore_case: bool,
}

impl SortKey {
    /// Ascending, with letter case.
    pub fn plain(name: &str) -> SortKey {
        SortKey {
            name: name.to_string(),
            desc: false,
            ignore_case: false,
        }
    }
}

/// Parses sort keys: `"区分"`, `"金額 desc"`, `"売上 日 asc"`,
/// `"名前 ignore-case"`, `"名前 desc ignore-case"`.
pub fn sort_key(s: &str) -> SortKey {
    let mut t = s.trim();
    let mut key = SortKey {
        name: String::new(),
        desc: false,
        ignore_case: false,
    };
    while let Some((name, word)) = t.rsplit_once(char::is_whitespace) {
        match word.to_ascii_lowercase().as_str() {
            "desc" | "descending" => key.desc = true,
            "asc" | "ascending" => {}
            "ignore-case" => key.ignore_case = true,
            _ => break,
        }
        t = name.trim_end();
    }
    key.name = t.to_string();
    key
}

/// Text that is equal for equal values (`1`, `1.0` and `1.00` are one
/// value), for grouping and duplicate detection.
pub fn key_text(values: &[&Value]) -> String {
    let mut s = String::new();
    key_text_into(&mut s, values.iter().copied());
    s
}

/// [`key_text`] appended to `s`, so that a buffer can be reused.
pub(super) fn key_text_into<'a>(s: &mut String, values: impl Iterator<Item = &'a Value>) {
    for v in values {
        match v {
            Value::Null => s.push('\0'),
            Value::Bool(b) => s.push_str(if *b { "b1" } else { "b0" }),
            Value::Int(i) => {
                s.push('n');
                s.push_str(&i.to_string());
            }
            Value::Decimal(_) | Value::Float(_) => {
                s.push('n');
                let t = v.to_string();
                let t = if t.contains('.') {
                    t.trim_end_matches('0').trim_end_matches('.').to_string()
                } else {
                    t
                };
                s.push_str(if t == "-0" { "0" } else { &t });
            }
            Value::Text(t) => {
                s.push('t');
                // A separator inside a text is doubled, so that two lists
                // of values never make the same key.
                if t.contains('\u{1f}') {
                    s.push_str(&t.replace('\u{1f}', "\u{1f}\u{1f}"));
                } else {
                    s.push_str(t);
                }
            }
            Value::Date(d) => {
                s.push('d');
                s.push_str(&d.to_string());
            }
            Value::Timestamp(t) => {
                s.push('s');
                s.push_str(&t.to_string());
            }
        }
        s.push('\u{1f}');
    }
}

/// Sorts rows by columns (stable: equal rows keep their order).
pub struct Sort {
    pub(super) keys: Vec<SortKey>,
    pub(super) resolved: Vec<Key>,
    pub(super) buf: Vec<Row>,
    pub(super) size: usize,
    pub(super) budget: usize,
    pub(super) dir: PathBuf,
    pub(super) runs: Vec<Run>,
}

impl Sort {
    /// `keys`: columns and their order. `memory`: bytes before spilling.
    pub fn new(keys: Vec<SortKey>, memory: Option<usize>) -> Sort {
        Sort {
            keys,
            resolved: Vec::new(),
            buf: Vec::new(),
            size: 0,
            budget: memory.unwrap_or_else(step_memory),
            dir: std::env::temp_dir(),
            runs: Vec::new(),
        }
    }

    pub(super) fn spill(&mut self) -> Result<(), DataError> {
        let keys = &self.resolved;
        sort_rows(keys, &mut self.buf);
        let run = Run::write(&self.dir, "sort", self.buf.drain(..))?;
        self.runs.push(run);
        compact(&self.dir, "sort", &mut self.runs, &self.resolved)?;
        self.size = 0;
        Ok(())
    }
}

impl Transform for Sort {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.resolved = self
            .keys
            .iter()
            .map(|k| {
                Ok(Key {
                    index: input
                        .index_of(&k.name)
                        .ok_or_else(|| missing(&k.name, input))?,
                    desc: k.desc,
                    ignore_case: k.ignore_case,
                })
            })
            .collect::<Result<_, DataError>>()?;
        Ok(input.clone())
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        self.size += row_size(&row);
        self.buf.push(row);
        if self.size > self.budget {
            self.spill()?;
        }
        Ok(Outcome::Hold)
    }

    fn finish(&mut self) -> Result<Rows<'_>, DataError> {
        if self.runs.is_empty() {
            let keys = &self.resolved;
            let mut rows = std::mem::take(&mut self.buf);
            sort_rows(keys, &mut rows);
            return Ok(Box::new(rows.into_iter().map(Ok)));
        }
        if !self.buf.is_empty() {
            self.spill()?;
        }
        let mut merge = Merge::new(&self.runs, self.resolved.clone())?;
        Ok(Box::new(std::iter::from_fn(move || {
            merge.next_row().transpose()
        })))
    }
}

#[cfg(test)]
#[path = "../../tests/unit/key_text_tests.rs"]
mod key_text_tests;
