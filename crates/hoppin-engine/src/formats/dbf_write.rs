//! Writing a dBASE III table. Field widths depend on the data, so rows are
//! kept in a temporary file until the last one is known. A value that does
//! not fit is an error; nothing is ever cut off.

use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Seek, Write};

use hoppin_core::data::{DataType, Row, Schema, Value};
use hoppin_core::output::OutputFile;
use hoppin_encoding::{TextEncoding, encode_strict};

/// The limits of dBASE III.
const MAX_FIELDS: usize = 255;
const MAX_NAME: usize = 10;
const MAX_TEXT: usize = 254;
const MAX_NUMBER: usize = 20;
const MAX_RECORD: usize = 65_535;
const NEEDS_ENCODING: &str = "has characters beyond ASCII; set `encoding` to what the reading \
    program expects (\"shift_jis\" for old Japanese software, or \"utf-8\")";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteOptions {
    pub encoding: Option<String>,
}

pub(crate) fn encoding(name: Option<&str>) -> Result<TextEncoding, String> {
    let Some(name) = name else {
        return Ok(TextEncoding::Utf8);
    };
    let e: TextEncoding = name.parse().map_err(|e| format!("`encoding`: {e}"))?;
    if !e.is_ascii_compatible() || e == TextEncoding::Utf8Bom {
        return Err(format!("`encoding`: DBF files cannot be {}", e.name()));
    }
    Ok(e)
}

/// The language byte that tells readers the encoding; 0 when there is none.
fn language(e: TextEncoding) -> u8 {
    match e.name() {
        "Shift_JIS" | "shift_jis" | "CP932" | "cp932" | "windows-31j" => 0x7B,
        "windows-1252" => 0x57,
        "GBK" | "gbk" => 0x7A,
        "Big5" | "big5" => 0x78,
        "EUC-KR" | "euc-kr" => 0x79,
        "windows-1250" => 0xC8,
        "windows-1251" => 0xC9,
        _ => 0,
    }
}

struct Column {
    name: Vec<u8>,
    kind: u8,
    width: usize,
    decimals: usize,
}

pub struct Writer {
    file: Option<OutputFile>,
    encoding: TextEncoding,
    /// No `encoding` was given: only ASCII, which every reader agrees on.
    ascii_only: bool,
    columns: Vec<Column>,
    names: Vec<String>,
    types: Vec<DataType>,
    spool: Option<BufWriter<File>>,
    n: u64,
}

impl Writer {
    pub fn new(file: OutputFile, opts: &WriteOptions) -> Result<Writer, String> {
        Ok(Writer {
            file: Some(file),
            encoding: encoding(opts.encoding.as_deref())?,
            ascii_only: opts.encoding.is_none(),
            columns: Vec::new(),
            names: Vec::new(),
            types: Vec::new(),
            spool: None,
            n: 0,
        })
    }
}

/// Digits before and after the point of a number written plainly.
fn digits(text: &str) -> Option<(usize, usize)> {
    let t = text.strip_prefix('-').unwrap_or(text);
    let (whole, part) = t.split_once('.').unwrap_or((t, ""));
    let all = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    (!whole.is_empty() && all(whole) && all(part))
        .then(|| (whole.len() + usize::from(text.starts_with('-')), part.len()))
}

impl super::Writer for Writer {
    fn begin(&mut self, schema: &Schema) -> Result<(), String> {
        if schema.fields.is_empty() || schema.fields.len() > MAX_FIELDS {
            return Err(format!("a DBF table has 1 to {MAX_FIELDS} columns"));
        }
        for f in &schema.fields {
            if self.ascii_only && !f.name.is_ascii() {
                return Err(format!("the column name `{}` {NEEDS_ENCODING}", f.name));
            }
            let name = encode_strict(&f.name, self.encoding)
                .map_err(|e| format!("column `{}`: {e}", f.name))?;
            if name.is_empty() || name.len() > MAX_NAME || name.contains(&0) {
                return Err(format!(
                    "column `{}`: a DBF name is at most {MAX_NAME} bytes; rename it with a `rename` step",
                    f.name
                ));
            }
            let kind = match f.ty {
                DataType::Boolean => b'L',
                DataType::Integer | DataType::Decimal { .. } => b'N',
                DataType::Date => b'D',
                _ => b'C',
            };
            let decimals = match f.ty {
                DataType::Decimal { scale, .. } => usize::from(scale),
                _ => 0,
            };
            self.columns.push(Column {
                name,
                kind,
                width: match kind {
                    b'L' => 1,
                    b'D' => 8,
                    _ => 1,
                },
                decimals,
            });
            self.names.push(f.name.clone());
            self.types.push(f.ty);
        }
        self.spool = Some(BufWriter::new(
            tempfile::tempfile().map_err(|e| e.to_string())?,
        ));
        Ok(())
    }

    fn write(&mut self, row: &Row) -> Result<(), String> {
        self.n += 1;
        let mut cells: Vec<Vec<u8>> = Vec::with_capacity(self.columns.len());
        for (i, (column, value)) in self.columns.iter_mut().zip(&row.values).enumerate() {
            let at = |e: String| format!("row {}, column `{}`: {e}", self.n, self.names[i]);
            let cell = match (column.kind, value) {
                (_, Value::Null) => Vec::new(),
                (b'L', Value::Bool(b)) => vec![if *b { b'T' } else { b'F' }],
                (b'D', Value::Date(_)) => value.to_string().replace('-', "").into_bytes(),
                (b'N', _) => {
                    let text = value.to_string();
                    let (whole, part) =
                        digits(&text).ok_or_else(|| at(format!("`{text}` is not a number")))?;
                    // Keep every decimal of every value.
                    column.decimals = column.decimals.max(part);
                    column.width = column.width.max(whole);
                    text.into_bytes()
                }
                (b'C', _) => {
                    let text = value.to_string();
                    if self.ascii_only && !text.is_ascii() {
                        return Err(at(format!("the value {NEEDS_ENCODING}")));
                    }
                    let bytes =
                        encode_strict(&text, self.encoding).map_err(|e| at(e.to_string()))?;
                    if bytes.len() > MAX_TEXT {
                        return Err(at(format!(
                            "{} bytes, more than the {MAX_TEXT} a DBF field holds",
                            bytes.len()
                        )));
                    }
                    // Readers cut trailing blanks and NULs off.
                    if bytes.ends_with(b" ") || bytes.contains(&0) {
                        return Err(at(
                            "a DBF field cannot keep trailing spaces or NUL characters".into(),
                        ));
                    }
                    column.width = column.width.max(bytes.len());
                    bytes
                }
                _ => return Err(at("the value is not of the column's type".into())),
            };
            cells.push(cell);
        }
        let spool = self.spool.as_mut().expect("begun");
        serde_json::to_writer(&mut *spool, &cells).map_err(|e| e.to_string())?;
        spool.write_all(b"\n").map_err(|e| e.to_string())
    }

    fn finish(&mut self) -> Result<(), String> {
        let count = u32::try_from(self.n).map_err(|_| "too many rows for a DBF file")?;
        for (column, name) in self.columns.iter_mut().zip(&self.names) {
            if column.kind == b'N' {
                if column.decimals > 0 {
                    column.width += column.decimals + 1;
                }
                if column.width > MAX_NUMBER {
                    return Err(format!(
                        "column `{name}`: numbers up to {} characters, more than the {MAX_NUMBER} a DBF number holds; cast it to string",
                        column.width
                    ));
                }
            }
        }
        let record: usize = 1 + self.columns.iter().map(|c| c.width).sum::<usize>();
        if record > MAX_RECORD {
            return Err("the columns are too wide together for a DBF record".into());
        }
        let header = 32 + 32 * self.columns.len() + 1;
        let io = |e: std::io::Error| e.to_string();
        let mut out = BufWriter::new(self.file.as_mut().expect("open"));
        let today = chrono::Local::now().date_naive();
        let mut head = [0u8; 32];
        head[0] = 0x03;
        {
            use chrono::Datelike;
            head[1] = (today.year() - 1900) as u8;
            head[2] = today.month() as u8;
            head[3] = today.day() as u8;
        }
        head[4..8].copy_from_slice(&count.to_le_bytes());
        head[8..10].copy_from_slice(&(header as u16).to_le_bytes());
        head[10..12].copy_from_slice(&(record as u16).to_le_bytes());
        head[29] = language(self.encoding);
        out.write_all(&head).map_err(io)?;
        for c in &self.columns {
            let mut d = [0u8; 32];
            d[..c.name.len()].copy_from_slice(&c.name);
            d[11] = c.kind;
            d[16] = c.width as u8;
            d[17] = c.decimals as u8;
            out.write_all(&d).map_err(io)?;
        }
        out.write_all(b"\r").map_err(io)?;
        let mut spool = self
            .spool
            .take()
            .expect("begun")
            .into_inner()
            .map_err(|e| e.to_string())?;
        spool.rewind().map_err(io)?;
        for line in BufReader::new(spool).lines() {
            let cells: Vec<Vec<u8>> =
                serde_json::from_str(&line.map_err(io)?).map_err(|e| e.to_string())?;
            out.write_all(b" ").map_err(io)?;
            for (c, cell) in self.columns.iter().zip(cells) {
                let text = if c.kind == b'N' && !cell.is_empty() {
                    pad_number(&cell, c.decimals)
                } else {
                    cell
                };
                let fill = c.width - text.len();
                if c.kind == b'N' {
                    out.write_all(&vec![b' '; fill]).map_err(io)?;
                    out.write_all(&text).map_err(io)?;
                } else {
                    out.write_all(&text).map_err(io)?;
                    out.write_all(&vec![b' '; fill]).map_err(io)?;
                }
            }
        }
        out.write_all(&[0x1A]).map_err(io)?;
        out.flush().map_err(io)
    }

    fn take_file(&mut self) -> Option<OutputFile> {
        self.file.take()
    }
}

/// The number with exactly `decimals` digits after the point.
fn pad_number(cell: &[u8], decimals: usize) -> Vec<u8> {
    let mut out = cell.to_vec();
    if decimals > 0 {
        let have = match out.iter().position(|b| *b == b'.') {
            Some(p) => out.len() - p - 1,
            None => {
                out.push(b'.');
                0
            }
        };
        out.extend(std::iter::repeat_n(b'0', decimals - have));
    }
    out
}
