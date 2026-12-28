//! LTSV: one record per line, `label:value` parts separated by tabs. The
//! columns are the labels seen on any line.

use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, Write};
use std::path::Path;

use hoppin_core::data::{DataError, Item, Location, RecordSource, Row, Schema};
use hoppin_core::output::OutputFile;
use hoppin_encoding::{TextEncoding, decode_strict, encode_strict};

use super::records::{self, Cell, Columns};

/// A longer line means the file is not LTSV.
const MAX_LINE: u64 = 16 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadOptions {
    pub columns: Vec<String>,
    pub encoding: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteOptions {
    pub encoding: Option<String>,
}

/// UTF-8 when not set. UTF-16 has no single-byte line breaks and tabs.
pub(crate) fn encoding(name: Option<&str>) -> Result<TextEncoding, String> {
    let Some(name) = name else {
        return Ok(TextEncoding::Utf8);
    };
    let e: TextEncoding = name.parse().map_err(|e| format!("`encoding`: {e}"))?;
    if !e.is_ascii_compatible() {
        return Err(format!("`encoding`: LTSV files cannot be {}", e.name()));
    }
    Ok(e)
}

struct Lines {
    reader: BufReader<File>,
    encoding: TextEncoding,
    /// The number of the last line read.
    line: u64,
}

impl Lines {
    /// The next line with something on it.
    fn next(&mut self) -> Result<Option<Vec<(String, Cell)>>, String> {
        loop {
            let mut bytes = Vec::new();
            let n = (&mut self.reader)
                .take(MAX_LINE)
                .read_until(b'\n', &mut bytes)
                .map_err(|e| e.to_string())?;
            if n == 0 {
                return Ok(None);
            }
            self.line += 1;
            let at = |e: String| format!("line {}: {e}", self.line);
            if bytes.last() == Some(&b'\n') {
                bytes.pop();
                if bytes.last() == Some(&b'\r') {
                    bytes.pop();
                }
            } else if n as u64 == MAX_LINE {
                return Err(at("longer than 16 MB".into()));
            }
            if self.line == 1 && bytes.starts_with(b"\xEF\xBB\xBF") {
                bytes.drain(..3);
            }
            if bytes.is_empty() {
                continue;
            }
            let text = decode_strict(&bytes, self.encoding)
                .map_err(|_| at(format!("not {} text; set `encoding`", self.encoding.name())))?;
            let mut record: Vec<(String, Cell)> = Vec::new();
            for part in text.split('\t').filter(|p| !p.is_empty()) {
                let (label, value) = part
                    .split_once(':')
                    .filter(|(label, _)| !label.is_empty())
                    .ok_or_else(|| at(format!("`{part}` is not `label:value`")))?;
                if record.iter().any(|(l, _)| l == label) {
                    return Err(at(format!("the label `{label}` is there twice")));
                }
                record.push((label.to_string(), Cell::Text(value.to_string())));
            }
            return Ok(Some(record));
        }
    }
}

pub struct Source {
    name: String,
    lines: Lines,
    columns: Columns,
    schema: Schema,
    from: Vec<usize>,
    n: u64,
}

impl Source {
    pub fn open(path: &Path, opts: &ReadOptions) -> Result<Source, String> {
        let file = File::open(path).map_err(|e| e.to_string())?;
        let mut lines = Lines {
            reader: BufReader::new(file),
            encoding: encoding(opts.encoding.as_deref())?,
            line: 0,
        };
        // The first pass finds the columns.
        let mut columns = Columns::default();
        while let Some(record) = lines.next()? {
            columns.add(record)?;
        }
        let (schema, from) = columns.select(&opts.columns)?;
        lines.reader.rewind().map_err(|e| e.to_string())?;
        lines.line = 0;
        Ok(Source {
            name: super::file_name(path),
            lines,
            columns,
            schema,
            from,
            n: 0,
        })
    }
}

impl RecordSource for Source {
    fn schema(&self) -> &Schema {
        &self.schema
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        let row = self.n + 1;
        let name = &self.name;
        let at = |e: String| DataError::new(Location::file(name).with_row(row), e);
        let Some(record) = self.lines.next().map_err(at)? else {
            return Ok(None);
        };
        let cells = self.columns.add(record).map_err(at)?;
        let values = records::values(cells, self.columns.len(), &self.from, &self.schema);
        self.n = row;
        Ok(Some(Item::Row(Row { row, values })))
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}

pub struct Writer {
    file: Option<OutputFile>,
    encoding: TextEncoding,
    labels: Vec<String>,
    n: u64,
}

impl Writer {
    pub fn new(file: OutputFile, opts: &WriteOptions) -> Result<Writer, String> {
        Ok(Writer {
            file: Some(file),
            encoding: encoding(opts.encoding.as_deref())?,
            labels: Vec::new(),
            n: 0,
        })
    }
}

impl super::Writer for Writer {
    fn begin(&mut self, schema: &Schema) -> Result<(), String> {
        self.labels = schema.names().map(str::to_string).collect();
        if let Some(bad) = self
            .labels
            .iter()
            .find(|l| l.is_empty() || l.contains([':', '\t', '\r', '\n']))
        {
            return Err(format!(
                "`{bad}` cannot be an LTSV label: no `:`, tabs or line breaks"
            ));
        }
        if self.encoding == TextEncoding::Utf8Bom
            && let Some(f) = &mut self.file
        {
            f.write_all(b"\xEF\xBB\xBF").map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn write(&mut self, row: &Row) -> Result<(), String> {
        self.n += 1;
        let mut line = String::new();
        for (label, value) in self.labels.iter().zip(&row.values) {
            let text = value.to_string();
            if text.contains(['\t', '\r', '\n']) {
                return Err(format!(
                    "row {}, column `{label}`: LTSV values cannot hold tabs or line breaks",
                    self.n
                ));
            }
            if !line.is_empty() {
                line.push('\t');
            }
            line.push_str(label);
            line.push(':');
            line.push_str(&text);
        }
        line.push('\n');
        let bytes =
            encode_strict(&line, self.encoding).map_err(|e| format!("row {}: {e}", self.n))?;
        self.file
            .as_mut()
            .expect("open")
            .write_all(&bytes)
            .map_err(|e| e.to_string())
    }

    fn finish(&mut self) -> Result<(), String> {
        self.file
            .as_mut()
            .expect("open")
            .flush()
            .map_err(|e| e.to_string())
    }

    fn take_file(&mut self) -> Option<OutputFile> {
        self.file.take()
    }
}
