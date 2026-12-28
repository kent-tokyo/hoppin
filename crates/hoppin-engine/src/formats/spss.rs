//! SPSS data files (`.sav`, and `.zsav`), read only. Values are the stored
//! codes (not their value labels), and user-defined missing values are kept
//! as stored.

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use hoppin_core::data::{
    DataError, DataType, Field, Item, Location, RecordSource, Row, Schema, Value,
};

use super::stats::{date, timestamp, whole};

/// Seconds between 1582-10-14, the SPSS epoch, and 1970-01-01.
const EPOCH: i64 = 12_219_379_200;
/// Bytes of a very long string that each of its segments stands for.
const SEGMENT: usize = 252;
/// Larger than any real dictionary record; a bigger number is damage.
const LIMIT: usize = 1 << 26;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadOptions {
    pub columns: Vec<String>,
    /// Overrides the encoding the file declares.
    pub encoding: Option<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Number,
    Date,
    DateTime,
    Time,
    /// Width in bytes.
    Text(usize),
}

struct Var {
    /// The 8-byte name of the dictionary.
    short: Vec<u8>,
    kind: Kind,
    /// For text: (slots on disk, bytes used) of each segment.
    segments: Vec<(usize, usize)>,
}

/// One 8-byte element of the data.
enum Element {
    Number(f64),
    Bytes([u8; 8]),
    Spaces,
    Missing,
}

struct Data {
    reader: Box<dyn Read + Send>,
    little: bool,
    /// `None`: not compressed.
    bias: Option<f64>,
    codes: [u8; 8],
    next: usize,
    ended: bool,
}

pub struct Source {
    name: String,
    data: Data,
    vars: Vec<Var>,
    picked: Vec<usize>,
    schema: Schema,
    encoding: &'static encoding_rs::Encoding,
    cases: Option<u64>,
    sysmis: f64,
    n: u64,
}

fn bad(what: impl std::fmt::Display) -> String {
    format!("not a readable SPSS file: {what}")
}

struct Header<R> {
    r: R,
    little: bool,
}

impl<R: Read> Header<R> {
    fn bytes(&mut self, n: usize) -> Result<Vec<u8>, String> {
        if n > LIMIT {
            return Err(bad("a record is too large"));
        }
        let mut b = Vec::new();
        (&mut self.r)
            .take(n as u64)
            .read_to_end(&mut b)
            .map_err(bad)?;
        if b.len() < n {
            return Err(bad("it ends too early"));
        }
        Ok(b)
    }

    fn int(&mut self) -> Result<i32, String> {
        let b: [u8; 4] = self.bytes(4)?.try_into().expect("4 bytes");
        Ok(if self.little {
            i32::from_le_bytes(b)
        } else {
            i32::from_be_bytes(b)
        })
    }

    fn size(&mut self) -> Result<usize, String> {
        usize::try_from(self.int()?).map_err(|_| bad("a negative size"))
    }
}

fn number(b: [u8; 8], little: bool) -> f64 {
    if little {
        f64::from_le_bytes(b)
    } else {
        f64::from_be_bytes(b)
    }
}

impl Data {
    fn eight(&mut self) -> Result<Option<[u8; 8]>, String> {
        let mut b = [0; 8];
        let mut got = 0;
        while got < 8 {
            match self.reader.read(&mut b[got..]) {
                Ok(0) => break,
                Ok(n) => got += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e.to_string()),
            }
        }
        match got {
            0 => Ok(None),
            8 => Ok(Some(b)),
            _ => Err("the file is cut off".into()),
        }
    }

    /// `None` at the end of the data.
    fn element(&mut self) -> Result<Option<Element>, String> {
        let Some(bias) = self.bias else {
            return Ok(self.eight()?.map(Element::Bytes));
        };
        loop {
            if self.ended {
                return Ok(None);
            }
            if self.next == 8 {
                match self.eight()? {
                    Some(codes) => self.codes = codes,
                    None => return Ok(None),
                }
                self.next = 0;
            }
            let code = self.codes[self.next];
            self.next += 1;
            return Ok(Some(match code {
                0 => continue,
                252 => {
                    self.ended = true;
                    return Ok(None);
                }
                253 => Element::Bytes(self.eight()?.ok_or("the file is cut off")?),
                254 => Element::Spaces,
                255 => Element::Missing,
                code => Element::Number(f64::from(code) - bias),
            }));
        }
    }
}

/// The blocks of a `.zsav` file, decompressed one after another.
struct Blocks {
    file: BufReader<File>,
    /// (offset, compressed size) of the blocks still to read.
    left: std::vec::IntoIter<(u64, u64)>,
    current: std::io::Cursor<Vec<u8>>,
}

impl Read for Blocks {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        loop {
            let n = self.current.read(buf)?;
            if n > 0 || buf.is_empty() {
                return Ok(n);
            }
            let Some((at, size)) = self.left.next() else {
                return Ok(0);
            };
            self.file.seek(SeekFrom::Start(at))?;
            let mut block = Vec::new();
            flate2::read::ZlibDecoder::new((&mut self.file).take(size))
                .take(LIMIT as u64)
                .read_to_end(&mut block)?;
            self.current = std::io::Cursor::new(block);
        }
    }
}

fn blocks(mut file: BufReader<File>, little: bool) -> Result<Blocks, String> {
    let long = |b: &[u8]| {
        let b: [u8; 8] = b.try_into().expect("8 bytes");
        if little {
            u64::from_le_bytes(b)
        } else {
            u64::from_be_bytes(b)
        }
    };
    let mut head = [0; 24];
    file.read_exact(&mut head).map_err(bad)?;
    let (at, len) = (long(&head[8..16]), long(&head[16..24]));
    if len < 24 || len > LIMIT as u64 {
        return Err(bad("a damaged block list"));
    }
    file.seek(SeekFrom::Start(at)).map_err(bad)?;
    let mut trailer = vec![0; len as usize];
    file.read_exact(&mut trailer)
        .map_err(|_| bad("it ends before the block list"))?;
    let left: Vec<(u64, u64)> = trailer[24..]
        .as_chunks::<24>()
        .0
        .iter()
        .map(|b| {
            let size: [u8; 4] = b[20..24].try_into().expect("4 bytes");
            let size = if little {
                u32::from_le_bytes(size)
            } else {
                u32::from_be_bytes(size)
            };
            (long(&b[8..16]), u64::from(size))
        })
        .collect();
    Ok(Blocks {
        file,
        left: left.into_iter(),
        current: Default::default(),
    })
}

fn code_page(code: i32) -> Option<&'static str> {
    Some(match code {
        932 => "shift_jis",
        936 => "gbk",
        949 => "euc-kr",
        950 => "big5",
        874 => "windows-874",
        1250..=1258 => return None,
        20127 | 65001 => "utf-8",
        28591 => "windows-1252",
        _ => return None,
    })
}

impl Source {
    pub fn open(path: &Path, opts: &ReadOptions) -> Result<Source, String> {
        let file = File::open(path).map_err(|e| e.to_string())?;
        let mut h = Header {
            r: BufReader::new(file),
            little: true,
        };
        let magic = h.bytes(4)?;
        if magic != b"$FL2" && magic != b"$FL3" {
            return Err(bad(
                "it does not start as a .sav or .zsav file (encrypted and .por files are not read)",
            ));
        }
        h.bytes(60)?;
        let layout = h.bytes(4)?;
        h.little = matches!(layout[..], [2 | 3, 0, 0, 0]);
        h.int()?; // Nominal case size.
        let compression = h.int()?;
        h.int()?; // Weight variable.
        let ncases = h.int()?;
        let bias: [u8; 8] = h.bytes(8)?.try_into().expect("8 bytes");
        let bias = number(bias, h.little);
        h.bytes(9 + 8 + 64 + 3)?;

        let mut vars: Vec<Var> = Vec::new();
        let mut long_names = Vec::new();
        let mut very_long = Vec::new();
        let mut encoding_name = None;
        let mut page = None;
        let mut cases = u64::try_from(ncases).ok();
        let mut sysmis = -f64::MAX;
        loop {
            match h.int()? {
                2 => {
                    let ty = h.int()?;
                    let has_label = h.int()?;
                    let missing = h.int()?;
                    let print = h.int()?;
                    h.int()?; // Write format.
                    let short = h.bytes(8)?;
                    if has_label == 1 {
                        let len = h.size()?;
                        h.bytes(len.div_ceil(4) * 4)?;
                    }
                    h.bytes(missing.unsigned_abs().min(3) as usize * 8)?;
                    let kind = match ty {
                        -1 => continue,
                        0 => match (print >> 16) & 0xFF {
                            20 | 23 | 24 | 28 | 29 | 30 | 38 | 39 => Kind::Date,
                            22 | 41 => Kind::DateTime,
                            21 | 25 => Kind::Time,
                            _ => Kind::Number,
                        },
                        1..=255 => Kind::Text(ty as usize),
                        _ => return Err(bad("a variable of unknown type")),
                    };
                    let segments = match kind {
                        Kind::Text(w) => vec![(w.div_ceil(8), w)],
                        _ => Vec::new(),
                    };
                    vars.push(Var {
                        short: short.trim_ascii_end().to_vec(),
                        kind,
                        segments,
                    });
                }
                // Value labels, and the variables they belong to.
                3 => {
                    let n = h.size()?;
                    for _ in 0..n {
                        h.bytes(8)?;
                        let len = usize::from(h.bytes(1)?[0]);
                        h.bytes((len + 1).div_ceil(8) * 8 - 1)?;
                    }
                }
                4 => {
                    let n = h.size()?;
                    h.bytes(n.saturating_mul(4))?;
                }
                6 => {
                    let n = h.size()?;
                    h.bytes(n.saturating_mul(80))?;
                }
                7 => {
                    let subtype = h.int()?;
                    let size = h.size()?;
                    let count = h.size()?;
                    let data = h.bytes(size.saturating_mul(count))?;
                    let mut inner = Header {
                        r: &data[..],
                        little: h.little,
                    };
                    match subtype {
                        3 => {
                            inner.bytes(28)?;
                            page = code_page(inner.int()?);
                        }
                        4 => {
                            let b: [u8; 8] = inner.bytes(8)?.try_into().expect("8 bytes");
                            sysmis = number(b, h.little);
                        }
                        13 => long_names = data,
                        14 => very_long = data,
                        16 => {
                            inner.bytes(8)?;
                            let b: [u8; 8] = inner.bytes(8)?.try_into().expect("8 bytes");
                            let n = if h.little {
                                i64::from_le_bytes(b)
                            } else {
                                i64::from_be_bytes(b)
                            };
                            cases = u64::try_from(n).ok().or(cases);
                        }
                        20 => encoding_name = Some(String::from_utf8_lossy(&data).into_owned()),
                        _ => {}
                    }
                }
                999 => {
                    h.int()?;
                    break;
                }
                other => return Err(bad(format!("an unknown record type {other}"))),
            }
        }

        let label = opts.encoding.clone().or(encoding_name);
        let encoding = match label.as_deref().or(page) {
            // Files without a declared encoding are old Windows files.
            None => encoding_rs::WINDOWS_1252,
            Some(l) => encoding_rs::Encoding::for_label(l.as_bytes())
                .or_else(|| {
                    let l = l.to_ascii_lowercase();
                    let l = l
                        .replace("cp932", "shift_jis")
                        .replace("ms932", "shift_jis");
                    encoding_rs::Encoding::for_label(l.replace("cp125", "windows-125").as_bytes())
                })
                .ok_or_else(|| format!("unknown encoding `{l}`; set `encoding`"))?,
        };

        // A very long string is a run of variables: join them.
        for entry in very_long.split(|b| *b == b'\t') {
            let entry: Vec<u8> = entry.iter().copied().filter(|b| *b != 0).collect();
            let Some(eq) = entry.iter().position(|b| *b == b'=') else {
                continue;
            };
            let width: usize = std::str::from_utf8(&entry[eq + 1..])
                .ok()
                .and_then(|s| s.trim().parse().ok())
                .filter(|w| *w <= 32_767)
                .ok_or_else(|| bad("a damaged long string record"))?;
            let at = vars
                .iter()
                .position(|v| v.short == entry[..eq])
                .ok_or_else(|| bad("a long string without its variable"))?;
            let count = width.div_ceil(SEGMENT);
            if at + count > vars.len() || count == 0 {
                return Err(bad("a long string with missing segments"));
            }
            let rest: Vec<Var> = vars.drain(at + 1..at + count).collect();
            let mut used = width;
            let mut segments = Vec::with_capacity(count);
            for v in std::iter::once(&vars[at]).chain(&rest) {
                let Some(&(slots, bytes)) = v.segments.first() else {
                    return Err(bad("a long string segment that is a number"));
                };
                segments.push((slots, bytes.min(used)));
                used = used.saturating_sub(bytes);
            }
            vars[at].segments = segments;
            vars[at].kind = Kind::Text(width);
        }

        let decode = |b: &[u8]| encoding.decode(b).0.into_owned();
        let mut names: Vec<String> = vars.iter().map(|v| decode(&v.short)).collect();
        for entry in long_names.split(|b| *b == b'\t') {
            if let Some(eq) = entry.iter().position(|b| *b == b'=')
                && let Some(at) = vars.iter().position(|v| v.short == entry[..eq])
            {
                names[at] = decode(&entry[eq + 1..]);
            }
        }
        let picked = super::pick(&names, &opts.columns)?;
        let schema = Schema::new(
            picked
                .iter()
                .map(|&i| {
                    let ty = match vars[i].kind {
                        Kind::Number => DataType::Float,
                        Kind::Date => DataType::Date,
                        Kind::DateTime => DataType::Timestamp,
                        Kind::Time | Kind::Text(_) => DataType::String,
                    };
                    Field::new(names[i].clone(), ty)
                })
                .collect(),
        );
        let little = h.little;
        let reader: Box<dyn Read + Send> = match compression {
            0 | 1 => Box::new(h.r),
            2 => Box::new(blocks(h.r, little)?),
            _ => return Err(bad("an unknown compression")),
        };
        Ok(Source {
            name: super::file_name(path),
            data: Data {
                reader,
                little,
                bias: (compression != 0).then_some(bias),
                codes: [0; 8],
                next: 8,
                ended: false,
            },
            vars,
            picked,
            schema,
            encoding,
            cases,
            sysmis,
            n: 0,
        })
    }

    /// The next case, one value for every variable.
    fn case(&mut self) -> Result<Option<Vec<Value>>, String> {
        let mut values = Vec::with_capacity(self.vars.len());
        let little = self.data.little;
        let mut first = true;
        let cut = "the file is cut off";
        for var in &self.vars {
            if let Kind::Text(_) = var.kind {
                let mut bytes = Vec::new();
                for &(slots, used) in &var.segments {
                    let start = bytes.len();
                    for _ in 0..slots {
                        match self.data.element()? {
                            Some(Element::Bytes(b)) => bytes.extend_from_slice(&b),
                            Some(Element::Spaces) => bytes.extend_from_slice(b"        "),
                            None if first => return Ok(None),
                            None => return Err(cut.into()),
                            Some(_) => return Err("a number where text belongs".into()),
                        }
                        first = false;
                    }
                    bytes.truncate(start + used);
                }
                let (text, _, bad) = self.encoding.decode(&bytes);
                if bad {
                    return Err(format!(
                        "text that is not {}; set `encoding`",
                        self.encoding.name()
                    ));
                }
                let text = text.trim_end_matches([' ', '\0']);
                values.push(if text.is_empty() {
                    Value::Null
                } else {
                    Value::Text(text.to_string())
                });
                continue;
            }
            let x = match self.data.element()? {
                Some(Element::Number(x)) => x,
                Some(Element::Bytes(b)) => number(b, little),
                Some(Element::Missing) => self.sysmis,
                None if first => return Ok(None),
                None => return Err(cut.into()),
                Some(Element::Spaces) => return Err("text where a number belongs".into()),
            };
            first = false;
            values.push(if x == self.sysmis || x.is_nan() {
                Value::Null
            } else {
                value(x, var.kind)?
            });
        }
        Ok(Some(values))
    }
}

fn value(x: f64, kind: Kind) -> Result<Value, String> {
    Ok(match kind {
        Kind::Date => {
            let seconds = whole(x)? - EPOCH;
            if seconds % 86_400 != 0 {
                return Err("a date with a time of day, which a date cannot keep".into());
            }
            Value::Date(date(seconds / 86_400)?)
        }
        Kind::DateTime => {
            let micros = whole(x * 1e6)?;
            timestamp(micros - EPOCH * 1_000_000)?
        }
        Kind::Time => {
            let micros = whole(x * 1e6)?;
            let s = micros.unsigned_abs() / 1_000_000;
            let part = micros.unsigned_abs() % 1_000_000;
            let fraction = if part == 0 {
                String::new()
            } else {
                format!(".{part:06}")
            };
            Value::Text(format!(
                "{}{:02}:{:02}:{:02}{fraction}",
                if micros < 0 { "-" } else { "" },
                s / 3600,
                s / 60 % 60,
                s % 60
            ))
        }
        Kind::Number | Kind::Text(_) => Value::Float(x),
    })
}

impl RecordSource for Source {
    fn schema(&self) -> &Schema {
        &self.schema
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        if self.cases == Some(self.n) {
            // Cases after the number the file gives would be left out.
            return match self.case() {
                Ok(Some(_)) => Err(DataError::new(
                    Location::file(&self.name).with_row(self.n + 1),
                    format!(
                        "the file holds more rows than the {} it says it has",
                        self.n
                    ),
                )),
                _ => Ok(None),
            };
        }
        let case = self.case();
        match case {
            Err(e) => Err(DataError::new(
                Location::file(&self.name).with_row(self.n + 1),
                e,
            )),
            Ok(None) => match self.cases {
                Some(all) => Err(DataError::new(
                    Location::file(&self.name).with_row(self.n + 1),
                    format!(
                        "the file says it has {all} rows but only {} could be read; it may be cut off",
                        self.n
                    ),
                )),
                None => Ok(None),
            },
            Ok(Some(all)) => {
                self.n += 1;
                Ok(Some(Item::Row(Row {
                    row: self.n,
                    values: self.picked.iter().map(|&i| all[i].clone()).collect(),
                })))
            }
        }
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}
