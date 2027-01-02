//! Comparing two files by key.

use super::rows::{Entry, MEMORY, Sorted, Sorter, fields};
use super::*;

pub(super) fn key_indices(
    headers: &csv::StringRecord,
    keys: &[String],
) -> Result<Vec<usize>, String> {
    if keys.is_empty() {
        return Err("at least one key column is required".into());
    }
    let mut indices = Vec::new();
    for key in keys {
        let matches: Vec<_> = headers
            .iter()
            .enumerate()
            .filter(|(_, name)| *name == key)
            .map(|(i, _)| i)
            .collect();
        if matches.len() != 1 {
            return Err(format!(
                "key column `{key}` must occur exactly once in the header"
            ));
        }
        if indices.contains(&matches[0]) {
            return Err(format!("key column `{key}` was specified more than once"));
        }
        indices.push(matches[0]);
    }
    Ok(indices)
}

/// Both inputs of a keyed comparison, opened and checked against each other.
pub(super) struct KeyedInputs {
    pub(super) a: CsvReader,
    pub(super) b: CsvReader,
    pub(super) headers: csv::StringRecord,
    pub(super) indices: Vec<usize>,
    pub(super) rules: Rules,
}

/// Open both files and resolve the key columns. `None` means the headers
/// differ, so there is nothing to match rows by.
pub(super) fn open_keyed(
    before: &Path,
    after: &Path,
    delimiter: u8,
    keys: &[String],
    options: &Options<'_>,
    policy: &ComparePolicy,
) -> Result<Option<KeyedInputs>, String> {
    let mut a = reader(before, delimiter, policy.before_encoding)?;
    let mut b = reader(after, delimiter, policy.after_encoding)?;
    let headers = a
        .headers()
        .map_err(|e| format!("{}: {e}", before.display()))?
        .clone();
    let other = b
        .headers()
        .map_err(|e| format!("{}: {e}", after.display()))?
        .clone();
    if headers.is_empty() || other.is_empty() {
        return Err("both CSV files need a header row".into());
    }
    if headers != other {
        return Ok(None);
    }
    let indices = key_indices(&headers, keys)?;
    let rules = Rules::new(&headers, options, policy)?;
    if indices.iter().any(|&i| rules.ignored[i]) {
        return Err("a key column cannot also be ignored".into());
    }
    Ok(Some(KeyedInputs {
        a,
        b,
        headers,
        indices,
        rules,
    }))
}

/// Sort parsed records by key, through temporary files when they are large, so
/// memory does not grow with input row count.
pub fn compare_keyed(
    before: &Path,
    after: &Path,
    delimiter: u8,
    keys: &[String],
) -> Result<Report, String> {
    compare_keyed_with_options(before, after, delimiter, keys, &Options::default())
}

pub fn compare_keyed_with_options(
    before: &Path,
    after: &Path,
    delimiter: u8,
    keys: &[String],
    options: &Options<'_>,
) -> Result<Report, String> {
    compare_keyed_with_options_validated(before, after, delimiter, keys, options, false)
}

pub fn compare_keyed_with_options_validated(
    before: &Path,
    after: &Path,
    delimiter: u8,
    keys: &[String],
    options: &Options<'_>,
    strict_numeric: bool,
) -> Result<Report, String> {
    compare_keyed_with_options_policy(
        before,
        after,
        delimiter,
        keys,
        options,
        &ComparePolicy {
            strict_numeric,
            ..Default::default()
        },
    )
}

pub fn compare_keyed_with_options_policy(
    before: &Path,
    after: &Path,
    delimiter: u8,
    keys: &[String],
    options: &Options<'_>,
    policy: &ComparePolicy,
) -> Result<Report, String> {
    compare_keyed_within(before, after, delimiter, keys, options, policy, MEMORY)
}

/// `memory` is what each file may take before its rows go to the disk.
pub(super) fn compare_keyed_within(
    before: &Path,
    after: &Path,
    delimiter: u8,
    keys: &[String],
    options: &Options<'_>,
    policy: &ComparePolicy,
    memory: usize,
) -> Result<Report, String> {
    let Some(KeyedInputs {
        mut a,
        mut b,
        headers,
        indices,
        mut rules,
    }) = open_keyed(before, after, delimiter, keys, options, policy)?
    else {
        return compare_with_options_policy(before, after, delimiter, options, policy);
    };
    let temp = tempfile::Builder::new()
        .prefix("hoppin-compare-csv-")
        .tempdir()
        .map_err(|e| format!("cannot create comparison directory: {e}"))?;
    let mut report = Report::new();
    report.ignored_columns.clone_from(&policy.ignored_columns);

    let mut left_rows = Sorter::new(temp.path().join("before"), memory);
    let read = sort_rows(
        &mut a,
        before,
        0,
        &indices,
        &mut rules,
        &mut report,
        &mut left_rows,
    );
    let mut left = Side::new(before, left_rows, options.report_duplicates)?;
    if let Err(e) = read {
        return Err(left.first_error(e));
    }
    let mut right_rows = Sorter::new(temp.path().join("after"), memory);
    let read = sort_rows(
        &mut b,
        after,
        1,
        &indices,
        &mut rules,
        &mut report,
        &mut right_rows,
    );
    let mut right = Side::new(after, right_rows, options.report_duplicates)?;
    if let Err(e) = read {
        // The first file's repeated keys come before any fault of the second.
        let e = right.first_error(e);
        return Err(left.first_error(e));
    }

    let mut differences = Found::default();
    let mut missing_before = Found::default();
    let mut has_left = left.next()?;
    let mut has_right = right.next()?;
    while has_left || has_right {
        let order = match (has_left, has_right) {
            (true, true) => left.entry.key.cmp(&right.entry.key),
            (true, false) => std::cmp::Ordering::Less,
            _ => std::cmp::Ordering::Greater,
        };
        match order {
            std::cmp::Ordering::Less => {
                differences.add(|| missing_row("missing_after", &indices, &left.entry));
                report.missing_after += 1;
            }
            std::cmp::Ordering::Greater => {
                missing_before.add(|| missing_row("missing_before", &indices, &right.entry));
                report.missing_before += 1;
            }
            // Which of the rows of a repeated key belong together is not known.
            std::cmp::Ordering::Equal if left.repeated || right.repeated => {}
            std::cmp::Ordering::Equal => {
                report.compared_rows += 1;
                let pairs = fields(&left.entry.row).zip(fields(&right.entry.row));
                for (i, (x, y)) in pairs.enumerate() {
                    if !rules.equal(i, x, y) {
                        differences.add(|| {
                            let (key, key_truncated) = shown_key(&indices, &left.entry.row);
                            let (column, ct) = shown(headers.get(i).unwrap_or(""));
                            let (before, bt) = shown(x);
                            let (after, at) = shown(y);
                            serde_json::json!({"kind":"value", "key":key, "key_truncated":key_truncated, "column":i+1, "column_name":column, "column_name_truncated":ct, "before":before, "after":after, "before_truncated":bt, "after_truncated":at})
                        });
                    }
                }
            }
        }
        if order.is_le() {
            has_left = left.next()?;
        }
        if order.is_ge() {
            has_right = right.next()?;
        }
    }
    left.no_duplicates()?;
    right.no_duplicates()?;
    report.duplicate_before = left.duplicates.count;
    report.duplicate_after = right.duplicates.count;
    left.duplicates
        .report("duplicate_before", &indices, &mut report);
    right
        .duplicates
        .report("duplicate_after", &indices, &mut report);
    differences.report(&mut report);
    missing_before.report(&mut report);
    rules.finish(&mut report, &headers);
    Ok(report)
}

/// Reads one file into `rows`, checking each row.
fn sort_rows(
    source: &mut CsvReader,
    file: &Path,
    side: usize,
    indices: &[usize],
    rules: &mut Rules,
    report: &mut Report,
    rows: &mut Sorter,
) -> Result<(), String> {
    let mut record = csv::StringRecord::new();
    let mut encoded = Vec::new();
    let mut number = 0u64;
    while source
        .read_record(&mut record)
        .map_err(|e| format!("{}: {e}", file.display()))?
    {
        number += 1;
        rules.validate(file, number, side, &record)?;
        if side == 0 {
            report.before_rows += 1;
        } else {
            report.after_rows += 1;
        }
        rules.count(side, &record);
        let key: Vec<_> = indices
            .iter()
            .map(|&i| record.get(i).unwrap_or(""))
            .collect();
        if key
            .iter()
            .zip(indices)
            .any(|(part, &index)| part.is_empty() || rules.is_null(side, index, part))
        {
            return Err(format!(
                "{}: empty key on data row {number}",
                file.display()
            ));
        }
        encoded.clear();
        serde_json::to_writer(&mut encoded, &key).map_err(|e| e.to_string())?;
        rows.push(&encoded, number, &record).map_err(|e| {
            format!(
                "{}: cannot store data row {number} for the comparison: {e}",
                file.display()
            )
        })?;
    }
    Ok(())
}

/// The rows of one file by key, one for each key.
struct Side<'a> {
    file: &'a Path,
    rows: Sorted,
    /// The first row of the current key.
    entry: Entry,
    repeated: bool,
    /// The row after it, already read.
    following: Entry,
    has_following: bool,
    duplicates: Duplicates,
    allow_duplicates: bool,
}

impl<'a> Side<'a> {
    fn new(file: &'a Path, rows: Sorter, allow_duplicates: bool) -> Result<Self, String> {
        let mut side = Self {
            file,
            rows: rows.finish().map_err(|e| unreadable(file, &e))?,
            entry: Entry::default(),
            repeated: false,
            following: Entry::default(),
            has_following: false,
            duplicates: Duplicates::default(),
            allow_duplicates,
        };
        side.has_following = side.read_following()?;
        Ok(side)
    }

    fn read_following(&mut self) -> Result<bool, String> {
        self.rows
            .next(&mut self.following)
            .map_err(|e| unreadable(self.file, &e))
    }

    /// Moves to the next key; `false` at the end.
    fn next(&mut self) -> Result<bool, String> {
        if !self.has_following {
            return Ok(false);
        }
        std::mem::swap(&mut self.entry, &mut self.following);
        self.repeated = false;
        loop {
            self.has_following = self.read_following()?;
            if !self.has_following || self.following.key != self.entry.key {
                return Ok(true);
            }
            self.repeated = true;
            self.duplicates.add(&self.following);
        }
    }

    /// An error for the first row with a repeated key, unless they are allowed.
    fn no_duplicates(&self) -> Result<(), String> {
        match self.duplicates.first.first_key_value() {
            Some((number, _)) if !self.allow_duplicates => Err(format!(
                "{}: duplicate key on data row {number}",
                self.file.display()
            )),
            _ => Ok(()),
        }
    }

    /// What is wrong first in this file when reading stopped with `error`: a
    /// key repeated in the rows before that, if there is one.
    fn first_error(&mut self, error: String) -> String {
        if self.allow_duplicates {
            return error;
        }
        loop {
            match self.next() {
                Ok(true) => {}
                Ok(false) => return self.no_duplicates().err().unwrap_or(error),
                Err(e) => return e,
            }
        }
    }
}

fn unreadable(file: &Path, e: &std::io::Error) -> String {
    format!("{}: cannot sort the rows by key: {e}", file.display())
}

/// The rows that repeat a key, of which a report shows the first.
#[derive(Default)]
struct Duplicates {
    count: u64,
    first: std::collections::BTreeMap<u64, Vec<u8>>,
}

impl Duplicates {
    fn add(&mut self, entry: &Entry) {
        self.count += 1;
        let last = self.first.last_key_value().map(|(&number, _)| number);
        if self.first.len() < MAX_DETAILS || last.is_some_and(|last| entry.number < last) {
            self.first.insert(entry.number, entry.row.clone());
            if self.first.len() > MAX_DETAILS {
                self.first.pop_last();
            }
        }
    }

    fn report(self, kind: &str, indices: &[usize], report: &mut Report) {
        let mut found = Found {
            count: self.count,
            first: Vec::new(),
        };
        for (number, row) in self.first {
            let (key, key_truncated) = shown_key(indices, &row);
            found.first.push(serde_json::json!({
                "kind": kind, "row": number, "key": key, "key_truncated": key_truncated,
            }));
        }
        found.report(report);
    }
}

/// Differences of one kind: how many, and the first ones.
#[derive(Default)]
struct Found {
    count: u64,
    first: Vec<serde_json::Value>,
}

impl Found {
    fn add(&mut self, make: impl FnOnce() -> serde_json::Value) {
        self.count += 1;
        if self.first.len() < MAX_DETAILS {
            self.first.push(make());
        }
    }

    fn report(self, report: &mut Report) {
        report.differences += self.count;
        let room = MAX_DETAILS - report.details.len();
        report.details.extend(self.first.into_iter().take(room));
    }
}

fn missing_row(kind: &str, indices: &[usize], entry: &Entry) -> serde_json::Value {
    let (key, key_truncated) = shown_key(indices, &entry.row);
    serde_json::json!({"kind":kind, "key":key, "key_truncated":key_truncated})
}

fn shown_key(indices: &[usize], row: &[u8]) -> (Vec<String>, Vec<bool>) {
    let row: Vec<&str> = fields(row).collect();
    indices.iter().map(|&i| shown(row[i])).unzip()
}
