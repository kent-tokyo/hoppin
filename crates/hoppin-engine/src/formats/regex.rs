//! Text files read line by line with a regular expression: each named group
//! is a column, as for access logs and other free-form text.

use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;

use hoppin_core::data::{
    DataError, DataType, Field, Item, Location, RecordSource, Rejected, Row, Schema, Value,
};
use hoppin_encoding::{TextEncoding, decode_strict};
use regex::Regex;

/// Longer lines stop the run: the file has no line breaks.
const LIMIT: u64 = 1024 * 1024;

/// What to do with a line the pattern does not match.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Unmatched {
    #[default]
    Error,
    Reject,
    Skip,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadOptions {
    pub pattern: String,
    pub encoding: Option<String>,
    pub skip_header: u64,
    pub unmatched: Unmatched,
}

/// The pattern, matching whole lines only, and the names of its groups.
pub(crate) fn compile(pattern: &str) -> Result<(Regex, Vec<String>), String> {
    // Checked as written first, so the message shows the user's pattern.
    Regex::new(pattern).map_err(|e| format!("`pattern`: {e}"))?;
    let regex = Regex::new(&format!("^(?:{pattern})$")).map_err(|e| format!("`pattern`: {e}"))?;
    let names: Vec<String> = regex
        .capture_names()
        .flatten()
        .map(str::to_string)
        .collect();
    if names.is_empty() {
        return Err(
            "`pattern` has no named group, so there are no columns; write them as (?<name>...)"
                .into(),
        );
    }
    Ok((regex, names))
}

pub struct Source {
    name: String,
    reader: BufReader<File>,
    regex: Regex,
    names: Vec<String>,
    encoding: TextEncoding,
    unmatched: Unmatched,
    schema: Schema,
    /// 1-based number of the last line read.
    n: u64,
    line: Vec<u8>,
}

impl Source {
    pub fn open(path: &Path, opts: &ReadOptions) -> Result<Source, String> {
        let encoding = super::fixed::encoding(opts.encoding.as_deref())?;
        let (regex, names) = compile(&opts.pattern)?;
        let file = File::open(path).map_err(|e| e.to_string())?;
        let mut reader = BufReader::new(file);
        if matches!(encoding, TextEncoding::Utf8 | TextEncoding::Utf8Bom)
            && reader
                .fill_buf()
                .map_err(|e| e.to_string())?
                .starts_with(b"\xEF\xBB\xBF")
        {
            reader.consume(3);
        }
        let schema = Schema::new(
            names
                .iter()
                .map(|n| Field::new(n.clone(), DataType::String))
                .collect(),
        );
        let mut source = Source {
            name: super::file_name(path),
            reader,
            regex,
            names,
            encoding,
            unmatched: opts.unmatched,
            schema,
            n: 0,
            line: Vec::new(),
        };
        for _ in 0..opts.skip_header {
            if !source.read_line().map_err(|e| e.to_string())? {
                break;
            }
        }
        Ok(source)
    }

    fn at(&self) -> Location {
        Location::file(&self.name).with_row(self.n)
    }

    /// Reads the next line into `self.line`, without its line break.
    fn read_line(&mut self) -> Result<bool, DataError> {
        self.line.clear();
        let n = (&mut self.reader)
            .take(LIMIT)
            .read_until(b'\n', &mut self.line)
            .map_err(|e| DataError::new(self.at(), e.to_string()))?;
        if n == 0 {
            return Ok(false);
        }
        self.n += 1;
        if self.line.last() == Some(&b'\n') {
            self.line.pop();
            if self.line.last() == Some(&b'\r') {
                self.line.pop();
            }
        } else if n as u64 == LIMIT {
            return Err(DataError::new(self.at(), "the line is longer than 1 MiB"));
        }
        Ok(true)
    }
}

impl RecordSource for Source {
    fn schema(&self) -> &Schema {
        &self.schema
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        while self.read_line()? {
            if self.line.is_empty() {
                continue;
            }
            let text = decode_strict(&self.line, self.encoding).map_err(|_| {
                DataError::new(
                    self.at(),
                    format!(
                        "the line is not {} text; check `encoding`",
                        self.encoding.name()
                    ),
                )
            })?;
            let Some(found) = self.regex.captures(&text) else {
                let reason = "the line does not match `pattern`";
                match self.unmatched {
                    Unmatched::Skip => continue,
                    Unmatched::Reject => {
                        return Ok(Some(Item::Rejected(Rejected {
                            location: self.at(),
                            reason: reason.into(),
                            raw: vec![text],
                        })));
                    }
                    Unmatched::Error => {
                        return Err(DataError::new(
                            self.at(),
                            format!(
                                "{reason} (unmatched = \"reject\" keeps such lines apart, \"skip\" leaves them out)"
                            ),
                        ));
                    }
                }
            };
            let values = self
                .names
                .iter()
                .map(|n| match found.name(n) {
                    Some(m) if !m.is_empty() => Value::Text(m.as_str().to_string()),
                    _ => Value::Null,
                })
                .collect();
            return Ok(Some(Item::Row(Row {
                row: self.n,
                values,
            })));
        }
        Ok(None)
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}
