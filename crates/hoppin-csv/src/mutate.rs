//! Putting known faults into a copy of a CSV file, to see whether the checks
//! of a pipeline catch them (`hoppin mutate`). The same seed gives the same
//! faults.

use std::collections::BTreeMap;
use std::io::{self, Write};
use std::path::Path;

use serde::Serialize;

use crate::write::{ConvertOptions, LineEncoder};
use crate::{CsvOptions, CsvReader, Row};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Fault {
    DropRow,
    DuplicateRow,
    ChangeNumber,
    BlankValue,
    DropLeadingZero,
}

const FAULTS: [Fault; 5] = [
    Fault::DropRow,
    Fault::DuplicateRow,
    Fault::ChangeNumber,
    Fault::BlankValue,
    Fault::DropLeadingZero,
];

/// One fault that was put in.
#[derive(Debug, Clone, Serialize)]
pub struct Injected {
    pub fault: Fault,
    /// Line in the source file.
    pub line: u64,
    pub column: Option<String>,
    pub before: Option<String>,
    pub after: Option<String>,
}

/// SplitMix64.
pub(crate) struct Random(pub(crate) u64);

impl Random {
    pub(crate) fn below(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (z ^ (z >> 31)) % n.max(1)
    }
}

/// The value changed by `fault`, if the fault can act on it.
fn change(fault: Fault, v: &str) -> Option<String> {
    match fault {
        Fault::BlankValue => (!v.is_empty()).then(String::new),
        Fault::DropLeadingZero => {
            (v.len() > 1 && v.starts_with('0') && v.bytes().all(|b| b.is_ascii_digit()))
                .then(|| v.trim_start_matches('0').to_string())
        }
        Fault::ChangeNumber => {
            let n: i64 = v.parse().ok()?;
            // A leading zero marks a code, not an amount.
            (!(v.len() > 1 && v.starts_with('0'))).then(|| n.saturating_add(1).to_string())
        }
        Fault::DropRow | Fault::DuplicateRow => None,
    }
}

/// Writes `input` to `out` (UTF-8) with up to `count` faults, each on another
/// row, and returns them in file order. Fewer come back when the file has
/// too few rows or no value a fault can act on.
pub fn mutate(
    input: &Path,
    options: &CsvOptions,
    out: &mut dyn Write,
    count: u64,
    seed: u64,
) -> io::Result<Vec<Injected>> {
    let mut rows = 0u64;
    for row in CsvReader::open(input, options.clone())? {
        rows += u64::from(matches!(row?, Row::Good(_)));
    }
    let mut random = Random(seed);
    // Row index -> the fault, and a number to choose the column with.
    let mut plan = BTreeMap::new();
    while (plan.len() as u64) < count.min(rows) {
        let at = random.below(rows);
        let next = (FAULTS[plan.len() % FAULTS.len()], random.below(u64::MAX));
        plan.entry(at).or_insert(next);
    }
    let mut reader = CsvReader::open(input, options.clone())?;
    let headers = reader.headers().to_vec();
    let mut encoder = LineEncoder::new(&ConvertOptions::default());
    let mut write = |fields: &[String], out: &mut dyn Write| -> io::Result<()> {
        encoder
            .write_line(fields, out)?
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
    };
    if reader.has_header() {
        write(&headers, out)?;
    }
    let mut done = Vec::new();
    for (at, row) in (0u64..).zip(&mut reader) {
        let Row::Good(mut r) = row? else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the file has invalid rows; fix or convert it first (see `hoppin inspect`)",
            ));
        };
        let planned = plan.get(&at).copied();
        let mut injected = Injected {
            fault: Fault::DropRow,
            line: r.line,
            column: None,
            before: None,
            after: None,
        };
        match planned {
            None => write(&r.fields, out)?,
            Some((Fault::DropRow, _)) => done.push(injected),
            Some((Fault::DuplicateRow, _)) => {
                write(&r.fields, out)?;
                write(&r.fields, out)?;
                injected.fault = Fault::DuplicateRow;
                done.push(injected);
            }
            Some((fault, pick)) => {
                let able: Vec<usize> = (0..r.fields.len())
                    .filter(|&c| change(fault, &r.fields[c]).is_some())
                    .collect();
                if let Some(&c) = able.get((pick % able.len().max(1) as u64) as usize) {
                    let after = change(fault, &r.fields[c]).unwrap_or_default();
                    injected.fault = fault;
                    injected.column = headers.get(c).cloned();
                    injected.before = Some(std::mem::replace(&mut r.fields[c], after.clone()));
                    injected.after = Some(after);
                    done.push(injected);
                }
                write(&r.fields, out)?;
            }
        }
    }
    out.flush()?;
    Ok(done)
}

#[cfg(test)]
#[path = "../tests/unit/mutate_tests.rs"]
mod tests;
