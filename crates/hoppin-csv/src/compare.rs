//! Compare CSV records in order or by a disk-backed key.

use std::path::Path;

pub const MAX_DETAILS: usize = 20;
const MAX_DISPLAY_CHARS: usize = 200;

#[derive(Debug)]
pub struct Report {
    pub headers_match: bool,
    pub compared_rows: u64,
    pub differences: u64,
    pub details: Vec<serde_json::Value>,
    pub missing_before: u64,
    pub missing_after: u64,
    pub duplicate_before: u64,
    pub duplicate_after: u64,
    pub null_counts: Vec<serde_json::Value>,
}

impl Report {
    fn new() -> Self {
        Self {
            headers_match: true,
            compared_rows: 0,
            differences: 0,
            details: Vec::new(),
            missing_before: 0,
            missing_after: 0,
            duplicate_before: 0,
            duplicate_after: 0,
            null_counts: Vec::new(),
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
            "compared_rows": self.compared_rows, "differences": self.differences,
            "missing_before": self.missing_before, "missing_after": self.missing_after,
            "duplicate_before": self.duplicate_before, "duplicate_after": self.duplicate_after,
            "null_counts": self.null_counts,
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

fn reader(path: &Path, delimiter: u8) -> Result<csv::Reader<std::fs::File>, String> {
    let f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .has_headers(true)
        .flexible(false)
        .from_reader(f))
}

#[derive(Default)]
pub struct Options<'a> {
    pub numeric: &'a [String],
    pub null_token: Option<&'a str>,
    pub report_duplicates: bool,
}

struct Rules<'a> {
    numeric: Vec<bool>,
    token: Option<&'a str>,
    nulls: Vec<[u64; 2]>,
}

impl<'a> Rules<'a> {
    fn new(headers: &csv::StringRecord, options: &Options<'a>) -> Result<Self, String> {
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
        Ok(Self {
            numeric,
            token: options.null_token,
            nulls: vec![[0; 2]; headers.len()],
        })
    }

    fn count(&mut self, side: usize, row: &csv::StringRecord) {
        if let Some(token) = self.token {
            for (counts, value) in self.nulls.iter_mut().zip(row) {
                counts[side] += u64::from(value == token);
            }
        }
    }

    fn equal(&self, column: usize, x: &str, y: &str) -> bool {
        if x == y {
            return true;
        }
        if !self.numeric[column] || self.token.is_some_and(|token| x == token || y == token) {
            return false;
        }
        let normalize = |value: &str| {
            let mut n = hoppin_core::number::parse_number(value)?;
            if n.contains('.') {
                n.truncate(n.trim_end_matches('0').trim_end_matches('.').len());
            }
            Some(n)
        };
        matches!((normalize(x), normalize(y)), (Some(a), Some(b)) if a == b)
    }

    fn finish(self, report: &mut Report, headers: &csv::StringRecord) {
        if self.token.is_some() {
            report.null_counts = headers
                .iter()
                .zip(self.nulls)
                .map(|(name, [before, after])| {
                    serde_json::json!({
                        "column": name, "before": before, "after": after,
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
    let mut a = reader(before, delimiter)?;
    let mut b = reader(after, delimiter)?;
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
    let mut rules = Rules::new(&headers_a, options)?;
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
            rules.count(0, &left);
        }
        if has_b {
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
    let mut a = reader(before, delimiter)?;
    let mut b = reader(after, delimiter)?;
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
        return compare_with_options(before, after, delimiter, options);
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
    let mut rules = Rules::new(&headers, options)?;
    let temp = tempfile::Builder::new()
        .prefix("hoppin-compare-csv-")
        .tempdir()
        .map_err(|e| format!("cannot create comparison directory: {e}"))?;
    let mut db =
        rusqlite::Connection::open(temp.path().join("rows.sqlite")).map_err(|e| e.to_string())?;
    db.execute_batch("PRAGMA journal_mode=OFF; PRAGMA synchronous=OFF; PRAGMA temp_store=FILE; PRAGMA cache_size=-8192; CREATE TABLE before_rows (key TEXT PRIMARY KEY, row TEXT NOT NULL, duplicate INTEGER NOT NULL DEFAULT 0) WITHOUT ROWID; CREATE TABLE after_rows (key TEXT PRIMARY KEY, row TEXT NOT NULL, duplicate INTEGER NOT NULL DEFAULT 0) WITHOUT ROWID;").map_err(|e| format!("cannot create comparison index: {e}"))?;
    let mut report = Report::new();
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
                rules.count(side, &record);
                let key: Vec<_> = indices
                    .iter()
                    .map(|&i| record.get(i).unwrap_or(""))
                    .collect();
                if key
                    .iter()
                    .any(|part| part.is_empty() || options.null_token == Some(*part))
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
