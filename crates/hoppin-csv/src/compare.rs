//! Compare CSV records in order or by a disk-backed key.

use hoppin_encoding::{DecodeReader, ErrorMode, TextEncoding};
use std::io::Read;
use std::path::Path;

pub const MAX_DETAILS: usize = 20;
const MAX_DISPLAY_CHARS: usize = 200;

#[derive(Debug)]
pub struct Report {
    pub headers_match: bool,
    pub compared_rows: u64,
    pub before_rows: u64,
    pub after_rows: u64,
    pub differences: u64,
    pub details: Vec<serde_json::Value>,
    pub missing_before: u64,
    pub missing_after: u64,
    pub duplicate_before: u64,
    pub duplicate_after: u64,
    pub null_counts: Vec<serde_json::Value>,
    pub ignored_columns: Vec<String>,
}

impl Report {
    fn new() -> Self {
        Self {
            headers_match: true,
            compared_rows: 0,
            before_rows: 0,
            after_rows: 0,
            differences: 0,
            details: Vec::new(),
            missing_before: 0,
            missing_after: 0,
            duplicate_before: 0,
            duplicate_after: 0,
            null_counts: Vec::new(),
            ignored_columns: Vec::new(),
        }
    }

    fn difference(&mut self, make: impl FnOnce() -> serde_json::Value) {
        self.differences += 1;
        if self.details.len() < MAX_DETAILS {
            self.details.push(make());
        }
    }

    pub fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "equal": self.differences == 0, "headers_match": self.headers_match,
            "compared_rows": self.compared_rows, "before_rows": self.headers_match.then_some(self.before_rows), "after_rows": self.headers_match.then_some(self.after_rows), "differences": self.differences,
            "missing_before": self.missing_before, "missing_after": self.missing_after,
            "duplicate_before": self.duplicate_before, "duplicate_after": self.duplicate_after,
            "null_counts": self.null_counts, "ignored_columns": self.ignored_columns,
            "details": self.details, "details_truncated": self.differences > self.details.len() as u64,
        })
    }
}

/// Keep reports bounded without using the shortened value for comparison.
fn shown(value: &str) -> (String, bool) {
    let mut chars = value.chars();
    let text: String = chars.by_ref().take(MAX_DISPLAY_CHARS).collect();
    let truncated = chars.next().is_some();
    (text, truncated)
}

type CsvReader = csv::Reader<Box<dyn std::io::Read>>;

fn reader(path: &Path, delimiter: u8, encoding: TextEncoding) -> Result<CsvReader, String> {
    let f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut stream: Box<dyn Read> = Box::new(f);
    // Only Unicode BOMs are unambiguous when the declared encoding is Unicode.
    // Legacy byte sequences may happen to begin with the same bytes.
    if matches!(encoding, TextEncoding::Utf16Le | TextEncoding::Utf16Be) {
        let mut prefix = [0u8; 3];
        let mut used = 0;
        while used < prefix.len() {
            let n = stream
                .read(&mut prefix[used..])
                .map_err(|e| format!("{}: {e}", path.display()))?;
            if n == 0 {
                break;
            }
            used += n;
        }
        let bom = if prefix[..used].starts_with(&[0xEF, 0xBB, 0xBF]) {
            Some(TextEncoding::Utf8)
        } else if prefix[..used].starts_with(&[0xFF, 0xFE]) {
            Some(TextEncoding::Utf16Le)
        } else if prefix[..used].starts_with(&[0xFE, 0xFF]) {
            Some(TextEncoding::Utf16Be)
        } else {
            None
        };
        let expected = if encoding == TextEncoding::Utf8Bom {
            TextEncoding::Utf8
        } else {
            encoding
        };
        if bom.is_some_and(|bom| bom != expected) {
            return Err(format!(
                "{}: BOM conflicts with declared encoding",
                path.display()
            ));
        }
        stream = Box::new(std::io::Cursor::new(prefix[..used].to_vec()).chain(stream));
    }
    if !matches!(encoding, TextEncoding::Utf8 | TextEncoding::Utf8Bom) {
        stream = Box::new(DecodeReader::new(stream, encoding, ErrorMode::Strict));
    }
    Ok(csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .has_headers(true)
        .flexible(false)
        .from_reader(stream))
}

#[derive(Default)]
pub struct Options<'a> {
    pub numeric: &'a [String],
    pub null_token: Option<&'a str>,
    pub report_duplicates: bool,
}

/// Per-column NULL representation in each input. Other columns keep the global token.
#[derive(Debug, Clone)]
pub struct ColumnNull {
    pub column: String,
    /// `None` means the before side has no NULL marker in this column.
    pub before: Option<String>,
    /// `None` means the after side has no NULL marker in this column.
    pub after: Option<String>,
}

/// Extra migration rules; the default keeps UTF-8 and existing NULL behavior.
#[derive(Debug, Clone)]
pub struct ComparePolicy {
    pub before_encoding: TextEncoding,
    pub after_encoding: TextEncoding,
    pub strict_numeric: bool,
    pub column_nulls: Vec<ColumnNull>,
    pub ignored_columns: Vec<String>,
    pub required_columns: Vec<String>,
}

impl Default for ComparePolicy {
    fn default() -> Self {
        Self {
            before_encoding: TextEncoding::Utf8,
            after_encoding: TextEncoding::Utf8,
            strict_numeric: false,
            column_nulls: Vec::new(),
            ignored_columns: Vec::new(),
            required_columns: Vec::new(),
        }
    }
}

struct Rules {
    numeric: Vec<bool>,
    ignored: Vec<bool>,
    required: Vec<bool>,
    tokens: Vec<[Option<String>; 2]>,
    has_nulls: bool,
    strict_numeric: bool,
    nulls: Vec<[u64; 2]>,
}

impl Rules {
    fn new(
        headers: &csv::StringRecord,
        options: &Options<'_>,
        policy: &ComparePolicy,
    ) -> Result<Self, String> {
        let mut numeric = vec![false; headers.len()];
        for name in options.numeric {
            let matches = headers
                .iter()
                .enumerate()
                .filter(|(_, header)| header == name)
                .map(|(index, _)| index)
                .collect::<Vec<_>>();
            let [index] = matches.as_slice() else {
                return Err(format!("numeric column {name:?} must occur exactly once"));
            };
            numeric[*index] = true;
        }
        let mut tokens = vec![
            [
                options.null_token.map(str::to_string),
                options.null_token.map(str::to_string)
            ];
            headers.len()
        ];
        let mut configured = std::collections::BTreeSet::new();
        for rule in &policy.column_nulls {
            if !configured.insert(&rule.column) {
                return Err(format!(
                    "NULL rule for column {:?} is repeated",
                    rule.column
                ));
            }
            let matches = headers
                .iter()
                .enumerate()
                .filter(|(_, name)| *name == rule.column)
                .map(|(index, _)| index)
                .collect::<Vec<_>>();
            let [index] = matches.as_slice() else {
                return Err(format!(
                    "NULL column {:?} must occur exactly once",
                    rule.column
                ));
            };
            tokens[*index] = [rule.before.clone(), rule.after.clone()];
        }
        let column_flags = |names: &[String], kind: &str| -> Result<Vec<bool>, String> {
            let mut flags = vec![false; headers.len()];
            for name in names {
                let matches = headers
                    .iter()
                    .enumerate()
                    .filter(|(_, header)| *header == name)
                    .map(|(i, _)| i)
                    .collect::<Vec<_>>();
                let [index] = matches.as_slice() else {
                    return Err(format!("{kind} column {name:?} must occur exactly once"));
                };
                if flags[*index] {
                    return Err(format!("{kind} column {name:?} is repeated"));
                }
                flags[*index] = true;
            }
            Ok(flags)
        };
        let ignored = column_flags(&policy.ignored_columns, "ignored")?;
        let required = column_flags(&policy.required_columns, "required")?;
        if numeric.iter().zip(&ignored).any(|(n, i)| *n && *i) {
            return Err("a numeric column cannot also be ignored".into());
        }
        Ok(Self {
            numeric,
            ignored,
            required,
            has_nulls: options.null_token.is_some() || !policy.column_nulls.is_empty(),
            tokens,
            strict_numeric: policy.strict_numeric,
            nulls: vec![[0; 2]; headers.len()],
        })
    }

    fn validate(
        &self,
        path: &Path,
        number: u64,
        side: usize,
        row: &csv::StringRecord,
    ) -> Result<(), String> {
        for (i, value) in row.iter().enumerate() {
            if self.required[i] && (value.is_empty() || self.is_null(side, i, value)) {
                return Err(format!(
                    "{}: required value is empty or NULL in column {} on data row {number}",
                    path.display(),
                    i + 1
                ));
            }
        }
        if self.strict_numeric {
            for (i, (is_numeric, value)) in self.numeric.iter().zip(row).enumerate() {
                if *is_numeric
                    && !self.is_null(side, i, value)
                    && hoppin_core::number::parse_number(value).is_none()
                {
                    return Err(format!(
                        "{}: invalid numeric value in column {} on data row {number}",
                        path.display(),
                        i + 1
                    ));
                }
            }
        }
        Ok(())
    }

    fn is_null(&self, side: usize, column: usize, value: &str) -> bool {
        self.tokens[column][side].as_deref() == Some(value)
    }

    fn count(&mut self, side: usize, row: &csv::StringRecord) {
        for (i, value) in row.iter().enumerate() {
            if self.is_null(side, i, value) {
                self.nulls[i][side] += 1;
            }
        }
    }

    fn equal(&self, column: usize, x: &str, y: &str) -> bool {
        if self.ignored[column] {
            return true;
        }
        let a_null = self.is_null(0, column, x);
        let b_null = self.is_null(1, column, y);
        if a_null || b_null {
            return a_null && b_null;
        }
        if x == y {
            return true;
        }
        if !self.numeric[column] {
            return false;
        }
        let normalize = |value: &str| {
            let mut n = hoppin_core::number::parse_number(value)?;
            if n.contains('.') {
                n.truncate(n.trim_end_matches('0').trim_end_matches('.').len());
            }
            if n == "-0" {
                n = "0".into();
            }
            Some(n)
        };
        matches!((normalize(x), normalize(y)), (Some(a), Some(b)) if a == b)
    }

    fn finish(self, report: &mut Report, headers: &csv::StringRecord) {
        if self.has_nulls {
            report.null_counts = headers
                .iter()
                .zip(self.nulls)
                .map(|(name, [before, after])| {
                    serde_json::json!({
                        "column": name, "before": before, "after": after,
                        "delta": i64::try_from(i128::from(after) - i128::from(before)).ok(),
                    })
                })
                .collect();
        }
    }
}

pub fn compare(before: &Path, after: &Path, delimiter: u8) -> Result<Report, String> {
    compare_with_options(before, after, delimiter, &Options::default())
}

pub fn compare_with_options(
    before: &Path,
    after: &Path,
    delimiter: u8,
    options: &Options<'_>,
) -> Result<Report, String> {
    compare_with_options_validated(before, after, delimiter, options, false)
}

pub fn compare_with_options_validated(
    before: &Path,
    after: &Path,
    delimiter: u8,
    options: &Options<'_>,
    strict_numeric: bool,
) -> Result<Report, String> {
    compare_with_options_policy(
        before,
        after,
        delimiter,
        options,
        &ComparePolicy {
            strict_numeric,
            ..Default::default()
        },
    )
}

pub fn compare_with_options_policy(
    before: &Path,
    after: &Path,
    delimiter: u8,
    options: &Options<'_>,
    policy: &ComparePolicy,
) -> Result<Report, String> {
    let mut a = reader(before, delimiter, policy.before_encoding)?;
    let mut b = reader(after, delimiter, policy.after_encoding)?;
    let headers_a = a
        .headers()
        .map_err(|e| format!("{}: {e}", before.display()))?
        .clone();
    let headers_b = b
        .headers()
        .map_err(|e| format!("{}: {e}", after.display()))?
        .clone();
    if headers_a.is_empty() || headers_b.is_empty() {
        return Err("both CSV files need a header row".into());
    }
    let mut report = Report::new();
    if headers_a != headers_b {
        report.headers_match = false;
        for i in 0..headers_a.len().max(headers_b.len()) {
            let left = headers_a.get(i);
            let right = headers_b.get(i);
            if left != right {
                report.difference(|| {
                    let (left, lt) = left.map_or((None, false), |s| { let (v,t) = shown(s); (Some(v),t) });
                    let (right, rt) = right.map_or((None, false), |s| { let (v,t) = shown(s); (Some(v),t) });
                    serde_json::json!({"kind":"header", "column":i + 1, "before":left, "after":right, "before_truncated":lt, "after_truncated":rt})
                });
            }
        }
        return Ok(report);
    }
    let mut rules = Rules::new(&headers_a, options, policy)?;
    report.ignored_columns.clone_from(&policy.ignored_columns);
    let mut row = 0u64;
    let mut left = csv::StringRecord::new();
    let mut right = csv::StringRecord::new();
    loop {
        let has_a = a
            .read_record(&mut left)
            .map_err(|e| format!("{}: {e}", before.display()))?;
        let has_b = b
            .read_record(&mut right)
            .map_err(|e| format!("{}: {e}", after.display()))?;
        if !has_a && !has_b {
            break;
        }
        row += 1;
        if has_a {
            rules.validate(before, row, 0, &left)?;
            report.before_rows += 1;
            rules.count(0, &left);
        }
        if has_b {
            rules.validate(after, row, 1, &right)?;
            report.after_rows += 1;
            rules.count(1, &right);
        }
        match (has_a, has_b) {
            (true, true) => {
                report.compared_rows += 1;
                for (i, (x, y)) in left.iter().zip(right.iter()).enumerate() {
                    if !rules.equal(i, x, y) {
                        report.difference(|| {
                            let (column, ct) = shown(headers_a.get(i).unwrap_or(""));
                            let (before, bt) = shown(x);
                            let (after, at) = shown(y);
                            serde_json::json!({"kind":"value", "row":row, "column":i + 1, "column_name":column, "column_name_truncated":ct, "before":before, "after":after, "before_truncated":bt, "after_truncated":at})
                        });
                    }
                }
            }
            (true, false) => {
                report.missing_after += 1;
                report.difference(|| serde_json::json!({"kind":"missing_after", "row":row}))
            }
            (false, true) => {
                report.missing_before += 1;
                report.difference(|| serde_json::json!({"kind":"missing_before", "row":row}))
            }
            (false, false) => unreachable!(),
        }
    }
    rules.finish(&mut report, &headers_a);
    Ok(report)
}

/// Compare inputs already sorted by the exact UTF-8 values of their key
/// columns, using bounded memory and no temporary index. Each input is fully
/// checked for strict key order, duplicate keys, and empty key components.
pub fn compare_keyed_sorted(
    before: &Path,
    after: &Path,
    delimiter: u8,
    keys: &[String],
) -> Result<Report, String> {
    compare_keyed_sorted_with_options(before, after, delimiter, keys, &Options::default())
}

/// Compare sorted keys with the same numeric and NULL rules as indexed comparison.
pub fn compare_keyed_sorted_with_options(
    before: &Path,
    after: &Path,
    delimiter: u8,
    keys: &[String],
    options: &Options<'_>,
) -> Result<Report, String> {
    compare_keyed_sorted_with_options_validated(before, after, delimiter, keys, options, false)
}

pub fn compare_keyed_sorted_with_options_validated(
    before: &Path,
    after: &Path,
    delimiter: u8,
    keys: &[String],
    options: &Options<'_>,
    strict_numeric: bool,
) -> Result<Report, String> {
    compare_keyed_sorted_with_options_policy(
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

pub fn compare_keyed_sorted_with_options_policy(
    before: &Path,
    after: &Path,
    delimiter: u8,
    keys: &[String],
    options: &Options<'_>,
    policy: &ComparePolicy,
) -> Result<Report, String> {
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
        return compare_with_options_policy(before, after, delimiter, options, policy);
    }
    let indices = key_indices(&headers, keys)?;
    let mut rules = Rules::new(&headers, options, policy)?;
    if indices.iter().any(|&i| rules.ignored[i]) {
        return Err("a key column cannot also be ignored".into());
    }
    let mut left = SortedReader::new(
        a,
        before,
        &indices,
        indices
            .iter()
            .map(|&i| rules.tokens[i][0].clone())
            .collect(),
    );
    let mut right = SortedReader::new(
        b,
        after,
        &indices,
        indices
            .iter()
            .map(|&i| rules.tokens[i][1].clone())
            .collect(),
    );
    let mut report = Report::new();
    report.ignored_columns.clone_from(&policy.ignored_columns);
    let mut x = left.next_group(&mut rules, &mut report, 0, options.report_duplicates)?;
    let mut y = right.next_group(&mut rules, &mut report, 1, options.report_duplicates)?;
    while x.is_some() || y.is_some() {
        let ordering = match (&x, &y) {
            (Some(a), Some(b)) => a.0.cmp(&b.0),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => break,
        };
        match ordering {
            std::cmp::Ordering::Less => {
                let (key, _, _) = x.as_ref().expect("left row");
                report.missing_after += 1;
                report.difference(|| missing("missing_after", key));
                x = left.next_group(&mut rules, &mut report, 0, options.report_duplicates)?;
            }
            std::cmp::Ordering::Greater => {
                let (key, _, _) = y.as_ref().expect("right row");
                report.missing_before += 1;
                report.difference(|| missing("missing_before", key));
                y = right.next_group(&mut rules, &mut report, 1, options.report_duplicates)?;
            }
            std::cmp::Ordering::Equal => {
                let (key, a, left_duplicate) = x.as_ref().expect("left row");
                let (_, b, right_duplicate) = y.as_ref().expect("right row");
                if !left_duplicate && !right_duplicate {
                    report.compared_rows += 1;
                    for (i, (before, after)) in a.iter().zip(b.iter()).enumerate() {
                        if !rules.equal(i, before, after) {
                            report.difference(|| {
                            let (column, ct) = shown(headers.get(i).unwrap_or(""));
                            let (before, bt) = shown(before);
                            let (after, at) = shown(after);
                            serde_json::json!({"kind":"value", "key":key.iter().map(|v| shown(v).0).collect::<Vec<_>>(), "key_truncated":key.iter().map(|v| shown(v).1).collect::<Vec<_>>(), "column":i+1, "column_name":column, "column_name_truncated":ct, "before":before, "after":after, "before_truncated":bt, "after_truncated":at})
                        });
                        }
                    }
                }
                x = left.next_group(&mut rules, &mut report, 0, options.report_duplicates)?;
                y = right.next_group(&mut rules, &mut report, 1, options.report_duplicates)?;
            }
        }
    }
    rules.finish(&mut report, &headers);
    Ok(report)
}

fn missing(kind: &str, key: &[String]) -> serde_json::Value {
    serde_json::json!({"kind":kind, "key":key.iter().map(|v| shown(v).0).collect::<Vec<_>>(), "key_truncated":key.iter().map(|v| shown(v).1).collect::<Vec<_>>()})
}

struct SortedReader<'a> {
    reader: CsvReader,
    path: &'a Path,
    indices: &'a [usize],
    null_tokens: Vec<Option<String>>,
    previous: Option<Vec<String>>,
    number: u64,
    pending: Option<(Vec<String>, csv::StringRecord, u64)>,
}

impl<'a> SortedReader<'a> {
    fn new(
        reader: CsvReader,
        path: &'a Path,
        indices: &'a [usize],
        null_tokens: Vec<Option<String>>,
    ) -> Self {
        Self {
            reader,
            path,
            indices,
            null_tokens,
            previous: None,
            number: 0,
            pending: None,
        }
    }

    fn next(&mut self) -> Result<Option<(Vec<String>, csv::StringRecord, u64)>, String> {
        let mut record = csv::StringRecord::new();
        if !self
            .reader
            .read_record(&mut record)
            .map_err(|e| format!("{}: {e}", self.path.display()))?
        {
            return Ok(None);
        }
        self.number += 1;
        let key: Vec<String> = self
            .indices
            .iter()
            .map(|&i| record.get(i).unwrap_or("").to_owned())
            .collect();
        if key
            .iter()
            .zip(&self.null_tokens)
            .any(|(part, token)| part.is_empty() || token.as_deref() == Some(part.as_str()))
        {
            return Err(format!(
                "{}: empty key on data row {}",
                self.path.display(),
                self.number
            ));
        }
        if let Some(previous) = &self.previous {
            match key.cmp(previous) {
                std::cmp::Ordering::Equal => {}
                std::cmp::Ordering::Less => {
                    return Err(format!(
                        "{}: key out of order on data row {}",
                        self.path.display(),
                        self.number
                    ));
                }
                std::cmp::Ordering::Greater => {}
            }
        }
        self.previous = Some(key.clone());
        Ok(Some((key, record, self.number)))
    }

    fn next_group(
        &mut self,
        rules: &mut Rules,
        report: &mut Report,
        side: usize,
        report_duplicates: bool,
    ) -> Result<Option<(Vec<String>, csv::StringRecord, bool)>, String> {
        let first = match self.pending.take() {
            Some(row) => Some(row),
            None => self.next()?,
        };
        let Some((key, record, number)) = first else {
            return Ok(None);
        };
        rules.validate(self.path, number, side, &record)?;
        if side == 0 {
            report.before_rows += 1;
        } else {
            report.after_rows += 1;
        }
        rules.count(side, &record);
        let mut duplicated = false;
        while let Some((next_key, next_record, number)) = self.next()? {
            if next_key != key {
                self.pending = Some((next_key, next_record, number));
                break;
            }
            if !report_duplicates {
                return Err(format!(
                    "{}: duplicate key on data row {number}",
                    self.path.display()
                ));
            }
            rules.validate(self.path, number, side, &next_record)?;
            duplicated = true;
            if side == 0 {
                report.before_rows += 1;
                report.duplicate_before += 1;
            } else {
                report.after_rows += 1;
                report.duplicate_after += 1;
            }
            rules.count(side, &next_record);
            let kind = if side == 0 {
                "duplicate_before"
            } else {
                "duplicate_after"
            };
            report.difference(|| {
                serde_json::json!({
                    "kind": kind, "row": number,
                    "key": key.iter().map(|value| shown(value).0).collect::<Vec<_>>(),
                    "key_truncated": key.iter().map(|value| shown(value).1).collect::<Vec<_>>(),
                })
            });
        }
        Ok(Some((key, record, duplicated)))
    }
}

fn key_indices(headers: &csv::StringRecord, keys: &[String]) -> Result<Vec<usize>, String> {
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

/// Index parsed records on disk so memory does not grow with input row count.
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
        return compare_with_options_policy(before, after, delimiter, options, policy);
    }
    let indices = key_indices(&headers, keys)?;
    let mut rules = Rules::new(&headers, options, policy)?;
    if indices.iter().any(|&i| rules.ignored[i]) {
        return Err("a key column cannot also be ignored".into());
    }
    let temp = tempfile::Builder::new()
        .prefix("hoppin-compare-csv-")
        .tempdir()
        .map_err(|e| format!("cannot create comparison directory: {e}"))?;
    let mut db =
        rusqlite::Connection::open(temp.path().join("rows.sqlite")).map_err(|e| e.to_string())?;
    db.execute_batch("PRAGMA journal_mode=OFF; PRAGMA synchronous=OFF; PRAGMA temp_store=FILE; PRAGMA cache_size=-8192; CREATE TABLE before_rows (key TEXT PRIMARY KEY, row TEXT NOT NULL, duplicate INTEGER NOT NULL DEFAULT 0) WITHOUT ROWID; CREATE TABLE after_rows (key TEXT PRIMARY KEY, row TEXT NOT NULL, duplicate INTEGER NOT NULL DEFAULT 0) WITHOUT ROWID;").map_err(|e| format!("cannot create comparison index: {e}"))?;
    let mut report = Report::new();
    report.ignored_columns.clone_from(&policy.ignored_columns);
    for (side, (source, file, table)) in [
        (&mut a, before, "before_rows"),
        (&mut b, after, "after_rows"),
    ]
    .into_iter()
    .enumerate()
    {
        let tx = db.transaction().map_err(|e| e.to_string())?;
        {
            let sql = format!(
                "INSERT INTO {table} (key, row) VALUES (?1, ?2) \
                 ON CONFLICT(key) DO UPDATE SET duplicate = 1 RETURNING duplicate"
            );
            let mut insert = tx.prepare(&sql).map_err(|e| e.to_string())?;
            let mut record = csv::StringRecord::new();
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
                    .zip(&indices)
                    .any(|(part, &index)| part.is_empty() || rules.is_null(side, index, part))
                {
                    return Err(format!(
                        "{}: empty key on data row {number}",
                        file.display()
                    ));
                }
                let encoded = serde_json::to_string(&key).map_err(|e| e.to_string())?;
                let values = serde_json::to_string(&record.iter().collect::<Vec<_>>())
                    .map_err(|e| e.to_string())?;
                let duplicate: bool = insert
                    .query_row(rusqlite::params![encoded, values], |row| row.get(0))
                    .map_err(|e| {
                        format!("{}: cannot index data row {number}: {e}", file.display())
                    })?;
                if duplicate {
                    if !options.report_duplicates {
                        return Err(format!(
                            "{}: duplicate key on data row {number}",
                            file.display()
                        ));
                    }
                    let kind = if side == 0 {
                        report.duplicate_before += 1;
                        "duplicate_before"
                    } else {
                        report.duplicate_after += 1;
                        "duplicate_after"
                    };
                    report.difference(|| serde_json::json!({
                        "kind": kind, "row": number,
                        "key": key.iter().map(|value| shown(value).0).collect::<Vec<_>>(),
                        "key_truncated": key.iter().map(|value| shown(value).1).collect::<Vec<_>>(),
                    }));
                }
            }
        }
        tx.commit()
            .map_err(|e| format!("cannot finish comparison index: {e}"))?;
    }
    let mut stmt = db.prepare("SELECT a.row, b.row, a.duplicate OR COALESCE(b.duplicate, 0) FROM before_rows a LEFT JOIN after_rows b ON a.key = b.key ORDER BY a.key").map_err(|e| e.to_string())?;
    let mut cursor = stmt.query([]).map_err(|e| e.to_string())?;
    while let Some(row) = cursor.next().map_err(|e| e.to_string())? {
        let left: String = row.get(0).map_err(|e| e.to_string())?;
        let right: Option<String> = row.get(1).map_err(|e| e.to_string())?;
        let left: Vec<String> = serde_json::from_str(&left).map_err(|e| e.to_string())?;
        let Some(right) = right else {
            report.missing_after += 1;
            report.difference(|| serde_json::json!({"kind":"missing_after", "key":indices.iter().map(|&i| shown(&left[i]).0).collect::<Vec<_>>(), "key_truncated":indices.iter().map(|&i| shown(&left[i]).1).collect::<Vec<_>>()}));
            continue;
        };
        if row.get::<_, bool>(2).map_err(|e| e.to_string())? {
            continue;
        }
        let right: Vec<String> = serde_json::from_str(&right).map_err(|e| e.to_string())?;
        report.compared_rows += 1;
        for (i, (x, y)) in left.iter().zip(right.iter()).enumerate() {
            if !rules.equal(i, x, y) {
                report.difference(|| {
                let (column, ct) = shown(headers.get(i).unwrap_or(""));
                let (before, bt) = shown(x); let (after, at) = shown(y);
                serde_json::json!({"kind":"value", "key":indices.iter().map(|&j| shown(&left[j]).0).collect::<Vec<_>>(), "key_truncated":indices.iter().map(|&j| shown(&left[j]).1).collect::<Vec<_>>(), "column":i+1,"column_name":column,"column_name_truncated":ct,"before":before,"after":after,"before_truncated":bt,"after_truncated":at})
            });
            }
        }
    }
    drop(cursor);
    drop(stmt);
    let mut stmt = db.prepare("SELECT b.row FROM after_rows b LEFT JOIN before_rows a ON a.key = b.key WHERE a.key IS NULL ORDER BY b.key").map_err(|e| e.to_string())?;
    let mut cursor = stmt.query([]).map_err(|e| e.to_string())?;
    while let Some(row) = cursor.next().map_err(|e| e.to_string())? {
        let right: String = row.get(0).map_err(|e| e.to_string())?;
        let right: Vec<String> = serde_json::from_str(&right).map_err(|e| e.to_string())?;
        report.missing_before += 1;
        report.difference(|| serde_json::json!({"kind":"missing_before", "key":indices.iter().map(|&i| shown(&right[i]).0).collect::<Vec<_>>(), "key_truncated":indices.iter().map(|&i| shown(&right[i]).1).collect::<Vec<_>>() }));
    }
    rules.finish(&mut report, &headers);
    Ok(report)
}

#[cfg(test)]
mod migration_tests {
    use super::*;

    #[test]
    fn column_and_side_null_rules_are_consistent_across_modes() {
        let temp = tempfile::tempdir().unwrap();
        let a = temp.path().join("before.csv");
        let b = temp.path().join("after.csv");
        std::fs::write(
            &a,
            "id,code,memo,amount\n1,00123,NULL,NULL\n2,NULL,plain,3\n",
        )
        .unwrap();
        std::fs::write(&b, "id,code,memo,amount\n1,00123,\\N,\\N\n2,NULL,plain,3\n").unwrap();
        let options = Options {
            numeric: &["amount".into()],
            null_token: None,
            report_duplicates: true,
        };
        let policy = ComparePolicy {
            strict_numeric: true,
            column_nulls: vec![
                ColumnNull {
                    column: "memo".into(),
                    before: Some("NULL".into()),
                    after: Some("\\N".into()),
                },
                ColumnNull {
                    column: "amount".into(),
                    before: Some("NULL".into()),
                    after: Some("\\N".into()),
                },
            ],
            ..Default::default()
        };
        let keys = vec!["id".into()];
        for result in [
            compare_with_options_policy(&a, &b, b',', &options, &policy),
            compare_keyed_with_options_policy(&a, &b, b',', &keys, &options, &policy),
            compare_keyed_sorted_with_options_policy(&a, &b, b',', &keys, &options, &policy),
        ] {
            let report = result.unwrap();
            assert_eq!(report.differences, 0);
            assert_eq!(report.null_counts[2]["before"], 1);
            assert_eq!(report.null_counts[2]["after"], 1);
            assert_eq!(report.null_counts[1]["before"], 0);
        }
        // Identical text is not equivalent if only one side treats it as NULL.
        std::fs::write(
            &b,
            "id,code,memo,amount\n1,00123,NULL,\\N\n2,NULL,plain,3\n",
        )
        .unwrap();
        for result in [
            compare_with_options_policy(&a, &b, b',', &options, &policy),
            compare_keyed_with_options_policy(&a, &b, b',', &keys, &options, &policy),
            compare_keyed_sorted_with_options_policy(&a, &b, b',', &keys, &options, &policy),
        ] {
            assert_eq!(result.unwrap().differences, 1);
        }
        let mut invalid = policy.clone();
        invalid.column_nulls.push(invalid.column_nulls[0].clone());
        assert!(
            compare_with_options_policy(&a, &b, b',', &options, &invalid)
                .unwrap_err()
                .contains("repeated")
        );
        invalid.column_nulls = vec![ColumnNull {
            column: "missing".into(),
            before: Some("private-a".into()),
            after: Some("private-b".into()),
        }];
        let error = compare_with_options_policy(&a, &b, b',', &options, &invalid).unwrap_err();
        assert!(error.contains("exactly once") && !error.contains("private-"));
    }

    #[test]
    fn side_specific_null_key_is_rejected_in_both_keyed_modes() {
        let temp = tempfile::tempdir().unwrap();
        let a = temp.path().join("a.csv");
        let b = temp.path().join("b.csv");
        std::fs::write(&a, "id,value\nNULL,a\n").unwrap();
        std::fs::write(&b, "id,value\nNULL,a\n").unwrap();
        let policy = ComparePolicy {
            column_nulls: vec![ColumnNull {
                column: "id".into(),
                before: Some("NULL".into()),
                after: Some("\\N".into()),
            }],
            ..Default::default()
        };
        let keys = vec!["id".into()];
        assert!(
            compare_keyed_with_options_policy(&a, &b, b',', &keys, &Options::default(), &policy)
                .is_err()
        );
        assert!(
            compare_keyed_sorted_with_options_policy(
                &a,
                &b,
                b',',
                &keys,
                &Options::default(),
                &policy
            )
            .is_err()
        );
    }

    #[test]
    fn required_and_ignored_columns_are_explicit_and_safe_in_every_mode() {
        let temp = tempfile::tempdir().unwrap();
        let a = temp.path().join("a.csv");
        let b = temp.path().join("b.csv");
        std::fs::write(&a, "id,date,stamp\n1,2024/02/29,before\n").unwrap();
        std::fs::write(&b, "id,date,stamp\n1,2024/02/29,after\n").unwrap();
        let policy = ComparePolicy {
            required_columns: vec!["date".into()],
            ignored_columns: vec!["stamp".into()],
            ..Default::default()
        };
        let options = Options::default();
        let keys = vec!["id".into()];
        for result in [
            compare_with_options_policy(&a, &b, b',', &options, &policy),
            compare_keyed_with_options_policy(&a, &b, b',', &keys, &options, &policy),
            compare_keyed_sorted_with_options_policy(&a, &b, b',', &keys, &options, &policy),
        ] {
            let report = result.unwrap();
            assert_eq!(report.differences, 0);
            assert_eq!(
                report.json()["ignored_columns"],
                serde_json::json!(["stamp"])
            );
        }
        std::fs::write(&b, "id,date,stamp\n1,,after\n").unwrap();
        for result in [
            compare_with_options_policy(&a, &b, b',', &options, &policy),
            compare_keyed_with_options_policy(&a, &b, b',', &keys, &options, &policy),
            compare_keyed_sorted_with_options_policy(&a, &b, b',', &keys, &options, &policy),
        ] {
            assert!(result.unwrap_err().contains("required value"));
        }
        let key_ignored = ComparePolicy {
            ignored_columns: keys.clone(),
            ..Default::default()
        };
        assert!(
            compare_keyed_sorted_with_options_policy(&a, &b, b',', &keys, &options, &key_ignored)
                .unwrap_err()
                .contains("key column")
        );
        assert!(
            compare_keyed_with_options_policy(&a, &b, b',', &keys, &options, &key_ignored)
                .unwrap_err()
                .contains("key column")
        );
        let invalid = Options {
            numeric: &["stamp".into()],
            ..Default::default()
        };
        assert!(
            compare_with_options_policy(&a, &b, b',', &invalid, &policy)
                .unwrap_err()
                .contains("numeric column")
        );
    }

    #[test]
    fn strict_streaming_decoding_compares_windows31j_utf8_and_utf16() {
        let temp = tempfile::tempdir().unwrap();
        let a = temp.path().join("a.csv");
        let b = temp.path().join("b.csv");
        let text = "id,名前\n00123,\"東京\n大阪\"\n";
        let options = Options::default();
        for (first, second) in [
            (TextEncoding::ShiftJis, TextEncoding::Utf8),
            (TextEncoding::Utf16Le, TextEncoding::Utf16Be),
            (TextEncoding::Utf8Bom, TextEncoding::ShiftJis),
        ] {
            std::fs::write(&a, hoppin_encoding::encode_strict(text, first).unwrap()).unwrap();
            std::fs::write(&b, hoppin_encoding::encode_strict(text, second).unwrap()).unwrap();
            let policy = ComparePolicy {
                before_encoding: first,
                after_encoding: second,
                ..Default::default()
            };
            let keys = vec!["id".into()];
            assert_eq!(
                compare_with_options_policy(&a, &b, b',', &options, &policy)
                    .unwrap_or_else(|e| panic!("{first:?} {second:?}: {e}"))
                    .differences,
                0
            );
            assert_eq!(
                compare_keyed_with_options_policy(&a, &b, b',', &keys, &options, &policy)
                    .unwrap()
                    .differences,
                0
            );
            assert_eq!(
                compare_keyed_sorted_with_options_policy(&a, &b, b',', &keys, &options, &policy)
                    .unwrap()
                    .differences,
                0
            );
        }
        std::fs::write(
            &a,
            hoppin_encoding::encode_strict(text, TextEncoding::Utf16Be).unwrap(),
        )
        .unwrap();
        std::fs::write(&b, text).unwrap();
        let wrong_bom = ComparePolicy {
            before_encoding: TextEncoding::Utf16Le,
            ..Default::default()
        };
        assert!(
            compare_with_options_policy(&a, &b, b',', &options, &wrong_bom)
                .unwrap_err()
                .contains("BOM conflicts")
        );
        std::fs::write(&a, b"id,name\n1,\x82").unwrap();
        std::fs::write(&b, b"id,name\n1,x\n").unwrap();
        let policy = ComparePolicy {
            before_encoding: TextEncoding::ShiftJis,
            ..Default::default()
        };
        assert!(compare_with_options_policy(&a, &b, b',', &options, &policy).is_err());
    }

    #[test]
    fn sorted_rules_match_indexed_comparison_and_count_all_rows() {
        let temp = tempfile::tempdir().unwrap();
        let a = temp.path().join("before.csv");
        let b = temp.path().join("after.csv");
        std::fs::write(&a, "id,code,amount,memo\n1,00123,\"1,000\",NULL\n2,x,-0.00,\\N\n3,a,1,\\N\n3,b,2,\\N\n4,c,8,\\N\n").unwrap();
        std::fs::write(
            &b,
            "id,code,amount,memo\n1,123,1000.00,NULL\n2,x,0,\\N\n3,a,1,\\N\n3,b,2,\\N\n5,z,9,\\N\n",
        )
        .unwrap();
        let options = Options {
            numeric: &["amount".into()],
            null_token: Some("\\N"),
            report_duplicates: true,
        };
        let keys = vec!["id".into()];
        let indexed =
            compare_keyed_with_options_validated(&a, &b, b',', &keys, &options, true).unwrap();
        let sorted =
            compare_keyed_sorted_with_options_validated(&a, &b, b',', &keys, &options, true)
                .unwrap();
        assert_eq!((sorted.before_rows, sorted.after_rows), (5, 5));
        assert_eq!((sorted.missing_before, sorted.missing_after), (1, 1));
        assert_eq!((sorted.duplicate_before, sorted.duplicate_after), (1, 1));
        assert_eq!(sorted.compared_rows, 2);
        assert_eq!(sorted.differences, indexed.differences);
        assert_eq!(sorted.null_counts, indexed.null_counts);
        assert_eq!(sorted.null_counts[3]["before"], 4);
        assert_eq!(sorted.null_counts[3]["after"], 4);
        assert_eq!(sorted.null_counts[3]["delta"], 0);
        assert!(
            sorted
                .details
                .iter()
                .any(|item| item["column_name"] == "code")
        );
        let mut strict_duplicates = options;
        strict_duplicates.report_duplicates = false;
        assert!(
            compare_keyed_sorted_with_options(&a, &b, b',', &keys, &strict_duplicates)
                .unwrap_err()
                .contains("duplicate")
        );
    }

    #[test]
    fn null_deltas_and_row_counts_cover_unmatched_records_and_different_headers() {
        let temp = tempfile::tempdir().unwrap();
        let a = temp.path().join("before.csv");
        let b = temp.path().join("after.csv");
        std::fs::write(&a, "id,memo\n1,NULL\n2,NULL\n").unwrap();
        std::fs::write(&b, "id,memo\n1,NULL\n").unwrap();
        let options = Options {
            null_token: Some("NULL"),
            ..Default::default()
        };
        for result in [
            compare_with_options(&a, &b, b',', &options),
            compare_keyed_with_options(&a, &b, b',', &["id".into()], &options),
            compare_keyed_sorted_with_options(&a, &b, b',', &["id".into()], &options),
        ] {
            let report = result.unwrap();
            assert_eq!((report.before_rows, report.after_rows), (2, 1));
            assert_eq!(report.null_counts[1]["delta"], -1);
            assert_eq!(report.missing_after, 1);
        }
        std::fs::write(&b, "id,other\n1,x\n").unwrap();
        let report = compare_with_options(&a, &b, b',', &options).unwrap().json();
        assert_eq!(report["before_rows"], serde_json::Value::Null);
        assert_eq!(report["after_rows"], serde_json::Value::Null);
    }

    #[test]
    fn sorted_rejects_null_keys_and_strict_numeric_rejects_invalid_equal_values() {
        let temp = tempfile::tempdir().unwrap();
        let a = temp.path().join("before.csv");
        let b = temp.path().join("after.csv");
        let keys = vec!["id".into()];
        let options = Options {
            numeric: &["amount".into()],
            null_token: Some("NULL"),
            report_duplicates: true,
        };
        std::fs::write(&a, "id,amount\nNULL,1\n").unwrap();
        std::fs::write(&b, "id,amount\n1,1\n").unwrap();
        assert!(
            compare_keyed_sorted_with_options(&a, &b, b',', &keys, &options)
                .unwrap_err()
                .contains("empty key")
        );
        std::fs::write(&a, "id,amount\n1,secret-invalid\n").unwrap();
        std::fs::write(&b, "id,amount\n1,secret-invalid\n").unwrap();
        for result in [
            compare_with_options_validated(&a, &b, b',', &options, true),
            compare_keyed_with_options_validated(&a, &b, b',', &keys, &options, true),
            compare_keyed_sorted_with_options_validated(&a, &b, b',', &keys, &options, true),
        ] {
            let error = result.unwrap_err();
            assert!(error.contains("invalid numeric value"));
            assert!(!error.contains("secret-invalid"));
        }
        std::fs::write(&a, "id,amount\n1,NULL\n").unwrap();
        std::fs::write(&b, "id,amount\n1,NULL\n").unwrap();
        assert_eq!(
            compare_keyed_sorted_with_options_validated(&a, &b, b',', &keys, &options, true)
                .unwrap()
                .differences,
            0
        );
    }

    #[test]
    fn keyed_numeric_columns_keep_codes_exact_and_report_nulls_and_duplicates() {
        let temp = tempfile::tempdir().unwrap();
        let a = temp.path().join("before.csv");
        let b = temp.path().join("after.csv");
        std::fs::write(
            &a,
            "id,code,amount,memo\n1,00123,\"1,000\",NULL\n2,a,10,\\N\n3,same,1,\n3,same,2,\n",
        )
        .unwrap();
        std::fs::write(
            &b,
            "id,code,amount,memo\n3,same,2,\n1,123,1000.00,NULL\n4,b,10,\n",
        )
        .unwrap();
        let options = Options {
            numeric: &["amount".into()],
            null_token: Some("\\N"),
            report_duplicates: true,
        };
        let report = compare_keyed_with_options(&a, &b, b',', &["id".into()], &options).unwrap();
        assert_eq!(report.compared_rows, 1);
        assert_eq!(report.missing_after, 1);
        assert_eq!(report.missing_before, 1);
        assert_eq!(report.duplicate_before, 1);
        assert_eq!(report.differences, 4);
        assert!(
            report
                .details
                .iter()
                .any(|detail| detail["column_name"] == "code")
        );
        assert_eq!(report.null_counts[3]["before"], 1);
        assert_eq!(report.null_counts[3]["after"], 0);
    }
}
