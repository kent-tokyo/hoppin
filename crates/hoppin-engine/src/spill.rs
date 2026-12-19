//! Rows on temporary disk for sorts and aggregation that do not fit in
//! memory, and the order values sort in.

use std::cmp::Ordering;
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};

use hoppin_core::data::{DataError, Location, Row, Value};
use hoppin_core::date::{Date, Timestamp};

use crate::expr::decimal_cmp;

/// Memory a blocking step may use before it writes to temporary disk.
pub const DEFAULT_MEMORY: usize = 256 * 1024 * 1024;

/// Parses a memory size: `512MB`, `2GB`, `64KB`, `1000000` (bytes).
pub fn parse_memory(s: &str) -> Result<usize, String> {
    let t = s.trim().to_ascii_uppercase().replace(' ', "");
    let (num, unit) = match t.find(|c: char| !c.is_ascii_digit()) {
        Some(i) => t.split_at(i),
        None => (t.as_str(), ""),
    };
    let mult: usize = match unit {
        "" | "B" => 1,
        "K" | "KB" | "KIB" => 1 << 10,
        "M" | "MB" | "MIB" => 1 << 20,
        "G" | "GB" | "GIB" => 1 << 30,
        _ => return Err(format!("memory `{s}`: use a size such as 512MB or 2GB")),
    };
    num.parse::<usize>()
        .ok()
        .and_then(|n| n.checked_mul(mult))
        .filter(|n| *n > 0)
        .ok_or_else(|| format!("memory `{s}`: use a size such as 512MB or 2GB"))
}

/// Rough bytes a value takes in memory.
pub fn value_size(v: &Value) -> usize {
    32 + match v {
        Value::Text(s) | Value::Decimal(s) => s.len(),
        _ => 0,
    }
}

pub fn row_size(r: &Row) -> usize {
    48 + r.values.iter().map(value_size).sum::<usize>()
}

/// The order values sort in: empty (NULL) first, then booleans, numbers
/// (by value, whatever their type), dates and timestamps, and text (by
/// character code). Text is not read as numbers: cast a column to sort it
/// numerically.
pub fn cmp_values(a: &Value, b: &Value) -> Ordering {
    fn rank(v: &Value) -> u8 {
        match v {
            Value::Null => 0,
            Value::Bool(_) => 1,
            Value::Int(_) | Value::Decimal(_) | Value::Float(_) => 2,
            Value::Date(_) | Value::Timestamp(_) => 3,
            Value::Text(_) => 4,
        }
    }
    fn ts(v: &Value) -> (Timestamp, u8) {
        match v {
            Value::Date(d) => (crate::funcs::midnight(*d), 0),
            Value::Timestamp(t) => (*t, 1),
            _ => unreachable!(),
        }
    }
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => return x.cmp(y),
        (Value::Text(x), Value::Text(y)) => return x.cmp(y),
        _ => {}
    }
    let (ra, rb) = (rank(a), rank(b));
    if ra != rb {
        return ra.cmp(&rb);
    }
    match (a, b) {
        (Value::Null, Value::Null) => Ordering::Equal,
        (Value::Bool(x), Value::Bool(y)) => x.cmp(y),
        (Value::Float(x), Value::Float(y)) => x.total_cmp(y),
        (Value::Float(x), other) => x.total_cmp(&float(other)),
        (other, Value::Float(y)) => float(other).total_cmp(y),
        (Value::Date(_) | Value::Timestamp(_), _) => ts(a).cmp(&ts(b)),
        _ => decimal_cmp(&a.to_string(), &b.to_string()),
    }
}

fn float(v: &Value) -> f64 {
    v.to_string().parse().unwrap_or(0.0)
}

/// One sort key: a column index, descending or not.
#[derive(Debug, Clone, Copy)]
pub struct Key {
    pub index: usize,
    pub desc: bool,
    /// Text compared without letter case (`Hop` and `hop` sort together).
    pub ignore_case: bool,
}

pub fn cmp_rows(keys: &[Key], a: &[Value], b: &[Value]) -> Ordering {
    for k in keys {
        let o = match (&a[k.index], &b[k.index]) {
            (Value::Text(x), Value::Text(y)) if k.ignore_case => x
                .chars()
                .flat_map(char::to_lowercase)
                .cmp(y.chars().flat_map(char::to_lowercase)),
            (x, y) => cmp_values(x, y),
        };
        let o = if k.desc { o.reverse() } else { o };
        if o != Ordering::Equal {
            return o;
        }
    }
    Ordering::Equal
}

static NEXT: AtomicU64 = AtomicU64::new(0);

/// A temporary file, deleted when dropped.
pub struct TempFile {
    path: PathBuf,
}

impl TempFile {
    fn create(dir: &std::path::Path, what: &str) -> Result<(TempFile, File), DataError> {
        let n = NEXT.fetch_add(1, AtomicOrdering::Relaxed);
        let path = dir.join(format!("hoppin-{what}-{}-{n}.tmp", std::process::id()));
        let f = File::create(&path).map_err(|e| io(&path, e))?;
        Ok((TempFile { path }, f))
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn io(path: &std::path::Path, e: std::io::Error) -> DataError {
    DataError::new(
        Location::default(),
        format!(
            "temporary file {}: {e} (set `memory` higher or free disk space)",
            path.display()
        ),
    )
}

/// Rows written to a temporary file, to be read back in the same order.
pub struct Run {
    file: TempFile,
    rows: u64,
}

impl Run {
    /// Writes `rows` (already in order).
    pub fn write(
        dir: &std::path::Path,
        what: &str,
        rows: impl IntoIterator<Item = Row>,
    ) -> Result<Run, DataError> {
        let (file, f) = TempFile::create(dir, what)?;
        let mut w = BufWriter::with_capacity(1 << 16, f);
        let mut n = 0u64;
        let mut buf = Vec::new();
        for r in rows {
            buf.clear();
            encode(&r, &mut buf);
            w.write_all(&(buf.len() as u32).to_le_bytes())
                .and_then(|_| w.write_all(&buf))
                .map_err(|e| io(&file.path, e))?;
            n += 1;
        }
        w.flush().map_err(|e| io(&file.path, e))?;
        Ok(Run { file, rows: n })
    }

    pub fn reader(&self) -> Result<RunReader<'_>, DataError> {
        let f = File::open(&self.file.path).map_err(|e| io(&self.file.path, e))?;
        Ok(RunReader {
            run: self,
            r: BufReader::with_capacity(1 << 16, f),
            left: self.rows,
            buf: Vec::new(),
        })
    }
}

pub struct RunReader<'a> {
    run: &'a Run,
    r: BufReader<File>,
    left: u64,
    buf: Vec<u8>,
}

impl RunReader<'_> {
    pub fn next_row(&mut self) -> Result<Option<Row>, DataError> {
        if self.left == 0 {
            return Ok(None);
        }
        self.left -= 1;
        let path = &self.run.file.path;
        let mut len = [0u8; 4];
        self.r.read_exact(&mut len).map_err(|e| io(path, e))?;
        self.buf.resize(u32::from_le_bytes(len) as usize, 0);
        self.r.read_exact(&mut self.buf).map_err(|e| io(path, e))?;
        decode(&self.buf)
            .map(Some)
            .ok_or_else(|| io(path, std::io::Error::other("unreadable data")))
    }
}

fn encode(r: &Row, out: &mut Vec<u8>) {
    out.extend_from_slice(&r.row.to_le_bytes());
    out.extend_from_slice(&(r.values.len() as u32).to_le_bytes());
    for v in &r.values {
        match v {
            Value::Null => out.push(0),
            Value::Bool(b) => out.extend_from_slice(&[1, *b as u8]),
            Value::Int(i) => {
                out.push(2);
                out.extend_from_slice(&i.to_le_bytes());
            }
            Value::Decimal(s) | Value::Text(s) => {
                out.push(if matches!(v, Value::Decimal(_)) { 3 } else { 4 });
                out.extend_from_slice(&(s.len() as u32).to_le_bytes());
                out.extend_from_slice(s.as_bytes());
            }
            Value::Float(f) => {
                out.push(5);
                out.extend_from_slice(&f.to_bits().to_le_bytes());
            }
            Value::Date(d) => {
                out.push(6);
                out.extend_from_slice(&d.year.to_le_bytes());
                out.extend_from_slice(&[d.month, d.day]);
            }
            Value::Timestamp(t) => {
                out.push(7);
                out.extend_from_slice(&t.date.year.to_le_bytes());
                out.extend_from_slice(&[t.date.month, t.date.day, t.hour, t.minute, t.second]);
                out.extend_from_slice(&t.nanos.to_le_bytes());
            }
        }
    }
}

fn decode(b: &[u8]) -> Option<Row> {
    let mut p = 0usize;
    let mut take = |n: usize| -> Option<&[u8]> {
        let s = b.get(p..p + n)?;
        p += n;
        Some(s)
    };
    let row = u64::from_le_bytes(take(8)?.try_into().ok()?);
    let n = u32::from_le_bytes(take(4)?.try_into().ok()?) as usize;
    let mut values = Vec::with_capacity(n);
    for _ in 0..n {
        let tag = take(1)?[0];
        values.push(match tag {
            0 => Value::Null,
            1 => Value::Bool(take(1)?[0] != 0),
            2 => Value::Int(i64::from_le_bytes(take(8)?.try_into().ok()?)),
            3 | 4 => {
                let len = u32::from_le_bytes(take(4)?.try_into().ok()?) as usize;
                let s = String::from_utf8(take(len)?.to_vec()).ok()?;
                if tag == 3 {
                    Value::Decimal(s)
                } else {
                    Value::Text(s)
                }
            }
            5 => Value::Float(f64::from_bits(u64::from_le_bytes(
                take(8)?.try_into().ok()?,
            ))),
            6 => {
                let y = u16::from_le_bytes(take(2)?.try_into().ok()?);
                let md = take(2)?;
                Value::Date(Date::new(y, md[0], md[1])?)
            }
            7 => {
                let y = u16::from_le_bytes(take(2)?.try_into().ok()?);
                let rest = take(5)?.to_vec();
                let nanos = u32::from_le_bytes(take(4)?.try_into().ok()?);
                Value::Timestamp(Timestamp {
                    date: Date::new(y, rest[0], rest[1])?,
                    hour: rest[2],
                    minute: rest[3],
                    second: rest[4],
                    nanos,
                })
            }
            _ => return None,
        });
    }
    Some(Row { row, values })
}

/// Merges sorted runs (ties: earlier runs first, so a sort stays stable).
pub struct Merge<'a> {
    readers: Vec<RunReader<'a>>,
    heads: Vec<Option<Row>>,
    keys: Vec<Key>,
}

impl<'a> Merge<'a> {
    pub fn new(runs: &'a [Run], keys: Vec<Key>) -> Result<Merge<'a>, DataError> {
        let mut readers = runs
            .iter()
            .map(Run::reader)
            .collect::<Result<Vec<_>, _>>()?;
        let heads = readers
            .iter_mut()
            .map(RunReader::next_row)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Merge {
            readers,
            heads,
            keys,
        })
    }

    pub fn next_row(&mut self) -> Result<Option<Row>, DataError> {
        let mut best: Option<usize> = None;
        for (i, h) in self.heads.iter().enumerate() {
            let Some(r) = h else { continue };
            best = match best {
                Some(b)
                    if cmp_rows(
                        &self.keys,
                        &self.heads[b].as_ref().expect("head").values,
                        &r.values,
                    ) != Ordering::Greater =>
                {
                    Some(b)
                }
                _ => Some(i),
            };
        }
        let Some(b) = best else {
            return Ok(None);
        };
        let next = self.readers[b].next_row()?;
        Ok(std::mem::replace(&mut self.heads[b], next))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_round_trip() {
        let r = Row {
            row: 7,
            values: vec![
                Value::Null,
                Value::Bool(true),
                Value::Int(-3),
                Value::Decimal("12.50".into()),
                Value::Text("東京".into()),
                Value::Float(1.5),
                Value::Date(Date::new(2026, 11, 4).unwrap()),
                Value::Timestamp(Timestamp {
                    date: Date::new(2026, 11, 4).unwrap(),
                    hour: 9,
                    minute: 30,
                    second: 1,
                    nanos: 5,
                }),
            ],
        };
        let mut b = Vec::new();
        encode(&r, &mut b);
        assert_eq!(decode(&b), Some(r));
    }

    #[test]
    fn value_order() {
        let mut v = [
            Value::Text("b".into()),
            Value::Decimal("10.5".into()),
            Value::Null,
            Value::Int(9),
            Value::Float(-1.0),
            Value::Text("A".into()),
            Value::Date(Date::new(2026, 1, 1).unwrap()),
        ];
        v.sort_by(cmp_values);
        assert_eq!(
            v.iter().map(ToString::to_string).collect::<Vec<_>>(),
            ["", "-1", "9", "10.5", "2026-01-01", "A", "b"]
        );
    }

    #[test]
    fn memory_sizes() {
        assert_eq!(parse_memory("512MB"), Ok(512 << 20));
        assert_eq!(parse_memory("2 gb"), Ok(2 << 30));
        assert_eq!(parse_memory("100"), Ok(100));
        assert!(parse_memory("lots").unwrap_err().contains("512MB"));
    }
}
