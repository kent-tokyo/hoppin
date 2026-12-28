//! DBF (dBase III / IV, FoxPro) tables, with their memo files.
//!
//! Numbers keep every digit: `N` and `F` fields are text in the file and
//! become exact decimals.

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use hoppin_core::data::{
    DataError, DataType, Field, Item, Location, RecordSource, Row, Schema, Value,
};
use hoppin_core::date::{Date, Timestamp};
use hoppin_encoding::{TextEncoding, decode_strict};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReadOptions {
    /// Without it: the `.cpg` file beside the table, else the table's
    /// language byte.
    pub encoding: Option<String>,
    /// Columns to read, in this order (empty: all).
    pub columns: Vec<String>,
    /// Also read records marked as deleted.
    pub include_deleted: bool,
}

struct Column {
    name: String,
    kind: u8,
    /// Offset in the record.
    at: usize,
    width: usize,
    decimals: u8,
    ty: DataType,
}

struct Memo {
    file: File,
    fox: bool,
    block: u64,
    /// dBase IV `.dbt`: blocks start with a length.
    dbase4: bool,
}

pub struct Source {
    name: String,
    reader: BufReader<File>,
    encoding: Option<TextEncoding>,
    columns: Vec<Column>,
    schema: Schema,
    record: Vec<u8>,
    memo: Option<Memo>,
    memo_path: Option<PathBuf>,
    include_deleted: bool,
    visual_fox: bool,
    remaining: u32,
    n: u64,
}

/// The code page a language driver byte stands for.
fn language(byte: u8) -> Option<TextEncoding> {
    Some(match byte {
        0x13 | 0x7B => TextEncoding::ShiftJis,
        0x4D | 0x7A => TextEncoding::Gbk,
        0x4E | 0x79 => TextEncoding::EucKr,
        0x4F | 0x78 => TextEncoding::Big5,
        0x03 | 0x57 | 0x58 | 0x59 => TextEncoding::Windows1252,
        0x64 | 0x87 | 0xC8 => TextEncoding::Windows1250,
        0x65 | 0xC9 => TextEncoding::Windows1251,
        0x6A | 0xCB => TextEncoding::Windows1253,
        0x6B | 0xCA => TextEncoding::Windows1254,
        0xCC => TextEncoding::Windows1257,
        _ => return None,
    })
}

fn sibling(path: &Path, extensions: &[&str]) -> Option<PathBuf> {
    extensions
        .iter()
        .map(|e| path.with_extension(e))
        .find(|p| p.is_file())
}

impl Source {
    pub fn open(path: &Path, opts: &ReadOptions) -> Result<Source, String> {
        let file = File::open(path).map_err(|e| e.to_string())?;
        let mut reader = BufReader::new(file);
        let not_dbf = |e: std::io::Error| format!("not a DBF file: {e}");
        let mut head = [0u8; 32];
        reader.read_exact(&mut head).map_err(not_dbf)?;
        let version = head[0];
        if !matches!(
            version,
            0x02..=0x05 | 0x30..=0x32 | 0x43 | 0x63 | 0x7B | 0x83 | 0x8B | 0xCB | 0xF5 | 0xFB
        ) || version == 0x02
        {
            return Err(format!(
                "not a DBF file this reads (version byte {version:#04x})"
            ));
        }
        let visual_fox = matches!(version, 0x30..=0x32);
        let remaining = u32::from_le_bytes(head[4..8].try_into().expect("4 bytes"));
        let header_len = u16::from_le_bytes([head[8], head[9]]) as usize;
        let record_len = u16::from_le_bytes([head[10], head[11]]) as usize;
        if header_len < 33 || record_len < 1 {
            return Err("not a DBF file: the header lengths are wrong".into());
        }
        let encoding = match &opts.encoding {
            Some(e) => Some(e.parse().map_err(|e| format!("`encoding`: {e}"))?),
            None => match sibling(path, &["cpg", "CPG"]) {
                Some(cpg) => {
                    let text = std::fs::read_to_string(&cpg).map_err(|e| e.to_string())?;
                    let text = text.trim();
                    let name = match text {
                        "932" | "ANSI 932" => "cp932",
                        "936" => "gbk",
                        "949" => "cp949",
                        "950" => "big5",
                        "65001" => "utf-8",
                        other => other,
                    };
                    Some(
                        name.parse()
                            .map_err(|e| format!("{}: {e}; set `encoding`", cpg.display()))?,
                    )
                }
                None => language(head[29]),
            },
        };

        let mut descriptors = vec![0u8; header_len - 32];
        reader.read_exact(&mut descriptors).map_err(not_dbf)?;
        let mut columns: Vec<Column> = Vec::new();
        let mut at = 1;
        for d in descriptors.chunks(32) {
            if d.first() == Some(&0x0D) || d.len() < 32 {
                break;
            }
            let end = d[..11].iter().position(|&b| b == 0).unwrap_or(11);
            let name =
                decode_text(&d[..end], encoding).map_err(|e| format!("a column name: {e}"))?;
            let kind = d[11];
            // FoxPro keeps long character widths in the decimals byte.
            let width = if kind == b'C' {
                u16::from_le_bytes([d[16], d[17]]) as usize
            } else {
                d[16] as usize
            };
            let decimals = if kind == b'C' { 0 } else { d[17] };
            let offset = at;
            at += width;
            // The hidden column of Visual FoxPro that marks nulls.
            if kind == b'0' {
                if d[18] & 0x01 != 0 {
                    continue;
                }
                return Err(format!("column `{name}` has a type this cannot read"));
            }
            if visual_fox && d[18] & 0x02 != 0 {
                return Err(format!(
                    "column `{name}` can hold NULL (Visual FoxPro), which is not supported yet"
                ));
            }
            let ty = match kind {
                b'C' | b'M' => DataType::String,
                b'N' | b'F' => {
                    if decimals == 0 && width < 19 {
                        DataType::Integer
                    } else {
                        DataType::Decimal {
                            precision: width.clamp(1, 38) as u8,
                            scale: decimals.min(37),
                        }
                    }
                }
                b'I' | b'+' if width == 4 => DataType::Integer,
                b'B' if visual_fox && width == 8 => DataType::Float,
                b'O' if width == 8 => DataType::Float,
                b'Y' if width == 8 => DataType::Decimal {
                    precision: 19,
                    scale: 4,
                },
                b'D' => DataType::Date,
                b'T' | b'@' if width == 8 => DataType::Timestamp,
                b'L' => DataType::Boolean,
                other => {
                    return Err(format!(
                        "column `{name}` has type `{}`, which this cannot read",
                        other as char
                    ));
                }
            };
            columns.push(Column {
                name,
                kind,
                at: offset,
                width,
                decimals,
                ty,
            });
        }
        if columns.is_empty() {
            return Err("not a DBF file: it has no columns".into());
        }
        if at > record_len {
            return Err("not a DBF file: the columns are wider than a record".into());
        }
        let names: Vec<String> = columns.iter().map(|c| c.name.clone()).collect();
        let picked = super::pick(&names, &opts.columns)?;
        let mut slots: Vec<Option<Column>> = columns.into_iter().map(Some).collect();
        let columns = picked
            .iter()
            .map(|&i| {
                slots[i]
                    .take()
                    .ok_or_else(|| format!("column `{}` is listed twice", names[i]))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let schema = Schema::new(
            columns
                .iter()
                .map(|c| Field::new(c.name.clone(), c.ty))
                .collect(),
        );
        reader
            .seek(SeekFrom::Start(header_len as u64))
            .map_err(not_dbf)?;
        let memo_path = columns.iter().any(|c| c.kind == b'M').then(|| {
            sibling(path, &["dbt", "DBT", "fpt", "FPT"]).unwrap_or_else(|| {
                path.with_extension(if visual_fox || version == 0xF5 {
                    "fpt"
                } else {
                    "dbt"
                })
            })
        });
        Ok(Source {
            name: super::file_name(path),
            reader,
            encoding,
            columns,
            schema,
            record: vec![0; record_len],
            memo: None,
            memo_path,
            include_deleted: opts.include_deleted,
            visual_fox,
            remaining,
            n: 0,
        })
    }
}

impl Source {
    /// Fails when records follow the number the header gives: they would be
    /// left out without a word. An end mark or padding is not a record.
    fn nothing_left(&mut self) -> Result<(), String> {
        let mut next = Vec::new();
        (&mut self.reader)
            .take(self.record.len() as u64)
            .read_to_end(&mut next)
            .map_err(|e| e.to_string())?;
        if next.len() == self.record.len() && matches!(next.first(), Some(b' ' | b'*')) {
            return Err(format!(
                "the file holds more records than the {} its header gives; open and save it again in the program that wrote it",
                self.n
            ));
        }
        Ok(())
    }

    /// Whether the record just handed out is marked as deleted.
    pub(super) fn was_deleted(&self) -> bool {
        self.record.first() == Some(&b'*')
    }
}

/// Without a known code page only ASCII and valid UTF-8 are accepted, so a
/// wrong guess never turns into unreadable text.
fn decode_text(bytes: &[u8], encoding: Option<TextEncoding>) -> Result<String, String> {
    match encoding {
        Some(e) => decode_strict(bytes, e)
            .map_err(|_| format!("the text is not {}; set `encoding`", e.name())),
        None => std::str::from_utf8(bytes).map(str::to_string).map_err(|_| {
            "the table does not say its code page; set `encoding` (for Japanese: \"cp932\")".into()
        }),
    }
}

impl Memo {
    fn open(path: &Path) -> Result<Memo, String> {
        let mut file =
            File::open(path).map_err(|e| format!("memo file {}: {e}", path.display()))?;
        let fox = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("fpt"));
        let mut head = [0u8; 24];
        file.read_exact(&mut head)
            .map_err(|e| format!("memo file {}: {e}", path.display()))?;
        let (block, dbase4) = if fox {
            (u16::from_be_bytes([head[6], head[7]]) as u64, false)
        } else {
            let size = u16::from_le_bytes([head[20], head[21]]) as u64;
            // dBase III has no block size and ends text with 0x1A.
            (if size == 0 { 512 } else { size }, size != 0)
        };
        Ok(Memo {
            file,
            fox,
            block: block.max(1),
            dbase4,
        })
    }

    fn read(&mut self, block: u64) -> Result<Vec<u8>, String> {
        let fail = |e: std::io::Error| format!("memo file: {e}");
        let length = self.file.metadata().map_err(fail)?.len();
        self.file
            .seek(SeekFrom::Start(
                block
                    .checked_mul(self.block)
                    .ok_or("memo file: no such block")?,
            ))
            .map_err(fail)?;
        if self.fox || self.dbase4 {
            let mut head = [0u8; 8];
            self.file.read_exact(&mut head).map_err(fail)?;
            let size = if self.fox {
                u32::from_be_bytes(head[4..8].try_into().expect("4 bytes")) as u64
            } else {
                (u32::from_le_bytes(head[4..8].try_into().expect("4 bytes")) as u64)
                    .saturating_sub(8)
            };
            if size > length {
                return Err("memo file: a memo is longer than the file".into());
            }
            let mut text = vec![0; size as usize];
            self.file.read_exact(&mut text).map_err(fail)?;
            Ok(text)
        } else {
            let mut text = Vec::new();
            let mut buf = [0u8; 512];
            loop {
                let n = self.file.read(&mut buf).map_err(fail)?;
                match buf[..n].iter().position(|&b| b == 0x1A) {
                    Some(end) => {
                        text.extend_from_slice(&buf[..end]);
                        break;
                    }
                    None if n == 0 => break,
                    None => text.extend_from_slice(&buf[..n]),
                }
            }
            Ok(text)
        }
    }
}

/// The Gregorian date of a Julian day number.
fn julian(day: i64) -> Option<Date> {
    let epoch = chrono::NaiveDate::from_ymd_opt(1970, 1, 1)?;
    let d = epoch.checked_add_signed(chrono::TimeDelta::try_days(day - 2_440_588)?)?;
    use chrono::Datelike;
    Date::new(
        u16::try_from(d.year()).ok()?,
        d.month() as u8,
        d.day() as u8,
    )
}

impl Source {
    fn value(&mut self, i: usize) -> Result<Value, String> {
        let c = &self.columns[i];
        let raw = &self.record[c.at..c.at + c.width];
        let (kind, scale, ty) = (c.kind, c.decimals, c.ty);
        let ascii = || {
            String::from_utf8_lossy(raw)
                .trim_matches([' ', '\0'])
                .to_string()
        };
        Ok(match kind {
            b'C' => {
                let end = raw
                    .iter()
                    .rposition(|&b| b != b' ' && b != 0)
                    .map_or(0, |p| p + 1);
                match decode_text(&raw[..end], self.encoding)? {
                    s if s.is_empty() => Value::Null,
                    s => Value::Text(s),
                }
            }
            b'N' | b'F' => {
                let t = ascii();
                // Stars mark a number that did not fit when it was written.
                if t.is_empty() {
                    Value::Null
                } else if let (DataType::Integer, Ok(n)) = (ty, t.parse::<i64>()) {
                    Value::Int(n)
                } else {
                    let plain = t.strip_prefix('+').unwrap_or(&t);
                    let plain = plain
                        .strip_prefix('.')
                        .map(|d| format!("0.{d}"))
                        .or_else(|| plain.strip_prefix("-.").map(|d| format!("-0.{d}")))
                        .unwrap_or_else(|| plain.to_string());
                    let plain = plain.strip_suffix('.').unwrap_or(&plain);
                    match (ty, Value::decimal(plain)) {
                        (DataType::Decimal { .. }, Some(v)) => v,
                        _ => return Err(format!("`{t}` is not a number")),
                    }
                }
            }
            b'D' => {
                let t = ascii();
                if t.is_empty() || t == "00000000" {
                    Value::Null
                } else {
                    let date = (t.len() == 8 && t.bytes().all(|b| b.is_ascii_digit()))
                        .then(|| {
                            Date::new(
                                t[..4].parse().ok()?,
                                t[4..6].parse().ok()?,
                                t[6..].parse().ok()?,
                            )
                        })
                        .flatten();
                    Value::Date(date.ok_or_else(|| format!("`{t}` is not a date"))?)
                }
            }
            b'L' => match raw.first() {
                Some(b'T' | b't' | b'Y' | b'y') => Value::Bool(true),
                Some(b'F' | b'f' | b'N' | b'n') => Value::Bool(false),
                Some(b'?' | b' ' | 0) | None => Value::Null,
                Some(&b) => return Err(format!("`{}` is not true or false", b as char)),
            },
            b'I' => Value::Int(i32::from_le_bytes(raw.try_into().expect("4 bytes")).into()),
            // Autoincrement of dBase 7: big-endian with the sign bit flipped.
            b'+' => Value::Int(
                (u32::from_be_bytes(raw.try_into().expect("4 bytes")) ^ 0x8000_0000) as i32 as i64,
            ),
            b'B' | b'O' => Value::Float(f64::from_le_bytes(raw.try_into().expect("8 bytes"))),
            b'Y' => {
                let v = i64::from_le_bytes(raw.try_into().expect("8 bytes"));
                let abs = v.unsigned_abs();
                Value::Decimal(format!(
                    "{}{}.{:04}",
                    if v < 0 { "-" } else { "" },
                    abs / 10_000,
                    abs % 10_000
                ))
            }
            b'T' | b'@' => {
                if !self.visual_fox && kind == b'@' {
                    return Err("dBase 7 timestamps are not supported yet".into());
                }
                let day = u32::from_le_bytes(raw[..4].try_into().expect("4 bytes"));
                let ms = u32::from_le_bytes(raw[4..].try_into().expect("4 bytes"));
                if day == 0 || raw == b"        " {
                    Value::Null
                } else {
                    // FoxPro rounds to a few milliseconds below the second.
                    let seconds = (u64::from(ms) + 500) / 1000;
                    let day = i64::from(day) + (seconds / 86_400) as i64;
                    let s = seconds % 86_400;
                    Value::Timestamp(Timestamp {
                        date: julian(day).ok_or("date out of range")?,
                        hour: (s / 3600) as u8,
                        minute: (s / 60 % 60) as u8,
                        second: (s % 60) as u8,
                        nanos: 0,
                    })
                }
            }
            b'M' => {
                let block = if c.width == 4 {
                    u64::from(u32::from_le_bytes(raw.try_into().expect("4 bytes")))
                } else {
                    let t = ascii();
                    if t.is_empty() {
                        0
                    } else {
                        t.parse()
                            .map_err(|_| format!("`{t}` is not a memo block"))?
                    }
                };
                let _ = scale;
                if block == 0 {
                    return Ok(Value::Null);
                }
                if self.memo.is_none() {
                    let path = self.memo_path.as_ref().expect("a memo column");
                    self.memo = Some(Memo::open(path)?);
                }
                let bytes = self.memo.as_mut().expect("opened").read(block)?;
                match decode_text(&bytes, self.encoding)? {
                    s if s.is_empty() => Value::Null,
                    s => Value::Text(s),
                }
            }
            _ => unreachable!("checked when opened"),
        })
    }
}

impl RecordSource for Source {
    fn schema(&self) -> &Schema {
        &self.schema
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        loop {
            if self.remaining == 0 {
                self.nothing_left().map_err(|e| {
                    DataError::new(Location::file(&self.name).with_row(self.n + 1), e)
                })?;
                return Ok(None);
            }
            self.remaining -= 1;
            self.n += 1;
            let at = Location::file(&self.name).with_row(self.n);
            self.reader
                .read_exact(&mut self.record)
                .map_err(|e| DataError::new(at.clone(), format!("the file ends early: {e}")))?;
            if self.record[0] == b'*' && !self.include_deleted {
                continue;
            }
            let mut values = Vec::with_capacity(self.columns.len());
            for i in 0..self.columns.len() {
                let v = self.value(i).map_err(|e| {
                    DataError::new(at.clone().with_column(&self.columns[i].name), e)
                })?;
                values.push(v);
            }
            return Ok(Some(Item::Row(Row {
                row: self.n,
                values,
            })));
        }
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}
