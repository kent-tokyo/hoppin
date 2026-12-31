//! Rows on temporary disk for sorts and aggregation that do not fit in
//! memory, and the order values sort in.

use foldhash::fast::RandomState;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::PathBuf;

use hoppin_core::data::{DataError, Location, Row, Schema, Value};
use hoppin_core::date::{Date, Timestamp};

use crate::expr::decimal_cmp;

/// Memory a blocking step may use before it writes to temporary disk.
pub const DEFAULT_MEMORY: usize = hoppin_core::limits::DEFAULT_STEP_MEMORY;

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
        (Value::Float(x), Value::Float(y)) => float_cmp(*x, *y),
        (Value::Float(x), other) => float_cmp(*x, float(other)),
        (other, Value::Float(y)) => float_cmp(float(other), *y),
        (Value::Date(_) | Value::Timestamp(_), _) => ts(a).cmp(&ts(b)),
        _ => decimal_cmp(&a.to_string(), &b.to_string()),
    }
}

/// Floats in order. `-0.0` is `0.0`, as they are one value for grouping (and
/// for SQL); only NaN needs the total order.
fn float_cmp(a: f64, b: f64) -> Ordering {
    a.partial_cmp(&b).unwrap_or_else(|| a.total_cmp(&b))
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

/// Sorts `rows` by `keys`; equal rows keep their order.
///
/// Comparing rows means following a pointer to every value, so the start of
/// each row's key is packed into two integers and most comparisons stop
/// there.
pub fn sort_rows(keys: &[Key], rows: &mut [Row]) {
    // The keys that are plain text in every row can be packed.
    let threads = sort_threads(rows.len());
    let plain = |index: usize, rows: &[Row]| {
        rows.iter()
            .all(|r| matches!(&r.values[index], Value::Text(s) if !s.contains('\0')))
    };
    let packed = keys
        .iter()
        .take_while(|k| {
            !k.ignore_case
                && in_parts(rows, threads, |part| plain(k.index, part))
                    .into_iter()
                    .all(|p| p)
        })
        .count();
    if packed == 0 || u32::try_from(rows.len()).is_err() {
        rows.sort_by(|a, b| cmp_rows(keys, &a.values, &b.values));
        return;
    }
    // One thread for each key: a key with many values stops early.
    let ranks: Vec<_> = if threads < 2 {
        keys[..packed]
            .iter()
            .map(|k| ranks(rows, k.index))
            .collect()
    } else {
        let rows: &[Row] = rows;
        std::thread::scope(|scope| {
            let each: Vec<_> = keys[..packed]
                .iter()
                .map(|k| scope.spawn(move || ranks(rows, k.index)))
                .collect();
            each.into_iter()
                .map(|t| t.join().unwrap_or_else(|p| std::panic::resume_unwind(p)))
                .collect()
        })
    };
    // With a rank for every key, the prefix is the whole key.
    let complete = packed == keys.len() && keys.len() <= 8 && ranks.iter().all(Option::is_some);
    let mut order: Vec<(u64, u64, u32)> = vec![(0, 0, 0); rows.len()];
    let fill = |first: usize, out: &mut [(u64, u64, u32)], part: &[Row]| {
        for (i, (o, r)) in out.iter_mut().zip(part).enumerate() {
            let (high, low) = prefix(&keys[..packed], &ranks, &r.values);
            *o = (high, low, (first + i) as u32);
        }
    };
    if threads < 2 {
        fill(0, &mut order, rows);
    } else {
        let size = rows.len().div_ceil(threads);
        std::thread::scope(|scope| {
            let fill = &fill;
            for (n, (out, part)) in order.chunks_mut(size).zip(rows.chunks(size)).enumerate() {
                scope.spawn(move || fill(n * size, out, part));
            }
        });
    }
    drop(ranks);
    // The row's position breaks ties, which keeps the sort stable.
    if complete {
        sort_in_parts(&mut order, threads, Ord::cmp);
    } else {
        let rows: &[Row] = rows;
        sort_in_parts(&mut order, threads, |a, b| {
            (a.0, a.1).cmp(&(b.0, b.1)).then_with(|| {
                cmp_rows(keys, &rows[a.2 as usize].values, &rows[b.2 as usize].values)
                    .then(a.2.cmp(&b.2))
            })
        });
    }
    // Move each row to its place, one cycle of the permutation at a time.
    for start in 0..rows.len() {
        let mut at = start;
        loop {
            let from = order[at].2 as usize;
            order[at].2 = at as u32;
            if from == start || from == at {
                break;
            }
            rows.swap(at, from);
            at = from;
        }
    }
}

/// What `of` says about each of `threads` parts of `rows`.
fn in_parts<T: Send>(rows: &[Row], threads: usize, of: impl Fn(&[Row]) -> T + Sync) -> Vec<T> {
    if threads < 2 {
        return vec![of(rows)];
    }
    let of = &of;
    std::thread::scope(|scope| {
        let parts: Vec<_> = rows
            .chunks(rows.len().div_ceil(threads))
            .map(|part| scope.spawn(move || of(part)))
            .collect();
        parts
            .into_iter()
            .map(|t| t.join().unwrap_or_else(|p| std::panic::resume_unwind(p)))
            .collect()
    })
}

/// Rows below this are sorted on the calling thread.
const PARALLEL_ROWS: usize = 50_000;

pub(crate) fn sort_threads(rows: usize) -> usize {
    if rows < PARALLEL_ROWS {
        return 1;
    }
    let threads = hoppin_core::limits::threads();
    match hoppin_core::limits::asked_threads() {
        Some(_) => threads,
        None => threads.min(8),
    }
}

/// Sorts `items` in place on up to `threads` threads: the items are split
/// around the middle one, and each side is sorted on its own. `cmp` must not
/// call two items equal, so that the result does not depend on `threads`.
pub(crate) fn sort_in_parts<T: Send>(
    items: &mut [T],
    threads: usize,
    cmp: impl Fn(&T, &T) -> std::cmp::Ordering + Copy + Send,
) {
    if threads < 2 || items.len() < 2 {
        items.sort_unstable_by(cmp);
        return;
    }
    let left_threads = threads / 2;
    let at = items.len() * left_threads / threads;
    let (left, _, right) = items.select_nth_unstable_by(at, cmp);
    std::thread::scope(|scope| {
        scope.spawn(move || sort_in_parts(left, left_threads, cmp));
        sort_in_parts(right, threads - left_threads, cmp);
    });
}

/// Distinct values a key may have and still be packed as a rank.
const MAX_RANKS: usize = 4096;

/// The position of each distinct value of a text column in sorted order, if
/// there are few of them. Without it, rows that share the first characters
/// (a handful of store names, say) would all have to be compared in full.
fn ranks(rows: &[Row], index: usize) -> Option<HashMap<&str, u16, RandomState>> {
    let mut ranks = HashMap::default();
    for r in rows {
        let Value::Text(s) = &r.values[index] else {
            return None;
        };
        if !ranks.contains_key(s.as_str()) {
            if ranks.len() == MAX_RANKS {
                return None;
            }
            ranks.insert(s.as_str(), 0);
        }
    }
    let mut values: Vec<&str> = ranks.keys().copied().collect();
    values.sort_unstable();
    for (rank, value) in (0u16..).zip(values) {
        ranks.insert(value, rank);
    }
    Some(ranks)
}

/// The first 16 bytes of the text keys, inverted where a key is descending:
/// a key with ranks is two bytes, any other is its text ended by a zero
/// byte. Rows whose prefixes differ are in the same order as the prefixes.
fn prefix(
    keys: &[Key],
    ranks: &[Option<HashMap<&str, u16, RandomState>>],
    values: &[Value],
) -> (u64, u64) {
    let mut bytes = [0u8; 16];
    let mut n = 0;
    for (k, ranks) in keys.iter().zip(ranks) {
        let Value::Text(s) = &values[k.index] else {
            break;
        };
        let flip = if k.desc { 0xFF } else { 0 };
        let room = bytes.len() - n;
        match ranks.as_ref().and_then(|r| r.get(s.as_str())) {
            Some(rank) => {
                if room < 2 {
                    break;
                }
                for b in rank.to_be_bytes() {
                    bytes[n] = b ^ flip;
                    n += 1;
                }
            }
            None => {
                for b in s.bytes().chain([0]).take(room) {
                    bytes[n] = b ^ flip;
                    n += 1;
                }
            }
        }
    }
    let all = u128::from_be_bytes(bytes);
    ((all >> 64) as u64, all as u64)
}

/// A temporary file, deleted when dropped.
pub struct TempFile {
    path: PathBuf,
}

impl TempFile {
    fn create(dir: &std::path::Path, what: &str) -> Result<(TempFile, File), DataError> {
        let (f, path) =
            crate::private::file(dir, &format!("hoppin-{what}-")).map_err(|e| io(dir, e))?;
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
        Run::write_all(dir, what, rows.into_iter().map(Ok))
    }

    /// [`Run::write`] for rows already written as [`encode`] writes them.
    pub(crate) fn write_encoded<'r>(
        dir: &std::path::Path,
        what: &str,
        rows: impl IntoIterator<Item = &'r [u8]>,
    ) -> Result<Run, DataError> {
        let (file, f) = TempFile::create(dir, what)?;
        let mut w = BufWriter::with_capacity(1 << 16, f);
        let mut n = 0u64;
        for r in rows {
            w.write_all(&(r.len() as u32).to_le_bytes())
                .and_then(|_| w.write_all(r))
                .map_err(|e| io(&file.path, e))?;
            n += 1;
        }
        w.flush().map_err(|e| io(&file.path, e))?;
        Ok(Run { file, rows: n })
    }

    /// [`Run::write`] for rows that are themselves read from somewhere.
    fn write_all(
        dir: &std::path::Path,
        what: &str,
        rows: impl IntoIterator<Item = Result<Row, DataError>>,
    ) -> Result<Run, DataError> {
        let (file, f) = TempFile::create(dir, what)?;
        let mut w = BufWriter::with_capacity(1 << 16, f);
        let mut n = 0u64;
        let mut buf = Vec::new();
        for r in rows {
            let r = r?;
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

/// A durable stream of typed rows for a recoverable pipeline run.
/// A stream without its final marker is incomplete and cannot be read.
pub struct DurableRowsWriter {
    file: BufWriter<File>,
    digest: sha2::Sha256,
    count: u64,
    columns: usize,
}

impl DurableRowsWriter {
    pub fn create(path: &std::path::Path, schema: &Schema) -> std::io::Result<Self> {
        use sha2::Digest;
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)?;
        let mut file = BufWriter::new(file);
        file.write_all(b"HOPROWS2")?;
        let columns = schema.fields.len();
        let schema = serde_json::to_vec(schema).map_err(std::io::Error::other)?;
        if schema.len() > 16 * 1024 * 1024 {
            return Err(std::io::Error::other("schema too large"));
        }
        let length = (schema.len() as u32).to_le_bytes();
        file.write_all(&length)?;
        file.write_all(&schema)?;
        let mut digest = sha2::Sha256::new();
        digest.update(length);
        digest.update(&schema);
        Ok(Self {
            file,
            digest,
            count: 0,
            columns,
        })
    }

    pub fn write_row(&mut self, row: &Row) -> std::io::Result<()> {
        use sha2::Digest;
        if row.values.len() != self.columns {
            return Err(std::io::Error::other("row width does not match schema"));
        }
        let mut bytes = Vec::new();
        encode(row, &mut bytes);
        let size =
            u32::try_from(bytes.len()).map_err(|_| std::io::Error::other("row too large"))?;
        if size > 128 * 1024 * 1024 {
            return Err(std::io::Error::other("row too large"));
        }
        let length = size.to_le_bytes();
        self.file.write_all(&length)?;
        self.file.write_all(&bytes)?;
        self.digest.update(length);
        self.digest.update(&bytes);
        self.count = self
            .count
            .checked_add(1)
            .ok_or_else(|| std::io::Error::other("too many rows"))?;
        Ok(())
    }

    pub fn finish(mut self) -> std::io::Result<()> {
        use sha2::Digest;
        self.file.write_all(&u32::MAX.to_le_bytes())?;
        self.file.write_all(&self.count.to_le_bytes())?;
        self.file.write_all(&self.digest.finalize())?;
        self.file.flush()?;
        self.file.get_ref().sync_all()
    }
}

/// Schema and identity of a completely validated row stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DurableRowsInfo {
    pub schema: Schema,
    pub rows: u64,
    pub digest: [u8; 32],
}

/// Read and validate a durable stream before using its rows for output.
/// The callback must write inside an uncommitted transaction and roll it back
/// if this function returns an error, including a concurrent file modification.
pub fn read_durable_rows(
    path: &std::path::Path,
    mut accept: impl FnMut(Row) -> std::io::Result<()>,
) -> std::io::Result<DurableRowsInfo> {
    let mut file = BufReader::new(File::open(path)?);
    let before = file.get_ref().metadata()?;
    let schema = read_durable_rows_impl(&mut file, |_| Ok(()))?;
    file.seek(SeekFrom::Start(0))?;
    let second_schema = read_durable_rows_impl(&mut file, &mut accept)?;
    let after = file.get_ref().metadata()?;
    if schema != second_schema
        || before.len() != after.len()
        || before.modified()? != after.modified()?
    {
        return Err(std::io::Error::other("row stream changed during reading"));
    }
    Ok(schema)
}

fn read_durable_rows_impl(
    file: &mut BufReader<File>,
    mut accept: impl FnMut(Row) -> std::io::Result<()>,
) -> std::io::Result<DurableRowsInfo> {
    use sha2::Digest;
    let mut header = [0; 8];
    file.read_exact(&mut header)?;
    if &header != b"HOPROWS2" {
        return Err(std::io::Error::other("invalid row stream header"));
    }
    let mut digest = sha2::Sha256::new();
    let mut schema_len = [0; 4];
    file.read_exact(&mut schema_len)?;
    let len = u32::from_le_bytes(schema_len) as usize;
    if len > 16 * 1024 * 1024 {
        return Err(std::io::Error::other("schema too large"));
    }
    let mut schema_bytes = vec![0; len];
    file.read_exact(&mut schema_bytes)?;
    digest.update(schema_len);
    digest.update(&schema_bytes);
    let schema: Schema = serde_json::from_slice(&schema_bytes).map_err(std::io::Error::other)?;
    let mut count = 0u64;
    loop {
        let mut length = [0; 4];
        file.read_exact(&mut length)?;
        let size = u32::from_le_bytes(length);
        if size == u32::MAX {
            let mut saved_count = [0; 8];
            let mut saved_digest = [0; 32];
            file.read_exact(&mut saved_count)?;
            file.read_exact(&mut saved_digest)?;
            if u64::from_le_bytes(saved_count) != count
                || digest.finalize().as_slice() != saved_digest
                || !file.fill_buf()?.is_empty()
            {
                return Err(std::io::Error::other(
                    "row stream checksum or count mismatch",
                ));
            }
            return Ok(DurableRowsInfo {
                schema,
                rows: count,
                digest: saved_digest,
            });
        }
        if size > 128 * 1024 * 1024 {
            return Err(std::io::Error::other("row exceeds maximum size"));
        }
        let mut bytes = vec![0; size as usize];
        file.read_exact(&mut bytes)?;
        digest.update(length);
        digest.update(&bytes);
        let row = decode(&bytes).ok_or_else(|| std::io::Error::other("invalid row"))?;
        if row.values.len() != schema.fields.len() {
            return Err(std::io::Error::other("row width does not match schema"));
        }
        accept(row)?;
        count = count
            .checked_add(1)
            .ok_or_else(|| std::io::Error::other("too many rows"))?;
    }
}

pub(crate) fn encode(r: &Row, out: &mut Vec<u8>) {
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

pub(crate) fn decode(b: &[u8]) -> Option<Row> {
    let mut p = 0usize;
    let mut take = |n: usize| -> Option<&[u8]> {
        let s = b.get(p..p + n)?;
        p += n;
        Some(s)
    };
    let row = u64::from_le_bytes(take(8)?.try_into().ok()?);
    let n = u32::from_le_bytes(take(4)?.try_into().ok()?) as usize;
    if n > b.len().saturating_sub(12) {
        return None;
    }
    let mut values = Vec::with_capacity(n);
    for _ in 0..n {
        let tag = take(1)?[0];
        values.push(match tag {
            0 => Value::Null,
            1 => match take(1)?[0] {
                0 => Value::Bool(false),
                1 => Value::Bool(true),
                _ => return None,
            },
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
    if p != b.len() {
        return None;
    }
    Some(Row { row, values })
}

/// Merges sorted runs (ties: earlier runs first, so a sort stays stable).
/// Runs merged at once. Each holds a file open, and a process may only have
/// so many (256 by default on macOS).
const MAX_RUNS: usize = 64;

/// Merges the runs into one once there are [`MAX_RUNS`], keeping the order of
/// equal rows: a later run stays after the merged one.
pub(crate) fn compact(
    dir: &std::path::Path,
    what: &str,
    runs: &mut Vec<Run>,
    keys: &[Key],
) -> Result<(), DataError> {
    if runs.len() < MAX_RUNS {
        return Ok(());
    }
    let mut merge = Merge::new(runs, keys.to_vec())?;
    let one = Run::write_all(
        dir,
        what,
        std::iter::from_fn(|| merge.next_row().transpose()),
    )?;
    drop(merge);
    *runs = vec![one];
    Ok(())
}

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
#[path = "../tests/unit/spill_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../tests/unit/spill_sort_tests.rs"]
mod sort_tests;

#[cfg(test)]
#[path = "../tests/unit/spill_compact_tests.rs"]
mod compact_tests;
