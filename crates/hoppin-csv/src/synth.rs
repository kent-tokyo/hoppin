//! Made-up rows that look like a CSV file (`hoppin synth`), for tests that
//! must not carry the real data. Each column is made on its own from its
//! shape: numbers and dates inside the range seen, text with the same length
//! and punctuation but other letters and digits. The same seed gives the
//! same rows.

use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, Write};
use std::path::Path;

use serde::Serialize;

use crate::mutate::Random;
use crate::write::{ConvertOptions, LineEncoder};
use crate::{CsvOptions, CsvReader, Row};

/// Values of a column kept as patterns to copy the shape of.
const PATTERNS: usize = 1000;
/// A column with at most this many different values is a category.
const CATEGORIES: usize = 20;
/// Uniqueness is followed up to this many rows.
const UNIQUE_ROWS: u64 = 1_000_000;

#[derive(Debug, Clone, Default)]
pub struct SynthOptions {
    /// Rows to write; `None` is as many as the input has.
    pub rows: Option<u64>,
    pub seed: u64,
    /// Copy the real values of columns with few different values.
    pub keep_categories: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SynthSummary {
    pub rows: u64,
    /// Invalid rows of the input, which were not looked at.
    pub skipped: u64,
    /// Columns whose real values are in the output.
    pub kept_values: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Plain numbers: the most digits after the point.
    Number(u32),
    /// `YYYY-MM-DD` or `YYYY/MM/DD`.
    Date(char),
    Text,
}

struct Column {
    kind: Option<Kind>,
    nulls: u64,
    values: u64,
    low: i128,
    high: i128,
    patterns: Vec<String>,
    /// Different values, up to one more than a category holds.
    categories: HashSet<String>,
    /// Hashes of the values while none has come twice.
    seen: Option<HashSet<u64>>,
    booleans: bool,
}

/// A plain number without a leading zero, as (digits as one integer, places).
fn number(v: &str) -> Option<(i128, u32)> {
    let digits = v.strip_prefix('-').unwrap_or(v);
    let (whole, part) = match digits.split_once('.') {
        Some((_, "")) => return None,
        Some((w, p)) => (w, p),
        None => (digits, ""),
    };
    let all_digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if whole.is_empty()
        || !all_digits(whole)
        || !all_digits(part)
        || (whole.len() > 1 && whole.starts_with('0'))
        || whole.len() + part.len() > 30
    {
        return None;
    }
    let n: i128 = format!("{whole}{part}").parse().ok()?;
    Some((if v.starts_with('-') { -n } else { n }, part.len() as u32))
}

/// Days since 1970-01-01 (H. Hinnant's `days_from_civil`).
fn days(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

fn date(v: &str) -> Option<(i64, char)> {
    let b = v.as_bytes();
    if b.len() != 10 || !matches!(b[4], b'-' | b'/') || b[7] != b[4] {
        return None;
    }
    let part = |r: std::ops::Range<usize>| {
        let s = v.get(r)?;
        s.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| s.parse::<i64>().ok())
            .flatten()
    };
    let (y, m, d) = (part(0..4)?, part(5..7)?, part(8..10)?);
    let z = days(y, m, d);
    (civil(z) == (y, m, d)).then_some((z, char::from(b[4])))
}

fn kind_of(v: &str) -> (Kind, i128) {
    if let Some((n, places)) = number(v) {
        (Kind::Number(places), n)
    } else if let Some((z, separator)) = date(v) {
        (Kind::Date(separator), i128::from(z))
    } else {
        (Kind::Text, 0)
    }
}

fn hash(v: &str) -> u64 {
    let mut h = DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}

impl Column {
    fn new() -> Column {
        Column {
            kind: None,
            nulls: 0,
            values: 0,
            low: i128::MAX,
            high: i128::MIN,
            patterns: Vec::new(),
            categories: HashSet::new(),
            seen: Some(HashSet::new()),
            booleans: true,
        }
    }

    fn add(&mut self, v: &str, random: &mut Random) {
        self.values += 1;
        let (kind, n) = kind_of(v);
        self.booleans &= matches!(
            v.to_ascii_lowercase().as_str(),
            "true" | "false" | "yes" | "no"
        );
        let kind = match (self.kind, kind) {
            (None, k) => k,
            (Some(Kind::Number(a)), Kind::Number(b)) => {
                // Bring the range and this value to the same scale.
                let places = a.max(b);
                let scale = |x: i128, from: u32| x.saturating_mul(10i128.pow(places - from));
                (self.low, self.high) = (scale(self.low, a), scale(self.high, a));
                self.low = self.low.min(scale(n, b));
                self.high = self.high.max(scale(n, b));
                Kind::Number(places)
            }
            (Some(a), b) if a == b => a,
            _ => Kind::Text,
        };
        if self.kind.is_none() || !matches!(kind, Kind::Number(_)) {
            self.low = self.low.min(n);
            self.high = self.high.max(n);
        }
        self.kind = Some(kind);
        if self.patterns.len() < PATTERNS {
            self.patterns.push(v.to_string());
        } else {
            let at = random.below(self.values) as usize;
            if let Some(slot) = self.patterns.get_mut(at) {
                *slot = v.to_string();
            }
        }
        if self.categories.len() <= CATEGORIES {
            self.categories.insert(v.to_string());
        }
        if let Some(seen) = &mut self.seen
            && (self.values > UNIQUE_ROWS || !seen.insert(hash(v)))
        {
            self.seen = None;
        }
    }

    /// Whether the real values may stand in the output.
    fn keeps(&self, keep_categories: bool) -> bool {
        let few =
            self.categories.len() <= CATEGORIES && (self.categories.len() as u64) < self.values;
        self.values > 0 && (self.booleans || keep_categories && few)
    }

    fn value(&self, random: &mut Random, keep: bool) -> String {
        let pattern =
            |random: &mut Random| &self.patterns[random.below(self.patterns.len() as u64) as usize];
        if keep {
            return pattern(random).clone();
        }
        let between = |random: &mut Random| {
            let span = (self.high - self.low).saturating_add(1);
            self.low + i128::from(random.below(u64::try_from(span).unwrap_or(u64::MAX)))
        };
        match self.kind {
            Some(Kind::Number(places)) => {
                let n = between(random);
                let one = 10u128.pow(places);
                let (whole, part) = (n.unsigned_abs() / one, n.unsigned_abs() % one);
                let sign = if n < 0 { "-" } else { "" };
                if places == 0 {
                    format!("{sign}{whole}")
                } else {
                    format!("{sign}{whole}.{part:0width$}", width = places as usize)
                }
            }
            Some(Kind::Date(s)) => {
                let (y, m, d) = civil(between(random) as i64);
                format!("{y:04}{s}{m:02}{s}{d:02}")
            }
            _ => disguise(pattern(random), random),
        }
    }
}

const IDEOGRAPHS: &str = "山川田中村木本林森水火土金日月花雪海空星風雨雲石原野池松竹梅";

/// The same length and punctuation, other letters and digits. Leading zeros
/// stay, so a code stays a code.
fn disguise(v: &str, random: &mut Random) -> String {
    let mut leading = true;
    v.chars()
        .map(|c| {
            let zero = leading && c == '0';
            leading = zero;
            let mut from = |first: u32, count: u64| {
                char::from_u32(first + random.below(count) as u32).unwrap_or(c)
            };
            match c {
                _ if zero => c,
                '0' => from(u32::from('0'), 10),
                '1'..='9' => from(u32::from('1'), 9),
                '０'..='９' => from(u32::from('０'), 10),
                'ぁ'..='ん' => from(0x3042, 82),
                'ァ'..='ヶ' => from(0x30A2, 82),
                'ｦ'..='ﾝ' => from(0xFF71, 45),
                '가'..='힣' => from(0xAC00, 11172),
                '\u{3400}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}' => {
                    let all: Vec<char> = IDEOGRAPHS.chars().collect();
                    all[random.below(all.len() as u64) as usize]
                }
                'ー' | '々' | '゛' | '゜' => c,
                _ if c.is_uppercase() => from(u32::from('A'), 26),
                _ if c.is_alphabetic() => from(u32::from('a'), 26),
                _ if c.is_numeric() => from(u32::from('0'), 10),
                _ => c,
            }
        })
        .collect()
}

/// Writes made-up rows shaped like `input` to `out` (UTF-8, with the same
/// header).
pub fn synthesize(
    input: &Path,
    options: &CsvOptions,
    synth: &SynthOptions,
    out: &mut dyn Write,
) -> io::Result<SynthSummary> {
    let mut random = Random(synth.seed);
    let mut reader = CsvReader::open(input, options.clone())?;
    let headers = reader.headers().to_vec();
    let has_header = reader.has_header();
    let mut columns: Vec<Column> = headers.iter().map(|_| Column::new()).collect();
    let (mut read, mut skipped) = (0u64, 0u64);
    for row in &mut reader {
        let Row::Good(r) = row? else {
            skipped += 1;
            continue;
        };
        read += 1;
        for (column, v) in columns.iter_mut().zip(r.fields) {
            if options.is_null(&v) {
                column.nulls += 1;
            } else {
                column.add(&v, &mut random);
            }
        }
    }
    let rows = synth.rows.unwrap_or(read);
    if rows > 0 && read == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the file has no rows to copy the shape of",
        ));
    }
    let keep: Vec<bool> = columns
        .iter()
        .map(|c| c.keeps(synth.keep_categories))
        .collect();
    let mut made: Vec<Option<HashSet<u64>>> = columns
        .iter()
        .zip(&keep)
        .map(|(c, keep)| {
            (c.seen.is_some() && !keep && c.values > 1 && rows <= UNIQUE_ROWS).then(HashSet::new)
        })
        .collect();
    let mut encoder = LineEncoder::new(&ConvertOptions::default());
    let mut write = |fields: &[String], out: &mut dyn Write| -> io::Result<()> {
        encoder
            .write_line(fields, out)?
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
    };
    if has_header {
        write(&headers, out)?;
    }
    let mut fields = vec![String::new(); headers.len()];
    for _ in 0..rows {
        for (((column, field), keep), made) in columns
            .iter_mut()
            .zip(&mut fields)
            .zip(&keep)
            .zip(&mut made)
        {
            field.clear();
            if random.below(read) < column.nulls || column.values == 0 {
                continue;
            }
            *field = column.value(&mut random, *keep);
            let Some(made) = made else { continue };
            let mut tries = 0;
            while !made.insert(hash(field)) && tries < 100 {
                tries += 1;
                // A full range of numbers goes on above it.
                if tries > 50 && matches!(column.kind, Some(Kind::Number(_) | Kind::Date(_))) {
                    column.high = column
                        .high
                        .saturating_add((column.high - column.low).max(1));
                }
                *field = column.value(&mut random, false);
            }
        }
        write(&fields, out)?;
    }
    out.flush()?;
    Ok(SynthSummary {
        rows,
        skipped,
        kept_values: headers
            .iter()
            .zip(&keep)
            .filter(|(_, keep)| **keep)
            .map(|(h, _)| h.clone())
            .collect(),
    })
}

#[cfg(test)]
#[path = "../tests/unit/synth_tests.rs"]
mod tests;
